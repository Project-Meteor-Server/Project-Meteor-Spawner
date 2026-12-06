// Where monsters can walk in a zone, built from its collision the way the server's navmesh tools
// build it (navgen, docs/how-it-works.md): lib/src/session.cpp sorts the triangles,
// lib/src/tilebuild.cpp builds each tile with Recast and marks where the client's ground probe
// would misplace a monster, and lib/src/drops.cpp and lib/src/assemble.cpp join the tiles, add
// drops off ledges and prune what no one reaches. Not ported: the ground borrowed from
// neighbouring zones at seamless borders, gates the server can close, and navgen's per-zone hand
// fixes, which live in its own repository.

mod cache;
mod floor;
mod grid;
mod join;

pub use cache::load_or_build;
pub use floor::{Floor, Footing};

use crate::job::{Job, Step};
use crate::xiv::collision::{Group, Soup};
use grid::{height_at, TriGrid, Triangle};
use rerecast::{
    Aabb3d, AreaType, BuildContoursFlags, DetailNavmesh, Heightfield, HeightfieldBuilder,
    PolygonNavmesh,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

// navgen's area ids.
pub const NULL: u8 = 0;
pub const GROUND: u8 = 1;
pub const WATER: u8 = 2;
// Collision left out of the voxels: what can switch off, built open as navgen builds it.
pub const SKIP: u8 = u8::MAX;

// What else is known of a collision triangle.
const PROBED: u8 = 1;
const ONE_WAY: u8 = 2;

// Polygon flags.
pub const AVOIDED: u8 = 1;
pub const PRUNED: u8 = 2;

// navgen's build settings, in metres, with the voxel counts it works out from them.
const CELL: f32 = 0.15;
const CELL_HEIGHT: f32 = 0.1;
const MAX_SLOPE: f32 = 70.0;
const TILE: u16 = 128;
const HEIGHT: u16 = 20;
const CLIMB: u16 = 3;
const RADIUS: u16 = 4;
const BORDER: u16 = RADIUS + 3;
const MIN_REGION: u16 = 8 * 8;
const MERGE_REGION: u16 = 20 * 20;
const EDGE_ERROR: f32 = 1.3;
const EDGE_LENGTH: u16 = 80;
const POLYGON_CORNERS: u16 = 6;
const SAMPLE_DISTANCE: f32 = CELL * 6.0;
const SAMPLE_ERROR: f32 = CELL_HEIGHT;
// The same in metres, as the voxels round them.
const CLIMB_M: f32 = 0.3;
const RADIUS_M: f32 = 0.6;
const HEIGHT_M: f32 = 2.0;

// The client places a monster the server moves where a ray from PROBE_UP above it, PROBE_DOWN
// long, first meets the ground. Ground where that lands well off the mesh is avoided.
const PROBE_UP: f32 = 1.0;
const PROBE_DOWN: f32 = 10.0;
const PROBE_ABOVE: f32 = 0.45;
const PROBE_BELOW: f32 = 0.75;
const PROBE_SLACK: f32 = 0.005;

// A zone wider than this many tiles a side has collision far from where anything is.
const MAX_TILES: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Floor,
    Wall,
    Water,
    Switched,
}

struct Rule {
    name: &'static [&'static str],
    suffix: &'static [&'static str],
    material: &'static [u8],
    primitive: &'static [&'static str],
    class: Class,
}

const ANY: Rule = Rule {
    name: &[],
    suffix: &[],
    material: &[],
    primitive: &[],
    class: Class::Floor,
};

// navgen's rules.json, first match wins. Its first rule, for collision that switches on and off,
// is in `Facts::class`.
const RULES: [Rule; 6] = [
    Rule {
        name: &["*_seap0_a*"],
        class: Class::Water,
        ..ANY
    },
    Rule {
        suffix: &["w"],
        class: Class::Water,
        ..ANY
    },
    Rule {
        suffix: &["a"],
        material: &[1, 5],
        class: Class::Wall,
        ..ANY
    },
    Rule {
        primitive: &["cube", "cyln", "spln", "dpln"],
        class: Class::Wall,
        ..ANY
    },
    Rule {
        name: &["*suimen*", "*mizu*", "*_water*"],
        class: Class::Water,
        ..ANY
    },
    Rule {
        suffix: &["a"],
        material: &[6],
        class: Class::Water,
        ..ANY
    },
];

// What the rules look at for one group, worked out from it as navgen's exporter does
// (tools/dump_collision.py).
struct Facts {
    name: String,
    suffix: &'static str,
    primitive: Option<&'static str>,
    kind: u32,
    switched: bool,
}

impl Facts {
    fn of(group: &Group) -> Facts {
        let object = group.object.as_str();
        // The letter in a trailing "_x" or "_x12".
        let stem = object.trim_end_matches(|c: char| c.is_ascii_digit());
        let letter = stem
            .strip_suffix(|c: char| c.is_ascii_lowercase())
            .filter(|rest| rest.ends_with('_'))
            .map(|_| &stem[stem.len() - 1..]);
        let suffix = match letter {
            Some("h") => "h",
            Some("a") => "a",
            Some("w") => "w",
            Some(_) => "other",
            None => "",
        };
        let primitive = object.strip_prefix("attr_col_").and_then(|rest| {
            ["cube", "cyln", "spln", "dpln"]
                .into_iter()
                .find(|p| rest.starts_with(p))
        });
        Facts {
            name: format!("{object}_k{}_{:08X}", group.kind, group.file),
            suffix,
            primitive,
            kind: group.kind,
            switched: group.switched,
        }
    }

    fn class(&self, material: u8) -> Class {
        if self.switched {
            return Class::Switched;
        }
        let any = |patterns: &[&str], text: &str| {
            patterns.is_empty() || patterns.iter().any(|p| glob(p, text))
        };
        RULES
            .iter()
            .find(|r| {
                any(r.name, &self.name)
                    && any(r.suffix, self.suffix)
                    && (r.material.is_empty() || r.material.contains(&material))
                    && (r.primitive.is_empty()
                        || self.primitive.is_some_and(|p| r.primitive.contains(&p)))
            })
            .map_or(Class::Floor, |r| r.class)
    }
}

// `*` stands for any run of characters and `?` for any one, over the whole text.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < p.len() && (p[i] == b'?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == b'*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == b'*')
}

fn walkable(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> bool {
    let e0 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let e1 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [
        e0[1] * e1[2] - e0[2] * e1[1],
        e0[2] * e1[0] - e0[0] * e1[2],
        e0[0] * e1[1] - e0[1] * e1[0],
    ];
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    length > 0.0 && n[1] / length > MAX_SLOPE.to_radians().cos()
}

// What the build needs to know of each collision triangle.
#[derive(Default)]
pub struct Surfaces {
    // The area it is drawn into the voxels as, or SKIP.
    pub areas: Vec<u8>,
    bits: Vec<u8>,
}

impl Surfaces {
    // The two lists, a byte a triangle each, as the collision cache keeps them.
    pub fn parts(&self) -> (&[u8], &[u8]) {
        (&self.areas, &self.bits)
    }

    // Put back from the cache. `None` when the lists don't pair up or hold what `surfaces`
    // never gives.
    pub fn from_parts(areas: Vec<u8>, bits: Vec<u8>) -> Option<Surfaces> {
        let sound = areas.len() == bits.len()
            && areas
                .iter()
                .all(|a| matches!(*a, NULL | GROUND | WATER | SKIP))
            && bits.iter().all(|b| b & !(PROBED | ONE_WAY) == 0);
        sound.then_some(Surfaces { areas, bits })
    }
}

// The collision cache keeps what this gives: a change here must raise `zone::READING`.
pub fn surfaces(soup: &Soup) -> Surfaces {
    let facts: Vec<Facts> = soup.groups.iter().map(Facts::of).collect();
    let mut classes: HashMap<(u32, u8), Class> = HashMap::new();
    let corner = |k: u32| soup.positions.get(k as usize).copied();
    let mut out = Surfaces::default();
    for (t, (&group, &material)) in soup
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .zip(soup.triangle_groups.iter().zip(&soup.materials))
    {
        let Some(f) = facts.get(group as usize) else {
            out.areas.push(NULL);
            out.bits.push(0);
            continue;
        };
        let class = *classes
            .entry((group, material))
            .or_insert_with(|| f.class(material));
        let up = match (corner(t[0]), corner(t[1]), corner(t[2])) {
            (Some(a), Some(b), Some(c)) => walkable(a, b, c),
            _ => false,
        };
        // Switched ground is a lift or a gangplank, there to be walked on; anything else that
        // switches stands open.
        let area = match class {
            Class::Floor | Class::Switched if up => GROUND,
            Class::Water if up => WATER,
            Class::Switched => SKIP,
            _ => NULL,
        };
        let mut bits = 0;
        // The probe's filter in the client: material bit 2 clear, attribute kinds 1 and 16.
        if area != SKIP && material & 2 == 0 && matches!(f.kind, 1 | 16) {
            bits |= PROBED;
        }
        // The client's invisible walls block only from the side they face.
        if f.suffix == "a" && area == NULL {
            bits |= ONE_WAY;
        }
        out.areas.push(area);
        out.bits.push(bits);
    }
    out
}

// The walkable surface. Each polygon is a run of triangles over a run of corners.
#[derive(Default)]
pub struct Navmesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub polys: Vec<Poly>,
    pub corners: Vec<[f32; 3]>,
    // One-way links off ledges: where a walker steps off and where it lands.
    pub drops: Vec<[[f32; 3]; 2]>,
    // Tiles Recast could not finish; the rest of the mesh is still good.
    pub failed: usize,
    // Points known to be reached, and how many of them are on the mesh.
    pub seeds: usize,
    pub seeds_on: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Poly {
    pub area: u8,
    pub flags: u8,
    pub first_corner: u32,
    pub corners: u32,
    pub first_triangle: u32,
    pub triangles: u32,
}

struct Grid {
    origin: [f32; 3],
    width: f32,
    across: usize,
    down: usize,
}

impl Grid {
    fn new(positions: &[[f32; 3]]) -> Result<Grid, String> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in positions {
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        if positions.is_empty() {
            return Err("the zone has no collision to walk on".to_owned());
        }
        let cells = |a: usize| ((max[a] - min[a]) / CELL + 0.5) as usize;
        let tiles = |a: usize| cells(a).div_ceil(usize::from(TILE)).max(1);
        let grid = Grid {
            origin: min,
            width: f32::from(TILE) * CELL,
            across: tiles(0),
            down: tiles(2),
        };
        if grid.across.saturating_mul(grid.down) > MAX_TILES {
            return Err("the zone's collision spreads too far to build a navmesh".to_owned());
        }
        Ok(grid)
    }

    // The triangles that reach into each tile or its border.
    fn bins(&self, positions: &[[f32; 3]], indices: &[u32]) -> Vec<Vec<u32>> {
        let mut bins = vec![Vec::new(); self.across * self.down];
        let border = f32::from(BORDER) * CELL;
        let tile = |v: f32, origin: f32, last: usize| {
            ((v - origin) / self.width).floor().clamp(0.0, last as f32) as usize
        };
        for (n, t) in indices.as_chunks::<3>().0.iter().enumerate() {
            let corners = t.map(|k| positions[k as usize]);
            let (x0, x1) = corners
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
                    (lo.min(p[0]), hi.max(p[0]))
                });
            let (z0, z1) = corners
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
                    (lo.min(p[2]), hi.max(p[2]))
                });
            let (ox, oz) = (self.origin[0], self.origin[2]);
            for z in tile(z0 - border, oz, self.down - 1)..=tile(z1 + border, oz, self.down - 1) {
                for x in
                    tile(x0 - border, ox, self.across - 1)..=tile(x1 + border, ox, self.across - 1)
                {
                    bins[z * self.across + x].push(n as u32);
                }
            }
        }
        bins
    }
}

// What one tile adds to the mesh, numbered within the tile until the tiles are joined.
struct Piece {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
    polys: Vec<Poly>,
    corners: Vec<[f32; 3]>,
    // For each corner, what lies past the edge from it to the next: Recast's neighbour code.
    sides: Vec<u16>,
}

// The zone's collision with what the build knows of each triangle.
struct Collision<'a> {
    positions: &'a [[f32; 3]],
    indices: &'a [u32],
    surfaces: &'a Surfaces,
}

impl Collision<'_> {
    fn triangle(&self, t: u32) -> Triangle {
        [0, 1, 2].map(|k| self.positions[self.indices[t as usize * 3 + k] as usize])
    }

    fn area(&self, t: u32) -> u8 {
        self.surfaces.areas[t as usize]
    }

    fn has(&self, t: u32, bit: u8) -> bool {
        self.surfaces.bits[t as usize] & bit != 0
    }
}

// Builds the tiles on every core, then joins them. Stops with `None` once the job is cancelled.
pub fn build(
    positions: &[[f32; 3]],
    indices: &[u32],
    surfaces: &Surfaces,
    seeds: &[[f32; 3]],
    job: &Job,
) -> Result<Option<Navmesh>, String> {
    if surfaces.areas.len() * 3 != indices.len()
        || surfaces.bits.len() != surfaces.areas.len()
        || indices.iter().any(|&k| k as usize >= positions.len())
    {
        return Err("the collision and its surfaces don't line up".to_owned());
    }
    let collision = Collision {
        positions,
        indices,
        surfaces,
    };
    let grid = Grid::new(positions)?;
    let bins = grid.bins(positions, indices);
    let total = bins.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let pieces: Mutex<Vec<(usize, Piece)>> = Mutex::new(Vec::new());
    let failed = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                if at >= total || job.cancelled() {
                    break;
                }
                let place = (at % grid.across, at / grid.across);
                match tile(&collision, &grid, place, &bins[at]) {
                    Ok(Some(piece)) => {
                        if let Ok(mut all) = pieces.lock() {
                            all.push((at, piece));
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_multiple_of(16) {
                    job.count(Step::Navmesh, n, total);
                }
            });
        }
    });
    if job.cancelled() {
        return Ok(None);
    }
    let mut pieces = pieces.into_inner().map_err(|_| "a navmesh tile failed")?;
    // Threads finish tiles in any order; sorting keeps the mesh the same from one build to the next.
    pieces.sort_by_key(|(at, _)| *at);
    let joined = join::join(pieces, &grid, &collision, &bins, seeds, job);
    Ok(joined.map(|mut mesh| {
        mesh.failed = failed.into_inner();
        mesh
    }))
}

fn tile(
    c: &Collision,
    grid: &Grid,
    (tx, tz): (usize, usize),
    bin: &[u32],
) -> Result<Option<Piece>, String> {
    if !bin.iter().any(|&t| !matches!(c.area(t), NULL | SKIP)) {
        return Ok(None);
    }
    let (mut ymin, mut ymax) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in bin
        .iter()
        .filter(|&&t| c.area(t) != SKIP)
        .flat_map(|&t| c.triangle(t))
    {
        ymin = ymin.min(p[1]);
        ymax = ymax.max(p[1]);
    }
    // Snapped to the zone's voxel rows so neighbouring tiles line up.
    let base = grid.origin[1];
    let border = f32::from(BORDER) * CELL;
    let x0 = grid.origin[0] + tx as f32 * grid.width - border;
    let z0 = grid.origin[2] + tz as f32 * grid.width - border;
    let aabb = Aabb3d {
        min: [
            x0,
            base + ((ymin - base) / CELL_HEIGHT).floor() * CELL_HEIGHT - CELL_HEIGHT,
            z0,
        ]
        .into(),
        max: [
            x0 + grid.width + 2.0 * border,
            ymax + 2.0 * CELL_HEIGHT,
            z0 + grid.width + 2.0 * border,
        ]
        .into(),
    };
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let mut hf = HeightfieldBuilder {
        aabb,
        cell_size: CELL,
        cell_height: CELL_HEIGHT,
    }
    .build()
    .map_err(|e| text(&e))?;
    for &t in bin {
        if c.area(t) == SKIP {
            continue;
        }
        let [a, b, d] = c.triangle(t);
        hf.rasterize_triangle([a.into(), b.into(), d.into()], AreaType(c.area(t)), CLIMB)
            .map_err(|e| text(&e))?;
    }
    hf.filter_low_hanging_walkable_obstacles(CLIMB);
    let steep = ((2.0 * CELL * MAX_SLOPE.to_radians().tan()) / CELL_HEIGHT).ceil() as u16;
    filter_ledges(&mut hf, HEIGHT, CLIMB, steep.max(CLIMB));
    hf.filter_walkable_low_height_spans(HEIGHT);
    let mut chf = hf.into_compact(HEIGHT, CLIMB).map_err(|e| text(&e))?;
    chf.erode_walkable_area(RADIUS);
    chf.build_distance_field();
    chf.build_regions(BORDER, MIN_REGION, MERGE_REGION)
        .map_err(|e| text(&e))?;
    let contours = chf.build_contours(EDGE_ERROR, EDGE_LENGTH, BuildContoursFlags::DEFAULT);
    if contours.contours.is_empty() {
        return Ok(None);
    }
    let polygons = contours
        .into_polygon_mesh(POLYGON_CORNERS)
        .map_err(|e| text(&e))?;
    if polygons.polygon_count() == 0 {
        return Ok(None);
    }
    let detail =
        DetailNavmesh::new(&polygons, &chf, SAMPLE_DISTANCE, SAMPLE_ERROR).map_err(|e| text(&e))?;
    let probed: Vec<u32> = bin.iter().copied().filter(|&t| c.has(t, PROBED)).collect();
    let probe = TriGrid::new(
        [aabb.min.x, aabb.min.z],
        [aabb.max.x, aabb.max.z],
        &probed,
        |t| c.triangle(t),
    );
    piece(c, &probe, &polygons, &detail).map(Some)
}

// The tile's polygons in world space, with their detail triangles and where monsters keep off.
fn piece(
    c: &Collision,
    probe: &TriGrid,
    polygons: &PolygonNavmesh,
    detail: &DetailNavmesh,
) -> Result<Piece, String> {
    let mut piece = Piece {
        positions: Vec::new(),
        indices: Vec::new(),
        polys: Vec::new(),
        corners: Vec::new(),
        sides: Vec::new(),
    };
    let nvp = usize::from(polygons.max_vertices_per_polygon);
    let origin = polygons.aabb.min;
    let world = |x: u16, y: u16, z: u16| {
        [
            origin.x + f32::from(x) * polygons.cell_size,
            origin.y + f32::from(y) * polygons.cell_height,
            origin.z + f32::from(z) * polygons.cell_size,
        ]
    };
    for (i, (mesh, area)) in detail.meshes.iter().zip(&polygons.areas).enumerate() {
        let first_corner = piece.corners.len() as u32;
        let corners = polygons
            .polygons
            .get(i * nvp..(i + 1) * nvp)
            .zip(polygons.polygon_neighbors.get(i * nvp..(i + 1) * nvp))
            .ok_or("a polygon ran past the mesh")?;
        for (&v, &side) in corners
            .0
            .iter()
            .zip(corners.1)
            .take_while(|(&v, _)| v != PolygonNavmesh::NO_INDEX)
        {
            let p = polygons
                .vertices
                .get(usize::from(v))
                .ok_or("a polygon names a corner the mesh doesn't have")?;
            piece.corners.push(world(p.x, p.y, p.z));
            piece.sides.push(side);
        }
        let base = piece.positions.len() as u32;
        let first = mesh.base_vertex_index as usize;
        let points = detail
            .vertices
            .get(first..first + mesh.vertex_count as usize)
            .ok_or("a detail mesh ran past its corners")?;
        piece
            .positions
            .extend(points.iter().map(|v| [v.x, v.y, v.z]));
        let first_triangle = (piece.indices.len() / 3) as u32;
        let first = mesh.base_triangle_index as usize;
        let triangles = detail
            .triangles
            .get(first..first + mesh.triangle_count as usize)
            .ok_or("a detail mesh ran past its triangles")?;
        for t in triangles {
            if t.iter().any(|&k| usize::from(k) >= points.len()) {
                return Err("a detail triangle names a corner it doesn't have".to_owned());
            }
            piece.indices.extend(t.map(|k| base + u32::from(k)));
        }
        let centres = piece.indices[first_triangle as usize * 3..]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, d] = t.map(|k| piece.positions[k as usize]);
                [0, 1, 2].map(|i| (a[i] + b[i] + d[i]) / 3.0)
            });
        let flags = if matches!(area.0, GROUND | WATER) && avoided(probe, c, centres) {
            AVOIDED
        } else {
            0
        };
        piece.polys.push(Poly {
            area: area.0,
            flags,
            first_corner,
            corners: piece.corners.len() as u32 - first_corner,
            first_triangle,
            triangles: triangles.len() as u32,
        });
    }
    Ok(piece)
}

// Whether the client's ground probe misplaces a monster on this polygon, tried at its triangles'
// middles (its corners sit on the eroded edge and prove nothing). One ray that lands above the
// mesh, on a cave roof or a rock, is enough; one that lands far below or on nothing counts only
// when most do.
fn avoided(probe: &TriGrid, c: &Collision, samples: impl Iterator<Item = [f32; 3]>) -> bool {
    let (mut n, mut off) = (0usize, 0usize);
    for [x, y, z] in samples {
        n += 1;
        let (top, bottom) = (y + PROBE_UP, y - PROBE_DOWN);
        let hit = probe
            .near(
                x - PROBE_SLACK,
                x + PROBE_SLACK,
                z - PROBE_SLACK,
                z + PROBE_SLACK,
            )
            .filter_map(|t| height_at(&c.triangle(t), x, z, PROBE_SLACK))
            .filter(|&h| h <= top && h > bottom)
            .reduce(f32::max);
        match hit {
            Some(h) if h > y + PROBE_ABOVE => return true,
            Some(h) if h >= y - PROBE_BELOW => {}
            _ => off += 1,
        }
    }
    n > 0 && off * 2 >= n
}

// Recast's ledge filter as navgen changes it. Recast drops a span whose walkable neighbours differ
// in height by more than the climb, which stops slopes at 45 degrees with a 0.3 m climb; the game
// walks slopes up to 70, so navgen allows the rise two cells of such a slope make. Its ledge test
// is the older Recast one, which also differs a little from rerecast's.
fn filter_ledges(hf: &mut Heightfield, height: u16, climb: u16, steep: u16) {
    const TOP: i32 = 0xffff;
    let (w, h) = (i32::from(hf.width), i32::from(hf.height));
    let (height, climb, steep) = (i32::from(height), i32::from(climb), i32::from(steep));
    let ceiling = |hf: &Heightfield, span: &rerecast::Span| {
        span.next.map_or(TOP, |k| i32::from(hf.span(k).min))
    };
    let mut ledges = Vec::new();
    for z in 0..h {
        for x in 0..w {
            let mut key = hf.spans[(x + z * w) as usize];
            while let Some(k) = key {
                let span = hf.span(k);
                key = span.next;
                if !span.area.is_walkable() {
                    continue;
                }
                let bottom = i32::from(span.max);
                let top = ceiling(hf, span);
                let mut lowest = TOP;
                let (mut low, mut high) = (bottom, bottom);
                for (dx, dz) in [(-1, 0), (0, 1), (1, 0), (0, -1)] {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx < 0 || nz < 0 || nx >= w || nz >= h {
                        lowest = lowest.min(-climb - bottom);
                        continue;
                    }
                    let mut nkey = hf.spans[(nx + nz * w) as usize];
                    let first_floor = nkey.map_or(TOP, |n| i32::from(hf.span(n).min));
                    if top.min(first_floor) - bottom.max(-climb) > height {
                        lowest = lowest.min(-climb - bottom);
                    }
                    while let Some(n) = nkey {
                        let other = hf.span(n);
                        nkey = other.next;
                        let floor = i32::from(other.max);
                        if top.min(ceiling(hf, other)) - bottom.max(floor) > height {
                            lowest = lowest.min(floor - bottom);
                            if (floor - bottom).abs() <= climb {
                                low = low.min(floor);
                                high = high.max(floor);
                            }
                        }
                    }
                }
                if lowest < -climb || high - low > steep {
                    ledges.push(k);
                }
            }
        }
    }
    for k in ledges {
        hf.span_mut(k).area = AreaType::NOT_WALKABLE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(object: &str, kind: u32) -> Group {
        Group {
            object: object.to_owned(),
            kind,
            file: 0x29d9_0003,
            switched: false,
        }
    }

    #[test]
    fn globs_match_the_whole_name() {
        assert!(glob("*_seap0_a*", "s0f0_seap0_a01_k1_29D90003"));
        assert!(glob("*mizu*", "mizu"));
        assert!(glob("a?c", "abc"));
        assert!(!glob("*mizu", "mizu_a"));
        assert!(!glob("a?c", "ac"));
        assert!(glob("*", ""));
    }

    #[test]
    fn groups_are_sorted_by_navgens_rules() {
        let class = |object: &str, kind, material| Facts::of(&group(object, kind)).class(material);
        assert_eq!(class("s0f0_ground_h", 1, 1), Class::Floor);
        assert_eq!(class("s0f0_river_w01", 1, 0), Class::Water);
        assert_eq!(class("s0f0_cliff_a", 1, 5), Class::Wall);
        assert_eq!(class("s0f0_cliff_a", 1, 6), Class::Water);
        assert_eq!(class("s0f0_cliff_a", 1, 2), Class::Floor);
        assert_eq!(class("attr_col_cube01", 2, 0), Class::Wall);
        assert_eq!(class("attr_col_ball01", 2, 0), Class::Floor);
        assert_eq!(class("l0f0_suimen_h", 1, 0), Class::Water);
        assert_eq!(class("s0f0_seap0_a", 1, 0), Class::Water);
        assert_eq!(Facts::of(&group("rock_x2", 1)).suffix, "other");
        assert_eq!(Facts::of(&group("rock", 1)).suffix, "");
        assert_eq!(Facts::of(&group("rock_h", 16)).name, "rock_h_k16_29D90003");
        let door = Group {
            switched: true,
            ..group("s0f0_river_w01", 1)
        };
        assert_eq!(
            Facts::of(&door).class(0),
            Class::Switched,
            "before any rule"
        );
    }

    // A square of floor `size` metres wide at height `y` with its corner at (x, z), as two
    // triangles facing up.
    fn slab(soup: &mut Soup, (x, z): (f32, f32), size: f32, y: f32, group: u32) {
        let base = soup.positions.len() as u32;
        soup.positions.extend([
            [x, y, z],
            [x + size, y, z],
            [x + size, y, z + size],
            [x, y, z + size],
        ]);
        soup.indices
            .extend([base, base + 2, base + 1, base, base + 3, base + 2]);
        soup.triangle_groups.extend([group, group]);
        soup.materials.extend([0, 0]);
    }

    fn square(soup: &mut Soup, size: f32, y: f32, group: u32) {
        slab(soup, (0.0, 0.0), size, y, group);
    }

    fn plain(objects: &[&str]) -> Soup {
        Soup {
            groups: objects.iter().map(|o| group(o, 1)).collect(),
            ..Soup::default()
        }
    }

    #[test]
    fn surfaces_from_the_cache_are_checked() {
        let back = Surfaces::from_parts(vec![GROUND, SKIP], vec![PROBED, ONE_WAY]).unwrap();
        assert_eq!(back.parts(), (&[GROUND, SKIP][..], &[PROBED, ONE_WAY][..]));
        assert!(Surfaces::from_parts(vec![GROUND], vec![]).is_none());
        assert!(Surfaces::from_parts(vec![7], vec![0]).is_none());
        assert!(Surfaces::from_parts(vec![NULL], vec![4]).is_none());
    }

    #[test]
    fn steep_and_wall_triangles_are_not_walked_on() {
        let mut soup = plain(&["floor_h", "cliff_a"]);
        square(&mut soup, 10.0, 0.0, 0);
        soup.positions
            .extend([[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]]);
        soup.indices.extend([4, 5, 6]);
        soup.triangle_groups.push(0);
        soup.materials.push(0);
        square(&mut soup, 10.0, 1.0, 1);
        soup.materials[3] = 1;
        soup.materials[4] = 1;
        let s = surfaces(&soup);
        assert_eq!(s.areas, [GROUND, GROUND, NULL, NULL, NULL]);
        assert_eq!(
            s.bits,
            [PROBED, PROBED, PROBED, PROBED | ONE_WAY, PROBED | ONE_WAY]
        );
    }

    #[test]
    fn what_switches_stands_open_and_the_probe_sees_only_its_kinds() {
        let mut soup = plain(&["lift_h", "door_h", "rock_h", "box_h"]);
        soup.groups[0].switched = true;
        soup.groups[1].switched = true;
        soup.groups[2].kind = 16;
        soup.groups[3].kind = 2;
        for g in 0..4 {
            square(&mut soup, 10.0, 0.0, g);
        }
        // The door stands upright.
        soup.positions[4..8].copy_from_slice(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ]);
        soup.materials[7] = 2;
        let s = surfaces(&soup);
        assert_eq!(s.areas[..4], [GROUND, GROUND, SKIP, SKIP]);
        assert_eq!(s.bits, [1, 1, 0, 0, 1, 1, 0, 0]);
    }

    fn built_with(soup: &Soup, seeds: &[[f32; 3]]) -> Navmesh {
        build(
            &soup.positions,
            &soup.indices,
            &surfaces(soup),
            seeds,
            &Job::new(|_| {}),
        )
        .unwrap()
        .unwrap()
    }

    fn built(soup: &Soup) -> Navmesh {
        built_with(soup, &[])
    }

    fn walk_area(mesh: &Navmesh, keep: impl Fn(&Poly) -> bool) -> f32 {
        mesh.polys
            .iter()
            .filter(|p| keep(p))
            .flat_map(|p| {
                let first = p.first_triangle as usize * 3;
                mesh.indices[first..first + p.triangles as usize * 3]
                    .as_chunks::<3>()
                    .0
                    .iter()
            })
            .map(|t| {
                let [a, b, c] = t.map(|k| mesh.positions[k as usize]);
                let (u, v) = ([b[0] - a[0], b[2] - a[2]], [c[0] - a[0], c[2] - a[2]]);
                (u[0] * v[1] - u[1] * v[0]).abs() * 0.5
            })
            .sum()
    }

    fn all(_: &Poly) -> bool {
        true
    }

    #[test]
    fn a_floor_is_walked_on_but_not_right_up_to_its_edge() {
        let mut soup = plain(&["floor_h"]);
        square(&mut soup, 30.0, 5.0, 0);
        let mesh = built(&soup);
        assert_eq!(mesh.failed, 0);
        assert!(mesh.polys.iter().all(|p| p.area == GROUND && p.flags == 0));
        assert!(mesh.positions.iter().all(|p| (p[1] - 5.0).abs() < 0.3));
        assert!(mesh.corners.iter().all(|p| (p[1] - 5.0).abs() < 0.3));
        // Kept half a metre or so in from every edge.
        let area = walk_area(&mesh, all);
        assert!(area > 28.0 * 28.0 && area < 29.6 * 29.6, "{area}");
    }

    #[test]
    fn water_is_its_own_area_and_nothing_is_built_without_floor() {
        let mut soup = plain(&["pond_w"]);
        square(&mut soup, 20.0, 0.0, 0);
        assert!(built(&soup).polys.iter().all(|p| p.area == WATER));
        let mut walls = plain(&["cliff_a"]);
        square(&mut walls, 20.0, 0.0, 0);
        walls.materials = vec![1, 1];
        assert_eq!(built(&walls).indices, [] as [u32; 0]);
    }

    #[test]
    fn a_low_ceiling_leaves_a_hole() {
        let mut soup = plain(&["floor_h", "roof_h"]);
        square(&mut soup, 30.0, 0.0, 0);
        let open = walk_area(&built(&soup), all);
        // A 10 m slab 1 m up, too low to stand under, facing down so it isn't walked on.
        soup.positions.extend([
            [10.0, 1.0, 10.0],
            [20.0, 1.0, 10.0],
            [20.0, 1.0, 20.0],
            [10.0, 1.0, 20.0],
        ]);
        soup.indices.extend([4, 5, 6, 4, 6, 7]);
        soup.triangle_groups.extend([1, 1]);
        soup.materials.extend([0, 0]);
        let covered = walk_area(&built(&soup), all);
        assert!(open - covered > 100.0, "{open} {covered}");
    }

    #[test]
    fn a_slope_the_game_walks_stays_walkable() {
        // 60 degrees: past Recast's own steep test, inside the game's 70.
        let mut soup = plain(&["hill_h"]);
        let rise = 20.0 * 60f32.to_radians().tan();
        soup.positions.extend([
            [0.0, 0.0, 0.0],
            [20.0, rise, 0.0],
            [20.0, rise, 20.0],
            [0.0, 0.0, 20.0],
        ]);
        soup.indices.extend([0, 2, 1, 0, 3, 2]);
        soup.triangle_groups.extend([0, 0]);
        soup.materials.extend([0, 0]);
        assert!(walk_area(&built(&soup), all) > 200.0);
    }

    #[test]
    fn broken_input_is_refused() {
        let job = Job::new(|_| {});
        let one = Surfaces {
            areas: vec![GROUND],
            bits: vec![0],
        };
        assert!(build(&[[0.0; 3]], &[0, 0, 1], &one, &[], &job).is_err());
        assert!(build(&[[0.0; 3]], &[0, 0, 0], &Surfaces::default(), &[], &job).is_err());
    }

    fn pruned(p: &Poly) -> bool {
        p.flags & PRUNED != 0
    }

    #[test]
    fn tiles_join_so_one_seed_reaches_a_whole_floor() {
        let mut soup = plain(&["floor_h"]);
        // Wider than three tiles.
        square(&mut soup, 70.0, 0.0, 0);
        let mesh = built_with(&soup, &[[5.0, 0.2, 5.0]]);
        let tiles = mesh.polys.len();
        assert!(tiles > 9, "{tiles} polygons");
        assert_eq!((mesh.seeds, mesh.seeds_on), (1, 1));
        assert!(!mesh.polys.iter().any(pruned));
    }

    #[test]
    fn what_no_seed_reaches_is_pruned() {
        let mut soup = plain(&["floor_h"]);
        slab(&mut soup, (0.0, 0.0), 20.0, 0.0, 0);
        slab(&mut soup, (40.0, 0.0), 20.0, 0.0, 0);
        let mesh = built_with(&soup, &[[10.0, 0.1, 10.0]]);
        assert!(walk_area(&mesh, pruned) > 300.0);
        assert!(walk_area(&mesh, |p| !pruned(p)) > 300.0);
        // A seed with no height lands on the floor under it.
        let mesh = built_with(&soup, &[[50.0, 0.0, 10.0]]);
        assert_eq!(mesh.seeds_on, 1);
        assert!(mesh
            .polys
            .iter()
            .filter(|p| !pruned(p))
            .all(|p| { mesh.corners[p.first_corner as usize][0] > 30.0 }));
        // A seed well off the mesh counts for nothing, and with nothing seeded nothing is pruned.
        let mesh = built_with(&soup, &[[10.0, 9.0, 10.0]]);
        assert_eq!(mesh.seeds_on, 0);
        assert!(!mesh.polys.iter().any(pruned));
    }

    #[test]
    fn ledges_drop_one_way() {
        let mut soup = plain(&["floor_h"]);
        slab(&mut soup, (0.0, 0.0), 60.0, 0.0, 0);
        slab(&mut soup, (20.0, 20.0), 20.0, 5.0, 0);
        let low = [5.0, 0.1, 5.0];
        let high = [30.0, 5.1, 30.0];
        let mesh = built_with(&soup, &[low, high]);
        assert_ne!(mesh.drops, [] as [[[f32; 3]; 2]; 0]);
        assert!(mesh
            .drops
            .iter()
            .all(|[from, to]| from[1] > 4.5 && to[1] < 0.5));
        assert!(!mesh.polys.iter().any(pruned));
        // Nothing climbs back up.
        let mesh = built_with(&soup, &[low]);
        assert!(walk_area(&mesh, pruned) > 300.0);
    }

    #[test]
    fn ground_the_clients_probe_misses_is_avoided() {
        let mut soup = plain(&["floor_h"]);
        square(&mut soup, 30.0, 0.0, 0);
        soup.groups[0].kind = 2;
        let mesh = built(&soup);
        assert_ne!(mesh.polys, [] as [Poly; 0]);
        assert!(mesh.polys.iter().all(|p| p.flags & AVOIDED != 0));
    }

    // Builds one real zone's navmesh and says how long it took. Runs only where both are set:
    //   SPAWNER_GAME_DIR=... SPAWNER_SQL_DIR=.../Data/sql [SPAWNER_TEST_ZONE=sea0Field01] \
    //   cargo test --release real_navmesh -- --nocapture
    #[test]
    #[allow(
        clippy::print_stdout,
        reason = "reports what it built when run by hand"
    )]
    fn real_navmesh_builds() {
        let (Ok(game), Ok(sql)) = (
            std::env::var("SPAWNER_GAME_DIR"),
            std::env::var("SPAWNER_SQL_DIR"),
        ) else {
            return;
        };
        let name = std::env::var("SPAWNER_TEST_ZONE").unwrap_or("sea0Field01".to_owned());
        let game = std::path::Path::new(&game);
        let job = Job::new(|_| {});
        let catalog = crate::data::load(game, std::path::Path::new(&sql), &job).unwrap();
        let zone = catalog.zones.iter().find(|z| z.name == name).unwrap();
        let layouts: Vec<u32> = zone.layouts.iter().map(|l| l.rid).collect();
        let (soup, _) = crate::zone::collision(game, &layouts, &job).unwrap();
        let started = std::time::Instant::now();
        let s = surfaces(&soup);
        let sorted = started.elapsed();
        let seeds = catalog.zone_seeds(zone.id);
        let mesh = build(&soup.positions, &soup.indices, &s, &seeds, &job)
            .unwrap()
            .unwrap();
        let count = |f: u8| mesh.polys.iter().filter(|p| p.flags & f != 0).count();
        let kept_avoided = |area: u8| {
            mesh.polys
                .iter()
                .filter(|p| p.area == area && p.flags == AVOIDED)
                .count()
        };
        println!(
            "{name}: {} collision triangles in {} groups ({} switched), {} walkable, {} left \
             open, sorted in {sorted:?}; navmesh of {} polygons and {} triangles, {} tiles \
             failed, {} drops, {} pruned, {} avoided ({} reached ground, {} reached water), \
             {} of {} seeds on it, in {:?}",
            s.areas.len(),
            soup.groups.len(),
            soup.groups.iter().filter(|g| g.switched).count(),
            s.areas
                .iter()
                .filter(|&&a| a == GROUND || a == WATER)
                .count(),
            s.areas
                .iter()
                .map(|&a| usize::from(a == SKIP))
                .sum::<usize>(),
            mesh.polys.len(),
            mesh.indices.len() / 3,
            mesh.failed,
            mesh.drops.len(),
            count(PRUNED),
            count(AVOIDED),
            kept_avoided(GROUND),
            kept_avoided(WATER),
            mesh.seeds_on,
            mesh.seeds,
            started.elapsed()
        );
        assert_ne!(mesh.indices, [] as [u32; 0]);
    }
}

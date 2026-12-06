// Joins the tiles into one mesh and works out who can get where, as navgen does after its tiles
// are built: tiles meet at their shared edges (Detour's connectExtLinks), drops off ledges become
// one-way links (lib/src/drops.cpp, FORMATS.md §3.3), and every polygon no seed can reach is
// pruned (lib/src/assemble.cpp, FORMATS.md §2). Seeds are the places people are known to reach:
// spawn points, npcs and zone crossings.

use super::grid::{crossing, distance_xz, height_at, TriGrid, Triangle};
use super::{
    Collision, Grid, Navmesh, Piece, Poly, CELL, CLIMB_M, GROUND, HEIGHT_M, ONE_WAY, PRUNED,
    RADIUS_M, SKIP, WATER,
};
use crate::job::Job;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const NONE: u16 = 0xffff;
const PORTAL: u16 = 0x8000;
// How far into each other two tile edges must reach to meet.
const OVERLAP: f32 = 0.01;

// navgen's drop settings.
const DROP_MIN: f32 = 0.35;
const DROP_MAX: f32 = 40.0;
const DROP_REACH: f32 = 2.0;
const DROP_SPACING: f32 = 1.5;
const DROP_MERGE: f32 = 4.0;
const DROPS_PER_TILE: usize = 64;
// A landing a walk this short reaches is no drop anyone needs.
const LOCAL_WALK: f32 = 12.0;
const INSET: f32 = 0.05;

// A seed counts when it is this close to the mesh.
const SEED_BOX: f32 = 2.0;
const SEED_MAX_DY: f32 = 1.5;

// What lies past a polygon's edge.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Wall,
    // The edge lies on its tile's edge, on side 0 (-x), 1 (+z), 2 (+x) or 3 (-z).
    Portal(u8),
    Poly(u32),
}

struct Polys<'a> {
    mesh: &'a Navmesh,
    grid: &'a Grid,
    sides: Vec<Side>,
    tile: Vec<u32>,
    // Each grid tile's polygons, as a range.
    in_tile: Vec<(u32, u32)>,
    lo: Vec<[f32; 3]>,
    hi: Vec<[f32; 3]>,
}

impl Polys<'_> {
    fn triangles(&self, p: u32) -> impl Iterator<Item = Triangle> + '_ {
        let poly = self.mesh.polys[p as usize];
        let first = poly.first_triangle as usize;
        self.mesh.indices[first * 3..(first + poly.triangles as usize) * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|k| self.mesh.positions[k as usize]))
    }

    fn corners(&self, p: u32) -> &[[f32; 3]] {
        let poly = self.mesh.polys[p as usize];
        let first = poly.first_corner as usize;
        &self.mesh.corners[first..first + poly.corners as usize]
    }

    fn centre(&self, p: u32) -> [f32; 3] {
        let c = self.corners(p);
        let n = c.len().max(1) as f32;
        [0, 1, 2].map(|i| c.iter().map(|v| v[i]).sum::<f32>() / n)
    }

    fn height(&self, p: u32, x: f32, z: f32) -> Option<f32> {
        self.triangles(p).find_map(|t| height_at(&t, x, z, 0.0))
    }

    fn area_xz(&self, p: u32) -> f32 {
        self.triangles(p)
            .map(|[a, b, c]| {
                ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])).abs() * 0.5
            })
            .sum()
    }

    // The polygons whose bounds meet the box from `lo` to `hi`.
    fn in_box(&self, lo: [f32; 3], hi: [f32; 3]) -> impl Iterator<Item = u32> + '_ {
        let g = self.grid;
        let tile = |v: f32, o: f32, last: usize| {
            ((v - o) / g.width).floor().clamp(0.0, last as f32) as usize
        };
        let (x0, x1) = (
            tile(lo[0], g.origin[0], g.across - 1),
            tile(hi[0], g.origin[0], g.across - 1),
        );
        let (z0, z1) = (
            tile(lo[2], g.origin[2], g.down - 1),
            tile(hi[2], g.origin[2], g.down - 1),
        );
        (z0.saturating_sub(1)..=(z1 + 1).min(g.down - 1))
            .flat_map(move |z| {
                (x0.saturating_sub(1)..=(x1 + 1).min(g.across - 1))
                    .map(move |x| self.in_tile[z * g.across + x])
            })
            .flat_map(|(a, b)| a..b)
            .filter(move |&p| {
                let (l, h) = (self.lo[p as usize], self.hi[p as usize]);
                (0..3).all(|i| l[i] <= hi[i] && h[i] >= lo[i])
            })
    }

    // Detour's findNearestPoly: over a polygon, the height off it less a climb; beside one, the
    // distance to its nearest point.
    fn nearest(&self, at: [f32; 3], reach: [f32; 3]) -> Option<(u32, [f32; 3])> {
        let lo = [0, 1, 2].map(|i| at[i] - reach[i]);
        let hi = [0, 1, 2].map(|i| at[i] + reach[i]);
        let mut best: Option<(f32, u32, [f32; 3])> = None;
        for p in self.in_box(lo, hi) {
            let (d, point) = if let Some(h) = self.height(p, at[0], at[2]) {
                let d = ((at[1] - h).abs() - CLIMB_M).max(0.0);
                (d * d, [at[0], h, at[2]])
            } else {
                self.triangles(p)
                    .map(|t| {
                        let q = closest_on_triangle(at, &t);
                        let d = (0..3).map(|i| (at[i] - q[i]).powi(2)).sum::<f32>();
                        (d, q)
                    })
                    .fold((f32::INFINITY, at), |a, b| if b.0 < a.0 { b } else { a })
            };
            if best.is_none_or(|(bd, _, _)| d < bd) {
                best = Some((d, p, point));
            }
        }
        best.map(|(_, p, q)| (p, q))
    }

    // Where a seed lands on the mesh (FORMATS.md §2). A seed at height 0 has no known height and
    // lands on the polygon under it in the group with the most dry ground, highest first; with
    // none under it, on the nearest one within reach.
    fn snap(&self, seed: [f32; 3], group: &[u32], weight: &[f32]) -> Option<u32> {
        let [x, y, z] = seed;
        if y != 0.0 {
            let (p, q) = self.nearest(seed, [SEED_BOX; 3])?;
            return ((q[1] - y).abs() <= SEED_MAX_DY).then_some(p);
        }
        let far = f32::MAX / 4.0;
        let column = self
            .in_box([x, -far, z], [x, far, z])
            .filter_map(|p| Some((p, self.height(p, x, z)?)));
        let best = column.max_by(|a, b| {
            let w = |p: u32| weight[group[p as usize] as usize];
            w(a.0).total_cmp(&w(b.0)).then(a.1.total_cmp(&b.1))
        });
        if let Some((p, _)) = best {
            return Some(p);
        }
        self.in_box(
            [x - SEED_BOX, -far, z - SEED_BOX],
            [x + SEED_BOX, far, z + SEED_BOX],
        )
        .map(|p| {
            let d = self
                .triangles(p)
                .map(|t| distance_xz(&t, x, z))
                .fold(f32::INFINITY, f32::min);
            (p, d)
        })
        .filter(|&(_, d)| d <= SEED_BOX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| p)
    }
}

pub(super) fn join(
    pieces: Vec<(usize, Piece)>,
    grid: &Grid,
    c: &Collision,
    bins: &[Vec<u32>],
    seeds: &[[f32; 3]],
    job: &Job,
) -> Option<Navmesh> {
    let mut mesh = Navmesh::default();
    let mut sides = Vec::new();
    let mut tile = Vec::new();
    let mut in_tile = vec![(0, 0); grid.across * grid.down];
    for (at, piece) in pieces {
        let first_poly = mesh.polys.len() as u32;
        let first_position = mesh.positions.len() as u32;
        let first_triangle = (mesh.indices.len() / 3) as u32;
        let first_corner = mesh.corners.len() as u32;
        mesh.positions.extend(piece.positions);
        mesh.indices
            .extend(piece.indices.iter().map(|k| first_position + k));
        mesh.corners.extend(piece.corners);
        sides.extend(piece.sides.iter().map(|&s| match s {
            NONE => Side::Wall,
            s if s & PORTAL != 0 => Side::Portal((s & 3) as u8),
            s => Side::Poly(first_poly + u32::from(s)),
        }));
        for p in piece.polys {
            mesh.polys.push(Poly {
                first_corner: p.first_corner + first_corner,
                first_triangle: p.first_triangle + first_triangle,
                ..p
            });
            tile.push(at as u32);
        }
        in_tile[at] = (first_poly, mesh.polys.len() as u32);
    }
    let mut polys = Polys {
        mesh: &mesh,
        grid,
        sides,
        tile,
        in_tile,
        lo: Vec::new(),
        hi: Vec::new(),
    };
    (polys.lo, polys.hi) = (0..mesh.polys.len() as u32)
        .map(|p| {
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for v in polys
                .triangles(p)
                .flatten()
                .chain(polys.corners(p).iter().copied())
            {
                for i in 0..3 {
                    lo[i] = lo[i].min(v[i]);
                    hi[i] = hi[i].max(v[i]);
                }
            }
            (lo, hi)
        })
        .unzip();

    let mut links = walks(&polys);
    if job.cancelled() {
        return None;
    }
    let drops = drops(&polys, &links, c, bins, seeds, job)?;
    for d in &drops {
        links[d.from as usize].push(d.to);
    }
    let (flags, seeds_on) = prune(&polys, &links, seeds);
    for (p, f) in mesh.polys.iter_mut().zip(flags) {
        p.flags |= f;
    }
    mesh.drops = drops.iter().map(|d| [d.start, d.land]).collect();
    mesh.seeds = seeds.len();
    mesh.seeds_on = seeds_on;
    Some(mesh)
}

// A polygon edge on its tile's edge.
#[derive(Clone, Copy)]
struct Portal {
    poly: u32,
    side: u8,
    ends: [[f32; 3]; 2],
}

// Links between polygons a walker can cross: their shared edges inside a tile, and edges on
// neighbouring tiles' common border that overlap and are within a climb of each other.
fn walks(polys: &Polys) -> Vec<Vec<u32>> {
    let n = polys.mesh.polys.len();
    let mut links = vec![Vec::new(); n];
    let mut portals: Vec<Vec<Portal>> = vec![Vec::new(); polys.in_tile.len()];
    for p in 0..n as u32 {
        let poly = polys.mesh.polys[p as usize];
        let corners = polys.corners(p);
        for k in 0..corners.len() {
            match polys.sides[(poly.first_corner as usize) + k] {
                Side::Poly(q) => links[p as usize].push(q),
                Side::Portal(side) => portals[polys.tile[p as usize] as usize].push(Portal {
                    poly: p,
                    side,
                    ends: [corners[k], corners[(k + 1) % corners.len()]],
                }),
                Side::Wall => {}
            }
        }
    }
    let g = polys.grid;
    for (t, edges) in portals.iter().enumerate() {
        let (x, z) = (t % g.across, t / g.across);
        // Each pair once: from this tile's +z and +x sides.
        for &Portal {
            poly: p,
            side,
            ends: [a, b],
        } in edges
        {
            let other = match side {
                1 if z + 1 < g.down => t + g.across,
                2 if x + 1 < g.across => t + 1,
                _ => continue,
            };
            let along = if side == 1 { 0 } else { 2 };
            for o in &portals[other] {
                if o.side == (side + 2) % 4 && slabs_meet(a, b, o.ends[0], o.ends[1], along) {
                    links[p as usize].push(o.poly);
                    links[o.poly as usize].push(p);
                }
            }
        }
    }
    for l in &mut links {
        l.sort_unstable();
        l.dedup();
    }
    links
}

// Detour's overlapSlabs: two edges on one line meet when they overlap along it and their heights
// over the overlap cross or come within two climbs.
fn slabs_meet(a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], along: usize) -> bool {
    let order = |p: [f32; 3], q: [f32; 3]| {
        if p[along] <= q[along] {
            ([p[along], p[1]], [q[along], q[1]])
        } else {
            ([q[along], q[1]], [p[along], p[1]])
        }
    };
    let ((a0, a1), (b0, b1)) = (order(a, b), order(c, d));
    let lo = (a0[0] + OVERLAP).max(b0[0] + OVERLAP);
    let hi = (a1[0] - OVERLAP).min(b1[0] - OVERLAP);
    if lo > hi {
        return false;
    }
    let at = |s: [f32; 2], e: [f32; 2], u: f32| {
        let run = e[0] - s[0];
        if run.abs() < 1e-6 {
            s[1]
        } else {
            s[1] + (e[1] - s[1]) * (u - s[0]) / run
        }
    };
    let dmin = at(b0, b1, lo) - at(a0, a1, lo);
    let dmax = at(b0, b1, hi) - at(a0, a1, hi);
    if dmin * dmax < 0.0 {
        return true;
    }
    let reach = (CLIMB_M * 2.0).powi(2);
    dmin * dmin <= reach || dmax * dmax <= reach
}

struct Fall {
    tile: u32,
    from: u32,
    to: u32,
    start: [f32; 3],
    land: [f32; 3],
}

// The collision a drop is tested against near one tile.
struct Near<'a> {
    c: &'a Collision<'a>,
    grid: TriGrid,
}

impl Near<'_> {
    // Is the level move p→q stopped? An invisible wall lets you through from behind.
    fn blocked(&self, p: [f32; 3], q: [f32; 3]) -> bool {
        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let mut near = self.grid.near(
            p[0].min(q[0]),
            p[0].max(q[0]),
            p[2].min(q[2]),
            p[2].max(q[2]),
        );
        near.any(|t| {
            crossing(p, q, &self.c.triangle(t)).is_some_and(|n| {
                let from_behind = n[0] * d[0] + n[1] * d[1] + n[2] * d[2] > 0.0;
                !(self.c.has(t, ONE_WAY) && from_behind)
            })
        })
    }

    // The highest collision under (x, z) between `bottom` and `top`.
    fn under(&self, x: f32, z: f32, top: f32, bottom: f32) -> Option<f32> {
        self.grid
            .near(x, x, z, z)
            .filter_map(|t| height_at(&self.c.triangle(t), x, z, 0.0))
            .filter(|&y| y >= bottom && y <= top)
            .reduce(f32::max)
    }
}

// Drops off ledges (FORMATS.md §3.3): from every outside edge of seeded ground, step out past it
// and look down for walkable mesh, through nothing but invisible walls seen from behind.
fn drops(
    polys: &Polys,
    links: &[Vec<u32>],
    c: &Collision,
    bins: &[Vec<u32>],
    seeds: &[[f32; 3]],
    job: &Job,
) -> Option<Vec<Fall>> {
    let part = parts(links);
    let weight = dry_weight(polys, &part);
    let mut seeded = vec![false; links.len()];
    for &s in seeds {
        if let Some(p) = polys.snap(s, &part, &weight) {
            seeded[part[p as usize] as usize] = true;
        }
    }
    // Without seeds nothing will be pruned, so every part counts.
    if !seeded.contains(&true) {
        seeded.fill(true);
    }
    let ledges = Ledges {
        polys,
        links,
        c,
        bins,
        part: &part,
        seeded: &seeded,
    };
    let work: Vec<usize> = (0..polys.in_tile.len())
        .filter(|&t| polys.in_tile[t].0 < polys.in_tile[t].1)
        .collect();
    let next = AtomicUsize::new(0);
    let found: Mutex<Vec<Fall>> = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut walk = Walk {
                    stamp: vec![0; links.len()],
                    mark: 0,
                };
                let mut out = Vec::new();
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= work.len() || job.cancelled() {
                        break;
                    }
                    ledges.tile(work[k], &mut walk, &mut out);
                }
                if let Ok(mut all) = found.lock() {
                    all.append(&mut out);
                }
            });
        }
    });
    if job.cancelled() {
        return None;
    }
    let mut found = found.into_inner().ok()?;
    found.sort_by(|a, b| {
        (a.tile, a.from)
            .cmp(&(b.tile, b.from))
            .then(a.start[0].total_cmp(&b.start[0]))
            .then(a.start[2].total_cmp(&b.start[2]))
    });
    Some(thin(found, &part))
}

// Parts of the mesh joined by walking either way, each named by a polygon in it.
fn parts(links: &[Vec<u32>]) -> Vec<u32> {
    let mut root: Vec<u32> = (0..links.len() as u32).collect();
    let find = |root: &mut Vec<u32>, mut x: u32| {
        while root[x as usize] != x {
            let up = root[root[x as usize] as usize];
            root[x as usize] = up;
            x = up;
        }
        x
    };
    for (p, l) in links.iter().enumerate() {
        for &q in l {
            let (a, b) = (find(&mut root, p as u32), find(&mut root, q));
            if a != b {
                root[a.max(b) as usize] = a.min(b);
            }
        }
    }
    (0..links.len() as u32)
        .map(|p| find(&mut root, p))
        .collect()
}

// At most one drop every DROP_MERGE metres between the same two parts, and a cap per tile.
fn thin(found: Vec<Fall>, part: &[u32]) -> Vec<Fall> {
    let mut kept: Vec<Fall> = Vec::new();
    let mut taken: HashMap<(u32, u32, i32, i32), Vec<[f32; 3]>> = HashMap::new();
    let mut per_tile: HashMap<u32, usize> = HashMap::new();
    for d in found {
        let pair = (part[d.from as usize], part[d.to as usize]);
        let (cx, cz) = (
            (d.start[0] / DROP_MERGE).floor() as i32,
            (d.start[2] / DROP_MERGE).floor() as i32,
        );
        let close = (-1..=1).any(|dz| {
            (-1..=1).any(|dx| {
                taken
                    .get(&(pair.0, pair.1, cx + dx, cz + dz))
                    .is_some_and(|list| {
                        list.iter().any(|q| {
                            (0..3).map(|i| (q[i] - d.start[i]).powi(2)).sum::<f32>()
                                < DROP_MERGE * DROP_MERGE
                        })
                    })
            })
        });
        let count = per_tile.entry(d.tile).or_default();
        if close || *count >= DROPS_PER_TILE {
            continue;
        }
        *count += 1;
        taken
            .entry((pair.0, pair.1, cx, cz))
            .or_default()
            .push(d.start);
        kept.push(d);
    }
    kept
}

// What one thread marks while it looks for drops.
struct Walk {
    stamp: Vec<u32>,
    mark: u32,
}

struct Ledges<'a> {
    polys: &'a Polys<'a>,
    links: &'a [Vec<u32>],
    c: &'a Collision<'a>,
    bins: &'a [Vec<u32>],
    part: &'a [u32],
    seeded: &'a [bool],
}

impl Ledges<'_> {
    // The collision around tile `t`, out as far as a drop can reach.
    fn near(&self, t: usize) -> Near<'_> {
        let g = self.polys.grid;
        let margin = DROP_REACH + RADIUS_M + 1.0;
        let (x, z) = (t % g.across, t / g.across);
        let x0 = g.origin[0] + x as f32 * g.width - margin;
        let z0 = g.origin[2] + z as f32 * g.width - margin;
        let mut ids: Vec<u32> = Vec::new();
        for zz in z.saturating_sub(1)..=(z + 1).min(g.down - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(g.across - 1) {
                ids.extend(
                    self.bins[zz * g.across + xx]
                        .iter()
                        .filter(|&&t| self.c.area(t) != SKIP),
                );
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let size = g.width + 2.0 * margin;
        Near {
            c: self.c,
            grid: TriGrid::new([x0, z0], [x0 + size, z0 + size], &ids, |t| {
                self.c.triangle(t)
            }),
        }
    }

    fn tile(&self, t: usize, walk: &mut Walk, out: &mut Vec<Fall>) {
        let polys = self.polys;
        let mut near: Option<Near> = None;
        let (first, last) = polys.in_tile[t];
        for p in first..last {
            let poly = polys.mesh.polys[p as usize];
            let corners = polys.corners(p);
            let walls: Vec<usize> = (0..corners.len())
                .filter(|&k| polys.sides[poly.first_corner as usize + k] == Side::Wall)
                .collect();
            if poly.area != GROUND
                || !self.seeded[self.part[p as usize] as usize]
                || walls.is_empty()
            {
                continue;
            }
            let near = near.get_or_insert_with(|| self.near(t));
            let centre = polys.centre(p);
            let mut walked = false;
            for k in walls {
                let (va, vb) = (corners[k], corners[(k + 1) % corners.len()]);
                let (ex, ez) = (vb[0] - va[0], vb[2] - va[2]);
                let len = ex.hypot(ez);
                if len < 1e-3 {
                    continue;
                }
                let (mut nx, mut nz) = (ez / len, -ex / len);
                let (mx, mz) = (f32::midpoint(va[0], vb[0]), f32::midpoint(va[2], vb[2]));
                if nx * (centre[0] - mx) + nz * (centre[2] - mz) > 0.0 {
                    (nx, nz) = (-nx, -nz);
                }
                let samples = ((len / DROP_SPACING + 0.5).floor() as usize).max(1);
                for s in 0..samples {
                    let f = (s as f32 + 0.5) / samples as f32;
                    let mut a = [
                        va[0] + ex * f - nx * INSET,
                        va[1] + (vb[1] - va[1]) * f,
                        va[2] + ez * f - nz * INSET,
                    ];
                    if let Some(h) = polys.height(p, a[0], a[2]) {
                        a[1] = h;
                    }
                    let Some((to, land)) = landing(polys, near, a, (nx, nz)) else {
                        continue;
                    };
                    if !walked {
                        walk.mark += 1;
                        walk_near(polys, self.links, p, centre, walk);
                        walked = true;
                    }
                    if !self.seeded[self.part[to as usize] as usize]
                        || walk.stamp[to as usize] == walk.mark
                    {
                        continue;
                    }
                    out.push(Fall {
                        tile: t as u32,
                        from: p,
                        to,
                        start: a,
                        land,
                    });
                }
            }
        }
    }
}

// Steps out from `a` past the edge and looks down for somewhere to land.
fn landing(
    polys: &Polys,
    near: &Near,
    a: [f32; 3],
    (nx, nz): (f32, f32),
) -> Option<(u32, [f32; 3])> {
    // Body heights the step is tried at: just over a step, the middle, just under the head.
    let heights = [
        CLIMB_M + 0.05,
        f32::midpoint(CLIMB_M, HEIGHT_M),
        HEIGHT_M - 0.05,
    ];
    let reach = DROP_REACH.max(RADIUS_M + 0.2);
    let mut d = RADIUS_M + 0.2;
    while d <= reach + 1e-4 {
        let p = [a[0] + nx * d, a[1], a[2] + nz * d];
        d += CELL;
        if heights
            .iter()
            .any(|&h| near.blocked([a[0], a[1] + h, a[2]], [p[0], a[1] + h, p[2]]))
        {
            return None;
        }
        let Some(hit) = near.under(p[0], p[2], a[1] + CLIMB_M, a[1] - DROP_MAX - CLIMB_M) else {
            continue;
        };
        let fall = a[1] - hit;
        // Ground at the same level with no mesh, such as a strip behind a fence.
        if fall < DROP_MIN - CLIMB_M {
            continue;
        }
        if fall > DROP_MAX + CLIMB_M {
            return None;
        }
        let reach_y = CLIMB_M + 0.25;
        let best = polys
            .in_box(
                [p[0] - 0.05, hit - reach_y, p[2] - 0.05],
                [p[0] + 0.05, hit + reach_y, p[2] + 0.05],
            )
            .filter_map(|q| {
                let h = polys.height(q, p[0], p[2])?;
                ((h - hit).abs() <= CLIMB_M).then_some((q, h))
            })
            .min_by(|x, y| (x.1 - hit).abs().total_cmp(&(y.1 - hit).abs()));
        let Some((q, h)) = best else {
            continue;
        };
        let fall = a[1] - h;
        if polys.mesh.polys[q as usize].area != GROUND || !(DROP_MIN..=DROP_MAX).contains(&fall) {
            return None;
        }
        return Some((q, [p[0], h, p[2]]));
    }
    None
}

// Marks with `mark` every polygon a walk from `from` reaches without going LOCAL_WALK from `centre`.
fn walk_near(polys: &Polys, links: &[Vec<u32>], from: u32, centre: [f32; 3], walk: &mut Walk) {
    let (stamp, mark) = (&mut walk.stamp, walk.mark);
    stamp[from as usize] = mark;
    let mut queue = VecDeque::from([from]);
    while let Some(p) = queue.pop_front() {
        for &q in &links[p as usize] {
            if stamp[q as usize] == mark {
                continue;
            }
            let c = polys.centre(q);
            if (c[0] - centre[0]).hypot(c[2] - centre[2]) > LOCAL_WALK {
                continue;
            }
            stamp[q as usize] = mark;
            queue.push_back(q);
        }
    }
}

// How much dry ground each group holds, water counting a thousandth, so a seed over land never
// lands on the sea under it.
fn dry_weight(polys: &Polys, group: &[u32]) -> Vec<f32> {
    let mut weight = vec![0.0; group.len()];
    for (p, &g) in group.iter().enumerate() {
        let a = polys.area_xz(p as u32);
        weight[g as usize] += if polys.mesh.polys[p].area == WATER {
            a / 1000.0
        } else {
            a
        };
    }
    weight
}

// Prunes what no seed reaches, following links in their direction. Returns each polygon's new
// flags and how many seeds landed on the mesh. With none landed nothing is pruned.
fn prune(polys: &Polys, links: &[Vec<u32>], seeds: &[[f32; 3]]) -> (Vec<u8>, usize) {
    let n = links.len();
    let islands = islands(links);
    let weight = dry_weight(polys, &islands);
    let mut reached = vec![false; n];
    let mut queue = VecDeque::new();
    let mut on = 0;
    for &s in seeds {
        let Some(p) = polys.snap(s, &islands, &weight) else {
            continue;
        };
        on += 1;
        if !reached[p as usize] {
            reached[p as usize] = true;
            queue.push_back(p);
        }
    }
    while let Some(p) = queue.pop_front() {
        for &q in &links[p as usize] {
            if !reached[q as usize] {
                reached[q as usize] = true;
                queue.push_back(q);
            }
        }
    }
    let flags = reached
        .iter()
        .map(|&r| if r || on == 0 { 0 } else { PRUNED })
        .collect();
    (flags, on)
}

// Strongly connected parts (Tarjan, without recursion), numbered by their lowest polygon.
fn islands(links: &[Vec<u32>]) -> Vec<u32> {
    const UNSEEN: u32 = u32::MAX;
    let n = links.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut part = vec![UNSEEN; n];
    let mut calls: Vec<(u32, usize)> = Vec::new();
    let (mut counter, mut parts) = (0u32, 0u32);
    for s in 0..n as u32 {
        if index[s as usize] != UNSEEN {
            continue;
        }
        index[s as usize] = counter;
        low[s as usize] = counter;
        counter += 1;
        stack.push(s);
        on_stack[s as usize] = true;
        calls.push((s, 0));
        while let Some(&mut (v, ref mut e)) = calls.last_mut() {
            let edges = &links[v as usize];
            let mut down = None;
            while *e < edges.len() {
                let w = edges[*e];
                *e += 1;
                if index[w as usize] == UNSEEN {
                    down = Some(w);
                    break;
                } else if on_stack[w as usize] {
                    low[v as usize] = low[v as usize].min(index[w as usize]);
                }
            }
            if let Some(w) = down {
                index[w as usize] = counter;
                low[w as usize] = counter;
                counter += 1;
                stack.push(w);
                on_stack[w as usize] = true;
                calls.push((w, 0));
                continue;
            }
            if low[v as usize] == index[v as usize] {
                while let Some(w) = stack.pop() {
                    on_stack[w as usize] = false;
                    part[w as usize] = parts;
                    if w == v {
                        break;
                    }
                }
                parts += 1;
            }
            calls.pop();
            if let Some(&(u, _)) = calls.last() {
                low[u as usize] = low[u as usize].min(low[v as usize]);
            }
        }
    }
    let mut renumber = vec![UNSEEN; parts as usize];
    let mut next = 0;
    for p in &mut part {
        let r = &mut renumber[*p as usize];
        if *r == UNSEEN {
            *r = next;
            next += 1;
        }
        *p = *r;
    }
    part
}

// Real-Time Collision Detection, 5.1.5.
fn closest_on_triangle(p: [f32; 3], t: &Triangle) -> [f32; 3] {
    let sub = |u: [f32; 3], v: [f32; 3]| [u[0] - v[0], u[1] - v[1], u[2] - v[2]];
    let dot = |u: [f32; 3], v: [f32; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let along =
        |o: [f32; 3], d: [f32; 3], s: f32| [o[0] + d[0] * s, o[1] + d[1] * s, o[2] + d[2] * s];
    let [a, b, c] = *t;
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return along(a, ab, d1 / (d1 - d3));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return along(a, ac, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return along(b, sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    [0, 1, 2].map(|i| a[i] + ab[i] * v + ac[i] * w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn islands_follow_links_one_way() {
        // 0 ⇄ 1 → 2 ⇄ 3, and 4 alone.
        let links = vec![vec![1], vec![0, 2], vec![3], vec![2], vec![]];
        let parts = islands(&links);
        assert_eq!(parts[0], parts[1]);
        assert_eq!(parts[2], parts[3]);
        assert_ne!(parts[0], parts[2]);
        assert_ne!(parts[4], parts[0]);
        assert_eq!(parts[0], 0, "numbered by their lowest member");
    }

    #[test]
    fn edges_meet_when_they_overlap_within_a_climb() {
        let e = |x0: f32, y0: f32, x1: f32, y1: f32| ([x0, y0, 0.0], [x1, y1, 0.0]);
        let (a, b) = e(0.0, 1.0, 4.0, 1.0);
        let (c, d) = e(2.0, 1.2, 6.0, 1.2);
        assert!(slabs_meet(a, b, c, d, 0));
        let (c, d) = e(2.0, 3.0, 6.0, 3.0);
        assert!(!slabs_meet(a, b, c, d, 0), "too far above");
        let (c, d) = e(4.5, 1.0, 6.0, 1.0);
        assert!(!slabs_meet(a, b, c, d, 0), "no overlap");
        let (c, d) = e(6.0, 3.0, 2.0, -1.0);
        assert!(
            slabs_meet(a, b, c, d, 0),
            "crossing, given either way round"
        );
    }

    #[test]
    fn closest_points_on_a_triangle() {
        let t = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 0.0, 4.0]];
        let near = |p: [f32; 3], want: [f32; 3]| {
            let got = closest_on_triangle(p, &t);
            assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-6), "{got:?}");
        };
        near([1.0, 3.0, 1.0], [1.0, 0.0, 1.0]);
        near([-1.0, 0.0, -1.0], [0.0, 0.0, 0.0]);
        near([2.0, 0.0, -3.0], [2.0, 0.0, 0.0]);
    }
}

// A zone as the game draws it: every placed part with its mesh, its material's own programs,
// its settings and its textures, read from the game folder and made ready for the GPU.

pub mod cache;

use crate::job::{Job, Step};
use crate::xiv::collision::{self, Soup};
use crate::xiv::model::{self, Attribute, Packing, Surface};
use crate::xiv::shader::{self, Semantic};
use crate::xiv::texture::{self, Format};
use crate::xiv::weather::{self, Light, Weather};
use crate::xiv::{layout::Layout, resource_path, sedb, timeline};
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

// Biggest file the loader will read whole. The largest layout is about 10 MB.
const MAX_FILE_BYTES: u64 = 256 << 20;
const MAX_TEXTURE_BYTES: usize = 768 << 20;
const MAX_PARTS: usize = 20_000;
const MAX_SHADERS: usize = 512;
// The biggest field has about a million collision triangles.
const MAX_COLLISION_TRIANGLES: usize = 8 << 20;
// Mid-morning: the sun is high, but still lights the sides of things.
const HOUR: f32 = 10.0;

// The three rows of a placement's matrix, as the vertex programs read them.
pub const PLACEMENT: [Semantic; 3] = [
    Semantic {
        usage: shader::BLEND_INDICES,
        index: 0,
    },
    Semantic {
        usage: shader::TEXCOORD,
        index: 6,
    },
    Semantic {
        usage: shader::TEXCOORD,
        index: 7,
    },
];

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    // 1, or 6 for a cube.
    pub faces: u32,
    // How many sizes of each face `data` holds, largest first, each half the one before. The
    // faces follow one another.
    pub levels: u32,
    pub data: Vec<u8>,
}

// One compiled pair of programs together with the vertex layout it was built for.
pub struct Shader {
    pub source: String,
    pub stride: usize,
    // Location, packing and offset of each mesh value the vertex program reads.
    pub mesh_inputs: Vec<(u32, Packing, usize)>,
    // Locations of the three placement rows, where the program reads them.
    pub placement_inputs: [Option<u32>; 3],
    pub textures: usize,
}

pub struct Part {
    pub shader: usize,
    pub surface: Surface,
    pub vertices: Vec<u8>,
    pub indices: Vec<u16>,
    // Which of the zone's placement lists says where this part stands.
    pub placements: usize,
    pub constants: Vec<[f32; 4]>,
    // Index into the zone's images for each of the shader's textures.
    pub textures: Vec<Option<usize>>,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub placements: usize,
    pub models: usize,
    pub missing: usize,
    pub skipped: usize,
    pub triangles: usize,
}

// `T` is what an image became when it was handed off: on the GPU, it is the uploaded texture.
pub struct Zone<T> {
    pub parts: Vec<Part>,
    pub shaders: Vec<Shader>,
    pub images: Vec<T>,
    // One list per model: the matrix rows of every place it stands.
    pub placements: Vec<Vec<[[f32; 4]; 3]>>,
    // A sphere around each of those places, in world space: its centre and radius.
    pub spheres: Vec<Vec<[f32; 4]>>,
    // The weather's light at the hour shown, and its environment map (a cube) among `images`.
    pub light: Light,
    pub env: Option<usize>,
    pub stats: Stats,
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let name = path.display();
    let size = std::fs::metadata(path)
        .map_err(|e| format!("{name}: {e}"))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(format!("{name} is too big to be what it should be"));
    }
    std::fs::read(path).map_err(|e| format!("{name}: {e}"))
}

#[derive(PartialEq, Eq, Hash)]
struct ShaderKey {
    vs: u64,
    ps: u64,
    stride: usize,
    attributes: Vec<Attribute>,
}

struct Loader<'a, T> {
    game: &'a Path,
    zone: Zone<T>,
    // Each image is handed off as soon as it is read, so the zone never holds them all at once.
    upload: &'a mut dyn FnMut(Image) -> T,
    faces: Vec<u32>,
    shaders: HashMap<ShaderKey, Option<(usize, shader::Wgsl)>>,
    images: HashMap<u32, Option<usize>>,
    image_bytes: usize,
}

impl<T> Loader<'_, T> {
    fn image(&mut self, id: u32) -> Option<usize> {
        if let Some(known) = self.images.get(&id) {
            return *known;
        }
        let loaded = (|| {
            let bytes = read(&resource_path(self.game, id)).ok()?;
            let res = sedb::parse(&bytes).ok()?;
            let t = texture::first(&res)?;
            let data = t.levels.concat();
            if self.image_bytes + data.len() > MAX_TEXTURE_BYTES {
                return None;
            }
            Some(Image {
                width: t.width,
                height: t.height,
                format: t.format,
                faces: t.faces as u32,
                levels: (t.levels.len() / t.faces) as u32,
                data,
            })
        })();
        let index = loaded.map(|image| {
            self.image_bytes += image.data.len();
            self.faces.push(image.faces);
            self.zone.images.push((self.upload)(image));
            self.zone.images.len() - 1
        });
        self.images.insert(id, index);
        index
    }

    fn shader(&mut self, mesh: &model::Mesh, material: &model::Material) -> Option<usize> {
        let (vs, ps) = material.programs.as_ref()?;
        let key = ShaderKey {
            vs: vs.hash,
            ps: ps.hash,
            stride: mesh.stride,
            attributes: mesh.attributes.clone(),
        };
        if !self.shaders.contains_key(&key) {
            let built = (self.zone.shaders.len() < MAX_SHADERS)
                .then(|| {
                    let has = |s: Semantic| {
                        PLACEMENT.contains(&s) || mesh.attributes.iter().any(|a| a.semantic == s)
                    };
                    shader::translate(vs, ps, &has).ok()
                })
                .flatten()
                .map(|wgsl| {
                    let find = |s: Semantic| {
                        wgsl.inputs
                            .iter()
                            .find(|i| i.semantic == s)
                            .map(|i| i.location)
                    };
                    self.zone.shaders.push(Shader {
                        source: wgsl.source.clone(),
                        stride: mesh.stride,
                        mesh_inputs: mesh
                            .attributes
                            .iter()
                            .filter_map(|a| Some((find(a.semantic)?, a.packing, a.offset)))
                            .collect(),
                        placement_inputs: PLACEMENT.map(find),
                        textures: wgsl.textures.len(),
                    });
                    (self.zone.shaders.len() - 1, wgsl)
                });
            self.shaders.insert(key, built);
            return self.shader(mesh, material);
        }
        self.shaders.get(&key)?.as_ref().map(|(i, _)| *i)
    }

    // The clear-weather sky of the region `layout` belongs to.
    fn weather(&mut self, layout: u32) -> Option<()> {
        let table = read(&resource_path(self.game, weather::REGION_TABLE)).ok()?;
        let id = weather::weather_layout(&table, layout)?;
        let bytes = read(&resource_path(self.game, id)).ok()?;
        let layout = Layout::parse(&bytes).ok()?;
        let weather = Weather::read(&timeline::parse(layout.timeline(weather::OUTDOOR)?)?);
        self.zone.light = weather.at(HOUR);
        let name = weather.env_map(HOUR)?;
        self.zone.env = self
            .image(layout.env_map(name)?)
            .filter(|&i| self.faces.get(i) == Some(&6));
        Some(())
    }

    fn model(&mut self, id: u32, placed: &[Mat4], textures: &HashMap<String, u32>) {
        let Ok(bytes) = read(&resource_path(self.game, id)) else {
            self.zone.stats.missing += 1;
            return;
        };
        let Ok(res) = sedb::parse(&bytes) else {
            self.zone.stats.missing += 1;
            return;
        };
        let mut model = model::parse(&res);
        let meshes = std::mem::take(&mut model.meshes);
        self.zone.stats.models += 1;
        let rows = placed
            .iter()
            .map(|m| [0, 1, 2].map(|row| m.row(row).to_array()))
            .collect();
        self.zone.placements.push(rows);
        let (lo, hi) = meshes
            .iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), m| {
                (lo.min(m.bounds[0].into()), hi.max(m.bounds[1].into()))
            });
        let spheres = placed.iter().map(|m| sphere(m, lo, hi)).collect();
        self.zone.spheres.push(spheres);
        let placements = self.zone.placements.len() - 1;
        for mesh in meshes {
            // "toumei" (transparent) materials are invisible helpers.
            let material = model
                .material(&mesh.material)
                .filter(|m| !m.name.to_lowercase().contains("toumei"));
            let shader = material.and_then(|m| self.shader(&mesh, m));
            let (Some(material), Some(shader)) = (material, shader) else {
                self.zone.stats.skipped += 1;
                continue;
            };
            if self.zone.parts.len() >= MAX_PARTS {
                self.zone.stats.skipped += 1;
                continue;
            }
            let key = self.shaders.iter().find_map(|(_, v)| {
                v.as_ref()
                    .filter(|(i, _)| *i == shader)
                    .map(|(_, w)| (w.constants.clone(), w.textures.clone(), w.constant_len()))
            });
            let Some((names, samplers, len)) = key else {
                continue;
            };
            // One more than the material's own: see the end of `shader::translate`.
            let mut constants = vec![[0.0; 4]; len + 1];
            let solid = if material.surface.blends() { 0.0 } else { 1.0 };
            constants[len] = [material.cutoff, solid, 0.0, 0.0];
            let mut at = 0;
            for (name, count) in &names {
                let value = match name.as_str() {
                    "ModelBBoxScale" => Some([mesh.scale[0], mesh.scale[1], mesh.scale[2], 0.0]),
                    "ModelBBoxOffSet" => {
                        Some([mesh.offset[0], mesh.offset[1], mesh.offset[2], 0.0])
                    }
                    _ => material.params.iter().find(|p| &p.0 == name).map(|p| p.1),
                };
                if let Some(value) = value {
                    constants[at] = value;
                }
                at += count;
            }
            let images = samplers
                .iter()
                .map(|sampler| {
                    let name = &material.textures.iter().find(|t| &t.0 == sampler)?.1;
                    self.image(*textures.get(name)?)
                })
                .collect();
            self.zone.stats.triangles += mesh.indices.len() / 3 * placed.len();
            self.zone.parts.push(Part {
                shader,
                surface: material.surface,
                vertices: mesh.vertices,
                indices: mesh.indices,
                placements,
                constants,
                textures: images,
            });
        }
    }
}

// The sphere around box `lo`..`hi` once placed by `m`. One that is always seen when the box
// is empty.
fn sphere(m: &Mat4, lo: Vec3, hi: Vec3) -> [f32; 4] {
    if !lo.cmple(hi).all() {
        return [0.0, 0.0, 0.0, f32::INFINITY];
    }
    let stretch = [m.x_axis, m.y_axis, m.z_axis]
        .map(|a| a.truncate().length())
        .into_iter()
        .fold(0.0, f32::max);
    let centre = m.transform_point3((lo + hi) / 2.0);
    let radius = (hi - lo).length() / 2.0 * stretch;
    [centre.x, centre.y, centre.z, radius]
}

pub const STOPPED: &str = "Stopped";

// Raise when `collision` or `navmesh::surfaces` would give something else for the same files.
// What is kept on disk from them is found by a key this is part of.
const READING: u32 = 1;

// The game files a zone's collision was read from, each with its length and when it last
// changed. What is worked out from the collision is kept in the cache folder for as long as
// these stay the same.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Sources {
    game: PathBuf,
    layouts: Vec<u32>,
    files: Vec<Stamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Stamp {
    id: u32,
    // Both are zero for a file that isn't there, so one that turns up later counts as a change.
    len: u64,
    changed: u128,
}

impl Sources {
    fn new(game: &Path, layouts: &[u32]) -> Sources {
        Sources {
            game: game.to_owned(),
            layouts: layouts.to_vec(),
            files: Vec::new(),
        }
    }

    fn add(&mut self, id: u32) {
        let meta = std::fs::metadata(resource_path(&self.game, id)).ok();
        let changed = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let len = meta.map_or(0, |m| m.len());
        self.files.push(Stamp { id, len, changed });
    }

    pub fn key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        READING.hash(&mut h);
        self.hash(&mut h);
        h.finish()
    }

    // Whether every file is still as it was.
    fn fresh(&self) -> bool {
        let mut now = Sources::new(&self.game, &self.layouts);
        for file in &self.files {
            now.add(file.id);
        }
        now == *self
    }
}

// Everything solid a zone's layouts place, in world space: ground, walls, invisible walls and
// water, and the files it came from. Each shape file is read once, however often it is placed.
pub fn collision(game: &Path, layouts: &[u32], job: &Job) -> Result<(Soup, Sources), String> {
    let mut soup = Soup::default();
    let mut sources = Sources::new(game, layouts);
    let mut shapes: HashMap<u32, Option<collision::Shape>> = HashMap::new();
    let mut groups: HashMap<collision::Group, u32> = HashMap::new();
    for &id in layouts {
        sources.add(id);
        let bytes = read(&resource_path(game, id))?;
        let layout = Layout::parse(&bytes)?;
        let placed = layout.shapes();
        let total = placed.len();
        for (n, shape) in placed.into_iter().enumerate() {
            if job.cancelled() {
                return Err(STOPPED.to_owned());
            }
            if n % 256 == 0 {
                job.count(Step::Collision, n, total);
            }
            let file = shapes.entry(shape.file).or_insert_with(|| {
                sources.add(shape.file);
                let bytes = read(&resource_path(game, shape.file)).ok()?;
                collision::parse(&bytes).ok()
            });
            let Some(file) = file else {
                continue;
            };
            if soup.indices.len() / 3 + file.triangles.len() > MAX_COLLISION_TRIANGLES {
                return Err("the zone's collision is too big to be what it should be".to_owned());
            }
            let key = collision::Group {
                object: shape.name,
                kind: shape.kind,
                file: shape.file,
                switched: shape.switched,
            };
            let next = soup.groups.len() as u32;
            let group = *groups.entry(key.clone()).or_insert_with(|| {
                soup.groups.push(key);
                next
            });
            soup.add(file, shape.matrix, group);
        }
    }
    if soup.indices.is_empty() {
        return Err("the zone's layouts place no collision".to_owned());
    }
    Ok((soup, sources))
}

// Reads everything a zone's layouts place, telling `job` how far it has got. Stops with
// `STOPPED` once the job is cancelled.
pub fn load<T>(
    game: &Path,
    layouts: &[u32],
    job: &Job,
    upload: &mut dyn FnMut(Image) -> T,
) -> Result<Zone<T>, String> {
    let mut loader = Loader {
        game,
        zone: Zone {
            parts: Vec::new(),
            shaders: Vec::new(),
            images: Vec::new(),
            placements: Vec::new(),
            spheres: Vec::new(),
            light: Light::default(),
            env: None,
            stats: Stats::default(),
        },
        upload,
        faces: Vec::new(),
        shaders: HashMap::new(),
        images: HashMap::new(),
        image_bytes: 0,
    };
    let mut models: Vec<(u32, Vec<Mat4>, usize)> = Vec::new();
    let mut index: HashMap<u32, usize> = HashMap::new();
    let mut texture_maps = Vec::new();
    job.step(Step::Layout);
    for &id in layouts {
        if job.cancelled() {
            return Err(STOPPED.to_owned());
        }
        let bytes = read(&resource_path(game, id))?;
        let layout = Layout::parse(&bytes)?;
        texture_maps.push(layout.textures());
        for p in layout.placements() {
            let at = *index.entry(p.model).or_insert_with(|| {
                models.push((p.model, Vec::new(), texture_maps.len() - 1));
                models.len() - 1
            });
            models[at].1.push(p.matrix);
            loader.zone.stats.placements += 1;
        }
    }
    if let Some(&first) = layouts.first() {
        job.step(Step::Sky);
        loader.weather(first);
    }
    let total = models.len();
    for (n, (id, placed, map)) in models.into_iter().enumerate() {
        if job.cancelled() {
            return Err(STOPPED.to_owned());
        }
        if n % 16 == 0 {
            job.count(Step::Parts, n, total);
        }
        loader.model(id, &placed, &texture_maps[map]);
    }
    // In layer order; within a layer, parts that share a program follow one another.
    loader
        .zone
        .parts
        .sort_by_key(|p| (p.surface.layer, p.shader));
    Ok(loader.zone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui_wgpu::wgpu::naga;

    #[test]
    fn a_placed_box_has_a_sphere_that_moves_and_grows_with_it() {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(1.0, 3.0, 1.0),
            glam::Quat::from_rotation_y(1.0),
            Vec3::new(10.0, 0.0, 0.0),
        );
        let [x, y, z, r] = sphere(&m, Vec3::splat(-1.0), Vec3::splat(1.0));
        assert!((Vec3::new(x, y, z) - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-5);
        assert!((r - 3.0f32.sqrt() * 3.0).abs() < 1e-5);
        let empty = sphere(&m, Vec3::INFINITY, Vec3::NEG_INFINITY);
        assert!(empty[3].is_infinite());
    }

    // Compares a real zone's collision with its navgen export. Runs only where both are set:
    //   SPAWNER_GAME_DIR=... SPAWNER_TEST_LAYOUT=0x29d90003 \
    //   SPAWNER_TEST_OBJ=../collision/sea0Field01.obj cargo test real_collision -- --nocapture
    #[test]
    #[allow(
        clippy::print_stdout,
        reason = "reports what it found when run by hand"
    )]
    fn real_collision_matches_the_export() {
        let (Ok(game), Ok(layout), Ok(obj)) = (
            std::env::var("SPAWNER_GAME_DIR"),
            std::env::var("SPAWNER_TEST_LAYOUT"),
            std::env::var("SPAWNER_TEST_OBJ"),
        ) else {
            return;
        };
        let ids: Vec<u32> = layout
            .split(',')
            .map(|l| u32::from_str_radix(l.trim_start_matches("0x"), 16).unwrap())
            .collect();
        let (soup, _) = collision(Path::new(&game), &ids, &Job::new(|_| {})).unwrap();
        let text = std::fs::read_to_string(obj).unwrap();
        let points: Vec<[f32; 3]> = text
            .lines()
            .filter_map(|l| l.strip_prefix("v "))
            .map(|l| {
                let v: Vec<f32> = l.split(' ').map(|f| f.parse().unwrap()).collect();
                [v[0], v[1], v[2]]
            })
            .collect();
        let faces = text.lines().filter(|l| l.starts_with("f ")).count();
        println!(
            "{} points, {} triangles; export {} points, {faces} triangles",
            soup.positions.len(),
            soup.indices.len() / 3,
            points.len()
        );
        assert_eq!(soup.indices.len() / 3, faces);
        assert_eq!(soup.positions.len(), points.len());
        let worst = soup
            .positions
            .iter()
            .zip(&points)
            .map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max))
            .fold(0.0, f32::max);
        println!("largest difference {worst}");
        assert!(worst < 0.01);
    }

    #[test]
    fn sources_change_when_a_file_does() {
        let dir = std::env::temp_dir().join(format!("spawner-sources-{}", std::process::id()));
        let game = dir.join("game");
        let write = |game: &Path, id: u32, bytes: &[u8]| {
            let file = resource_path(game, id);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, bytes).unwrap();
        };
        let stamped = |game: &Path, layouts: &[u32]| {
            let mut s = Sources::new(game, layouts);
            s.add(1);
            s.add(2);
            s
        };
        let key = |game: &Path| stamped(game, &[1]).key();
        write(&game, 1, b"shape");
        let first = key(&game);
        assert_eq!(first, key(&game));

        write(&game, 1, b"longer shape");
        let longer = key(&game);
        assert_ne!(first, longer);

        let later = std::time::SystemTime::now() + std::time::Duration::from_mins(1);
        std::fs::File::options()
            .append(true)
            .open(resource_path(&game, 1))
            .unwrap()
            .set_modified(later)
            .unwrap();
        let touched = key(&game);
        assert_ne!(longer, touched, "the same length at a later time");

        write(&game, 2, b"");
        assert_ne!(touched, key(&game), "a missing file that turned up");

        let mut elsewhere = stamped(&game, &[1]);
        elsewhere.game = dir.join("other");
        assert_ne!(elsewhere.key(), key(&game), "another game folder");
        assert_ne!(stamped(&game, &[1, 2]).key(), key(&game), "other layouts");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cancelled_load_stops_before_reading() {
        let job = Job::new(|_| {});
        job.cancel();
        let got = load(Path::new("/no/such/game"), &[1], &job, &mut |_| ());
        assert_eq!(got.err().as_deref(), Some(STOPPED));
    }

    // Checks every program of a real zone. Runs only where a game folder is set, for example:
    //   SPAWNER_GAME_DIR=... SPAWNER_TEST_LAYOUT=0x29d90003 cargo test real_zone -- --nocapture
    #[test]
    #[allow(
        clippy::print_stdout,
        reason = "reports what it found when run by hand"
    )]
    fn real_zone_programs_translate() {
        let (Ok(game), Ok(layout)) = (
            std::env::var("SPAWNER_GAME_DIR"),
            std::env::var("SPAWNER_TEST_LAYOUT"),
        ) else {
            return;
        };
        let id = u32::from_str_radix(layout.trim_start_matches("0x"), 16).unwrap();
        let mut image_bytes = 0;
        let zone = load(Path::new(&game), &[id], &Job::new(|_| {}), &mut |image| {
            image_bytes += image.data.len();
        })
        .unwrap();
        println!(
            "{:?}: {} parts, {} shaders, {} images",
            zone.stats,
            zone.parts.len(),
            zone.shaders.len(),
            zone.images.len()
        );
        let unbound = zone
            .parts
            .iter()
            .map(|p| p.textures.iter().filter(|t| t.is_none()).count())
            .sum::<usize>();
        let bound = zone.parts.iter().map(|p| p.textures.len()).sum::<usize>();
        println!("{unbound} of {bound} texture slots have no image");
        let mesh_bytes: usize = zone
            .parts
            .iter()
            .map(|p| p.vertices.len() + p.indices.len() * 2)
            .sum();
        println!(
            "meshes {} MB, images {} MB",
            mesh_bytes >> 20,
            image_bytes >> 20
        );
        println!("light {:?}, environment map {:?}", zone.light, zone.env);
        let mut bad = 0;
        for (i, s) in zone.shaders.iter().enumerate() {
            let checked = naga::front::wgsl::parse_str(&s.source)
                .map_err(|e| e.emit_to_string(&s.source))
                .and_then(|module| {
                    naga::valid::Validator::new(
                        naga::valid::ValidationFlags::all(),
                        naga::valid::Capabilities::all(),
                    )
                    .validate(&module)
                    .map_err(|e| format!("{e:?}"))
                });
            if let Err(e) = checked {
                bad += 1;
                if bad == 1 {
                    println!("shader {i}:\n{e}\n{}", s.source);
                }
            }
        }
        assert_eq!(
            bad,
            0,
            "{bad} of {} programs are not valid",
            zone.shaders.len()
        );
        assert!(zone.stats.models > 0);
    }
}

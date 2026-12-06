// The editor: what is open, what is selected, and every change that can be made to it.

mod dialogs;
mod overlay;
mod panels;
mod picker;
mod scene;
mod viewport;

use crate::camera::{Camera, Pose};
use crate::data::{ActorClass, Catalog, Zone};
use crate::gfx::{Fill, Gfx, NavVertex};
use crate::ground::Ground;
use crate::job::{Job, Status, Step};
use crate::list::{Order, Show};
use crate::navmesh::Floor;
use crate::pick::{self, Target};
use crate::regions::{centroid, Doc, Region};
use crate::settings::{self, Settings};
use crate::theme::{self, motion};
use crate::under::Handle;
use crate::zonegfx::{Kit, Scene};
use eframe::egui_wgpu::RenderState;
use egui::{Align2, CornerRadius, Key, Margin, Rect, RichText, Stroke, Ui};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

const HANDLE_PX: f32 = 10.0;
const UNDO_STEPS: usize = 100;
// Region files are under 1 MB.
const MAX_REGION_BYTES: u64 = 64 << 20;
const MOD: &str = if cfg!(target_os = "macos") {
    "Cmd+"
} else {
    "Ctrl+"
};

// What the app remembers between runs besides its folders.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
struct Prefs {
    zone: u32,
    legacy: bool,
    navmesh: bool,
    speed: f32,
    reduce_motion: bool,
    order: Order,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            zone: 0,
            legacy: false,
            navmesh: true,
            speed: 25.0,
            reduce_motion: false,
            order: Order::ByClass,
        }
    }
}

impl Prefs {
    fn file() -> std::path::PathBuf {
        settings::file().with_file_name("state.json")
    }

    fn load() -> Prefs {
        std::fs::read_to_string(Self::file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    // Best effort: losing the last zone or fly speed is not worth an error on screen.
    fn save(&self) {
        let file = Self::file();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(file, json);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Draw,
}

enum Drag {
    Vertex { id: String, index: usize },
    Move { id: String, last: [f64; 2] },
}

// Something to do once the person has agreed to lose unsaved changes.
#[derive(Clone)]
enum Pending {
    Zone(u32),
    Quit,
    SaveSettings(Settings),
}

struct Confirm {
    title: &'static str,
    body: String,
    action: &'static str,
    then: Pending,
}

// Where the open regions came from.
#[derive(Clone, Copy, PartialEq)]
enum Origin {
    // The zone's region file, or nowhere when it has none and nothing to make regions from.
    File,
    // The legacy spawn points. No file holds the regions until they are saved.
    Legacy,
}

// A region laid on the ground, kept until its outline or heights change.
struct Draped {
    polygon: Vec<[f64; 2]>,
    band: Option<[f64; 2]>,
    fill: Option<Fill>,
    outline: Vec<[f32; 3]>,
}

// The camera on its way to a new place.
struct Flight {
    from: Pose,
    to: Pose,
    // Set on the first frame it is drawn.
    start: Option<f64>,
}

// What the loader thread reports. Each carries the number of the load it is about, since the
// person may have moved on to another zone, or come back to this one with a new load.
enum Msg {
    Ground(u64, Result<Opened, String>),
    Progress(u64, Status),
    Catalog(u64, Result<Catalog, String>),
    Drawn(u64, Result<Scene, String>),
    // The last message of a zone load.
    Navmesh(u64, Result<Walkable, String>),
    // How many bytes of each kind the cache folder holds, and what went wrong clearing it. Not
    // part of a load.
    Caches([u64; 3], Option<String>),
}

// A zone's collision and regions, the first thing a load has to show.
struct Opened {
    ground: Arc<Ground>,
    doc: Doc,
    // The zone has no region file: its regions were made from its legacy spawn points.
    made: bool,
}

// The navmesh as it is drawn: what can be reached, with water and the ground monsters avoid
// told apart. Also how much of it went wrong.
struct Walkable {
    vertices: Vec<NavVertex>,
    indices: Vec<u32>,
    floor: Floor,
    failed: usize,
    seeds: usize,
    seeds_on: usize,
}

impl Walkable {
    fn new(mesh: &crate::navmesh::Navmesh) -> Walkable {
        use crate::navmesh::{AVOIDED, PRUNED, WATER};
        let color = |c: egui::Color32, alpha: f32| [c.r(), c.g(), c.b(), (alpha * 255.0) as u8];
        let (ground, water, avoided) = (
            color(theme::ACCENT, 0.22),
            color(theme::LINK, 0.3),
            color(theme::DANGER, 0.3),
        );
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut seen: HashMap<u32, u32> = HashMap::new();
        for p in mesh.polys.iter().filter(|p| p.flags & PRUNED == 0) {
            let color = if p.flags & AVOIDED != 0 {
                avoided
            } else if p.area == WATER {
                water
            } else {
                ground
            };
            seen.clear();
            let first = p.first_triangle as usize * 3;
            for &k in &mesh.indices[first..first + p.triangles as usize * 3] {
                let at = *seen.entry(k).or_insert_with(|| {
                    vertices.push(NavVertex {
                        pos: mesh.positions[k as usize],
                        color,
                    });
                    vertices.len() as u32 - 1
                });
                indices.push(at);
            }
        }
        Walkable {
            vertices,
            indices,
            floor: Floor::new(mesh),
            failed: mesh.failed,
            seeds: mesh.seeds,
            seeds_on: mesh.seeds_on,
        }
    }
}

struct Loading {
    id: u64,
    job: Job,
}

// What the loading card shows. Kept after the load ends so the card can fade out.
#[derive(Clone)]
struct Card {
    title: String,
    status: Status,
}

struct Label {
    text: String,
    pos: Vec3,
    kind: LabelKind,
    range: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum LabelKind {
    Plain,
    Selected,
    Nm,
    Legacy,
    LegacyOwn,
}

pub struct App {
    rs: RenderState,
    catalog: Catalog,
    settings: Settings,
    prefs: Prefs,
    saved_prefs: Prefs,

    zone_id: u32,
    loading: Option<Loading>,
    loads: u64,
    card: Card,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    kit: Kit,
    ground: Option<Arc<Ground>>,
    // Triangles in the navmesh on the GPU, 0 while there is none.
    navmesh: usize,
    // What the navmesh has under a point, for the Under cursor card.
    floor: Option<Floor>,
    doc: Option<Doc>,
    origin: Origin,
    dirty: bool,
    history: Vec<Doc>,
    selected: Option<String>,
    // The class new regions are drawn with.
    class_id: Option<u32>,
    // Classes picked since the app started, the last one first.
    recent: Vec<u32>,
    picker: Option<picker::Picker>,
    tool: Tool,
    draft: Vec<Vec3>,
    hover: Option<Vec3>,
    // The corner or edge dot of the selected region that the pointer is on.
    handle: Option<Handle>,
    // What the Under cursor card says. Kept once the pointer has left, so the card can fade out.
    readout: Option<overlay::Readout>,
    anchors: Option<overlay::Anchors>,
    // The region in the bar under the selection. Kept once it is deselected, for the same reason.
    bar: Option<Region>,
    drag: Option<Drag>,
    // The region whose fields are being typed in, so the whole run is one undo step.
    editing: Option<String>,
    region_filter: String,
    region_show: Show,
    // Classes whose regions are folded away in the list.
    folded: HashSet<u32>,
    status: String,
    camera: Camera,
    flight: Option<Flight>,
    labels: Vec<Label>,
    draped: HashMap<String, Draped>,
    // Keys macOS never reported as released, because Cmd was down when they went up.
    stuck_keys: HashSet<Key>,
    scene_stale: bool,
    confirm: Option<Confirm>,
    settings_draft: Option<Settings>,
    settings_error: String,
    caches: dialogs::Caches,
    quitting: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<App, String> {
        theme::install(&cc.egui_ctx);
        let rs = cc
            .wgpu_render_state
            .clone()
            .ok_or("This computer has no graphics adapter the app can draw with.")?;
        let kit = Kit::new(&rs.device, &rs.queue, rs.target_format);
        let gfx = Gfx::new(&rs.device, rs.target_format, kit.clone());
        rs.renderer.write().callback_resources.insert(gfx);

        let settings = settings::load();
        let prefs = Prefs::load();
        motion::set_reduced(&cc.egui_ctx, prefs.reduce_motion);
        let (tx, rx) = channel();
        let mut camera = Camera::default();
        camera.speed = prefs
            .speed
            .clamp(crate::camera::SPEED_MIN, crate::camera::SPEED_MAX);
        let mut app = App {
            rs,
            catalog: Catalog::default(),
            settings_draft: (!settings.missing().is_empty()).then(|| settings.clone()),
            settings,
            zone_id: prefs.zone,
            saved_prefs: prefs.clone(),
            prefs,
            loading: None,
            loads: 0,
            card: Card {
                title: String::new(),
                status: Status {
                    step: Step::Collision,
                    done: 0,
                    total: 0,
                },
            },
            tx,
            rx,
            kit,
            ground: None,
            navmesh: 0,
            floor: None,
            doc: None,
            origin: Origin::File,
            dirty: false,
            history: Vec::new(),
            selected: None,
            class_id: None,
            recent: Vec::new(),
            picker: None,
            tool: Tool::Select,
            draft: Vec::new(),
            hover: None,
            handle: None,
            readout: None,
            anchors: None,
            bar: None,
            drag: None,
            editing: None,
            region_filter: String::new(),
            region_show: Show::All,
            folded: HashSet::new(),
            status: String::new(),
            camera,
            flight: None,
            labels: Vec::new(),
            draped: HashMap::new(),
            stuck_keys: HashSet::new(),
            scene_stale: true,
            confirm: None,
            settings_error: String::new(),
            caches: dialogs::Caches::default(),
            quitting: false,
        };
        app.load_catalog(&cc.egui_ctx);
        Ok(app)
    }

    fn with_gfx(&self, f: impl FnOnce(&mut Gfx)) {
        if let Some(gfx) = self.rs.renderer.write().callback_resources.get_mut::<Gfx>() {
            f(gfx);
        }
    }

    fn zone(&self) -> Option<&Zone> {
        self.catalog.zone(self.zone_id)
    }

    // The regions were made from the legacy spawn points and are in no file yet.
    fn made(&self) -> bool {
        self.origin == Origin::Legacy
    }

    fn selected_region(&self) -> Option<&Region> {
        let id = self.selected.as_deref()?;
        self.doc.as_ref()?.regions.iter().find(|r| r.id == id)
    }

    fn picked_class(&self) -> Option<&ActorClass> {
        self.catalog.class(self.class_id?)
    }

    // ---- Zone load ----

    // Starts a load whose progress the loading card shows, stopping the one before.
    fn start(&mut self, ctx: &egui::Context, title: String, first: Step) -> (u64, Job) {
        if let Some(old) = self.loading.take() {
            old.job.cancel();
        }
        self.loads += 1;
        let id = self.loads;
        let job = Job::new({
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            move |status| {
                let _ = tx.send(Msg::Progress(id, status));
                ctx.request_repaint();
            }
        });
        self.loading = Some(Loading {
            id,
            job: job.clone(),
        });
        self.card = Card {
            title,
            status: Status {
                step: first,
                done: 0,
                total: 0,
            },
        };
        self.status = self.card.title.clone();
        (id, job)
    }

    // Reads the zones and monsters from the server data, then loads the zone last open.
    fn load_catalog(&mut self, ctx: &egui::Context) {
        self.unload();
        let (game, sql) = (&self.settings.game_dir, &self.settings.sql_dir);
        if game.is_empty() || sql.is_empty() {
            self.status = "Set the game and server data folders in Settings".into();
            return;
        }
        let (game, sql) = (
            std::path::PathBuf::from(game),
            std::path::PathBuf::from(sql),
        );
        let (id, job) = self.start(ctx, "Reading the server data".into(), Step::Data);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let catalog = crate::data::load(&game, &sql, &job);
            if !job.cancelled() {
                let _ = tx.send(Msg::Catalog(id, catalog));
                ctx.request_repaint();
            }
        });
    }

    fn show_catalog(&mut self, ctx: &egui::Context, result: Result<Catalog, String>) {
        self.loading = None;
        match result {
            Ok(catalog) => {
                self.catalog = catalog;
                if self.catalog.zone(self.zone_id).is_none() {
                    self.zone_id = self.catalog.zones.first().map_or(0, |z| z.id);
                }
                self.load_zone(ctx);
            }
            Err(e) => self.status = format!("The server data can't be read: {e}"),
        }
    }

    // The old zone's meshes, textures and collision go before the new ones come.
    fn unload(&mut self) {
        if let Some(old) = self.loading.take() {
            old.job.cancel();
        }
        self.ground = None;
        self.navmesh = 0;
        self.floor = None;
        self.doc = None;
        self.origin = Origin::File;
        self.dirty = false;
        self.history.clear();
        self.selected = None;
        self.picker = None;
        self.draft.clear();
        self.hover = None;
        self.handle = None;
        self.readout = None;
        self.anchors = None;
        self.bar = None;
        self.drag = None;
        self.editing = None;
        self.folded.clear();
        self.region_filter.clear();
        self.region_show = Show::All;
        self.labels.clear();
        self.draped.clear();
        self.scene_stale = true;
        self.with_gfx(|g| {
            g.set_terrain(&self.rs.device, None);
            g.set_navmesh(&self.rs.device, None);
            g.set_zone(None);
        });
    }

    fn load_zone(&mut self, ctx: &egui::Context) {
        self.unload();
        let Some(zone) = self.zone().cloned() else {
            return;
        };
        self.prefs.zone = zone.id;
        let (id, job) = self.start(ctx, format!("Loading {}", zone.title()), Step::Collision);
        let regions = (!self.settings.regions_dir.is_empty())
            .then(|| Path::new(&self.settings.regions_dir).join(zone.region_file()));
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let game = std::path::PathBuf::from(&self.settings.game_dir);
        let seeds = self.catalog.zone_seeds(zone.id);
        // What a zone with no region file has its first regions made from.
        let legacy = self.catalog.legacy.get(&zone.id).cloned();
        let legacy = legacy.unwrap_or_default();
        let classes = legacy.iter().filter_map(|s| self.catalog.class(s.c));
        let names: HashMap<u32, String> = classes.map(|c| (c.id, c.name.clone())).collect();
        let (kit, device, queue) = (
            self.kit.clone(),
            self.rs.device.clone(),
            self.rs.queue.clone(),
        );
        std::thread::spawn(move || {
            let send = |msg| {
                let _ = tx.send(msg);
                ctx.request_repaint();
            };
            job.step(Step::Collision);
            let layouts: Vec<u32> = zone.layouts.iter().map(|l| l.rid).collect();
            let mut surfaces = crate::navmesh::Surfaces::default();
            let mut sources = 0;
            let result = (|| {
                let solid = crate::zone::cache::collision(zone.id, &game, &layouts, &job)?;
                sources = solid.sources;
                surfaces = solid.surfaces;
                let ground = Arc::new(Ground::new(solid.positions, solid.indices));
                let mut doc = Doc::empty(zone.id, &zone.name);
                let mut made = false;
                if let Some(file) = regions.filter(|file| file.exists()) {
                    doc = Doc::parse(&read_capped(&file, MAX_REGION_BYTES)?)
                        .map_err(|e| format!("{}: {e}", zone.region_file()))?;
                } else {
                    let height = |x, z, near| ground.height_at(x, z, near);
                    doc.regions = crate::legacy::regions(&legacy, &names, height);
                    made = !doc.regions.is_empty();
                }
                Ok(Opened { ground, doc, made })
            })();
            let ground = result.as_ref().ok().map(|o| Arc::clone(&o.ground));
            send(Msg::Ground(id, result));
            let Some(ground) = ground.filter(|_| !job.cancelled()) else {
                return;
            };
            // The navmesh is built beside the map. The loading card follows the map, and the
            // navmesh once the map is drawn.
            let map_drawn = Arc::new(AtomicBool::new(false));
            let beside = job.held(Arc::clone(&map_drawn));
            std::thread::scope(|scope| {
                let navmesh = scope.spawn(|| {
                    let built = crate::navmesh::load_or_build(
                        zone.id,
                        sources,
                        &ground.positions,
                        &ground.indices,
                        &surfaces,
                        &seeds,
                        &beside,
                    );
                    built.map(|mesh| mesh.map(|mesh| Walkable::new(&mesh)))
                });
                let mut upload = |image: crate::zone::Image| kit.image(&device, &queue, &image);
                let drawn = crate::zone::load(&game, &layouts, &job, &mut upload)
                    .map(|parts| kit.build(&device, parts, &job));
                if job.cancelled() {
                    return;
                }
                send(Msg::Drawn(id, drawn));
                job.step(Step::Navmesh);
                map_drawn.store(true, Ordering::Relaxed);
                match navmesh.join() {
                    Ok(Ok(Some(walkable))) => send(Msg::Navmesh(id, Ok(walkable))),
                    Ok(Ok(None)) => {}
                    Ok(Err(e)) => send(Msg::Navmesh(id, Err(e))),
                    Err(_) => send(Msg::Navmesh(id, Err("its build stopped early".to_owned()))),
                }
            });
        });
    }

    fn poll_loader(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            // A load may have just written to the cache folder.
            self.caches.stale |= !matches!(msg, Msg::Progress(..) | Msg::Caches(..));
            let current = self.loading.as_ref().map(|l| l.id);
            match msg {
                Msg::Caches(sizes, error) => self.caches.measured(sizes, error),
                Msg::Progress(id, status) if Some(id) == current => self.card.status = status,
                Msg::Catalog(id, result) if Some(id) == current => self.show_catalog(ctx, result),
                Msg::Ground(id, result) if Some(id) == current => self.show_ground(result),
                Msg::Drawn(id, drawn) if Some(id) == current => self.show_zone(drawn),
                Msg::Navmesh(id, walkable) if Some(id) == current => {
                    self.loading = None;
                    self.show_navmesh(walkable);
                }
                // A load the person has moved on from: what it made is dropped here.
                _ => {}
            }
        }
    }

    fn show_ground(&mut self, result: Result<Opened, String>) {
        match result {
            Ok(Opened { ground, doc, made }) => {
                self.flight = None;
                self.with_gfx(|g| {
                    g.set_terrain(&self.rs.device, Some((&ground.positions, &ground.indices)));
                });
                if let Some(first) = doc.regions.first() {
                    let c = centroid(&first.points());
                    let y = ground
                        .height_at(c[0] as f32, c[1] as f32, first.y_hint().map(|y| y as f32))
                        .unwrap_or(0.0);
                    self.camera
                        .look_at(Vec3::new(c[0] as f32, y, c[1] as f32), 90.0);
                } else {
                    let (min, max) = (Vec3::from(ground.min), Vec3::from(ground.max));
                    self.camera.look_at(
                        Vec3::new(
                            f32::midpoint(min.x, max.x),
                            max.y,
                            f32::midpoint(min.z, max.z),
                        ),
                        (max.x - min.x).max(max.z - min.z) * 0.4,
                    );
                }
                self.ground = Some(ground);
                self.doc = Some(doc);
                if made {
                    self.origin = Origin::Legacy;
                }
                self.status = self.zone_status();
            }
            Err(e) => {
                self.loading = None;
                self.status = format!("Zone load failed: {e}");
            }
        }
        self.scene_stale = true;
    }

    // The open zone and its regions in a line, for the status bar.
    fn zone_status(&self) -> String {
        let name = self.zone().map(|z| z.name.as_str()).unwrap_or_default();
        let regions = self.doc.as_ref().map_or(0, |d| d.regions.len());
        if self.made() {
            format!("{name}: {regions} regions made from the legacy spawn points, not saved yet")
        } else {
            format!("{name}: {regions} regions")
        }
    }

    fn show_zone(&mut self, drawn: Result<Scene, String>) {
        match drawn {
            Ok(scene) => {
                self.status = self.zone_status();
                if scene.skipped > 0 {
                    let _ = write!(
                        self.status,
                        ". {} map parts could not be drawn",
                        scene.skipped
                    );
                }
                if self.catalog.skipped > 0 {
                    let _ = write!(
                        self.status,
                        ". {} server data statements could not be read",
                        self.catalog.skipped
                    );
                }
                self.with_gfx(|g| g.set_zone(Some(scene)));
            }
            Err(e) => self.status = format!("Showing collision only: {e}"),
        }
    }

    fn show_navmesh(&mut self, walkable: Result<Walkable, String>) {
        match walkable {
            Ok(w) => {
                if w.failed > 0 {
                    let _ = write!(
                        self.status,
                        ". {} navmesh tiles could not be built",
                        w.failed
                    );
                }
                if w.seeds_on < w.seeds {
                    let _ = write!(
                        self.status,
                        ". {} of {} spawn, npc and crossing points are off the navmesh",
                        w.seeds - w.seeds_on,
                        w.seeds
                    );
                }
                self.navmesh = w.indices.len() / 3;
                self.with_gfx(|g| g.set_navmesh(&self.rs.device, Some((&w.vertices, &w.indices))));
                self.floor = Some(w.floor);
            }
            Err(e) => {
                let _ = write!(self.status, ". No navmesh: {e}");
            }
        }
    }

    // ---- Editing ----

    fn touch(&mut self) {
        self.dirty = true;
        self.scene_stale = true;
    }

    fn record(&mut self) {
        self.editing = None;
        if let Some(doc) = &self.doc {
            if self.history.len() >= UNDO_STEPS {
                self.history.remove(0);
            }
            self.history.push(doc.clone());
        }
    }

    fn edit_region(&mut self, id: &str, record: bool, f: impl FnOnce(&mut Region)) {
        if record {
            self.record();
        }
        if let Some(r) = self
            .doc
            .as_mut()
            .and_then(|d| d.regions.iter_mut().find(|r| r.id == id))
        {
            f(r);
            self.touch();
        }
    }

    fn undo(&mut self) {
        if let Some(doc) = self.history.pop() {
            self.editing = None;
            self.doc = Some(doc);
            self.touch();
        }
    }

    fn save(&mut self) {
        let (Some(doc), Some(zone)) = (&self.doc, self.zone()) else {
            return;
        };
        if self.settings.regions_dir.is_empty() {
            self.status = "Set the regions folder in Settings first".into();
            return;
        }
        let dir = Path::new(&self.settings.regions_dir);
        let path = dir.join(zone.region_file());
        let issues: Vec<String> = doc
            .regions
            .iter()
            .flat_map(|r| {
                r.issues()
                    .into_iter()
                    .map(move |i| format!("{}: {i}", r.name))
            })
            .collect();
        match std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, doc.to_json())) {
            Ok(()) => {
                self.dirty = false;
                self.origin = Origin::File;
                self.status = match issues.first() {
                    Some(first) => format!(
                        "Saved {}; {} warning(s): {first}",
                        path.display(),
                        issues.len()
                    ),
                    None => format!("Saved {}", path.display()),
                };
            }
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    fn finish_draft(&mut self) {
        if self.draft.len() < 3 {
            self.status = "A region needs at least 3 points".into();
            return;
        }
        let Some(class) = self.picked_class().cloned() else {
            self.status = "Pick an actor class first (C)".into();
            return;
        };
        let ys = self.draft.iter().map(|p| f64::from(p.y));
        let y_range = [
            ys.clone().fold(f64::INFINITY, f64::min),
            ys.fold(f64::NEG_INFINITY, f64::max),
        ];
        let polygon = self
            .draft
            .iter()
            .map(|p| [f64::from(p.x), f64::from(p.z)])
            .collect();
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let count = self.doc.as_ref().map_or(0, |d| d.regions.len());
        let mut region = Region::new(
            format!("r{millis:x}{count:x}"),
            &class.name,
            class.id,
            class.pools.first().copied(),
            polygon,
            y_range,
        );
        let legacy = self.catalog.legacy.get(&self.zone_id);
        let here = pick::here(legacy.map_or(&[], Vec::as_slice), &[]);
        [region.min_level, region.max_level] = pick::start_levels(here.get(&class.id));
        self.record();
        self.status = format!("Added {} region", region.name);
        self.selected = Some(region.id.clone());
        if let Some(doc) = &mut self.doc {
            doc.regions.push(region);
        }
        self.draft.clear();
        self.tool = Tool::Select;
        self.touch();
    }

    fn delete_region(&mut self, id: &str) {
        self.record();
        if let Some(doc) = &mut self.doc {
            doc.regions.retain(|r| r.id != id);
        }
        self.selected = None;
        self.touch();
    }

    fn frame_region(&mut self, id: &str) {
        let (Some(ground), Some(doc)) = (&self.ground, &self.doc) else {
            return;
        };
        let Some(r) = doc.regions.iter().find(|r| r.id == id) else {
            return;
        };
        let poly = r.points();
        if poly.is_empty() {
            return;
        }
        let c = centroid(&poly);
        let radius = poly
            .iter()
            .map(|p| (p[0] - c[0]).hypot(p[1] - c[1]))
            .fold(0.0, f64::max) as f32;
        let hint = r.y_hint().map(|y| y as f32);
        let y = ground
            .height_at(c[0] as f32, c[1] as f32, hint)
            .or(hint)
            .unwrap_or(0.0);
        self.flight = Some(Flight {
            from: self.camera.pose(),
            to: Pose::above(
                Vec3::new(c[0] as f32, y, c[1] as f32),
                (radius * 2.2).max(40.0),
            ),
            start: None,
        });
    }

    fn select(&mut self, id: Option<String>) {
        if self.selected != id {
            self.editing = None;
            self.selected = id;
            self.scene_stale = true;
        }
    }

    fn ask_zone(&mut self, ctx: &egui::Context, id: u32) {
        if id == self.zone_id {
            return;
        }
        if self.dirty {
            let name = self
                .zone()
                .map(|z| z.title().to_owned())
                .unwrap_or_default();
            self.confirm = Some(Confirm {
                title: "Discard unsaved changes?",
                body: format!("{name}'s regions have changes that aren't saved."),
                action: "Discard",
                then: Pending::Zone(id),
            });
        } else {
            self.zone_id = id;
            self.load_zone(ctx);
        }
    }

    fn run(&mut self, ctx: &egui::Context, pending: Pending) {
        match pending {
            Pending::Zone(id) => {
                self.zone_id = id;
                self.load_zone(ctx);
            }
            Pending::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Pending::SaveSettings(draft) => self.apply_settings(ctx, draft),
        }
    }

    fn apply_settings(&mut self, ctx: &egui::Context, draft: Settings) {
        match settings::save(draft) {
            Ok(next) => {
                self.settings_draft = None;
                self.settings_error.clear();
                if next != self.settings {
                    let data = (&next.game_dir, &next.sql_dir)
                        != (&self.settings.game_dir, &self.settings.sql_dir);
                    self.settings = next;
                    if data {
                        self.load_catalog(ctx);
                    } else {
                        self.load_zone(ctx);
                    }
                }
            }
            Err(e) => self.settings_error = e,
        }
    }

    // With no class yet the picker comes first, and picking starts the drawing.
    fn start_draw(&mut self) {
        if self.picked_class().is_some() {
            self.set_tool(Tool::Draw);
        } else {
            self.open_picker(Target::NewRegion);
        }
    }

    // C: the class of the selected region, or else the class regions are drawn with.
    fn change_class(&mut self) {
        let target = match (self.tool, &self.selected) {
            (Tool::Select, Some(id)) => Target::Class(id.clone()),
            _ => Target::NewRegion,
        };
        self.open_picker(target);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.confirm.is_some() || self.settings_draft.is_some() || self.picking() {
            return;
        }
        let typing = ctx.text_edit_focused();
        let (save, undo, enter, escape, backspace, f, r, c, slash) = ctx.input(|i| {
            let plain = !i.modifiers.command && !i.modifiers.ctrl;
            // A held key repeats; only the first press should toggle a tool.
            let tapped = |key: Key| {
                i.events.iter().any(|e| match e {
                    egui::Event::Key {
                        key: k,
                        pressed: true,
                        repeat: false,
                        ..
                    } => *k == key,
                    _ => false,
                })
            };
            (
                i.modifiers.command && tapped(Key::S),
                i.modifiers.command && i.key_pressed(Key::Z),
                tapped(Key::Enter),
                tapped(Key::Escape),
                i.key_pressed(Key::Backspace),
                plain && tapped(Key::F),
                plain && tapped(Key::R),
                plain && tapped(Key::C),
                plain && tapped(Key::Slash),
            )
        });
        if save {
            self.save();
        }
        if typing {
            return;
        }
        if undo {
            self.undo();
        }
        if enter && self.tool == Tool::Draw {
            self.finish_draft();
        } else if escape {
            if !self.draft.is_empty() {
                self.draft.clear();
                self.scene_stale = true;
            } else if self.tool == Tool::Draw {
                self.set_tool(Tool::Select);
            } else {
                self.select(None);
            }
        } else if backspace && self.tool == Tool::Draw && self.draft.pop().is_some() {
            self.scene_stale = true;
        } else if f {
            if let Some(id) = self.selected.clone() {
                self.frame_region(&id);
            }
        } else if r && self.tool == Tool::Draw {
            self.set_tool(Tool::Select);
        } else if r {
            self.start_draw();
        } else if c {
            self.change_class();
        } else if slash && self.doc.as_ref().is_some_and(|d| !d.regions.is_empty()) {
            ctx.memory_mut(|m| m.request_focus(panels::region_filter_id()));
            // The key's own character would otherwise be typed into the filter.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
            });
        }
        if self.picking() {
            // The key that opened the picker would otherwise be typed into its search.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
        }
    }
}

fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let name = path.display();
    let size = std::fs::metadata(path)
        .map_err(|e| format!("{name}: {e}"))?
        .len();
    if size > max {
        return Err(format!("{name} is too big to be what it should be"));
    }
    std::fs::read(path).map_err(|e| format!("{name}: {e}"))
}

fn floating() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::SURFACE_2)
        .stroke(Stroke::new(1.0, theme::LINE_STRONG))
        .corner_radius(CornerRadius::same(8))
        .shadow(egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: theme::SHADOW,
        })
}

const CARD_W: f32 = 300.0;

// `shown` runs 0 to 1 as loading starts and back as it ends; the dimming follows it both ways.
fn loading_card(ui: &mut Ui, rect: Rect, card: &Card, shown: f32) {
    ui.painter()
        .rect_filled(rect, 0.0, theme::SCRIM.gamma_multiply(shown));
    let ctx = ui.ctx().clone();
    let id = ui.scope_id().with("loading");
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(rect.center() + egui::vec2(0.0, (1.0 - shown) * motion::RISE))
        .show(&ctx, |ui| {
            ui.multiply_opacity(shown);
            floating()
                .inner_margin(Margin::symmetric(20, 16))
                .show(ui, |ui| {
                    ui.set_width(CARD_W);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(theme::ACCENT));
                        ui.add_space(4.0);
                        ui.label(RichText::new(&card.title).color(theme::TEXT_STRONG));
                    });
                    ui.add_space(10.0);
                    let filled =
                        motion::slide(&ctx, id.with("bar"), card.status.fraction(), motion::STATE);
                    let (bar, _) =
                        ui.allocate_exact_size(egui::vec2(CARD_W, 2.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar, 1.0, theme::LINE_STRONG);
                    let mut fill = bar;
                    fill.set_width(bar.width() * filled);
                    ui.painter().rect_filled(fill, 1.0, theme::ACCENT);
                    ui.add_space(12.0);
                    for (n, &step) in card.status.step.steps().iter().enumerate() {
                        step_row(ui, id.with(n), step, &card.status);
                    }
                });
        });
}

// One step of the load: a dot and its name, lit as the load reaches it.
fn step_row(ui: &mut Ui, id: egui::Id, step: Step, status: &Status) {
    let ctx = ui.ctx().clone();
    let done = motion::toggle(
        &ctx,
        id.with("done"),
        step.index() < status.step.index(),
        motion::STATE,
    );
    let now = motion::toggle(&ctx, id.with("now"), step == status.step, motion::STATE);
    let text = theme::mix(
        theme::mix(theme::TEXT_FAINT, theme::TEXT_MUTED, done),
        theme::TEXT_STRONG,
        now,
    );
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(egui::vec2(14.0, 18.0), egui::Sense::hover());
        let lit = done.max(now);
        ui.painter().circle(
            dot.center(),
            3.0,
            theme::ACCENT.gamma_multiply(lit),
            Stroke::new(1.0, theme::mix(theme::TEXT_GHOST, theme::ACCENT, lit)),
        );
        ui.label(RichText::new(step.label()).size(theme::FS_SM).color(text));
        if step == status.step && status.total > 0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} of {}", status.done, status.total))
                        .font(theme::mono(theme::FS_XS))
                        .color(theme::TEXT_FAINT),
                );
            });
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_loader(&ctx);

        if ctx.input(|i| i.viewport().close_requested()) && self.dirty && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Confirm {
                title: "Quit without saving?",
                body: "This zone's regions have changes that aren't saved.".into(),
                action: "Quit",
                then: Pending::Quit,
            });
        }

        let page = motion::toggle(
            &ctx,
            egui::Id::unique("settings-page"),
            self.settings_draft.is_some(),
            motion::STATE,
        );
        if self.settings_draft.is_some() {
            self.settings_page(ui, page);
        } else {
            self.shortcuts(&ctx);
            let bar = |fill| egui::Frame::new().fill(fill);
            egui::Panel::top("header")
                .exact_size(theme::HEADER_H)
                .frame(bar(theme::SURFACE_1))
                .show(ui, |ui| {
                    self.header(ui);
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.max_rect().bottom(),
                        Stroke::new(1.0, theme::LINE),
                    );
                });
            egui::Panel::bottom("status")
                .exact_size(26.0)
                .frame(bar(theme::SURFACE_1))
                .show(ui, |ui| {
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.max_rect().top(),
                        Stroke::new(1.0, theme::LINE),
                    );
                    self.statusbar(ui);
                });
            egui::Panel::left("rail")
                .exact_size(theme::RAIL_W)
                .resizable(false)
                .frame(bar(theme::SURFACE_1))
                .show(ui, |ui| {
                    ui.painter().vline(
                        ui.max_rect().right(),
                        ui.max_rect().y_range(),
                        Stroke::new(1.0, theme::LINE),
                    );
                    self.rail(ui);
                });
            egui::Panel::left("left")
                .default_size(272.0)
                .size_range(220.0..=440.0)
                .resizable(true)
                .frame(bar(theme::SURFACE_1))
                .show(ui, |ui| {
                    ui.painter().vline(
                        ui.max_rect().right(),
                        ui.max_rect().y_range(),
                        Stroke::new(1.0, theme::LINE),
                    );
                    self.left_panel(ui);
                });
            egui::Panel::right("right")
                .default_size(300.0)
                .size_range(240.0..=480.0)
                .resizable(true)
                .frame(bar(theme::SURFACE_1))
                .show(ui, |ui| {
                    ui.painter().vline(
                        ui.max_rect().left(),
                        ui.max_rect().y_range(),
                        Stroke::new(1.0, theme::LINE),
                    );
                    self.right_panel(ui);
                });
            egui::CentralPanel::no_frame().show(ui, |ui| self.viewport(ui));
        }
        self.picker_dialog(&ctx);
        self.confirm_dialog(&ctx);

        if self.prefs != self.saved_prefs && !ctx.input(|i| i.pointer.any_down()) {
            self.prefs.save();
            self.saved_prefs = self.prefs.clone();
        }
    }
}

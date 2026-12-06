// The zones, actor classes and Meteor's old spawn rows the editor works with. They are put
// together from Meteor's SQL files, the base dumps and then the seeds in name order, and from the
// game's own sheets, as viewer/dev/gen_spawn_catalog.py did against a live database. The result
// is kept as JSON in the cache folder until the SQL files change.

use crate::job::{Job, Step};
use crate::sql::{Database, Table, Value};
use crate::xiv::zonemap::{self, ServerZone};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

// The drop list is only read: some seeds look rows up in it while adding groups. The last two
// only add points to the navmesh's seeds and may be missing.
const TABLES: [&str; 10] = [
    "server_zones",
    "server_battlenpc_spawn_locations",
    "server_battlenpc_groups",
    "server_battlenpc_pools",
    "server_battlenpc_genus",
    "gamedata_actor_class",
    "gamedata_actor_appearance",
    "server_battlenpc_drop_list",
    "server_eventnpc_spawn_locations",
    "server_seamless_zonechange_bounds",
];
// Names the seeds give monsters and which of their groups are notorious monsters.
const MANIFEST: &str = "seed/seed_bnpc_manifest.csv";
const MAX_SQL_FILES: usize = 1024;
const MAX_SQL_BYTES: u64 = 64 << 20;
const MAX_CACHE_BYTES: u64 = 64 << 20;
// What a group's spawns wait to come back when its table doesn't say: what a new region starts
// with.
const DEFAULT_RESPAWN: u32 = 90;
// Raise when what the cache holds, or how it is worked out, changes.
const CACHE_VERSION: u32 = 3;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Zone {
    pub id: u32,
    pub name: String,
    pub place: Option<String>,
    pub spawns: u32,
    // The layout files that place the zone's visible parts and its collision.
    pub layouts: Vec<LayoutRef>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LayoutRef {
    // The layout file's resource id.
    pub rid: u32,
}

impl Zone {
    pub fn title(&self) -> &str {
        self.place
            .as_deref()
            .filter(|p| !p.is_empty())
            .unwrap_or(&self.name)
    }

    pub fn region_file(&self) -> String {
        format!("{}_{}.json", self.id, self.name)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActorClass {
    pub id: u32,
    pub name: String,
    pub class_path: String,
    pub model: String,
    pub variant: String,
    pub genus: String,
    pub pools: Vec<u32>,
    pub nm: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LegacySpawn {
    // bnpc id
    pub b: u32,
    // actor class id
    pub c: u32,
    pub p: [f32; 3],
    pub lv: [u32; 2],
    // group id
    pub g: u32,
    pub pool: u32,
    // Seconds until it comes back, as its group sets them.
    pub respawn: u32,
    // The server spawns it by itself in the open zone. False when a script places it or it is in
    // a private area.
    pub wild: bool,
}

#[derive(Default)]
pub struct Catalog {
    // Zones the game has layouts for, those with spawns first.
    pub zones: Vec<Zone>,
    pub classes: Vec<ActorClass>,
    pub class_index: HashMap<u32, usize>,
    pub legacy: HashMap<u32, Vec<LegacySpawn>>,
    // Other places people are known to reach in each zone, beside the old spawns: where npcs
    // stand and the middles of seamless zone crossings. A height of 0 means it isn't known.
    pub seeds: HashMap<u32, Vec<[f32; 3]>>,
    // SQL statements on the tables read that couldn't be followed.
    pub skipped: usize,
}

impl Catalog {
    fn new(
        mut zones: Vec<Zone>,
        classes: Vec<ActorClass>,
        legacy: HashMap<u32, Vec<LegacySpawn>>,
        seeds: HashMap<u32, Vec<[f32; 3]>>,
        skipped: usize,
    ) -> Catalog {
        zones.retain(|z| !z.layouts.is_empty());
        zones.sort_by_key(|z| (z.spawns == 0, z.id));
        let class_index = classes.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        Catalog {
            zones,
            classes,
            class_index,
            legacy,
            seeds,
            skipped,
        }
    }

    pub fn class(&self, id: u32) -> Option<&ActorClass> {
        self.class_index.get(&id).map(|&i| &self.classes[i])
    }

    pub fn zone(&self, id: u32) -> Option<&Zone> {
        self.zones.iter().find(|z| z.id == id)
    }

    // Where the navmesh is known to be reached in a zone: the old spawns, then the other seeds.
    pub fn zone_seeds(&self, id: u32) -> Vec<[f32; 3]> {
        let spawns = self.legacy.get(&id).into_iter().flatten().map(|s| s.p);
        spawns
            .chain(self.seeds.get(&id).into_iter().flatten().copied())
            .collect()
    }
}

// The catalog for these folders: from the cache when the SQL files haven't changed since it was
// written, else built again and cached.
pub fn load(game: &Path, sql: &Path, job: &Job) -> Result<Catalog, String> {
    job.step(Step::Data);
    let files = sql_files(sql)?;
    let key = cache_key(game, sql, &files);
    let cache = crate::cache::root().map(|d| d.join(crate::cache::CATALOG));
    if let Some(catalog) = cache.as_deref().and_then(|f| read_cache(f, &key)) {
        return Ok(catalog);
    }
    let catalog = build(game, sql, &files, job)?;
    if let Some(file) = cache {
        // Without a cache the next start builds the catalog again, which is slower but works.
        let _ = write_cache(&file, &key, &catalog);
    }
    Ok(catalog)
}

// The SQL files a fresh Meteor database is made from, in the order they are applied. A rollback
// seed undoes another, so neither the pair's effect nor the rollback is wanted.
fn sql_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let list = |d: &Path| -> Result<Vec<PathBuf>, String> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(d)
            .map_err(|e| format!("{}: {e}", d.display()))?
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                p.is_file()
                    && name.to_ascii_lowercase().ends_with(".sql")
                    && !name.contains("rollback")
            })
            .collect();
        out.sort();
        Ok(out)
    };
    let mut files = list(dir)?;
    let seeds = dir.join("seed");
    if seeds.is_dir() {
        files.extend(list(&seeds)?);
    }
    if files.is_empty() {
        return Err(format!("{} holds no .sql files", dir.display()));
    }
    if files.len() > MAX_SQL_FILES {
        return Err(format!("{} holds too many .sql files", dir.display()));
    }
    Ok(files)
}

fn cache_key(game: &Path, sql: &Path, files: &[PathBuf]) -> String {
    let mut key = format!("{CACHE_VERSION}\n{}\n{}\n", game.display(), sql.display());
    for file in files.iter().chain([sql.join(MANIFEST)].iter()) {
        let meta = std::fs::metadata(file).ok();
        let changed = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let len = meta.map_or(0, |m| m.len());
        let _ = writeln!(key, "{} {len} {changed}", file.display());
    }
    key
}

#[derive(Serialize)]
struct CacheOut<'a> {
    key: &'a str,
    zones: &'a [Zone],
    classes: &'a [ActorClass],
    legacy: &'a HashMap<u32, Vec<LegacySpawn>>,
    seeds: &'a HashMap<u32, Vec<[f32; 3]>>,
    skipped: usize,
}

#[derive(Deserialize)]
struct CacheIn {
    key: String,
    zones: Vec<Zone>,
    classes: Vec<ActorClass>,
    legacy: HashMap<u32, Vec<LegacySpawn>>,
    seeds: HashMap<u32, Vec<[f32; 3]>>,
    skipped: usize,
}

fn read_cache(file: &Path, key: &str) -> Option<Catalog> {
    if std::fs::metadata(file).ok()?.len() > MAX_CACHE_BYTES {
        return None;
    }
    let c: CacheIn = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    (c.key == key).then(|| Catalog::new(c.zones, c.classes, c.legacy, c.seeds, c.skipped))
}

// Written beside and then moved over the old file, so a crash never leaves half a cache.
fn write_cache(file: &Path, key: &str, catalog: &Catalog) -> Result<(), String> {
    let dir = file.parent().ok_or("no cache folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&CacheOut {
        key,
        zones: &catalog.zones,
        classes: &catalog.classes,
        legacy: &catalog.legacy,
        seeds: &catalog.seeds,
        skipped: catalog.skipped,
    })
    .map_err(|e| e.to_string())?;
    let part = file.with_extension("json.part");
    std::fs::write(&part, json).map_err(|e| e.to_string())?;
    std::fs::rename(&part, file).map_err(|e| e.to_string())
}

fn read_text(file: &Path) -> Result<String, String> {
    let name = file.display();
    let len = std::fs::metadata(file)
        .map_err(|e| format!("{name}: {e}"))?
        .len();
    if len > MAX_SQL_BYTES {
        return Err(format!("{name} is too big to be what it should be"));
    }
    let bytes = std::fs::read(file).map_err(|e| format!("{name}: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn build(game: &Path, sql: &Path, files: &[PathBuf], job: &Job) -> Result<Catalog, String> {
    let mut db = Database::keeping(&TABLES);
    for (n, file) in files.iter().enumerate() {
        if job.cancelled() {
            return Err(crate::zone::STOPPED.to_owned());
        }
        job.count(Step::Data, n, files.len());
        let text = read_text(file)?;
        // Most dumps hold other tables; they aren't worth reading through.
        if TABLES.iter().any(|t| text.contains(t)) {
            db.run(&text);
        }
    }
    let manifest = match sql.join(MANIFEST) {
        f if f.is_file() => Manifest::parse(&read_text(&f)?),
        _ => Manifest::default(),
    };
    job.step(Step::Zones);
    let zones = server_zones(&db)?;
    let list: Vec<ServerZone> = zones.iter().map(|(z, _)| z.clone()).collect();
    let layouts = zonemap::layouts(game, &list)?;
    assemble(&db, &manifest, &zones, &layouts)
}

#[derive(Default)]
struct Manifest {
    names: HashMap<u32, String>,
    nm_groups: HashSet<u32>,
}

impl Manifest {
    fn parse(text: &str) -> Manifest {
        let mut out = Manifest::default();
        let mut lines = text.lines();
        let head = csv_fields(lines.next().unwrap_or_default());
        let at = |name: &str| head.iter().position(|h| h == name);
        let (Some(class), Some(monster), Some(group), Some(nm)) =
            (at("actorClassId"), at("monster"), at("groupId"), at("nm"))
        else {
            return out;
        };
        for line in lines {
            let f = csv_fields(line);
            let num = |i: usize| f.get(i).and_then(|v| v.trim().parse::<u32>().ok());
            if let (Some(id), Some(name)) = (num(class), f.get(monster)) {
                out.names.entry(id).or_insert_with(|| name.clone());
            }
            if f.get(nm).map(String::as_str) == Some("1") {
                out.nm_groups.extend(num(group));
            }
        }
        out
    }
}

fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.trim_end_matches('\r').chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    out.push(field);
    out
}

fn table<'a>(db: &'a Database, name: &str) -> Result<&'a Table, String> {
    db.table(name)
        .filter(|t| !t.columns.is_empty())
        .ok_or_else(|| format!("the server data has no {name} table"))
}

fn columns<const N: usize>(t: &Table, name: &str, want: [&str; N]) -> Result<[usize; N], String> {
    let mut out = [0; N];
    for (slot, column) in out.iter_mut().zip(want) {
        *slot = t
            .column(column)
            .ok_or_else(|| format!("{name} has no {column} column"))?;
    }
    Ok(out)
}

fn id(row: &[Value], at: usize) -> Option<u32> {
    u32::try_from(row.get(at)?.int()?).ok()
}

fn text(row: &[Value], at: usize) -> String {
    row.get(at).map(Value::text).unwrap_or_default()
}

// Rows without a zone name are instance copies; a region file needs the name.
fn server_zones(db: &Database) -> Result<Vec<(ServerZone, String)>, String> {
    let name = "server_zones";
    let t = table(db, name)?;
    let [zone, region, zone_name, place] =
        columns(t, name, ["id", "regionid", "zonename", "placename"])?;
    Ok(t.rows
        .iter()
        .filter_map(|r| {
            let z = ServerZone {
                id: id(r, zone)?,
                region: id(r, region)?,
                name: text(r, zone_name),
            };
            (!z.name.trim().is_empty()).then(|| (z, text(r, place)))
        })
        .collect())
}

struct Group {
    zone: u32,
    pool: u32,
    levels: [u32; 2],
    respawn: u32,
    wild: bool,
}

struct Pool {
    id: u32,
    class: u32,
    name: String,
    genus: String,
}

#[allow(
    clippy::too_many_lines,
    reason = "one pass over the tables, in the order gen_spawn_catalog.py reads them"
)]
fn assemble(
    db: &Database,
    manifest: &Manifest,
    zones: &[(ServerZone, String)],
    layouts: &HashMap<u32, Vec<u32>>,
) -> Result<Catalog, String> {
    let name = "server_battlenpc_genus";
    let t = table(db, name)?;
    let [genus_id, genus_name] = columns(t, name, ["genusid", "name"])?;
    let genus: HashMap<u32, String> = t
        .rows
        .iter()
        .filter_map(|r| Some((id(r, genus_id)?, text(r, genus_name))))
        .collect();

    let name = "server_battlenpc_pools";
    let t = table(db, name)?;
    let [pool_id, class_id, pool_name, pool_genus] =
        columns(t, name, ["poolid", "actorclassid", "name", "genusid"])?;
    let mut pools: HashMap<u32, Pool> = HashMap::new();
    for r in &t.rows {
        let (Some(id_), Some(class)) = (id(r, pool_id), id(r, class_id)) else {
            continue;
        };
        let genus = id(r, pool_genus)
            .and_then(|g| genus.get(&g).cloned())
            .unwrap_or_default();
        pools.insert(
            id_,
            Pool {
                id: id_,
                class,
                name: text(r, pool_name),
                genus,
            },
        );
    }

    let name = "server_battlenpc_groups";
    let t = table(db, name)?;
    let [group_id, group_pool, group_zone, min_level, max_level] = columns(
        t,
        name,
        ["groupid", "poolid", "zoneid", "minlevel", "maxlevel"],
    )?;
    // Older tables may not have these three. Without them a group is taken as one the server
    // spawns by itself, coming back after the time a new region starts with.
    let (respawn, spawn_type, private_area) = (
        t.column("respawntime"),
        t.column("spawntype"),
        t.column("privateareaname"),
    );
    let mut groups: HashMap<u32, Group> = HashMap::new();
    for r in &t.rows {
        let (Some(g), Some(pool), Some(zone)) =
            (id(r, group_id), id(r, group_pool), id(r, group_zone))
        else {
            continue;
        };
        let levels = [id(r, min_level).unwrap_or(1), id(r, max_level).unwrap_or(1)];
        let scripted = spawn_type.is_some_and(|at| id(r, at) != Some(0));
        let private = private_area.is_some_and(|at| !text(r, at).trim().is_empty());
        let group = Group {
            zone,
            pool,
            levels,
            respawn: respawn.and_then(|at| id(r, at)).unwrap_or(DEFAULT_RESPAWN),
            wild: !scripted && !private,
        };
        groups.insert(g, group);
    }

    let name = "server_battlenpc_spawn_locations";
    let t = table(db, name)?;
    let [bnpc, spawn_group, x, y, z] = columns(
        t,
        name,
        ["bnpcid", "groupid", "positionx", "positiony", "positionz"],
    )?;
    let mut spawns: HashMap<u32, u32> = HashMap::new();
    let mut legacy: HashMap<u32, Vec<LegacySpawn>> = HashMap::new();
    for r in &t.rows {
        let Some((g, group)) = id(r, spawn_group).and_then(|g| Some((g, groups.get(&g)?))) else {
            continue;
        };
        *spawns.entry(group.zone).or_default() += 1;
        let real = |at: usize| r.get(at).and_then(Value::real).unwrap_or(0.0) as f32;
        let (Some(b), Some(pool)) = (id(r, bnpc), pools.get(&group.pool)) else {
            continue;
        };
        legacy.entry(group.zone).or_default().push(LegacySpawn {
            b,
            c: pool.class,
            p: [real(x), real(y), real(z)],
            lv: group.levels,
            g,
            pool: group.pool,
            respawn: group.respawn,
            wild: group.wild,
        });
    }
    for list in legacy.values_mut() {
        list.sort_by_key(|s| s.b);
    }

    let mut by_class: HashMap<u32, Vec<&Pool>> = HashMap::new();
    for p in pools.values() {
        by_class.entry(p.class).or_default().push(p);
    }
    for list in by_class.values_mut() {
        list.sort_by_key(|p| p.id);
    }
    let nm_classes: HashSet<u32> = manifest
        .nm_groups
        .iter()
        .filter_map(|g| pools.get(&groups.get(g)?.pool).map(|p| p.class))
        .collect();

    let name = "gamedata_actor_appearance";
    let t = table(db, name)?;
    let [look_id, base, body] = columns(t, name, ["id", "base", "body"])?;
    let looks: HashMap<u32, (u32, u32)> = t
        .rows
        .iter()
        .filter_map(|r| Some((id(r, look_id)?, (id(r, base)?, id(r, body).unwrap_or(0)))))
        .collect();

    let name = "gamedata_actor_class";
    let t = table(db, name)?;
    let [actor_id, class_path] = columns(t, name, ["id", "classpath"])?;
    let mut classes: Vec<ActorClass> = Vec::new();
    for r in &t.rows {
        let Some(cid) = id(r, actor_id).filter(|c| (2_000_000..=2_999_999).contains(c)) else {
            continue;
        };
        let Some(&(base, body)) = looks.get(&cid) else {
            continue;
        };
        // Bases from 10000 are monster models, mon/mNNN.
        if !(10_000..=19_999).contains(&base) {
            continue;
        }
        let path = text(r, class_path);
        let own = by_class.get(&cid).map(Vec::as_slice).unwrap_or_default();
        let mut name = manifest.names.get(&cid).cloned().unwrap_or_else(|| {
            own.first()
                .map_or_else(|| class_tail(&path), |p| pretty(&p.name))
        });
        if name.is_empty() {
            name = format!("Class {cid}");
        }
        let equipment = match (body >> 10) & 0x3ff {
            0 => 1,
            e => e,
        };
        classes.push(ActorClass {
            id: cid,
            name,
            class_path: path,
            model: format!("m{:03}", base - 10_000),
            variant: format!("e{equipment:03}"),
            genus: own.first().map(|p| p.genus.clone()).unwrap_or_default(),
            pools: own.iter().map(|p| p.id).collect(),
            nm: nm_classes.contains(&cid),
        });
    }
    classes.sort_by_key(|c| c.id);

    let zones = zones
        .iter()
        .map(|(z, place)| Zone {
            id: z.id,
            name: z.name.clone(),
            place: Some(place.clone()),
            spawns: spawns.get(&z.id).copied().unwrap_or(0),
            layouts: layouts
                .get(&z.id)
                .into_iter()
                .flatten()
                .map(|&rid| LayoutRef { rid })
                .collect(),
        })
        .collect();
    Ok(Catalog::new(zones, classes, legacy, seeds(db), db.skipped))
}

// navgen's seeds beside the battle npcs, as tools/seed/export_mapobj.py exports them from Meteor.
fn seeds(db: &Database) -> HashMap<u32, Vec<[f32; 3]>> {
    let mut out: HashMap<u32, Vec<[f32; 3]>> = HashMap::new();
    let real = |r: &[Value], at: usize| r.get(at).and_then(Value::real).unwrap_or(0.0) as f32;
    let name = "server_eventnpc_spawn_locations";
    if let Ok(t) = table(db, name) {
        if let Ok([zone, x, y, z]) =
            columns(t, name, ["zoneid", "positionx", "positiony", "positionz"])
        {
            for r in &t.rows {
                if let Some(zone) = id(r, zone) {
                    out.entry(zone)
                        .or_default()
                        .push([real(r, x), real(r, y), real(r, z)]);
                }
            }
        }
    }
    // The table keeps each side's box as x1, y1, x2, y2 for the first zone and x1, x2, y1, y2 for
    // the second, with "y" meaning the world's z. The box's middle is where people cross.
    let name = "server_seamless_zonechange_bounds";
    if let Ok(t) = table(db, name) {
        let sides = [
            columns(
                t,
                name,
                [
                    "zoneid1",
                    "zone1_boundingbox_x1",
                    "zone1_boundingbox_x2",
                    "zone1_boundingbox_y1",
                    "zone1_boundingbox_y2",
                ],
            ),
            columns(
                t,
                name,
                [
                    "zoneid2",
                    "zone2_boundingbox_x1",
                    "zone2_boundingbox_x2",
                    "zone2_boundingbox_y1",
                    "zone2_boundingbox_y2",
                ],
            ),
        ];
        for [zone, x1, x2, z1, z2] in sides.into_iter().flatten() {
            for r in &t.rows {
                if let Some(zone) = id(r, zone) {
                    let mid = |a, b| f32::midpoint(real(r, a), real(r, b));
                    out.entry(zone)
                        .or_default()
                        .push([mid(x1, x2), 0.0, mid(z1, z2)]);
                }
            }
        }
    }
    out
}

// "wild_boar" → "Wild Boar"
fn pretty(snake: &str) -> String {
    snake
        .replace('_', " ")
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_uppercase()
                    .chain(c.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// "/Chara/Npc/Monster/Goobbue/GoobbueBig" → "Goobbue Big"
fn class_tail(path: &str) -> String {
    let tail = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let mut out = String::new();
    let mut lower = false;
    for c in tail.chars() {
        if lower && c.is_uppercase() {
            out.push(' ');
        }
        lower = c.is_lowercase();
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQL: &str = "
        CREATE TABLE `server_zones` (`id` int, `regionId` int, `zoneName` varchar(64),
          `placeName` varchar(64), PRIMARY KEY (`id`));
        INSERT INTO `server_zones` VALUES (128,101,'sea0Field01','Lower La Noscea'),
          (129,101,'sea0Field02','Western La Noscea'),(130,101,'sea0Field03','No layouts'),
          (131,101,'','An instance copy');
        CREATE TABLE `server_battlenpc_genus` (`genusId` int, `name` varchar(64),
          PRIMARY KEY (`genusId`));
        INSERT INTO `server_battlenpc_genus` VALUES (7,'Dodo');
        CREATE TABLE `server_battlenpc_pools` (`poolId` int, `actorClassId` int,
          `name` varchar(64), `genusId` int, PRIMARY KEY (`poolId`));
        INSERT INTO `server_battlenpc_pools` VALUES (11,2104001,'wild_dodo',7),
          (12,2104002,'dodo_queen',7);
        CREATE TABLE `server_battlenpc_groups` (`groupId` int, `poolId` int, `minLevel` int,
          `maxLevel` int, `respawnTime` int, `spawnType` int, `privateAreaName` varchar(32),
          `zoneId` int, PRIMARY KEY (`groupId`));
        INSERT INTO `server_battlenpc_groups` VALUES (21,11,3,5,120,0,'',128),
          (22,12,9,9,300,1,'',128);
        CREATE TABLE `server_battlenpc_spawn_locations` (`bnpcId` int, `groupId` int,
          `positionX` float, `positionY` float, `positionZ` float, PRIMARY KEY (`bnpcId`));
        INSERT INTO `server_battlenpc_spawn_locations` VALUES (32,21,1.5,2,3),(31,21,4,5,6),
          (33,22,7,8,9),(34,99,0,0,0);
        CREATE TABLE `gamedata_actor_class` (`id` int, `classPath` varchar(64),
          PRIMARY KEY (`id`));
        INSERT INTO `gamedata_actor_class` VALUES (2104001,'/Chara/Npc/Monster/Dodo/WildDodo'),
          (2104002,'/Chara/Npc/Monster/Dodo/DodoQueen'),(2104003,'/Chara/Npc/Monster/Dodo/RedDodo'),
          (1000001,'/Chara/Npc/Populace/Someone');
        CREATE TABLE `gamedata_actor_appearance` (`id` int, `base` int, `body` int,
          PRIMARY KEY (`id`));
        INSERT INTO `gamedata_actor_appearance` VALUES (2104001,10023,2048),(2104002,10023,0),
          (2104003,10024,0),(1000001,1,0);
        CREATE TABLE `server_eventnpc_spawn_locations` (`id` int, `zoneId` int, `positionX` float,
          `positionY` float, `positionZ` float, PRIMARY KEY (`id`));
        INSERT INTO `server_eventnpc_spawn_locations` VALUES (1,128,10,20,30);
        CREATE TABLE `server_seamless_zonechange_bounds` (`id` int, `zoneId1` int, `zoneId2` int,
          `zone1_boundingbox_x1` float, `zone1_boundingbox_y1` float,
          `zone1_boundingbox_x2` float, `zone1_boundingbox_y2` float,
          `zone2_boundingbox_x1` float, `zone2_boundingbox_x2` float,
          `zone2_boundingbox_y1` float, `zone2_boundingbox_y2` float, PRIMARY KEY (`id`));
        INSERT INTO `server_seamless_zonechange_bounds` VALUES (1,128,129,0,0,10,20,100,110,200,220);
    ";

    fn sample() -> Catalog {
        let mut db = Database::keeping(&TABLES);
        db.run(SQL);
        let manifest = Manifest::parse(
            "bnpcId,groupId,monster,actorClassId,nm\n\
             33,22,\"Dodo Queen, the Elder\",2104002,1\n",
        );
        let zones = server_zones(&db).unwrap();
        let layouts = HashMap::from([
            (128, vec![0x29d9_0003]),
            (129, vec![0x29d9_0004]),
            (131, vec![0x29d9_0003]),
        ]);
        assemble(&db, &manifest, &zones, &layouts).unwrap()
    }

    #[test]
    fn zones_with_layouts_come_spawns_first() {
        let c = sample();
        let ids: Vec<u32> = c.zones.iter().map(|z| z.id).collect();
        assert_eq!(
            ids,
            [128, 129],
            "zones without layouts or a name are left out"
        );
        assert_eq!(c.zones[0].spawns, 3, "a spawn with no group doesn't count");
        assert_eq!(c.zones[0].title(), "Lower La Noscea");
        assert_eq!(c.zones[0].layouts[0].rid, 0x29d9_0003);
        assert_eq!(c.skipped, 0);
    }

    #[test]
    fn classes_take_their_names_models_and_pools() {
        let c = sample();
        let ids: Vec<u32> = c.classes.iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [2_104_001, 2_104_002, 2_104_003],
            "only monster models"
        );
        let wild = c.class(2_104_001).unwrap();
        assert_eq!(wild.name, "Wild Dodo");
        assert_eq!(
            (wild.model.as_str(), wild.variant.as_str()),
            ("m023", "e002")
        );
        assert_eq!(
            (wild.genus.as_str(), wild.pools.as_slice()),
            ("Dodo", &[11][..])
        );
        assert!(!wild.nm);
        let queen = c.class(2_104_002).unwrap();
        assert_eq!(queen.name, "Dodo Queen, the Elder", "the manifest names it");
        assert_eq!(queen.variant, "e001");
        assert!(queen.nm);
        assert_eq!(
            c.class(2_104_003).unwrap().name,
            "Red Dodo",
            "named from its path"
        );
    }

    #[test]
    fn old_spawns_are_listed_by_zone() {
        let c = sample();
        let spawns = &c.legacy[&128];
        let ids: Vec<u32> = spawns.iter().map(|s| s.b).collect();
        assert_eq!(ids, [31, 32, 33]);
        assert_eq!(spawns[1].p.map(|v| (v * 10.0).round() as i32), [15, 20, 30]);
        assert_eq!((spawns[1].c, spawns[1].lv), (2_104_001, [3, 5]));
    }

    #[test]
    fn old_spawns_carry_what_their_group_says() {
        let c = sample();
        let spawns = &c.legacy[&128];
        let wild = &spawns[0];
        assert_eq!((wild.g, wild.pool, wild.respawn), (21, 11, 120));
        assert!(wild.wild);
        assert!(!spawns[2].wild, "a script places this group's spawns");

        let mut db = Database::keeping(&TABLES);
        db.run(SQL);
        db.run(
            "DROP TABLE `server_battlenpc_groups`;
             CREATE TABLE `server_battlenpc_groups` (`groupId` int, `poolId` int, `minLevel` int,
               `maxLevel` int, `zoneId` int, PRIMARY KEY (`groupId`));
             INSERT INTO `server_battlenpc_groups` VALUES (22,12,9,9,129);",
        );
        let zones = server_zones(&db).unwrap();
        let c = assemble(&db, &Manifest::default(), &zones, &HashMap::new()).unwrap();
        let old = &c.legacy[&129][0];
        assert_eq!((old.respawn, old.wild), (DEFAULT_RESPAWN, true));
    }

    #[test]
    fn seeds_are_the_old_spawns_npcs_and_crossings() {
        let c = sample();
        let mut seeds = c.zone_seeds(128);
        assert_eq!(seeds.len(), 5);
        assert_eq!(seeds.split_off(3), [[10.0, 20.0, 30.0], [5.0, 0.0, 10.0]]);
        assert_eq!(c.zone_seeds(129), [[105.0, 0.0, 210.0]]);
        assert_eq!(c.zone_seeds(1), [] as [[f32; 3]; 0]);
    }

    #[test]
    fn missing_tables_are_named() {
        let db = Database::keeping(&TABLES);
        let err = server_zones(&db).err().unwrap();
        assert!(err.contains("server_zones"));
    }

    #[test]
    fn names_and_csv_fields() {
        assert_eq!(pretty("wild_DODO  egg"), "Wild Dodo Egg");
        assert_eq!(class_tail("/Chara/Npc/Monster/GoobbueBig/"), "Goobbue Big");
        assert_eq!(csv_fields("a,\"b, \"\"c\"\"\",d\r"), ["a", "b, \"c\"", "d"]);
    }

    #[test]
    fn the_cache_is_used_only_while_its_key_matches() {
        let dir = std::env::temp_dir().join(format!("spawner-cache-{}", std::process::id()));
        let file = dir.join("catalog.json");
        write_cache(&file, "one", &sample()).unwrap();
        let back = read_cache(&file, "one").unwrap();
        assert_eq!(back.zones.len(), 2);
        assert_eq!(back.legacy[&128].len(), 3);
        assert_eq!(back.class(2_104_002).map(|c| c.nm), Some(true));
        assert!(read_cache(&file, "two").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rollback_seeds_are_left_out() {
        let dir = std::env::temp_dir().join(format!("spawner-sql-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("seed")).unwrap();
        for f in [
            "b.sql",
            "a.sql",
            "notes.txt",
            "seed/s_01.sql",
            "seed/s_02_rollback.sql",
        ] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let names: Vec<String> = sql_files(&dir)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["a.sql", "b.sql", "seed/s_01.sql"]);
    }

    // Builds the catalog from real folders. Runs only where both are set:
    //   SPAWNER_GAME_DIR=... SPAWNER_SQL_DIR=.../Data/sql cargo test real_catalog -- --nocapture
    #[test]
    #[allow(
        clippy::print_stdout,
        reason = "reports what it found when run by hand"
    )]
    fn real_catalog_builds() {
        let (Ok(game), Ok(sql)) = (
            std::env::var("SPAWNER_GAME_DIR"),
            std::env::var("SPAWNER_SQL_DIR"),
        ) else {
            return;
        };
        let (game, sql) = (Path::new(&game), Path::new(&sql));
        let started = std::time::Instant::now();
        let files = sql_files(sql).unwrap();
        let c = build(game, sql, &files, &Job::new(|_| {})).unwrap();
        println!(
            "{} zones, {} classes, {} old spawns, {} statements skipped, {:?}",
            c.zones.len(),
            c.classes.len(),
            c.legacy.values().map(Vec::len).sum::<usize>(),
            c.skipped,
            started.elapsed()
        );
        assert!(!c.zones.is_empty() && !c.classes.is_empty());
    }
}

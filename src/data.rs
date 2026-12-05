// The zone and actor class catalog and Meteor's old spawn rows, built by dev/gen_spawn_catalog.py.

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Clone, Debug)]
pub struct Zone {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub place: Option<String>,
    #[serde(default)]
    pub mesh: Option<String>,
    #[serde(default)]
    pub spawns: u32,
    // The layout files that place the zone's visible parts.
    #[serde(default)]
    pub layouts: Vec<LayoutRef>,
}

#[derive(Deserialize, Clone, Debug)]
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

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActorClass {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub class_path: String,
    pub model: String,
    pub variant: String,
    #[serde(default)]
    pub genus: String,
    #[serde(default)]
    pub pools: Vec<u32>,
    #[serde(default)]
    pub nm: bool,
}

#[derive(Deserialize, Clone, Debug)]
pub struct LegacySpawn {
    // bnpc id
    pub b: u32,
    // actor class id
    pub c: u32,
    pub p: [f32; 3],
    pub lv: [u32; 2],
}

pub struct Catalog {
    // Zones that have a collision mesh, those with spawns first.
    pub zones: Vec<Zone>,
    pub classes: Vec<ActorClass>,
    pub class_index: HashMap<u32, usize>,
    pub legacy: HashMap<u32, Vec<LegacySpawn>>,
}

impl Catalog {
    #[allow(
        clippy::expect_used,
        reason = "both files are built into the app; a test loads them"
    )]
    pub fn load() -> Catalog {
        #[derive(Deserialize)]
        struct CatalogFile {
            zones: Vec<Zone>,
            classes: Vec<ActorClass>,
        }
        #[derive(Deserialize)]
        struct LegacyFile {
            zones: HashMap<String, Vec<LegacySpawn>>,
        }
        let file: CatalogFile =
            serde_json::from_slice(include_bytes!("../data/spawn-catalog.json"))
                .expect("spawn-catalog.json");
        let legacy: LegacyFile =
            serde_json::from_slice(include_bytes!("../data/legacy-spawns.json"))
                .expect("legacy-spawns.json");
        let mut zones: Vec<Zone> = file
            .zones
            .into_iter()
            .filter(|z| z.mesh.is_some())
            .collect();
        zones.sort_by_key(|z| (z.spawns == 0, z.id));
        let class_index = file
            .classes
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect();
        Catalog {
            zones,
            classes: file.classes,
            class_index,
            legacy: legacy
                .zones
                .into_iter()
                .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
                .collect(),
        }
    }

    pub fn class(&self, id: u32) -> Option<&ActorClass> {
        self.class_index.get(&id).map(|&i| &self.classes[i])
    }

    pub fn zone(&self, id: u32) -> Option<&Zone> {
        self.zones.iter().find(|z| z.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_catalog_loads() {
        let catalog = Catalog::load();
        assert!(!catalog.zones.is_empty());
        assert!(catalog.zones.iter().all(|z| z.mesh.is_some()));
        let first = catalog.classes.first().map(|c| c.id);
        assert_eq!(first.and_then(|id| catalog.class(id)).map(|c| c.id), first);
    }
}

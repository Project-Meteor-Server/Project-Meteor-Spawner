use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
#[allow(
    clippy::struct_field_names,
    reason = "the names are the keys in the saved settings file"
)]
pub struct Settings {
    pub game_dir: String,
    pub sql_dir: String,
    pub regions_dir: String,
    pub navdraw_dir: String,
    pub maps_dir: String,
}

pub struct Folder {
    pub name: &'static str,
    pub hint: &'static str,
    pub required: bool,
    pub env: &'static str,
    pub get: fn(&mut Settings) -> &mut String,
}

pub const FOLDERS: [Folder; 5] = [
    Folder {
        name: "Game",
        hint: "The FINAL FANTASY XIV 1.x folder that holds client/ and data/. Zones and \
               their collision are read from it.",
        required: true,
        env: "SPAWNER_GAME_DIR",
        get: |s| &mut s.game_dir,
    },
    Folder {
        name: "Server data",
        hint: "Meteor's Data/sql folder. Zones, monsters and their old spawn points are read \
               from its SQL files and seeds.",
        required: true,
        env: "SPAWNER_SQL_DIR",
        get: |s| &mut s.sql_dir,
    },
    Folder {
        name: "Regions",
        hint: "Where region files are read from and saved to: Meteor's Data/spawn_regions.",
        required: true,
        env: "SPAWNER_REGIONS_DIR",
        get: |s| &mut s.regions_dir,
    },
    Folder {
        name: "Navmesh",
        hint: "Draw files from navgen export-draw. Needed to fit regions to walkable ground.",
        required: false,
        env: "SPAWNER_NAVDRAW_DIR",
        get: |s| &mut s.navdraw_dir,
    },
    Folder {
        name: "Maps",
        hint: "Zone map images from sqwt_maps.py. Needed for the zone map.",
        required: false,
        env: "SPAWNER_MAPS_DIR",
        get: |s| &mut s.maps_dir,
    },
];

impl Settings {
    // Blank folders fall back to the environment, then to `defaults`.
    pub fn resolved(mut self, mut defaults: Settings) -> Settings {
        for f in &FOLDERS {
            let value = (f.get)(&mut self);
            *value = value.trim().to_string();
            if value.is_empty() {
                *value = env_dir(f.env).unwrap_or_else(|| std::mem::take((f.get)(&mut defaults)));
            }
        }
        self
    }

    pub fn missing(&self) -> Vec<&'static str> {
        let mut s = self.clone();
        FOLDERS
            .iter()
            .filter(|f| f.required && (f.get)(&mut s).trim().is_empty())
            .map(|f| f.name)
            .collect()
    }
}

fn env_dir(name: &str) -> Option<String> {
    let v = std::env::var(name).ok()?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

pub fn file() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("meteor-spawner")
        .join("settings.json")
}

// A dev build started inside the ffxiv-pc workspace finds its folders there.
pub fn workspace_defaults() -> Settings {
    if !cfg!(debug_assertions) {
        return Settings::default();
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let dir = |rel: &str| {
        workspace
            .join(rel)
            .canonicalize()
            .ok()
            .filter(|p| p.is_dir())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    Settings {
        game_dir: dir("retail/FINAL FANTASY XIV"),
        sql_dir: dir("meteor-develop/Data/sql"),
        regions_dir: dir("meteor-develop/Data/spawn_regions"),
        navdraw_dir: dir("navmeshes/draw"),
        maps_dir: dir("sqwt-web/out/map"),
    }
}

pub fn read_saved(file: &Path) -> Settings {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn load() -> Settings {
    read_saved(&file()).resolved(workspace_defaults())
}

// Saves the folders and returns them as they now resolve.
pub fn save(mut settings: Settings) -> Result<Settings, String> {
    for f in &FOLDERS {
        let v = (f.get)(&mut settings);
        *v = v.trim().to_string();
    }
    let file = file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(&file, json).map_err(|e| e.to_string())?;
    Ok(settings.resolved(workspace_defaults()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_folder_beats_environment_beats_default() {
        std::env::set_var("SPAWNER_MAPS_DIR", "/from/env");
        std::env::set_var("SPAWNER_NAVDRAW_DIR", "   ");
        let saved = Settings {
            game_dir: " /saved/game ".into(),
            ..Default::default()
        };
        let defaults = Settings {
            game_dir: "/default/game".into(),
            sql_dir: "/default/sql".into(),
            maps_dir: "/default/maps".into(),
            navdraw_dir: "/default/nav".into(),
            ..Default::default()
        };
        let got = saved.resolved(defaults);
        std::env::remove_var("SPAWNER_MAPS_DIR");
        std::env::remove_var("SPAWNER_NAVDRAW_DIR");

        assert_eq!(got.game_dir, "/saved/game");
        assert_eq!(got.maps_dir, "/from/env");
        assert_eq!(
            got.navdraw_dir, "/default/nav",
            "a blank variable counts as unset"
        );
        assert_eq!(got.regions_dir, "");
        assert_eq!(got.missing(), vec!["Regions"]);
    }

    #[test]
    fn older_settings_files_still_load() {
        let dir = std::env::temp_dir().join(format!("meteor_spawner_saved_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, r#"{"gameDir":"/g","somethingOld":1}"#).unwrap();
        assert_eq!(read_saved(&file).game_dir, "/g");
        assert_eq!(read_saved(&dir.join("missing.json")), Settings::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}

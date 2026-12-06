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
    pub maps_dir: String,
}

// The folder meant by a pick, or what is wrong with the pick.
pub type Find = fn(&Path) -> Result<PathBuf, &'static str>;

pub struct Folder {
    pub name: &'static str,
    pub hint: &'static str,
    pub required: bool,
    pub env: &'static str,
    pub get: fn(&mut Settings) -> &mut String,
    // None when the app can't tell a right folder from a wrong one.
    pub find: Option<Find>,
    // The folder used while this one is left empty, when there is one.
    pub unset: fn(&Settings) -> Option<String>,
}

pub const FOLDERS: [Folder; 4] = [
    Folder {
        name: "Game",
        hint: "The FINAL FANTASY XIV 1.x folder that holds client/ and data/. Zones and \
               their collision are read from it.",
        required: true,
        env: "SPAWNER_GAME_DIR",
        get: |s| &mut s.game_dir,
        find: None,
        unset: |_| None,
    },
    Folder {
        name: "SQL",
        hint: "The folder named sql inside Meteor's Data folder, the one that holds \
               server_zones.sql. Zones, monsters and their legacy spawn points are read from \
               its SQL files and seeds.",
        required: true,
        env: "SPAWNER_SQL_DIR",
        get: |s| &mut s.sql_dir,
        find: Some(sql_folder),
        unset: |_| None,
    },
    Folder {
        name: "Regions",
        hint: "Where region files are read from and saved to. Left empty, it is the \
               spawn_regions folder beside the SQL folder, where Meteor loads them from. A \
               zone with no file there starts with regions made from its legacy spawn points.",
        required: false,
        env: "SPAWNER_REGIONS_DIR",
        get: |s| &mut s.regions_dir,
        find: None,
        unset: |s| regions_beside(&s.sql_dir),
    },
    Folder {
        name: "Maps",
        hint: "Zone map images from sqwt_maps.py. Needed for the zone map.",
        required: false,
        env: "SPAWNER_MAPS_DIR",
        get: |s| &mut s.maps_dir,
        find: None,
        unset: |_| None,
    },
];

const NOT_SQL: &str =
    "This folder has no .sql files. Pick the folder named sql inside Meteor's Data folder.";
// How much of a folder is looked through for an .sql file.
const MAX_LISTED: usize = 4096;

// The SQL folder meant by a pick: the folder itself when it holds .sql files, else the sql folder
// inside it, for when Meteor's Data folder or all of Meteor was picked.
pub fn sql_folder(picked: &Path) -> Result<PathBuf, &'static str> {
    let inside = [picked.join("sql"), picked.join("Data").join("sql")];
    let mut tried = std::iter::once(picked.to_path_buf()).chain(inside);
    tried.find(|dir| has_sql(dir)).ok_or(NOT_SQL)
}

fn has_sql(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.take(MAX_LISTED).flatten().any(|entry| {
        let path = entry.path();
        let sql = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("sql"));
        sql && path.is_file()
    })
}

// Meteor keeps its region files in spawn_regions, beside its sql folder.
pub fn regions_beside(sql: &str) -> Option<String> {
    let sql = sql.trim();
    let data = Path::new(sql).parent().filter(|_| !sql.is_empty())?;
    Some(data.join("spawn_regions").to_string_lossy().into_owned())
}

impl Settings {
    // Blank folders fall back to the environment, then to `defaults`, then to the folder that
    // stands in for them.
    pub fn resolved(mut self, mut defaults: Settings) -> Settings {
        for f in &FOLDERS {
            let value = (f.get)(&mut self);
            *value = value.trim().to_string();
            if value.is_empty() {
                *value = env_dir(f.env).unwrap_or_else(|| std::mem::take((f.get)(&mut defaults)));
            }
        }
        self.stood_in()
    }

    // Folders still empty take the folder that stands in for them, when there is one.
    fn stood_in(mut self) -> Settings {
        for f in &FOLDERS {
            if (f.get)(&mut self).is_empty() {
                let stand_in = (f.unset)(&self).unwrap_or_default();
                *(f.get)(&mut self) = stand_in;
            }
        }
        self
    }

    // The folders as the settings page starts with them. A folder that is only standing in for
    // an empty one is left empty, so that it goes on following the folder it comes from.
    pub fn draft(&self) -> Settings {
        let mut draft = self.clone();
        for f in &FOLDERS {
            if (f.unset)(self).is_some_and(|unset| unset == *(f.get)(&mut draft)) {
                (f.get)(&mut draft).clear();
            }
        }
        draft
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

// Saves the folders and returns them as they now resolve. A folder typed in is taken as a pick
// of it would be.
pub fn save(mut settings: Settings) -> Result<Settings, String> {
    for f in &FOLDERS {
        let v = (f.get)(&mut settings);
        *v = v.trim().to_string();
        let found = f.find.filter(|_| !v.is_empty());
        if let Some(Ok(found)) = found.map(|find| find(Path::new(v.as_str()))) {
            *v = found.to_string_lossy().into_owned();
        }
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
        std::env::set_var("SPAWNER_SQL_DIR", "   ");
        let saved = Settings {
            game_dir: " /saved/game ".into(),
            ..Default::default()
        };
        let defaults = Settings {
            game_dir: "/default/game".into(),
            sql_dir: "/default/sql".into(),
            maps_dir: "/default/maps".into(),
            ..Default::default()
        };
        let got = saved.resolved(defaults);
        std::env::remove_var("SPAWNER_MAPS_DIR");
        std::env::remove_var("SPAWNER_SQL_DIR");

        assert_eq!(got.game_dir, "/saved/game");
        assert_eq!(got.maps_dir, "/from/env");
        assert_eq!(
            got.sql_dir, "/default/sql",
            "a blank variable counts as unset"
        );
        assert_eq!(got.missing(), Vec::<&str>::new());
        assert_eq!(Settings::default().missing(), ["Game", "SQL"]);
    }

    #[test]
    fn regions_are_kept_beside_the_sql_folder_until_a_folder_is_set() {
        let beside = |sql: &str| regions_beside(sql).map(PathBuf::from);
        let data = Path::new("/meteor/Data");
        assert_eq!(beside("/meteor/Data/sql"), Some(data.join("spawn_regions")));
        assert_eq!(
            beside(" /meteor/Data/sql/ "),
            Some(data.join("spawn_regions"))
        );
        assert_eq!(beside(""), None);

        let saved = Settings {
            sql_dir: "/meteor/Data/sql".into(),
            ..Default::default()
        };
        let got = saved.clone().stood_in();
        assert_eq!(Path::new(&got.regions_dir), data.join("spawn_regions"));
        assert_eq!(got.draft(), saved, "the page shows it as not set");

        let own = Settings {
            regions_dir: "/my/regions".into(),
            ..saved
        };
        let got = own.clone().stood_in();
        assert_eq!(got.regions_dir, "/my/regions");
        assert_eq!(got.draft(), own);
        assert_eq!(Settings::default().stood_in(), Settings::default());
    }

    #[test]
    fn the_sql_folder_is_found_inside_what_was_picked() {
        let root = std::env::temp_dir().join(format!("meteor_spawner_sql_{}", std::process::id()));
        let sql = root.join("Data").join("sql");
        std::fs::create_dir_all(sql.join("seed")).unwrap();
        std::fs::create_dir_all(root.join("Data").join("scripts")).unwrap();
        std::fs::write(sql.join("server_zones.SQL"), "").unwrap();
        std::fs::write(root.join("Data").join("notes.txt"), "").unwrap();

        assert_eq!(sql_folder(&sql), Ok(sql.clone()));
        assert_eq!(sql_folder(&root.join("Data")), Ok(sql.clone()));
        assert_eq!(sql_folder(&root), Ok(sql.clone()));
        assert_eq!(sql_folder(&root.join("Data").join("scripts")), Err(NOT_SQL));
        assert_eq!(sql_folder(&sql.join("seed")), Err(NOT_SQL));
        assert_eq!(sql_folder(&root.join("missing")), Err(NOT_SQL));
        let _ = std::fs::remove_dir_all(root);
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

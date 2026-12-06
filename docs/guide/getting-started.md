# Getting started

## What you need

- **Rust 1.95 or newer.**
- **Your own copy of FINAL FANTASY XIV 1.23b.** The app ships no game data.
- **A Project Meteor checkout,** for its `Data/sql` and `Data/spawn_regions` folders.
- **On Linux:** `libxkbcommon-dev`, `libwayland-dev` and `pkg-config`.

The app is built and tested on macOS. Windows and Linux share the code but have had less testing.

## Build and run

```bash
cargo run                # debug build
cargo build --release    # release binary in target/release/
cargo test               # unit tests
```

Judge size and memory by the release build only. Debug builds are much bigger and slower.

## First start

The app opens Settings and asks where things are:

| Folder      | Needed | What it is                                                                 |
| ----------- | ------ | -------------------------------------------------------------------------- |
| Game        | yes    | The FINAL FANTASY XIV 1.x install, the folder with `client/` and `data/`. The zones and their collision are read from it. |
| Server data | yes    | Meteor's `Data/sql`. The zone list, monsters and old spawn points are read from its SQL files and seeds. |
| Regions     | yes    | Where region files are read and saved: Meteor's `Data/spawn_regions`.      |
| Maps        | no     | Zone map images. Not used yet.                                             |

To try the app without touching your server's files, point Regions at a copy of `Data/spawn_regions`.

The app reads only the folders you give it. It writes only region files, and [what it keeps](#what-the-app-keeps)
in the system cache folder. It never writes to the game folder.

## Folders from the environment

You can also set a folder with an environment variable. A folder saved in Settings wins over the variable.

| Folder      | Variable              |
| ----------- | --------------------- |
| Game        | `SPAWNER_GAME_DIR`    |
| Server data | `SPAWNER_SQL_DIR`     |
| Regions     | `SPAWNER_REGIONS_DIR` |
| Maps        | `SPAWNER_MAPS_DIR`    |

## What the app keeps

The app replays the SQL files in memory, the way a fresh import would: the dumps in name order, then the seeds
in `seed/`, leaving out rollbacks. It needs no database server. What it reads is kept in the system cache
folder (`meteor-spawner/catalog.json`) and read again only when an SQL file changes. Each zone's collision and
navmesh are kept there too (`meteor-spawner/collision/` and `meteor-spawner/navmesh/`, held under 512 MB
together). The collision is read from the game again only when the game files it comes from change or the app
is updated. The navmesh is built again only then, or when the zone's spawn points change.

Settings lists the three under Caches, with how much of each is kept, and can clear one or all of them. Clearing
is safe: what is cleared is read or built again the next time it is needed, and that one time is slower.

Next: [Controls](controls.md).

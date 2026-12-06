# Getting started

## What you need

- **Your own copy of FINAL FANTASY XIV 1.23b.** The app ships no game data.
- **A Project Meteor checkout,** for its `Data/sql` folder. Region files go in `Data/spawn_regions` beside
  it. That folder need not be there yet.

The app is built and tested on macOS. Windows and Linux share the code but have had less testing.

## Download

Get the file for your system from the
[latest release](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/releases/latest), unpack it
and start the app inside.

| System               | File                                           |
| -------------------- | ---------------------------------------------- |
| macOS, Apple silicon | `meteor-spawner-<version>-macos-arm64.zip`     |
| macOS, Intel         | `meteor-spawner-<version>-macos-x86_64.zip`    |
| Windows, x86-64      | `meteor-spawner-<version>-windows-x86_64.zip`  |
| Windows, arm64       | `meteor-spawner-<version>-windows-arm64.zip`   |
| Linux, x86-64        | `meteor-spawner-<version>-linux-x86_64.tar.gz` |
| Linux, arm64         | `meteor-spawner-<version>-linux-arm64.tar.gz`  |

`SHA256SUMS` in the release lists a checksum for each file.

The downloads are not signed with an Apple or Microsoft developer certificate, so the system asks before it
runs them the first time:

- **macOS** (11 or newer): open the app once and close the warning. Then choose Open Anyway under System
  Settings > Privacy & Security.
- **Windows:** when SmartScreen stops the app, choose More info, then Run anyway.

The Linux downloads are built on Ubuntu 24.04 and need glibc 2.39 or newer. They also expect what a desktop
already has: Wayland or X11, and a Vulkan or OpenGL driver.

## Build it yourself

You need Rust 1.95 or newer. On Linux you also need `libxkbcommon-dev`, `libwayland-dev` and `pkg-config`.

```bash
cargo run                # debug build
cargo build --release    # release binary in target/release/
cargo test               # unit tests
```

Judge size and memory by the release build only. Debug builds are much bigger and slower.

## First start

The app opens Settings and asks where things are:

| Folder  | Needed | What it is                                                                     |
| ------- | ------ | ------------------------------------------------------------------------------ |
| Game    | yes    | The FINAL FANTASY XIV 1.x install, the folder with `client/` and `data/`. The zones and their collision are read from it. |
| SQL     | yes    | The folder named `sql` inside Meteor's `Data` folder, the one that holds `server_zones.sql`. The zone list, monsters and legacy spawn points are read from its SQL files and seeds. |
| Regions | no     | Where region files are read and saved. Left empty, it is `spawn_regions` beside the SQL folder: Meteor's `Data/spawn_regions`. |
| Maps    | no     | Zone map images. Not used yet.                                                 |

If you pick Meteor's `Data` folder or the whole checkout for SQL, the app takes the `sql` folder inside it.
Settings says so under the field when a folder has no `.sql` files.

You don't need region files to start. A zone with no file yet opens with regions
[made from its legacy spawn points](region-files.md#a-zone-with-no-file-yet).

To try the app without touching your server's files, point Regions at another folder: an empty one, or a copy
of `Data/spawn_regions`.

The app reads only the folders you give it. It writes only region files, and [what it keeps](#what-the-app-keeps)
in the system cache folder. It never writes to the game folder.

## Folders from the environment

You can also set a folder with an environment variable. A folder saved in Settings wins over the variable.

| Folder  | Variable              |
| ------- | --------------------- |
| Game    | `SPAWNER_GAME_DIR`    |
| SQL     | `SPAWNER_SQL_DIR`     |
| Regions | `SPAWNER_REGIONS_DIR` |
| Maps    | `SPAWNER_MAPS_DIR`    |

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

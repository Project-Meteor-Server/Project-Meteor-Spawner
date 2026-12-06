<p align="center">
  <img src="docs/images/banner.jpg" alt="A meteor drawn in thin lines over a contour map, with one region outlined on the ground" width="100%">
</p>

# Meteor Spawner

[![CI](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/actions/workflows/ci.yml/badge.svg)](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/actions/workflows/ci.yml)
[![License: GPL v3 only](https://img.shields.io/badge/license-GPL--3.0--only-blue.svg)](LICENSE)
[![Rust 1.95+](https://img.shields.io/badge/rust-1.95%2B-orange.svg)](https://www.rust-lang.org)
[![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg)](#what-you-need)
[![Release](https://img.shields.io/github/v/release/Project-Meteor-Server/Project-Meteor-Spawner)](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/releases)

A desktop editor for where monsters spawn in FINAL FANTASY XIV 1.x (1.23b).

Open a zone, fly around it, outline spawn regions on the ground and save. The app writes the region files
[Project Meteor](https://github.com/Project-Meteor-Server) loads from `Data/spawn_regions`, so what you draw is
what the server spawns.

<p align="center">
  <img src="docs/images/editor.webp" alt="The editor with a region selected: the region list on the left, the zone in the middle with the region outlined on the ground, and the region's properties on the right" width="100%">
</p>

- **Native.** One Rust program built on `egui` and `wgpu`. No browser engine, no runtime to install.
- **Small.** The release binary is under 6 MB. With a large zone open and drawn it uses about 230 MB of memory,
  and under 400 MB while it loads. An idle window uses no CPU.
- **Offline.** It makes no network requests.
- **Careful with your files.** It reads only the folders you give it and writes only region files. It never
  writes to the game folder.
- **Everywhere.** macOS, Windows and Linux, on x86-64 and arm64.

## Contents

- [What you need](#what-you-need)
- [Build and run](#build-and-run)
- [First start](#first-start)
- [Using it](#using-it)
- [Region files](#region-files)
- [What is not done yet](#what-is-not-done-yet)
- [Contributing](#contributing)
- [Credits](#credits)
- [License](#license)

## What you need

- **Rust 1.95 or newer.**
- **Your own copy of FINAL FANTASY XIV 1.23b.** The app ships no game data.
- **A Project Meteor checkout,** for its `Data/sql` and `Data/spawn_regions` folders.
- **On Linux:** `libxkbcommon-dev`, `libwayland-dev` and `pkg-config`.

## Build and run

```bash
cargo run                # debug build
cargo build --release    # release binary in target/release/
cargo test               # unit tests
```

Judge size and memory by the release build only. Debug builds are much bigger and slower.

## First start

The app opens Settings and asks where things are:

| Folder    | Needed | What it is                                                             |
| --------- | ------ | ---------------------------------------------------------------------- |
| Game      | yes    | The FINAL FANTASY XIV 1.x install, the folder with `client/` and `data/`. The zones and their collision are read from it. |
| Server data | yes  | Meteor's `Data/sql`. The zone list, monsters and old spawn points are read from its SQL files and seeds. |
| Regions   | yes    | Where region files are read and saved: Meteor's `Data/spawn_regions`.  |
| Maps      | no     | Zone map images. Not used yet.                                         |

You can also set a folder with an environment variable. A folder saved in Settings wins over the variable.

| Folder    | Variable                |
| --------- | ----------------------- |
| Game      | `SPAWNER_GAME_DIR`      |
| Server data | `SPAWNER_SQL_DIR`     |
| Regions   | `SPAWNER_REGIONS_DIR`   |
| Maps      | `SPAWNER_MAPS_DIR`      |

To try the app without touching your server's files, point Regions at a copy of `Data/spawn_regions`.

The app replays the SQL files in memory, the way a fresh import would: the dumps in name order, then the seeds
in `seed/`, leaving out rollbacks. It needs no database server. What it reads is kept in the system cache
folder (`meteor-spawner/catalog.json`) and read again only when an SQL file changes. Each zone's navmesh is
kept there too (`meteor-spawner/navmesh/`, held under 512 MB) and built again only when the zone's collision or
spawn points change.

## Using it

Pick a zone in the header. The regions it already has are listed on the left and drawn on the ground.

### Look around

| Do this              | To                    |
| -------------------- | --------------------- |
| Right-drag           | Look                  |
| `W` `A` `S` `D`      | Move                  |
| `Q` / `E`            | Go down / up          |
| Hold `Shift`         | Move faster           |
| Mouse wheel          | Change the fly speed  |
| `F`                  | Fly to the selected region |

Double-click a region in the list to select it and fly to it.

### Find a region

The list groups regions under their actor class, the lowest levels first. Click a heading to fold its regions
away. **By class** above the list switches to the file's order and back. Regions that share a name get a number
after it, in file order: the number is only shown, the file keeps the name as it is.

Press `/` to type in the filter. It takes parts of a region's name, its class or its NM's name, a level (`27`)
or a level range (`20-30`), and every word has to match. `Esc` clears it.

A star marks a region with a notorious monster lottery and a red dot one the server would trip on; hover the
row to read why. **NM** and **Problems** under the filter list only those.

### Draw a region

1. Press `R`, or click the draw tool. With no class picked yet, the class picker opens: pick the monster the
   region is for, and drawing starts.
2. Click points on the ground to outline the region.
3. Press `Enter`, or click the first point, to close it.

`Backspace` removes the last point. `Esc` cancels. `C` picks another class and keeps the points.

The new region starts at the levels that class's legacy spawn points have in the zone, or at 1 to 1 when it
has none there.

### Pick an actor class

The class picker lists the actor classes with their id, model, genus and pools, and how many legacy spawn
points and regions each has in the open zone. What a pick does depends on how you opened it:

| Do this                                        | To                                                  |
| ---------------------------------------------- | --------------------------------------------------- |
| `R` with no class picked                       | Pick the class and start drawing                    |
| `C` with no region selected, or while drawing  | Pick another class and draw with it                 |
| `C` on a region, or click its class on the right | Change its class: it takes the class's name and first pool, and keeps its levels |
| **Add NM** in a region's lottery               | Add that notorious monster to the lottery           |

Type to search by name, id, model or genus. **Show** narrows the list to the classes in this zone, the ones
you picked last, the ones in pools or the notorious monsters, and **Genus** to one kind of monster. `Up` and
`Down` move through the list, `Enter` or a double-click picks, `Tab` goes between the search and the filters,
and `Esc` cancels.

<p align="center">
  <img src="docs/images/class-picker.webp" alt="The class picker: the filters on the left, the actor classes with their legacy spawn points and regions in the zone, and what the pick will do at the bottom" width="100%">
</p>

### Edit a region

| Do this                    | To                      |
| -------------------------- | ----------------------- |
| Click a region             | Select it               |
| Drag a corner              | Move the corner         |
| `Shift`-drag inside        | Move the whole region   |
| Click an edge dot          | Add a corner there; keep the button down to drag it into place |
| Double-click an edge       | Add a corner            |
| `Alt`-click a corner       | Remove the corner       |

The selected region shows its corners, and a dot in the middle of every edge long enough to carry one. The
corner under the pointer names itself: which corner it is and where it stands. A bar at the bottom of the view
holds how many monsters the region keeps up, their levels, **Frame** and **Delete**.

The **Under cursor** card in the view's top right corner says what the pointer is on, with either tool: the
place, what the navmesh has there (walkable ground, water, ground monsters keep off, or nothing), the region and
its corner, and the nearest legacy spawn point.

<p align="center">
  <img src="docs/images/edit-region.webp" alt="A selected region in the 3D view: its corners and edge dots, the corner under the pointer naming itself, the bar at the bottom and the Under cursor card" width="640">
</p>

The panel on the right says what the selected region does in a sentence, then holds its name, class, how many
monsters it keeps up, their levels, how long they take to come back, and its notorious monster lottery. A
problem the server would trip on shows in red under the field that causes it.

With no region selected, the panel sums up the zone: its regions, the monsters up at once, the NM lotteries,
the problems, and the legacy classes that have no region yet. **Draw** next to one picks that class and starts
drawing.

Drag a number in that panel sideways to change it. `Shift` makes the drag finer and `Ctrl` goes by 5. Click a
number to type one: `Enter` keeps it, `Esc` puts the old value back, and `Up` and `Down` step it.

### Save and undo

| Keys                              | To                          |
| --------------------------------- | --------------------------- |
| `Ctrl+S` (`Cmd+S` on macOS)       | Save the zone's region file |
| `Ctrl+Z` (`Cmd+Z` on macOS)       | Undo, up to 100 steps       |

The app asks before it throws away changes you have not saved.

### Other things

- **Legacy spawn points:** the rail on the left can show the spawn points from Meteor's database, to draw
  regions around.
- **Navmesh:** the rail can show where monsters can reach. The app builds it from the zone's collision the
  way the server's navmesh tools (navgen) do, as the last step of loading a zone: doors stand open, tiles
  join, drops off ledges lead one way, and ground no spawn point, npc or zone crossing reaches is left out.
  Walkable water shows in blue, and ground the game would draw a monster off (a cave roof, deep water) in
  red, since monsters keep off it. The status bar says how many of those points are off the mesh. Lifts and
  swinging gates count as standing still, the ground borrowed from the zone next door at a seamless border
  isn't built, and navgen's own per-zone fixes aren't read.
- **Reduce motion:** a switch in Settings turns off fades, slides and camera flights.

## Region files

Each zone has one JSON file in the Regions folder, named after the zone: `128_sea0Field01.json`, for example.

The files are shared with Meteor. The app keeps fields it does not know about, so opening and saving a file
that has not been edited leaves it byte for byte the same. Don't rename fields or change their shape without
agreeing it in an issue first.

## What is not done yet

The zone is drawn from your game files with its own textures and the game's own shader programs, lit by its
region's clear weather at 10:00: the sun, fog and environment map come from the game's weather files. The sky
behind the zone is that environment map, not the game's sky dome, and there are no clouds, sun disc, glare or
sun shadows yet. Still to come:

- Monster models
- Fitting regions to walkable ground with the navmesh, and the navmesh's moving gates and seams
- The zone map

The app is built and tested on macOS. Windows and Linux share the code but have had less testing.

## Contributing

Issues and pull requests are welcome. Read these first:

| Guide                                        | What it covers                                        |
| -------------------------------------------- | ----------------------------------------------------- |
| [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md) | Issues, pull requests and commits                     |
| [docs/AI.md](docs/AI.md)                     | Rules for AI tools, and for comments and commit messages |
| [docs/CODE_QUALITY.md](docs/CODE_QUALITY.md) | Formatting, lints, dependencies, size and memory      |
| [docs/MOTION.md](docs/MOTION.md)             | How things move on screen                             |

Before you push, run the four checks:

```bash
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo deny check
```

Never commit game files or anything extracted from them. Report security problems to the maintainers
privately, not in a public issue.

### Where things are

```
src/
  main.rs       Entry point
  app.rs        The editor: what is open and selected, loading, saving, undo, shortcuts
  app/          The 3D view, the panels and the dialogs
  regions.rs    Region files: read, edit, write
  ground.rs     Collision triangles: ray picks and ground height
  navmesh.rs    The navmesh, built as the server's navgen builds it, and its cache (navmesh/)
  job.rs        A load's steps and progress
  data.rs       Zones, monsters and old spawn points from Meteor's SQL files, and their cache
  sql.rs        Replays SQL files into tables in memory
  drape.rs      Lays a region onto the ground
  camera.rs     Fly camera
  theme.rs      Colors, fonts, icons, motion and shared widgets
  gfx.rs        Drawing with wgpu
  zone.rs       Reads the zone's collision, models, materials and textures from the game folder
  zonegfx.rs    Draws the zone with the game's materials, and the sky behind it
  xiv/          Game file readers and the shader translator
assets/         Fonts and icons, built into the app
```

## Credits

- [Project Meteor](https://github.com/Project-Meteor-Server), the server this editor is for.
- [Geist](https://vercel.com/font) fonts, under the SIL Open Font License ([assets/OFL.txt](assets/OFL.txt)).
- [Lucide](https://lucide.dev) icons ([assets/LUCIDE-LICENSE.txt](assets/LUCIDE-LICENSE.txt)).
- The look is Linkshell's "Hairline" design.

## License

Meteor Spawner is free software under the [GNU General Public License, version 3 only](LICENSE)
(`GPL-3.0-only`). The fonts and icons
in `assets/` keep their own licenses, listed above.

FINAL FANTASY XIV is a trademark of Square Enix. This project is not affiliated with or endorsed by Square Enix.

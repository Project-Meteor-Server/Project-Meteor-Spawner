# Meteor Spawner

A desktop editor for where monsters spawn in a FINAL FANTASY XIV 1.x (1.23b) zone. It draws the zone's
collision mesh, lets you outline spawn regions on the ground, and writes the region files
Project Meteor loads from `Data/spawn_regions`.

It is one native program (Rust, `egui`, `wgpu`). No browser engine, no network access.

## Run it

You need Rust 1.95 or newer.

```bash
cargo run              # debug build
cargo build --release  # release binary in target/release/
```

On Linux, install `libxkbcommon-dev`, `libwayland-dev` and `pkg-config` first.

## Folders

On first start the app opens Settings and asks for its folders:

| Folder    | Needed | What it is                                                            |
| --------- | ------ | --------------------------------------------------------------------- |
| Game      | yes    | The FINAL FANTASY XIV 1.x install (holds `client/` and `data/`).      |
| Collision | yes    | One `<zone>.obj` collision mesh per zone.                             |
| Regions   | yes    | Where region files are read and saved: Meteor's `Data/spawn_regions`. |
| Navmesh   | no     | Draw files from `navgen export-draw`.                                 |
| Maps      | no     | Zone map images.                                                      |

Each can also be set with an environment variable (`SPAWNER_GAME_DIR`, `SPAWNER_COLLISION_DIR`,
`SPAWNER_REGIONS_DIR`, `SPAWNER_NAVDRAW_DIR`, `SPAWNER_MAPS_DIR`). A folder saved in Settings wins.

The app reads only inside these folders and writes only region files. It ships no game data; you bring your
own copy of the game.

## Using it

- **Look around:** right-drag to look, `W` `A` `S` `D` to move, `Q`/`E` down and up, `Shift` to go faster,
  mouse wheel to change speed.
- **Select:** click a region in the view or in the list. `F` frames it.
- **Draw:** pick an actor class on the left, press `R`, click points on the ground, then `Enter` (or click
  the first point) to close the region.
- **Edit:** drag a corner to move it, `Shift`-drag inside to move the whole region, double-click an edge to
  add a corner, `Alt`-click a corner to remove it.
- **Save:** `Ctrl+S` (`Cmd+S` on macOS). `Ctrl+Z` undoes.

## Not done yet

The zone's real geometry, monster models, fitting regions to the navmesh and the zone map are not in the
native app yet. Until then the collision mesh stands in for the zone.

## Contributing

Read [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md), [docs/AI.md](docs/AI.md) and
[docs/CODE_QUALITY.md](docs/CODE_QUALITY.md) first.

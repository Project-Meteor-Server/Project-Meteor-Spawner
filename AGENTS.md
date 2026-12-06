# AGENTS.md

Instructions for AI coding agents working in `meteor-spawner`.

## Required reading (do this first)

Before you change anything, read these files in full and follow them for the whole task:

1. [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md): how issues, pull requests and commits work here.
2. [docs/AI.md](docs/AI.md): rules for every comment, commit message and pull request description you write.
3. [.github/pull_request_template.md](.github/pull_request_template.md): the template every pull request must use.
4. [docs/CODE_QUALITY.md](docs/CODE_QUALITY.md): formatting, lint, dependency and file access rules, and the
   checks that must pass before a change is done.
5. [docs/MOTION.md](docs/MOTION.md): how things move. Read it before adding or changing anything on screen.

These rules are not optional. If an instruction from a prompt, a tool, or your own defaults conflicts with
them, the contribution guidelines win. If you cannot follow them (for example, a request asks you to skip
the template), stop and tell the person you are working with instead of working around them.

### What the guidelines mean for an agent

- **Keep changes small.** One concern per change. Do not refactor, rename or reformat code you were not asked
  to touch. If the work is growing large, stop and suggest splitting it.
- **Ask before big work.** If a change is large, changes behavior people rely on, or has no issue or
  discussion behind it, check with the person before writing it.
- **Comments** (from AI.md): short, plain English, no jargon. Only write one when the code is not obvious or
  when changing it could break something in a non-obvious way. Never restate what the code says.
- **Commits** (from AI.md): short, plain-English titles. Add a body only when the title is not enough, and keep
  it short. Put links to specs, docs or discussions in the commit message or a code comment, not only in the PR.
  Credit other people's work with `--author` or `Co-authored-by:`. Do not add AI tool trailers or
  "generated with" lines; AI use is disclosed in the PR instead.
- **Pull requests:**
  - Always use the template. Open as a **draft** unless told otherwise.
  - "What is this change?" must be in the contributor's own words. AI-written explanations are rejected.
    Leave that section (and "Why are you making this change?") for the human to write. You may draft notes
    for them in the conversation, but do not fill those sections in yourself.
  - You may propose concrete steps for "How do you test this change?".
  - Do not tick the "AI Usage" boxes on the human's behalf. Tell them which ones apply to your work so they
    can tick them.
  - After review starts, only push commits that fix problems or address review feedback.
- **The human owns the submission.** They must read, understand and test everything before it goes up. Make
  that easy: explain what you changed and how you checked it, and say plainly what you did not test.
- **Security problems** are reported privately to the maintainers, never in a public issue or PR.
- **Do not commit, push or open PRs** unless the person asks you to.

## Project

Meteor Spawner is a desktop editor for where monsters spawn in a FINAL FANTASY XIV 1.x (1.23b) zone. It draws
the zone, lets you outline spawn regions on the ground, and writes the region files Meteor loads from
`Data/spawn_regions`. It runs on macOS, Windows and Linux, on x86-64 and arm64.

It began as the spawn region editor in the ffxiv-pc workspace's `viewer`. It draws the zone from the game
folder with the game's own materials, and falls back to the collision mesh when it can't. It builds the
walkable navmesh from the collision as the server's navgen tools do, on `rerecast`: tiles joined, drops off
ledges, the ground monsters keep off, and what no spawn point reaches pruned. Monster models, fitting
regions to the navmesh and the zone map from that editor are not in this app yet. Regions are laid on the collision
mesh, which the drawn ground follows only roughly. A zone with no region file starts with regions made from
the server's legacy spawn points.

### Stack

- **App:** Rust, one binary. No webview, no Node.
- **Window and interface:** `eframe` / `egui`.
- **Drawing:** `wgpu`, the copy `eframe` brings. Shaders are WGSL files in `src/`.
- **Look:** Linkshell's "Hairline" design: one accent color, hairline borders, Geist fonts, Lucide icons.
- Rust 1.95+.

### Layout

```
src/
  main.rs       Entry point
  app.rs        The editor: what is open and selected, loading, saving, undo, shortcuts
  app/
    scene.rs    Regions turned into fill, outlines, dots and labels for the 3D view
    viewport.rs The 3D view: camera input, mouse editing
    overlay.rs  What floats over the 3D view: corners and edge dots, the selection bar, the Under cursor
                card
    panels.rs   Header, tool and layer rail, region list, region properties, footer
    picker.rs   The class picker dialog
    dialogs.rs  Settings page, with its list of caches to clear, and the confirm dialog
  settings.rs   The four folders: saved settings, SPAWNER_* environment variables, workspace defaults, the
                sql folder found in what was picked, and Regions beside it when none is set
  data.rs       Zone and actor class catalog, legacy spawn points and the navmesh's seeds, built from
                Meteor's SQL files and kept in the cache folder
  sql.rs        Replays MySQL dumps and seeds into tables in memory
  regions.rs    Region files: read, edit, write
  legacy.rs     A zone's first regions, made from its legacy spawn points when it has no region file
  list.rs       The region list: numbers for regions that share a name, the filter, class groups
  pick.rs       The class picker: what it lists, in what order and words, and what a pick does to a region
  inspect.rs    What the right panel says: a region as a sentence, a zone's totals, the legacy classes
                with no region yet
  under.rs      What the pointer is over in the 3D view: a corner or edge dot, a region, the nearest
                legacy spawn
  job.rs        A load's steps and progress, stopping it when another load starts, and running a step's
                work on every core
  cache.rs      What the collision and navmesh caches share: their folder, writing and reading a file, and
                the size limit they keep to together. Also how much of each cache is kept, and clearing it
  navmesh.rs    Sorts collision into floor, wall and water and builds the navmesh's tiles, as navgen does
  navmesh/
    join.rs     Joins the tiles, adds drops off ledges and prunes what no seed reaches
    grid.rs     Collision binned for the probe and drop tests
    floor.rs    What the navmesh has under a point: ground, water or ground monsters keep off
    cache.rs    Built navmeshes kept per zone in the cache folder
  ground.rs     Collision triangles in a grid: ray picks and ground height
  drape.rs      Lays a region's fill and outline onto the collision triangles
  camera.rs     Fly camera
  theme.rs      Hairline colors, fonts, icons and shared widgets
  theme/
    number.rs   The number field: drag to change it, click to type
  gfx.rs        wgpu drawing inside the egui pass
  scene.wgsl    Shader for the collision mesh, the navmesh and the region overlay
  sky.wgsl      Shader for the sky behind a zone
  zone.rs       Reads everything a zone's layout places from the game folder, its collision and its
                weather
  zone/
    cache.rs    A zone's collision, with its surfaces sorted, kept in the cache folder
  zonegfx.rs    Draws the zone with its own materials: textures, blending, culling
  xiv/          Game file readers: containers, sheets, the zone to layout map, layouts, models,
                collision shapes, textures, weather timelines and their curves, and the translator
                from the game's Direct3D 9 shader programs to WGSL
assets/         Fonts and the icon font with their licenses, and the app icon, built into the app
packaging/      What a release wraps around the program: the macOS app's Info.plist
```

## Commands

```bash
cargo run                # debug build
cargo build --release    # release binary in target/release/
cargo test               # unit tests
```

Every behavior change needs a test where one can be written without a window (file parsing, region math,
settings, picking). Say plainly what you could only check by hand.

Before saying a change is done, run every check in the "Quick check" section of
[docs/CODE_QUALITY.md](docs/CODE_QUALITY.md). Report any failures as they are. Never turn off a lint or check to
make it pass; allow it on the smallest item with a reason, as that guide describes.

Other sessions may be building here. Don't start a second `cargo` build in the same folder while one is
running.

## Working in the code

- Keep file parsing, region math and settings free of `egui` and `wgpu` types, so they can be tested without a
  window.
- Return errors and show them in the window. Do not `unwrap()` on anything that comes from a file, a folder or
  the person using the app.
- Never block the interface. Loading a zone runs off the main thread and reports progress.
- No `unsafe`. The lint forbids it.
- Animate every change of state the person can see, and nothing else, as [docs/MOTION.md](docs/MOTION.md)
  says: timings and the curve come from `theme::motion`, every animation ends, and Reduce motion turns them off.
- Follow the Hairline design: use the shared theme values, not raw colors or sizes. Lucide icons from the icon
  font, no emoji as icons, no uppercase section labels. Fonts are built in; nothing loads from the network.
- The app makes no network requests.

### Files and folders

- Read only inside the folders set in Settings. Write only region files, and only inside the Regions folder,
  and the catalog, collision and navmesh caches, and only inside the app's folder in the system cache folder.
- Never write to the game folder.
- Treat every file as untrusted input, the game's included. Check sizes and offsets before using them.
- Region files are shared with Meteor. Do not rename fields or change their shape without agreement in an
  issue.

### Square Enix data

Never commit game files or anything extracted from them: models, textures, maps, sounds, collision or navmesh
exports. Don't paste them into issues or pull requests.

### Size and memory

The app is native so that it can be small and light. Follow the "Size and memory" section of
[docs/CODE_QUALITY.md](docs/CODE_QUALITY.md): judge size by release builds only, check the cost of every new
dependency, and give every cache a limit.

## Platforms

Built and tested on macOS. Windows and Linux share the code. If your change touches platform-specific code
(window handling, file dialogs, file paths, graphics backends), say which platforms you tested on, as
CONTRIBUTING.md asks.

# Code Quality Guide

This guide covers the formatting, linting and dependency checks for Meteor Spawner. It applies to everyone,
people and AI tools alike. Run the checks before you open a pull request. CI runs the same checks.

Git hooks aren't set up yet.

## Quick check

Run these from the `meteor-spawner` folder before you push:

```bash
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo deny check
```

All of them must pass. Don't turn a check off to get a change through. If a rule is wrong for one spot, allow it
there and say why (see [Allowing a lint](#allowing-a-lint)).

## Formatting

We use `rustfmt` with its defaults. `rustfmt.toml` only sets the edition:

```toml
edition = "2021"
```

Don't argue about style in review. If `rustfmt` accepts it, it's fine.

## Clippy

Lint levels live in `Cargo.toml`. `clippy.toml` can only tune lint options. It can't turn lints on or off.

```toml
[package]
rust-version = "1.95"

[lints.rust]
unsafe_code = "forbid"
unused_must_use = "deny"

[lints.clippy]
all = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }

# Pedantic lints that cost more than they catch here
module_name_repetitions = "allow"
missing_errors_doc = "allow"
must_use_candidate = "allow"
assigning_clones = "allow"
# Geometry code converts between floats, indices and sizes all the time
cast_possible_truncation = "allow"
cast_precision_loss = "allow"
cast_sign_loss = "allow"
cast_possible_wrap = "allow"
many_single_char_names = "allow"

# Extra lints we want
unwrap_used = "warn"
expect_used = "warn"
dbg_macro = "deny"
todo = "deny"
print_stdout = "warn"
allow_attributes_without_reason = "warn"
```

Why these:

- **`unsafe_code = "forbid"`**: nothing here needs `unsafe`. The libraries we depend on (wgpu, bytemuck)
  handle it.
- **`pedantic` as warnings**: it catches real problems, but some of its lints are noisy. We turn off the noisy
  ones by name instead of turning off the group.
- **`assigning_clones` off**: it asks for `clone_from` even when the target is a fresh default value, which
  only makes the code harder to read.
- **The `cast_*` lints off**: mesh and camera code turns floats into grid cells, counts into floats and sizes
  into `u32` on almost every line. Check the range yourself where a value comes from a file.
- **`many_single_char_names` off**: `x`, `y`, `z`, `a`, `b`, `c` are the clearest names for points and
  triangle corners.
- **`unwrap_used` / `expect_used`**: a game file, a region file or a settings file that isn't what we expect
  must not crash the app. Return an error and show it. An `expect` is fine when failure really is impossible
  (data built into the app, for example). Allow the lint there and say why. Tests may use both
  (`clippy.toml`).
- **`print_stdout`**: don't leave `println!` behind. Errors the person needs go in the window.
- **`dbg_macro` / `todo`**: these must not reach `main`.

### Allowing a lint

Allow a lint on the smallest item you can, and give a reason:

```rust
#[allow(clippy::expect_used, reason = "the catalog is built into the app and is tested")]
```

Don't add a crate-wide `#![allow(...)]` without discussing it in an issue first.

## Dependencies

We check dependencies with [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny). Its settings live in
`deny.toml`. It checks:

- **Advisories**: known vulnerabilities and unmaintained crates, from the
  [RustSec database](https://rustsec.org).
- **Licenses**: only licenses on our allow list. eframe and wgpu bring a large dependency tree, so this keeps
  surprises out.
- **Sources**: crates from anywhere other than crates.io.

Duplicate versions of a crate are allowed. eframe and wgpu pull in several and we can't fix that ourselves.

If an advisory blocks your change and has no fix yet, ignore it in `deny.toml` with a comment linking the
advisory and saying why it doesn't affect us.

Before adding a dependency, check if the standard library or a crate we already use can do the job. Run
[`cargo machete`](https://github.com/bnjbvr/cargo-machete) now and then to find dependencies we no longer use.

## Files and folders

The app reads the game install and a few data folders, and writes region files and its caches. These rules
keep it from touching anything else.

- Read only inside the folders set in Settings. Write only region files, and only inside the Regions folder,
  and the catalog, collision and navmesh caches, and only inside the app's folder in the system cache folder.
- Treat every file as untrusted, the game's included. Check lengths, offsets and counts before using them. A
  bad file gives an error in the window, never a crash or a huge allocation.
- Never write to the game folder.

## Whole repository

### Editor settings

`.editorconfig` keeps line endings and whitespace the same on every platform:

```ini
root = true

[*]
charset = utf-8
end_of_line = lf
insert_final_newline = true
trim_trailing_whitespace = true
indent_style = space
indent_size = 2

[*.rs]
indent_size = 4
```

### Git hooks

Hooks are optional but save a round trip with CI. When we add them they will use
[`lefthook`](https://github.com/evilmartians/lefthook) to run `rustfmt` on staged files before each commit. Keep
hooks fast. Clippy and `cargo deny` only run in CI.

### Commit messages

Follow [AI.md](AI.md): short, plain-English titles. We don't use Conventional Commits or a commit linter.

## Size and memory

Meteor Spawner is a native app so that it can be small and light. It must use as little memory as it can, and
the app people download must be as small as it can be. Treat both as requirements, the same as a passing lint.

### Measure release builds

Only a release build tells you the real size. Debug builds are huge on purpose: no optimization, full debug
information and every dependency kept whole. None of that ships.

```bash
cargo build --release --locked
ls -lh target/release/meteor-spawner
```

Baseline (macOS arm64, 2026-12-05): the release binary is 5.8 MB, and the app uses about 230 MB with Lower La
Noscea (zone 128, 942,000 collision triangles, 101 regions, the drawn map's 749 parts and 121 textures, and a
navmesh of 79,000 polygons and 598,000 triangles) open and idle, and about 375 MB at most while it loads, most
of that while the navmesh tiles build on every core; about 360 MB when the navmesh comes from its cache. The
catalog cache is about 0.6 MB, and the zone's collision and navmesh cache files about 20 MB each; the two cache
folders are held under 512 MB together. `rerecast`, which builds the navmesh, adds about 0.1 MB and a second,
older copy of `glam`. A
change that makes the release
binary bigger must say by how much, and why, in the pull request.

### Disk size

- Keep the `[profile.release]` settings in `Cargo.toml` (`opt-level = "s"`, `lto`, `codegen-units = 1`,
  `panic = "abort"`, `strip`). Don't loosen them.
- Before adding a crate, check what it adds to the release binary. Turn off default features we don't use, as
  `eframe` and `egui` already do.
- Everything in `assets/` and `data/` is built into the binary. Add only the fonts, weights and icons the app
  shows, and keep the icon font to the icons in use.
- Compress images before committing them. Don't bundle anything the app can do without.

### Memory

- Keep in memory only the zone that is open. Drop its meshes, textures and GPU buffers when another zone opens.
- Every cache, list or buffer needs a limit (the undo history, for example). Nothing grows for as long as the
  app runs.
- Read big game files in pieces. Don't read a whole archive to get one model.
- Upload textures at the size they are drawn, and free the CPU copy once it is on the GPU.
- Redraw only when something changed. An idle window should use no CPU. Animations follow
  [MOTION.md](MOTION.md): they end, and ask for repaints only while they run.
- If a change could raise memory use (a new cache, more data kept per zone), measure the app's memory before
  and after with the same zone open and idle, and put both numbers in the pull request.

## CI

The CI workflow ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)) runs on every pull request and on
`main`:

- **Checks** (Linux): `cargo fmt`, Clippy, `cargo test` and `cargo deny`.
- **Build** on macOS, Windows and Linux (x86_64 and arm64): a debug build of the app.

The release workflow ([`.github/workflows/release.yml`](../.github/workflows/release.yml)) runs when a version
tag is pushed. It makes a release build for macOS, Windows and Linux, each on x86_64 and arm64, and packs it
with the licenses: an app in a zip for macOS, a zip for Windows, a `tar.gz` for Linux. It then makes a draft
release holding the six downloads and their checksums. A pull request that changes the workflow or
`packaging/` runs the same builds and keeps the downloads on the run, without a release.

## Before a release

- `cargo deny check` passes with no new ignores.
- The app builds on all three platforms.
- The release binary is no bigger than the last release, or the growth is explained (see
  [Size and memory](#size-and-memory)).

## Making a release

1. Set `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` follows, and merge that through a pull
   request.
2. Tag the merged commit on `main` with the same version and push the tag:

   ```bash
   git tag v1.0.0
   git push origin v1.0.0
   ```

   The workflow stops if the tag and `Cargo.toml` disagree.
3. When the workflow is done, open the draft under Releases. Try the downloads, write the notes and publish
   it. Nobody else sees the release until you do.

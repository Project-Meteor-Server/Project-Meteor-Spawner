<p align="center">
  <img src="docs/images/banner.jpg" alt="A meteor drawn in thin lines over a contour map, with one region outlined on the ground" width="100%">
</p>

# Meteor Spawner

[![CI](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/actions/workflows/ci.yml/badge.svg)](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/actions/workflows/ci.yml)
[![License: GPL v3 only](https://img.shields.io/badge/license-GPL--3.0--only-blue.svg)](LICENSE)
[![Rust 1.95+](https://img.shields.io/badge/rust-1.95%2B-orange.svg)](https://www.rust-lang.org)
[![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg)](docs/guide/getting-started.md#what-you-need)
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
- **Careful with your files.** It reads only the folders you give it. It writes only region files, and what it
  keeps of a zone in the system cache folder so the zone opens faster next time. It never writes to the game
  folder.
- **Everywhere.** macOS, Windows and Linux, on x86-64 and arm64.

Download it from the [releases](https://github.com/Project-Meteor-Server/Project-Meteor-Spawner/releases)
page. To set it up and use it, read the [guide](docs/guide/README.md).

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

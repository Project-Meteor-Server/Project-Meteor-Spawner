# Region files

Each zone has one JSON file in the Regions folder, named after the zone: `128_sea0Field01.json`, for example.

## Saving

| Keys                              | To                          |
| --------------------------------- | --------------------------- |
| `Ctrl+S` (`Cmd+S` on macOS)       | Save the zone's region file |
| `Ctrl+Z` (`Cmd+Z` on macOS)       | Undo, up to 100 steps       |

The app asks before it throws away changes you have not saved. Apart from
[what it keeps](getting-started.md#what-the-app-keeps) in the system cache folder, it writes only region files,
and only inside the Regions folder.

## Shared with Meteor

The files are shared with Meteor. The app keeps fields it does not know about, so opening and saving a file
that has not been edited leaves it byte for byte the same. Don't rename fields or change their shape without
agreeing it in an issue first.

To try the app without touching your server's files, point Regions at a copy of `Data/spawn_regions`. The
folders are set in Settings: see [Getting started](getting-started.md#first-start).

Back to the [guide](README.md).

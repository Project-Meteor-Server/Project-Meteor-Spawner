# Region files

Each zone has one JSON file in the Regions folder, named after the zone: `128_sea0Field01.json`, for example.

## A zone with no file yet

A zone that has no region file opens with regions made from its legacy spawn points, the rows of
`server_battlenpc_spawn_locations` in the SQL folder. Each spawn group becomes a region:

- its outline goes around the group's points, with some room around each,
- as many are up at once as the group has points,
- its pool, levels and respawn time are the group's.

Points of a group that stand more than 60 apart get regions of their own. Groups that a script places, and
groups in private areas, are left out.

The outlines follow the points, not the navmesh, so look them over before you save. The header says the
regions are not saved yet. Nothing is written until you save, and until then the zone opens the same way
each time. Once the file is there, the app reads the file instead.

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

To try the app without touching your server's files, point Regions at another folder: an empty one, or a copy
of `Data/spawn_regions`. The folders are set in Settings: see [Getting started](getting-started.md#first-start).

Back to the [guide](README.md).

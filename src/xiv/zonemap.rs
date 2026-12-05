// Which layouts make up each server zone, as the navgen tools work it out
// (navgen/tools/dump_collision.py, map_zones).
//
// The region table (data/03/C0/00/00.DAT) has rows of 0x30 bytes from +0x40: u32 id, u32 flags,
// u32 layout resource id, u32 kind, name[32]. A region row is followed by `kind & 0xff` rows of
// its own; those with flags 0x2000 or more and a name like "sea_s0_fld01" are its layouts.
// `_zoneParam` column 0 gives each zone's place, and `_layout` column 3 each layout's place: a
// zone is made of its region's layouts of the same place.

use super::sheet::Sheet;
use super::{resource_path, Bytes};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const REGION_TABLE: u32 = 0x03c0_0000;
const MAX_ROWS: usize = 65_536;
const MAX_TABLE_BYTES: u64 = 16 << 20;

// Zones the sheets don't resolve, checked by hand: by layout names, or the same as another zone.
const MANUAL: &[(&str, &[&str], Option<&str>)] = &[
    ("ocn0Battle02", &["ocn_o0_sip01"], None),
    ("ocn1Battle01", &["ocn_o1_sip01", "ocn_o1_sip02"], None),
    ("ocn1Battle03", &["ocn_o1_sip01", "ocn_o1_sip02"], None),
    ("ocn1Battle04", &["ocn_o1_sip01", "ocn_o1_sip02"], None),
    ("ocn1Battle05", &["ocn_o1_sip01", "ocn_o1_sip02"], None),
    ("ocn1Battle06", &["ocn_o1_sip01", "ocn_o1_sip02"], None),
    ("sea0Dungeon06", &["sea_s0_dun06"], None),
    ("sea1Cruise01", &["srt_o0_lin01", "srt_o0_lin02"], None),
    ("roc0Field02a", &[], Some("roc0Field02")),
    ("wil0Field05a", &[], Some("wil0Field05")),
];

#[derive(Clone)]
pub struct ServerZone {
    pub id: u32,
    pub region: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
struct RegionLayout {
    id: u32,
    flags: u32,
    rid: u32,
    name: String,
}

struct Region {
    id: u32,
    name: String,
    layouts: Vec<RegionLayout>,
}

// A layout name such as "sea_s0_fld01": somewhere, an underscore, three letters, two digits.
fn layout_name(name: &str) -> bool {
    name.as_bytes().windows(6).any(|w| {
        w[0] == b'_'
            && w[1..4].iter().all(u8::is_ascii_lowercase)
            && w[4..6].iter().all(u8::is_ascii_digit)
    })
}

fn regions(table: &[u8]) -> Option<Vec<Region>> {
    let b = Bytes(table);
    if b.text(0, 0x12)? != "RegionResourceData" {
        return None;
    }
    let mut out: Vec<Region> = Vec::new();
    let mut by_id: HashMap<u32, usize> = HashMap::new();
    let mut current = 0;
    let mut left = 0;
    for i in 0..MAX_ROWS {
        let row = 0x40 + i * 0x30;
        let (Some(id), Some(flags), Some(rid), Some(kind), Some(name)) = (
            b.u32(row),
            b.u32(row + 4),
            b.u32(row + 8),
            b.u32(row + 12),
            b.slice(row + 16, 32).and(b.text(row + 16, 32)),
        ) else {
            break;
        };
        if left == 0 {
            current = *by_id.entry(id).or_insert_with(|| {
                out.push(Region {
                    id,
                    name,
                    layouts: Vec::new(),
                });
                out.len() - 1
            });
            left = kind & 0xff;
            continue;
        }
        left -= 1;
        if flags >= 0x2000 && layout_name(&name) {
            out[current].layouts.push(RegionLayout {
                id,
                flags,
                rid,
                name,
            });
        }
    }
    Some(out)
}

fn kind_flags(zone: &str) -> Option<&'static [u32]> {
    if zone.contains("Field") {
        Some(&[0x2000])
    } else if zone.contains("Dungeon") {
        Some(&[0x2002])
    } else if zone.contains("Town") {
        Some(&[0x2001, 0x2003])
    } else {
        None
    }
}

// Each zone's layout resource ids, for the zones that have any.
pub fn layouts(game: &Path, zones: &[ServerZone]) -> Result<HashMap<u32, Vec<u32>>, String> {
    let path = resource_path(game, REGION_TABLE);
    let too_big = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_TABLE_BYTES);
    let regions = (!too_big)
        .then(|| std::fs::read(&path).ok())
        .flatten()
        .and_then(|t| regions(&t))
        .ok_or("the game's region table can't be read")?;
    let zone_place = Sheet::open(game, "_zoneParam")?.ints(0);
    let layout_place = Sheet::open(game, "_layout")?.ints(3);
    Ok(map(&regions, &zone_place, &layout_place, zones))
}

fn map(
    regions: &[Region],
    zone_place: &HashMap<u32, i64>,
    layout_place: &HashMap<u32, i64>,
    zones: &[ServerZone],
) -> HashMap<u32, Vec<u32>> {
    let mut by_name: HashMap<&str, &RegionLayout> = HashMap::new();
    for l in regions.iter().flat_map(|r| &r.layouts) {
        by_name.entry(l.name.as_str()).or_insert(l);
    }
    let of_place = |l: &RegionLayout, place: i64| layout_place.get(&l.id) == Some(&place);
    let mut out: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut same_as: Vec<(u32, &str)> = Vec::new();
    for zone in zones {
        let manual = MANUAL.iter().find(|m| m.0 == zone.name);
        let mut found: Vec<&RegionLayout> = Vec::new();
        if let Some(&place) = zone_place.get(&zone.id) {
            if let Some(region) = regions.iter().find(|r| r.id == zone.region) {
                found = region
                    .layouts
                    .iter()
                    .filter(|l| of_place(l, place))
                    .collect();
            }
            if found.is_empty() && manual.is_none() {
                // The server's region doesn't hold this place: look in every real region.
                let mut seen = HashSet::new();
                found = regions
                    .iter()
                    .filter(|r| !r.name.starts_with('_'))
                    .flat_map(|r| &r.layouts)
                    .filter(|l| of_place(l, place) && seen.insert(l.rid))
                    .collect();
            }
            if found.len() > 1 {
                if let Some(flags) = kind_flags(&zone.name) {
                    let kept: Vec<_> = found
                        .iter()
                        .copied()
                        .filter(|l| flags.contains(&l.flags))
                        .collect();
                    if !kept.is_empty() {
                        found = kept;
                    }
                }
            }
        }
        if found.is_empty() {
            if let Some((_, names, same)) = manual {
                if let Some(other) = same {
                    same_as.push((zone.id, other));
                    continue;
                }
                found = names
                    .iter()
                    .filter_map(|n| by_name.get(n).copied())
                    .collect();
            }
        }
        if !found.is_empty() {
            out.insert(zone.id, found.iter().map(|l| l.rid).collect());
        }
    }
    for (id, other) in same_as {
        let theirs = zones
            .iter()
            .filter(|z| z.name == other)
            .find_map(|z| out.get(&z.id).cloned());
        if let Some(layouts) = theirs {
            out.insert(id, layouts);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u32, flags: u32, rid: u32, kind: u32, name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for v in [id, flags, rid, kind] {
            out.extend(v.to_le_bytes());
        }
        let mut text = name.as_bytes().to_vec();
        text.resize(32, 0);
        out.extend(text);
        out
    }

    fn table(rows: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"RegionResourceData".to_vec();
        out.resize(0x40, 0);
        out.extend(rows.concat());
        out
    }

    fn zone(id: u32, region: u32, name: &str) -> ServerZone {
        ServerZone {
            id,
            region,
            name: name.to_owned(),
        }
    }

    #[test]
    fn a_region_lists_its_zone_layouts() {
        let t = table(&[
            row(101, 0, 0, 3, "sea_s0"),
            row(1, 0, 0x29d9_000f, 0, "wtr_fine"),
            row(2, 0x2000, 0x29d9_0003, 0, "sea_s0_fld01"),
            row(3, 0x2001, 0x29d9_0001, 0, "sea_s0_twn01"),
            row(102, 0, 0, 1, "roc_r0"),
            row(4, 0x2000, 0x2a00_0003, 0, "roc_r0_fld02"),
        ]);
        let r = regions(&t).unwrap();
        assert_eq!(r.len(), 2);
        let names: Vec<&str> = r[0].layouts.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["sea_s0_fld01", "sea_s0_twn01"]);
        assert!(regions(b"Nope").is_none());
    }

    #[test]
    fn zones_take_their_regions_layouts_of_the_same_place() {
        let t = table(&[
            row(101, 0, 0, 3, "sea_s0"),
            row(2, 0x2000, 0x29d9_0003, 0, "sea_s0_fld01"),
            row(3, 0x2001, 0x29d9_0001, 0, "sea_s0_twn01"),
            row(4, 0x2003, 0x29d9_0002, 0, "sea_s0_ind01"),
            row(102, 0, 0, 1, "roc_r0"),
            row(5, 0x2000, 0x2a00_0003, 0, "roc_r0_fld02"),
        ]);
        let r = regions(&t).unwrap();
        let zone_place = HashMap::from([(128, 1001), (133, 1501), (140, 1600)]);
        let layout_place = HashMap::from([(2, 1001), (3, 1501), (4, 1501), (5, 1600)]);
        let zones = [
            zone(128, 101, "sea0Field01"),
            zone(133, 101, "sea0Town01"),
            zone(140, 101, "roc0Field02"),
            zone(141, 101, "roc0Field02a"),
            zone(150, 101, "nowhere"),
        ];
        let got = map(&r, &zone_place, &layout_place, &zones);
        assert_eq!(got[&128], [0x29d9_0003]);
        assert_eq!(got[&133], [0x29d9_0001, 0x29d9_0002]);
        assert_eq!(
            got[&140],
            [0x2a00_0003],
            "found outside the server's region"
        );
        assert_eq!(got[&141], [0x2a00_0003], "the same as another zone");
        assert!(!got.contains_key(&150));
    }

    // Maps the zones in Meteor's server_zones.sql. Runs only where both are set:
    //   SPAWNER_GAME_DIR=... SPAWNER_TEST_ZONES=.../Data/sql/server_zones.sql \
    //   cargo test real_zone_layouts -- --nocapture
    #[test]
    #[allow(
        clippy::print_stdout,
        reason = "reports what it found when run by hand"
    )]
    fn real_zone_layouts_are_found() {
        let (Ok(game), Ok(sql)) = (
            std::env::var("SPAWNER_GAME_DIR"),
            std::env::var("SPAWNER_TEST_ZONES"),
        ) else {
            return;
        };
        let mut db = crate::sql::Database::keeping(&["server_zones"]);
        db.run(&std::fs::read_to_string(sql).unwrap());
        let t = db.table("server_zones").unwrap();
        let [id, region, name] = ["id", "regionid", "zonename"].map(|c| t.column(c).unwrap());
        let zones: Vec<ServerZone> = t
            .rows
            .iter()
            .map(|r| {
                zone(
                    r[id].int().unwrap() as u32,
                    r[region].int().unwrap() as u32,
                    &r[name].text(),
                )
            })
            .collect();
        let got = layouts(Path::new(&game), &zones).unwrap();
        println!("{} of {} zones mapped", got.len(), zones.len());
        let field = zones.iter().find(|z| z.name == "sea0Field01").unwrap();
        assert!(got.contains_key(&field.id));
        assert!(got.len() >= 75);
    }
}

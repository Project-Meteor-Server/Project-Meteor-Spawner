// A zone's first regions, made from its legacy spawn points when it has no region file yet. Each
// group the server spawns by itself becomes a region, or several where its points stand far
// apart: an outline around the points, as many up at once as there are points, and the group's
// own pool, levels and respawn time. Splitting by distance and outlining with room around the
// points come from viewer/dev/build_bahamut_regions.mjs in the ffxiv-pc workspace.

use crate::data::LegacySpawn;
use crate::pick::LEVELS;
use crate::regions::{round2, Region};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

// Points of a group this near each other on the map share a region.
const NEAR: f32 = 60.0;
// Room left around every point.
const ROOM: f64 = 8.0;
// Corners of the ring that leaves that room around one point.
const RING: usize = 8;

// `names` has the classes' names by class id. `height` is the ground's height at (x, z), the
// surface nearest the third value when one is given.
pub fn regions(
    spawns: &[LegacySpawn],
    names: &HashMap<u32, String>,
    height: impl Fn(f32, f32, Option<f32>) -> Option<f32>,
) -> Vec<Region> {
    let mut groups: BTreeMap<u32, Vec<&LegacySpawn>> = BTreeMap::new();
    for spawn in spawns {
        if spawn.wild && spawn.p[0].is_finite() && spawn.p[2].is_finite() {
            groups.entry(spawn.g).or_default().push(spawn);
        }
    }
    let sets = groups.values().flat_map(|group| split(group));
    sets.map(|set| region(&set, names, &height)).collect()
}

// A group's points in sets, each point within NEAR of another in its set. The sets and the
// points in them are in bnpc id order.
fn split<'a>(group: &[&'a LegacySpawn]) -> Vec<Vec<&'a LegacySpawn>> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..group.len()).collect();
    // Sorted by x, a point only has to look at those that follow it within NEAR.
    let mut by_x: Vec<usize> = (0..group.len()).collect();
    by_x.sort_by(|&a, &b| group[a].p[0].total_cmp(&group[b].p[0]));
    for (n, &a) in by_x.iter().enumerate() {
        for &b in &by_x[n + 1..] {
            let (p, q) = (group[a].p, group[b].p);
            if q[0] - p[0] > NEAR {
                break;
            }
            if (q[0] - p[0]).hypot(q[2] - p[2]) <= NEAR {
                let (a, b) = (root(&mut parent, a), root(&mut parent, b));
                parent[a] = b;
            }
        }
    }
    let mut sets: BTreeMap<usize, Vec<&LegacySpawn>> = BTreeMap::new();
    for (i, &spawn) in group.iter().enumerate() {
        sets.entry(root(&mut parent, i)).or_default().push(spawn);
    }
    let mut sets: Vec<Vec<&LegacySpawn>> = sets.into_values().collect();
    for set in &mut sets {
        set.sort_by_key(|s| s.b);
    }
    sets.sort_by_key(|set| set.first().map(|s| s.b));
    sets
}

fn region(
    set: &[&LegacySpawn],
    names: &HashMap<u32, String>,
    height: &impl Fn(f32, f32, Option<f32>) -> Option<f32>,
) -> Region {
    let first = set.first().copied().cloned().unwrap_or_default();
    let name = names.get(&first.c).cloned();
    let name = name.unwrap_or_else(|| format!("Class {}", first.c));
    let points: Vec<[f64; 2]> = set
        .iter()
        .map(|s| [s.p[0], s.p[2]].map(f64::from))
        .collect();
    // A height of 0 means the row doesn't know it. The ground under the point does.
    let heights = set.iter().filter_map(|s| {
        let known = (s.p[1] != 0.0).then_some(s.p[1]);
        height(s.p[0], s.p[2], known).or(known).map(f64::from)
    });
    let band = heights.fold(None, |band: Option<[f64; 2]>, y| {
        Some(band.map_or([y, y], |[low, high]| [low.min(y), high.max(y)]))
    });
    let id = format!("b{}", first.b);
    let outline = outline(&points);
    let mut region = Region::new(
        id,
        &name,
        first.c,
        Some(first.pool),
        outline,
        band.unwrap_or_default(),
    );
    let level = |pick: fn(u32, u32) -> u32, start: u32| {
        let all = set.iter().flat_map(|s| s.lv);
        all.fold(start, pick).clamp(LEVELS.0, LEVELS.1)
    };
    region.max_up = u32::try_from(set.len()).unwrap_or(u32::MAX);
    region.min_level = level(u32::min, u32::MAX);
    region.max_level = level(u32::max, 0);
    region.respawn = first.respawn;
    let ids: Vec<u32> = set.iter().map(|s| s.b).collect();
    region.source = Some(json!({ "groupId": first.g, "bnpcIds": ids }));
    region
}

// The outline around points with ROOM left around each: the hull of a ring of corners around
// every point. One point alone gives its ring, so an outline always has corners enough.
fn outline(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let corners = points.iter().flat_map(|p| {
        (0..RING).map(move |k| {
            let turn = std::f64::consts::TAU * k as f64 / RING as f64;
            [p[0] + ROOM * turn.cos(), p[1] + ROOM * turn.sin()].map(round2)
        })
    });
    hull(corners.collect())
}

// The convex outline of points, without the points that lie on a straight edge.
fn hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let turns_left = |out: &[[f64; 2]], p: [f64; 2]| {
        let (o, a) = (out[out.len() - 2], out[out.len() - 1]);
        (a[0] - o[0]) * (p[1] - o[1]) - (a[1] - o[1]) * (p[0] - o[0]) > 0.0
    };
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(points.len() + 1);
    for &p in &points {
        while out.len() >= 2 && !turns_left(&out, p) {
            out.pop();
        }
        out.push(p);
    }
    let lower = out.len() + 1;
    for &p in points.iter().rev().skip(1) {
        while out.len() >= lower && !turns_left(&out, p) {
            out.pop();
        }
        out.push(p);
    }
    out.pop();
    out
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "these values are exact")]
mod tests {
    use super::*;
    use crate::regions::{closest_on_segment, point_in_polygon, polygon_area, Issue};

    const DODO: u32 = 2_104_001;

    fn spawn(b: u32, g: u32, p: [f32; 3]) -> LegacySpawn {
        LegacySpawn {
            b,
            c: DODO,
            p,
            lv: [3, 5],
            g,
            pool: 11,
            respawn: 120,
            wild: true,
        }
    }

    fn made(spawns: &[LegacySpawn]) -> Vec<Region> {
        let names = HashMap::from([(DODO, "Wild Dodo".to_owned())]);
        regions(spawns, &names, |_, _, _| None)
    }

    // How far a point inside a polygon is from its nearest edge.
    fn room(p: [f64; 2], poly: &[[f64; 2]]) -> f64 {
        let edges = (0..poly.len()).map(|i| (poly[i], poly[(i + 1) % poly.len()]));
        let nearest = edges.map(|(a, b)| closest_on_segment(p, a, b).1);
        nearest.fold(f64::INFINITY, f64::min).sqrt()
    }

    #[test]
    fn a_group_becomes_a_region_with_what_the_group_says() {
        let spawns = [
            spawn(32, 21, [10.0, 4.0, 0.0]),
            spawn(31, 21, [40.0, 6.0, 30.0]),
            spawn(33, 21, [-5.0, 5.0, 20.0]),
        ];
        let regions = made(&spawns);
        assert_eq!(regions.len(), 1);
        let r = &regions[0];
        assert_eq!((r.id.as_str(), r.name.as_str()), ("b31", "Wild Dodo"));
        assert_eq!((r.actor_class_id, r.pool_id), (DODO, Some(11)));
        assert_eq!((r.max_up, r.min_level, r.max_level), (3, 3, 5));
        assert_eq!(r.respawn, 120);
        assert_eq!(r.band(), Some([4.0, 6.0]));
        assert_eq!(
            r.source,
            Some(json!({"groupId": 21, "bnpcIds": [31, 32, 33]}))
        );
        assert_eq!(r.source_bnpc_ids(), [31, 32, 33]);
        assert_eq!(r.issues(), [] as [Issue; 0]);
        let poly = r.points();
        for s in &spawns {
            let p = [f64::from(s.p[0]), f64::from(s.p[2])];
            assert!(point_in_polygon(p[0], p[1], &poly));
            assert!(room(p, &poly) > ROOM * 0.9, "room around every point");
        }
    }

    #[test]
    fn points_far_apart_get_regions_of_their_own() {
        // The first three chain together though the ends are more than NEAR apart.
        let spawns = [
            spawn(1, 7, [0.0, 0.0, 0.0]),
            spawn(2, 7, [50.0, 0.0, 0.0]),
            spawn(3, 7, [100.0, 0.0, 0.0]),
            spawn(4, 7, [100.0, 0.0, 400.0]),
            spawn(5, 8, [100.0, 0.0, 10.0]),
        ];
        let regions = made(&spawns);
        let said: Vec<(&str, u32)> = regions.iter().map(|r| (r.id.as_str(), r.max_up)).collect();
        assert_eq!(
            said,
            [("b1", 3), ("b4", 1), ("b5", 1)],
            "another group's points never join"
        );
        // Points in a line still enclose ground.
        assert!(polygon_area(&regions[0].points()) > 100.0 * ROOM);
        let alone = regions[1].points();
        assert_eq!(alone.len(), RING);
        assert!(alone
            .iter()
            .all(|c| ((c[0] - 100.0).hypot(c[1] - 400.0) - ROOM).abs() < 0.01));
        assert_eq!(regions[1].band(), None, "no height is known");
    }

    #[test]
    fn heights_come_from_the_ground_under_the_points() {
        let names = HashMap::new();
        let spawns = [
            spawn(1, 7, [0.0, 0.0, 0.0]),
            spawn(2, 7, [10.0, 30.0, 0.0]),
            spawn(3, 7, [20.0, 12.5, 0.0]),
        ];
        // Two floors under the second point, and nothing under the third.
        let ground = |x: f32, _: f32, near: Option<f32>| match (x as i32, near) {
            (0, None) => Some(2.0),
            (10, Some(near)) if near > 20.0 => Some(31.0),
            (10, _) => Some(1.0),
            _ => None,
        };
        let made = regions(&spawns, &names, ground);
        assert_eq!(made[0].band(), Some([2.0, 31.0]));
        assert_eq!(made[0].name, format!("Class {DODO}"));
    }

    #[test]
    fn only_what_the_server_spawns_by_itself_is_used() {
        let mut scripted = spawn(1, 7, [0.0, 0.0, 0.0]);
        scripted.wild = false;
        let nowhere = spawn(2, 7, [f32::NAN, 0.0, 0.0]);
        let mut levels = spawn(3, 9, [0.0, 0.0, 0.0]);
        levels.lv = [0, 200];
        let regions = made(&[scripted, nowhere, levels]);
        assert_eq!(regions.len(), 1);
        assert_eq!((regions[0].min_level, regions[0].max_level), LEVELS);
        assert_eq!(made(&[]), [] as [Region; 0]);
    }

    // Makes the regions of every zone of real folders, one of them on its real ground, and says
    // what came out. Runs only where both are set:
    //   SPAWNER_GAME_DIR=... SPAWNER_SQL_DIR=.../Data/sql [SPAWNER_TEST_ZONE=sea0Field01] \
    //   cargo test real_zones_get_regions -- --nocapture
    #[test]
    #[allow(clippy::print_stdout, reason = "reports what it made when run by hand")]
    fn real_zones_get_regions() {
        let (Ok(game), Ok(sql)) = (
            std::env::var("SPAWNER_GAME_DIR"),
            std::env::var("SPAWNER_SQL_DIR"),
        ) else {
            return;
        };
        let on_ground = std::env::var("SPAWNER_TEST_ZONE").unwrap_or("sea0Field01".to_owned());
        let game = std::path::Path::new(&game);
        let job = crate::job::Job::new(|_| {});
        let catalog = crate::data::load(game, std::path::Path::new(&sql), &job).unwrap();
        let classes = catalog.classes.iter();
        let names: HashMap<u32, String> = classes.map(|c| (c.id, c.name.clone())).collect();
        for zone in &catalog.zones {
            let Some(spawns) = catalog.legacy.get(&zone.id) else {
                continue;
            };
            let ground = (zone.name == on_ground).then(|| {
                let layouts: Vec<u32> = zone.layouts.iter().map(|l| l.rid).collect();
                let (soup, _) = crate::zone::collision(game, &layouts, &job).unwrap();
                crate::ground::Ground::new(soup.positions, soup.indices)
            });
            let height = |x, z, near| ground.as_ref()?.height_at(x, z, near);
            let made = regions(spawns, &names, height);
            let wild = spawns.iter().filter(|s| s.wild).count();
            let up: usize = made.iter().map(|r| r.max_up as usize).sum();
            assert_eq!(up, wild, "every spawn the server makes is in one region");
            for region in &made {
                assert!(region.issues().is_empty(), "{}", region.id);
                let poly = region.points();
                let own = region.source_bnpc_ids();
                let mut own = spawns.iter().filter(|s| own.contains(&s.b));
                assert!(own.all(|s| point_in_polygon(s.p[0].into(), s.p[2].into(), &poly)));
            }
            let corners = made.iter().map(|r| r.polygon.len()).max().unwrap_or(0);
            let banded = made.iter().filter(|r| r.band().is_some()).count();
            println!(
                "{}: {} spawns, {wild} the server makes, {} regions, {banded} with heights, \
                 {corners} corners at most",
                zone.name,
                spawns.len(),
                made.len()
            );
        }
    }
}

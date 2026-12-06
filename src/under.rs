// What the pointer is over in the 3D view, worked out from plain numbers: which corner or edge
// dot of the selected region, which region, the nearest legacy spawn, and how the view words
// them. What the navmesh has there is navmesh/floor.rs.

use crate::data::LegacySpawn;
use crate::inspect::grouped;
use crate::regions::{point_in_polygon, polygon_area, Region};

// A place on the selected region that the pointer can take hold of.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Handle {
    Corner(usize),
    // The dot in the middle of the edge from this corner to the next. A press on it adds a corner.
    Edge(usize),
}

// Where something is in the view, in points. None when it is behind the eye.
pub type Spot = Option<[f32; 2]>;

// An edge shorter than this in the view has no dot: the dot would sit on the corners.
const DOTTED_FROM: f32 = 36.0;
// An edge dot is smaller than a corner, so the pointer has to be nearer to it.
const DOT_REACH: f32 = 0.8;

fn apart(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

// The middle of the edge that leaves corner `edge`. The last edge runs back to the first corner.
pub fn edge_middle(poly: &[[f64; 2]], edge: usize) -> Option<[f64; 2]> {
    let a = poly.get(edge)?;
    let b = poly.get((edge + 1) % poly.len())?;
    Some([f64::midpoint(a[0], b[0]), f64::midpoint(a[1], b[1])])
}

// Whether the edge between two corners is long enough in the view to carry a dot.
pub fn dotted(a: Spot, b: Spot) -> bool {
    matches!((a, b), (Some(a), Some(b)) if apart(a, b) >= DOTTED_FROM)
}

// The handle under the pointer: the nearest corner within `reach`, else the nearest edge dot. A
// corner wins, so that a dot near it never takes its drags.
pub fn handle_at(pointer: [f32; 2], corners: &[Spot], dots: &[Spot], reach: f32) -> Option<Handle> {
    let nearest = |spots: &[Spot], reach: f32| {
        spots
            .iter()
            .enumerate()
            .filter_map(|(i, spot)| Some((i, apart((*spot)?, pointer))))
            .filter(|&(_, away)| away < reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    };
    nearest(corners, reach)
        .map(Handle::Corner)
        .or_else(|| nearest(dots, reach * DOT_REACH).map(Handle::Edge))
}

// The region over a point. Where regions overlap, the smallest one wins.
pub fn region_at(regions: &[Region], x: f64, z: f64) -> Option<usize> {
    regions
        .iter()
        .enumerate()
        .map(|(i, r)| (i, r.points()))
        .filter(|(_, poly)| point_in_polygon(x, z, poly))
        .min_by(|a, b| polygon_area(&a.1).total_cmp(&polygon_area(&b.1)))
        .map(|(i, _)| i)
}

// The legacy spawn nearest a point, and how far off it is over the ground. Height is left out:
// many legacy spawns have none.
pub fn nearest_legacy(spawns: &[LegacySpawn], x: f32, z: f32) -> Option<(&LegacySpawn, f32)> {
    spawns
        .iter()
        .map(|s| (s, (s.p[0] - x).hypot(s.p[2] - z)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

// One number of a place, to a tenth, with a true minus sign.
pub fn coordinate(value: f32) -> String {
    let text = format!("{value:.1}");
    match text.strip_prefix('-') {
        // Not "−0.0".
        Some("0.0") => "0.0".to_owned(),
        Some(rest) => format!("−{rest}"),
        None => text,
    }
}

// A place as the Under cursor card says it.
pub fn place([x, y, z]: [f32; 3]) -> String {
    format!(
        "x {}  z {}  y {}",
        coordinate(x),
        coordinate(z),
        coordinate(y)
    )
}

// A distance over the ground: to a tenth close by, in whole metres further off.
pub fn metres(distance: f32) -> String {
    if distance < 99.95 {
        format!("{distance:.1} m")
    } else {
        format!("{} m", grouped(distance.round() as u64))
    }
}

// Which corner of how many, counted from one.
pub fn corner_of(index: usize, corners: usize) -> String {
    format!("corner {} of {corners}", index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(id: &str, polygon: &[[f64; 2]]) -> Region {
        Region::new(id.to_owned(), id, 1, None, polygon.to_vec(), [0.0, 0.0])
    }

    fn square(id: &str, corner: f64, side: f64) -> Region {
        let (a, b) = (corner, corner + side);
        region(id, &[[a, a], [b, a], [b, b], [a, b]])
    }

    #[test]
    fn the_nearest_corner_in_reach_is_taken_hold_of() {
        let corners = [Some([100.0, 100.0]), Some([112.0, 100.0]), None];
        assert_eq!(
            handle_at([108.0, 100.0], &corners, &[], 10.0),
            Some(Handle::Corner(1))
        );
        assert_eq!(
            handle_at([103.0, 104.0], &corners, &[], 10.0),
            Some(Handle::Corner(0))
        );
        assert_eq!(handle_at([100.0, 111.0], &corners, &[], 10.0), None);
    }

    #[test]
    fn a_corner_wins_over_an_edge_dot_however_near_the_dot_is() {
        let corners = [Some([100.0, 100.0])];
        let dots = [Some([106.0, 100.0]), Some([200.0, 100.0])];
        assert_eq!(
            handle_at([105.0, 100.0], &corners, &dots, 10.0),
            Some(Handle::Corner(0))
        );
        assert_eq!(
            handle_at([204.0, 103.0], &corners, &dots, 10.0),
            Some(Handle::Edge(1))
        );
        // A dot is smaller than a corner, so its reach is shorter.
        assert_eq!(handle_at([209.0, 100.0], &corners, &dots, 10.0), None);
    }

    #[test]
    fn what_is_behind_the_eye_or_not_dotted_is_never_taken_hold_of() {
        let dots = [None, Some([50.0, 50.0])];
        assert_eq!(
            handle_at([50.0, 50.0], &[None], &dots, 10.0),
            Some(Handle::Edge(1))
        );
        assert_eq!(handle_at([0.0, 0.0], &[None], &[None], 10.0), None);
    }

    #[test]
    fn only_an_edge_long_enough_in_the_view_has_a_dot() {
        assert!(dotted(Some([0.0, 0.0]), Some([60.0, 0.0])));
        assert!(!dotted(Some([0.0, 0.0]), Some([20.0, 0.0])));
        assert!(!dotted(Some([0.0, 0.0]), None));
        assert!(!dotted(None, None));
    }

    #[test]
    fn the_last_edge_runs_back_to_the_first_corner() {
        let poly = [[0.0, 0.0], [10.0, 0.0], [10.0, 6.0]];
        assert_eq!(edge_middle(&poly, 0), Some([5.0, 0.0]));
        assert_eq!(edge_middle(&poly, 2), Some([5.0, 3.0]));
        assert_eq!(edge_middle(&poly, 3), None);
        assert_eq!(edge_middle(&[], 0), None);
    }

    #[test]
    fn the_smallest_region_over_a_point_is_the_one_under_it() {
        let regions = [
            square("wide", 0.0, 100.0),
            square("small", 40.0, 10.0),
            square("far", 500.0, 10.0),
        ];
        assert_eq!(region_at(&regions, 45.0, 45.0), Some(1));
        assert_eq!(region_at(&regions, 5.0, 5.0), Some(0));
        assert_eq!(region_at(&regions, 300.0, 300.0), None);
        assert_eq!(region_at(&[], 0.0, 0.0), None);
    }

    #[test]
    fn the_nearest_legacy_spawn_is_found_over_the_ground() {
        let spawn = |b, p| LegacySpawn {
            b,
            c: 7,
            p,
            lv: [1, 2],
            ..Default::default()
        };
        // The second is nearer on the map though it has no height.
        let spawns = [spawn(1, [10.0, 3.0, 0.0]), spawn(2, [0.0, 0.0, 4.0])];
        let (nearest, away) = nearest_legacy(&spawns, 0.0, 1.0).expect("one is nearest");
        assert_eq!(nearest.b, 2);
        assert!((away - 3.0).abs() < 1e-6);
        assert!(nearest_legacy(&[], 0.0, 0.0).is_none());
    }

    #[test]
    fn a_place_reads_with_a_true_minus_and_no_minus_zero() {
        assert_eq!(coordinate(-40.04), "−40.0");
        assert_eq!(coordinate(143.94), "143.9");
        assert_eq!(coordinate(-0.04), "0.0");
        assert_eq!(coordinate(0.0), "0.0");
        assert_eq!(place([-40.0, 3.0, 143.9]), "x −40.0  z 143.9  y 3.0");
    }

    #[test]
    fn a_distance_is_said_to_a_tenth_only_close_by() {
        assert_eq!(metres(4.24), "4.2 m");
        assert_eq!(metres(99.94), "99.9 m");
        assert_eq!(metres(99.96), "100 m");
        assert_eq!(metres(1204.4), "1,204 m");
        assert_eq!(corner_of(2, 6), "corner 3 of 6");
    }
}

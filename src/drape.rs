// Lays a region onto the collision triangles: the fill as ground triangles cut to the polygon,
// the outline as a path that follows the ground.

use crate::ground::Ground;
use crate::regions::point_in_polygon;

const LIFT: f32 = 0.35;
const STEP: f32 = 3.0;
// Ground this far above or below the region's own heights still takes the fill.
const BAND_MARGIN: f32 = 10.0;
// Cutting the ground to a polygon gets slow with many corners; past this only the outline is drawn.
const MAX_FILL_CORNERS: usize = 512;

type P2 = [f32; 2];
type P3 = [f32; 3];

fn cross(a: P2, b: P2, p: P2) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn inside(t: &[P2; 3], p: P2) -> bool {
    cross(t[0], t[1], p) >= 0.0 && cross(t[1], t[2], p) >= 0.0 && cross(t[2], t[0], p) >= 0.0
}

// Ear clipping. Every triangle comes out with the same winding, whatever the polygon's.
pub fn triangulate(poly: &[[f64; 2]]) -> Vec<[P2; 3]> {
    let mut pts: Vec<P2> = poly.iter().map(|p| [p[0] as f32, p[1] as f32]).collect();
    let area: f32 = (0..pts.len())
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    if area < 0.0 {
        pts.reverse();
    }
    let mut out = Vec::new();
    while pts.len() > 3 {
        let n = pts.len();
        let ear = (0..n).find(|&i| {
            let t = [pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]];
            cross(t[0], t[1], t[2]) > 0.0
                && (0..n).all(|k| {
                    k == i || k == (i + n - 1) % n || k == (i + 1) % n || !inside(&t, pts[k])
                })
        });
        // A polygon that crosses itself has no clean answer; cut any corner so the loop ends.
        let i = ear.unwrap_or(0);
        out.push([pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]]);
        pts.remove(i);
    }
    if pts.len() == 3 {
        out.push([pts[0], pts[1], pts[2]]);
    }
    out.retain(|t| cross(t[0], t[1], t[2]) > 0.0);
    out
}

fn crosses(a: P2, b: P2, c: P2, d: P2) -> bool {
    (cross(a, b, c) > 0.0) != (cross(a, b, d) > 0.0)
        && (cross(c, d, a) > 0.0) != (cross(c, d, b) > 0.0)
}

// True when the triangle lies wholly inside the polygon, so it can be used as it is.
fn wholly_inside(tri: &[P3; 3], poly: &[[f64; 2]], edges: &[(P2, P2)]) -> bool {
    let flat = [
        [tri[0][0], tri[0][2]],
        [tri[1][0], tri[1][2]],
        [tri[2][0], tri[2][2]],
    ];
    flat.iter()
        .all(|p| point_in_polygon(f64::from(p[0]), f64::from(p[1]), poly))
        && !edges
            .iter()
            .any(|&(a, b)| (0..3).any(|k| crosses(a, b, flat[k], flat[(k + 1) % 3])))
}

// Keeps the part of `shape` on the inner side of the edge a→b, looking down on XZ.
fn clip(shape: &[P3], a: P2, b: P2, out: &mut Vec<P3>) {
    out.clear();
    for i in 0..shape.len() {
        let (p, q) = (shape[i], shape[(i + 1) % shape.len()]);
        let (dp, dq) = (cross(a, b, [p[0], p[2]]), cross(a, b, [q[0], q[2]]));
        if dp >= 0.0 {
            out.push(p);
        }
        if (dp >= 0.0) != (dq >= 0.0) {
            let t = dp / (dp - dq);
            out.push([
                p[0] + (q[0] - p[0]) * t,
                p[1] + (q[1] - p[1]) * t,
                p[2] + (q[2] - p[2]) * t,
            ]);
        }
    }
}

// The ground inside the polygon, as a triangle list. `band` is the region's lowest and highest
// point, which keeps the fill off bridges and tunnels that cross it at another height.
pub fn fill(ground: &Ground, poly: &[[f64; 2]], band: Option<[f32; 2]>) -> Vec<P3> {
    let mut out = Vec::new();
    if poly.len() > MAX_FILL_CORNERS {
        return out;
    }
    let ears = triangulate(poly);
    if ears.is_empty() {
        return out;
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in ears.iter().flatten() {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let corner = |i: usize| [poly[i][0] as f32, poly[i][1] as f32];
    let edges: Vec<(P2, P2)> = (0..poly.len())
        .map(|i| (corner(i), corner((i + 1) % poly.len())))
        .collect();
    let (mut shape, mut next) = (Vec::with_capacity(8), Vec::with_capacity(8));
    for t in ground.triangles_in(lo, hi) {
        let tri = ground.triangle(t);
        let (y0, y1) = (
            tri[0][1].min(tri[1][1]).min(tri[2][1]),
            tri[0][1].max(tri[1][1]).max(tri[2][1]),
        );
        if band.is_some_and(|b| y1 < b[0] - BAND_MARGIN || y0 > b[1] + BAND_MARGIN) {
            continue;
        }
        let (e1, e2) = (
            [
                tri[1][0] - tri[0][0],
                tri[1][1] - tri[0][1],
                tri[1][2] - tri[0][2],
            ],
            [
                tri[2][0] - tri[0][0],
                tri[2][1] - tri[0][1],
                tri[2][2] - tri[0][2],
            ],
        );
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        // Walls stay bare.
        if len < 1e-9 || n[1].abs() / len < 0.3 {
            continue;
        }
        // Most triangles are nowhere near the outline; cutting them up would only add triangles.
        if wholly_inside(&tri, poly, &edges) {
            out.extend_from_slice(&tri);
            continue;
        }
        let (tx0, tx1) = (
            tri[0][0].min(tri[1][0]).min(tri[2][0]),
            tri[0][0].max(tri[1][0]).max(tri[2][0]),
        );
        let (tz0, tz1) = (
            tri[0][2].min(tri[1][2]).min(tri[2][2]),
            tri[0][2].max(tri[1][2]).max(tri[2][2]),
        );
        for ear in &ears {
            let (ex0, ex1) = (
                ear[0][0].min(ear[1][0]).min(ear[2][0]),
                ear[0][0].max(ear[1][0]).max(ear[2][0]),
            );
            let (ez0, ez1) = (
                ear[0][1].min(ear[1][1]).min(ear[2][1]),
                ear[0][1].max(ear[1][1]).max(ear[2][1]),
            );
            if ex1 < tx0 || ex0 > tx1 || ez1 < tz0 || ez0 > tz1 {
                continue;
            }
            shape.clear();
            shape.extend_from_slice(&tri);
            for k in 0..3 {
                clip(&shape, ear[k], ear[(k + 1) % 3], &mut next);
                std::mem::swap(&mut shape, &mut next);
                if shape.len() < 3 {
                    break;
                }
            }
            for k in 1..shape.len().saturating_sub(1) {
                out.extend_from_slice(&[shape[0], shape[k], shape[k + 1]]);
            }
        }
    }
    out
}

// A path through `points` that hugs the ground between them. A closed path ends where it began.
pub fn path(ground: &Ground, points: &[P3], closed: bool) -> Vec<P3> {
    let n = points.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    out.push(points[0]);
    for i in 0..if closed { n } else { n - 1 } {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let steps = (((b[0] - a[0]).hypot(b[2] - a[2]) / STEP).ceil() as usize).clamp(1, 400);
        for k in 1..=steps {
            let t = k as f32 / steps as f32;
            let (x, y, z) = (
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            );
            let y = if k == steps {
                b[1]
            } else {
                ground.height_at(x, z, Some(y)).map_or(y, |h| h + LIFT)
            };
            out.push([x, y, z]);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "these values are exact")]
mod tests {
    use super::*;

    fn area(tris: &[P3]) -> f32 {
        tris.as_chunks::<3>()
            .0
            .iter()
            .map(|t| cross([t[0][0], t[0][2]], [t[1][0], t[1][2]], [t[2][0], t[2][2]]).abs() / 2.0)
            .sum()
    }

    fn flat(size: f32, y: f32) -> (Vec<P3>, Vec<u32>) {
        (
            vec![
                [0.0, y, 0.0],
                [size, y, 0.0],
                [size, y, size],
                [0.0, y, size],
            ],
            vec![0, 1, 2, 0, 2, 3],
        )
    }

    #[test]
    fn triangulates_a_dented_polygon() {
        let l = [
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 2.0],
            [2.0, 2.0],
            [2.0, 4.0],
            [0.0, 4.0],
        ];
        let tris = triangulate(&l);
        assert_eq!(tris.len(), 4);
        let total: f32 = tris.iter().map(|t| cross(t[0], t[1], t[2]) / 2.0).sum();
        assert!((total - 12.0).abs() < 1e-4);
        let mut back = l;
        back.reverse();
        assert_eq!(triangulate(&back).len(), 4);
    }

    #[test]
    fn fill_matches_the_polygon_on_flat_ground() {
        let (p, i) = flat(40.0, 5.0);
        let ground = Ground::new(p, i);
        let l = [
            [10.0, 10.0],
            [30.0, 10.0],
            [30.0, 20.0],
            [20.0, 20.0],
            [20.0, 30.0],
            [10.0, 30.0],
        ];
        let tris = fill(&ground, &l, None);
        assert!((area(&tris) - 300.0).abs() < 0.01, "{}", area(&tris));
        assert!(tris.iter().all(|p| p[1] == 5.0));
    }

    #[test]
    fn fill_skips_ground_outside_the_height_band() {
        let (mut p, mut i) = flat(40.0, 0.0);
        let (p2, i2) = flat(40.0, 30.0);
        i.extend(i2.iter().map(|k| k + 4));
        p.extend(p2);
        let ground = Ground::new(p, i);
        let square = [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]];
        assert!((area(&fill(&ground, &square, None)) - 200.0).abs() < 0.01);
        let low = fill(&ground, &square, Some([0.0, 1.0]));
        assert!((area(&low) - 100.0).abs() < 0.01);
        assert!(low.iter().all(|p| p[1] == 0.0));
    }

    #[test]
    fn path_follows_the_ground_and_closes() {
        let (p, i) = flat(40.0, 5.0);
        let ground = Ground::new(p, i);
        let line = path(
            &ground,
            &[[5.0, 9.0, 5.0], [20.0, 9.0, 5.0], [20.0, 9.0, 20.0]],
            true,
        );
        assert_eq!(line.first(), line.last());
        assert!(line.len() > 10);
        assert!(line.iter().any(|p| (p[1] - 5.35).abs() < 1e-4));
    }

    #[test]
    fn triangles_away_from_the_outline_are_not_cut_up() {
        let (p, i) = flat(40.0, 0.0);
        let ground = Ground::new(p, i);
        let around = [[-5.0, -5.0], [45.0, -5.0], [45.0, 45.0], [-5.0, 45.0]];
        assert_eq!(fill(&ground, &around, None).len(), 6);
    }

    #[test]
    fn a_polygon_with_too_many_corners_gets_no_fill() {
        let (p, i) = flat(40.0, 0.0);
        let ground = Ground::new(p, i);
        let ring: Vec<[f64; 2]> = (0..600)
            .map(|k| {
                let turn = f64::from(k) / 600.0 * std::f64::consts::TAU;
                [20.0 + turn.cos() * 10.0, 20.0 + turn.sin() * 10.0]
            })
            .collect();
        assert_eq!(fill(&ground, &ring, None).len(), 0);
    }
}

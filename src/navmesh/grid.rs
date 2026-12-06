// Collision triangles binned by a metre grid over part of a zone, for the rays and moves the
// navmesh build tests: what the client's ground probe lands on, and whether a step off a ledge is
// stopped by a wall.

pub type Triangle = [[f32; 3]; 3];

pub struct TriGrid {
    x0: f32,
    z0: f32,
    across: usize,
    down: usize,
    start: Vec<u32>,
    items: Vec<u32>,
}

const CELL: f32 = 1.0;

impl TriGrid {
    // Bins the triangles `ids` names that reach into the square from `min` to `max` (x, z).
    pub fn new(
        min: [f32; 2],
        max: [f32; 2],
        ids: &[u32],
        corners: impl Fn(u32) -> Triangle,
    ) -> TriGrid {
        let across = (((max[0] - min[0]) / CELL).ceil() as usize).max(1);
        let down = (((max[1] - min[1]) / CELL).ceil() as usize).max(1);
        let mut grid = TriGrid {
            x0: min[0],
            z0: min[1],
            across,
            down,
            start: vec![0; across * down + 1],
            items: Vec::new(),
        };
        let spans: Vec<Option<[usize; 4]>> = ids
            .iter()
            .map(|&t| {
                let c = corners(t);
                let lo = |a: usize| c[0][a].min(c[1][a]).min(c[2][a]);
                let hi = |a: usize| c[0][a].max(c[1][a]).max(c[2][a]);
                grid.cells(lo(0), hi(0), lo(2), hi(2))
            })
            .collect();
        for span in spans.iter().flatten() {
            for z in span[2]..=span[3] {
                for x in span[0]..=span[1] {
                    grid.start[z * across + x + 1] += 1;
                }
            }
        }
        for i in 1..grid.start.len() {
            grid.start[i] += grid.start[i - 1];
        }
        let mut fill: Vec<u32> = grid.start[..grid.start.len() - 1].to_vec();
        grid.items = vec![0; grid.start[grid.start.len() - 1] as usize];
        for (&t, span) in ids.iter().zip(&spans) {
            let Some(span) = span else { continue };
            for z in span[2]..=span[3] {
                for x in span[0]..=span[1] {
                    let slot = &mut fill[z * across + x];
                    grid.items[*slot as usize] = t;
                    *slot += 1;
                }
            }
        }
        grid
    }

    // The cells from (x0, z0) to (x1, z1), clamped to the grid, or `None` when they miss it.
    fn cells(&self, x0: f32, x1: f32, z0: f32, z1: f32) -> Option<[usize; 4]> {
        let cell = |v: f32, o: f32| ((v - o) / CELL).floor();
        let (ax, bx) = (cell(x0, self.x0), cell(x1, self.x0));
        let (az, bz) = (cell(z0, self.z0), cell(z1, self.z0));
        let (w, h) = (self.across as f32, self.down as f32);
        if bx < 0.0 || bz < 0.0 || ax >= w || az >= h || ax.is_nan() || az.is_nan() {
            return None;
        }
        Some([
            ax.max(0.0) as usize,
            bx.min(w - 1.0) as usize,
            az.max(0.0) as usize,
            bz.min(h - 1.0) as usize,
        ])
    }

    // The triangles in the cells the box from (x0, z0) to (x1, z1) covers. One may come twice.
    pub fn near(&self, x0: f32, x1: f32, z0: f32, z1: f32) -> impl Iterator<Item = u32> + '_ {
        let span = self.cells(x0, x1, z0, z1);
        span.into_iter().flat_map(move |[ax, bx, az, bz]| {
            (az..=bz).flat_map(move |z| {
                (ax..=bx).flat_map(move |x| {
                    let c = z * self.across + x;
                    self.items[self.start[c] as usize..self.start[c + 1] as usize]
                        .iter()
                        .copied()
                })
            })
        })
    }
}

// The height of triangle `t` at (x, z), when (x, z) is over it or no further than `slack` from
// it. Upright triangles have no height.
pub fn height_at(t: &Triangle, x: f32, z: f32, slack: f32) -> Option<f32> {
    let [a, b, c] = t;
    let d = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
    if d.abs() < 1e-8 {
        return None;
    }
    let u = ((x - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (z - a[2])) / d;
    let w = ((b[0] - a[0]) * (z - a[2]) - (x - a[0]) * (b[2] - a[2])) / d;
    let inside = u >= -1e-5 && w >= -1e-5 && u + w <= 1.0 + 1e-5;
    if !inside && (slack <= 0.0 || distance_xz(t, x, z) > slack) {
        return None;
    }
    Some(a[1] + u * (b[1] - a[1]) + w * (c[1] - a[1]))
}

pub fn distance_xz(t: &Triangle, x: f32, z: f32) -> f32 {
    (0..3)
        .map(|i| {
            let (p, q) = (t[i], t[(i + 1) % 3]);
            let (ex, ez) = (q[0] - p[0], q[2] - p[2]);
            let len = ex * ex + ez * ez;
            let s = if len > 0.0 {
                (((x - p[0]) * ex + (z - p[2]) * ez) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (x - p[0] - ex * s).hypot(z - p[2] - ez * s)
        })
        .fold(f32::INFINITY, f32::min)
}

// Where segment p→q crosses triangle abc, from either side: the triangle's front normal,
// (b - a) × (c - a), or `None` when it doesn't.
pub fn crossing(p: [f32; 3], q: [f32; 3], t: &Triangle) -> Option<[f32; 3]> {
    let sub = |u: [f32; 3], v: [f32; 3]| [u[0] - v[0], u[1] - v[1], u[2] - v[2]];
    let cross = |u: [f32; 3], v: [f32; 3]| {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let dot = |u: [f32; 3], v: [f32; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let (d, e1, e2) = (sub(q, p), sub(t[1], t[0]), sub(t[2], t[0]));
    let h = cross(d, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = sub(p, t[0]);
    let u = dot(s, h) / det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qq = cross(s, e1);
    let v = dot(d, qq) / det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let along = dot(e2, qq) / det;
    (0.0..=1.0).contains(&along).then(|| cross(e1, e2))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOOR: Triangle = [[0.0, 2.0, 0.0], [0.0, 2.0, 4.0], [4.0, 2.0, 0.0]];

    #[test]
    fn heights_are_found_over_a_triangle_or_just_beside_it() {
        assert_eq!(height_at(&FLOOR, 1.0, 1.0, 0.0), Some(2.0));
        assert_eq!(height_at(&FLOOR, 3.0, 3.0, 0.0), None);
        assert_eq!(height_at(&FLOOR, -0.004, 1.0, 0.005), Some(2.0));
        let upright = [[0.0, 0.0, 0.0], [0.0, 4.0, 0.0], [4.0, 0.0, 0.0]];
        assert_eq!(height_at(&upright, 1.0, 0.0, 0.0), None);
    }

    #[test]
    fn segments_cross_triangles_from_either_side() {
        let up = crossing([1.0, 0.0, 1.0], [1.0, 4.0, 1.0], &FLOOR).unwrap();
        assert!(up[1] > 0.0, "the floor faces up: {up:?}");
        assert!(crossing([1.0, 4.0, 1.0], [1.0, 0.0, 1.0], &FLOOR).is_some());
        assert!(crossing([1.0, 3.0, 1.0], [1.0, 5.0, 1.0], &FLOOR).is_none());
        assert!(crossing([3.0, 0.0, 3.0], [3.0, 4.0, 3.0], &FLOOR).is_none());
    }

    #[test]
    fn the_grid_finds_triangles_near_a_point() {
        let tris = [
            FLOOR,
            [[10.0, 0.0, 10.0], [10.0, 0.0, 11.0], [11.0, 0.0, 10.0]],
        ];
        let grid = TriGrid::new([0.0, 0.0], [8.0, 8.0], &[0, 1], |t| tris[t as usize]);
        let at = |x: f32, z: f32| grid.near(x, x, z, z).collect::<Vec<_>>();
        assert_eq!(at(1.5, 1.5), [0]);
        assert_eq!(at(6.0, 6.0), [] as [u32; 0]);
        assert!(at(10.5, 10.5).is_empty(), "outside the grid");
    }
}

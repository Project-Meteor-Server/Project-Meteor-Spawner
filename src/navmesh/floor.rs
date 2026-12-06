// What the finished navmesh has under a point: ground, water, or ground monsters keep off. The
// view's readout asks this as the pointer moves. It stays in memory while the zone is open, so
// each polygon keeps only its own points, and its triangles as bytes that count into them.

use super::grid::{height_at, Triangle};
use super::{Navmesh, AVOIDED, HEIGHT_M, PRUNED, WATER};

const CELL: f32 = 8.0;
// A zone with far-flung points gets bigger cells instead of a bigger grid.
const MAX_CELLS_PER_SIDE: f32 = 1024.0;
// Floors over one another are at least a walker's height apart, so half of that tells them
// apart.
const REACH: f32 = HEIGHT_M / 2.0;
// As many points as a byte can count.
const PATCH_POINTS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Footing {
    Walkable,
    Water,
    Avoided,
}

// One polygon's triangles, or a part of them when the polygon has more points than a byte can
// count. A patch ends where the next one starts.
struct Patch {
    first_point: u32,
    first_triangle: u32,
    footing: Footing,
}

pub struct Floor {
    points: Vec<[f32; 3]>,
    // Each corner is a point of the triangle's own patch, counted from the patch's first.
    triangles: Vec<[u8; 3]>,
    // One more than there are, so that every patch has a next.
    patches: Vec<Patch>,
    min: [f32; 2],
    cell: f32,
    across: usize,
    down: usize,
    // The patches that reach into cell c are items[starts[c]..starts[c + 1]].
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl Floor {
    // Leaves out what no one reaches: the server's navmesh does not have it.
    pub fn new(mesh: &Navmesh) -> Floor {
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut patches = Vec::new();
        // The mesh's number for each point of the patch being filled.
        let mut named: Vec<u32> = Vec::new();
        for poly in mesh.polys.iter().filter(|p| p.flags & PRUNED == 0) {
            let footing = if poly.flags & AVOIDED != 0 {
                Footing::Avoided
            } else if poly.area == WATER {
                Footing::Water
            } else {
                Footing::Walkable
            };
            let first = poly.first_triangle as usize * 3;
            let last = first + poly.triangles as usize * 3;
            let mut open = false;
            for corners in mesh.indices.get(first..last).unwrap_or(&[]).as_chunks().0 {
                let corners: &[u32; 3] = corners;
                if corners.iter().any(|&k| k as usize >= mesh.positions.len()) {
                    continue;
                }
                let new = (0..3)
                    .filter(|&i| {
                        !named.contains(&corners[i]) && !corners[..i].contains(&corners[i])
                    })
                    .count();
                if !open || named.len() + new > PATCH_POINTS {
                    patches.push(Patch {
                        first_point: points.len() as u32,
                        first_triangle: triangles.len() as u32,
                        footing,
                    });
                    named.clear();
                    open = true;
                }
                triangles.push(corners.map(|k| {
                    let at = named.iter().position(|&n| n == k).unwrap_or_else(|| {
                        named.push(k);
                        points.push(mesh.positions[k as usize]);
                        named.len() - 1
                    });
                    at as u8
                }));
            }
        }
        patches.push(Patch {
            first_point: points.len() as u32,
            first_triangle: triangles.len() as u32,
            footing: Footing::Walkable,
        });
        // These are kept while the zone is open, so they give back the room they grew into.
        points.shrink_to_fit();
        triangles.shrink_to_fit();
        patches.shrink_to_fit();
        let mut floor = Floor {
            points,
            triangles,
            patches,
            min: [0.0; 2],
            cell: CELL,
            across: 0,
            down: 0,
            starts: vec![0],
            items: Vec::new(),
        };
        floor.bin();
        floor
    }

    fn points_of(&self, patch: usize) -> &[[f32; 3]] {
        let (from, to) = (&self.patches[patch], &self.patches[patch + 1]);
        &self.points[from.first_point as usize..to.first_point as usize]
    }

    // Sorts the patches into the grid's cells by the box around each.
    fn bin(&mut self) {
        let (mut min, mut max) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for p in &self.points {
            min = [min[0].min(p[0]), min[1].min(p[2])];
            max = [max[0].max(p[0]), max[1].max(p[2])];
        }
        if self.points.is_empty() {
            return;
        }
        let cell = CELL.max((max[0] - min[0]).max(max[1] - min[1]) / MAX_CELLS_PER_SIDE);
        let across = ((max[0] - min[0]) / cell) as usize + 1;
        let down = ((max[1] - min[1]) / cell) as usize + 1;
        let patches = self.patches.len() - 1;
        // The cells a patch reaches into: first and last across, first and last down.
        let span = |patch: usize| {
            let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
            for p in self.points_of(patch) {
                lo = [lo[0].min(p[0]), lo[1].min(p[2])];
                hi = [hi[0].max(p[0]), hi[1].max(p[2])];
            }
            let at = |v: f32, axis: usize, cells: usize| {
                (((v - min[axis]) / cell) as usize).min(cells - 1)
            };
            (
                at(lo[0], 0, across)..=at(hi[0], 0, across),
                at(lo[1], 1, down)..=at(hi[1], 1, down),
            )
        };
        let mut starts = vec![0u32; across * down + 1];
        for patch in 0..patches {
            let (xs, zs) = span(patch);
            for z in zs {
                for x in xs.clone() {
                    starts[z * across + x + 1] += 1;
                }
            }
        }
        for c in 1..starts.len() {
            starts[c] += starts[c - 1];
        }
        let mut next = starts.clone();
        let mut items = vec![0u32; starts.last().copied().unwrap_or(0) as usize];
        for patch in 0..patches {
            let (xs, zs) = span(patch);
            for z in zs {
                for x in xs.clone() {
                    let slot = &mut next[z * across + x];
                    items[*slot as usize] = patch as u32;
                    *slot += 1;
                }
            }
        }
        (self.min, self.cell, self.across, self.down) = (min, cell, across, down);
        (self.starts, self.items) = (starts, items);
    }

    // What the navmesh has at `p`, when one of its floors is within reach of that height.
    pub fn at(&self, p: [f32; 3]) -> Option<Footing> {
        let cx = ((p[0] - self.min[0]) / self.cell).floor();
        let cz = ((p[2] - self.min[1]) / self.cell).floor();
        let inside = cx >= 0.0 && cz >= 0.0 && cx < self.across as f32 && cz < self.down as f32;
        if !inside {
            return None;
        }
        let cell = cz as usize * self.across + cx as usize;
        let mut best: Option<(f32, Footing)> = None;
        for &patch in &self.items[self.starts[cell] as usize..self.starts[cell + 1] as usize] {
            let patch = patch as usize;
            let points = self.points_of(patch);
            let (from, to) = (&self.patches[patch], &self.patches[patch + 1]);
            for t in &self.triangles[from.first_triangle as usize..to.first_triangle as usize] {
                let corners: Triangle = t.map(|k| points[usize::from(k)]);
                let Some(y) = height_at(&corners, p[0], p[2], 0.0) else {
                    continue;
                };
                let off = (y - p[1]).abs();
                if off <= REACH && best.is_none_or(|(least, _)| off < least) {
                    best = Some((off, from.footing));
                }
            }
        }
        best.map(|(_, footing)| footing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmesh::{Poly, GROUND};

    // A flat square polygon of two triangles, `side` wide, with one corner at `at`.
    fn square(mesh: &mut Navmesh, [x, y, z]: [f32; 3], side: f32, area: u8, flags: u8) {
        let first = mesh.positions.len() as u32;
        mesh.positions.extend([
            [x, y, z],
            [x + side, y, z],
            [x + side, y, z + side],
            [x, y, z + side],
        ]);
        let first_triangle = (mesh.indices.len() / 3) as u32;
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|k| first + k));
        mesh.polys.push(Poly {
            area,
            flags,
            first_triangle,
            triangles: 2,
            ..Poly::default()
        });
    }

    #[test]
    fn the_ground_under_a_point_is_told_by_its_kind() {
        let mut mesh = Navmesh::default();
        square(&mut mesh, [0.0, 0.0, 0.0], 10.0, GROUND, 0);
        square(&mut mesh, [10.0, 0.0, 0.0], 10.0, WATER, 0);
        square(&mut mesh, [20.0, 0.0, 0.0], 10.0, GROUND, AVOIDED);
        square(&mut mesh, [30.0, 0.0, 0.0], 10.0, GROUND, PRUNED);
        let floor = Floor::new(&mesh);
        assert_eq!(floor.at([5.0, 0.1, 5.0]), Some(Footing::Walkable));
        assert_eq!(floor.at([15.0, 0.0, 5.0]), Some(Footing::Water));
        assert_eq!(floor.at([25.0, -0.2, 5.0]), Some(Footing::Avoided));
        // What no one reaches is not navmesh, and neither is what lies past its edge.
        assert_eq!(floor.at([35.0, 0.0, 5.0]), None);
        assert_eq!(floor.at([5.0, 0.0, 10.5]), None);
        assert_eq!(floor.at([-500.0, 0.0, 5.0]), None);
        assert_eq!(floor.at([f32::NAN, 0.0, 5.0]), None);
    }

    #[test]
    fn floors_over_one_another_are_told_apart_by_height() {
        let mut mesh = Navmesh::default();
        square(&mut mesh, [0.0, 0.0, 0.0], 10.0, GROUND, 0);
        square(&mut mesh, [0.0, 5.0, 0.0], 10.0, WATER, 0);
        let floor = Floor::new(&mesh);
        assert_eq!(floor.at([5.0, 0.4, 5.0]), Some(Footing::Walkable));
        assert_eq!(floor.at([5.0, 4.7, 5.0]), Some(Footing::Water));
        // A roof between the two is on neither.
        assert_eq!(floor.at([5.0, 2.5, 5.0]), None);
    }

    #[test]
    fn of_two_floors_in_reach_the_nearer_one_is_under_the_point() {
        let mut mesh = Navmesh::default();
        square(&mut mesh, [0.0, 0.0, 0.0], 10.0, GROUND, 0);
        square(&mut mesh, [0.0, 0.8, 0.0], 10.0, WATER, 0);
        let floor = Floor::new(&mesh);
        assert_eq!(floor.at([5.0, 0.1, 5.0]), Some(Footing::Walkable));
        assert_eq!(floor.at([5.0, 0.7, 5.0]), Some(Footing::Water));
    }

    #[test]
    fn a_polygon_with_more_points_than_a_byte_counts_is_still_whole() {
        // One polygon: a strip of 200 squares, no two sharing a point.
        let mut mesh = Navmesh::default();
        for i in 0..200 {
            square(&mut mesh, [i as f32, 0.0, 0.0], 1.0, GROUND, 0);
        }
        mesh.polys = vec![Poly {
            area: GROUND,
            triangles: 400,
            ..Poly::default()
        }];
        let floor = Floor::new(&mesh);
        assert_eq!(floor.patches.len() - 1, 4, "800 points in patches of 256");
        for i in 0..200 {
            let at = [i as f32 + 0.5, 0.0, 0.5];
            assert_eq!(floor.at(at), Some(Footing::Walkable), "square {i}");
        }
    }

    #[test]
    fn a_mesh_that_points_past_its_end_is_skipped() {
        let mut mesh = Navmesh::default();
        square(&mut mesh, [0.0, 0.0, 0.0], 10.0, GROUND, 0);
        // A triangle with a corner that is not there, and a polygon with triangles that are not.
        mesh.indices[5] = 99;
        mesh.polys.push(Poly {
            area: GROUND,
            first_triangle: 1,
            triangles: 7,
            ..Poly::default()
        });
        let floor = Floor::new(&mesh);
        assert_eq!(floor.at([8.0, 0.0, 2.0]), Some(Footing::Walkable));
        assert_eq!(floor.at([2.0, 0.0, 8.0]), None);
    }

    #[test]
    fn no_navmesh_has_nothing_under_any_point() {
        let floor = Floor::new(&Navmesh::default());
        assert_eq!(floor.at([0.0, 0.0, 0.0]), None);
    }
}

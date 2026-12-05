// A zone's collision triangles in an XZ grid, for camera ray picks and "how high is the ground
// here".

const CELL: f32 = 8.0;
// A file with far-flung points gets bigger cells instead of a bigger grid.
const MAX_CELLS_PER_SIDE: f32 = 2048.0;
// No zone is anywhere near this wide; a point past it means a broken file.
const MAX_COORD: f32 = 1.0e6;

pub struct Ground {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    cell: f32,
    nx: usize,
    nz: usize,
    offsets: Vec<u32>,
    items: Vec<u32>,
}

// Reads a collision OBJ: `v x y z` and `f a b c` lines, 1-based, maybe `a/t/n`.
pub fn parse_obj(bytes: &[u8]) -> Result<(Vec<[f32; 3]>, Vec<u32>), String> {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut face: Vec<u32> = Vec::new();
    for line in bytes.split(|&b| b == b'\n') {
        if line.len() < 2 || line[1] != b' ' {
            continue;
        }
        let mut fields = line[2..]
            .split(u8::is_ascii_whitespace)
            .filter(|f| !f.is_empty());
        match line[0] {
            b'v' => {
                let mut v = [0f32; 3];
                for slot in &mut v {
                    *slot = fields
                        .next()
                        .and_then(|f| std::str::from_utf8(f).ok())
                        .and_then(|f| f.parse().ok())
                        .unwrap_or(0.0);
                }
                if v.iter().any(|c| !c.is_finite() || c.abs() > MAX_COORD) {
                    return Err(format!(
                        "point {} is not a usable position",
                        positions.len() + 1
                    ));
                }
                positions.push(v);
            }
            b'f' => {
                face.clear();
                for f in fields {
                    let first = f.split(|&b| b == b'/').next().unwrap_or(f);
                    let Some(i) = std::str::from_utf8(first)
                        .ok()
                        .and_then(|s| s.parse::<i64>().ok())
                    else {
                        break;
                    };
                    face.push(if i < 0 {
                        (positions.len() as i64 + i) as u32
                    } else {
                        (i - 1) as u32
                    });
                }
                for k in 1..face.len().saturating_sub(1) {
                    indices.extend([face[0], face[k], face[k + 1]]);
                }
            }
            _ => {}
        }
    }
    Ok((positions, indices))
}

impl Ground {
    pub fn new(positions: Vec<[f32; 3]>, mut indices: Vec<u32>) -> Ground {
        let count = positions.len() as u32;
        let ok: Vec<u32> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| t.iter().all(|&i| i < count))
            .flatten()
            .copied()
            .collect();
        indices = ok;
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &positions {
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        if positions.is_empty() {
            min = [0.0; 3];
            max = [0.0; 3];
        }
        let widest = (max[0] - min[0]).max(max[2] - min[2]);
        let cell = CELL.max(widest / MAX_CELLS_PER_SIDE);
        let nx = ((max[0] - min[0]) / cell).ceil() as usize + 1;
        let nz = ((max[2] - min[2]) / cell).ceil() as usize + 1;
        let range = |t: &[u32]| {
            let (mut x0, mut x1, mut z0, mut z1) = (
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
            );
            for &i in t {
                let p = positions[i as usize];
                x0 = x0.min(p[0]);
                x1 = x1.max(p[0]);
                z0 = z0.min(p[2]);
                z1 = z1.max(p[2]);
            }
            let cell = |v: f32, lo: f32| ((v - lo) / cell).floor() as usize;
            (
                cell(x0, min[0]),
                cell(x1, min[0]),
                cell(z0, min[2]),
                cell(z1, min[2]),
            )
        };
        let mut offsets = vec![0u32; nx * nz + 1];
        for t in indices.as_chunks::<3>().0 {
            let (a, b, c, d) = range(t);
            for z in c..=d {
                for x in a..=b {
                    offsets[z * nx + x + 1] += 1;
                }
            }
        }
        for k in 1..offsets.len() {
            offsets[k] += offsets[k - 1];
        }
        let mut next = offsets.clone();
        let mut items = vec![0u32; offsets.last().copied().unwrap_or(0) as usize];
        for (ti, t) in indices.as_chunks::<3>().0.iter().enumerate() {
            let (a, b, c, d) = range(t);
            for z in c..=d {
                for x in a..=b {
                    let slot = &mut next[z * nx + x];
                    items[*slot as usize] = ti as u32;
                    *slot += 1;
                }
            }
        }
        Ground {
            positions,
            indices,
            min,
            max,
            cell,
            nx,
            nz,
            offsets,
            items,
        }
    }

    fn cell(&self, x: f32, z: f32) -> Option<usize> {
        let cx = ((x - self.min[0]) / self.cell).floor();
        let cz = ((z - self.min[2]) / self.cell).floor();
        if cx < 0.0 || cz < 0.0 || cx >= self.nx as f32 || cz >= self.nz as f32 {
            return None;
        }
        Some(cz as usize * self.nx + cx as usize)
    }

    // Möller–Trumbore: distance along the ray, if it hits.
    fn hit(&self, t: usize, o: [f32; 3], d: [f32; 3]) -> Option<f32> {
        let a = self.positions[self.indices[t * 3] as usize];
        let b = self.positions[self.indices[t * 3 + 1] as usize];
        let c = self.positions[self.indices[t * 3 + 2] as usize];
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let h = [
            d[1] * e2[2] - d[2] * e2[1],
            d[2] * e2[0] - d[0] * e2[2],
            d[0] * e2[1] - d[1] * e2[0],
        ];
        let det = e1[0] * h[0] + e1[1] * h[1] + e1[2] * h[2];
        if det.abs() < 1e-9 {
            return None;
        }
        let f = 1.0 / det;
        let s = [o[0] - a[0], o[1] - a[1], o[2] - a[2]];
        let u = f * (s[0] * h[0] + s[1] * h[1] + s[2] * h[2]);
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = [
            s[1] * e1[2] - s[2] * e1[1],
            s[2] * e1[0] - s[0] * e1[2],
            s[0] * e1[1] - s[1] * e1[0],
        ];
        let v = f * (d[0] * q[0] + d[1] * q[1] + d[2] * q[2]);
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let dist = f * (e2[0] * q[0] + e2[1] * q[1] + e2[2] * q[2]);
        (dist > 1e-4).then_some(dist)
    }

    pub fn triangle(&self, t: u32) -> [[f32; 3]; 3] {
        let i = t as usize * 3;
        [
            self.positions[self.indices[i] as usize],
            self.positions[self.indices[i + 1] as usize],
            self.positions[self.indices[i + 2] as usize],
        ]
    }

    // Triangles that may touch the XZ box, each once.
    pub fn triangles_in(&self, lo: [f32; 2], hi: [f32; 2]) -> Vec<u32> {
        let cell = |v: f32, min: f32, n: usize| {
            (((v - min) / self.cell).floor().max(0.0) as usize).min(n - 1)
        };
        let mut out = Vec::new();
        if hi[0] < self.min[0] || hi[1] < self.min[2] || lo[0] > self.max[0] || lo[1] > self.max[2]
        {
            return out;
        }
        for z in cell(lo[1], self.min[2], self.nz)..=cell(hi[1], self.min[2], self.nz) {
            for x in cell(lo[0], self.min[0], self.nx)..=cell(hi[0], self.min[0], self.nx) {
                out.extend_from_slice(self.cell_items(z * self.nx + x));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn cell_items(&self, cell: usize) -> &[u32] {
        &self.items[self.offsets[cell] as usize..self.offsets[cell + 1] as usize]
    }

    // Nearest hit along a ray with unit direction `d`.
    pub fn raycast(&self, o: [f32; 3], d: [f32; 3]) -> Option<[f32; 3]> {
        const MAX_DIST: f32 = 6000.0;
        let step = self.cell * 0.5;
        let horiz = d[0].hypot(d[2]);
        // A straight-down ray only ever touches one cell.
        let (n, ds) = if horiz < 1e-6 {
            (1, 0.0)
        } else {
            ((MAX_DIST * horiz / step).ceil() as usize, step / horiz)
        };
        let mut best = f32::INFINITY;
        let mut last = None;
        for s in 0..=n {
            let t = s as f32 * ds;
            if t > best {
                break;
            }
            let cell = self.cell(o[0] + d[0] * t, o[2] + d[2] * t);
            if cell.is_none() || cell == last {
                continue;
            }
            last = cell;
            for &tri in cell.map_or(&[][..], |c| self.cell_items(c)) {
                if let Some(dist) = self.hit(tri as usize, o, d) {
                    best = best.min(dist);
                }
            }
        }
        best.is_finite()
            .then(|| [o[0] + d[0] * best, o[1] + d[1] * best, o[2] + d[2] * best])
    }

    // Ground height at (x, z): the surface nearest `near_y` if given, else the highest.
    pub fn height_at(&self, x: f32, z: f32, near_y: Option<f32>) -> Option<f32> {
        let cell = self.cell(x, z)?;
        let top = self.max[1] + 10.0;
        let heights = self
            .cell_items(cell)
            .iter()
            .filter_map(|&t| self.hit(t as usize, [x, top, z], [0.0, -1.0, 0.0]))
            .map(|t| top - t);
        match near_y {
            Some(y) => heights.min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs())),
            None => heights.max_by(f32::total_cmp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBJ: &str = "# two floors\nv 0 0 0\nv 20 0 0\nv 20 0 20\nv 0 0 20\nv 0 5 0\nv 20 5 0\nv 20 5 20\nf 1 2 3 4\nf 5/1/1 6/2/1 -1/3/1\n";

    #[test]
    fn obj_faces_become_triangles() {
        let (p, i) = parse_obj(OBJ.as_bytes()).unwrap();
        assert_eq!(p.len(), 7);
        assert_eq!(i, vec![0, 1, 2, 0, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn heights_and_rays() {
        let (p, i) = parse_obj(OBJ.as_bytes()).unwrap();
        let g = Ground::new(p, i);
        assert_eq!(g.height_at(15.0, 5.0, None), Some(5.0));
        assert_eq!(g.height_at(15.0, 5.0, Some(0.5)), Some(0.0));
        assert_eq!(g.height_at(5.0, 15.0, None), Some(0.0));
        assert_eq!(g.height_at(50.0, 5.0, None), None);
        let hit = g.raycast([5.0, 10.0, 15.0], [0.0, -1.0, 0.0]).unwrap();
        assert!((hit[1] - 0.0).abs() < 1e-4);
        let d = 1.0 / 2f32.sqrt();
        let hit = g.raycast([-10.0, 10.0, 15.0], [d, -d, 0.0]).unwrap();
        assert!((hit[0] - 0.0).abs() < 1e-3 && hit[1].abs() < 1e-3);
        assert!(g.raycast([5.0, 10.0, 15.0], [0.0, 1.0, 0.0]).is_none());
    }

    #[test]
    fn rejects_points_that_are_not_positions() {
        assert!(parse_obj(b"v 0 0 0\nv nan 0 0\n").is_err());
        assert!(parse_obj(b"v 0 0 0\nv 1e30 0 0\n").is_err());
        assert!(parse_obj(b"v 0 0 0\nv inf 0 0\n").is_err());
    }

    #[test]
    fn a_wide_mesh_gets_bigger_cells_not_more_of_them() {
        let far = 900_000.0;
        let positions = vec![[0.0, 0.0, 0.0], [far, 0.0, 0.0], [far, 0.0, far]];
        let g = Ground::new(positions, vec![0, 1, 2]);
        assert!(g.nx <= 2049 && g.nz <= 2049);
        let y = g.height_at(far * 0.75, far * 0.5, None).unwrap();
        assert!(y.abs() < 1e-3);
    }
}

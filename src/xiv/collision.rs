// Collision shapes (SEDB "PHB") and a zone's collision put together from them.
//
// A shape file starts "SEDBPHB\0" and holds a "PHB.GBD\0" block at 0xC0. From the block's start:
// +0x38 u32 vertex offset, +0x3C u32 vertex count (three f32 each), +0x60 u32 triangle offset,
// +0x64 u32 triangle count (u16 a, b, c, material). Offsets count from the block. The search
// trees after it aren't needed. Layout as the navgen tools read it: navgen/tools/dump_collision.py.

use super::Bytes;
use glam::{Mat4, Vec3};

const BLOCK: usize = 0xC0;
const MAX_VERTICES: usize = 1 << 20;
const MAX_TRIANGLES: usize = 1 << 20;
// No zone is anywhere near this wide; a point past it means a broken file or placement.
const MAX_COORD: f32 = 1.0e6;

pub struct Shape {
    pub vertices: Vec<Vec3>,
    // a, b, c and the surface's material.
    pub triangles: Vec<[u16; 4]>,
}

pub fn parse(data: &[u8]) -> Result<Shape, String> {
    read(Bytes(data)).ok_or_else(|| "not a collision shape file".to_owned())
}

fn read(b: Bytes) -> Option<Shape> {
    if b.slice(0, 8)? != b"SEDBPHB\0" || b.slice(BLOCK, 8)? != b"PHB.GBD\0" {
        return None;
    }
    let vertex_at = BLOCK.checked_add(b.u32(BLOCK + 0x38)? as usize)?;
    let vertex_count = b.u32(BLOCK + 0x3c)? as usize;
    let triangle_at = BLOCK.checked_add(b.u32(BLOCK + 0x60)? as usize)?;
    let triangle_count = b.u32(BLOCK + 0x64)? as usize;
    if vertex_count > MAX_VERTICES || triangle_count > MAX_TRIANGLES {
        return None;
    }
    let vertices = (0..vertex_count)
        .map(|i| {
            let at = vertex_at + i * 12;
            let v = Vec3::new(b.f32(at)?, b.f32(at + 4)?, b.f32(at + 8)?);
            v.is_finite().then_some(v)
        })
        .collect::<Option<Vec<_>>>()?;
    let triangles = (0..triangle_count)
        .map(|i| {
            let at = triangle_at + i * 8;
            let t = [b.u16(at)?, b.u16(at + 2)?, b.u16(at + 4)?, b.u16(at + 6)?];
            t[..3]
                .iter()
                .all(|&k| usize::from(k) < vertex_count)
                .then_some(t)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Shape {
        vertices,
        triangles,
    })
}

// Where some of a zone's collision came from: the attribute node that placed it, the node's
// kind and the shape file. Telling floor from wall and water starts from these.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Group {
    pub object: String,
    pub kind: u32,
    pub file: u32,
    pub switched: bool,
}

// A zone's collision in world space, one triangle soup.
#[derive(Default)]
pub struct Soup {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub groups: Vec<Group>,
    // For each triangle, its group and its surface's material.
    pub triangle_groups: Vec<u32>,
    pub materials: Vec<u8>,
}

impl Soup {
    // Adds a shape where `matrix` places it, unless that puts it out of reach. A mirroring
    // placement turns its triangles inside out, so their corners are swapped back to keep them
    // facing the same way.
    pub fn add(&mut self, shape: &Shape, matrix: Mat4, group: u32) -> bool {
        let base = self.positions.len();
        let Ok(start) = u32::try_from(base) else {
            return false;
        };
        if base + shape.vertices.len() >= u32::MAX as usize {
            return false;
        }
        let placed: Vec<[f32; 3]> = shape
            .vertices
            .iter()
            .map(|&v| matrix.transform_point3(v).to_array())
            .collect();
        if placed
            .iter()
            .flatten()
            .any(|c| !c.is_finite() || c.abs() > MAX_COORD)
        {
            return false;
        }
        self.positions.extend(placed);
        let mirrored = matrix.determinant() < 0.0;
        for t in &shape.triangles {
            let [a, b, c] = [t[0], t[1], t[2]].map(|k| start + u32::from(k));
            self.indices
                .extend(if mirrored { [a, c, b] } else { [a, b, c] });
            self.triangle_groups.push(group);
            self.materials.push(t[3].min(255) as u8);
        }
        true
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn file(vertices: &[[f32; 3]], triangles: &[[u16; 4]]) -> Vec<u8> {
        let mut out = b"SEDBPHB\0".to_vec();
        out.resize(BLOCK, 0);
        out.extend(b"PHB.GBD\0");
        out.resize(BLOCK + 0x80, 0);
        let vertex_at = 0x80u32;
        let triangle_at = vertex_at + 12 * vertices.len() as u32;
        out[BLOCK + 0x38..BLOCK + 0x3c].copy_from_slice(&vertex_at.to_le_bytes());
        out[BLOCK + 0x3c..BLOCK + 0x40].copy_from_slice(&(vertices.len() as u32).to_le_bytes());
        out[BLOCK + 0x60..BLOCK + 0x64].copy_from_slice(&triangle_at.to_le_bytes());
        out[BLOCK + 0x64..BLOCK + 0x68].copy_from_slice(&(triangles.len() as u32).to_le_bytes());
        for v in vertices.iter().flatten() {
            out.extend(v.to_le_bytes());
        }
        for t in triangles.iter().flatten() {
            out.extend(t.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_shape_reads_its_corners_and_triangles() {
        let data = file(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            &[[0, 1, 2, 6]],
        );
        let shape = parse(&data).unwrap();
        assert_eq!(shape.vertices[1], Vec3::X);
        assert_eq!(shape.triangles, vec![[0, 1, 2, 6]]);
        let mut soup = Soup::default();
        soup.add(&shape, Mat4::IDENTITY, 0);
        assert_eq!(soup.materials, [6]);
    }

    #[test]
    fn broken_shapes_are_refused() {
        let corners = [[0.0; 3]; 3];
        assert!(
            parse(&file(&corners, &[[0, 1, 3, 0]])).is_err(),
            "a corner past the end"
        );
        let data = file(&corners, &[[0, 1, 2, 0]]);
        assert!(parse(&data[..data.len() - 1]).is_err(), "cut short");
        assert!(parse(b"SEDBPHB\0").is_err());
    }

    #[test]
    fn a_mirrored_shape_keeps_facing_up() {
        let shape = parse(&file(
            &[[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            &[[0, 1, 2, 0]],
        ))
        .unwrap();
        let facing = |soup: &Soup| {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(soup.positions[soup.indices[i] as usize]));
            (b - a).cross(c - a).y
        };
        let mut plain = Soup::default();
        plain.add(&shape, Mat4::from_translation(Vec3::new(5.0, 2.0, 0.0)), 7);
        assert_eq!(plain.triangle_groups, [7]);
        assert!(Vec3::from(plain.positions[0]).distance(Vec3::new(5.0, 2.0, 0.0)) < 1e-6);
        let mut far = Soup::default();
        assert!(!far.add(&shape, Mat4::from_translation(Vec3::splat(1e30)), 0));
        assert!(far.positions.is_empty() && far.triangle_groups.is_empty());
        let mut mirror = Soup::default();
        mirror.add(&shape, Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)), 0);
        assert!(facing(&plain) > 0.0);
        assert!(facing(&mirror) > 0.0);
    }
}

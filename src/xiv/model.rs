// Models: a 'wrb' section holding a tree of chunks, and one 'shd' section per material.
//
//   MDL  one per model part: NAME, MESH x n, AABB (with COMP, the box positions are packed into)
//   MESH HEAD, STR (material name), STMS (indices), STMS (vertices)
//
// A STMS chunk (big-endian) is: stream count, element count, stride, 0, then per stream
// { offset, type, components, u16 usage }, then the elements.
//   type:  2 half float, 3 four bytes 0..1, 4 four shorts -1..1, 6 four bytes as integers
//   usage: 0 position, 2 normal, 3 and 4 colours, 8..11 texture coordinates, 13 tangent
//
// A 'shd' section holds the material's compiled programs, a PRAM chunk with its settings, and a
// table that says which texture each of the program's samplers reads.

use super::sedb::{chunk, Chunk, Resource, Section};
use super::shader::{self, Program, Semantic};
use super::Bytes;

const MAX_VERTICES: usize = 1 << 20;
const MAX_INDICES: usize = 1 << 22;
const MAX_STREAMS: usize = 32;
const MAX_PARAMS: usize = 512;

// How a vertex value is stored once repacked; each matches a wgpu vertex format.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Packing {
    Snorm16x2,
    Snorm16x4,
    Unorm8x4,
    Half2,
    Half4,
}

impl Packing {
    pub fn size(self) -> usize {
        match self {
            Packing::Snorm16x2 | Packing::Unorm8x4 | Packing::Half2 => 4,
            Packing::Snorm16x4 | Packing::Half4 => 8,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Attribute {
    pub semantic: Semantic,
    pub packing: Packing,
    pub offset: usize,
}

pub struct Mesh {
    pub material: String,
    pub indices: Vec<u16>,
    // Little-endian, `stride` bytes per vertex, laid out as `attributes` says.
    pub vertices: Vec<u8>,
    pub stride: usize,
    pub attributes: Vec<Attribute>,
    // Packed positions unpack as p * scale + offset.
    pub scale: [f32; 3],
    pub offset: [f32; 3],
    // The box around the unpacked positions, lowest corner first.
    pub bounds: [[f32; 3]; 2],
}

// In drawing order: solid parts, then blended ones over them, then decals.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub enum Layer {
    #[default]
    Solid,
    Blended,
    // Blended and lying on other surfaces, like the shadows under tents.
    Decal,
}

// How a material's pixels meet what is already drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Surface {
    pub layer: Layer,
    pub depth_write: bool,
    pub two_sided: bool,
}

impl Surface {
    pub fn blends(self) -> bool {
        self.layer != Layer::Solid
    }
}

pub struct Material {
    pub name: String,
    pub surface: Surface,
    // Pixels with less alpha than this are dropped. Zero keeps them all.
    pub cutoff: f32,
    pub params: Vec<(String, [f32; 4])>,
    // Sampler name to texture name.
    pub textures: Vec<(String, String)>,
    pub programs: Option<(Program, Program)>,
}

pub struct Model {
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
}

impl Model {
    // A mesh names its material without the stray leading byte the file keeps before the name.
    pub fn material(&self, name: &str) -> Option<&Material> {
        self.materials
            .iter()
            .find(|m| m.name == name)
            .or_else(|| self.materials.iter().find(|m| m.name.ends_with(name)))
    }
}

struct Stream {
    offset: usize,
    kind: u32,
    components: usize,
    usage: u16,
}

struct Streams {
    elements: usize,
    stride: usize,
    list: Vec<Stream>,
    data: usize,
}

fn streams(b: Bytes, c: &Chunk) -> Option<Streams> {
    let p = c.payload();
    let count = (b.u32be(p)? as usize).min(MAX_STREAMS);
    let mut list = Vec::with_capacity(count);
    for i in 0..count {
        let d = p + 16 + i * 16;
        list.push(Stream {
            offset: b.u32be(d)? as usize,
            kind: b.u32be(d + 4)?,
            components: b.u32be(d + 8)? as usize,
            usage: b.u16be(d + 12)?,
        });
    }
    Some(Streams {
        elements: b.u32be(p + 4)? as usize,
        stride: b.u32be(p + 8)? as usize,
        list,
        data: p + 16 + count * 16,
    })
}

fn semantic(usage: u16) -> Option<Semantic> {
    let (usage, index) = match usage {
        0 => (shader::POSITION, 0),
        2 => (shader::NORMAL, 0),
        3 => (shader::COLOR, 0),
        4 => (shader::COLOR, 1),
        8..=11 => (shader::TEXCOORD, (usage - 8) as u8),
        13 => (shader::TEXCOORD, 5),
        _ => return None,
    };
    Some(Semantic { usage, index })
}

const HALF_ONE: u16 = 0x3c00;

fn mesh(b: Bytes, c: &Chunk, comp: ([f32; 3], [f32; 3])) -> Option<Mesh> {
    let mut stms = c.children_named("STMS");
    let (ib, vb) = (streams(b, stms.next()?)?, streams(b, stms.next()?)?);
    if ib.elements > MAX_INDICES || vb.elements > MAX_VERTICES || ib.stride < 2 {
        return None;
    }
    let mut indices = Vec::with_capacity(ib.elements);
    for i in 0..ib.elements {
        let index = b.u16be(ib.data.checked_add(i.checked_mul(ib.stride)?)?)?;
        if usize::from(index) >= vb.elements {
            return None;
        }
        indices.push(index);
    }
    let whole = b.slice(vb.data, vb.elements.checked_mul(vb.stride)?)?;

    let (min, max) = comp;
    let mut scale = [0, 1, 2].map(|i| (max[i] - min[i]) / 2.0);
    let mut offset = [0, 1, 2].map(|i| f32::midpoint(min[i], max[i]));
    let mut attributes = Vec::new();
    let mut plan = Vec::new();
    let mut stride = 0;
    for s in &vb.list {
        let Some(semantic) = semantic(s.usage) else {
            continue;
        };
        let position = semantic.usage == shader::POSITION;
        let packing = match (s.kind, s.components) {
            (4, 1 | 2) if !position => Packing::Snorm16x2,
            (4, 3 | 4) => Packing::Snorm16x4,
            (3, 4) => Packing::Unorm8x4,
            (2, 1 | 2) if !position => Packing::Half2,
            (2, 3 | 4) => Packing::Half4,
            _ => continue,
        };
        if position && s.kind == 2 {
            // Positions stored as plain floats aren't packed into the box.
            scale = [1.0; 3];
            offset = [0.0; 3];
        }
        let wide = if s.kind == 3 { 1 } else { 2 };
        if s.offset + s.components * wide > vb.stride {
            return None;
        }
        attributes.push(Attribute {
            semantic,
            packing,
            offset: stride,
        });
        plan.push((s.offset, s.kind, s.components, position, packing));
        stride += packing.size();
    }
    if !attributes
        .iter()
        .any(|a| a.semantic.usage == shader::POSITION)
    {
        return None;
    }

    let mut vertices = Vec::with_capacity(vb.elements * stride);
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for v in whole.chunks_exact(vb.stride) {
        for &(at, kind, components, position, packing) in &plan {
            if kind == 3 {
                vertices.extend_from_slice(&v[at..at + 4]);
                continue;
            }
            let slots = packing.size() / 2;
            for k in 0..slots {
                // The fourth position component is always one; some files leave it unset.
                let one: u16 = if kind == 2 { HALF_ONE } else { 0x7fff };
                let value = if k < components && !(position && k == 3) {
                    u16::from_be_bytes([v[at + k * 2], v[at + k * 2 + 1]])
                } else if k == 3 {
                    one
                } else {
                    0
                };
                vertices.extend_from_slice(&value.to_le_bytes());
                if position && k < 3 {
                    let p = if kind == 2 {
                        super::sheet::half(value)
                    } else {
                        f32::from(value as i16) / 32767.0
                    } * scale[k]
                        + offset[k];
                    if p.is_finite() {
                        bounds[0][k] = bounds[0][k].min(p);
                        bounds[1][k] = bounds[1][k].max(p);
                    }
                }
            }
        }
    }
    let name = c.child("STR").and_then(|s| b.text(s.payload(), 128));
    Some(Mesh {
        material: name.unwrap_or_default(),
        indices,
        vertices,
        stride,
        attributes,
        scale,
        offset,
        bounds,
    })
}

fn bounds(b: Bytes, c: &Chunk) -> Option<([f32; 3], [f32; 3])> {
    let p = c.payload();
    let f = |i: usize| b.f32be(p + i * 4).filter(|v| v.is_finite());
    Some(([f(0)?, f(1)?, f(2)?], [f(3)?, f(4)?, f(5)?]))
}

// The name before "_NNN.vpo", the vertex program's file name.
fn material_name(b: Bytes, s: &Section) -> Option<String> {
    let bytes = b.slice(s.off, s.size.min(b.len().saturating_sub(s.off)))?;
    let at = bytes.windows(4).position(|w| w == b".vpo")?;
    let digits = bytes.get(at.checked_sub(4)?..at)?;
    if digits[0] != b'_' || !digits[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let end = at - 4;
    let printable = |c: &u8| (0x20..0x7f).contains(c);
    let start = bytes[..end]
        .iter()
        .rposition(|c| !printable(c))
        .map_or(0, |i| i + 1);
    Some(bytes[start..end].iter().map(|&c| char::from(c)).collect())
}

// Settings from the PRAM chunk (big-endian header, little-endian records): a count at +0x18,
// then record offsets and name offsets from +0x30, both counted from +0x10. A record holds its
// component count at +2 and four floats at +0x10.
fn pram(b: Bytes, s: &Section) -> Option<usize> {
    let end = s.off.saturating_add(s.size).min(b.len());
    (s.off..end.saturating_sub(4))
        .step_by(4)
        .find(|&o| b.u32be(o) == Some(0x5052_414d))
        .map(|o| o + 0x10)
}

// The PRAM chunk opens with two bytes of flags and the alpha cut-off. In the first byte, bit 0
// blends, bit 1 cuts by alpha and bit 4 writes depth; bit 3 is clear only on blended parts that
// lie on others. Bit 2 of the second byte draws both sides.
fn surface(b: Bytes, s: &Section) -> (Surface, f32) {
    let read = || {
        let base = pram(b, s)?;
        let (state, sides, cutoff) = (b.u8(base)?, b.u8(base + 1)?, b.f32(base + 4)?);
        let layer = match (state & 1 != 0, state & 8 != 0) {
            (false, _) => Layer::Solid,
            (true, true) => Layer::Blended,
            (true, false) => Layer::Decal,
        };
        let surface = Surface {
            layer,
            depth_write: state & 0x10 != 0,
            two_sided: sides & 4 != 0,
        };
        let cut = state & 2 != 0 && cutoff.is_finite();
        Some((surface, if cut { cutoff.clamp(0.0, 1.0) } else { 0.0 }))
    };
    let solid = Surface {
        depth_write: true,
        ..Surface::default()
    };
    read().unwrap_or((solid, 0.0))
}

fn params(b: Bytes, s: &Section) -> Vec<(String, [f32; 4])> {
    let end = s.off.saturating_add(s.size).min(b.len());
    let mut out = Vec::new();
    let Some(base) = pram(b, s) else {
        return out;
    };
    let count = b.u32(base + 8).unwrap_or(0) as usize;
    if count == 0 || count > MAX_PARAMS {
        return out;
    }
    let (records, names) = (base + 0x20, base + 0x20 + count * 4);
    for i in 0..count {
        let read = || {
            let r = base.checked_add(b.u32(records + i * 4)? as usize)?;
            let n = base.checked_add(b.u32(names + i * 4)? as usize)?;
            if r + 32 > end || n >= end {
                return None;
            }
            let name = b.text(n, 64).filter(|n| !n.is_empty())?;
            if !(1..=4).contains(&b.u16(r + 2)?) {
                return None;
            }
            let v = [0, 1, 2, 3].map(|k| b.f32(r + 0x10 + k * 4).unwrap_or(0.0));
            v.iter().all(|x| x.is_finite()).then_some((name, v))
        };
        out.extend(read());
    }
    out
}

// Texture slots sit at the end of the section as records that start 02 01 and then their size
// less 0x20 (0x50 or 0x60), with a texture name at +0x20, followed by one sampler name per record
// in the same order. The larger records put an underscore before the name.
fn textures(b: Bytes, s: &Section) -> Vec<(String, String)> {
    let end = s.off.saturating_add(s.size).min(b.len());
    let record = |o: usize| match b.slice(o, 3)? {
        [2, 1, kind @ (0x50 | 0x60)] if b.u32be(o + 0x10) == Some(0x0101_f801) => {
            Some(usize::from(*kind) + 0x20)
        }
        _ => None,
    };
    let mut names = Vec::new();
    let mut after = s.off;
    let mut o = s.off;
    while o + 0x70 <= end {
        match record(o).filter(|size| o + size <= end) {
            Some(size) => {
                let name = b.text(o + 0x20, 64).unwrap_or_default();
                let name = name.strip_prefix('_').unwrap_or(&name);
                names.push(name.trim_end_matches(".dds").to_owned());
                o += size;
                after = o;
            }
            None => o += 1,
        }
    }
    let mut out = Vec::new();
    for texture in names {
        let Some(sampler) = b.text(after, 64).filter(|n| !n.is_empty() && after < end) else {
            break;
        };
        after += sampler.len() + 1;
        out.push((sampler, texture));
    }
    out
}

pub fn parse(res: &Resource<'_>) -> Model {
    let b = res.bytes;
    let mut meshes = Vec::new();
    for wrb in res.root.all("wrb") {
        let Some(top) = chunk(b, wrb.off + wrb.hdr) else {
            continue;
        };
        let mut parts = Vec::new();
        top.find("MDL", &mut parts);
        for part in parts {
            let comp = part
                .child("AABB")
                .and_then(|a| a.child("COMP"))
                .and_then(|c| bounds(b, c))
                .unwrap_or(([-1.0; 3], [1.0; 3]));
            meshes.extend(part.children_named("MESH").filter_map(|m| mesh(b, m, comp)));
        }
    }
    let materials = res
        .root
        .all("shd")
        .into_iter()
        .map(|s| Material {
            name: material_name(b, s).unwrap_or_default(),
            surface: surface(b, s).0,
            cutoff: surface(b, s).1,
            params: params(b, s),
            textures: textures(b, s),
            programs: shader::find(b, s.off, s.off.saturating_add(s.size)),
        })
        .collect();
    Model { meshes, materials }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shd(state: u8, sides: u8, cutoff: f32) -> (Vec<u8>, Section) {
        let mut bytes = vec![0u8; 0x30];
        bytes.extend_from_slice(b"PRAM");
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&[state, sides, 0xff, 0]);
        bytes.extend_from_slice(&cutoff.to_le_bytes());
        let section = Section {
            kind: "shd".to_owned(),
            off: 0,
            hdr: 0x30,
            size: bytes.len(),
            children: Vec::new(),
        };
        (bytes, section)
    }

    #[test]
    fn leaves_are_cut_out_and_drawn_from_both_sides() {
        let (bytes, section) = shd(0x12, 0x0c, 0.6);
        let (surface, cutoff) = surface(Bytes(&bytes), &section);
        assert!(surface.two_sided && surface.depth_write);
        assert_eq!(surface.layer, Layer::Solid);
        assert!((cutoff - 0.6).abs() < 1e-6);
    }

    #[test]
    fn shadows_blend_last_and_leave_depth_alone() {
        let (bytes, section) = shd(0x01, 0x0c, 0.0);
        let (surface, cutoff) = surface(Bytes(&bytes), &section);
        assert_eq!(surface.layer, Layer::Decal);
        assert!(!surface.depth_write);
        assert!(cutoff.abs() < 1e-6);
        // A ground layer blends too, but is not a decal.
        let (bytes, section) = shd(0x09, 0x08, 0.0);
        assert_eq!(surface_of(&bytes, &section).layer, Layer::Blended);
    }

    fn surface_of(bytes: &[u8], section: &Section) -> Surface {
        surface(Bytes(bytes), section).0
    }

    #[test]
    fn a_material_without_settings_is_solid() {
        let (mut bytes, section) = shd(0x01, 0, f32::NAN);
        let solid = Surface {
            depth_write: true,
            ..Surface::default()
        };
        // A cut-off that is not a number is ignored.
        bytes[0x40] = 0x12;
        assert!(surface(Bytes(&bytes), &section).1.abs() < 1e-6);
        bytes[0x30..0x34].copy_from_slice(b"NOPE");
        assert_eq!(surface_of(&bytes, &section), solid);
    }

    fn slot(kind: u8, name: &str) -> Vec<u8> {
        let mut r = vec![0u8; usize::from(kind) + 0x20];
        r[..3].copy_from_slice(&[2, 1, kind]);
        r[0x10..0x14].copy_from_slice(&0x0101_f801u32.to_be_bytes());
        r[0x20..0x20 + name.len()].copy_from_slice(name.as_bytes());
        r
    }

    #[test]
    fn texture_slots_of_both_sizes_pair_with_their_samplers() {
        let mut bytes = vec![0u8; 0x10];
        bytes.extend(slot(0x50, "DrawEnv00Texture_0"));
        bytes.extend(slot(0x60, "_s0f_c0_rock1_ch.dds"));
        bytes.extend(b"reflectMap\0_sampler_00\0");
        bytes.resize(bytes.len() + 0x10, 0);
        let section = Section {
            kind: "shd".to_owned(),
            off: 0,
            hdr: 0,
            size: bytes.len(),
            children: Vec::new(),
        };
        assert_eq!(
            textures(Bytes(&bytes), &section),
            vec![
                ("reflectMap".to_owned(), "DrawEnv00Texture_0".to_owned()),
                ("_sampler_00".to_owned(), "s0f_c0_rock1_ch".to_owned()),
            ]
        );
    }
}

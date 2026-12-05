// A zone's layout file (MapLayoutResourceData): a resource table, then a graph of nodes.
//
// InstanceObjects place BGParts and BGChip nodes, directly or through the nested items of a
// UnitTree. A BG node's ninth word names its model's row in the resource table. Attribute nodes
// are collision: word 9 names a collision shape's row ("phb"). The
// ResourceReferenceObject lists the layout's texture names in the order of the table's texture
// rows.

use super::Bytes;
use glam::{Mat4, Vec3};
use std::collections::HashMap;

const INSTANCE: &str = "RefObjects/InstanceObject";
const UNIT_TREE: &str = "RefObjects/UnitTree/UnitTreeObject";
const BG_PARTS: &str = "BaseObjects/BG/BGPartsBaseObject";
const BG_CHIP: &str = "BaseObjects/BG/BGChipBaseObject";
const RESOURCE_REF: &str = "BaseObjects/BG/ResourceReferenceObject";
const LAY_SETTINGS: &str = "MiscObjects/LaySettings/LaySettingsObject";
const TIMELINE: &str = "BaseObjects/TimeLine/TimeLineBaseObject";
const ENV_MAP: &str = "BaseObjects/EnvironmentMapDrawEnv/EnvironmentMapDrawEnvObject";
const ATTRIBUTE: &str = "BaseObjects/Attribute/AttributeBaseObject";

const MAX_ROWS: usize = 65_536;
const MAX_PLACEMENTS: usize = 400_000;
const MAX_TREE_DEPTH: usize = 16;
const MAX_NAMES: usize = 4096;

pub struct Placement {
    // The model's resource id.
    pub model: u32,
    pub matrix: Mat4,
}

pub struct Shape {
    // The shape file's resource id.
    pub file: u32,
    pub matrix: Mat4,
    // The attribute node's own name, such as "s0f0_a_ground_h", and its kind (1, 2 or 16).
    pub name: String,
    pub kind: u32,
    // Part of something a timeline switches on and off, such as a door.
    pub switched: bool,
}

pub struct Layout<'a> {
    b: Bytes<'a>,
    base: usize,
    models: HashMap<String, u32>,
    shapes: HashMap<String, u32>,
    texture_rows: Vec<u32>,
    // A texture row's own name to its resource id.
    row_names: HashMap<String, u32>,
    // Node offset to its class name.
    nodes: Vec<(u32, Option<String>)>,
    class: HashMap<u32, usize>,
    origin: Vec3,
}

impl<'a> Layout<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Layout<'a>, String> {
        Self::read(Bytes(data)).ok_or_else(|| "not a zone layout file".to_owned())
    }

    fn read(b: Bytes<'a>) -> Option<Layout<'a>> {
        if b.text(0, 32)? != "MapLayoutResourceData" {
            return None;
        }
        let header = b.u32(0x20)? as usize;
        let rows = (b.u32(0x24)? as usize).min(MAX_ROWS);
        let mut models = HashMap::new();
        let mut shapes = HashMap::new();
        let mut texture_rows = Vec::new();
        let mut row_names = HashMap::new();
        for i in 0..rows {
            let row = 0x40 + i * 0x20;
            let name = b.text(row, 16)?;
            let kind: String = b
                .slice(row + 16, 4)?
                .iter()
                .rev()
                .filter(|&&c| c != 0)
                .map(|&c| char::from(c))
                .collect();
            let id = b.u32(row + 20)?;
            match kind.as_str() {
                "trb" => {
                    models.insert(name, id);
                }
                "phb" => {
                    shapes.insert(name, id);
                }
                "txb" => {
                    texture_rows.push(id);
                    row_names.insert(name, id);
                }
                _ => {}
            }
        }
        let base = header.checked_add(0x30)?;
        let mut lay = Layout {
            b,
            base,
            models,
            shapes,
            texture_rows,
            row_names,
            nodes: Vec::new(),
            class: HashMap::new(),
            origin: Vec3::ZERO,
        };
        let count = usize::from(b.u16(base + 10)?);
        let pointers: Vec<u32> = (1..count)
            .map(|i| b.u32(base + 0x18 + i * 4))
            .collect::<Option<_>>()?;
        let names: HashMap<u32, String> = pointers
            .iter()
            .filter_map(|&p| Some((p, lay.text(lay.word(p, 2)?)?)))
            .collect();
        for &p in &pointers {
            let class = lay.word(p, 1).and_then(|c| names.get(&c).cloned());
            if class.as_deref() == Some(LAY_SETTINGS) {
                if let Some(origin) = lay.vec3(p.checked_add(0x40)?) {
                    lay.origin = origin;
                }
            }
            lay.class.insert(p, lay.nodes.len());
            lay.nodes.push((p, class));
        }
        Some(lay)
    }

    fn at(&self, ptr: u32) -> Option<usize> {
        self.base.checked_add(ptr as usize)
    }

    fn word(&self, ptr: u32, index: usize) -> Option<u32> {
        self.b.u32(self.at(ptr)?.checked_add(index * 4)?)
    }

    fn vec3(&self, ptr: u32) -> Option<Vec3> {
        let at = self.at(ptr)?;
        let v = Vec3::new(self.b.f32(at)?, self.b.f32(at + 4)?, self.b.f32(at + 8)?);
        v.is_finite().then_some(v)
    }

    fn text(&self, ptr: u32) -> Option<String> {
        self.b.text(self.at(ptr)?, 256)
    }

    fn class_of(&self, ptr: u32) -> Option<&str> {
        self.nodes[*self.class.get(&ptr)?].1.as_deref()
    }

    // Texture name to its resource id, with any numbered "_N" ending dropped from the name.
    pub fn textures(&self) -> HashMap<String, u32> {
        let mut out = HashMap::new();
        for (name, id) in self.texture_names() {
            let end = name.trim_end_matches(|c: char| c.is_ascii_digit());
            let short = match end.strip_suffix('_') {
                Some(stem) if end.len() < name.len() => stem,
                _ => name.as_str(),
            };
            out.entry(short.to_owned()).or_insert(id);
        }
        out
    }

    // Every texture name as the layout spells it, with its resource id.
    pub fn texture_names(&self) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for (p, class) in &self.nodes {
            if class.as_deref() != Some(RESOURCE_REF) {
                continue;
            }
            // Pairs from the fifth word on: layout paths first, then (name, .dds path).
            let mut names: Vec<String> = Vec::new();
            for i in (4..MAX_NAMES).step_by(2) {
                let text = |k| {
                    self.word(*p, k)
                        .filter(|&w| w != 0)
                        .and_then(|w| self.text(w))
                };
                let (first, second) = (text(i), text(i + 1));
                match (first, second) {
                    (Some(name), Some(path)) if has_extension(&path, "dds") => names.push(name),
                    (Some(path), _)
                        if names.is_empty()
                            && (path.ends_with('/') || has_extension(&path, "dst")) => {}
                    _ => break,
                }
            }
            out.extend(names.into_iter().zip(self.texture_rows.iter().copied()));
        }
        out
    }

    // The cube texture an environment map node names. Words 5 and 6 of the node are a list of
    // (slot name, texture row name) pairs and its length; the row is found by its own name.
    pub fn env_map(&self, name: &str) -> Option<u32> {
        let (p, _) = self.nodes.iter().find(|(p, class)| {
            class.as_deref() == Some(ENV_MAP)
                && self.word(*p, 2).and_then(|w| self.text(w)).as_deref() == Some(name)
        })?;
        let (list, count) = (self.word(*p, 5)?, self.word(*p, 6)?);
        (0..count.min(16) as usize).find_map(|i| {
            let row = self.text(self.word(list, 2 * i + 1)?)?;
            self.row_names.get(&row).copied()
        })
    }

    // The file a timeline node holds, found by the node's name.
    pub fn timeline(&self, name: &str) -> Option<&'a [u8]> {
        self.nodes.iter().find_map(|(p, class)| {
            if class.as_deref() != Some(TIMELINE) || self.text(self.word(*p, 2)?)? != name {
                return None;
            }
            let at = self.at(self.word(*p, 5)?)?;
            self.b.slice(at, self.word(*p, 6)? as usize)
        })
    }

    fn bg_model(&self, node: u32) -> Option<u32> {
        let class = self.class_of(node)?;
        if class != BG_PARTS && class != BG_CHIP {
            return None;
        }
        let name = self.text(self.word(node, 8)?)?;
        self.models.get(&name).copied()
    }

    // Position, rotation and scale as one matrix. Rotation is in radians, about X, then Y, then Z.
    fn transform(&self, pos: u32, rot: u32, scale: u32) -> Option<Mat4> {
        let (p, r, s) = (self.vec3(pos)?, self.vec3(rot)?, self.vec3(scale)?);
        Some(
            Mat4::from_translation(p)
                * Mat4::from_rotation_z(r.z)
                * Mat4::from_rotation_y(r.y)
                * Mat4::from_rotation_x(r.x)
                * Mat4::from_scale(s),
        )
    }

    // Every place a model stands.
    pub fn placements(&self) -> Vec<Placement> {
        let mut out = Vec::new();
        self.visit(&mut |node, matrix, _| {
            if let Some(model) = self.bg_model(node) {
                out.push(Placement { model, matrix });
            }
        });
        out
    }

    // Every collision shape the layout places.
    pub fn shapes(&self) -> Vec<Shape> {
        let mut out = Vec::new();
        self.visit(&mut |node, matrix, switched| {
            if self.class_of(node) != Some(ATTRIBUTE) {
                return;
            }
            let found = (|| {
                let key = self.text(self.word(node, 9)?)?;
                Some(Shape {
                    file: *self.shapes.get(&key)?,
                    matrix,
                    name: self.text(self.word(node, 2)?)?,
                    kind: self.word(node, 10)?,
                    switched,
                })
            })();
            out.extend(found);
        });
        out
    }

    // Calls `f` with every node an InstanceObject places, directly or through the items of a
    // UnitTree, where it stands in the world, and whether its tree switches its collision.
    fn visit(&self, f: &mut dyn FnMut(u32, Mat4, bool)) {
        let origin = Mat4::from_translation(self.origin);
        let mut left = MAX_PLACEMENTS;
        let mut switched: HashMap<u32, bool> = HashMap::new();
        for (p, class) in &self.nodes {
            if class.as_deref() != Some(INSTANCE) || left == 0 {
                continue;
            }
            let placed = (|| {
                let own =
                    self.transform(p.checked_add(0x20)?, self.word(*p, 11)?, self.word(*p, 12)?)?;
                Some((origin * own, self.word(*p, 15)?))
            })();
            let Some((matrix, target)) = placed else {
                continue;
            };
            if self.class_of(target) == Some(UNIT_TREE) {
                let on_off = *switched
                    .entry(target)
                    .or_insert_with(|| self.switches_collision(target));
                self.tree(target, matrix, &mut left, &mut |node, m| f(node, m, on_off));
            } else {
                left -= 1;
                f(target, matrix, false);
            }
        }
    }

    fn tree(&self, tree: u32, matrix: Mat4, left: &mut usize, f: &mut dyn FnMut(u32, Mat4)) {
        let items = (self.word(tree, 12), self.word(tree, 13));
        let groups = (self.word(tree, 9), self.word(tree, 10));
        if let (Some(at), Some(count)) = items {
            self.items(at, count, matrix, left, f);
        }
        if let (Some(at), Some(count)) = groups {
            self.groups(at, count, matrix, 0, left, f);
        }
    }

    // A tree holding a timeline with a LayCollisionOnOffClip turns its collision on and off: a
    // door, or a wall that comes and goes. navgen's tools/dump_collision.py looks for the same
    // clip; trees that only move their collision (lifts, swinging gates) are not found here.
    fn switches_collision(&self, tree: u32) -> bool {
        const CLIP: &[u8] = b"LayCollisionOnOffClip";
        let mut nodes = Vec::new();
        let mut left = MAX_PLACEMENTS;
        self.tree(tree, Mat4::IDENTITY, &mut left, &mut |node, _| {
            nodes.push(node);
        });
        nodes.into_iter().any(|node| {
            if self.class_of(node) != Some(TIMELINE) {
                return false;
            }
            let schedule = (|| {
                let at = self.at(self.word(node, 5)?)?;
                self.b.slice(at, self.word(node, 6)? as usize)
            })();
            schedule.is_some_and(|s| s.windows(CLIP.len()).any(|w| w == CLIP))
        })
    }

    // Items and groups are 0x30-byte records that start with a position and carry their rotation
    // and scale in words 3 and 4.
    fn record(&self, at: u32, parent: Mat4) -> Option<Mat4> {
        Some(parent * self.transform(at, self.word(at, 3)?, self.word(at, 4)?)?)
    }

    fn items(
        &self,
        at: u32,
        count: u32,
        parent: Mat4,
        left: &mut usize,
        f: &mut dyn FnMut(u32, Mat4),
    ) {
        for i in 0..count {
            if *left == 0 {
                return;
            }
            let Some(item) = i.checked_mul(0x30).and_then(|o| at.checked_add(o)) else {
                return;
            };
            let Some(matrix) = self.record(item, parent) else {
                return;
            };
            if let Some(node) = self.word(item, 6) {
                *left -= 1;
                f(node, matrix);
            }
        }
    }

    fn groups(
        &self,
        at: u32,
        count: u32,
        parent: Mat4,
        depth: usize,
        left: &mut usize,
        f: &mut dyn FnMut(u32, Mat4),
    ) {
        if depth > MAX_TREE_DEPTH {
            return;
        }
        for k in 0..count {
            if *left == 0 {
                return;
            }
            let Some(group) = k.checked_mul(0x30).and_then(|o| at.checked_add(o)) else {
                return;
            };
            let Some(matrix) = self.record(group, parent) else {
                return;
            };
            if let (Some(items), Some(count)) = (self.word(group, 8), self.word(group, 9)) {
                self.items(items, count, matrix, left, f);
            }
            if let (Some(groups), Some(count)) = (self.word(group, 5), self.word(group, 6)) {
                self.groups(groups, count, matrix, depth + 1, left, f);
            }
        }
    }
}

fn has_extension(path: &str, ext: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_files_are_refused() {
        assert!(Layout::parse(b"MapLayoutResourceDat").is_err());
        assert!(Layout::parse(b"MapLayoutResourceData\0").is_err());
    }
}

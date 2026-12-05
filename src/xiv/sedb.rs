// The game's resource containers.
//
// A PWIB file (big-endian header: 'PWIB', size, offset of the first section, offset of the bulk
// data) wraps SEDB sections. A section header is little-endian: 'SEDB', a four-byte type, the
// header length at +0x0e and the section size at +0x10. A 'RES ' section is a directory of
// entries { index, offset, size, kind } from +0x40, with offsets counted from the end of that
// table.
//
// Model data sits in a 'wrb' section as a tree of big-endian chunks: tag, 0, size, aligned size,
// and for a container a child count with the children from +0x20.

use super::Bytes;

const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 8;
const MAX_CHUNKS: usize = 100_000;

pub struct Section {
    pub kind: String,
    pub off: usize,
    pub hdr: usize,
    pub size: usize,
    pub children: Vec<Section>,
}

pub struct Resource<'a> {
    pub bytes: Bytes<'a>,
    pub data_start: usize,
    pub root: Section,
}

pub fn parse(data: &[u8]) -> Result<Resource<'_>, String> {
    let bytes = Bytes(data);
    let (at, data_start) = match bytes.tag(0).as_deref() {
        Some("PWIB") => (
            bytes.u32be(8).unwrap_or(0) as usize,
            bytes.u32be(12).unwrap_or(0) as usize,
        ),
        Some("SEDB") => (0, 0),
        _ => return Err("not a resource file".into()),
    };
    let root = section(bytes, at, 0).ok_or("the resource file has no sections")?;
    Ok(Resource {
        bytes,
        data_start,
        root,
    })
}

fn section(b: Bytes, off: usize, depth: usize) -> Option<Section> {
    if b.tag(off)? != "SEDB" || depth > MAX_DEPTH {
        return None;
    }
    let mut s = Section {
        kind: b.tag(off + 4)?,
        off,
        hdr: usize::from(b.u16(off + 0x0e)?),
        size: b.u32(off + 0x10)? as usize,
        children: Vec::new(),
    };
    if s.kind != "RES" {
        return Some(s);
    }
    let count = b.u32(off + 0x30)? as usize;
    let table = off + 0x40;
    let data = table.checked_add(count.checked_mul(16)?)?;
    if count > MAX_ENTRIES || data > b.len() {
        return Some(s);
    }
    for i in 0..count {
        let entry = table + i * 16;
        let at = data.checked_add(b.u32(entry + 4)? as usize)?;
        let size = b.u32(entry + 8)? as usize;
        let typed = b.u32(entry + 12)? != 0;
        let child = typed.then(|| section(b, at, depth + 1)).flatten();
        s.children.push(child.unwrap_or(Section {
            kind: "meta".into(),
            off: at,
            hdr: 0,
            size,
            children: Vec::new(),
        }));
    }
    Some(s)
}

impl Section {
    pub fn find<'s>(&'s self, kind: &str, out: &mut Vec<&'s Section>) {
        if self.kind == kind {
            out.push(self);
        }
        for child in &self.children {
            child.find(kind, out);
        }
    }

    pub fn all(&self, kind: &str) -> Vec<&Section> {
        let mut out = Vec::new();
        self.find(kind, &mut out);
        out
    }
}

pub struct Chunk {
    pub name: String,
    pub off: usize,
    pub children: Vec<Chunk>,
}

impl Chunk {
    // Where a leaf chunk's own data starts.
    pub fn payload(&self) -> usize {
        self.off + 0x10
    }

    pub fn child(&self, name: &str) -> Option<&Chunk> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Chunk> {
        self.children.iter().filter(move |c| c.name == name)
    }

    pub fn find<'s>(&'s self, name: &str, out: &mut Vec<&'s Chunk>) {
        if self.name == name {
            out.push(self);
        }
        for child in &self.children {
            child.find(name, out);
        }
    }
}

fn is_chunk(b: Bytes, off: usize) -> bool {
    let Some(tag) = b.slice(off, 4) else {
        return false;
    };
    let ok =
        |c: u8| c == 0 || c == b' ' || c == b'_' || c.is_ascii_digit() || c.is_ascii_uppercase();
    tag[0] != 0 && tag.iter().all(|&c| ok(c)) && b.u32be(off + 4) == Some(0)
}

pub fn chunk(b: Bytes, off: usize) -> Option<Chunk> {
    let mut budget = MAX_CHUNKS;
    chunk_at(b, off, 0, &mut budget).map(|(c, _)| c)
}

// The chunk and how far to step to the one after it.
fn chunk_at(b: Bytes, off: usize, depth: usize, budget: &mut usize) -> Option<(Chunk, usize)> {
    *budget = budget.checked_sub(1)?;
    let size = b.u32be(off + 8)? as usize;
    let aligned = b.u32be(off + 12)? as usize;
    let mut c = Chunk {
        name: b.tag(off)?,
        off,
        children: Vec::new(),
    };
    let count = if size > 0x20 { b.u32be(off + 16)? } else { 0 };
    if count > 0 && count < 100_000 && depth < MAX_DEPTH && is_chunk(b, off + 0x20) {
        let end = off.checked_add(size)?;
        let mut at = off + 0x20;
        while at + 8 < end && is_chunk(b, at) {
            let (child, step) = chunk_at(b, at, depth + 1, budget)?;
            if step == 0 {
                break;
            }
            c.children.push(child);
            at = at.checked_add(step)?;
        }
    }
    let step = if aligned == 0 { size } else { aligned };
    Some((c, step.checked_add(15)? & !15))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sedb(kind: [u8; 4], size: u32) -> Vec<u8> {
        let mut s = vec![0u8; 0x30];
        s[..4].copy_from_slice(b"SEDB");
        s[4..8].copy_from_slice(&kind);
        s[0x0e..0x10].copy_from_slice(&0x30u16.to_le_bytes());
        s[0x10..0x14].copy_from_slice(&size.to_le_bytes());
        s
    }

    #[test]
    fn a_directory_lists_its_sections() {
        let child = sedb(*b"txb\0", 0x30);
        let mut file = sedb(*b"RES ", 0);
        file.extend_from_slice(&1u32.to_le_bytes());
        file.extend_from_slice(&[0; 12]);
        for v in [0u32, 0, child.len() as u32, 2] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        file.extend_from_slice(&child);
        let res = parse(&file).unwrap();
        assert_eq!(res.root.kind, "RES");
        assert_eq!(res.root.all("txb").len(), 1);
        assert_eq!(res.root.all("txb")[0].off, 0x50);
    }

    #[test]
    fn junk_is_refused_not_trusted() {
        assert!(parse(b"nope").is_err());
        let mut file = sedb(*b"RES ", 0);
        file.extend_from_slice(&u32::MAX.to_le_bytes());
        file.extend_from_slice(&[0; 12]);
        assert!(parse(&file).unwrap().root.children.is_empty());
    }

    #[test]
    fn chunks_nest() {
        let mut leaf = Vec::new();
        leaf.extend_from_slice(b"NAME");
        for v in [0u32, 0x20, 0x20] {
            leaf.extend_from_slice(&v.to_be_bytes());
        }
        leaf.extend_from_slice(&[b'a', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut top = Vec::new();
        top.extend_from_slice(b"MDL ");
        for v in [0u32, 0x40, 0x40, 1, 0, 0, 0] {
            top.extend_from_slice(&v.to_be_bytes());
        }
        top.extend_from_slice(&leaf);
        let c = chunk(Bytes(&top), 0).unwrap();
        assert_eq!(c.name, "MDL");
        assert_eq!(c.child("NAME").map(Chunk::payload), Some(0x30));
    }
}

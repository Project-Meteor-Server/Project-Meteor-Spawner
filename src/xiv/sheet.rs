// The game's data sheets: tables the client reads, declared by small XML documents.
//
// Resource 0x01030000 is the master list, `<sheet name="…" infofile="<decimal id>"/>` for every
// sheet. Each definition document is XML, either as is (after a byte-order mark) or scrambled:
// then it ends in 0xF1, and the client (ffxivgame.exe 0xd41010) swaps bytes (0, n-1), (2, n-3), …
// and XORs the 16-bit words at offsets 0 and 2 (mod 4) with two keys made from the length.
// A `<sheet>` lists its column types (`<type><param>s32</param>…`), the logical index of each
// column (`<index>`), and `<file begin count offset enable>DATA</file>` blocks. The offset file
// holds one u32 per row: where that row ends in DATA. A row is its columns back to back.
// Written up in ffxiv-pc client/docs/client-sheets.md.

use super::{resource_path, Bytes};
use std::collections::HashMap;
use std::path::Path;

const MASTER: u32 = 0x0103_0000;
const MAX_DOC_BYTES: u64 = 8 << 20;
const MAX_DATA_BYTES: u64 = 64 << 20;
const MAX_COLUMNS: usize = 256;
const MAX_BLOCKS: usize = 256;
const MAX_ROWS: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f32),
    Text(Vec<u8>),
}

impl Value {
    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(*v),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
struct Block {
    begin: u32,
    count: u32,
    offset: u32,
    data: u32,
}

#[derive(Debug, PartialEq)]
struct Definition {
    types: Vec<String>,
    index: Vec<usize>,
    blocks: Vec<Block>,
}

fn read(game: &Path, id: u32, max: u64) -> Option<Vec<u8>> {
    let path = resource_path(game, id);
    if std::fs::metadata(&path).ok()?.len() > max {
        return None;
    }
    std::fs::read(path).ok()
}

// The client's ShuffleString decode.
fn descramble(data: &[u8]) -> Option<Vec<u8>> {
    let (&last, body) = data.split_last()?;
    if last != 0xf1 || body.is_empty() {
        return None;
    }
    let n = body.len();
    let mut buf = body.to_vec();
    buf.extend([0, 0]);
    let (mut i, mut j) = (0, n - 1);
    while i < j {
        buf.swap(i, j);
        i += 2;
        j = j.saturating_sub(2);
        if j == 0 {
            break;
        }
    }
    let a = ((n * 7) & 0xffff) as u32;
    let b = !((a + 1) >> ((a / 3) & 3)) & 0xffff;
    for (start, key) in [(0, a), (2, b)] {
        for p in (start..n).step_by(4) {
            buf[p] ^= key as u8;
            buf[p + 1] ^= (key >> 8) as u8;
        }
    }
    if n % 2 == 1 {
        buf[n - 1] ^= b as u8;
    }
    buf.truncate(n);
    Some(buf)
}

fn document(data: &[u8]) -> Option<String> {
    const BOM: &[u8] = b"\xef\xbb\xbf";
    let plain = if data.starts_with(BOM) {
        data.to_vec()
    } else {
        descramble(data)?
    };
    let text = String::from_utf8(plain.strip_prefix(BOM)?.to_vec()).ok()?;
    text.starts_with("<?xml").then_some(text)
}

// The value of `name="…"` inside one tag.
fn attribute<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let rest = &tag[at..];
    Some(&rest[..rest.find('"')?])
}

// Each element named `name` in `text`: its opening tag and its contents.
fn elements<'t>(text: &'t str, name: &str) -> Vec<(&'t str, &'t str)> {
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(&open) {
        let after = &rest[at + open.len()..];
        if !after.starts_with([' ', '>', '/']) {
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else { break };
        let tag = &after[..end];
        if tag.ends_with('/') {
            out.push((tag, ""));
            rest = &after[end + 1..];
            continue;
        }
        let body = &after[end + 1..];
        let Some(stop) = body.find(&close) else { break };
        out.push((tag, &body[..stop]));
        rest = &body[stop + close.len()..];
    }
    out
}

fn params(body: &str) -> Vec<&str> {
    elements(body, "param")
        .into_iter()
        .map(|(_, v)| v.trim())
        .take(MAX_COLUMNS)
        .collect()
}

// The language-neutral sheet called `name` in a definition document.
fn definition(doc: &str, name: &str) -> Option<Definition> {
    let (_, body) = elements(doc, "sheet").into_iter().find(|(tag, _)| {
        attribute(tag, "name") == Some(name) && attribute(tag, "lang").is_none()
    })?;
    let types: Vec<String> = elements(body, "type")
        .first()
        .map(|(_, t)| params(t).into_iter().map(str::to_owned).collect())
        .unwrap_or_default();
    let index = match elements(body, "index").first() {
        Some((_, i)) => params(i)
            .into_iter()
            .map(|p| p.parse().ok())
            .collect::<Option<Vec<usize>>>()?,
        None => (0..types.len()).collect(),
    };
    let blocks = elements(body, "file")
        .into_iter()
        .take(MAX_BLOCKS)
        .map(|(tag, data)| {
            Some(Block {
                begin: attribute(tag, "begin")?.parse().ok()?,
                count: attribute(tag, "count")?.parse().ok()?,
                offset: attribute(tag, "offset")?.parse().ok()?,
                data: data.trim().parse().ok()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (index.len() == types.len()).then_some(Definition {
        types,
        index,
        blocks,
    })
}

fn row(data: &[u8], types: &[String]) -> Option<Vec<Value>> {
    let b = Bytes(data);
    let mut p = 0;
    let mut out = Vec::with_capacity(types.len());
    for t in types {
        let (value, width) = match t.as_str() {
            "bool" | "u8" => (Value::Int(b.u8(p)?.into()), 1),
            "s8" => (Value::Int((b.u8(p)? as i8).into()), 1),
            "s16" => (Value::Int((b.u16(p)? as i16).into()), 2),
            "u16" => (Value::Int(b.u16(p)?.into()), 2),
            "f16" => (Value::Float(half(b.u16(p)?)), 2),
            "s32" => (Value::Int((b.u32(p)? as i32).into()), 4),
            "u32" => (Value::Int(b.u32(p)?.into()), 4),
            "float" => (Value::Float(b.f32(p)?), 4),
            "str" => {
                let len = usize::from(b.u16(p)?);
                let mut text = b.slice(p + 2, len)?.to_vec();
                if text.first() == Some(&0xff) {
                    text = text[1..].iter().map(|c| c ^ 0x73).collect();
                }
                while text.last() == Some(&0) {
                    text.pop();
                }
                (Value::Text(text), 2 + len)
            }
            _ => return None,
        };
        out.push(value);
        p += width;
    }
    (p == data.len()).then_some(out)
}

pub(crate) fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f32::from(bits & 0x3ff);
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

// One language-neutral sheet, by its row ids, each row by logical column.
pub struct Sheet {
    pub rows: HashMap<u32, HashMap<usize, Value>>,
}

impl Sheet {
    pub fn open(game: &Path, name: &str) -> Result<Sheet, String> {
        let missing = || format!("the game's {name} sheet can't be read");
        let master = read(game, MASTER, MAX_DOC_BYTES)
            .and_then(|d| document(&d))
            .ok_or_else(missing)?;
        let doc_id: u32 = elements(&master, "sheet")
            .into_iter()
            .find(|(tag, _)| attribute(tag, "name") == Some(name))
            .and_then(|(tag, _)| attribute(tag, "infofile")?.parse().ok())
            .ok_or_else(missing)?;
        let doc = read(game, doc_id, MAX_DOC_BYTES)
            .and_then(|d| document(&d))
            .ok_or_else(missing)?;
        let def = definition(&doc, name).ok_or_else(missing)?;
        let mut rows = HashMap::new();
        for block in &def.blocks {
            let (Some(data), Some(ends)) = (
                read(game, block.data, MAX_DATA_BYTES),
                read(game, block.offset, MAX_DATA_BYTES),
            ) else {
                continue;
            };
            let ends = Bytes(&ends);
            let mut start = 0usize;
            for i in 0..(block.count as usize).min(ends.len() / 4) {
                let Some(end) = ends.u32(i * 4).map(|e| e as usize) else {
                    break;
                };
                if end > start && rows.len() < MAX_ROWS {
                    let values = data.get(start..end).and_then(|r| row(r, &def.types));
                    if let Some(values) = values {
                        let id = block.begin.saturating_add(i as u32);
                        rows.insert(id, def.index.iter().copied().zip(values).collect());
                    }
                }
                start = start.max(end);
            }
        }
        Ok(Sheet { rows })
    }

    // One whole-number column, by row id.
    pub fn ints(&self, column: usize) -> HashMap<u32, i64> {
        self.rows
            .iter()
            .filter_map(|(&id, r)| Some((id, r.get(&column)?.int()?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scramble(plain: &[u8]) -> Vec<u8> {
        // The steps undone in reverse: the XOR, then the swaps, which are their own inverse.
        let n = plain.len();
        let mut buf = plain.to_vec();
        buf.extend([0, 0]);
        if n % 2 == 1 {
            let a = ((n * 7) & 0xffff) as u32;
            let b = !((a + 1) >> ((a / 3) & 3)) & 0xffff;
            buf[n - 1] ^= b as u8;
        }
        let a = ((n * 7) & 0xffff) as u32;
        let b = !((a + 1) >> ((a / 3) & 3)) & 0xffff;
        for (start, key) in [(0, a), (2, b)] {
            for p in (start..n).step_by(4) {
                buf[p] ^= key as u8;
                buf[p + 1] ^= (key >> 8) as u8;
            }
        }
        buf.truncate(n);
        let (mut i, mut j) = (0, n - 1);
        while i < j {
            buf.swap(i, j);
            i += 2;
            j = j.saturating_sub(2);
            if j == 0 {
                break;
            }
        }
        buf.push(0xf1);
        buf
    }

    const DOC: &str = "\u{feff}<?xml version=\"1.0\"?><ssd><sheet name=\"_layout\" lang=\"en\"><type><param>str</param></type></sheet><sheet name=\"_layout\" mode=\"client\"><type><param>u8</param><param>s32</param></type><index><param>1</param><param>3</param></index><block count=\"1\"><file begin=\"10\" count=\"2\" offset=\"7\" enable=\"8\">9</file></block></sheet></ssd>";

    #[test]
    fn scrambled_documents_read_like_plain_ones() {
        for len in [DOC.len(), DOC.len() - 1] {
            let plain = format!("{}{}", &DOC[..len], " ".repeat(DOC.len() - len));
            let text = document(&scramble(plain.as_bytes())).unwrap();
            assert_eq!(text, plain.trim_start_matches('\u{feff}'));
        }
        assert!(document(b"\x00\x01\xf1").is_none());
    }

    #[test]
    fn the_neutral_sheet_gives_its_columns_and_blocks() {
        let def = definition(document(DOC.as_bytes()).as_deref().unwrap(), "_layout").unwrap();
        assert_eq!(def.types, vec!["u8", "s32"]);
        assert_eq!(def.index, vec![1, 3]);
        assert_eq!(
            def.blocks,
            vec![Block {
                begin: 10,
                count: 2,
                offset: 7,
                data: 9
            }]
        );
    }

    #[test]
    fn rows_decode_every_column_or_none() {
        let types: Vec<String> = ["u8", "s32", "str"].map(String::from).to_vec();
        let mut data = vec![7, 0xfe, 0xff, 0xff, 0xff, 4, 0];
        data.extend([0xff, b'h' ^ 0x73, b'i' ^ 0x73, 0x73]);
        let got = row(&data, &types).unwrap();
        assert_eq!(got[0], Value::Int(7));
        assert_eq!(got[1], Value::Int(-2));
        assert_eq!(got[2], Value::Text(b"hi".to_vec()));
        assert!(row(&data[..data.len() - 1], &types).is_none());
        assert!(row(&[1, 2], &types[..1]).is_none(), "bytes left over");
    }

    #[test]
    fn half_floats() {
        assert!((half(0x3c00) - 1.0).abs() < 1e-6);
        assert!((half(0xc000) + 2.0).abs() < 1e-6);
    }
}

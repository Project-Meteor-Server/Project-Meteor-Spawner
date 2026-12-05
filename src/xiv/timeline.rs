// A layout's timeline (SEDB "scb"): actors, the clips that drive them over the day, and the
// curves those clips read. A run of chunks starts at the u16 at +0x0e; each chunk is
// "@NAME", u16 size in 16-byte units at +6 and u16 count at +0xa.
//
//   @CRES "String"   u16 offsets from +0x20 (the first is also twice their count) to names
//   @CRES "@FCURVE"  entries of a 16-byte "FCurveNNNN.fcr" name, u32 size, then a curve file
//                    at +0x20
//   @CACT            actors from +0x10: u8 size, u8, u8 class name, u8, name[16]
//   @CCPT            u32 per clip kind, its low half naming the kind
//   @CBLK            clips from +0x40: u8 size, u8, u8 kind, u8 actor, then the clip's own data

use super::Bytes;

const MAX_CHUNKS: usize = 4096;
const MAX_STRINGS: usize = 4096;
const MAX_CURVES: usize = 256;

pub struct Clip<'a> {
    pub kind: String,
    pub actor: String,
    // The whole clip, its four-byte head included.
    pub data: &'a [u8],
}

pub struct Timeline<'a> {
    pub clips: Vec<Clip<'a>>,
    // Curve files, in the order clips number them.
    pub curves: Vec<&'a [u8]>,
}

pub fn parse(data: &[u8]) -> Option<Timeline<'_>> {
    let b = Bytes(data);
    let mut strings: Vec<String> = Vec::new();
    let mut actors: Vec<String> = Vec::new();
    let mut kinds: Vec<usize> = Vec::new();
    let mut raw: Vec<(usize, usize, &[u8])> = Vec::new();
    let mut curves = Vec::new();
    let mut p = usize::from(b.u16(0x0e)?);
    for _ in 0..MAX_CHUNKS {
        if b.u8(p) != Some(b'@') {
            break;
        }
        let tag = b.text(p, 6)?;
        let size = usize::from(b.u16(p + 6)?) * 16;
        if tag == "@CBKT" || tag == "@CCNT" {
            p += 0x10;
            continue;
        }
        let Some(chunk) = b.slice(p, size).filter(|_| size > 0) else {
            break;
        };
        let c = Bytes(chunk);
        match tag.as_str() {
            "@CRES" => match c.text(0x10, 16)?.as_str() {
                "String" => {
                    let n = (usize::from(c.u16(0x20)?) / 2).min(MAX_STRINGS);
                    strings = (0..n)
                        .map(|i| c.text(0x20 + usize::from(c.u16(0x20 + 2 * i)?), 64))
                        .collect::<Option<_>>()?;
                }
                "@FCURVE" => curves = curve_files(chunk),
                _ => {}
            },
            "@CACT" => {
                let mut q = 0x10;
                while let Some(s) = c.u8(q).filter(|&s| s >= 0x14) {
                    actors.push(c.text(q + 4, 16)?);
                    q += usize::from(s);
                }
            }
            "@CCPT" => {
                let n = usize::from(c.u16(0xa)?);
                kinds = (0..n)
                    .map(|i| Some(c.u32(0x10 + 4 * i)? as usize & 0xffff))
                    .collect::<Option<_>>()?;
            }
            "@CBLK" => {
                let mut q = 0x40;
                while let Some(s) = c.u8(q).filter(|&s| s >= 8) {
                    let clip = c.slice(q, usize::from(s))?;
                    raw.push((usize::from(clip[2]), usize::from(clip[3]), clip));
                    q += usize::from(s);
                }
            }
            _ => {}
        }
        p += size;
    }
    let clips = raw
        .into_iter()
        .filter_map(|(kind, actor, data)| {
            Some(Clip {
                kind: strings.get(*kinds.get(kind)?)?.clone(),
                actor: actors.get(actor)?.clone(),
                data,
            })
        })
        .collect();
    Some(Timeline { clips, curves })
}

fn curve_files(chunk: &[u8]) -> Vec<&[u8]> {
    let b = Bytes(chunk);
    let mut out = Vec::new();
    let mut from = 0x20;
    while out.len() < MAX_CURVES {
        let Some(at) = chunk
            .get(from..)
            .and_then(|rest| rest.windows(6).position(|w| w == b"FCurve"))
        else {
            break;
        };
        let entry = from + at;
        let Some(size) = b.u32(entry + 0x10) else {
            break;
        };
        let Some(file) = b.slice(entry + 0x20, size as usize) else {
            break;
        };
        out.push(file);
        from = entry + 0x20 + file.len();
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn chunk(tag: &str, count: u16, body: &[u8]) -> Vec<u8> {
        let mut out = tag.as_bytes().to_vec();
        out.resize(6, 0);
        let size = (0x10 + body.len()).div_ceil(16);
        out.extend((size as u16).to_le_bytes());
        out.extend([0, 0]);
        out.extend(count.to_le_bytes());
        out.resize(0x10, 0);
        out.extend(body);
        out.resize(size * 16, 0);
        out
    }

    // A timeline with one actor and the given clips of one kind, and the given curve files.
    pub fn file(kind: &str, actor: &str, clips: &[Vec<u8>], curves: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0u8; 0x10];
        out[0x0e] = 0x10;
        let mut strings = vec![0u8; 0x10];
        strings[..6].copy_from_slice(b"String");
        let table = [4u16, 4 + kind.len() as u16 + 1];
        for t in table {
            strings.extend(t.to_le_bytes());
        }
        strings.extend(kind.as_bytes());
        strings.push(0);
        strings.extend(b"Actor\0");
        out.extend(chunk("@CRES", 0, &strings));
        let mut fcurve = vec![0u8; 0x10];
        fcurve[..7].copy_from_slice(b"@FCURVE");
        for (i, c) in curves.iter().enumerate() {
            let mut name = format!("FCurve{i:04}.fcr").into_bytes();
            name.resize(0x10, 0);
            fcurve.extend(name);
            fcurve.extend((c.len() as u32).to_le_bytes());
            fcurve.resize(fcurve.len() + 12, 0);
            fcurve.extend(c);
        }
        out.extend(chunk("@CRES", 0, &fcurve));
        let mut act = vec![0x24, 0, 1, 0];
        let mut name = actor.as_bytes().to_vec();
        name.resize(16, 0);
        act.extend(name);
        act.resize(0x24, 0);
        out.extend(chunk("@CACT", 1, &act));
        out.extend(chunk("@CCPT", 1, &0u32.to_le_bytes()));
        let mut blk = vec![0u8; 0x30];
        for c in clips {
            let mut clip = vec![c.len() as u8 + 4, 0, 0, 0];
            clip.extend(c);
            blk.extend(clip);
        }
        out.extend(chunk("@CBLK", 0, &blk));
        out
    }

    #[test]
    fn clips_name_their_kind_and_actor() {
        let data = file(
            "SunClip",
            "main_lght",
            &[vec![1, 2, 3, 4]],
            &[b"mtb".to_vec()],
        );
        let t = parse(&data).unwrap();
        assert_eq!(t.clips.len(), 1);
        assert_eq!(t.clips[0].kind, "SunClip");
        assert_eq!(t.clips[0].actor, "main_lght");
        assert_eq!(&t.clips[0].data[4..], &[1, 2, 3, 4]);
        assert_eq!(t.curves, vec![b"mtb".as_slice()]);
    }

    #[test]
    fn a_cut_short_file_keeps_what_it_has() {
        let data = file("SunClip", "main_lght", &[vec![1, 2, 3, 4]], &[]);
        let t = parse(&data[..0x60]).unwrap();
        assert!(t.clips.is_empty());
        assert!(parse(&[]).is_none());
    }
}

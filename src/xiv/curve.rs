// Animation curves: an SEDB "mtb" file holding named nodes, each a few values that change over a
// timeline counted in frames.
//
//   +0x40 u32 block count, then one u32 per block, counting from +0x10
//   then u32 count and that many offsets to the file's own labels ("Header", "Curve"),
//   then u32 count and that many offsets, from the start, to the node names
//   Block 0: f32 frames per second, f32 length in frames
//   Every other block: u32 0x8000_0000 | node, u16 value count, u16 flags, then each value as
//     u32 0, f32 value                                 a constant, or
//     u16 2, u16 key count, keys of four f32: frame, value, slope in, slope out (per frame)

use super::Bytes;

const MAX_BLOCKS: usize = 64;
const MAX_LABELS: usize = 16;
const MAX_VALUES: usize = 32;
const MAX_KEYS: usize = 4096;

enum Channel {
    Constant(f32),
    // Frame, value, slope in, slope out.
    Keys(Vec<[f32; 4]>),
}

impl Channel {
    fn at(&self, frame: f32) -> f32 {
        let keys = match self {
            Channel::Constant(v) => return *v,
            Channel::Keys(keys) => keys,
        };
        let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
            return 0.0;
        };
        if frame <= first[0] {
            return first[1];
        }
        for pair in keys.windows(2) {
            let ([f0, v0, _, out0], [f1, v1, in1, _]) = (pair[0], pair[1]);
            if frame <= f1 {
                let span = f1 - f0;
                if span <= 0.0 {
                    return v1;
                }
                let t = (frame - f0) / span;
                let (t2, t3) = (t * t, t * t * t);
                return (2.0 * t3 - 3.0 * t2 + 1.0) * v0
                    + (t3 - 2.0 * t2 + t) * span * out0
                    + (-2.0 * t3 + 3.0 * t2) * v1
                    + (t3 - t2) * span * in1;
            }
        }
        last[1]
    }
}

pub struct Curve {
    nodes: Vec<(String, Vec<Channel>)>,
}

impl Curve {
    pub fn parse(data: &[u8]) -> Option<Curve> {
        let b = Bytes(data);
        if b.text(0, 8)? != "SEDBmtb" {
            return None;
        }
        let blocks = b.u32(0x40)? as usize;
        if blocks == 0 || blocks > MAX_BLOCKS {
            return None;
        }
        let offsets: Vec<usize> = (0..blocks)
            .map(|k| Some(b.u32(0x44 + 4 * k)? as usize))
            .collect::<Option<_>>()?;
        let mut at = 0x44 + 4 * blocks;
        let labels = b.u32(at)? as usize;
        if labels > MAX_LABELS {
            return None;
        }
        at += 4 + 4 * labels;
        let count = (b.u32(at)? as usize).min(MAX_BLOCKS);
        let names: Vec<String> = (0..count)
            .map(|k| b.text(b.u32(at + 4 + 4 * k)? as usize, 64))
            .collect::<Option<_>>()?;
        let mut nodes = Vec::new();
        for &offset in &offsets[1..] {
            let r = offset.checked_add(0x10)?;
            let head = b.u32(r)?;
            if head & 0x8000_0000 == 0 {
                continue;
            }
            let Some(name) = names.get((head & 0xffff) as usize) else {
                continue;
            };
            let values = usize::from(b.u16(r + 4)?).min(MAX_VALUES);
            let mut channels = Vec::with_capacity(values);
            let mut c = r + 8;
            for _ in 0..values {
                let kind = b.u16(c)?;
                let n = usize::from(b.u16(c + 2)?);
                match kind {
                    0 => {
                        channels.push(Channel::Constant(b.f32(c + 4)?));
                        c += 8;
                    }
                    2 if n <= MAX_KEYS => {
                        let keys = (0..n)
                            .map(|j| {
                                let k = c + 4 + 16 * j;
                                Some([b.f32(k)?, b.f32(k + 4)?, b.f32(k + 8)?, b.f32(k + 12)?])
                            })
                            .collect::<Option<_>>()?;
                        channels.push(Channel::Keys(keys));
                        c += 4 + 16 * n;
                    }
                    // Other kinds are not needed yet; the values after one can't be found.
                    _ => break,
                }
            }
            nodes.push((name.clone(), channels));
        }
        Some(Curve { nodes })
    }

    // The node's values at `frame`, or None if the node has fewer than N.
    pub fn values<const N: usize>(&self, node: &str, first: usize, frame: f32) -> Option<[f32; N]> {
        let (_, channels) = self.nodes.iter().find(|(n, _)| n == node)?;
        let picked = channels.get(first..first.checked_add(N)?)?;
        let mut out = [0.0; N];
        for (o, c) in out.iter_mut().zip(picked) {
            let v = c.at(frame);
            *o = if v.is_finite() { v } else { 0.0 };
        }
        Some(out)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    // A curve file with one node, "Color", of the given channels.
    pub fn file(channels: &[&[u8]]) -> Vec<u8> {
        let mut b = b"SEDBmtb\0".to_vec();
        b.resize(0x40, 0);
        // Two blocks: the header at 0x80 and the node at 0xa0, counted from +0x10.
        for w in [2u32, 0x70, 0x90, 0, 2, 0x60, 0x68] {
            b.extend(w.to_le_bytes());
        }
        b.resize(0x60, 0);
        b.extend(b"Root\0\0\0\0Color\0\0\0\0\0\0\0");
        b.resize(0x80, 0);
        b.extend(30.0f32.to_le_bytes());
        b.extend(240.0f32.to_le_bytes());
        b.resize(0xa0, 0);
        b.extend(0x8000_0001u32.to_le_bytes());
        b.extend((channels.len() as u16).to_le_bytes());
        b.extend(0u16.to_le_bytes());
        for c in channels {
            b.extend(*c);
        }
        b
    }

    pub fn constant(v: f32) -> Vec<u8> {
        let mut out = 0u32.to_le_bytes().to_vec();
        out.extend(v.to_le_bytes());
        out
    }

    pub fn keys(keys: &[[f32; 4]]) -> Vec<u8> {
        let mut out = 2u16.to_le_bytes().to_vec();
        out.extend((keys.len() as u16).to_le_bytes());
        for k in keys {
            for v in k {
                out.extend(v.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn constants_and_keys_are_read_in_order() {
        let ramp = keys(&[[0.0, 0.0, 0.0, 0.1], [10.0, 1.0, 0.1, 0.0]]);
        let data = file(&[&constant(5.0), &ramp]);
        let curve = Curve::parse(&data).unwrap();
        assert_eq!(curve.values::<1>("Color", 0, 3.0), Some([5.0]));
        let [mid] = curve.values::<1>("Color", 1, 5.0).unwrap();
        assert!((mid - 0.5).abs() < 1e-5);
        // Before the first key and after the last, the end values hold.
        assert_eq!(curve.values::<1>("Color", 1, -4.0), Some([0.0]));
        assert_eq!(curve.values::<1>("Color", 1, 99.0), Some([1.0]));
        assert!(curve.values::<2>("Color", 1, 0.0).is_none());
        assert!(curve.values::<1>("Range", 0, 0.0).is_none());
    }

    #[test]
    fn flat_keys_stay_flat_between_them() {
        let data = file(&[&keys(&[[0.0, 2.0, 0.0, 0.0], [20.0, 2.0, 0.0, 0.0]])]);
        let curve = Curve::parse(&data).unwrap();
        assert_eq!(curve.values::<1>("Color", 0, 7.0), Some([2.0]));
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(Curve::parse(b"SEDBmtb\0").is_none());
        let mut data = file(&[&constant(1.0)]);
        data.truncate(0xa4);
        assert!(Curve::parse(&data).is_none());
    }
}

// DXT (S3TC / BC1-3) blocks, unpacked to RGBA for GPUs that don't read them.
//
// A colour block is two RGB565 end points and sixteen two-bit picks between them. When the first
// end point is not the greater one, the fourth pick means "see-through" instead of a colour.

fn rgb565(c: u16) -> [u8; 3] {
    let (r, g, b) = (
        u32::from(c >> 11),
        u32::from((c >> 5) & 63),
        u32::from(c & 31),
    );
    [
        ((r * 255 + 15) / 31) as u8,
        ((g * 255 + 31) / 63) as u8,
        ((b * 255 + 15) / 31) as u8,
    ]
}

fn palette(c0: u16, c1: u16, always_four: bool) -> [[u8; 4]; 4] {
    let (a, b) = (rgb565(c0), rgb565(c1));
    let mix = |wa: u32, wb: u32, div: u32| {
        let m = |i: usize| ((u32::from(a[i]) * wa + u32::from(b[i]) * wb) / div) as u8;
        [m(0), m(1), m(2), 255]
    };
    let ends = [[a[0], a[1], a[2], 255], [b[0], b[1], b[2], 255]];
    if c0 > c1 || always_four {
        [ends[0], ends[1], mix(2, 1, 3), mix(1, 2, 3)]
    } else {
        [ends[0], ends[1], mix(1, 1, 2), [0, 0, 0, 0]]
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Dxt1,
    Dxt3,
    Dxt5,
}

// Unpacks a whole image to RGBA. None if `data` is too short.
pub fn decode(kind: Kind, width: usize, height: usize, data: &[u8]) -> Option<Vec<u8>> {
    let block_size = if kind == Kind::Dxt1 { 8 } else { 16 };
    let (bw, bh) = (width.div_ceil(4), height.div_ceil(4));
    let data = data.get(..bw.checked_mul(bh)?.checked_mul(block_size)?)?;
    let mut out = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
    for (i, block) in data.chunks_exact(block_size).enumerate() {
        let color = &block[block_size - 8..];
        let c0 = u16::from_le_bytes([color[0], color[1]]);
        let c1 = u16::from_le_bytes([color[2], color[3]]);
        let colors = palette(c0, c1, kind != Kind::Dxt1);
        let picks = u32::from_le_bytes([color[4], color[5], color[6], color[7]]);
        let alpha5 = (kind == Kind::Dxt5).then(|| {
            let (a0, a1) = (u32::from(block[0]), u32::from(block[1]));
            let mut table = [a0 as u8, a1 as u8, 0, 0, 0, 0, 0, 255];
            for k in 1..7u32 {
                let step = k as usize + 1;
                if a0 > a1 {
                    table[step] = (((7 - k) * a0 + k * a1) / 7) as u8;
                } else if k < 5 {
                    table[step] = (((5 - k) * a0 + k * a1) / 5) as u8;
                }
            }
            let bits = block[2..8]
                .iter()
                .rev()
                .fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
            (table, bits)
        });
        let (bx, by) = (i % bw * 4, i / bw * 4);
        for p in 0..16 {
            let (x, y) = (bx + p % 4, by + p / 4);
            if x >= width || y >= height {
                continue;
            }
            let mut px = colors[((picks >> (p * 2)) & 3) as usize];
            match kind {
                Kind::Dxt1 => {}
                Kind::Dxt3 => px[3] = ((block[p / 2] >> ((p % 2) * 4)) & 15) * 17,
                Kind::Dxt5 => {
                    if let Some((table, bits)) = alpha5 {
                        px[3] = table[((bits >> (p * 3)) & 7) as usize];
                    }
                }
            }
            let at = (y * width + x) * 4;
            out[at..at + 4].copy_from_slice(&px);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(c0: u16, c1: u16, picks: u32) -> Vec<u8> {
        let mut out = c0.to_le_bytes().to_vec();
        out.extend(c1.to_le_bytes());
        out.extend(picks.to_le_bytes());
        out
    }

    #[test]
    fn picks_choose_between_the_end_points() {
        // Red first and greater, blue second: picks 0 and 1 are the ends, 2 leans red.
        let px = decode(Kind::Dxt1, 4, 4, &block(0xf800, 0x001f, 0b10_01_00)).unwrap();
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        assert_eq!(&px[4..8], &[0, 0, 255, 255]);
        assert_eq!(&px[8..12], &[170, 0, 85, 255]);
    }

    #[test]
    fn the_fourth_pick_is_a_hole_when_the_first_end_is_not_greater() {
        let px = decode(Kind::Dxt1, 4, 4, &block(0x001f, 0xf800, 0b11)).unwrap();
        assert_eq!(px[3], 0);
        assert_eq!(px[7], 255);
        // DXT5 keeps alpha apart, so the same colour block has no holes there.
        let mut data = vec![255, 0, 0, 0, 0, 0, 0, 0];
        data.extend(block(0x001f, 0xf800, 0b11));
        let px = decode(Kind::Dxt5, 4, 4, &data).unwrap();
        assert_eq!(px[3], 255);
    }

    #[test]
    fn short_data_is_refused() {
        assert!(decode(Kind::Dxt5, 8, 8, &[0; 16]).is_none());
        assert!(decode(Kind::Dxt1, 4, 4, &[0; 8]).is_some());
    }
}

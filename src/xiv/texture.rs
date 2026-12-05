// Textures: a 'txb' section holding a big-endian GTEX header at +0x40.
//   +0x06 u8 format (0x03 A8R8G8B8, 0x04 X8R8G8B8, 0x18 DXT1, 0x19 DXT3, 0x1A DXT5)
//   +0x09 u8 1 for a cube: six faces, each with all its sizes, one after another
//   +0x0a u16 width, +0x0c u16 height
//   +0x07 u8 how many sizes of the image are stored, each half the one before
//   +0x14 u32 size of this header when the pixels follow it, else 0
//   +0x18 one { u32 offset, u32 size } per stored size. Offsets count from the end of the header
//         when the pixels follow it, else from the file's bulk data.

use super::sedb::Resource;

const MAX_SIDE: u32 = 4096;
const MAX_LEVELS: u8 = 13;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Bgra8,
    // Like Bgra8, with the alpha byte unused.
    Bgrx8,
    Dxt1,
    Dxt3,
    Dxt5,
}

impl Format {
    pub fn bytes(self, width: u32, height: u32) -> usize {
        let blocks = (width.div_ceil(4) * height.div_ceil(4)) as usize;
        match self {
            Format::Bgra8 | Format::Bgrx8 => (width * height * 4) as usize,
            Format::Dxt1 => blocks * 8,
            Format::Dxt3 | Format::Dxt5 => blocks * 16,
        }
    }
}

pub struct Texture<'a> {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    // 1, or 6 for a cube.
    pub faces: usize,
    // Per face: the full-size image, then each smaller copy the file holds.
    pub levels: Vec<&'a [u8]>,
}

// The first texture in a texture file.
pub fn first<'a>(res: &Resource<'a>) -> Option<Texture<'a>> {
    let b = res.bytes;
    let section = res.root.all("txb").into_iter().next()?;
    let g = section.off + 0x40;
    if b.tag(g)? != "GTEX" {
        return None;
    }
    let format = match b.u8(g + 6)? {
        0x03 => Format::Bgra8,
        0x04 => Format::Bgrx8,
        0x18 => Format::Dxt1,
        0x19 => Format::Dxt3,
        0x1a => Format::Dxt5,
        _ => return None,
    };
    let width = u32::from(b.u16be(g + 0x0a)?);
    let height = u32::from(b.u16be(g + 0x0c)?);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let base = match b.u32be(g + 0x14)? as usize {
        0 => res.data_start,
        header => g.checked_add(header)?,
    };
    let count = usize::from(b.u8(g + 7)?.clamp(1, MAX_LEVELS));
    let faces = if b.u8(g + 9)? == 1 { 6 } else { 1 };
    if faces == 6 && width != height {
        return None;
    }
    let mut levels = Vec::new();
    for face in 0..faces {
        for i in 0..count {
            let (w, h) = ((width >> i).max(1), (height >> i).max(1));
            let entry = g + 0x18 + (face * count + i) * 8;
            let level = (|| {
                let at = base.checked_add(b.u32be(entry)? as usize)?;
                b.slice(at, format.bytes(w, h))
            })();
            match level {
                Some(level) => levels.push(level),
                // A cube needs every face whole; a flat image can do with fewer sizes.
                None if faces == 1 => break,
                None => return None,
            }
        }
    }
    if levels.is_empty() {
        return None;
    }
    Some(Texture {
        width,
        height,
        format,
        faces,
        levels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xiv::sedb;

    // An 8x8 DXT1 texture with one smaller copy. `header` is what the file says at +0x14.
    fn file(header: u32) -> Vec<u8> {
        let mut f = vec![0u8; 0x40];
        f[..8].copy_from_slice(b"SEDBtxb\0");
        f[0x0e..0x10].copy_from_slice(&0x30u16.to_le_bytes());
        let mut g = vec![0u8; 0x60];
        g[..4].copy_from_slice(b"GTEX");
        (g[6], g[7]) = (0x18, 2);
        g[0x0a..0x0c].copy_from_slice(&8u16.to_be_bytes());
        g[0x0c..0x0e].copy_from_slice(&8u16.to_be_bytes());
        g[0x14..0x18].copy_from_slice(&header.to_be_bytes());
        for (i, v) in [0u32, 32, 32, 8].into_iter().enumerate() {
            g[0x18 + i * 4..0x1c + i * 4].copy_from_slice(&v.to_be_bytes());
        }
        f.extend(g);
        f.extend([0x11; 32]);
        f.extend([0x22; 8]);
        let size = f.len() as u32;
        f[0x10..0x14].copy_from_slice(&size.to_le_bytes());
        f
    }

    #[test]
    fn pixels_follow_the_header_that_gives_its_size() {
        let bytes = file(0x60);
        let res = sedb::parse(&bytes).unwrap();
        let t = first(&res).unwrap();
        assert_eq!((t.width, t.height, t.format), (8, 8, Format::Dxt1));
        assert_eq!(t.levels.len(), 2);
        assert!(t.levels[0].iter().all(|&b| b == 0x11));
        assert!(t.levels[1].iter().all(|&b| b == 0x22));
    }

    #[test]
    fn without_a_header_size_offsets_count_from_the_bulk_data() {
        let bytes = file(0);
        let res = sedb::parse(&bytes).unwrap();
        let t = first(&res).unwrap();
        assert_eq!(t.levels[0].as_ptr(), bytes[res.data_start..].as_ptr());
    }

    #[test]
    fn a_cube_holds_six_faces_one_after_another() {
        let mut f = vec![0u8; 0x40];
        f[..8].copy_from_slice(b"SEDBtxb\0");
        f[0x0e..0x10].copy_from_slice(&0x30u16.to_le_bytes());
        let mut g = vec![0u8; 0x60];
        g[..4].copy_from_slice(b"GTEX");
        (g[6], g[7], g[9]) = (0x04, 1, 1);
        g[0x0a..0x0c].copy_from_slice(&2u16.to_be_bytes());
        g[0x0c..0x0e].copy_from_slice(&2u16.to_be_bytes());
        g[0x14..0x18].copy_from_slice(&0x60u32.to_be_bytes());
        for face in 0..6u32 {
            let at = 0x18 + face as usize * 8;
            g[at..at + 4].copy_from_slice(&(face * 16).to_be_bytes());
            g[at + 4..at + 8].copy_from_slice(&16u32.to_be_bytes());
        }
        f.extend(g);
        for face in 0..6u8 {
            f.extend([face; 16]);
        }
        let size = f.len() as u32;
        f[0x10..0x14].copy_from_slice(&size.to_le_bytes());
        let res = sedb::parse(&f).unwrap();
        let t = first(&res).unwrap();
        assert_eq!((t.faces, t.format, t.levels.len()), (6, Format::Bgrx8, 6));
        assert!(t.levels[5].iter().all(|&b| b == 5));
        // Without its last face the cube is no use.
        f.truncate(f.len() - 1);
        let res = sedb::parse(&f).unwrap();
        assert!(first(&res).is_none());
    }

    #[test]
    fn a_copy_that_runs_off_the_file_is_left_out() {
        let mut bytes = file(0x60);
        bytes.truncate(bytes.len() - 4);
        let res = sedb::parse(&bytes).unwrap();
        assert_eq!(first(&res).unwrap().levels.len(), 1);
    }
}

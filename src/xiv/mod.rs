// Readers for the game's own files. Everything here treats its input as untrusted: every read is
// bounds checked and every count has a limit.

pub mod collision;
pub mod curve;
pub mod dxt;
pub mod layout;
pub mod model;
pub mod sedb;
pub mod shader;
pub mod sheet;
pub mod texture;
pub mod timeline;
pub mod weather;
pub mod zonemap;

#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    fn get<const N: usize>(self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }

    pub fn len(self) -> usize {
        self.0.len()
    }

    pub fn slice(self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.0.get(at..at.checked_add(len)?)
    }

    pub fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }

    pub fn u16(self, at: usize) -> Option<u16> {
        self.get(at).map(u16::from_le_bytes)
    }

    pub fn u16be(self, at: usize) -> Option<u16> {
        self.get(at).map(u16::from_be_bytes)
    }

    pub fn u32(self, at: usize) -> Option<u32> {
        self.get(at).map(u32::from_le_bytes)
    }

    pub fn u32be(self, at: usize) -> Option<u32> {
        self.get(at).map(u32::from_be_bytes)
    }

    pub fn f32(self, at: usize) -> Option<f32> {
        self.get(at).map(f32::from_le_bytes)
    }

    pub fn f32be(self, at: usize) -> Option<f32> {
        self.get(at).map(f32::from_be_bytes)
    }

    // A four-byte tag, without its padding.
    pub fn tag(self, at: usize) -> Option<String> {
        let raw: [u8; 4] = self.get(at)?;
        Some(
            raw.iter()
                .filter(|&&c| c != 0 && c != b' ')
                .map(|&c| char::from(c))
                .collect(),
        )
    }

    // Text up to a zero byte, at most `max` bytes long.
    pub fn text(self, at: usize, max: usize) -> Option<String> {
        let rest = self.0.get(at..)?;
        let rest = &rest[..rest.len().min(max)];
        let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
        Some(rest[..end].iter().map(|&c| char::from(c)).collect())
    }
}

// The file a resource id names: <game>/data/AA/BB/CC/DD.DAT.
pub fn resource_path(game_dir: &std::path::Path, id: u32) -> std::path::PathBuf {
    let [a, b, c, d] = id.to_be_bytes();
    game_dir
        .join("data")
        .join(format!("{a:02X}"))
        .join(format!("{b:02X}"))
        .join(format!("{c:02X}"))
        .join(format!("{d:02X}.DAT"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stop_at_the_end_of_the_file() {
        let b = Bytes(&[1, 2, 3, 4, 0, 6]);
        assert_eq!(b.u32(0), Some(0x0403_0201));
        assert_eq!(b.u32be(0), Some(0x0102_0304));
        assert_eq!(b.u32(3), None);
        assert_eq!(b.u16(usize::MAX), None);
        assert_eq!(b.text(0, 16).as_deref(), Some("\u{1}\u{2}\u{3}\u{4}"));
        assert_eq!(b.text(9, 16), None);
    }

    #[test]
    fn a_resource_id_names_a_file() {
        let path = resource_path(std::path::Path::new("game"), 0x29d9_0003);
        assert!(path.ends_with("data/29/D9/00/03.DAT"));
    }
}

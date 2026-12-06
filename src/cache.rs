// What the caches of built zones share: where their files live, how one is written and read back,
// and the limit on how much they hold together. Everything is written inside the app's folder in
// the system cache folder and nowhere else.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const COLLISION: &str = "collision";
pub const NAVMESH: &str = "navmesh";
// The folders that share the limit.
const FOLDERS: [&str; 2] = [COLLISION, NAVMESH];
const MAX_FILE_BYTES: u64 = 256 << 20;
const MAX_BYTES: u64 = 512 << 20;

// The app's folder in the system cache folder, where there is one.
pub fn root() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("meteor-spawner"))
}

// One zone's file in one of the folders.
pub struct Slot<'a> {
    root: &'a Path,
    file: PathBuf,
}

impl Slot<'_> {
    pub fn new<'a>(root: &'a Path, folder: &'static str, zone: u32) -> Slot<'a> {
        Slot {
            root,
            file: root.join(folder).join(format!("{zone}.bin")),
        }
    }

    pub fn read(&self) -> Option<Vec<u8>> {
        if std::fs::metadata(&self.file).ok()?.len() > MAX_FILE_BYTES {
            return None;
        }
        std::fs::read(&self.file).ok()
    }

    // Marks the file as just used, so trimming keeps it.
    pub fn touch(&self) {
        let _ = std::fs::File::options()
            .append(true)
            .open(&self.file)
            .and_then(|f| f.set_modified(SystemTime::now()));
    }

    // Written beside and then moved over the old file, so a crash never leaves half a file.
    // Older files are dropped to make room for it.
    pub fn write(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err("too big to keep".to_owned());
        }
        let dir = self.file.parent().ok_or("no cache folder")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let part = self.file.with_extension("bin.part");
        std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &self.file).map_err(|e| e.to_string())?;
        trim(self.root, &self.file, MAX_BYTES);
        Ok(())
    }
}

// Drops the files used least recently until the folders fit in `limit` together, never `keep`.
fn trim(root: &Path, keep: &Path, limit: u64) {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = FOLDERS
        .iter()
        .filter_map(|folder| std::fs::read_dir(root.join(folder)).ok())
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            let path = e.path();
            let meta = e.metadata().ok()?;
            let ours = path.extension().is_some_and(|x| x == "bin" || x == "part");
            (ours && meta.is_file()).then_some(())?;
            Some((meta.modified().ok()?, meta.len(), path))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

// Reads a cache file's bytes in order. A read past the end is `None`, so a file that was cut
// short or damaged is refused and what it says is never trusted.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    pub fn bytes(&mut self, n: u32) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n as usize)?;
        self.0 = rest;
        Some(head)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }

    pub fn point(&mut self) -> Option<[f32; 3]> {
        let p = [0; 3].map(|_| self.take().map(f32::from_le_bytes));
        Some([p[0]?, p[1]?, p[2]?]).filter(|p| p.iter().all(|v| v.is_finite()))
    }

    // `n` items of `size` bytes each, read with `f`, when that many are left.
    pub fn list<T>(
        &mut self,
        n: u32,
        size: usize,
        f: impl Fn(&mut Self) -> Option<T>,
    ) -> Option<Vec<T>> {
        if (n as usize).checked_mul(size)? > self.0.len() {
            return None;
        }
        (0..n).map(|_| f(self)).collect()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    // A folder of its own for one test, under the system's temporary folder.
    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spawner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn aged(file: &Path, seconds_ago: u64) {
        let when = SystemTime::now() - std::time::Duration::from_secs(seconds_ago);
        std::fs::File::options()
            .append(true)
            .open(file)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn a_file_reads_back_and_leaves_nothing_half_written() {
        let root = scratch("cache-slot");
        let slot = Slot::new(&root, NAVMESH, 7);
        assert!(slot.read().is_none());
        slot.write(b"first").unwrap();
        slot.write(b"second").unwrap();
        assert_eq!(slot.read().as_deref(), Some(&b"second"[..]));
        let names: Vec<_> = std::fs::read_dir(root.join(NAVMESH))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(names, ["7.bin"]);
    }

    #[test]
    fn trimming_drops_the_oldest_files_of_every_folder_first() {
        let root = scratch("cache-trim");
        let files = [
            (COLLISION, "old.bin", 100),
            (NAVMESH, "older.bin", 110),
            (NAVMESH, "new.bin", 90),
            (COLLISION, "keep.bin", 120),
            (COLLISION, "notes.txt", 130),
        ];
        for (folder, name, age) in files {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            let file = root.join(folder).join(name);
            std::fs::write(&file, [0u8; 100]).unwrap();
            aged(&file, age);
        }
        // A file that is none of the caches' is left alone and not counted.
        std::fs::write(root.join("catalog.json"), [0u8; 100]).unwrap();
        trim(&root, &root.join(COLLISION).join("keep.bin"), 200);
        let left: Vec<bool> = files
            .iter()
            .map(|(folder, name, _)| root.join(folder).join(name).exists())
            .collect();
        let other = root.join("catalog.json").exists();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(left, [false, false, true, true, true]);
        assert!(other);
    }

    #[test]
    fn a_new_file_pushes_the_folders_no_further_than_the_limit() {
        let root = scratch("cache-limit");
        for zone in 0..6 {
            let file = root.join(NAVMESH).join(format!("{zone}.bin"));
            std::fs::create_dir_all(root.join(NAVMESH)).unwrap();
            std::fs::write(&file, [0u8; 100]).unwrap();
            aged(&file, 100 - zone);
        }
        let newest = root.join(COLLISION).join("9.bin");
        std::fs::create_dir_all(root.join(COLLISION)).unwrap();
        std::fs::write(&newest, [0u8; 100]).unwrap();
        trim(&root, &newest, 300);
        let size = |folder: &str| -> u64 {
            std::fs::read_dir(root.join(folder))
                .unwrap()
                .map(|e| e.unwrap().metadata().unwrap().len())
                .sum()
        };
        let (collision, navmesh) = (size(COLLISION), size(NAVMESH));
        let kept = root.join(NAVMESH).join("5.bin").exists();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((collision, navmesh), (100, 200));
        assert!(kept, "the files used last are the ones left");
    }

    #[test]
    fn reads_stop_at_the_end_of_the_file() {
        let mut r = Reader(&[1, 0, 0, 0, 9, 9]);
        assert_eq!(r.u32(), Some(1));
        assert_eq!(r.u32(), None);
        assert_eq!(r.bytes(3), None);
        assert_eq!(r.bytes(2), Some(&[9, 9][..]));
        assert!(r.0.is_empty());
        // A count far past what is left asks for no memory.
        let mut r = Reader(&[0; 8]);
        assert!(r.list(u32::MAX, 4, Reader::u32).is_none());
        let not_a_number = f32::NAN.to_le_bytes().repeat(3);
        assert!(Reader(&not_a_number).point().is_none());
    }
}

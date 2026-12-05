// Built navmeshes kept in the cache folder, one file per zone, so opening a zone again skips the
// build. A file is used only while it was built from the same collision and seeds by this
// version of the build. The folder is kept under a size limit by dropping the files used least
// recently.

use super::{build, Navmesh, Poly, Surfaces};
use crate::job::Job;
use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"SPNM";
// Raise when the build, or what the file holds, changes.
const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 256 << 20;
const MAX_FOLDER_BYTES: u64 = 512 << 20;

pub fn load_or_build(
    zone: u32,
    positions: &[[f32; 3]],
    indices: &[u32],
    surfaces: &Surfaces,
    seeds: &[[f32; 3]],
    job: &Job,
) -> Result<Option<Navmesh>, String> {
    let dir = dirs::cache_dir().map(|d| d.join("meteor-spawner").join("navmesh"));
    let key = key(positions, indices, surfaces, seeds);
    let file = dir.as_ref().map(|d| d.join(format!("{zone}.bin")));
    if let Some(mesh) = file.as_deref().and_then(|f| read(f, key)) {
        return Ok(Some(mesh));
    }
    let built = build(positions, indices, surfaces, seeds, job)?;
    if let (Some(mesh), Some(dir), Some(file)) = (&built, dir, file) {
        // Without a cache the next load builds the navmesh again, which is slower but works.
        if write(&file, key, mesh).is_ok() {
            trim(&dir, &file, MAX_FOLDER_BYTES);
        }
    }
    Ok(built)
}

fn key(positions: &[[f32; 3]], indices: &[u32], surfaces: &Surfaces, seeds: &[[f32; 3]]) -> u64 {
    let mut h = DefaultHasher::new();
    h.write_u32(VERSION);
    for list in [positions, seeds] {
        h.write_usize(list.len());
        for p in list {
            for v in p {
                h.write_u32(v.to_bits());
            }
        }
    }
    h.write_usize(indices.len());
    for &k in indices {
        h.write_u32(k);
    }
    h.write(&surfaces.areas);
    h.write(&surfaces.bits);
    h.finish()
}

fn encode(key: u64, mesh: &Navmesh) -> Vec<u8> {
    let mut out = Vec::new();
    let u32s = |out: &mut Vec<u8>, v: &[u32]| v.iter().for_each(|x| out.extend(x.to_le_bytes()));
    let points = |out: &mut Vec<u8>, v: &[[f32; 3]]| {
        v.iter().flatten().for_each(|x| out.extend(x.to_le_bytes()));
    };
    out.extend(MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend(key.to_le_bytes());
    let counts = [
        mesh.failed,
        mesh.seeds,
        mesh.seeds_on,
        mesh.positions.len(),
        mesh.indices.len(),
        mesh.polys.len(),
        mesh.corners.len(),
        mesh.drops.len(),
    ];
    u32s(&mut out, &counts.map(|n| n as u32));
    points(&mut out, &mesh.positions);
    u32s(&mut out, &mesh.indices);
    for p in &mesh.polys {
        out.extend([p.area, p.flags]);
        u32s(
            &mut out,
            &[p.first_corner, p.corners, p.first_triangle, p.triangles],
        );
    }
    points(&mut out, &mesh.corners);
    points(&mut out, &mesh.drops.concat());
    out
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn point(&mut self) -> Option<[f32; 3]> {
        let p = [0; 3].map(|_| self.take().map(f32::from_le_bytes));
        Some([p[0]?, p[1]?, p[2]?]).filter(|p| p.iter().all(|v| v.is_finite()))
    }

    // `n` items of `size` bytes each, read with `f`, when that many are left.
    fn list<T>(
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

fn decode(bytes: &[u8], key: u64) -> Option<Navmesh> {
    let mut r = Reader(bytes);
    if &r.take::<4>()? != MAGIC || r.u32()? != VERSION || r.take().map(u64::from_le_bytes)? != key {
        return None;
    }
    let [failed, seeds, seeds_on, positions, indices, polys, corners, drops] =
        [0; 8].map(|_| r.u32());
    let mesh = Navmesh {
        failed: failed? as usize,
        seeds: seeds? as usize,
        seeds_on: seeds_on? as usize,
        positions: r.list(positions?, 12, Reader::point)?,
        indices: r.list(indices?, 4, Reader::u32)?,
        polys: r.list(polys?, 18, |r| {
            let [area, flags] = r.take()?;
            Some(Poly {
                area,
                flags,
                first_corner: r.u32()?,
                corners: r.u32()?,
                first_triangle: r.u32()?,
                triangles: r.u32()?,
            })
        })?,
        corners: r.list(corners?, 12, Reader::point)?,
        drops: r.list(drops?, 24, |r| Some([r.point()?, r.point()?]))?,
    };
    let fits = |first: u32, n: u32, len: usize| {
        (first as usize)
            .checked_add(n as usize)
            .is_some_and(|end| end <= len)
    };
    let sound = r.0.is_empty()
        && mesh.indices.len().is_multiple_of(3)
        && mesh
            .indices
            .iter()
            .all(|&k| (k as usize) < mesh.positions.len())
        && mesh.polys.iter().all(|p| {
            fits(p.first_corner, p.corners, mesh.corners.len())
                && fits(p.first_triangle, p.triangles, mesh.indices.len() / 3)
        });
    sound.then_some(mesh)
}

fn read(file: &Path, key: u64) -> Option<Navmesh> {
    if std::fs::metadata(file).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let mesh = decode(&std::fs::read(file).ok()?, key)?;
    // Marks it as just used, so trimming keeps it.
    let _ = std::fs::File::options()
        .append(true)
        .open(file)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()));
    Some(mesh)
}

// Written beside and then moved over the old file, so a crash never leaves half a file.
fn write(file: &Path, key: u64, mesh: &Navmesh) -> Result<(), String> {
    let bytes = encode(key, mesh);
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("the navmesh is too big to keep".to_owned());
    }
    let dir = file.parent().ok_or("no cache folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = file.with_extension("bin.part");
    std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&part, file).map_err(|e| e.to_string())
}

// Drops the files used least recently until the folder fits in `limit`, never `keep`.
fn trim(dir: &Path, keep: &Path, limit: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Navmesh {
        Navmesh {
            positions: vec![[0.0, 1.0, 2.0], [3.0, 4.0, 5.0], [6.0, 7.0, 8.0]],
            indices: vec![0, 1, 2],
            polys: vec![Poly {
                area: 1,
                flags: 3,
                first_corner: 0,
                corners: 3,
                first_triangle: 0,
                triangles: 1,
            }],
            corners: vec![[0.0; 3], [1.0; 3], [2.0; 3]],
            drops: vec![[[1.0; 3], [2.0; 3]]],
            failed: 2,
            seeds: 7,
            seeds_on: 5,
        }
    }

    #[test]
    fn a_kept_navmesh_reads_back_only_under_its_key() {
        let bytes = encode(42, &sample());
        let back = decode(&bytes, 42).unwrap();
        let want = sample();
        assert_eq!(back.positions, want.positions);
        assert_eq!(back.indices, want.indices);
        assert_eq!(back.polys, want.polys);
        assert_eq!(back.corners, want.corners);
        assert_eq!(back.drops, want.drops);
        assert_eq!((back.failed, back.seeds, back.seeds_on), (2, 7, 5));
        assert!(decode(&bytes, 43).is_none());
        assert!(decode(&bytes[..bytes.len() - 1], 42).is_none());
    }

    #[test]
    fn broken_files_are_refused() {
        let mut bad = sample();
        bad.indices = vec![0, 1, 9];
        assert!(decode(&encode(1, &bad), 1).is_none());
        let mut bad = sample();
        bad.polys[0].triangles = 2;
        assert!(decode(&encode(1, &bad), 1).is_none());
        let mut bytes = encode(1, &sample());
        // A count far past the end of the file.
        bytes[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&bytes, 1).is_none());
    }

    #[test]
    fn the_key_follows_the_collision_and_seeds() {
        let s = Surfaces {
            areas: vec![1],
            bits: vec![0],
        };
        let p = [[0.0; 3], [1.0; 3], [2.0; 3]];
        let k = key(&p, &[0, 1, 2], &s, &[]);
        assert_eq!(k, key(&p, &[0, 1, 2], &s, &[]));
        assert_ne!(k, key(&p, &[0, 2, 1], &s, &[]));
        assert_ne!(k, key(&p, &[0, 1, 2], &s, &[[1.0, 0.0, 0.0]]));
    }

    #[test]
    fn trimming_drops_the_oldest_files_first() {
        let dir = std::env::temp_dir().join(format!("spawner-navmesh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = std::time::SystemTime::now();
        for (i, name) in ["old.bin", "new.bin", "keep.bin"].iter().enumerate() {
            let f = dir.join(name);
            std::fs::write(&f, [0u8; 100]).unwrap();
            let when = start - std::time::Duration::from_secs(100 - i as u64 * 10);
            std::fs::File::options()
                .append(true)
                .open(&f)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        std::fs::write(dir.join("notes.txt"), [0u8; 100]).unwrap();
        trim(&dir, &dir.join("keep.bin"), 200);
        let left: Vec<bool> = ["old.bin", "new.bin", "keep.bin", "notes.txt"]
            .iter()
            .map(|n| dir.join(n).exists())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(left, [false, true, true, true]);
    }
}

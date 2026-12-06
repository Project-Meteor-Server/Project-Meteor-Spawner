// Built navmeshes kept in the cache folder, one file per zone, so opening a zone again skips the
// build. A file is used only while the collision's game files and the seeds are as they were
// when it was built, and only by the version of the app and of the build that made it. `cache`
// holds what is kept to a size limit.

use super::{build, Navmesh, Poly, Surfaces};
use crate::cache::{Reader, Slot, NAVMESH};
use crate::job::Job;
use std::hash::{DefaultHasher, Hasher};

const MAGIC: &[u8; 4] = b"SPNM";
// Raise when the build, or what the file holds, changes.
const VERSION: u32 = 1;

// `sources` stands for the collision's game files: `zone::Sources::key`.
pub fn load_or_build(
    zone: u32,
    sources: u64,
    positions: &[[f32; 3]],
    indices: &[u32],
    surfaces: &Surfaces,
    seeds: &[[f32; 3]],
    job: &Job,
) -> Result<Option<Navmesh>, String> {
    let root = crate::cache::root();
    let slot = root.as_deref().map(|root| Slot::new(root, NAVMESH, zone));
    let key = key(sources, seeds);
    kept_or_built(slot.as_ref(), key, || {
        build(positions, indices, surfaces, seeds, job)
    })
}

// The navmesh in `slot` when it is there under `key` and sound, else a new one, which is then kept.
fn kept_or_built(
    slot: Option<&Slot>,
    key: u64,
    make: impl FnOnce() -> Result<Option<Navmesh>, String>,
) -> Result<Option<Navmesh>, String> {
    let kept = slot.and_then(|slot| {
        let mesh = decode(&slot.read()?, key)?;
        slot.touch();
        Some(mesh)
    });
    if kept.is_some() {
        return Ok(kept);
    }
    let built = make()?;
    if let (Some(mesh), Some(slot)) = (&built, slot) {
        // Without a cache the next load builds the navmesh again, which is slower but works.
        let _ = slot.write(&encode(key, mesh));
    }
    Ok(built)
}

fn key(sources: u64, seeds: &[[f32; 3]]) -> u64 {
    let mut h = DefaultHasher::new();
    h.write_u32(VERSION);
    h.write(env!("CARGO_PKG_VERSION").as_bytes());
    h.write_u64(sources);
    h.write_usize(seeds.len());
    for v in seeds.iter().flatten() {
        h.write_u32(v.to_bits());
    }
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
    fn a_navmesh_is_built_once_and_again_when_its_file_is_no_good() {
        let root = crate::cache::tests::scratch("navmesh-cache");
        let slot = Slot::new(&root, NAVMESH, 128);
        let builds = std::cell::Cell::new(0);
        let load = |key| {
            kept_or_built(Some(&slot), key, || {
                builds.set(builds.get() + 1);
                Ok(Some(sample()))
            })
            .unwrap()
            .unwrap()
        };
        assert_eq!(load(1).polys, sample().polys);
        assert_eq!(load(1).positions, sample().positions);
        assert_eq!(builds.get(), 1, "the second load read the file");

        load(2);
        assert_eq!(builds.get(), 2, "other sources or seeds");

        // Cut short, as a full disk or a crash in another program might leave it.
        let whole = slot.read().unwrap();
        std::fs::write(
            root.join(NAVMESH).join("128.bin"),
            &whole[..whole.len() / 2],
        )
        .unwrap();
        assert_eq!(load(2).indices, sample().indices);
        assert_eq!(builds.get(), 3);
        assert_eq!(slot.read().unwrap(), whole, "and the file is whole again");

        // A build that was stopped keeps nothing.
        let stopped = kept_or_built(Some(&slot), 3, || Ok(None)).unwrap();
        assert!(stopped.is_none());
        assert_eq!(slot.read().unwrap(), whole);
        // With no cache folder every load builds.
        assert!(kept_or_built(None, 2, || Ok(Some(sample())))
            .unwrap()
            .is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_key_follows_the_sources_and_seeds() {
        let k = key(1, &[]);
        assert_eq!(k, key(1, &[]));
        assert_ne!(k, key(2, &[]));
        assert_ne!(k, key(1, &[[1.0, 0.0, 0.0]]));
        assert_ne!(key(1, &[[1.0, 0.0, 0.0]]), key(1, &[[0.0, 1.0, 0.0]]));
    }
}

// A zone's collision kept in the cache folder, one file per zone: where every triangle is and
// what kind of surface it is. Opening the zone again reads that one file in place of every shape
// its layouts place. A file is used only while the game files it came from are as they were, and
// only by the version of the app that made it. `cache` holds what is kept to a size limit.

use super::{Sources, Stamp};
use crate::cache::{Reader, Slot, COLLISION};
use crate::job::Job;
use crate::navmesh::Surfaces;
use std::hash::{DefaultHasher, Hasher};
use std::path::Path;

const MAGIC: &[u8; 4] = b"SPCL";
// Raise when what the file holds changes.
const VERSION: u32 = 1;
const STAMP_BYTES: usize = 28;

pub struct Collision {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub surfaces: Surfaces,
    // Stands for the game files this came from, for what is built from it and kept in turn.
    pub sources: u64,
}

// The zone's collision with its surfaces sorted: from the cache folder while its file there is
// still good, else from the game folder, and then kept.
pub fn collision(zone: u32, game: &Path, layouts: &[u32], job: &Job) -> Result<Collision, String> {
    let root = crate::cache::root();
    let slot = root.as_deref().map(|root| Slot::new(root, COLLISION, zone));
    kept_or_read(slot.as_ref(), game, layouts, || {
        let (soup, sources) = super::collision(game, layouts, job)?;
        let collision = Collision {
            surfaces: crate::navmesh::surfaces(&soup),
            positions: soup.positions,
            indices: soup.indices,
            sources: sources.key(),
        };
        Ok((collision, sources))
    })
}

fn kept_or_read(
    slot: Option<&Slot>,
    game: &Path,
    layouts: &[u32],
    read: impl FnOnce() -> Result<(Collision, Sources), String>,
) -> Result<Collision, String> {
    let kept = slot.and_then(|slot| {
        let (collision, sources) = decode(&slot.read()?, game, layouts)?;
        sources.fresh().then_some(())?;
        slot.touch();
        Some(collision)
    });
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let (collision, sources) = read()?;
    if let Some(slot) = slot {
        // Without a cache the next load reads the game's files again, which is slower but works.
        let _ = slot.write(&encode(&collision, &sources));
    }
    Ok(collision)
}

fn key(sources: &Sources) -> u64 {
    let mut h = DefaultHasher::new();
    h.write(env!("CARGO_PKG_VERSION").as_bytes());
    h.write_u64(sources.key());
    h.finish()
}

fn encode(c: &Collision, sources: &Sources) -> Vec<u8> {
    let (areas, bits) = c.surfaces.parts();
    let size = 28
        + sources.files.len() * STAMP_BYTES
        + c.positions.len() * 12
        + c.indices.len() * 4
        + areas.len() * 2;
    let mut out = Vec::with_capacity(size);
    out.extend(MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend(key(sources).to_le_bytes());
    for n in [sources.files.len(), c.positions.len(), areas.len()] {
        out.extend((n as u32).to_le_bytes());
    }
    for f in &sources.files {
        out.extend(f.id.to_le_bytes());
        out.extend(f.len.to_le_bytes());
        out.extend(f.changed.to_le_bytes());
    }
    for v in c.positions.iter().flatten() {
        out.extend(v.to_le_bytes());
    }
    for k in &c.indices {
        out.extend(k.to_le_bytes());
    }
    out.extend(areas);
    out.extend(bits);
    out
}

// What a file holds, and the files it says it came from, when it was made by this version of
// the app for these layouts in this game folder. Whether those files have changed since is
// for the caller to check.
fn decode(bytes: &[u8], game: &Path, layouts: &[u32]) -> Option<(Collision, Sources)> {
    let mut r = Reader(bytes);
    if &r.take::<4>()? != MAGIC || r.u32()? != VERSION {
        return None;
    }
    let kept_key = r.u64()?;
    let [files, positions, triangles] = [0; 3].map(|_| r.u32());
    let (positions, triangles) = (positions?, triangles?);
    let sources = Sources {
        game: game.to_owned(),
        layouts: layouts.to_vec(),
        files: r.list(files?, STAMP_BYTES, |r| {
            Some(Stamp {
                id: r.u32()?,
                len: r.u64()?,
                changed: r.take().map(u128::from_le_bytes)?,
            })
        })?,
    };
    if key(&sources) != kept_key {
        return None;
    }
    let positions = r.list(positions, 12, Reader::point)?;
    let indices = r.list(triangles.checked_mul(3)?, 4, Reader::u32)?;
    let areas = r.bytes(triangles)?.to_vec();
    let bits = r.bytes(triangles)?.to_vec();
    let sound = r.0.is_empty() && indices.iter().all(|&k| (k as usize) < positions.len());
    let collision = Collision {
        positions,
        indices,
        surfaces: Surfaces::from_parts(areas, bits)?,
        sources: sources.key(),
    };
    sound.then_some((collision, sources))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::tests::scratch;
    use crate::navmesh::{GROUND, WATER};
    use crate::xiv::resource_path;
    use std::cell::Cell;

    fn write(game: &Path, id: u32, bytes: &[u8]) {
        let file = resource_path(game, id);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    // A game folder with a layout (1) and a shape (2).
    fn game(name: &str) -> std::path::PathBuf {
        let game = scratch(name);
        write(&game, 1, b"layout");
        write(&game, 2, b"shape");
        game
    }

    fn stamped(game: &Path, layouts: &[u32]) -> Sources {
        let mut sources = Sources::new(game, layouts);
        sources.add(1);
        sources.add(2);
        sources
    }

    fn sample(sources: &Sources) -> Collision {
        Collision {
            positions: vec![[0.0, 1.0, 2.0], [3.0, 4.0, 5.0], [6.0, 7.0, 8.0], [9.0; 3]],
            indices: vec![0, 1, 2, 0, 2, 3],
            surfaces: Surfaces::from_parts(vec![GROUND, WATER], vec![1, 0]).unwrap(),
            sources: sources.key(),
        }
    }

    fn same(a: &Collision, b: &Collision) -> bool {
        a.positions == b.positions
            && a.indices == b.indices
            && a.surfaces.parts() == b.surfaces.parts()
            && a.sources == b.sources
    }

    #[test]
    fn collision_is_read_from_the_game_once_and_again_when_a_file_changes() {
        let root = scratch("collision-cache");
        let game = game("collision-game");
        let slot = Slot::new(&root, COLLISION, 128);
        let reads = Cell::new(0);
        let load = |slot: Option<&Slot>, layouts: &[u32]| {
            kept_or_read(slot, &game, layouts, || {
                reads.set(reads.get() + 1);
                let sources = stamped(&game, layouts);
                Ok((sample(&sources), sources))
            })
            .unwrap()
        };
        let first = load(Some(&slot), &[1]);
        let second = load(Some(&slot), &[1]);
        assert_eq!(reads.get(), 1, "the second load read the file");
        assert!(same(&first, &second));
        assert!(same(&first, &sample(&stamped(&game, &[1]))));

        write(&game, 2, b"another shape");
        let changed = load(Some(&slot), &[1]);
        assert_eq!(reads.get(), 2, "a game file changed");
        assert_ne!(changed.sources, first.sources);
        load(Some(&slot), &[1]);
        assert_eq!(reads.get(), 2, "and what was read then was kept");

        load(Some(&slot), &[1, 2]);
        assert_eq!(reads.get(), 3, "the zone has other layouts");

        load(None, &[1, 2]);
        assert_eq!(
            reads.get(),
            4,
            "with no cache folder every load reads the game"
        );
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn a_damaged_file_is_read_from_the_game_again() {
        let root = scratch("collision-damaged");
        let game = game("collision-damaged-game");
        let slot = Slot::new(&root, COLLISION, 128);
        let reads = Cell::new(0);
        let load = || {
            kept_or_read(Some(&slot), &game, &[1], || {
                reads.set(reads.get() + 1);
                let sources = stamped(&game, &[1]);
                Ok((sample(&sources), sources))
            })
            .unwrap()
        };
        let first = load();
        let whole = slot.read().unwrap();
        // Cut short, as a full disk or a crash in another program might leave it.
        let file = root.join(COLLISION).join("128.bin");
        std::fs::write(&file, &whole[..whole.len() - 3]).unwrap();
        assert!(same(&load(), &first));
        assert_eq!(reads.get(), 2);
        assert_eq!(slot.read().unwrap(), whole, "and the file is whole again");

        std::fs::write(&file, b"not a cache file").unwrap();
        assert!(same(&load(), &first));
        assert_eq!(reads.get(), 3);

        // A failed read of the game keeps nothing and is passed on.
        std::fs::remove_file(&file).unwrap();
        let failed = kept_or_read(Some(&slot), &game, &[1], || Err("no".to_owned()));
        assert_eq!(failed.err().as_deref(), Some("no"));
        assert!(slot.read().is_none());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn broken_files_are_refused() {
        let game = game("collision-broken-game");
        let sources = stamped(&game, &[1]);
        let good = encode(&sample(&sources), &sources);
        let (back, from) = decode(&good, &game, &[1]).unwrap();
        assert!(same(&back, &sample(&sources)));
        assert_eq!(from, sources);
        assert!(from.fresh());

        assert!(decode(&good, &game, &[2]).is_none(), "other layouts");
        let elsewhere = game.join("elsewhere");
        assert!(
            decode(&good, &elsewhere, &[1]).is_none(),
            "another game folder"
        );
        assert!(decode(&good[..good.len() - 1], &game, &[1]).is_none());
        let mut longer = good.clone();
        longer.push(0);
        assert!(decode(&longer, &game, &[1]).is_none());

        let mut bad = sample(&sources);
        bad.indices[5] = 4;
        let bytes = encode(&bad, &sources);
        assert!(
            decode(&bytes, &game, &[1]).is_none(),
            "a corner off the end"
        );

        // The last byte is a surface's bits, the one before the two of them an area.
        let mut bytes = good.clone();
        *bytes.last_mut().unwrap() = 0x80;
        assert!(decode(&bytes, &game, &[1]).is_none(), "bits never given");
        let mut bytes = good.clone();
        let area = bytes.len() - 3;
        bytes[area] = 7;
        assert!(decode(&bytes, &game, &[1]).is_none(), "an area never given");

        // A count far past the end of the file.
        let mut bytes = good.clone();
        bytes[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&bytes, &game, &[1]).is_none());
        let mut bytes = good.clone();
        bytes[4] += 1;
        assert!(decode(&bytes, &game, &[1]).is_none(), "another version");
        let mut bytes = good;
        bytes[8] ^= 1;
        assert!(decode(&bytes, &game, &[1]).is_none(), "another app version");

        write(&game, 2, b"another shape");
        assert!(!sources.fresh());
        std::fs::remove_dir_all(&game).unwrap();
    }
}

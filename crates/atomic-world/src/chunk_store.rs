//! Finished chunks on disk: generated terrain follows from the seed, so this is only a cache. It
//! lets a world that slept wake up with a few file reads instead of generating its terrain again.
//!
//! One file holds an area of 8x8 chunks of one seed: a table of offsets and the compressed chunks
//! behind it, appended as they are made. Nothing about it stays in memory.

use crate::lighting::{ChunkLight, Layer};
use crate::section::{ChunkSection, SectionBiomes, SectionInterner, SectionStorage};
use crate::source::{BaseChunk, Heightmaps, LevelType};
use crate::worldgen::proto::{ProtoBlockEntity, ProtoEntity};
use crate::{ChunkPos, Dimension, SECTION_VOLUME};
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use xxhash_rust::xxh3::{xxh3_64, xxh3_64_with_seed};

const SIDE: i32 = 8;
const HEADER: usize = 8 + (SIDE * SIDE) as usize * 8;

struct Store {
    root: PathBuf,
    /// Bytes to keep at most, and in use by now.
    limit: u64,
    used: AtomicU64,
    cleaning: AtomicBool,
    /// Files being written, by a part of their name.
    locks: [Mutex<()>; 64],
    /// What generates the chunks: another program may make others.
    version: u64,
}

static STORE: OnceLock<Store> = OnceLock::new();

/// Keep finished chunks below `root`, `limit` bytes at most.
pub fn enable(root: &Path, limit: u64) {
    if limit == 0 {
        return;
    }
    let exe = std::env::current_exe().ok().and_then(|p| fs::metadata(p).ok());
    let stamp = exe.map_or(0, |m| {
        let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
        xxh3_64_with_seed(&m.len().to_le_bytes(), t)
    });
    let s = Store {
        root: root.to_path_buf(),
        limit,
        used: AtomicU64::new(0),
        cleaning: AtomicBool::new(false),
        locks: std::array::from_fn(|_| Mutex::new(())),
        version: stamp,
    };
    if STORE.set(s).is_ok() && root.exists() {
        std::thread::spawn(clean);
    }
}

fn files(dir: &Path, out: &mut Vec<(std::time::SystemTime, u64, PathBuf)>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            files(&e.path(), out);
        } else {
            out.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()));
        }
    }
}

/// Count what is there, and drop what was written longest ago if it is too much.
fn clean() {
    let Some(s) = STORE.get() else { return };
    if s.cleaning.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut l = Vec::new();
    files(&s.root, &mut l);
    let mut used: u64 = l.iter().map(|f| f.1).sum();
    if used > s.limit {
        l.sort_unstable();
        for (_, len, path) in l {
            if used <= s.limit - s.limit / 8 {
                break;
            }
            if fs::remove_file(path).is_ok() {
                used -= len;
            }
        }
    }
    s.used.store(used, Ordering::Relaxed);
    s.cleaning.store(false, Ordering::Relaxed);
}

/// World a chunk belongs to.
pub type World = (Dimension, u64, LevelType);

impl Store {
    fn hash(&self, w: World, what: (i32, i32, u8)) -> u64 {
        let mut b = [0u8; 27];
        b[..8].copy_from_slice(&w.1.to_le_bytes());
        (b[8], b[9], b[10]) = (w.0 as u8, w.2 as u8, what.2);
        b[11..15].copy_from_slice(&what.0.to_le_bytes());
        b[15..19].copy_from_slice(&what.1.to_le_bytes());
        b[19..].copy_from_slice(&self.version.to_le_bytes());
        xxh3_64(&b)
    }

    fn path(&self, h: u64) -> PathBuf {
        self.root.join(format!("{:02x}", h >> 56)).join(format!("{:014x}", h & (1 << 56) - 1))
    }

    fn add(&self, bytes: u64) {
        if self.used.fetch_add(bytes, Ordering::Relaxed) + bytes > self.limit && !self.cleaning.load(Ordering::Relaxed) {
            std::thread::spawn(clean);
        }
    }
}

fn slot(p: ChunkPos) -> u64 {
    8 + ((p.z.rem_euclid(SIDE) * SIDE + p.x.rem_euclid(SIDE)) * 8) as u64
}

/// The chunk, if it was made before.
pub fn load(w: World, p: ChunkPos) -> Option<BaseChunk> {
    let s = STORE.get()?;
    let h = s.hash(w, (p.x.div_euclid(SIDE), p.z.div_euclid(SIDE), 0));
    let mut f = File::open(s.path(h)).ok()?;
    let mut at = [0u8; 8];
    f.seek(SeekFrom::Start(slot(p))).ok()?;
    f.read_exact(&mut at).ok()?;
    let (from, len) = (u32::from_le_bytes(at[..4].try_into().unwrap()), u32::from_le_bytes(at[4..].try_into().unwrap()));
    if from == 0 || !(9..1 << 22).contains(&len) {
        return None;
    }
    let mut b = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(from as u64)).ok()?;
    f.read_exact(&mut b).ok()?;
    let (sum, body) = b.split_at(8);
    if sum != xxh3_64(body).to_le_bytes() {
        return None;
    }
    let mut raw = Vec::with_capacity(body.len() * 8);
    flate2::read::DeflateDecoder::new(body).read_to_end(&mut raw).ok()?;
    read(&raw)
}

/// Keep a chunk for later. Failing to only costs time.
pub fn save(w: World, p: ChunkPos, c: &BaseChunk) {
    let Some(s) = STORE.get() else { return };
    let mut body = vec![0u8; 8];
    let mut z = flate2::write::DeflateEncoder::new(&mut body, flate2::Compression::fast());
    if z.write_all(&write(c)).is_err() || z.finish().is_err() {
        return;
    }
    let sum = xxh3_64(&body[8..]).to_le_bytes();
    body[..8].copy_from_slice(&sum);
    let h = s.hash(w, (p.x.div_euclid(SIDE), p.z.div_euclid(SIDE), 0));
    let path = s.path(h);
    let _own = s.locks[(h & 63) as usize].lock();
    let append = || -> std::io::Result<u64> {
        if let Some(d) = path.parent() {
            fs::create_dir_all(d)?;
        }
        let mut f = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)?;
        let mut end = f.seek(SeekFrom::End(0))?;
        let mut new = body.len() as u64;
        if end < HEADER as u64 {
            let mut head = vec![0u8; HEADER];
            head[..8].copy_from_slice(b"ATOMCHK1");
            f.seek(SeekFrom::Start(0))?;
            f.write_all(&head)?;
            (end, new) = (HEADER as u64, new + HEADER as u64);
        }
        f.write_all(&body)?;
        let mut at = [0u8; 8];
        at[..4].copy_from_slice(&(end as u32).to_le_bytes());
        at[4..].copy_from_slice(&(body.len() as u32).to_le_bytes());
        f.seek(SeekFrom::Start(slot(p)))?;
        f.write_all(&at)?;
        Ok(new)
    };
    if let Ok(n) = append() {
        s.add(n);
    }
}

/// Where new players appear, which takes a search through the terrain.
pub fn load_spawn(w: World) -> Option<BlockPos> {
    let s = STORE.get()?;
    let b = fs::read(s.path(s.hash(w, (0, 0, 1)))).ok()?;
    let v = |i: usize| b.get(i * 4..i * 4 + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
    Some(BlockPos::new(v(0)?, v(1)?, v(2)?))
}

pub fn save_spawn(w: World, p: BlockPos) {
    let Some(s) = STORE.get() else { return };
    let path = s.path(s.hash(w, (0, 0, 1)));
    let _ = path.parent().map(fs::create_dir_all);
    if fs::write(path, [p.x, p.y, p.z].map(i32::to_le_bytes).concat()).is_ok() {
        s.add(12);
    }
}

// ---- format ----

fn text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s.as_bytes());
}

fn write(c: &BaseChunk) -> Vec<u8> {
    let mut o = Vec::with_capacity(24 * 1024);
    o.push(c.sections.len() as u8);
    for s in &c.sections {
        o.extend(s.non_air_count.to_le_bytes());
        match &s.biomes {
            SectionBiomes::Uniform(b) => o.extend([0, *b]),
            SectionBiomes::Mixed(q) => {
                o.push(1);
                o.extend(q.iter());
            }
        }
        match &s.storage {
            SectionStorage::Uniform(b) => {
                o.push(0);
                o.extend(b.to_le_bytes());
            }
            SectionStorage::Paletted { bits, palette, data } => {
                o.push(*bits);
                o.extend((palette.len() as u16).to_le_bytes());
                o.extend(palette.iter().flat_map(|b| b.to_le_bytes()));
                o.extend(data.iter().flat_map(|b| b.to_le_bytes()));
            }
            SectionStorage::Direct(a) => {
                o.push(16);
                o.extend(a.iter().flat_map(|b| b.to_le_bytes()));
            }
        }
    }
    let h = &c.heights;
    for m in [&h.world_surface, &h.ocean_floor, &h.motion_blocking, &h.motion_blocking_no_leaves] {
        o.extend(m.iter().flat_map(|v| v.to_le_bytes()));
    }
    o.extend(c.light.stored.to_le_bytes());
    o.extend(c.light.lowest.iter().flat_map(|v| v.to_le_bytes()));
    for l in c.light.sky.iter().chain(&c.light.block) {
        match l {
            Layer::Flat(v) => o.push(*v),
            Layer::Full(a) => {
                o.push(16);
                o.extend(a.iter());
            }
        }
    }
    o.extend((c.block_entities.len() as u32).to_le_bytes());
    for b in &c.block_entities {
        o.extend([b.pos.x, b.pos.y, b.pos.z].iter().flat_map(|v| v.to_le_bytes()));
        text(&mut o, &b.id);
        text(&mut o, &b.nbt);
    }
    o.extend((c.entities.len() as u32).to_le_bytes());
    for e in &c.entities {
        o.extend(e.pos.iter().flat_map(|v| v.to_le_bytes()));
        text(&mut o, &e.id);
        text(&mut o, &e.nbt);
    }
    o
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn get<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u16(&mut self) -> Option<u16> {
        self.get().map(u16::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.get().map(i32::from_le_bytes)
    }

    fn text(&mut self) -> Option<String> {
        let n = self.i32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }

    fn shorts(&mut self, n: usize) -> Option<impl Iterator<Item = u16> + use<'a>> {
        Some(self.take(n * 2)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])))
    }

    fn heights(&mut self) -> Option<[i16; 256]> {
        let mut out = [0; 256];
        out.iter_mut().zip(self.shorts(256)?).for_each(|(o, v)| *o = v as i16);
        Some(out)
    }
}

fn read(b: &[u8]) -> Option<BaseChunk> {
    let i = &mut Input(b);
    let interner = SectionInterner::global();
    let mut sections = Vec::new();
    for _ in 0..i.get::<1>()?[0] {
        let non_air_count = i.u16()?;
        let biomes = match i.get::<1>()? {
            [0] => SectionBiomes::Uniform(i.get::<1>()?[0]),
            _ => SectionBiomes::Mixed(Box::new(i.get()?)),
        };
        let storage = match i.get::<1>()?[0] {
            0 => SectionStorage::Uniform(i.u16()?),
            16 => {
                let mut a = Box::new([0u16; SECTION_VOLUME]);
                a.iter_mut().zip(i.shorts(SECTION_VOLUME)?).for_each(|(o, v)| *o = v);
                SectionStorage::Direct(a)
            }
            bits @ (1 | 2 | 4 | 8) => {
                let n = i.u16()? as usize;
                let palette = i.shorts(n)?.collect();
                let data = i.take(SECTION_VOLUME * bits as usize / 8)?.chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
                SectionStorage::Paletted { bits, palette, data: data.collect() }
            }
            _ => return None,
        };
        sections.push(interner.intern(ChunkSection { non_air_count, biomes, storage }));
    }
    let heights = Box::new(Heightmaps {
        world_surface: i.heights()?,
        ocean_floor: i.heights()?,
        motion_blocking: i.heights()?,
        motion_blocking_no_leaves: i.heights()?,
    });
    let stored = i.i32()? as u32;
    let lowest = Box::new(i.heights()?);
    let mut layers = |n: usize| -> Option<Box<[Layer]>> {
        (0..n)
            .map(|_| match i.get::<1>()?[0] {
                16 => i.get().map(|a| Layer::Full(Arc::new(a))),
                v => Some(Layer::Flat(v)),
            })
            .collect()
    };
    let light = Arc::new(ChunkLight { sky: layers(sections.len() + 2)?, block: layers(sections.len() + 2)?, lowest, stored });
    let mut block_entities = Vec::new();
    for _ in 0..i.i32()? {
        let pos = BlockPos::new(i.i32()?, i.i32()?, i.i32()?);
        block_entities.push(ProtoBlockEntity { pos, id: i.text()?, nbt: i.text()? });
    }
    let mut entities = Vec::new();
    for _ in 0..i.i32()? {
        let pos = [i.get().map(f64::from_le_bytes)?, i.get().map(f64::from_le_bytes)?, i.get().map(f64::from_le_bytes)?];
        entities.push(ProtoEntity { pos, id: i.text()?, nbt: i.text()? });
    }
    let sections: Vec<Arc<ChunkSection>> = sections;
    Some(BaseChunk { sections: sections.into(), heights, block_entities: block_entities.into(), entities: entities.into(), light })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::WorldSource;

    #[test]
    fn chunks_come_back_as_they_were() {
        let g = WorldSource::get(Dimension::Overworld, 42, LevelType::Normal);
        for p in [ChunkPos::new(0, 0), ChunkPos::new(-3, 7)] {
            let c = g.chunk(p);
            let d = read(&write(&c)).unwrap();
            assert_eq!(c.sections, d.sections);
            assert_eq!(c.heights.motion_blocking, d.heights.motion_blocking);
            assert_eq!(c.light, d.light);
            assert_eq!((c.block_entities.len(), c.entities.len()), (d.block_entities.len(), d.entities.len()));
        }
    }

    #[test]
    fn files_are_read_back() {
        let dir = std::env::temp_dir().join(format!("atomic-chunks-{}", std::process::id()));
        enable(&dir, 1 << 30);
        let w = (Dimension::TheNether, 7, LevelType::Normal);
        let g = WorldSource::get(w.0, w.1, w.2);
        let c = g.chunk(ChunkPos::new(-1, 2));
        save(w, ChunkPos::new(-1, 2), &c);
        assert_eq!(load(w, ChunkPos::new(-1, 2)).unwrap().sections, c.sections);
        assert!(load(w, ChunkPos::new(-1, 3)).is_none() && load((w.0, 8, w.2), ChunkPos::new(-1, 2)).is_none());
        save_spawn(w, BlockPos::new(1, -2, 3));
        assert_eq!(load_spawn(w), Some(BlockPos::new(1, -2, 3)));
        let _ = fs::remove_dir_all(dir);
    }
}

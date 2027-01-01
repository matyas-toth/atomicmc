//! Finished chunks on disk: generated terrain follows from the seed, so this is only a cache. It
//! lets a world that slept wake up with a few file reads instead of generating its terrain again.
//!
//! One file holds an area of 8x8 chunks of one seed: a table of offsets and the compressed chunks
//! behind it, appended as they are made. Nothing about it stays in memory.
//!
//! Chunks somebody generated on purpose, ahead of the players, are kept in files of the same kind in
//! a folder of their own. These do not count for the limit, and stay when the generator changes:
//! they are the terrain of that world from then on.

use crate::lighting::{ChunkLight, Layer};
use crate::section::{ChunkSection, SectionBiomes, SectionInterner, SectionStorage};
use crate::source::{BaseChunk, Heightmaps, LevelType};
use crate::worldgen::proto::{ProtoBlockEntity, ProtoEntity};
use crate::{ChunkPos, DimensionKind, SECTION_VOLUME};
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use xxhash_rust::xxh3::xxh3_64;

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
    /// What generates the chunks: another generator may make others.
    version: u64,
}

/// The generator this program was built with, see `build.rs`.
const VERSION: u64 = match u64::from_str_radix(env!("ATOMIC_TERRAIN"), 16) {
    Ok(v) => v,
    Err(_) => panic!("ATOMIC_TERRAIN is not a number"),
};

static STORE: OnceLock<Store> = OnceLock::new();

/// Keep finished chunks below `root`, `limit` bytes at most.
pub fn enable(root: &Path, limit: u64) {
    if limit == 0 {
        return;
    }
    let s = Store {
        root: root.to_path_buf(),
        limit,
        used: AtomicU64::new(0),
        cleaning: AtomicBool::new(false),
        locks: std::array::from_fn(|_| Mutex::new(())),
        version: VERSION,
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
pub type World = (DimensionKind, u64, LevelType);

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

/// The file with a chunk in it, and where it is there: its first byte and its length.
fn find(path: &Path, p: ChunkPos) -> Option<(File, u32, u32)> {
    let mut f = File::open(path).ok()?;
    let mut at = [0u8; 8];
    f.seek(SeekFrom::Start(slot(p))).ok()?;
    f.read_exact(&mut at).ok()?;
    let (from, len) = (u32::from_le_bytes(at[..4].try_into().unwrap()), u32::from_le_bytes(at[4..].try_into().unwrap()));
    (from != 0 && (9..1 << 22).contains(&len)).then_some((f, from, len))
}

/// The chunk, if it was made before.
pub fn load(w: World, p: ChunkPos) -> Option<BaseChunk> {
    let kept = KEPT.get().and_then(|k| take(&k.path(w, p), p));
    kept.or_else(|| {
        let s = STORE.get()?;
        take(&s.path(s.hash(w, (p.x.div_euclid(SIDE), p.z.div_euclid(SIDE), 0))), p)
    })
}

fn take(path: &Path, p: ChunkPos) -> Option<BaseChunk> {
    let (mut f, from, len) = find(path, p)?;
    let mut b = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(from as u64)).ok()?;
    f.read_exact(&mut b).ok()?;
    unpack(&b)
}

/// The opposite of [`pack`].
pub(crate) fn unpack(b: &[u8]) -> Option<BaseChunk> {
    let (sum, body) = b.split_at_checked(8)?;
    if sum != xxh3_64(body).to_le_bytes() {
        return None;
    }
    let mut raw = Vec::with_capacity(body.len() * 8);
    flate2::read::DeflateDecoder::new(body).read_to_end(&mut raw).ok()?;
    read(&raw)
}

/// A chunk as it stands in a file: a checksum and the compressed rest.
pub(crate) fn pack(c: &BaseChunk) -> Vec<u8> {
    let mut body = vec![0u8; 8];
    let mut z = flate2::write::DeflateEncoder::new(&mut body, flate2::Compression::fast());
    // Writing to memory does not fail.
    let _ = z.write_all(&write(c));
    let _ = z.finish();
    let sum = xxh3_64(&body[8..]).to_le_bytes();
    body[..8].copy_from_slice(&sum);
    body
}

/// Put a packed chunk at the end of its file. Gives back how much longer the file is.
fn append(path: &Path, p: ChunkPos, body: &[u8]) -> io::Result<u64> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let mut f = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    let mut end = f.seek(SeekFrom::End(0))?;
    let mut new = body.len() as u64;
    if end < HEADER as u64 {
        let mut head = vec![0u8; HEADER];
        head[..8].copy_from_slice(b"ATOMCHK1");
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&head)?;
        (end, new) = (HEADER as u64, new + HEADER as u64);
    }
    f.write_all(body)?;
    let mut at = [0u8; 8];
    at[..4].copy_from_slice(&(end as u32).to_le_bytes());
    at[4..].copy_from_slice(&(body.len() as u32).to_le_bytes());
    f.seek(SeekFrom::Start(slot(p)))?;
    f.write_all(&at)?;
    Ok(new)
}

/// Keep a chunk for later. Failing to only costs time.
pub fn save(w: World, p: ChunkPos, c: &BaseChunk) {
    let Some(s) = STORE.get() else { return };
    let body = pack(c);
    let h = s.hash(w, (p.x.div_euclid(SIDE), p.z.div_euclid(SIDE), 0));
    let _own = s.locks[(h & 63) as usize].lock();
    if let Ok(n) = append(&s.path(h), p, &body) {
        s.add(n);
    }
}

// ---- generated on purpose ----

/// What [`write`] makes. Raise it with every change after which older files cannot be read or mean something else;
/// what was generated ahead is then made anew. A test notices most of them.
const FORMAT: u32 = 1;
/// Bytes that stay free on the disk, for the worlds themselves.
const SPARE: u64 = 1 << 30;

struct Kept {
    root: PathBuf,
    /// Files being written, by a part of their place.
    locks: [Mutex<()>; 64],
}

static KEPT: OnceLock<Kept> = OnceLock::new();

/// Where chunks go that are generated on purpose. Their folders have names, so that people can remove them.
pub fn keep_in(root: &Path) {
    let root = root.join(format!("{}-{FORMAT}", atomic_protocol::MC_VERSION));
    let _ = KEPT.set(Kept { root, locks: std::array::from_fn(|_| Mutex::new(())) });
}

impl Kept {
    fn path(&self, w: World, p: ChunkPos) -> PathBuf {
        let dim = ["overworld", "the_nether", "the_end"][w.0 as usize];
        let level = ["normal", "flat", "empty"][w.2 as usize];
        self.root.join(format!("{}_{dim}_{level}", w.1 as i64)).join(format!("{}.{}.chunks", p.x.div_euclid(SIDE), p.z.div_euclid(SIDE)))
    }
}

/// Whether a chunk was generated on purpose.
pub(crate) fn is_kept(w: World, p: ChunkPos) -> bool {
    KEPT.get().is_some_and(|k| find(&k.path(w, p), p).is_some())
}

/// Keep a chunk for good. Gives back how many bytes that took.
pub(crate) fn keep(w: World, p: ChunkPos, c: &BaseChunk) -> io::Result<u64> {
    let k = KEPT.get().ok_or_else(|| io::Error::other("There is no folder for it"))?;
    let body = pack(c);
    let _own = k.locks[(p.x.div_euclid(SIDE) & 7 | (p.z.div_euclid(SIDE) & 7) << 3) as usize].lock();
    append(&k.path(w, p), p, &body)
}

/// Whether there is a folder, and room on its disk.
pub(crate) fn can_keep() -> Result<(), String> {
    let k = KEPT.get().ok_or("This server has no folder for generated terrain")?;
    fs::create_dir_all(&k.root).map_err(|e| format!("{}: {e}", k.root.display()))?;
    match free(&k.root) {
        Some(free) if free < SPARE => Err(format!("The disk is almost full: {} MB are left", free >> 20)),
        _ => Ok(()),
    }
}

/// Bytes the disk of a folder has left, where the system tells.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn free(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut about = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path ends with a zero, and there is room for the answer.
    (unsafe { libc::statvfs(path.as_ptr(), about.as_mut_ptr()) } == 0).then(|| {
        // SAFETY: it was filled in, and zeros were fine as well.
        let about = unsafe { about.assume_init() };
        about.f_bavail as u64 * about.f_frsize as u64
    })
}

#[cfg(windows)]
fn free(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: the path ends with a zero, and the other two answers may be left out.
    let done = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (done != 0).then_some(free)
}

#[cfg(not(any(windows, all(target_os = "linux", target_env = "gnu"))))]
fn free(_: &Path) -> Option<u64> {
    None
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
    // Most have nothing. Files from before there was this end here as well.
    if let Some(r) = &c.running {
        o.extend(serde_json::to_vec(&**r).unwrap_or_default());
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
    let running = match i.0 {
        [] => None,
        rest => Some(Arc::new(serde_json::from_slice(rest).ok()?)),
    };
    let sections: Vec<Arc<ChunkSection>> = sections;
    let ticking = crate::source::ticking_sections(&sections);
    Some(BaseChunk { spawning: Arc::default(), ticking, sections: sections.into(), heights, block_entities: block_entities.into(), entities: entities.into(), light, running })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::WorldSource;

    #[test]
    fn chunks_come_back_as_they_were() {
        let g = WorldSource::get(DimensionKind::Overworld, 42, LevelType::Normal);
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
        let w = (DimensionKind::TheNether, 7, LevelType::Normal);
        let g = WorldSource::get(w.0, w.1, w.2);
        let c = g.chunk(ChunkPos::new(-1, 2));
        save(w, ChunkPos::new(-1, 2), &c);
        assert_eq!(load(w, ChunkPos::new(-1, 2)).unwrap().sections, c.sections);
        assert!(load(w, ChunkPos::new(-1, 3)).is_none() && load((w.0, 8, w.2), ChunkPos::new(-1, 2)).is_none());
        save_spawn(w, BlockPos::new(1, -2, 3));
        assert_eq!(load_spawn(w), Some(BlockPos::new(1, -2, 3)));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn what_is_generated_ahead_is_what_players_would_get() {
        let dir = std::env::temp_dir().join(format!("atomic-kept-{}", std::process::id()));
        keep_in(&dir);
        let w = (DimensionKind::TheEnd, 7, LevelType::Normal);
        let g = WorldSource::get(w.0, w.1, w.2);
        let chunks = [ChunkPos::new(-1, 0), ChunkPos::new(0, 0), ChunkPos::new(0, 1)];
        let make = || {
            let (tell, heard) = std::sync::mpsc::channel();
            g.generate_ahead(chunks.to_vec(), move |made| tell.send(made).unwrap()).unwrap();
            heard.recv().unwrap().unwrap()
        };
        assert!(chunks.iter().all(|p| !is_kept(w, *p)));
        let first = make();
        assert!((first.made, first.there) == (3, 0) && first.bytes > 0, "{first:?}");
        assert_eq!(make(), crate::source::Made { made: 0, there: 3, bytes: 0 });
        for p in chunks {
            let made = g.generator().unwrap().finished(p.x, p.z);
            assert!(is_kept(w, p) && load(w, p).unwrap().sections == made.sections);
        }
        assert!(WorldSource::get(w.0, w.1, LevelType::Flat).generate_ahead(Vec::new(), |_| ()).is_ok(), "only the overworld is flat");
        assert!(WorldSource::get(DimensionKind::Overworld, 7, LevelType::Flat).generate_ahead(Vec::new(), |_| ()).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    /// Terrain that was generated on purpose outlives updates, so what its files mean must not change unnoticed.
    /// If this fails, raise [`FORMAT`] and put the new number here.
    #[test]
    fn the_format_stays() {
        let c = WorldSource::get(DimensionKind::Overworld, 1, LevelType::Flat).chunk(ChunkPos::new(0, 0));
        assert_eq!((FORMAT, xxh3_64(&write(&c))), (1, 11699793721129289059));
    }
}

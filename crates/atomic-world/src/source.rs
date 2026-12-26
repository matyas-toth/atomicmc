//! World sources: finished, immutable base chunks shared by every tenant with the same dimension,
//! seed and level type.
//!
//! A tenant stores only what its players changed. Everything else comes from here: one generator
//! per source, one bounded cache of finished chunks for the whole process, and one low priority
//! pool generating them. Sources live as long as some tenant uses them, so dormant worlds cost
//! nothing.

use crate::blocks;
use crate::lighting::ChunkLight;
use crate::section::{ChunkSection, SectionBiomes, SectionInterner, SectionStorage};
use crate::worldgen::level::HeightmapKind;
use crate::worldgen::pipeline::Generator;
use crate::worldgen::proto::{is_opaque, no_blocks, Blocks, Column, ProtoBlockEntity, ProtoEntity};
use crate::{chunk_store, ChunkPos, Dimension, SECTION_VOLUME};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use dashmap::DashMap;
use parking_lot::Mutex;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

/// `level-type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum LevelType {
    #[default]
    Normal = 0,
    /// The default superflat preset.
    Flat = 1,
}

impl LevelType {
    pub fn from_u8(v: u8) -> Self {
        if v == 1 { Self::Flat } else { Self::Normal }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().trim_start_matches("minecraft:") {
            "normal" | "default" => Some(Self::Normal),
            "flat" => Some(Self::Flat),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "minecraft:normal",
            Self::Flat => "minecraft:flat",
        }
    }
}

/// Live heightmaps: first free y (absolute) per column `[z][x]`.
#[derive(Debug, Clone)]
pub struct Heightmaps {
    pub world_surface: [i16; 256],
    pub ocean_floor: [i16; 256],
    pub motion_blocking: [i16; 256],
    pub motion_blocking_no_leaves: [i16; 256],
}

impl Heightmaps {
    /// Every map with the number of its kind.
    pub fn maps(&mut self) -> [(usize, &mut [i16; 256]); 4] {
        [
            (HeightmapKind::WorldSurface as usize, &mut self.world_surface),
            (HeightmapKind::OceanFloor as usize, &mut self.ocean_floor),
            (HeightmapKind::MotionBlocking as usize, &mut self.motion_blocking),
            (HeightmapKind::MotionBlockingNoLeaves as usize, &mut self.motion_blocking_no_leaves),
        ]
    }

    pub fn get(&self, kind: HeightmapKind) -> &[i16; 256] {
        match kind {
            HeightmapKind::WorldSurface | HeightmapKind::WorldSurfaceWg => &self.world_surface,
            HeightmapKind::OceanFloor | HeightmapKind::OceanFloorWg => &self.ocean_floor,
            HeightmapKind::MotionBlocking => &self.motion_blocking,
            HeightmapKind::MotionBlockingNoLeaves => &self.motion_blocking_no_leaves,
        }
    }

    /// Scan finished sections from the top.
    pub fn compute(sections: &[Arc<ChunkSection>], min_y: i32) -> Self {
        let bottom = min_y as i16;
        let mut h = Heightmaps {
            world_surface: [bottom; 256],
            ocean_floor: [bottom; 256],
            motion_blocking: [bottom; 256],
            motion_blocking_no_leaves: [bottom; 256],
        };
        // Columns still searching, one bit set per heightmap.
        let mut open = [0b1111u8; 256];
        let mut left = 4 * 256;
        for (i, s) in sections.iter().enumerate().rev() {
            if s.non_air_count == 0 {
                continue;
            }
            let dense = s.to_dense();
            for ly in (0..16).rev() {
                let y = (min_y + i as i32 * 16 + ly as i32 + 1) as i16;
                for c in 0..256 {
                    if open[c] == 0 {
                        continue;
                    }
                    let st = dense[ly << 8 | c];
                    if blocks::is_air(st) {
                        continue;
                    }
                    let mut set = |bit: u8, kind: usize, map: &mut [i16; 256]| {
                        if open[c] & bit != 0 && is_opaque(kind, st) {
                            map[c] = y;
                            open[c] &= !bit;
                            left -= 1;
                        }
                    };
                    set(1, 1, &mut h.world_surface);
                    set(2, 3, &mut h.ocean_floor);
                    set(4, 4, &mut h.motion_blocking);
                    set(8, 5, &mut h.motion_blocking_no_leaves);
                }
                if left == 0 {
                    return h;
                }
            }
        }
        h
    }
}

/// A finished chunk as generated: never changes, shared by all tenants.
#[derive(Clone)]
pub struct BaseChunk {
    pub sections: Box<[Arc<ChunkSection>]>,
    pub heights: Box<Heightmaps>,
    /// Generated block entities with their data (loot tables, spawners, ...).
    pub block_entities: Box<[ProtoBlockEntity]>,
    pub entities: Box<[ProtoEntity]>,
    pub light: Arc<ChunkLight>,
}

/// Light of chunks that are not finished.
fn no_light() -> Arc<ChunkLight> {
    static L: OnceLock<Arc<ChunkLight>> = OnceLock::new();
    L.get_or_init(|| Arc::new(ChunkLight { sky: Box::default(), block: Box::default(), lowest: Box::new([0; 256]), stored: 0 })).clone()
}

impl BaseChunk {
    #[inline]
    pub fn get(&self, lx: usize, y_index: usize, lz: usize) -> u16 {
        match self.sections.get(y_index >> 4) {
            Some(s) => s.get(lx, y_index & 15, lz),
            None => blocks::AIR,
        }
    }

    pub fn block_entity(&self, p: BlockPos) -> Option<&ProtoBlockEntity> {
        self.block_entities.iter().find(|b| b.pos == p)
    }

    pub fn heap_bytes(&self) -> usize {
        let sections: usize = self
            .sections
            .iter()
            .map(|s| (std::mem::size_of::<ChunkSection>() + s.heap_bytes()) / Arc::strong_count(s).max(1))
            .sum();
        let data: usize = self.block_entities.iter().map(|b| 80 + b.id.len() + b.nbt.len()).sum::<usize>()
            + self.entities.iter().map(|e| 80 + e.id.len() + e.nbt.len()).sum::<usize>();
        std::mem::size_of::<Self>()
            + self.light.heap_bytes()
            + std::mem::size_of::<Heightmaps>()
            + self.sections.len() * 8
            + sections
            + data
    }

    pub(crate) fn assemble(
        min_y: i32,
        c: &Column,
        biomes: &[u8],
        block_entities: Vec<ProtoBlockEntity>,
        entities: Vec<ProtoEntity>,
        interner: &SectionInterner,
    ) -> Self {
        let section = |(i, blocks): (usize, &Blocks)| {
            let biomes = SectionBiomes::from_quarts(biomes[i * 64..(i + 1) * 64].try_into().unwrap());
            interner.intern(if Arc::ptr_eq(blocks, no_blocks()) {
                ChunkSection::new_empty(biomes)
            } else {
                ChunkSection::from_dense(blocks, biomes)
            })
        };
        let map = |k: usize| -> [i16; 256] { std::array::from_fn(|i| c.heights[k][i] as i16 + min_y as i16) };
        BaseChunk {
            sections: c.sections.iter().enumerate().map(section).collect(),
            heights: Box::new(Heightmaps {
                world_surface: map(1),
                ocean_floor: map(3),
                motion_blocking: map(4),
                motion_blocking_no_leaves: map(5),
            }),
            block_entities: block_entities.into_boxed_slice(),
            entities: entities.into_boxed_slice(),
            light: no_light(),
        }
    }

    /// The chunk with some blocks changed.
    pub(crate) fn with_changes(self: &Arc<Self>, min_y: i32, changes: impl Iterator<Item = (BlockPos, u16)>, light: Arc<ChunkLight>) -> Arc<Self> {
        let mut sections: Option<Vec<Arc<ChunkSection>>> = None;
        let mut touched = 0u32;
        let mut columns = [false; 256];
        let mut gone = Vec::new();
        for (p, st) in changes {
            let s = sections.get_or_insert_with(|| self.sections.to_vec());
            let y = (p.y - min_y) as usize;
            let (lx, lz) = ((p.x & 15) as usize, (p.z & 15) as usize);
            let Some(sec) = s.get_mut(y >> 4) else { continue };
            let old = sec.get(lx, y & 15, lz);
            if old == st {
                continue;
            }
            Arc::make_mut(sec).set(lx, y & 15, lz, st);
            touched |= 1 << (y >> 4);
            columns[lz << 4 | lx] = true;
            if atomic_data::state_to_block_id(old) != atomic_data::state_to_block_id(st) {
                gone.push(p);
            }
        }
        let Some(mut sections) = sections.filter(|_| touched != 0) else {
            return Arc::new(BaseChunk { light, ..(**self).clone() });
        };
        let interner = SectionInterner::global();
        for (i, s) in sections.iter_mut().enumerate() {
            if touched >> i & 1 != 0 {
                let mut own = (**s).clone();
                own.compact();
                *s = interner.intern(own);
            }
        }
        let mut heights = self.heights.clone();
        let h = &mut *heights;
        let height = sections.len() as i32 * 16;
        for c in (0..256).filter(|c| columns[*c]) {
            let maps =
                [(1, &mut h.world_surface), (3, &mut h.ocean_floor), (4, &mut h.motion_blocking), (5, &mut h.motion_blocking_no_leaves)];
            for (kind, map) in maps {
                // Changes above the old surface are rare, but fluids and leaves can add blocks.
                let top = (0..height)
                    .rev()
                    .find(|y| is_opaque(kind, sections[(*y >> 4) as usize].get(c & 15, (*y & 15) as usize, c >> 4)));
                map[c] = (min_y + top.map_or(0, |y| y + 1)) as i16;
            }
        }
        Arc::new(BaseChunk {
            sections: sections.into_boxed_slice(),
            heights,
            block_entities: self.block_entities.iter().filter(|b| !gone.contains(&b.pos)).cloned().collect(),
            entities: self.entities.clone(),
            light,
        })
    }

    /// `FlatLevelGeneratorSettings` default: bedrock, two dirt, grass block in plains.
    fn flat(dim: Dimension, interner: &SectionInterner) -> Self {
        let st = |n: &str| atomic_data::default_state_by_name(n).unwrap();
        let layers = [st("bedrock"), st("dirt"), st("dirt"), st("grass_block")];
        let plains = crate::worldgen::biome::biome_id("plains");
        let mut dense = [blocks::AIR; SECTION_VOLUME];
        for (y, s) in layers.iter().enumerate() {
            dense[y << 8..(y + 1) << 8].fill(*s);
        }
        let mut sections = vec![interner.intern(ChunkSection::from_dense(&dense, SectionBiomes::Uniform(plains)))];
        while sections.len() < dim.num_sections() {
            sections.push(interner.intern(ChunkSection::new_uniform(blocks::AIR, plains)));
        }
        let light = Arc::new(ChunkLight::compute_alone(dim, &sections));
        let top = [(dim.min_y() + layers.len() as i32) as i16; 256];
        BaseChunk {
            sections: sections.into_boxed_slice(),
            heights: Box::new(Heightmaps {
                world_surface: top,
                ocean_floor: top,
                motion_blocking: top,
                motion_blocking_no_leaves: top,
            }),
            block_entities: Box::default(),
            entities: Box::default(),
            light,
        }
    }
}

impl Drop for WorldSource {
    fn drop(&mut self) {
        // Nobody can ask for these any more.
        if self.generator.get().is_some() {
            cache().map.retain(|k, _| k.0 != self.id);
        }
    }
}

type Key = (Dimension, u64, LevelType);
type ChunkKey = (u64, i32, i32);

struct Cached {
    chunk: Arc<BaseChunk>,
    /// Clock value of the last use.
    used: AtomicU32,
}

/// Process wide cache of finished chunks.
struct ChunkCache {
    map: DashMap<ChunkKey, Cached, FxBuildHasher>,
    clock: AtomicU32,
    max: AtomicUsize,
}

/// Default bound: roughly 200 MB of terrain when every chunk is distinct.
const DEFAULT_CHUNKS: usize = 8192;

fn cache() -> &'static ChunkCache {
    static C: OnceLock<ChunkCache> = OnceLock::new();
    C.get_or_init(|| ChunkCache {
        map: DashMap::with_capacity_and_hasher(1024, FxBuildHasher),
        clock: AtomicU32::new(0),
        max: AtomicUsize::new(DEFAULT_CHUNKS),
    })
}

/// Bound the number of finished chunks kept in memory beyond those pinned by tenants.
pub fn set_chunk_cache_size(chunks: usize) {
    cache().max.store(chunks.max(64), Ordering::Relaxed);
}

impl ChunkCache {
    fn get(&self, k: &ChunkKey) -> Option<Arc<BaseChunk>> {
        let e = self.map.get(k)?;
        e.used.store(self.clock.load(Ordering::Relaxed), Ordering::Relaxed);
        Some(e.chunk.clone())
    }

    fn put(&self, k: ChunkKey, chunk: Arc<BaseChunk>) {
        let now = self.clock.fetch_add(1, Ordering::Relaxed);
        self.map.insert(k, Cached { chunk, used: AtomicU32::new(now) });
        let max = self.max.load(Ordering::Relaxed);
        if self.map.len() > max {
            // Drop the least recently used tenth in one pass.
            let mut ages: Vec<u32> =
                self.map.iter().map(|e| now.wrapping_sub(e.used.load(Ordering::Relaxed))).collect();
            let keep = max - max / 10;
            let (_, limit, _) = ages.select_nth_unstable(keep.min(self.map.len().saturating_sub(1)));
            let limit = *limit;
            self.map.retain(|_, e| now.wrapping_sub(e.used.load(Ordering::Relaxed)) < limit.max(1));
        }
    }
}

fn pool() -> &'static rayon::ThreadPool {
    static P: OnceLock<rayon::ThreadPool> = OnceLock::new();
    P.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get());
        rayon::ThreadPoolBuilder::new()
            .num_threads((n - 1).max(1))
            .thread_name(|i| format!("atomic-gen-{i}"))
            .build()
            .expect("generation pool")
    })
}

thread_local! {
    /// Set while a world is ticking: how many chunks were asked for that are not there yet.
    static LIVE: Cell<Option<u32>> = const { Cell::new(None) };
}

/// While this exists, the current thread never waits for terrain: chunks that are not there are
/// asked for in the background and look empty until then. Ticks and packets run like this, or one
/// player at the edge of the known world would hold up everybody else.
pub struct Live(Option<u32>);

impl Live {
    pub fn enter() -> Self {
        Live(LIVE.replace(Some(0)))
    }

    /// Wait for terrain again (commands).
    pub fn pause() -> Self {
        Live(LIVE.replace(None))
    }

    pub fn is_on() -> bool {
        LIVE.get().is_some()
    }

    /// Chunks that were missing so far.
    pub fn misses() -> u32 {
        LIVE.get().unwrap_or(0)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.set(self.0);
    }
}

/// What a chunk looks like that is not there yet.
fn nothing(dim: Dimension) -> Arc<BaseChunk> {
    static N: OnceLock<Vec<Arc<BaseChunk>>> = OnceLock::new();
    let make = |dim: Dimension| {
        let bottom = [dim.min_y() as i16; 256];
        let empty = vec![SectionInterner::global().intern(ChunkSection::new_empty(SectionBiomes::Uniform(0))); dim.num_sections()];
        Arc::new(BaseChunk {
            light: Arc::new(ChunkLight::compute_alone(dim, &empty)),
            sections: empty.clone().into(),
            heights: Box::new(Heightmaps {
                world_surface: bottom,
                ocean_floor: bottom,
                motion_blocking: bottom,
                motion_blocking_no_leaves: bottom,
            }),
            block_entities: Box::default(),
            entities: Box::default(),
        })
    };
    N.get_or_init(|| [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd].map(make).into())[dim as usize].clone()
}

/// Generators keep a lot of working data while they run. Only so many worlds have some at a time;
/// the others wait for their turn.
#[derive(Default)]
struct Schedule {
    worlds: FxHashMap<u64, Work>,
    /// Worlds with something to do, next one first.
    turn: VecDeque<u64>,
    open: usize,
}

struct Work {
    source: Weak<WorldSource>,
    jobs: VecDeque<ChunkPos>,
    running: u32,
    /// Has working data.
    open: bool,
    idle_since: Instant,
}

fn schedule() -> &'static Mutex<Schedule> {
    static S: OnceLock<Mutex<Schedule>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn max_open() -> usize {
    pool().current_num_threads().max(4)
}

impl Schedule {
    fn work(&mut self, s: &WorldSource) -> &mut Work {
        self.worlds.entry(s.id).or_insert_with(|| Work {
            source: s.me.clone(),
            jobs: VecDeque::new(),
            running: 0,
            open: false,
            idle_since: Instant::now(),
        })
    }

    /// Next chunk to generate. Worlds take turns.
    fn next(&mut self) -> Option<(Arc<WorldSource>, ChunkPos)> {
        for _ in 0..self.turn.len() {
            let id = self.turn.pop_front()?;
            let Some(w) = self.worlds.get_mut(&id) else { continue };
            let Some(s) = w.source.upgrade().filter(|_| !w.jobs.is_empty()) else {
                // Nobody is there any more, or nothing is left to do.
                if w.running == 0 && w.source.strong_count() == 0 {
                    self.open -= w.open as usize;
                    self.worlds.remove(&id);
                }
                continue;
            };
            if !w.open {
                if self.open >= max_open() && !self.close_idle(Duration::ZERO, 1) {
                    self.turn.push_back(id);
                    continue;
                }
                self.open += 1;
            }
            let w = self.worlds.get_mut(&id)?;
            w.open = true;
            w.running += 1;
            let c = w.jobs.pop_front()?;
            if !w.jobs.is_empty() {
                self.turn.push_back(id);
            }
            return Some((s, c));
        }
        None
    }

    /// Drop the working data of up to `n` worlds that did nothing for some time.
    fn close_idle(&mut self, after: Duration, n: usize) -> bool {
        let mut l: Vec<(Instant, u64)> = self
            .worlds
            .iter()
            .filter(|(_, w)| w.open && w.running == 0 && w.jobs.is_empty() && w.idle_since.elapsed() >= after)
            .map(|(k, w)| (w.idle_since, *k))
            .collect();
        l.sort_unstable();
        l.truncate(n);
        for (_, id) in &l {
            if let Some(s) = self.worlds.remove(id).and_then(|w| w.source.upgrade()) {
                s.trim();
            }
            self.open -= 1;
        }
        !l.is_empty()
    }
}

/// A world that is generating right now; its working data stays until this is over.
struct Busy(u64);

impl Busy {
    fn new(s: &WorldSource) -> Self {
        let mut q = schedule().lock();
        let w = q.work(s);
        w.running += 1;
        let new = !std::mem::replace(&mut w.open, true);
        q.open += new as usize;
        if q.open > max_open() {
            q.close_idle(Duration::ZERO, 1);
        }
        Busy(s.id)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut q = schedule().lock();
        let Some(w) = q.worlds.get_mut(&self.0) else { return };
        w.running -= 1;
        if w.running > 0 {
            return;
        }
        w.idle_since = Instant::now();
        if w.source.strong_count() == 0 {
            q.worlds.remove(&self.0);
            q.open -= 1;
        }
        // Somebody may have waited for this one to finish.
        let waiting = q.turn.len().min(pool().current_num_threads());
        drop(q);
        (0..waiting).for_each(|_| pool().spawn(generate_next));
    }
}

fn generate_next() {
    let Some((s, c)) = ({ schedule().lock().next() }) else { return };
    let done = Busy(s.id);
    s.chunk(c);
    s.in_flight.lock().remove(&c);
    drop(s);
    drop(done);
}

/// Free working data nobody used for a while. To be called now and then.
pub fn trim_idle() {
    schedule().lock().close_idle(Duration::from_secs(5), usize::MAX);
}

fn registry() -> &'static DashMap<Key, Weak<WorldSource>, FxBuildHasher> {
    static R: OnceLock<DashMap<Key, Weak<WorldSource>, FxBuildHasher>> = OnceLock::new();
    R.get_or_init(DashMap::default)
}

pub struct WorldSource {
    me: Weak<WorldSource>,
    pub dim: Dimension,
    pub seed: u64,
    pub level: LevelType,
    solid: bool,
    id: u64,
    generator: OnceLock<Generator>,
    flat: OnceLock<Arc<BaseChunk>>,
    spawn: OnceLock<BlockPos>,
    /// Chunks queued or running on the generation pool.
    in_flight: Mutex<FxHashSet<ChunkPos>>,
}

impl WorldSource {
    /// The shared source of a dimension. Cheap: the generator is built on first use.
    pub fn get(dim: Dimension, seed: u64, level: LevelType) -> Arc<Self> {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let key = (dim, seed, level);
        let mut e = registry().entry(key).or_default();
        if let Some(s) = e.value().upgrade() {
            return s;
        }
        let s = Arc::new_cyclic(|me| WorldSource {
            me: me.clone(),
            dim,
            seed,
            level,
            solid: false,
            id: IDS.fetch_add(1, Ordering::Relaxed),
            generator: OnceLock::new(),
            flat: OnceLock::new(),
            spawn: OnceLock::new(),
            in_flight: Mutex::default(),
        });
        *e.value_mut() = Arc::downgrade(&s);
        s
    }

    /// Bedrock everywhere: what lies around the few chunks of a scratch world.
    pub(crate) fn solid(dim: Dimension) -> Arc<Self> {
        static S: OnceLock<Vec<Arc<WorldSource>>> = OnceLock::new();
        let make = |dim: Dimension| {
            let st = atomic_data::default_state_by_name("bedrock").unwrap();
            let section = SectionInterner::global().intern(ChunkSection::new_uniform(st, 0));
            let top = [dim.max_y() as i16 + 1; 256];
            let base = BaseChunk {
                sections: vec![section; dim.num_sections()].into_boxed_slice(),
                heights: Box::new(Heightmaps {
                    world_surface: top,
                    ocean_floor: top,
                    motion_blocking: top,
                    motion_blocking_no_leaves: top,
                }),
                block_entities: Box::default(),
                entities: Box::default(),
                light: no_light(),
            };
            Arc::new(WorldSource {
                me: Weak::new(),
                dim,
                seed: 0,
                level: LevelType::Flat,
                solid: true,
                id: 0,
                generator: OnceLock::new(),
                flat: OnceLock::from(Arc::new(base)),
                spawn: OnceLock::new(),
                in_flight: Mutex::default(),
            })
        };
        let all = S.get_or_init(|| vec![make(Dimension::Overworld), make(Dimension::TheNether), make(Dimension::TheEnd)]);
        all.iter().find(|s| s.dim == dim).unwrap().clone()
    }

    fn is_flat(&self) -> bool {
        // Only the overworld is flat; the other dimensions of a flat world generate normally.
        self.solid || self.level == LevelType::Flat && self.dim == Dimension::Overworld
    }

    /// The vanilla generator; `None` for superflat dimensions.
    pub fn generator(&self) -> Option<&Generator> {
        (!self.is_flat()).then(|| self.generator.get_or_init(|| Generator::new(self.dim, self.seed as i64)))
    }

    fn key(&self, p: ChunkPos) -> ChunkKey {
        (self.id, p.x, p.z)
    }

    /// The chunk if it is ready.
    pub fn cached(&self, p: ChunkPos) -> Option<Arc<BaseChunk>> {
        if self.is_flat() {
            return Some(self.chunk(p));
        }
        cache().get(&self.key(p))
    }

    /// A finished chunk from memory or disk.
    fn known(&self, p: ChunkPos) -> Option<Arc<BaseChunk>> {
        if self.is_flat() {
            return Some(self.chunk(p));
        }
        let key = self.key(p);
        if let Some(c) = cache().get(&key) {
            return Some(c);
        }
        let c = Arc::new(chunk_store::load((self.dim, self.seed, self.level), p)?);
        cache().put(key, c.clone());
        Some(c)
    }

    /// The chunk, generated on the calling thread if needed.
    pub fn chunk(&self, p: ChunkPos) -> Arc<BaseChunk> {
        let Some(g) = self.generator() else {
            return self.flat.get_or_init(|| Arc::new(BaseChunk::flat(self.dim, SectionInterner::global()))).clone();
        };
        if let Some(c) = self.known(p) {
            return c;
        }
        let _busy = Busy::new(self);
        let c = g.finished(p.x, p.z);
        chunk_store::save((self.dim, self.seed, self.level), p, &c);
        cache().put(self.key(p), c.clone());
        c
    }

    /// The chunk for the simulation: see [`Live`].
    pub fn chunk_now(&self, p: ChunkPos) -> Arc<BaseChunk> {
        let Some(n) = LIVE.get() else { return self.chunk(p) };
        if let Some(c) = self.request(p) {
            return c;
        }
        LIVE.set(Some(n + 1));
        nothing(self.dim)
    }

    /// Start generating a chunk in the background; the chunk itself if it is already there.
    pub fn request(&self, p: ChunkPos) -> Option<Arc<BaseChunk>> {
        if let Some(c) = self.cached(p) {
            return Some(c);
        }
        if self.in_flight.lock().insert(p) {
            {
                let mut q = schedule().lock();
                let w = q.work(self);
                w.jobs.push_back(p);
                if w.jobs.len() == 1 {
                    q.turn.push_back(self.id);
                }
            }
            pool().spawn(generate_next);
        }
        None
    }

    /// Generate several chunks in parallel and wait for them.
    pub fn chunks(&self, list: &[ChunkPos]) -> Vec<Arc<BaseChunk>> {
        use rayon::prelude::*;
        let known: Vec<Option<Arc<BaseChunk>>> = list.iter().map(|p| self.known(*p)).collect();
        let missing: Vec<ChunkPos> = list.iter().zip(&known).filter(|c| c.1.is_none()).map(|c| *c.0).collect();
        if missing.is_empty() {
            return known.into_iter().flatten().collect();
        }
        let _busy = Busy::new(self);
        pool().install(|| {
            if let Some(g) = self.generator() {
                g.prepare(&missing.iter().map(|p| (p.x, p.z)).collect::<Vec<_>>());
            }
            list.par_iter().map(|p| self.chunk(*p)).collect()
        })
    }

    /// Free the generator's working caches (finished chunks stay in the process wide cache).
    pub fn trim(&self) {
        if let Some(g) = self.generator.get() {
            g.trim();
        }
    }

    pub fn block(&self, p: BlockPos) -> u16 {
        let min_y = self.dim.min_y();
        if p.y < min_y || p.y > self.dim.max_y() {
            return blocks::AIR;
        }
        self.chunk(ChunkPos::from_block(p.x, p.z)).get(
            (p.x & 15) as usize,
            (p.y - min_y) as usize,
            (p.z & 15) as usize,
        )
    }

    /// `getHeight(kind, x, z)`: first free y in the generated terrain.
    pub fn height(&self, kind: HeightmapKind, x: i32, z: i32) -> i32 {
        let c = self.chunk(ChunkPos::from_block(x, z));
        c.heights.get(kind)[((z & 15) << 4 | (x & 15)) as usize] as i32
    }

    /// Initial world spawn (`MinecraftServer.setInitialSpawn`).
    pub fn spawn(&self) -> BlockPos {
        if let Some(p) = self.spawn.get() {
            return *p;
        }
        // Not under the lock of the cell: while terrain is made, a thread of another pool goes on
        // with other jobs of its own, and those may ask the same.
        let world = (self.dim, self.seed, self.level);
        let p = if self.is_flat() {
            self.find_spawn()
        } else {
            chunk_store::load_spawn(world).unwrap_or_else(|| {
                let p = self.find_spawn();
                chunk_store::save_spawn(world, p);
                p
            })
        };
        *self.spawn.get_or_init(|| p)
    }

    fn find_spawn(&self) -> BlockPos {
            let centre = match self.generator() {
                Some(g) if self.dim == Dimension::Overworld => {
                    let (x, z) = g.noise.find_spawn_position();
                    ChunkPos::from_block(x, z)
                }
                _ => ChunkPos::new(0, 0),
            };
            let (mut i, mut k, mut di, mut dk) = (0, 0, 0, -1);
            for _ in 0..11 * 11 {
                if (-5..=5).contains(&i) && (-5..=5).contains(&k) {
                    let c = ChunkPos::new(centre.x + i, centre.z + k);
                    if let Some(p) = self.spawn_in_chunk(c) {
                        return p;
                    }
                }
                if i == k || (i < 0 && i == -k) || (i > 0 && i == 1 - k) {
                    (di, dk) = (-dk, di);
                }
                i += di;
                k += dk;
            }
            let (x, z) = (centre.x * 16 + 8, centre.z * 16 + 8);
            BlockPos::new(x, self.height(HeightmapKind::WorldSurface, x, z), z)
    }

    /// `PlayerRespawnLogic.getSpawnPosInChunk`.
    fn spawn_in_chunk(&self, c: ChunkPos) -> Option<BlockPos> {
        let base = self.chunks(&[c]).swap_remove(0);
        (0..16).find_map(|x| {
            (0..16).find_map(|z| {
                surface_spawn(&base.heights, self.dim, x, z, |y| {
                    base.get(x, (y - self.dim.min_y()) as usize, z)
                })
                .map(|y| BlockPos::new(c.x * 16 + x as i32, y, c.z * 16 + z as i32))
            })
        })
    }
}

/// `PlayerRespawnLogic.getOverworldRespawnPos` for one column: feet height on the first full
/// block below the surface, unless a fluid covers it.
pub fn surface_spawn(
    h: &Heightmaps,
    dim: Dimension,
    lx: usize,
    lz: usize,
    block: impl Fn(i32) -> u16,
) -> Option<i32> {
    let c = lz << 4 | lx;
    // getHeight() is the topmost block, one below the first free position.
    let top = h.motion_blocking[c] as i32 - 1;
    if top < dim.min_y() {
        return None;
    }
    let surface = h.world_surface[c] as i32 - 1;
    if surface <= top && surface > h.ocean_floor[c] as i32 - 1 {
        return None;
    }
    for y in (dim.min_y()..=(top + 1).min(dim.max_y())).rev() {
        let s = block(y);
        if state_bits::fluid_kind(s) != 0 {
            return None;
        }
        if crate::shapes::collision_face_full(s, crate::vredstone::Dir::Up) {
            return Some(y + 1);
        }
    }
    None
}

/// Whether a section holds nothing but air.
pub fn is_empty_section(s: &ChunkSection) -> bool {
    s.non_air_count == 0 && matches!(s.storage, SectionStorage::Uniform(_))
}

//! World sources: finished, immutable base chunks shared by every tenant with the same dimension,
//! seed and level type.
//!
//! A tenant stores only what its players changed. Everything else comes from here: one generator
//! per source, one bounded cache of finished chunks for the whole process, and one low priority
//! pool generating them. Sources live as long as some tenant uses them, so dormant worlds cost
//! nothing.

use crate::blocks;
use crate::lighting::ChunkLight;
use crate::world_map::WorldMap;
use crate::section::{ChunkSection, SectionBiomes, SectionInterner, SectionStorage};
use crate::worldgen::level::HeightmapKind;
use crate::worldgen::pipeline::{is_crowded, Generator, Plan, Progress};
use crate::worldgen::proto::{is_opaque, no_blocks, Blocks, Column, ProtoBlockEntity, ProtoEntity};
use crate::worldgen::structure::References;
use crate::{chunk_store, ChunkPos, DimensionKind, SECTION_VOLUME};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use dashmap::DashMap;
use parking_lot::{Condvar, Mutex};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Once, OnceLock, Weak};
use std::time::{Duration, Instant};

/// `level-type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum LevelType {
    #[default]
    Normal = 0,
    /// The default superflat preset.
    Flat = 1,
    /// Nothing but a small platform to stand on.
    Empty = 2,
}

impl LevelType {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Flat,
            2 => Self::Empty,
            _ => Self::Normal,
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().trim_start_matches("minecraft:") {
            "normal" | "default" => Some(Self::Normal),
            "flat" => Some(Self::Flat),
            "empty" | "void" => Some(Self::Empty),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "minecraft:normal",
            Self::Flat => "minecraft:flat",
            Self::Empty => "atomicmc:empty",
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

/// Chunks of a dimension, as bit maps of 32x32 each.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Land(FxHashMap<(i32, i32), Box<[u32; 32]>>);

impl Land {
    #[inline]
    pub fn has(&self, c: ChunkPos) -> bool {
        self.0.get(&(c.x >> 5, c.z >> 5)).is_some_and(|b| b[(c.z & 31) as usize] >> (c.x & 31) & 1 != 0)
    }

    pub fn insert(&mut self, c: ChunkPos) {
        self.0.entry((c.x >> 5, c.z >> 5)).or_default()[(c.z & 31) as usize] |= 1 << (c.x & 31);
    }

    /// Everything of a map that has these numbers.
    pub fn insert_map(&mut self, x: i32, z: i32, bits: &[u32]) {
        let all = self.0.entry((x, z)).or_default();
        all.iter_mut().zip(bits).for_each(|(a, b)| *a |= b);
    }

    pub fn is_empty(&self) -> bool {
        self.0.values().all(|b| b.iter().all(|v| *v == 0))
    }

    fn chunks(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        let all = self.0.iter().flat_map(|((x, z), b)| (0..1024).filter(|i| b[i >> 5] >> (i & 31) & 1 != 0).map(move |i| (x * 32 + (i & 31) as i32, z * 32 + (i >> 5) as i32)));
        all.map(|(x, z)| ChunkPos::new(x, z))
    }

    /// With the holes filled that are up to four chunks wide. Its edge stays where it is.
    pub fn without_holes(&self) -> Self {
        let around = |c: ChunkPos| (-2..=2).flat_map(move |x| (-2..=2).map(move |z| ChunkPos::new(c.x + x, c.z + z)));
        let mut wide = Self::default();
        self.chunks().flat_map(around).for_each(|c| wide.insert(c));
        let mut out = self.clone();
        wide.chunks().filter(|c| around(*c).all(|n| wide.has(n))).for_each(|c| out.insert(c));
        out
    }

    /// The maps with their numbers, always in the same order.
    pub fn maps(&self) -> Vec<(i32, i32, Vec<u32>)> {
        let mut all: Vec<_> = self.0.iter().map(|((x, z), b)| (*x, *z, b.to_vec())).collect();
        all.sort_unstable();
        all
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
    /// What was going on in a chunk from a file.
    pub running: Option<Arc<crate::running::Running>>,
    /// Sections with blocks that get random ticks, and how many of them.
    pub ticking: Box<[(u8, u16)]>,
    pub(crate) spawning: Arc<Spawning>,
}

/// What natural spawning has to know about a chunk. It is found out in the background, because that can take long.
#[derive(Default)]
pub(crate) struct Spawning {
    structures: OnceLock<Arc<References>>,
    asked: AtomicBool,
    /// One bit for each biome in the chunk.
    biomes: OnceLock<u128>,
}

/// `LevelChunkSection.tickingBlockCount` of the sections that have any.
pub(crate) fn ticking_sections(sections: &[Arc<ChunkSection>]) -> Box<[(u8, u16)]> {
    let ticks = |st: &u16| state_bits::randomly_ticking(*st);
    let some = sections.iter().enumerate().filter(|(_, s)| s.any_state(|st| ticks(&st)));
    let counted = some.map(|(i, s)| (i as u8, s.to_dense().iter().filter(|st| ticks(st)).count() as u16));
    counted.filter(|t| t.1 > 0).collect()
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

    /// The biomes somewhere in the chunk, one bit each.
    pub(crate) fn all_biomes(&self) -> u128 {
        let of = |s: &Arc<ChunkSection>| match &s.biomes {
            SectionBiomes::Uniform(b) => 1 << b,
            SectionBiomes::Mixed(q) => q.iter().fold(0u128, |m, b| m | 1 << b),
        };
        *self.spawning.biomes.get_or_init(|| self.sections.iter().fold(0, |m, s| m | of(s)))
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
            + self.ticking.len() * 4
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
        let sections: Box<[Arc<ChunkSection>]> = c.sections.iter().enumerate().map(section).collect();
        BaseChunk {
            spawning: Arc::default(),
            ticking: ticking_sections(&sections),
            sections,
            heights: Box::new(Heightmaps {
                world_surface: map(1),
                ocean_floor: map(3),
                motion_blocking: map(4),
                motion_blocking_no_leaves: map(5),
            }),
            block_entities: block_entities.into_boxed_slice(),
            entities: entities.into_boxed_slice(),
            running: None,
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
            spawning: Arc::default(),
            ticking: ticking_sections(&sections),
            sections: sections.into_boxed_slice(),
            heights,
            block_entities: self.block_entities.iter().filter(|b| !gone.contains(&b.pos)).cloned().collect(),
            entities: self.entities.clone(),
            running: self.running.clone(),
            light,
        })
    }

    /// `FlatLevelGeneratorSettings` default: bedrock, two dirt, grass block in plains. The other dimensions have what
    /// they are made of instead.
    fn flat(dim: DimensionKind, interner: &SectionInterner) -> Self {
        let st = |n: &str| atomic_data::default_state_by_name(n).unwrap();
        let (below, top, biome) = match dim {
            DimensionKind::Overworld => ("dirt", "grass_block", "plains"),
            DimensionKind::TheNether => ("netherrack", "netherrack", "nether_wastes"),
            DimensionKind::TheEnd => ("end_stone", "end_stone", "the_end"),
        };
        let layers = [st("bedrock"), st(below), st(below), st(top)];
        let plains = crate::worldgen::biome::biome_id(biome);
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
            spawning: Arc::default(),
            ticking: ticking_sections(&sections),
            sections: sections.into_boxed_slice(),
            heights: Box::new(Heightmaps {
                world_surface: top,
                ocean_floor: top,
                motion_blocking: top,
                motion_blocking_no_leaves: top,
            }),
            block_entities: Box::default(),
            entities: Box::default(),
            running: None,
            light,
        }
    }

    /// Bedrock everywhere.
    fn solid(dim: DimensionKind, interner: &SectionInterner) -> Self {
        let section = interner.intern(ChunkSection::new_uniform(atomic_data::default_state_by_name("bedrock").unwrap(), 0));
        let top = [dim.max_y() as i16 + 1; 256];
        BaseChunk {
            spawning: Arc::default(),
            sections: vec![section; dim.num_sections()].into_boxed_slice(),
            heights: Box::new(Heightmaps { world_surface: top, ocean_floor: top, motion_blocking: top, motion_blocking_no_leaves: top }),
            block_entities: Box::default(),
            entities: Box::default(),
            running: None,
            light: no_light(),
            ticking: Box::default(),
        }
    }

    /// A chunk of an empty World. The platform is 5x5 around the origin, so four of them have a corner of it.
    fn empty(dim: DimensionKind, at: ChunkPos, interner: &SectionInterner) -> Self {
        let section = |c: ChunkPos| {
            let mut dense = [blocks::AIR; SECTION_VOLUME];
            for (x, z) in (-2i32..=2).flat_map(|x| (-2i32..=2).map(move |z| (x, z))) {
                if ChunkPos::from_block(x, z) == c {
                    let y = (PLATFORM_Y & 15) as usize;
                    dense[y << 8 | ((z & 15) << 4 | (x & 15)) as usize] = atomic_data::default_state_by_name("stone").unwrap();
                }
            }
            interner.intern(ChunkSection::from_dense(&dense, crate::world_map::void()))
        };
        let nothing = crate::world_map::no_section();
        let chunk = |c: ChunkPos| {
            let mut all = vec![nothing.clone(); dim.num_sections()];
            all[((PLATFORM_Y - dim.min_y()) >> 4) as usize] = section(c);
            all
        };
        let near: Vec<_> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| chunk(ChunkPos::new(at.x + x, at.z + z)))).collect();
        let sections = near[4].clone();
        BaseChunk {
            heights: Box::new(Heightmaps::compute(&sections, dim.min_y())),
            spawning: Arc::default(),
            light: Arc::new(ChunkLight::compute(dim, &std::array::from_fn(|i| near[i].as_slice()), &[])),
            ticking: ticking_sections(&sections),
            sections: sections.into(),
            block_entities: Box::default(),
            entities: Box::default(),
            running: None,
        }
    }
}

/// Whether the working data of a generator went since memory was last given back.
static FREED: AtomicBool = AtomicBool::new(false);

/// Where the platform of an empty World is. People stand on top of it.
const PLATFORM_Y: i32 = 63;

impl Drop for WorldSource {
    fn drop(&mut self) {
        // Little goes with a world that never generated, such as an island in the void. Others will use that again.
        if self.generator.get().is_some() {
            FREED.store(true, Ordering::Relaxed);
        }
        // Nobody can ask for these any more.
        if self.generator.get().is_some() || self.map.is_some() {
            cache().map.retain(|k, _| k.0 != self.id);
        }
    }
}

/// The last ones are the map, 0 without, and whether it is settled.
type Key = (DimensionKind, u64, LevelType, u64, bool);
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
            // Other threads put chunks in and drop some meanwhile, so the map may have another size by now.
            let Some(last) = ages.len().checked_sub(1) else { return };
            let (_, limit, _) = ages.select_nth_unstable(keep.min(last));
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
fn nothing(dim: DimensionKind) -> Arc<BaseChunk> {
    static N: OnceLock<Vec<Arc<BaseChunk>>> = OnceLock::new();
    let make = |dim: DimensionKind| {
        let bottom = [dim.min_y() as i16; 256];
        let empty = vec![SectionInterner::global().intern(ChunkSection::new_empty(SectionBiomes::Uniform(0))); dim.num_sections()];
        Arc::new(BaseChunk {
            spawning: Arc::default(),
            light: Arc::new(ChunkLight::compute_alone(dim, &empty)),
            ticking: Box::default(),
            sections: empty.clone().into(),
            heights: Box::new(Heightmaps {
                world_surface: bottom,
                ocean_floor: bottom,
                motion_blocking: bottom,
                motion_blocking_no_leaves: bottom,
            }),
            block_entities: Box::default(),
            entities: Box::default(),
            running: None,
        })
    };
    N.get_or_init(|| [DimensionKind::Overworld, DimensionKind::TheNether, DimensionKind::TheEnd].map(make).into())[dim as usize].clone()
}

/// Generators keep a lot of working data while they run. Only so many worlds have some at a time,
/// unless it is little; the others wait for their turn.
#[derive(Default)]
struct Schedule {
    worlds: FxHashMap<u64, Work>,
    /// Worlds with something to do, next one first.
    turn: VecDeque<u64>,
    /// The same for [`Work::ahead`].
    turn_ahead: VecDeque<u64>,
    open: usize,
    /// Threads outside the pool that wait for chunks right now.
    waiting: usize,
}

struct Work {
    source: Weak<WorldSource>,
    jobs: VecDeque<ChunkPos>,
    /// Chunks nobody waits for, see [`WorldSource::generate_ahead`].
    ahead: VecDeque<(ChunkPos, Arc<Ahead>)>,
    /// Chunks a thread of the pool is at. Others help with them when there is nothing else to do.
    begun: Vec<ChunkPos>,
    running: u32,
    /// Has working data.
    open: bool,
    idle_since: Instant,
}

fn schedule() -> &'static Mutex<Schedule> {
    static S: OnceLock<Mutex<Schedule>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// How many worlds may generate at a time in any case. More may while there is room for their terrain.
pub(crate) fn max_open() -> usize {
    pool().current_num_threads().max(4)
}

impl Schedule {
    fn work(&mut self, s: &WorldSource) -> &mut Work {
        self.worlds.entry(s.id).or_insert_with(|| Work {
            source: s.me.clone(),
            jobs: VecDeque::new(),
            ahead: VecDeque::new(),
            begun: Vec::new(),
            running: 0,
            open: false,
            idle_since: Instant::now(),
        })
    }

    /// Whether a chunk is being made that somebody waits for.
    fn is_waited_for(&self) -> bool {
        self.waiting > 0 || !self.turn.is_empty() || self.worlds.values().any(|w| !w.begun.is_empty())
    }

    /// Next chunk to generate. Worlds take turns.
    fn next(&mut self) -> Option<Next> {
        let mut turn = std::mem::take(&mut self.turn);
        let next = self.take_from(&mut turn, false);
        self.turn = turn;
        next
    }

    /// Next chunk to generate ahead, as long as nobody waits for anything.
    fn next_ahead(&mut self) -> Option<Next> {
        if self.is_waited_for() {
            return None;
        }
        let mut turn = std::mem::take(&mut self.turn_ahead);
        let next = self.take_from(&mut turn, true);
        self.turn_ahead = turn;
        next
    }

    fn take_from(&mut self, turn: &mut VecDeque<u64>, ahead: bool) -> Option<Next> {
        for _ in 0..turn.len() {
            let id = turn.pop_front()?;
            let Some(w) = self.worlds.get_mut(&id) else { continue };
            let left = |w: &Work| if ahead { w.ahead.len() } else { w.jobs.len() };
            let Some(s) = w.source.upgrade().filter(|_| left(w) > 0) else {
                // Nobody is there any more, or nothing is left to do.
                if w.running == 0 && w.source.strong_count() == 0 {
                    self.open -= w.open as usize;
                    self.worlds.remove(&id);
                }
                continue;
            };
            if !w.open {
                if self.open >= max_open() && is_crowded() && !self.close_idle(Duration::ZERO, 1) {
                    turn.push_back(id);
                    continue;
                }
                self.open += 1;
            }
            let w = self.worlds.get_mut(&id)?;
            w.open = true;
            w.running += 1;
            let (c, order) = if ahead {
                w.ahead.pop_front().map(|(c, order)| (c, Some(order)))?
            } else {
                let c = w.jobs.pop_front()?;
                w.begun.push(c);
                (c, None)
            };
            if left(w) > 0 {
                turn.push_back(id);
            }
            return Some((s, c, order));
        }
        None
    }

    /// A chunk that is being made, for one more thread to help with.
    fn to_help(&mut self) -> Option<(Arc<WorldSource>, ChunkPos)> {
        let w = self.worlds.values_mut().filter(|w| !w.begun.is_empty()).min_by_key(|w| w.running)?;
        let s = w.source.upgrade()?;
        w.running += 1;
        // The next thread gets another one.
        w.begun.rotate_left(1);
        Some((s, *w.begun.last()?))
    }

    /// Drop the working data of up to `n` worlds that did nothing for some time.
    fn close_idle(&mut self, after: Duration, n: usize) -> bool {
        let mut l: Vec<(Instant, u64)> = self
            .worlds
            .iter()
            .filter(|(_, w)| {
                w.open
                    && w.running == 0
                    && w.jobs.is_empty()
                    && w.ahead.is_empty()
                    && w.idle_since.elapsed() >= after
                    && !w.source.upgrade().is_some_and(|s| s.touched_within(after))
            })
            .map(|(k, w)| (w.idle_since, *k))
            .collect();
        l.sort_unstable();
        l.truncate(n);
        for (_, id) in &l {
            if let Some(s) = self.worlds.remove(id).and_then(|w| w.source.upgrade()) {
                // Can be hundreds of megabytes. Neither the schedule nor a tick waits for that.
                pool().spawn(move || {
                    if s.touched_within(Duration::from_secs(5)) {
                        s.trim_caches();
                    } else {
                        s.trim();
                    }
                    give_back();
                });
            }
            self.open -= 1;
        }
        !l.is_empty()
    }
}

/// A chunk to generate, and the order it belongs to if nobody waits for it.
type Next = (Arc<WorldSource>, ChunkPos, Option<Arc<Ahead>>);

/// What became of chunks that were generated ahead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// Were generated, or taken over from the cache.
    pub made: u32,
    /// Were there already.
    pub there: u32,
    /// Bytes on the disk that took.
    pub bytes: u64,
}

type Told = Box<dyn FnOnce(Result<Made, String>) + Send>;

/// Chunks somebody wants to have on the disk. Whoever works on one holds on to this, so the last one to let go is done.
struct Ahead {
    /// Stays while there is something to do for it.
    _source: Option<Arc<WorldSource>>,
    so_far: Mutex<Result<Made, String>>,
    done: Mutex<Option<Told>>,
}

impl Ahead {
    fn failed(&self) -> bool {
        self.so_far.lock().is_err()
    }

    fn count(&self, add: impl FnOnce(&mut Made)) {
        if let Ok(made) = &mut *self.so_far.lock() {
            add(made);
        }
    }

    /// Put a finished chunk on the disk.
    fn keep(&self, s: &WorldSource, p: ChunkPos, c: &BaseChunk) {
        match chunk_store::keep((s.dim, s.seed, s.level), p, c) {
            Ok(bytes) => self.count(|m| (m.made, m.bytes) = (m.made + 1, m.bytes + bytes)),
            Err(e) => *self.so_far.lock() = Err(format!("Cannot write terrain: {e}")),
        }
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        if let Some(done) = self.done.get_mut().take() {
            done(std::mem::replace(self.so_far.get_mut(), Ok(Made::default())));
        }
    }
}

/// Return freed memory to the system. The allocator keeps it otherwise, as what is freed lies
/// between what stays. False if that was done only a moment ago.
fn give_back() -> bool {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let (now, last) = (now_ms(), LAST.load(Ordering::Relaxed));
    if now < last + 5000 || LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return false;
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: may be called at any time, from any thread.
        unsafe { libc::malloc_trim(0) };
    }
    true
}

/// A world that is generating right now; its working data stays until this is over.
struct Busy {
    id: u64,
    /// Somebody waits until this is over.
    waits: bool,
}

impl Busy {
    fn new(s: &WorldSource) -> Self {
        let mut q = schedule().lock();
        q.waiting += 1;
        let w = q.work(s);
        w.running += 1;
        let new = !std::mem::replace(&mut w.open, true);
        q.open += new as usize;
        if q.open > max_open() && is_crowded() {
            q.close_idle(Duration::ZERO, 1);
        }
        Busy { id: s.id, waits: true }
    }

    /// For a chunk from the queue, which counted it already.
    fn queued(id: u64) -> Self {
        Busy { id, waits: false }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut q = schedule().lock();
        q.waiting -= self.waits as usize;
        let Some(w) = q.worlds.get_mut(&self.id) else { return };
        w.running -= 1;
        if w.running > 0 {
            return;
        }
        w.idle_since = Instant::now();
        if w.source.strong_count() == 0 {
            q.worlds.remove(&self.id);
            q.open -= 1;
        }
        // Somebody may have waited for this one to finish.
        let waiting = q.turn.len().min(pool().current_num_threads());
        drop(q);
        (0..waiting).for_each(|_| pool().spawn(generate_next));
    }
}

/// Chunks one thread may be at. While other threads make what one needs, it goes on with the next.
const AT_ONCE: usize = 3;

/// A chunk from the queue that a thread of the pool has taken.
struct Job {
    source: Arc<WorldSource>,
    chunk: ChunkPos,
    /// `None` if the chunk is there already, or nothing has to be generated.
    plan: Option<Plan>,
    /// Nobody waits for it, see [`WorldSource::generate_ahead`].
    ahead: Option<Arc<Ahead>>,
    /// Dropped last.
    _busy: Busy,
}

impl Job {
    fn next() -> Option<Self> {
        let (source, chunk, _) = { schedule().lock().next() }?;
        let busy = Busy::queued(source.id);
        let plan = if source.known(chunk).is_some() { None } else { source.generator().map(|g| g.plan((chunk.x, chunk.z))) };
        Some(Job { source, chunk, plan, ahead: None, _busy: busy })
    }

    /// One nobody waits for. Those that only have to be written down are done on the way.
    fn next_ahead() -> Option<Self> {
        loop {
            let (source, chunk, order) = { schedule().lock().next_ahead() }?;
            let busy = Busy::queued(source.id);
            let Some(order) = order.filter(|o| !o.failed()) else { continue };
            let world = (source.dim, source.seed, source.level);
            if source.in_map(chunk) || chunk_store::is_kept(world, chunk) {
                order.count(|m| m.there += 1);
            } else if let Some(c) = source.cached(chunk).or_else(|| chunk_store::load(world, chunk).map(Arc::new)) {
                order.keep(&source, chunk, &c);
            } else {
                let plan = source.generator().map(|g| g.plan((chunk.x, chunk.z)));
                return Some(Job { source, chunk, plan, ahead: Some(order), _busy: busy });
            }
        }
    }

    fn advance(&mut self) -> Progress {
        match (&mut self.plan, self.source.generator()) {
            (Some(p), Some(g)) => g.advance(p),
            _ => Progress::Ready,
        }
    }

    fn finish(self) {
        let (s, c) = (&self.source, self.chunk);
        if let Some(order) = &self.ahead {
            // It stays out of the memory: nobody is there.
            if let Some(g) = s.generator() {
                order.keep(s, c, &g.finished(c.x, c.z));
            }
            return;
        }
        let chunk = s.chunk(c);
        s.spawn_structures(c, &chunk);
        s.in_flight.lock().remove(&c);
        if let Some(w) = schedule().lock().worlds.get_mut(&s.id) {
            w.begun.retain(|b| *b != c);
        }
    }
}

/// Work on the chunks of the queue until none is left for this thread.
fn generate_next() {
    generate(Job::next, call_helpers);
}

/// Work on chunks as long as this thread has any, and say whether it had. `alone` is called while the queue is empty.
fn generate(next: fn() -> Option<Job>, alone: fn()) -> bool {
    let mut jobs: Vec<Job> = next().into_iter().collect();
    let any = !jobs.is_empty();
    while !jobs.is_empty() {
        if schedule().lock().turn.is_empty() {
            alone();
        }
        // The one taken first comes first.
        let mut i = 0;
        let progress = loop {
            if i == jobs.len() {
                match (i < AT_ONCE).then(next).flatten() {
                    Some(j) => jobs.push(j),
                    None => break Progress::Waiting,
                }
            }
            match jobs[i].advance() {
                Progress::Waiting => i += 1,
                p => break p,
            }
        };
        match progress {
            Progress::Made => {}
            Progress::Ready => jobs.remove(i).finish(),
            // Nothing else to do.
            Progress::Waiting => {
                if let (Some(p), Some(g)) = (&jobs[0].plan, jobs[0].source.generator()) {
                    g.wait(p);
                }
            }
        }
    }
    any
}

/// Wakes the threads of [`work_ahead`].
static MORE_AHEAD: Condvar = Condvar::new();

/// Threads of their own for what is generated ahead. In the pool, everything else would queue up behind it for hours.
fn start_ahead() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        for i in 0..pool().current_num_threads() {
            let thread = std::thread::Builder::new().name(format!("atomic-ahead-{i}"));
            thread.spawn(work_ahead).expect("failed to spawn a thread");
        }
    });
}

fn work_ahead() {
    // The game comes first where there are not enough processors for everybody.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: only about this thread. If it is not allowed, nothing changes.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 5);
    }
    loop {
        if generate(Job::next_ahead, || {}) {
            continue;
        }
        let mut q = schedule().lock();
        if q.turn_ahead.is_empty() {
            MORE_AHEAD.wait(&mut q);
        } else {
            // Somebody waits for other chunks.
            MORE_AHEAD.wait_for(&mut q, Duration::from_millis(20));
        }
    }
}

/// Threads that help with chunks others have taken.
static HELPERS: AtomicUsize = AtomicUsize::new(0);

/// The queue is empty: let threads without work make parts of the last chunks.
fn call_helpers() {
    let max = pool().current_num_threads() - 1;
    while HELPERS.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < max).then_some(n + 1)).is_ok() {
        pool().spawn(|| {
            help();
            HELPERS.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn help() {
    let Some((source, c)) = ({ schedule().lock().to_help() }) else { return };
    let _busy = Busy::queued(source.id);
    // Gone before the above.
    let s = source;
    let Some(g) = s.generator() else { return };
    let mut plan = g.plan((c.x, c.z));
    // Chunks in the queue come first, and have a thread of their own.
    while schedule().lock().turn.is_empty() {
        match g.advance(&mut plan) {
            Progress::Made => {}
            Progress::Waiting => g.wait(&plan),
            Progress::Ready => return,
        }
    }
}

/// Free working data nobody used for a while. To be called now and then.
pub fn trim_idle() {
    schedule().lock().close_idle(Duration::from_secs(5), usize::MAX);
    if FREED.swap(false, Ordering::Relaxed) {
        pool().spawn(|| {
            if !give_back() {
                FREED.store(true, Ordering::Relaxed);
            }
        });
    }
}

fn registry() -> &'static DashMap<Key, Weak<WorldSource>, FxBuildHasher> {
    static R: OnceLock<DashMap<Key, Weak<WorldSource>, FxBuildHasher>> = OnceLock::new();
    R.get_or_init(DashMap::default)
}

pub struct WorldSource {
    me: Weak<WorldSource>,
    pub dim: DimensionKind,
    pub seed: u64,
    pub level: LevelType,
    solid: bool,
    /// No terrain is generated any more, see [`Self::settled`].
    settled: bool,
    /// The chunks that were there before, and where they come from.
    old: Option<(Land, Arc<WorldSource>)>,
    id: u64,
    generator: OnceLock<Generator>,
    /// Chunks that come from a file. The rest is around them.
    map: Option<Arc<WorldMap>>,
    spawn: OnceLock<BlockPos>,
    /// Chunks queued or running on the generation pool.
    in_flight: Mutex<FxHashSet<ChunkPos>>,
    /// When a tenant last ticked this source, in milliseconds since process start.
    last_used_ms: AtomicU64,
}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

impl WorldSource {
    /// The shared source of a dimension. Cheap: the generator is built on first use.
    pub fn get(dim: DimensionKind, seed: u64, level: LevelType) -> Arc<Self> {
        Self::shared(dim, seed, level, None, false)
    }

    /// Like [`Self::get`] around the chunks of a map.
    pub fn with_map(dim: DimensionKind, seed: u64, level: LevelType, map: Arc<WorldMap>) -> Arc<Self> {
        Self::shared(dim, seed, level, Some(map), false)
    }

    /// A dimension without a generator. What was there before, `land`, stays as it is, also if the server has to make
    /// it again. Everything else is empty in an empty World and flat in all others, whatever the dimension.
    pub fn settled(dim: DimensionKind, seed: u64, level: LevelType, map: Option<Arc<WorldMap>>, land: Land) -> Arc<Self> {
        let generated = level == LevelType::Normal || dim != DimensionKind::Overworld;
        if !generated || land.is_empty() {
            return Self::shared(dim, seed, level, map, true);
        }
        let before = Self::shared(dim, seed, level, map.clone(), false);
        Arc::new_cyclic(|me| {
            let mut s = Self::new(me, dim, seed, level, map, true);
            s.old = Some((land, before));
            s
        })
    }

    fn new(me: &Weak<Self>, dim: DimensionKind, seed: u64, level: LevelType, map: Option<Arc<WorldMap>>, settled: bool) -> Self {
        static IDS: AtomicU64 = AtomicU64::new(1);
        WorldSource {
            me: me.clone(),
            dim,
            seed,
            level,
            solid: false,
            settled,
            old: None,
            id: IDS.fetch_add(1, Ordering::Relaxed),
            generator: OnceLock::new(),
            map,
            spawn: OnceLock::new(),
            in_flight: Mutex::default(),
            last_used_ms: AtomicU64::new(0),
        }
    }

    fn shared(dim: DimensionKind, seed: u64, level: LevelType, map: Option<Arc<WorldMap>>, settled: bool) -> Arc<Self> {
        let key = (dim, seed, level, map.as_ref().map_or(0, |m| m.id), settled);
        let mut e = registry().entry(key).or_default();
        if let Some(s) = e.value().upgrade() {
            return s;
        }
        let s = Arc::new_cyclic(|me| Self::new(me, dim, seed, level, map, settled));
        *e.value_mut() = Arc::downgrade(&s);
        s
    }

    /// Bedrock everywhere: what lies around the few chunks of a scratch world.
    pub fn solid(dim: DimensionKind) -> Arc<Self> {
        static S: OnceLock<[Arc<WorldSource>; 3]> = OnceLock::new();
        let make = |dim| {
            let mut s = Self::new(&Weak::new(), dim, 0, LevelType::Flat, None, false);
            (s.solid, s.id) = (true, 0);
            Arc::new(s)
        };
        let all = S.get_or_init(|| [DimensionKind::Overworld, DimensionKind::TheNether, DimensionKind::TheEnd].map(make));
        all[dim as usize].clone()
    }

    fn is_flat(&self) -> bool {
        // Only the overworld is flat or empty; the other dimensions of such a world generate normally.
        self.solid || self.settled || self.level != LevelType::Normal && self.dim == DimensionKind::Overworld
    }

    /// Where a chunk comes from that was there before no more were generated.
    #[inline]
    fn before(&self, p: ChunkPos) -> Option<&Arc<WorldSource>> {
        self.old.as_ref().filter(|(land, _)| land.has(p)).map(|(_, source)| source)
    }

    /// Whether no terrain is generated here, see [`Self::settled`].
    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Whether some of its terrain was generated, although no more is.
    pub fn has_land(&self) -> bool {
        self.old.is_some()
    }

    fn is_empty(&self) -> bool {
        self.level == LevelType::Empty && !self.solid
    }

    fn has_platform(&self) -> bool {
        self.is_empty() && self.map.is_none() && self.dim == DimensionKind::Overworld
    }

    /// A chunk of a flat or empty dimension, unless it is from the map. They are the same in all Worlds.
    fn plain(&self, p: ChunkPos) -> Option<Arc<BaseChunk>> {
        type Same = [OnceLock<Arc<BaseChunk>>; 3];
        static FLAT: Same = [const { OnceLock::new() }; 3];
        static EMPTY: Same = [const { OnceLock::new() }; 3];
        static SOLID: Same = [const { OnceLock::new() }; 3];
        static PLATFORM: OnceLock<[Arc<BaseChunk>; 4]> = OnceLock::new();
        if !self.is_flat() || self.in_map(p) {
            return None;
        }
        let (interner, dim) = (SectionInterner::global(), self.dim);
        if self.has_platform() && (-1..=0).contains(&p.x) && (-1..=0).contains(&p.z) {
            let corner = |i: usize| Arc::new(BaseChunk::empty(dim, ChunkPos::new((i >> 1) as i32 - 1, (i & 1) as i32 - 1), interner));
            let all = PLATFORM.get_or_init(|| std::array::from_fn(corner));
            return Some(all[((p.x + 1) << 1 | (p.z + 1)) as usize].clone());
        }
        let i = dim as usize;
        let same = match (self.solid, self.is_empty()) {
            (true, _) => SOLID[i].get_or_init(|| Arc::new(BaseChunk::solid(dim, interner))),
            // Far from the platform.
            (_, true) => EMPTY[i].get_or_init(|| Arc::new(BaseChunk::empty(dim, ChunkPos::new(9, 9), interner))),
            _ => FLAT[i].get_or_init(|| Arc::new(BaseChunk::flat(dim, interner))),
        };
        Some(same.clone())
    }

    /// Two chunks with the same one look the same, whichever World they are from.
    pub(crate) fn look(&self, p: ChunkPos) -> (DimensionKind, u64, LevelType, u64, i32, i32) {
        if let Some(before) = self.before(p) {
            return before.look(p);
        }
        if !self.is_flat() || self.in_map(p) {
            return (self.dim, self.seed, self.level, self.map.as_ref().map_or(0, |m| m.id), p.x, p.z);
        }
        // The numbers of maps are small.
        let (level, map) = match (self.solid, self.is_empty()) {
            (true, _) => (LevelType::Flat, u64::MAX),
            (_, true) => (LevelType::Empty, if self.has_platform() { 0 } else { u64::MAX }),
            _ => (LevelType::Flat, 0),
        };
        (self.dim, 0, level, map, p.x, p.z)
    }

    /// Whether nothing of it was ever generated.
    pub fn is_flat_all_over(&self) -> bool {
        self.is_flat() && !self.has_land()
    }

    /// Whether any chunks come from a file.
    pub fn has_map(&self) -> bool {
        self.map.is_some()
    }

    /// Whether a chunk comes from a file.
    pub fn in_map(&self, p: ChunkPos) -> bool {
        self.map.as_ref().is_some_and(|m| m.has(p))
    }

    /// The vanilla generator; `None` for superflat and empty dimensions, and where no terrain is generated any more.
    pub fn generator(&self) -> Option<&Generator> {
        (!self.is_flat()).then(|| self.generator.get_or_init(|| Generator::new(self.dim, self.seed as i64)))
    }

    /// The generator a chunk was made by, which knows the structures there.
    pub fn generator_at(&self, p: ChunkPos) -> Option<&Generator> {
        self.before(p).map_or_else(|| self.generator(), |before| before.generator())
    }

    /// `ChunkGenerator.getSeaLevel`
    pub fn sea_level(&self) -> i32 {
        match self.generator() {
            Some(g) => g.noise.sea_level,
            None if self.has_land() => self.dim.sea_level(),
            None => -63,
        }
    }

    /// Mark this source as used by a ticking tenant, so idle trimming keeps its caches warm.
    #[inline]
    pub fn touch(&self) {
        if let Some((_, before)) = &self.old {
            before.touch();
        }
        self.last_used_ms.store(now_ms(), Ordering::Relaxed);
    }

    fn touched_within(&self, after: Duration) -> bool {
        let last = self.last_used_ms.load(Ordering::Relaxed);
        last != 0 && now_ms().saturating_sub(last) < after.as_millis() as u64
    }

    fn key(&self, p: ChunkPos) -> ChunkKey {
        (self.id, p.x, p.z)
    }

    /// The chunk if it is ready.
    pub fn cached(&self, p: ChunkPos) -> Option<Arc<BaseChunk>> {
        if let Some(before) = self.before(p) {
            return before.cached(p);
        }
        self.plain(p).or_else(|| cache().get(&self.key(p)))
    }

    /// A finished chunk from memory or disk.
    fn known(&self, p: ChunkPos) -> Option<Arc<BaseChunk>> {
        if let Some(before) = self.before(p) {
            return before.known(p);
        }
        if let Some(c) = self.cached(p) {
            return Some(c);
        }
        let key = self.key(p);
        let c = Arc::new(match self.map.as_ref().and_then(|m| m.load(p)) {
            Some(Ok(c)) => c,
            // Not remembered: the file may be back soon.
            Some(Err(_)) => return Some(nothing(self.dim)),
            None => chunk_store::load((self.dim, self.seed, self.level), p)?,
        });
        cache().put(key, c.clone());
        Some(c)
    }

    /// The chunk, generated on the calling thread if needed.
    pub fn chunk(&self, p: ChunkPos) -> Arc<BaseChunk> {
        if let Some(before) = self.before(p) {
            return before.chunk(p);
        }
        if let Some(c) = self.known(p) {
            return c;
        }
        // Everything flat is known.
        let Some(g) = self.generator() else { return nothing(self.dim) };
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
        if let Some(before) = self.before(p) {
            return before.request(p);
        }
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

    /// Generate chunks nobody is at yet and keep them on the disk for good. This happens in the background and whenever
    /// no thread has to make chunks somebody waits for. `done` hears once what became of them, on any thread. Fails at
    /// once where no terrain is generated, or none can be kept.
    pub fn generate_ahead(&self, chunks: Vec<ChunkPos>, done: impl FnOnce(Result<Made, String>) + Send + 'static) -> Result<(), String> {
        if self.is_flat() {
            return Err("No terrain is generated there".into());
        }
        chunk_store::can_keep()?;
        let order = Arc::new(Ahead { _source: self.me.upgrade(), so_far: Mutex::new(Ok(Made::default())), done: Mutex::new(Some(Box::new(done))) });
        if chunks.is_empty() {
            return Ok(());
        }
        {
            let mut q = schedule().lock();
            let w = q.work(self);
            let first = w.ahead.is_empty();
            w.ahead.extend(chunks.into_iter().map(|c| (c, order.clone())));
            if first {
                q.turn_ahead.push_back(self.id);
            }
        }
        MORE_AHEAD.notify_all();
        start_ahead();
        Ok(())
    }

    /// Structures with mobs of their own that touch a chunk. Waits for them, unlike [`Self::spawn_structures_now`].
    fn spawn_structures(&self, p: ChunkPos, c: &BaseChunk) -> Option<Arc<References>> {
        if let Some(before) = self.before(p) {
            return before.spawn_structures(p, c);
        }
        let g = self.generator()?;
        Some(c.spawning.structures.get_or_init(|| g.spawn_references(p.x, p.z)).clone())
    }

    /// The same for the simulation: `None` until they are known, see [`Live`].
    pub(crate) fn spawn_structures_now(&self, p: ChunkPos, c: &Arc<BaseChunk>) -> Option<Arc<References>> {
        if let Some(before) = self.before(p) {
            return before.spawn_structures_now(p, c);
        }
        static NONE: OnceLock<Arc<References>> = OnceLock::new();
        if let Some(s) = c.spawning.structures.get() {
            return Some(s.clone());
        }
        // The stand-in for what a file does not give is the same everywhere.
        if self.is_flat() || Arc::ptr_eq(c, &nothing(self.dim)) {
            return Some(NONE.get_or_init(Arc::default).clone());
        }
        if !Live::is_on() {
            return self.spawn_structures(p, c);
        }
        if !c.spawning.asked.swap(true, Ordering::Relaxed) {
            if let (Some(me), c) = (self.me.upgrade(), c.clone()) {
                pool().spawn(move || drop(me.spawn_structures(p, &c)));
            }
        }
        None
    }

    /// How many chunks are being generated or read in the background, or wait for it.
    pub fn asked_for(&self) -> usize {
        self.in_flight.lock().len() + self.old.as_ref().map_or(0, |(_, before)| before.asked_for())
    }

    /// Generate several chunks in parallel and wait for them.
    pub fn chunks(&self, list: &[ChunkPos]) -> Vec<Arc<BaseChunk>> {
        use rayon::prelude::*;
        if let Some((land, before)) = &self.old {
            let there: Vec<ChunkPos> = list.iter().copied().filter(|p| land.has(*p)).collect();
            let mut there = before.chunks(&there).into_iter();
            return list.iter().map(|p| land.has(*p).then(|| there.next()).flatten().unwrap_or_else(|| self.chunk(*p))).collect();
        }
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

    /// Generate those of many chunks that are neither in memory nor on disk, and wait for them.
    pub fn make(&self, chunks: impl IntoIterator<Item = (i32, i32)>) {
        /// Side of the areas made in one go. Small, because others who ask for a chunk wait for one.
        const AREA: i32 = 8;
        /// Areas are made in blocks of this many chunks. A chunk looks at the terrain up to 7 chunks
        /// away, which is made only once while a whole block fits the caches, see [`Generator::roomy`].
        const BLOCK: i32 = 32;
        let _roomy = self.generator().map(|g| g.roomy());
        let mut areas = BTreeMap::<[i32; 4], Vec<ChunkPos>>::new();
        for (x, z) in chunks {
            let at = [x.div_euclid(BLOCK), z.div_euclid(BLOCK), x.div_euclid(AREA), z.div_euclid(AREA)];
            areas.entry(at).or_default().push(ChunkPos::new(x, z));
        }
        for area in areas.values() {
            self.chunks(area);
        }
    }

    /// Free the generator's working caches (finished chunks stay in the process wide cache).
    pub fn trim(&self) {
        if let Some(g) = self.generator.get() {
            g.trim();
        }
    }

    /// Free heavy terrain caches while keeping structure starts and spawn references warm.
    pub fn trim_caches(&self) {
        if let Some(g) = self.generator.get() {
            g.trim_caches();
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
        if let Some((_, before)) = &self.old {
            return before.spawn();
        }
        if let Some(p) = self.spawn.get() {
            return *p;
        }
        // Not under the lock of the cell: while terrain is made, a thread of another pool goes on
        // with other jobs of its own, and those may ask the same.
        let world = (self.dim, self.seed, self.level);
        let p = if self.is_flat() || self.map.is_some() {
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
            if self.is_empty() && self.is_flat() && self.map.is_none() {
                return BlockPos::new(0, PLATFORM_Y + 1, 0);
            }
            let centre = match self.generator() {
                Some(g) if self.dim == DimensionKind::Overworld => {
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
    dim: DimensionKind,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_threads_can_make_room_at_once() {
        let cache = ChunkCache { map: DashMap::default(), clock: AtomicU32::new(0), max: AtomicUsize::new(256) };
        let chunk = Arc::new(BaseChunk::empty(DimensionKind::Overworld, ChunkPos::new(9, 9), SectionInterner::global()));
        std::thread::scope(|s| {
            for t in 0..8 {
                let (cache, chunk) = (&cache, &chunk);
                s.spawn(move || (0..5000).for_each(|x| cache.put((0, t, x), chunk.clone())));
            }
        });
        assert!(cache.map.len() <= 2 * 256);
    }

    #[test]
    fn what_was_generated_stays_and_the_rest_is_flat() {
        use DimensionKind::*;
        let seed = 0x5E77_1ED;
        let (here, there) = (ChunkPos::new(-3, 40), ChunkPos::new(-2, 40));
        let mut land = Land::default();
        land.insert(here);
        assert!(land.has(here) && !land.has(there) && !land.is_empty());
        let mut again = Land::default();
        land.maps().iter().for_each(|(x, z, bits)| again.insert_map(*x, *z, bits));
        assert_eq!(land, again);

        let before = WorldSource::get(TheNether, seed, LevelType::Normal);
        let settled = WorldSource::settled(TheNether, seed, LevelType::Normal, None, land.clone());
        assert!(Arc::ptr_eq(&settled.chunk(here), &before.chunk(here)));
        assert_eq!(settled.look(here), before.look(here));
        assert_ne!(settled.look(there), before.look(there));
        assert!(settled.generator().is_none() && settled.generator_at(there).is_none() && settled.generator_at(here).is_some());
        assert!(settled.has_land() && settled.sea_level() == TheNether.sea_level());
        let all = settled.chunks(&[there, here, there]);
        assert!(Arc::ptr_eq(&all[1], &before.chunk(here)) && Arc::ptr_eq(&all[0], &all[2]));
        assert!(all[0].heights.world_surface.iter().all(|y| *y == 4));

        // Nothing of an overworld that is flat anyway has to be remembered.
        let flat = WorldSource::settled(Overworld, seed, LevelType::Flat, None, land);
        assert!(!flat.has_land() && Arc::ptr_eq(&flat, &WorldSource::settled(Overworld, seed, LevelType::Flat, None, Land::default())));
        // The other dimensions of an empty World are empty as well, and no seed makes a difference.
        let empty = |seed| WorldSource::settled(TheEnd, seed, LevelType::Empty, None, Land::default());
        assert!(is_empty_section(&empty(1).chunk(ChunkPos::new(0, 0)).sections[0]));
        assert!(Arc::ptr_eq(&empty(1).chunk(here), &empty(2).chunk(there)));
        assert_eq!(empty(1).look(here), empty(2).look(here));
    }

    /// Chunks from the queue, which several threads make together, are those one thread makes alone.
    #[test]
    fn the_queue_makes_the_same_chunks() {
        let seed = 0x9E3_1ABE;
        // Next to the origin, where decorations wait for earlier ones, and far from it.
        for dim in [DimensionKind::Overworld, DimensionKind::TheNether] {
            for from in [(7, -2), (-700, 900)] {
                let s = WorldSource::get(dim, seed, LevelType::Normal);
                let all: Vec<ChunkPos> = (0..6).map(|i| ChunkPos::new(from.0 + i % 3, from.1 + i / 3)).collect();
                let start = Instant::now();
                while all.iter().filter(|c| s.request(**c).is_none()).count() > 0 {
                    assert!(start.elapsed() < Duration::from_secs(600), "the queue stands still");
                    std::thread::sleep(Duration::from_millis(5));
                }
                let alone = Generator::new(dim, seed as i64);
                for c in &all {
                    let (a, b) = (s.chunk(*c), alone.finished(c.x, c.z));
                    assert!((0..dim.height() as usize * 256).all(|i| {
                        let (x, y, z) = (i & 15, i >> 8, i >> 4 & 15);
                        a.get(x, y, z) == b.get(x, y, z)
                    }));
                }
            }
        }
        let q = schedule().lock();
        assert!(q.worlds.values().all(|w| w.begun.len() <= pool().current_num_threads() * AT_ONCE));
    }
}

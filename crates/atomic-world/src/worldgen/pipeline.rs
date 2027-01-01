//! Chunk generation stages.

use super::biome;
use super::carver::{Carver, Target};
use super::density::{Graph, Lanes};
use super::feature::{features_per_step, Registry};
use super::noise_chunk::{Beard, NoiseChunk, NoiseState};
use super::proto::{Carved, Column, Proto, ProtoBlockEntity, ProtoEntity};
use super::random::{PositionalRandom, RandomSource, WorldgenRandom};
use super::region::{Decoration, Region};
use super::settle::{settle, Raw};
use super::structure::beard::Beardifier;
use super::structure::{Placing, References, Structures};
use super::template::BoundingBox;
use crate::lighting::ChunkLight;
use crate::section::SectionInterner;
use crate::source::BaseChunk;
use crate::DimensionKind;
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// While this exists, the caches of a generator hold [`ROOM`] times as much.
pub struct Roomy<'a>(&'a Generator);

/// Enough for the surroundings of 32x32 chunks. Takes about 1 GB in the overworld.
const ROOM: usize = 4;

impl Drop for Roomy<'_> {
    fn drop(&mut self) {
        let mut n = self.0.roomy.lock();
        *n -= 1;
        if *n == 0 {
            self.0.set_room(1);
        }
    }
}

/// Immutable generator of one (dimension, seed), shared by every tenant using that seed.
pub struct Generator {
    pub noise: NoiseState,
    carvers: FxHashMap<&'static str, Carver>,
    biome_cache: Shared<Arc<[u8]>>,
    /// Biome of the lowest corner of a chunk, which decides the carvers starting there.
    corner_biomes: Mutex<FxHashMap<(i32, i32), u8>>,
    terrain_cache: Shared<Arc<Carved>>,
    reference_cache: Shared<Arc<References>>,
    decoration_cache: Shared<Arc<Decoration>>,
    /// Decorated chunks waiting for their neighbours to settle.
    raw_cache: Shared<Arc<Raw>>,
    settle_cache: Shared<Arc<[(BlockPos, u16)]>>,
    spawn_chunk: OnceLock<(i32, i32)>,
    /// How many [`Roomy`] there are.
    roomy: Mutex<usize>,
    /// Placed features per step in global index order.
    pub steps: Vec<Vec<&'static str>>,
    /// `worldgen_region_random`
    pub region_random: PositionalRandom,
    pub structures: Structures,
}

/// The chunks whose steps others need, see [`Generator::needs`].
struct Needs {
    carved: Vec<(i32, i32)>,
    /// In the order they decorate.
    decorated: Vec<(i32, i32)>,
    raws: Vec<(i32, i32)>,
    settled: Vec<(i32, i32)>,
}

#[derive(Clone, Copy)]
enum Kind {
    Carved,
    Decoration,
    Raw,
    Settled,
}

/// The steps on the way to one finished chunk. Several threads may each have a plan for the same chunk or for
/// neighbours: every step is made once.
pub struct Plan {
    /// What is not known to be there, the steps that others need first.
    left: [(Kind, Vec<(i32, i32)>); 4],
}

/// What [`Generator::advance`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Made,
    /// Other threads make what has to come next.
    Waiting,
    /// [`Generator::finished`] finds everything it needs.
    Ready,
}

/// A chunk with its features, before its first ticks.
struct Decorated {
    column: Column,
    block_entities: Vec<ProtoBlockEntity>,
    entities: Vec<ProtoEntity>,
    post_process: Vec<BlockPos>,
    fluid_ticks: Vec<(BlockPos, u16)>,
    block_ticks: Vec<(BlockPos, u16, u32)>,
}

/// Chunks up to `r` away, x major.
fn around(c: (i32, i32), r: i32) -> impl Iterator<Item = (i32, i32)> {
    (-r..=r).flat_map(move |x| (-r..=r).map(move |z| (c.0 + x, c.1 + z)))
}

/// `(position, state, feature)`
pub type TraceEntry = (BlockPos, u16, &'static str);

/// Biomes of the chunks around one chunk.
struct BiomeRegion<'a> {
    source: &'a Generator,
    chunks: FxHashMap<(i32, i32), Arc<[u8]>>,
    /// Last zoom cell and its biome if uniform.
    last: Option<((i32, i32, i32), Option<u8>)>,
}

impl BiomeRegion<'_> {
    fn quart(&mut self, qx: i32, qy: i32, qz: i32) -> u8 {
        let dim = self.source.noise.dim;
        let y = (qy - (dim.min_y() >> 2)).clamp(0, (dim.height() >> 2) - 1);
        let key = (qx >> 2, qz >> 2);
        let c = self.chunks.entry(key).or_insert_with(|| self.source.biomes(key.0, key.1));
        c[((y << 4) | ((qz & 3) << 2) | (qx & 3)) as usize]
    }

    fn block(&mut self, p: BlockPos) -> u8 {
        let cell = biome::zoom_cell(p);
        let uniform = match self.last {
            Some((c, u)) if c == cell => u,
            _ => {
                let u = biome::uniform_cell(cell, |x, y, z| self.quart(x, y, z));
                self.last = Some((cell, u));
                u
            }
        };
        if let Some(b) = uniform {
            return b;
        }
        let (x, y, z) = biome::zoom(self.source.noise.zoom_seed, p);
        self.quart(x, y, z)
    }
}

/// Bound of the per-generator biome cache (1.5 KB per overworld chunk).
const BIOME_CACHE: usize = 2048;
/// Bound of the carved chunk cache (10 to 15 KB per overworld chunk). The 3x3 chunks somebody
/// lands on look at the 17x17 around them.
const TERRAIN_CACHE: usize = 640;
const CORNER_CACHE: usize = 32_768;
const DECORATION_CACHE: usize = 1024;
/// Order in which Paper's chunk system decorates the 5x5 chunks around a loading player
/// (`[z][x]`): its search iteration for the inner nine, then as their neighbours get ready.
const LOAD_ORDER: [[i32; 5]; 5] =
    [[21, 10, 16, 11, 22], [12, 8, 2, 9, 20], [17, 4, 0, 3, 19], [18, 6, 1, 5, 15], [23, 13, 7, 14, 24]];
/// Chunks around the origin decorate from the inside out.
const ORIGIN_RADIUS: i64 = 8;
/// Farther out, the turn of a chunk in each 2x2 chunks (`[x & 1][z & 1]`). Chunks with the same turn are two apart and
/// do not see each other, so nobody needs a chain of more than four, and all players get the same world.
const TURNS: [[i64; 2]; 2] = [[1, 2], [0, 3]];

/// Squared distance of a chunk from the origin. From 46,341 chunks on it does not fit into an i32.
fn from_origin2(c: (i32, i32)) -> i64 {
    let (x, z) = (c.0 as i64, c.1 as i64);
    x * x + z * z
}

fn is_near_origin(c: (i32, i32)) -> bool {
    from_origin2(c) <= ORIGIN_RADIUS * ORIGIN_RADIUS
}

/// How long the working data of land is kept once nothing asks for it, if there is room.
const KEEP: Duration = Duration::from_secs(15);

/// What the caches of one kind hold in all generators together.
///
/// Each may hold `max` values at any time. Several players who explore one world need more, and
/// would otherwise make everybody's surroundings again and again: a chunk looks at the terrain up
/// to 7 chunks away. So a cache may take what the others leave of the room for
/// [`crate::source::max_open`] of them, for as long as it uses it.
struct Pool {
    held: AtomicUsize,
}

impl Pool {
    const fn new() -> Self {
        Pool { held: AtomicUsize::new(0) }
    }

    fn is_full(&self, max: usize) -> bool {
        self.held.load(Ordering::Relaxed) >= max * crate::source::max_open()
    }
}

static BIOMES: Pool = Pool::new();
static TERRAIN: Pool = Pool::new();
static REFERENCES: Pool = Pool::new();
static DECORATIONS: Pool = Pool::new();
static RAWS: Pool = Pool::new();
static SETTLED: Pool = Pool::new();

/// Whether one more world would have to share the room for terrain with those that generate now.
pub(crate) fn is_crowded() -> bool {
    TERRAIN.is_full(TERRAIN_CACHE * 3 / 4)
}

/// Cache of values several threads may ask for at the same time: the first one computes, the
/// others wait for it.
struct Shared<T> {
    map: Mutex<SharedMap<T>>,
    max: usize,
    /// How many times `max` it may hold for now.
    room: AtomicUsize,
    pool: &'static Pool,
}

struct SharedMap<T> {
    cells: FxHashMap<(i32, i32), Cell<T>>,
    clock: u32,
    /// Number of values that makes it worth looking for old ones again.
    sweep_at: usize,
}

struct Cell<T> {
    /// Clock value of the last use, and when that was.
    used: u32,
    at: Instant,
    value: Arc<OnceLock<T>>,
}

impl<T> SharedMap<T> {
    /// Drop all but the `n` most recently used.
    fn keep(&mut self, n: usize) {
        if self.cells.len() <= n {
            return;
        }
        let now = self.clock;
        let mut ages: Vec<u32> = self.cells.values().map(|c| now.wrapping_sub(c.used)).collect();
        let (_, limit, _) = ages.select_nth_unstable(n);
        let limit = *limit;
        self.cells.retain(|_, c| now.wrapping_sub(c.used) < limit);
    }
}

/// What became of a value somebody would like to have, without waiting for it.
enum Attempt {
    /// It is there, and was before.
    There,
    Made,
    /// Another thread is making it.
    Busy,
}

impl<T: Clone> Shared<T> {
    fn new(max: usize, pool: &'static Pool) -> Self {
        let map = SharedMap { cells: FxHashMap::default(), clock: 0, sweep_at: 0 };
        Shared { map: Mutex::new(map), max, room: AtomicUsize::new(1), pool }
    }

    fn get(&self, key: (i32, i32), make: impl FnOnce() -> T) -> T {
        self.cell(key).0.get_or_init(make).clone()
    }

    /// Make a value unless it is there or another thread makes it.
    fn attempt(&self, key: (i32, i32), make: impl FnOnce() -> T) -> Attempt {
        let (cell, new) = self.cell(key);
        if new {
            cell.get_or_init(make);
            Attempt::Made
        } else if cell.get().is_some() {
            Attempt::There
        } else {
            Attempt::Busy
        }
    }

    fn has(&self, key: (i32, i32)) -> bool {
        self.map.lock().cells.get(&key).is_some_and(|c| c.value.get().is_some())
    }

    /// The place of a value, and whether nobody asked for it before. Who gets a new one has to fill it.
    fn cell(&self, key: (i32, i32)) -> (Arc<OnceLock<T>>, bool) {
        let mut m = self.map.lock();
        m.clock = m.clock.wrapping_add(1);
        let (used, at) = (m.clock, Instant::now());
        if let Some(c) = m.cells.get_mut(&key) {
            (c.used, c.at) = (used, at);
            return (c.value.clone(), false);
        }
        self.make_room(&mut m, at);
        let value = Arc::<OnceLock<T>>::default();
        m.cells.insert(key, Cell { used, at, value: value.clone() });
        self.pool.held.fetch_add(1, Ordering::Relaxed);
        (value, true)
    }

    /// Before another value comes in.
    fn make_room(&self, m: &mut SharedMap<T>, now: Instant) {
        let (own, before) = (self.max * self.room.load(Ordering::Relaxed), m.cells.len());
        if before < own {
            return;
        }
        let full = self.pool.is_full(self.max);
        if !full && before < m.sweep_at {
            return;
        }
        if full {
            // Drop the least recently used quarter.
            m.keep(before * 3 / 4);
        } else {
            m.cells.retain(|_, c| now.duration_since(c.at) < KEEP);
            m.sweep_at = m.cells.len() + self.max / 4;
        }
        self.dropped(before, m);
    }

    fn dropped(&self, before: usize, m: &SharedMap<T>) {
        self.pool.held.fetch_sub(before - m.cells.len(), Ordering::Relaxed);
    }

    fn clear(&self) {
        let mut m = self.map.lock();
        let before = m.cells.len();
        m.cells.clear();
        self.dropped(before, &m);
    }

    /// Hold up to `room` times as much from now on.
    fn set_room(&self, room: usize) {
        self.room.store(room, Ordering::Relaxed);
        let mut m = self.map.lock();
        let before = m.cells.len();
        m.keep(self.max * room);
        self.dropped(before, &m);
    }
}

impl<T> Drop for Shared<T> {
    fn drop(&mut self) {
        self.pool.held.fetch_sub(self.map.get_mut().cells.len(), Ordering::Relaxed);
    }
}

impl Generator {
    pub fn new(dim: DimensionKind, seed: i64) -> Self {
        Self::with_structures(dim, seed, true)
    }

    pub fn with_structures(dim: DimensionKind, seed: i64, structures: bool) -> Self {
        let noise = NoiseState::new(dim, seed);
        let mut carvers = FxHashMap::default();
        for name in ["cave", "cave_extra_underground", "canyon", "nether_cave"] {
            carvers.insert(name, Carver::parse(name, noise.min_y, noise.height));
        }
        let name = if dim == DimensionKind::Overworld { "overworld" } else { "nether" };
        let steps = features_per_step(&noise.biomes.possible(name));
        let structures = Structures::new(&noise, structures);
        let region_random = noise.random.from_hash_of("minecraft:worldgen_region_random").fork_positional();
        Generator {
            noise,
            carvers,
            biome_cache: Shared::new(BIOME_CACHE, &BIOMES),
            corner_biomes: Mutex::default(),
            terrain_cache: Shared::new(TERRAIN_CACHE, &TERRAIN),
            reference_cache: Shared::new(BIOME_CACHE, &REFERENCES),
            decoration_cache: Shared::new(DECORATION_CACHE, &DECORATIONS),
            raw_cache: Shared::new(TERRAIN_CACHE, &RAWS),
            settle_cache: Shared::new(DECORATION_CACHE, &SETTLED),
            spawn_chunk: OnceLock::new(),
            roomy: Mutex::new(0),
            steps,
            region_random,
            structures,
        }
    }

    /// Quart biomes of a chunk (`[y][z][x]`), cached.
    pub fn biomes(&self, cx: i32, cz: i32) -> Arc<[u8]> {
        self.biome_cache
            .get((cx, cz), || with_lanes(&self.noise.graph, |l| self.noise.fill_biomes(l, cx, cz)).into())
    }

    /// Room for the surroundings of many chunks at once, until the result is dropped.
    pub fn roomy(&self) -> Roomy<'_> {
        let mut n = self.roomy.lock();
        *n += 1;
        self.set_room(ROOM);
        Roomy(self)
    }

    fn set_room(&self, room: usize) {
        self.biome_cache.set_room(room);
        self.terrain_cache.set_room(room);
        self.reference_cache.set_room(room);
        self.decoration_cache.set_room(room);
        self.raw_cache.set_room(room);
        self.settle_cache.set_room(room);
    }

    /// Drop all working caches.
    pub fn trim(&self) {
        self.trim_caches();
        self.reference_cache.clear();
        self.structures.trim();
    }

    /// Drop heavy terrain/decoration caches but keep structure starts and spawn references.
    pub fn trim_caches(&self) {
        self.biome_cache.clear();
        self.terrain_cache.clear();
        self.decoration_cache.clear();
        self.raw_cache.clear();
        self.settle_cache.clear();
        self.corner_biomes.lock().clear();
        self.noise.trim();
    }

    /// Everything before features: biomes, noise, surface and carvers.
    pub fn terrain(&self, cx: i32, cz: i32, beard: Option<&dyn Beard>, stage: Stage) -> Proto {
        let st = &self.noise;
        let mut chunk = Proto::new(st.dim, cx, cz);
        let mut nc = NoiseChunk::new(st, cx, cz);
        chunk.biomes = self.biomes(cx, cz).to_vec();
        nc.fill(&mut chunk, beard);
        if stage == Stage::Noise {
            return chunk;
        }
        let mut region = BiomeRegion { source: self, chunks: FxHashMap::default(), last: None };
        st.surface.build(&mut nc, &mut chunk, &mut |p| region.block(p));
        if stage == Stage::Surface {
            return chunk;
        }
        self.carve(&mut chunk, &mut nc, &mut region);
        chunk
    }

    /// Carved chunk with all heightmaps primed, cached.
    pub fn carved(&self, cx: i32, cz: i32) -> Arc<Carved> {
        self.terrain_cache.get((cx, cz), || self.make_carved(cx, cz))
    }

    fn make_carved(&self, cx: i32, cz: i32) -> Arc<Carved> {
        let beard = Beardifier::new(&self.references(cx, cz), cx, cz);
        let mut c = self.terrain(cx, cz, Some(&beard), Stage::Carvers);
        c.prime_final_heightmaps();
        Arc::new(Carved::new(c))
    }

    /// Structure starts touching a chunk.
    pub fn references(&self, cx: i32, cz: i32) -> Arc<References> {
        self.reference_cache.get((cx, cz), || Arc::new(self.structures.references(self, cx, cz)))
    }

    /// Structure starts touching a chunk that override natural spawns.
    pub fn spawn_references(&self, cx: i32, cz: i32) -> Arc<References> {
        Arc::new(self.structures.spawn_references(self, cx, cz))
    }

    /// Order in which chunks decorate. Features read what earlier chunks wrote, so the order
    /// shows in the blocks. In vanilla it is the order of loading: first the chunks around the
    /// world spawn, then rings around whoever explores. Here every chunk has a fixed place, so a
    /// seed always gives the same world: first as if one player walked outwards from the origin,
    /// then in [`TURNS`], because the walk would need a chain of chunks back to the origin.
    pub fn order(&self, c: (i32, i32)) -> [i64; 5] {
        let near = |x: i32, z: i32| (x.abs().max(z.abs()) <= 2).then(|| LOAD_ORDER[(z + 2) as usize][(x + 2) as usize] as i64);
        if self.noise.dim == DimensionKind::Overworld {
            let s = self.spawn_chunk();
            if let Some(i) = near(c.0 - s.0, c.1 - s.1) {
                return [0, i, 0, 0, 0];
            }
        }
        match near(c.0, c.1) {
            Some(i) => [1, i, 0, 0, 0],
            None if !is_near_origin(c) => {
                [3, TURNS[(c.0 & 1) as usize][(c.1 & 1) as usize], from_origin2(c), c.1 as i64, c.0 as i64]
            }
            None => [2, from_origin2(c), c.0.abs() as i64, c.1 as i64, c.0 as i64],
        }
    }

    /// Chunk the search for a world spawn starts in.
    pub fn spawn_chunk(&self) -> (i32, i32) {
        *self.spawn_chunk.get_or_init(|| {
            if self.noise.dim != DimensionKind::Overworld {
                return (0, 0);
            }
            let (x, z) = self.noise.find_spawn_position();
            (x >> 4, z >> 4)
        })
    }

    /// `ChunkGenerator.applyBiomeDecoration` of one chunk on top of the chunks before it.
    pub fn decoration(&self, cx: i32, cz: i32) -> Arc<Decoration> {
        self.decoration_cache.get((cx, cz), || self.make_decoration(cx, cz))
    }

    fn make_decoration(&self, cx: i32, cz: i32) -> Arc<Decoration> {
        let mut region = Region::new(self, cx, cz, &self.carved_around(cx, cz));
        for (x, z) in self.earlier((cx, cz)) {
            region.preload(&self.decoration(x, z));
        }
        self.decorate(&mut region, cx, cz);
        Arc::new(region.into_decoration())
    }

    /// Chunks that decorate before one and that it sees, in their order. Those that take turns only see the chunks
    /// next to them: hardly any decoration meets one of a chunk two away.
    fn earlier(&self, c: (i32, i32)) -> Vec<(i32, i32)> {
        let me = self.order(c);
        let next_to = |e: (i32, i32)| (e.0 - c.0).abs() <= 1 && (e.1 - c.1).abs() <= 1;
        let mut l: Vec<_> = around(c, 2).map(|e| (self.order(e), e)).collect();
        l.retain(|(o, e)| *o < me && (o[0] < 3 || next_to(*e)));
        l.sort_unstable();
        l.into_iter().map(|(_, e)| e).collect()
    }

    fn carved_around(&self, cx: i32, cz: i32) -> Vec<Arc<Carved>> {
        around((cx, cz), 1).map(|(x, z)| self.carved(x, z)).collect()
    }

    /// Decorate one chunk against explicit neighbour chunks (diagnostics, order experiments).
    pub fn decorate_with(&self, cx: i32, cz: i32, chunks: &[Arc<Carved>], trace: bool) -> (Decoration, Vec<TraceEntry>) {
        let mut region = Region::new(self, cx, cz, chunks);
        region.trace = trace.then(Vec::new);
        self.decorate(&mut region, cx, cz);
        let t = region.trace.take().unwrap_or_default();
        (region.into_decoration(), t)
    }

    /// Every block write of decorating a chunk with the feature that made it (diagnostics).
    pub fn trace(&self, cx: i32, cz: i32) -> Vec<TraceEntry> {
        let mut region = Region::new(self, cx, cz, &self.carved_around(cx, cz));
        region.trace = Some(Vec::new());
        self.decorate(&mut region, cx, cz);
        region.trace.unwrap()
    }

    fn decorate(&self, l: &mut Region, cx: i32, cz: i32) {
        let origin = BlockPos::new(cx * 16, self.noise.dim.min_y(), cz * 16);
        let mut r = WorldgenRandom::xoroshiro(0);
        let seed = r.set_decoration_seed(self.noise.seed, origin.x, origin.z);
        let mut present = 0u128;
        for x in -1..=1 {
            for z in -1..=1 {
                for b in self.biomes(cx + x, cz + z).iter() {
                    present |= 1 << b;
                }
            }
        }
        let registry = Registry::of(self.noise.dim);
        let refs = self.references(cx, cz);
        let area = BoundingBox::new(
            origin.x,
            origin.y + 1,
            origin.z,
            origin.x + 15,
            origin.y + self.noise.dim.height() - 1,
            origin.z + 15,
        );
        let none = Vec::new();
        for step in 0..self.steps.len().max(11) {
            for (def, starts) in refs.iter().filter(|r| r.0.step == step) {
                l.current = def.name;
                r.set_feature_seed(seed, def.index, step as i32);
                for s in starts {
                    s.place(&mut Placing {
                        l: &mut *l,
                        r: &mut r,
                        area,
                        cx,
                        cz,
                        pivot: origin,
                        source: self,
                        def,
                        start: (s.cx, s.cz),
                    });
                }
            }
            let features = self.steps.get(step).unwrap_or(&none);
            for (i, name) in features.iter().enumerate() {
                let used = (0..biome::BIOME_COUNT as u8).any(|b| {
                    present >> b & 1 != 0 && biome::info(b).features.get(step).is_some_and(|f| f.contains(name))
                });
                if used {
                    l.current = name;
                    r.set_feature_seed(seed, i as i32, step as i32);
                    registry.placed(name).place(l, &mut r, origin, Some(name));
                }
            }
        }
    }

    /// Fully decorated chunk: the carved chunk plus the writes of its 3x3 neighbourhood.
    fn decorated(&self, cx: i32, cz: i32) -> Decorated {
        let carved = self.carved(cx, cz);
        let mut c = Decorated {
            column: carved.column(),
            block_entities: Vec::new(),
            entities: Vec::new(),
            post_process: carved.post_process.clone(),
            fluid_ticks: carved.fluid_ticks.clone(),
            block_ticks: carved.block_ticks.clone(),
        };
        let min_y = self.noise.dim.min_y();
        let mine = |p: &BlockPos| p.x >> 4 == cx && p.z >> 4 == cz;
        let mut near: Vec<(i32, i32)> = around((cx, cz), 1).collect();
        near.sort_unstable_by_key(|c| self.order(*c));
        for (x, z) in near {
            let d = self.decoration(x, z);
            for (p, st) in d.blocks.iter().filter(|b| mine(&b.0)) {
                c.column.set(((p.y - min_y) << 8 | (p.z & 15) << 4 | p.x & 15) as usize, st);
                if !c.block_entities.is_empty() {
                    c.block_entities.retain(|b| b.pos != p);
                }
            }
            c.block_entities.extend(d.block_entities.iter().filter(|b| mine(&b.pos)).cloned());
            c.entities.extend(
                d.entities.iter().filter(|e| (e.pos[0].floor() as i32) >> 4 == cx && (e.pos[2].floor() as i32) >> 4 == cz).cloned(),
            );
            c.post_process.extend(d.post_process.iter().filter(|p| mine(p)));
            c.fluid_ticks.extend(d.fluid_ticks.iter().filter(|t| mine(&t.0)));
            c.block_ticks.extend(d.block_ticks.iter().filter(|t| mine(&t.0)));
        }
        c
    }

    /// The decorated chunk in one piece (diagnostics).
    pub fn chunk(&self, cx: i32, cz: i32) -> Proto {
        let d = self.decorated(cx, cz);
        let mut c = Proto::new(self.noise.dim, cx, cz);
        c.blocks = d.column.sections.iter().flat_map(|s| s.iter().copied()).collect();
        c.heights = d.column.heights;
        c.biomes = self.biomes(cx, cz).to_vec();
        c.final_heightmaps = true;
        (c.block_entities, c.entities, c.post_process) = (d.block_entities, d.entities, d.post_process);
        (c.fluid_ticks, c.block_ticks) = (d.fluid_ticks, d.block_ticks);
        c
    }

    pub(super) fn raw(&self, cx: i32, cz: i32) -> Arc<Raw> {
        self.raw_cache.get((cx, cz), || self.make_raw(cx, cz))
    }

    fn make_raw(&self, cx: i32, cz: i32) -> Arc<Raw> {
        let d = self.decorated(cx, cz);
        let (min_y, biomes) = (self.noise.dim.min_y(), self.biomes(cx, cz));
        let base = BaseChunk::assemble(min_y, &d.column, &biomes, d.block_entities, d.entities, SectionInterner::global());
        Arc::new(Raw {
            base: Arc::new(base),
            post_process: d.post_process,
            block_ticks: d.block_ticks,
            fluid_ticks: d.fluid_ticks,
        })
    }

    /// What the first updates of a chunk change, cached.
    fn settled(&self, cx: i32, cz: i32) -> Arc<[(BlockPos, u16)]> {
        self.settle_cache.get((cx, cz), || self.make_settled(cx, cz))
    }

    fn make_settled(&self, cx: i32, cz: i32) -> Arc<[(BlockPos, u16)]> {
        let near: Vec<Arc<Raw>> = around((cx, cz), 1).map(|(x, z)| self.raw(x, z)).collect();
        settle(self, cx, cz, &near).into()
    }

    /// Every step the finished chunks need.
    fn needs(&self, targets: &[(i32, i32)]) -> Needs {
        type Set = rustc_hash::FxHashSet<(i32, i32)>;
        let grow = |s: &Set, r: i32| -> Set { s.iter().flat_map(|c| around(*c, r)).collect() };
        let settled = grow(&targets.iter().copied().collect(), 2);
        let raws = grow(&settled, 1);
        // Decorations see earlier ones, and those see still earlier ones.
        let mut decorated = grow(&raws, 1);
        let mut open: Vec<(i32, i32)> = decorated.iter().copied().collect();
        while let Some(c) = open.pop() {
            open.extend(self.earlier(c).into_iter().filter(|e| decorated.insert(*e)));
        }
        let carved = grow(&decorated, 1);
        let mut decorated: Vec<_> = decorated.into_iter().collect();
        decorated.sort_by_cached_key(|c| self.order(*c));
        let list = |s: Set| s.into_iter().collect();
        Needs { carved: list(carved), decorated, raws: list(raws), settled: list(settled) }
    }

    /// Everything the finished chunks need, computed on all threads of the current pool: one
    /// chunk alone looks at so many others that waiting for them one by one takes long.
    pub fn prepare(&self, targets: &[(i32, i32)]) {
        use rayon::prelude::*;
        let Needs { carved, decorated, raws, .. } = self.needs(targets);
        carved.par_iter().with_max_len(1).for_each(|c| drop(self.carved(c.0, c.1)));
        // Each in turn takes the next in order, so nobody waits long for an earlier one.
        let next = std::sync::atomic::AtomicUsize::new(0);
        rayon::scope(|s| {
            for _ in 0..rayon::current_num_threads() {
                s.spawn(|_| {
                    while let Some(c) = decorated.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        self.decoration(c.0, c.1);
                    }
                });
            }
        });
        raws.par_iter().with_max_len(1).for_each(|c| drop(self.raw(c.0, c.1)));
    }

    pub fn plan(&self, c: (i32, i32)) -> Plan {
        let n = self.needs(&[c]);
        let left = [
            (Kind::Carved, n.carved),
            (Kind::Decoration, n.decorated),
            (Kind::Raw, n.raws),
            (Kind::Settled, n.settled),
        ];
        Plan { left }
    }

    /// Make the next step of a plan that no other thread is making. Never waits for one.
    pub fn advance(&self, plan: &mut Plan) -> Progress {
        for (kind, left) in &mut plan.left {
            let mut made = false;
            left.retain(|c| {
                if made {
                    return true;
                }
                match self.attempt(*kind, *c) {
                    Attempt::There => false,
                    Attempt::Made => {
                        made = true;
                        false
                    }
                    Attempt::Busy => true,
                }
            });
            if made {
                return Progress::Made;
            }
            if !left.is_empty() {
                return Progress::Waiting;
            }
        }
        Progress::Ready
    }

    /// Wait for a step that another thread is making.
    pub fn wait(&self, plan: &Plan) {
        let Some((kind, c)) = plan.left.iter().find_map(|(k, l)| l.first().map(|c| (*k, *c))) else { return };
        match kind {
            Kind::Carved => drop(self.carved(c.0, c.1)),
            Kind::Decoration => drop(self.decoration(c.0, c.1)),
            Kind::Raw => drop(self.raw(c.0, c.1)),
            Kind::Settled => drop(self.settled(c.0, c.1)),
        }
    }

    fn attempt(&self, kind: Kind, c: (i32, i32)) -> Attempt {
        let (x, z) = c;
        match kind {
            Kind::Carved => self.terrain_cache.attempt(c, || self.make_carved(x, z)),
            Kind::Decoration => {
                // Would wait for the ones before it.
                let early = || self.earlier(c).into_iter().any(|e| !self.decoration_cache.has(e));
                if !self.decoration_cache.has(c) && early() {
                    return Attempt::Busy;
                }
                self.decoration_cache.attempt(c, || self.make_decoration(x, z))
            }
            Kind::Raw => self.raw_cache.attempt(c, || self.make_raw(x, z)),
            Kind::Settled => self.settle_cache.attempt(c, || self.make_settled(x, z)),
        }
    }

    /// The finished chunk players see: decorated and after its first updates (see
    /// [`super::settle`]).
    pub fn finished(&self, cx: i32, cz: i32) -> Arc<BaseChunk> {
        // Chunks two away change the ones next to this one, which shine into it.
        let changes: Vec<Arc<[(BlockPos, u16)]>> = around((cx, cz), 2).map(|(x, z)| self.settled(x, z)).collect();
        let min_y = self.noise.dim.min_y();
        let changes: Vec<(BlockPos, u16)> = changes.iter().flat_map(|c| c.iter().copied()).collect();
        // Light comes from the chunks around as well.
        let near: Vec<Arc<Raw>> = around((cx, cz), 1).map(|(x, z)| self.raw(x, z)).collect();
        let (x0, z0) = (cx * 16 - 16, cz * 16 - 16);
        let inside = |p: &BlockPos| (0..48).contains(&(p.x - x0)) && (0..48).contains(&(p.z - z0)) && p.y >= min_y;
        let moved: Vec<_> = changes
            .iter()
            .filter(|(p, _)| inside(p))
            .map(|(p, st)| ((p.x - x0) as usize, (p.z - z0) as usize, (p.y - min_y) as usize, *st))
            .collect();
        let light = ChunkLight::compute(self.noise.dim, &std::array::from_fn(|i| &*near[i].base.sections), &moved);
        let mine = changes.into_iter().filter(|(p, _)| p.x >> 4 == cx && p.z >> 4 == cz);
        near[4].base.with_changes(min_y, mine, Arc::new(light))
    }

    /// `NoiseBasedChunkGenerator.applyCarvers`.
    fn carve(&self, chunk: &mut Proto, nc: &mut NoiseChunk, region: &mut BiomeRegion) {
        let st = &self.noise;
        let (cx, cz) = (chunk.cx, chunk.cz);
        if st.dim == DimensionKind::TheEnd {
            return;
        }
        let mut starts = Vec::new();
        {
            // Looked up without the lock, so that other chunks do not wait for it.
            let found: Vec<Option<u8>> = {
                let known = self.corner_biomes.lock();
                around((cx, cz), 8).map(|c| known.get(&c).copied()).collect()
            };
            let mut new = Vec::new();
            for (c, b) in around((cx, cz), 8).zip(found) {
                let b = b.unwrap_or_else(|| {
                    let b = st.biome_at_quart(c.0 * 4, 0, c.1 * 4);
                    new.push((c, b));
                    b
                });
                starts.push((c.0, c.1, biome::info(b)));
            }
            if !new.is_empty() {
                let mut known = self.corner_biomes.lock();
                if known.len() > CORNER_CACHE {
                    known.retain(|k, _| (k.0 - cx).abs() <= 32 && (k.1 - cz).abs() <= 32);
                }
                known.extend(new);
            }
        }
        let mut f = |p: BlockPos| region.block(p);
        let mut t = Target::new(chunk, nc, &mut f);
        let mut r = WorldgenRandom::legacy(0);
        for (x, z, b) in starts {
            for (i, name) in b.carvers.iter().enumerate() {
                let c = &self.carvers[name];
                r.set_large_feature_seed(st.seed.wrapping_add(i as i64), x, z);
                if c.is_start(&mut r) {
                    c.carve(&mut t, &mut r, x, z);
                }
            }
        }
    }
}

/// How far to run the terrain stages (tests compare every stage with the reference server).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
pub enum Stage {
    Noise,
    Surface,
    Carvers,
}

fn with_lanes<R>(g: &Graph, f: impl FnOnce(&mut Lanes) -> R) -> R {
    f(&mut Lanes::new(g))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held<T>(s: &Shared<T>) -> usize {
        s.map.lock().cells.len()
    }

    fn fill(s: &Shared<i32>, n: i32) {
        (0..n).for_each(|i| assert_eq!(s.get((i, 0), || i), i));
    }

    #[test]
    fn caches_share_their_room() {
        static P: Pool = Pool::new();
        let room = 8 * crate::source::max_open();
        let (a, b) = (Shared::new(8, &P), Shared::new(8, &P));
        fill(&a, room as i32);
        // Nothing is old yet, and nobody else needs the room.
        assert_eq!(held(&a), room);
        fill(&a, room as i32 + 1);
        assert_eq!(held(&a), room * 3 / 4 + 1);
        // Each has room of its own in any case.
        fill(&a, room as i32);
        fill(&b, 8);
        assert_eq!(held(&b), 8);
        assert_eq!(P.held.load(Ordering::Relaxed), held(&a) + held(&b));
        a.clear();
        drop(b);
        assert_eq!(P.held.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn nobody_waits_for_an_attempt() {
        static P: Pool = Pool::new();
        let s = Shared::new(8, &P);
        let inner = || {
            // While the value is made.
            assert!(matches!(s.attempt((0, 0), || unreachable!()), Attempt::Busy) && !s.has((0, 0)));
            1
        };
        assert!(matches!(s.attempt((0, 0), inner), Attempt::Made));
        assert!(matches!(s.attempt((0, 0), || unreachable!()), Attempt::There) && s.has((0, 0)));
        assert_eq!(s.get((0, 0), || 2), 1);
    }

    #[test]
    fn a_plan_ends_with_all_a_chunk_needs() {
        let g = Generator::new(DimensionKind::TheEnd, 1);
        let mut p = g.plan((70, 0));
        while g.advance(&mut p) != Progress::Ready {}
        let made = [held(&g.terrain_cache), held(&g.raw_cache), held(&g.settle_cache)];
        g.finished(70, 0);
        assert_eq!(made, [held(&g.terrain_cache), held(&g.raw_cache), held(&g.settle_cache)]);
    }

    #[test]
    fn old_values_go() {
        static P: Pool = Pool::new();
        let s = Shared::new(8, &P);
        fill(&s, 8);
        for c in s.map.lock().cells.values_mut().take(5) {
            c.at -= KEEP;
        }
        s.get((9, 0), || 9);
        assert_eq!(held(&s), 4);
    }

    #[test]
    fn room_is_given_back() {
        static P: Pool = Pool::new();
        let s = Shared::new(8, &P);
        s.set_room(4);
        fill(&s, 20);
        assert_eq!(held(&s), 20);
        s.set_room(1);
        assert_eq!(held(&s), 8);
        // The most recent ones stay.
        assert_eq!(s.get((19, 0), || panic!("made again")), 19);
    }

    #[test]
    fn roomy_ends_with_the_last_one() {
        let g = Generator::new(DimensionKind::TheEnd, 1);
        let room = || g.terrain_cache.room.load(Ordering::Relaxed);
        let (a, b) = (g.roomy(), g.roomy());
        drop(a);
        assert_eq!(room(), ROOM);
        drop(b);
        assert_eq!(room(), 1);
    }

    #[test]
    fn far_land_takes_turns() {
        let g = Generator::new(DimensionKind::TheEnd, 1);
        let takes_turns = |c| g.order(c)[0] == 3;
        assert!(!takes_turns((8, 0)) && takes_turns((9, 0)));
        // The last is the corner of the world border.
        for c in [(46_340, 0), (46_341, 0), (62_500, 0), (0, -62_500), (625_000, 0), (-1_875_000, 1_875_000)] {
            assert!(takes_turns(c), "{c:?}");
            assert!(g.order(c) > g.order((9, 0)), "{c:?}");
        }
        for c in around((700, -900), 3) {
            // The chunks next to it have other turns, and no chain is longer than the turns.
            let turn = |c| g.order(c)[1];
            assert!(around(c, 1).all(|e| e == c || turn(e) != turn(c)));
            assert!(g.earlier(c).into_iter().all(|e| turn(e) < turn(c)));
            let n = g.needs(&[c]);
            assert!(n.decorated.len() <= 133 && n.carved.len() <= 195);
        }
    }

    #[test]
    fn decorations_fit_together() {
        let mut differ = 0;
        let jungle = (DimensionKind::Overworld, -6672208831541265207, (-14, -212));
        let nether = (DimensionKind::TheNether, 42, (-3000, 500));
        for (dim, seed, from) in [jungle, nether] {
            let g = Generator::new(dim, seed);
            for (x, z) in around(from, 2) {
                // On top of all that was there before it, also from two chunks away.
                let me = g.order((x, z));
                let mut before: Vec<_> = around((x, z), 2).filter(|c| g.order(*c) < me).collect();
                before.sort_unstable_by_key(|c| g.order(*c));
                let mut region = Region::new(&g, x, z, &g.carved_around(x, z));
                before.into_iter().for_each(|c| region.preload(&g.decoration(c.0, c.1)));
                g.decorate(&mut region, x, z);
                let (a, b) = (g.decoration(x, z), region.into_decoration());
                differ += !a.blocks.iter().eq(b.blocks.iter()) as usize;
            }
        }
        // Sculk may reach that far.
        assert!(differ <= 1, "{differ} of 50 chunks differ");
    }

    #[test]
    fn far_land_generates() {
        for dim in [DimensionKind::Overworld, DimensionKind::TheNether, DimensionKind::TheEnd] {
            let g = Generator::new(dim, 1);
            g.prepare(&[(62_500, 0)]);
            g.finished(62_500, 0);
        }
    }
}

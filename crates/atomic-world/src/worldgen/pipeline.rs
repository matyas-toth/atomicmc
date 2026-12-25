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
use crate::Dimension;
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use std::sync::{Arc, OnceLock};

/// Immutable generator of one (dimension, seed), shared by every tenant using that seed.
pub struct Generator {
    pub noise: NoiseState,
    carvers: FxHashMap<&'static str, Carver>,
    biome_cache: Shared<Arc<[u8]>>,
    /// Biome of the lowest corner of a chunk, which decides the carvers starting there.
    corner_biomes: Mutex<FxHashMap<(i32, i32), u8>>,
    terrain_cache: Shared<Arc<Carved>>,
    reference_cache: Shared<Arc<References>>,
    /// Decorations that ignore every other chunk's.
    first_cache: Shared<Arc<Decoration>>,
    decoration_cache: Shared<Arc<Decoration>>,
    /// Decorated chunks waiting for their neighbours to settle.
    raw_cache: Shared<Arc<Raw>>,
    settle_cache: Shared<Arc<[(BlockPos, u16)]>>,
    spawn_chunk: OnceLock<(i32, i32)>,
    /// Placed features per step in global index order.
    pub steps: Vec<Vec<&'static str>>,
    /// `worldgen_region_random`
    pub region_random: PositionalRandom,
    pub structures: Structures,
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
/// Bound of the carved chunk cache (50 to 100 KB per overworld chunk). The 3x3 chunks somebody
/// lands on look at the 17x17 around them.
const TERRAIN_CACHE: usize = 384;
const CORNER_CACHE: usize = 32_768;
const DECORATION_CACHE: usize = 1024;
/// Order in which Paper's chunk system decorates the 5x5 chunks around a loading player
/// (`[z][x]`): its search iteration for the inner nine, then as their neighbours get ready.
const LOAD_ORDER: [[i32; 5]; 5] =
    [[21, 10, 16, 11, 22], [12, 8, 2, 9, 20], [17, 4, 0, 3, 19], [18, 6, 1, 5, 15], [23, 13, 7, 14, 24]];
/// Chunks around the origin decorated exactly in order.
const EXACT_RADIUS: i32 = 8;

/// Cache of values several threads may ask for at the same time: the first one computes, the
/// others wait for it.
struct Shared<T> {
    map: Mutex<SharedMap<T>>,
    max: usize,
}

struct SharedMap<T> {
    cells: FxHashMap<(i32, i32), (u32, Arc<OnceLock<T>>)>,
    clock: u32,
}

impl<T: Clone> Shared<T> {
    fn new(max: usize) -> Self {
        Shared { map: Mutex::new(SharedMap { cells: FxHashMap::default(), clock: 0 }), max }
    }

    fn get(&self, key: (i32, i32), make: impl FnOnce() -> T) -> T {
        let cell = {
            let mut m = self.map.lock();
            let m = &mut *m;
            m.clock = m.clock.wrapping_add(1);
            let now = m.clock;
            if m.cells.len() >= self.max && !m.cells.contains_key(&key) {
                // Drop the least recently used quarter.
                let mut ages: Vec<u32> = m.cells.values().map(|c| now.wrapping_sub(c.0)).collect();
                let (_, limit, _) = ages.select_nth_unstable(self.max * 3 / 4);
                let limit = *limit;
                m.cells.retain(|_, c| now.wrapping_sub(c.0) < limit);
            }
            let e = m.cells.entry(key).or_default();
            e.0 = now;
            e.1.clone()
        };
        cell.get_or_init(make).clone()
    }

    fn clear(&self) {
        self.map.lock().cells.clear();
    }
}

impl Generator {
    pub fn new(dim: Dimension, seed: i64) -> Self {
        Self::with_structures(dim, seed, true)
    }

    pub fn with_structures(dim: Dimension, seed: i64, structures: bool) -> Self {
        let noise = NoiseState::new(dim, seed);
        let mut carvers = FxHashMap::default();
        for name in ["cave", "cave_extra_underground", "canyon", "nether_cave"] {
            carvers.insert(name, Carver::parse(name, noise.min_y, noise.height));
        }
        let name = if dim == Dimension::Overworld { "overworld" } else { "nether" };
        let steps = features_per_step(&noise.biomes.possible(name));
        let structures = Structures::new(&noise, structures);
        let region_random = noise.random.from_hash_of("minecraft:worldgen_region_random").fork_positional();
        Generator {
            noise,
            carvers,
            biome_cache: Shared::new(BIOME_CACHE),
            corner_biomes: Mutex::default(),
            terrain_cache: Shared::new(TERRAIN_CACHE),
            reference_cache: Shared::new(BIOME_CACHE),
            first_cache: Shared::new(DECORATION_CACHE),
            decoration_cache: Shared::new(DECORATION_CACHE),
            raw_cache: Shared::new(TERRAIN_CACHE),
            settle_cache: Shared::new(DECORATION_CACHE),
            spawn_chunk: OnceLock::new(),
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

    /// Drop all working caches.
    pub fn trim(&self) {
        self.biome_cache.clear();
        self.terrain_cache.clear();
        self.reference_cache.clear();
        self.first_cache.clear();
        self.decoration_cache.clear();
        self.raw_cache.clear();
        self.settle_cache.clear();
        self.corner_biomes.lock().clear();
        self.noise.trim();
        self.structures.trim();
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
        self.terrain_cache.get((cx, cz), || {
            let beard = Beardifier::new(&self.references(cx, cz), cx, cz);
            let mut c = self.terrain(cx, cz, Some(&beard), Stage::Carvers);
            c.prime_final_heightmaps();
            Arc::new(Carved::new(c))
        })
    }

    /// Structure starts touching a chunk.
    pub fn references(&self, cx: i32, cz: i32) -> Arc<References> {
        self.reference_cache.get((cx, cz), || Arc::new(self.structures.references(self, cx, cz)))
    }

    /// Order in which chunks decorate. Features read what earlier chunks wrote, so the order
    /// shows in the blocks. In vanilla it is the order of loading: first the chunks around the
    /// world spawn, then rings around whoever explores. Here every chunk has a fixed place, as if
    /// one player walked outwards from the origin, so a seed always gives the same world.
    pub fn order(&self, c: (i32, i32)) -> [i32; 5] {
        let near = |x: i32, z: i32| (x.abs().max(z.abs()) <= 2).then(|| LOAD_ORDER[(z + 2) as usize][(x + 2) as usize]);
        if self.noise.dim == Dimension::Overworld {
            let s = self.spawn_chunk();
            if let Some(i) = near(c.0 - s.0, c.1 - s.1) {
                return [0, i, 0, 0, 0];
            }
        }
        match near(c.0, c.1) {
            Some(i) => [1, i, 0, 0, 0],
            None => [2, c.0 * c.0 + c.1 * c.1, c.0.abs(), c.1, c.0],
        }
    }

    /// Chunk the search for a world spawn starts in.
    pub fn spawn_chunk(&self) -> (i32, i32) {
        *self.spawn_chunk.get_or_init(|| {
            if self.noise.dim != Dimension::Overworld {
                return (0, 0);
            }
            let (x, z) = self.noise.find_spawn_position();
            (x >> 4, z >> 4)
        })
    }

    /// Whether a chunk's decoration sees all earlier chunks. Further out that would need a chain
    /// of chunks back to the origin, so there it only sees what the earlier ones do on their own.
    fn is_exact(&self, c: (i32, i32)) -> bool {
        self.order(c)[0] == 0 || c.0 * c.0 + c.1 * c.1 <= EXACT_RADIUS * EXACT_RADIUS
    }

    /// `ChunkGenerator.applyBiomeDecoration` of one chunk on top of the chunks before it.
    pub fn decoration(&self, cx: i32, cz: i32) -> Arc<Decoration> {
        self.decoration_cache.get((cx, cz), || {
            let me = self.order((cx, cz));
            let mut earlier: Vec<([i32; 5], (i32, i32))> = (-2..=2)
                .flat_map(|x| (-2..=2).map(move |z| (cx + x, cz + z)))
                .map(|c| (self.order(c), c))
                .filter(|c| c.0 < me)
                .collect();
            earlier.sort_unstable();
            let before: Vec<Arc<Decoration>> = earlier
                .into_iter()
                .map(|(_, c)| if self.is_exact(c) { self.decoration(c.0, c.1) } else { self.first_decoration(c.0, c.1) })
                .collect();
            Arc::new(self.decorate_on(cx, cz, &before))
        })
    }

    fn first_decoration(&self, cx: i32, cz: i32) -> Arc<Decoration> {
        self.first_cache.get((cx, cz), || Arc::new(self.decorate_on(cx, cz, &[])))
    }

    fn decorate_on(&self, cx: i32, cz: i32, before: &[Arc<Decoration>]) -> Decoration {
        let mut region = Region::new(self, cx, cz, &self.carved_around(cx, cz));
        for d in before {
            region.preload(d);
        }
        self.decorate(&mut region, cx, cz);
        region.into_decoration()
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
            column: carved.column.clone(),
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
                c.column.set(((p.y - min_y) << 8 | (p.z & 15) << 4 | p.x & 15) as usize, *st);
                if !c.block_entities.is_empty() {
                    c.block_entities.retain(|b| b.pos != *p);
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

    fn raw(&self, cx: i32, cz: i32) -> Arc<Raw> {
        self.raw_cache.get((cx, cz), || {
            let d = self.decorated(cx, cz);
            let (min_y, biomes) = (self.noise.dim.min_y(), self.biomes(cx, cz));
            let base = BaseChunk::assemble(min_y, &d.column, &biomes, d.block_entities, d.entities, SectionInterner::global());
            Arc::new(Raw { base: Arc::new(base), post_process: d.post_process, block_ticks: d.block_ticks, fluid_ticks: d.fluid_ticks })
        })
    }

    /// Everything the finished chunks need, computed on all threads of the current pool: one
    /// chunk alone looks at so many others that waiting for them one by one takes long.
    pub fn prepare(&self, targets: &[(i32, i32)]) {
        use rayon::prelude::*;
        type Set = rustc_hash::FxHashSet<(i32, i32)>;
        let grow = |s: &Set, r: i32| -> Set { s.iter().flat_map(|c| around(*c, r)).collect() };
        let settled = grow(&targets.iter().copied().collect(), 2);
        let raws = grow(&settled, 1);
        // Decorations see earlier ones, and those see still earlier ones.
        let mut full = grow(&raws, 1);
        let mut first = Set::default();
        let mut open: Vec<(i32, i32)> = full.iter().copied().collect();
        while let Some(c) = open.pop() {
            let me = self.order(c);
            for e in around(c, 2).filter(|e| self.order(*e) < me) {
                if !self.is_exact(e) {
                    first.insert(e);
                } else if full.insert(e) {
                    open.push(e);
                }
            }
        }
        let carved: Set = grow(&full, 1).union(&grow(&first, 1)).copied().collect();
        let sorted = |s: Set| {
            let mut l: Vec<_> = s.into_iter().collect();
            l.sort_unstable_by_key(|c| self.order(*c));
            l
        };
        let carved: Vec<_> = carved.into_iter().collect();
        carved.par_iter().with_max_len(1).for_each(|c| drop(self.carved(c.0, c.1)));
        first.into_iter().collect::<Vec<_>>().par_iter().with_max_len(1).for_each(|c| drop(self.first_decoration(c.0, c.1)));
        // Each in turn takes the next in order, so nobody waits long for an earlier one.
        let full = sorted(full);
        let next = std::sync::atomic::AtomicUsize::new(0);
        rayon::scope(|s| {
            for _ in 0..rayon::current_num_threads() {
                s.spawn(|_| {
                    while let Some(c) = full.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        self.decoration(c.0, c.1);
                    }
                });
            }
        });
        raws.into_iter().collect::<Vec<_>>().par_iter().with_max_len(1).for_each(|c| drop(self.raw(c.0, c.1)));
    }

    /// The finished chunk players see: decorated and after its first updates (see
    /// [`super::settle`]).
    pub fn finished(&self, cx: i32, cz: i32) -> Arc<BaseChunk> {
        // Chunks two away change the ones next to this one, which shine into it.
        let changes: Vec<Arc<[(BlockPos, u16)]>> = around((cx, cz), 2)
            .map(|(x, z)| {
                self.settle_cache.get((x, z), || {
                    let near: Vec<Arc<Raw>> =
                        (-1..=1).flat_map(|i| (-1..=1).map(move |k| (i, k))).map(|(i, k)| self.raw(x + i, z + k)).collect();
                    settle(self, x, z, &near).into()
                })
            })
            .collect();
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
        if st.dim == Dimension::TheEnd {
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

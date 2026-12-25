//! Chunk generation stages.

use super::biome;
use super::carver::{Carver, Target};
use super::density::{Graph, Lanes};
use super::feature::{features_per_step, Registry};
use super::noise_chunk::{Beard, NoiseChunk, NoiseState};
use super::proto::Proto;
use super::random::{PositionalRandom, RandomSource, WorldgenRandom};
use super::region::{Decoration, Region};
use super::structure::beard::Beardifier;
use super::structure::{Placing, References, Structures};
use super::template::BoundingBox;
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
    terrain_cache: Shared<Arc<Proto>>,
    decoration_cache: Shared<Arc<Decoration>>,
    /// Placed features per step in global index order.
    steps: Vec<Vec<&'static str>>,
    /// `worldgen_region_random`
    pub region_random: PositionalRandom,
    pub structures: Structures,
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
/// Bound of the carved chunk cache (200 KB per overworld chunk); a streaming player needs the
/// two rows ahead of the frontier.
const TERRAIN_CACHE: usize = 192;
const CORNER_CACHE: usize = 32_768;
const DECORATION_CACHE: usize = 1024;

/// Cache of values several threads may ask for at the same time: the first one computes, the
/// others wait for it.
struct Shared<T> {
    map: Mutex<FxHashMap<(i32, i32), Arc<OnceLock<T>>>>,
    max: usize,
}

impl<T: Clone> Shared<T> {
    fn new(max: usize) -> Self {
        Shared { map: Mutex::default(), max }
    }

    fn get(&self, key: (i32, i32), make: impl FnOnce() -> T) -> T {
        let cell = {
            let mut m = self.map.lock();
            if m.len() >= self.max && !m.contains_key(&key) {
                // Keep the neighbourhood that is being generated right now.
                m.retain(|k, _| (k.0 - key.0).abs() <= 4 && (k.1 - key.1).abs() <= 4);
            }
            m.entry(key).or_default().clone()
        };
        cell.get_or_init(make).clone()
    }

    fn clear(&self) {
        self.map.lock().clear();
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
            decoration_cache: Shared::new(DECORATION_CACHE),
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
        self.decoration_cache.clear();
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
    pub fn carved(&self, cx: i32, cz: i32) -> Arc<Proto> {
        self.terrain_cache.get((cx, cz), || {
            let beard = Beardifier::new(&self.references(cx, cz), cx, cz);
            let mut c = self.terrain(cx, cz, Some(&beard), Stage::Carvers);
            c.prime_final_heightmaps();
            c.carved = Vec::new();
            Arc::new(c)
        })
    }

    /// Structure starts touching a chunk.
    pub fn references(&self, cx: i32, cz: i32) -> References {
        self.structures.references(self, cx, cz)
    }

    /// `ChunkGenerator.applyBiomeDecoration` of one chunk against its carved neighbourhood.
    pub fn decoration(&self, cx: i32, cz: i32) -> Arc<Decoration> {
        self.decoration_cache.get((cx, cz), || {
            let chunks = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))).map(|(x, z)| self.carved(cx + x, cz + z));
            let mut region = Region::new(self, cx, cz, chunks.collect());
            self.decorate(&mut region, cx, cz);
            Arc::new(region.into_decoration())
        })
    }

    /// Decorate one chunk against explicit neighbour chunks (diagnostics, order experiments).
    pub fn decorate_with(&self, cx: i32, cz: i32, chunks: Vec<Arc<Proto>>, trace: bool) -> (Decoration, Vec<TraceEntry>) {
        let mut region = Region::new(self, cx, cz, chunks);
        region.trace = trace.then(Vec::new);
        self.decorate(&mut region, cx, cz);
        let t = region.trace.take().unwrap_or_default();
        (region.into_decoration(), t)
    }

    /// Every block write of decorating a chunk with the feature that made it (diagnostics).
    pub fn trace(&self, cx: i32, cz: i32) -> Vec<TraceEntry> {
        let chunks = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))).map(|(x, z)| self.carved(cx + x, cz + z));
        let mut region = Region::new(self, cx, cz, chunks.collect());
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
    pub fn chunk(&self, cx: i32, cz: i32) -> Proto {
        let mut c = (*self.carved(cx, cz)).clone();
        c.final_heightmaps = true;
        let mine = |p: &BlockPos| p.x >> 4 == cx && p.z >> 4 == cz;
        for x in -1..=1 {
            for z in -1..=1 {
                let d = self.decoration(cx + x, cz + z);
                for (p, st) in d.blocks.iter().filter(|b| mine(&b.0)) {
                    c.set(p.x, p.y, p.z, *st);
                    c.block_entities.retain(|b| b.pos != *p);
                }
                c.block_entities.extend(d.block_entities.iter().filter(|b| mine(&b.pos)).cloned());
                c.entities.extend(
                    d.entities
                        .iter()
                        .filter(|e| (e.pos[0].floor() as i32) >> 4 == cx && (e.pos[2].floor() as i32) >> 4 == cz)
                        .cloned(),
                );
                c.post_process.extend(d.post_process.iter().filter(|p| mine(p)));
                c.fluid_ticks.extend(d.fluid_ticks.iter().filter(|t| mine(&t.0)));
                c.block_ticks.extend(d.block_ticks.iter().filter(|t| mine(&t.0)));
            }
        }
        c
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
            let mut known = self.corner_biomes.lock();
            if known.len() > CORNER_CACHE {
                known.retain(|k, _| (k.0 - cx).abs() <= 32 && (k.1 - cz).abs() <= 32);
            }
            for i in -8..=8 {
                for k in -8..=8 {
                    let (x, z) = (cx + i, cz + k);
                    let b = *known.entry((x, z)).or_insert_with(|| st.biome_at_quart(x * 4, 0, z * 4));
                    starts.push((x, z, biome::info(b)));
                }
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

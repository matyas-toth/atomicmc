//! Terrain stage: `RandomState`, `NoiseChunk`, aquifers, ore veins and biome filling.

use super::biome::{self, BiomeSource, ParameterList};
use super::data::{self, block_state, i32_of, strip};
use super::density::{cell_lerp_xyz, cell_lerp_yxz, Builder, FlatCaches, Graph, Lanes, NodeId, LANES};
use super::noise::{clamped_map, lerp, lerp2, map};
use super::proto::Proto;
use super::random::{LegacyRandom, PositionalRandom, RandomSource, Xoroshiro};
use super::surface::SurfaceSystem;
use crate::DimensionKind;
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;

pub const AIR: u16 = 0;

/// `NoiseGeneratorSettings` + `RandomState` of one dimension and seed.
pub struct NoiseState {
    pub dim: DimensionKind,
    pub seed: i64,
    pub zoom_seed: i64,
    pub graph: Graph,
    pub cell_w: i32,
    pub cell_h: i32,
    /// Vertical range the noise generator fills.
    pub min_y: i32,
    pub height: i32,
    pub sea_level: i32,
    pub default_block: u16,
    pub default_fluid: u16,
    pub legacy: bool,
    aquifers: bool,
    ore_veins: bool,
    final_density: NodeId,
    initial_density: NodeId,
    vein_toggle: NodeId,
    vein_ridged: NodeId,
    vein_gap: NodeId,
    barrier: NodeId,
    floodedness: NodeId,
    spread: NodeId,
    lava: NodeId,
    /// temperature, vegetation, continents, erosion, depth, ridges
    pub climate: [NodeId; 6],
    pub random: PositionalRandom,
    aquifer_random: PositionalRandom,
    ore_random: PositionalRandom,
    pub surface: SurfaceSystem,
    pub biomes: BiomeSource,
    spawn_target: Vec<[(i64, i64); 7]>,
    vein: Veins,
    lava_state: u16,
    water_state: u16,
    columns: Mutex<Columns>,
    /// [`NoiseChunk::preliminary_surface_level`] of recent places. Neighbouring chunks ask for the same.
    levels: Mutex<FxHashMap<(i32, i32), i32>>,
}

/// Bound of the surface levels, 12 bytes each. A chunk asks for up to about 200.
const LEVEL_CACHE: usize = 16_384;

/// Recently computed cell corner columns on chunk borders. Each is needed by two or four chunks.
#[derive(Default)]
struct Columns {
    map: FxHashMap<(i32, i32), Arc<Vec<f64>>>,
    order: VecDeque<(i32, i32)>,
}

/// About 4 KB per overworld column.
const COLUMN_CACHE: usize = 2048;

impl Columns {
    fn take(&self, x: i32, z: i32) -> Option<Arc<Vec<f64>>> {
        self.map.get(&(x, z)).cloned()
    }

    fn put(&mut self, x: i32, z: i32, c: Arc<Vec<f64>>) {
        if self.map.insert((x, z), c).is_none() {
            self.order.push_back((x, z));
            if self.order.len() > COLUMN_CACHE
                && let Some(old) = self.order.pop_front()
            {
                self.map.remove(&old);
            }
        }
    }
}

struct Veins {
    copper: [u16; 3],
    iron: [u16; 3],
}

impl NoiseState {
    pub fn new(dim: DimensionKind, seed: i64) -> Self {
        let (settings, biomes) = match dim {
            DimensionKind::Overworld => ("overworld", BiomeSource::MultiNoise(ParameterList::overworld())),
            DimensionKind::TheNether => ("nether", BiomeSource::MultiNoise(ParameterList::nether())),
            DimensionKind::TheEnd => ("end", BiomeSource::End),
        };
        Self::with_settings(dim, seed, settings, biomes)
    }

    pub fn with_settings(dim: DimensionKind, seed: i64, settings: &str, biomes: BiomeSource) -> Self {
        let s = data::require(&format!("worldgen/noise_settings/{settings}"));
        let legacy = s["legacy_random_source"].as_bool().unwrap_or(false);
        let random =
            if legacy { LegacyRandom::new(seed).fork_positional() } else { Xoroshiro::new(seed).fork_positional() };
        let mut b = Builder::new(random, seed, legacy);
        let r = &s["noise_router"];
        let mut n = |k: &str| b.build(&r[k]);
        let final_density = n("final_density");
        let initial_density = n("initial_density_without_jaggedness");
        let (vein_toggle, vein_ridged, vein_gap) = (n("vein_toggle"), n("vein_ridged"), n("vein_gap"));
        let (barrier, floodedness) = (n("barrier"), n("fluid_level_floodedness"));
        let (spread, lava) = (n("fluid_level_spread"), n("lava"));
        let climate = ["temperature", "vegetation", "continents", "erosion", "depth", "ridges"].map(n);
        let noise = &s["noise"];
        let spawn_target = s["spawn_target"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| {
                        let mut o = [(0, 0); 7];
                        for (i, k) in
                            ["temperature", "humidity", "continentalness", "erosion", "depth", "weirdness"].iter().enumerate()
                        {
                            let q = |v: &Value| biome::quantize(data::f32_of(v));
                            o[i] = match &p[*k] {
                                Value::Array(a) => (q(&a[0]), q(&a[1])),
                                v => (q(v), q(v)),
                            };
                        }
                        let off = biome::quantize(data::f32_of(&p["offset"]));
                        o[6] = (off, off);
                        o
                    })
                    .collect()
            })
            .unwrap_or_default();
        let default_block = block_state(&s["default_block"]);
        let sea_level = i32_of(&s["sea_level"]);
        let st = |n: &str| atomic_data::default_state_by_name(n).unwrap();
        NoiseState {
            dim,
            seed,
            zoom_seed: biome::obfuscate_seed(seed),
            cell_w: i32_of(&noise["size_horizontal"]) * 4,
            cell_h: i32_of(&noise["size_vertical"]) * 4,
            min_y: i32_of(&noise["min_y"]),
            height: i32_of(&noise["height"]),
            sea_level,
            default_block,
            default_fluid: block_state(&s["default_fluid"]),
            legacy,
            aquifers: s["aquifers_enabled"].as_bool().unwrap_or(false),
            ore_veins: s["ore_veins_enabled"].as_bool().unwrap_or(false),
            final_density,
            initial_density,
            vein_toggle,
            vein_ridged,
            vein_gap,
            barrier,
            floodedness,
            spread,
            lava,
            climate,
            random,
            aquifer_random: random.from_hash_of("minecraft:aquifer").fork_positional(),
            ore_random: random.from_hash_of("minecraft:ore").fork_positional(),
            surface: SurfaceSystem::new(&random, &s["surface_rule"], default_block, sea_level, dim),
            biomes,
            spawn_target,
            vein: Veins {
                copper: [st("copper_ore"), st("raw_copper_block"), st("granite")],
                iron: [st("deepslate_iron_ore"), st("raw_iron_block"), st("tuff")],
            },
            graph: b.graph,
            lava_state: st("lava"),
            water_state: st("water"),
            columns: Mutex::default(),
            levels: Mutex::default(),
        }
    }

    pub fn trim(&self) {
        *self.columns.lock() = Columns::default();
        *self.levels.lock() = FxHashMap::default();
    }

    /// Global fluid picker of `NoiseBasedChunkGenerator`.
    #[inline]
    fn global_fluid(&self, y: i32) -> Fluid {
        if y < (-54).min(self.sea_level) {
            Fluid { level: -54, state: self.lava_state }
        } else {
            Fluid { level: self.sea_level, state: self.default_fluid }
        }
    }

    /// `Climate.Sampler.sample` for quart positions, without per-chunk caches.
    fn climate_point(&self, qx: i32, qy: i32, qz: i32) -> [i64; 7] {
        let mut f = FlatCaches::empty();
        let mut t = [0i64; 7];
        for (o, n) in t.iter_mut().zip(self.climate) {
            *o = biome::quantize(self.graph.point(n, qx << 2, qy << 2, qz << 2, &mut f) as f32);
        }
        t
    }

    /// `BiomeSource.getNoiseBiome(x, y, z, sampler)`.
    pub fn biome_at_quart(&self, qx: i32, qy: i32, qz: i32) -> u8 {
        match &self.biomes {
            BiomeSource::MultiNoise(p) => p.find(&self.climate_point(qx, qy, qz)),
            BiomeSource::End => self.end_biome(qx, qz),
            BiomeSource::Fixed(b) => *b,
        }
    }

    /// [`Self::biome_at_quart`] continuing a scan: the parameter tree prefers the previous leaf
    /// on ties, so neighbouring lookups depend on each other.
    pub fn biome_scan(&self, qx: i32, qy: i32, qz: i32, last: &mut Option<u32>) -> u8 {
        match &self.biomes {
            BiomeSource::MultiNoise(p) => {
                let leaf = p.find_from(&self.climate_point(qx, qy, qz), *last);
                *last = Some(leaf);
                p.biome(leaf)
            }
            _ => self.biome_at_quart(qx, qy, qz),
        }
    }

    fn end_biome(&self, qx: i32, qz: i32) -> u8 {
        let (sx, sz) = (qx >> 2, qz >> 2);
        if sx as i64 * sx as i64 + sz as i64 * sz as i64 <= 4096 {
            return biome::biome_id("the_end");
        }
        let e = self.graph.end.as_ref().expect("end islands");
        let d = e.get((sx * 2 + 1) * 8, (sz * 2 + 1) * 8);
        biome::biome_id(if d > 0.25 {
            "end_highlands"
        } else if d >= -0.0625 {
            "end_midlands"
        } else if d < -0.21875 {
            "small_end_islands"
        } else {
            "end_barrens"
        })
    }

    /// `ChunkAccess.fillBiomesFromNoise`: 4x4 quart columns, `[y][z][x]`.
    pub fn fill_biomes(&self, lanes: &mut Lanes, cx: i32, cz: i32) -> Vec<u8> {
        let ny = (self.dim.height() >> 2) as usize;
        let mut out = vec![0u8; ny * 16];
        let p = match &self.biomes {
            BiomeSource::MultiNoise(p) => p,
            BiomeSource::End => {
                // The End samples one point per chunk column.
                out.fill(self.end_biome(cx * 4, cz * 4));
                return out;
            }
            BiomeSource::Fixed(b) => {
                out.fill(*b);
                return out;
            }
        };
        let q0 = self.dim.min_y() >> 2;
        let mut targets = vec![[0i64; 7]; out.len()];
        for qz in 0..4 {
            for qx in 0..4 {
                lanes.set_column((cx * 4 + qx) << 2, (cz * 4 + qz) << 2, (0..ny as i32).map(|i| (q0 + i) << 2));
                let all = lanes.all();
                for (i, c) in self.climate.into_iter().enumerate() {
                    lanes.eval(&self.graph, c, all);
                    for (y, v) in lanes.values(c).iter().enumerate() {
                        targets[y * 16 + (qz * 4 + qx) as usize][i] = biome::quantize(*v as f32);
                    }
                }
            }
        }
        let mut last = None;
        let mut before = None;
        for section in 0..ny / 4 {
            for x in 0..4 {
                for y in 0..4 {
                    for z in 0..4 {
                        let i = (section * 4 + y) * 16 + z * 4 + x;
                        // The same climate has the same leaf again.
                        let leaf = match last {
                            Some(l) if before == Some(targets[i]) => l,
                            _ => p.find_from(&targets[i], last),
                        };
                        (last, before) = (Some(leaf), Some(targets[i]));
                        out[i] = p.biome(leaf);
                    }
                }
            }
        }
        out
    }

    /// `Climate.findSpawnPosition` (block x, z).
    pub fn find_spawn_position(&self) -> (i32, i32) {
        if self.spawn_target.is_empty() {
            return (0, 0);
        }
        let fitness = |x: i32, z: i32| -> i64 {
            let mut t = self.climate_point(x >> 2, 0, z >> 2);
            t[4] = 0;
            let l = self
                .spawn_target
                .iter()
                .map(|p| {
                    p.iter()
                        .zip(&t)
                        .map(|(p, v)| {
                            let a = v - p.1;
                            let d = if a > 0 { a } else { (p.0 - v).max(0) };
                            d * d
                        })
                        .sum::<i64>()
                })
                .min()
                .unwrap_or(0);
            l * 2048 * 2048 + x as i64 * x as i64 + z as i64 * z as i64
        };
        let mut best = (0, 0, fitness(0, 0));
        for (max, min) in [(2048.0f32, 512.0f32), (512.0, 32.0)] {
            let (mut f, mut f1) = (0.0f32, min);
            let (bx, bz) = (best.0, best.1);
            while f1 <= max {
                let x = bx + ((f as f64).sin() * f1 as f64) as i32;
                let z = bz + ((f as f64).cos() * f1 as f64) as i32;
                let v = fitness(x, z);
                if v < best.2 {
                    best = (x, z, v);
                }
                f += min / f1;
                if f as f64 > std::f64::consts::PI * 2.0 {
                    f = 0.0;
                    f1 += min;
                }
            }
        }
        (best.0, best.1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fluid {
    level: i32,
    state: u16,
}

impl Fluid {
    #[inline]
    fn at(&self, y: i32) -> u16 {
        if y < self.level { self.state } else { AIR }
    }
}

const SAMPLING_OFFSETS: [(i32, i32); 13] = [
    (0, 0),
    (-2, -1),
    (-1, -1),
    (0, -1),
    (1, -1),
    (-3, 0),
    (-2, 0),
    (-1, 0),
    (1, 0),
    (-2, 1),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// Terrain adaptation around structures (`Beardifier`).
pub trait Beard {
    fn is_empty(&self) -> bool;
    fn density(&self, x: i32, y: i32, z: i32) -> f64;
    /// Heights outside of which the density is zero (inclusive).
    fn heights(&self) -> (i32, i32);
}

/// `NoiseChunk`: evaluation state of one chunk.
pub struct NoiseChunk<'a> {
    pub st: &'a NoiseState,
    pub cx: i32,
    pub cz: i32,
    pub lanes: Lanes,
    flat: FlatCaches,
    surface_levels: FxHashMap<(i32, i32), i32>,
    grid_min: (i32, i32, i32),
    grid_size: (i32, i32, i32),
    centers: Vec<Option<BlockPos>>,
    fluids: Vec<Option<Fluid>>,
    /// [`NoiseChunk::uniform_fluid`] per aquifer layer.
    uniform: Vec<Option<Option<Fluid>>>,
    pub schedule_fluid: bool,
    /// Interpolated inputs per cell corner column, for [`NoiseChunk::column`].
    corner_columns: FxHashMap<(i32, i32), Vec<Vec<f64>>>,
}

#[inline]
fn similarity(a: i32, b: i32) -> f64 {
    1.0 - (b - a).abs() as f64 / 25.0
}

impl<'a> NoiseChunk<'a> {
    pub fn new(st: &'a NoiseState, cx: i32, cz: i32) -> Self {
        let (x0, z0) = (cx * 16, cz * 16);
        let grid_min = (cx - 1, st.min_y.div_euclid(12) - 1, cz - 1);
        let grid_size = (3, (st.min_y + st.height).div_euclid(12) + 1 - grid_min.1 + 1, 3);
        debug_assert_eq!((x0 + 15).div_euclid(16), cx);
        let n = if st.aquifers { (grid_size.0 * grid_size.1 * grid_size.2) as usize } else { 0 };
        NoiseChunk {
            st,
            cx,
            cz,
            lanes: Lanes::new(&st.graph),
            flat: FlatCaches::new(&st.graph, x0 >> 2, z0 >> 2, 4),
            surface_levels: FxHashMap::default(),
            grid_min,
            grid_size,
            centers: vec![None; n],
            fluids: vec![None; n],
            uniform: vec![None; grid_size.1 as usize],
            schedule_fluid: false,
            corner_columns: FxHashMap::default(),
        }
    }

    fn point(&mut self, n: NodeId, x: i32, y: i32, z: i32) -> f64 {
        self.st.graph.point(n, x, y, z, &mut self.flat)
    }

    /// `preliminarySurfaceLevel(x, z)`.
    pub fn preliminary_surface_level(&mut self, x: i32, z: i32) -> i32 {
        let key = (x >> 2 << 2, z >> 2 << 2);
        if let Some(v) = self.surface_levels.get(&key) {
            return *v;
        }
        let st = self.st;
        let known = st.levels.lock().get(&key).copied();
        if let Some(v) = known {
            self.surface_levels.insert(key, v);
            return v;
        }
        let n = st.height / st.cell_h;
        let top = st.min_y + st.height;
        self.lanes.set_column(key.0, key.1, (0..=n).map(|i| top - i * st.cell_h));
        let all = self.lanes.all();
        self.lanes.eval(&st.graph, st.initial_density, all);
        let v = self
            .lanes
            .values(st.initial_density)
            .iter()
            .position(|d| *d > 0.390625)
            .map_or(i32::MAX, |i| top - i as i32 * st.cell_h);
        self.surface_levels.insert(key, v);
        let mut levels = st.levels.lock();
        if levels.len() >= LEVEL_CACHE {
            levels.clear();
        }
        levels.insert(key, v);
        v
    }

    #[inline]
    fn grid_index(&self, gx: i32, gy: i32, gz: i32) -> usize {
        let (i, j, k) = (gx - self.grid_min.0, gy - self.grid_min.1, gz - self.grid_min.2);
        ((j * self.grid_size.2 + k) * self.grid_size.0 + i) as usize
    }

    /// Random centre of an aquifer cell.
    fn center(&mut self, cx: i32, cy: i32, cz: i32) -> BlockPos {
        let idx = self.grid_index(cx, cy, cz);
        *self.centers[idx].get_or_insert_with(|| {
            let mut r = self.st.aquifer_random.at(cx, cy, cz);
            BlockPos::new(cx * 16 + r.next_int(10), cy * 12 + r.next_int(9), cz * 16 + r.next_int(10))
        })
    }

    /// `Aquifer.computeSubstance`: `None` means solid.
    pub fn substance(&mut self, x: i32, y: i32, z: i32, density: f64) -> Option<u16> {
        self.schedule_fluid = false;
        if density > 0.0 {
            return None;
        }
        let global = self.st.global_fluid(y);
        if !self.st.aquifers {
            return Some(global.at(y));
        }
        let lava = self.st.lava_state;
        if global.at(y) == lava {
            return Some(lava);
        }
        const FLOWING: f64 = 1.0 - (144 - 100) as f64 / 25.0;
        let (gx, gy, gz) = ((x - 5).div_euclid(16), (y + 1).div_euclid(12), (z - 5).div_euclid(16));
        let mut dist = [i32::MAX; 4];
        let mut pos = [BlockPos::new(0, 0, 0); 4];
        for i in 0..=1 {
            for j in -1..=1 {
                for k in 0..=1 {
                    let (cx, cy, cz) = (gx + i, gy + j, gz + k);
                    let idx = self.grid_index(cx, cy, cz);
                    let c = match self.centers[idx] {
                        Some(c) => c,
                        None => self.center(cx, cy, cz),
                    };
                    let (a, b, e) = (c.x - x, c.y - y, c.z - z);
                    let d = a * a + b * b + e * e;
                    if let Some(at) = dist.iter().position(|v| *v >= d) {
                        for m in (at + 1..4).rev() {
                            dist[m] = dist[m - 1];
                            pos[m] = pos[m - 1];
                        }
                        dist[at] = d;
                        pos[at] = c;
                    }
                }
            }
        }
        let f0 = self.aquifer_status(pos[0]);
        let d = similarity(dist[0], dist[1]);
        let state = f0.at(y);
        if d <= 0.0 {
            self.schedule_fluid = d >= FLOWING && f0 != self.aquifer_status(pos[1]);
            return Some(state);
        }
        if state == self.st.water_state && self.st.global_fluid(y - 1).at(y - 1) == lava {
            self.schedule_fluid = true;
            return Some(state);
        }
        let mut barrier = f64::NAN;
        let f1 = self.aquifer_status(pos[1]);
        let d1 = d * self.pressure(x, y, z, &mut barrier, f0, f1);
        if density + d1 > 0.0 {
            return None;
        }
        let f2 = self.aquifer_status(pos[2]);
        let d2 = similarity(dist[0], dist[2]);
        if d2 > 0.0 && density + d * d2 * self.pressure(x, y, z, &mut barrier, f0, f2) > 0.0 {
            return None;
        }
        let d3 = similarity(dist[1], dist[2]);
        if d3 > 0.0 && density + d * d3 * self.pressure(x, y, z, &mut barrier, f1, f2) > 0.0 {
            return None;
        }
        self.schedule_fluid = f0 != f1
            || (d3 >= FLOWING && f1 != f2)
            || (d2 >= FLOWING && f0 != f2)
            || (d2 >= FLOWING && similarity(dist[0], dist[3]) >= FLOWING && f0 != self.aquifer_status(pos[3]));
        Some(state)
    }

    fn pressure(&mut self, x: i32, y: i32, z: i32, barrier: &mut f64, a: Fluid, b: Fluid) -> f64 {
        let (sa, sb) = (a.at(y), b.at(y));
        let (lava, water) = (self.st.lava_state, self.st.water_state);
        if (sa == lava && sb == water) || (sa == water && sb == lava) {
            return 2.0;
        }
        let abs = (a.level - b.level).abs();
        if abs == 0 {
            return 0.0;
        }
        let d = 0.5 * (a.level + b.level) as f64;
        let d1 = y as f64 + 0.5 - d;
        let d9 = abs as f64 / 2.0 - d1.abs();
        let v = if d1 > 0.0 {
            let d10 = 0.0 + d9;
            if d10 > 0.0 { d10 / 1.5 } else { d10 / 2.5 }
        } else {
            let d10 = 3.0 + d9;
            if d10 > 0.0 { d10 / 3.0 } else { d10 / 10.0 }
        };
        let n = if !(v < -2.0) && !(v > 2.0) {
            if barrier.is_nan() {
                *barrier = self.point(self.st.barrier, x, y, z);
            }
            *barrier
        } else {
            0.0
        };
        2.0 * (n + v)
    }

    fn aquifer_status(&mut self, p: BlockPos) -> Fluid {
        let idx = self.grid_index(p.x.div_euclid(16), p.y.div_euclid(12), p.z.div_euclid(16));
        if let Some(f) = self.fluids[idx] {
            return f;
        }
        let f = self.compute_fluid(p.x, p.y, p.z);
        self.fluids[idx] = Some(f);
        f
    }

    fn compute_fluid(&mut self, x: i32, y: i32, z: i32) -> Fluid {
        let st = self.st;
        let global = st.global_fluid(y);
        let mut lowest = i32::MAX;
        let (above, below) = (y + 12, y - 12);
        let mut present = false;
        for (ox, oz) in SAMPLING_OFFSETS {
            let (sx, sz) = (x + ox * 16, z + oz * 16);
            let level = self.preliminary_surface_level(sx, sz);
            let l = level.wrapping_add(8);
            let own = ox == 0 && oz == 0;
            if own && below > l {
                return global;
            }
            let reaches = above > l;
            if reaches || own {
                let f = st.global_fluid(l);
                if f.at(l) != AIR {
                    if own {
                        present = true;
                    }
                    if reaches {
                        return f;
                    }
                }
            }
            lowest = lowest.min(level);
        }
        let level = self.fluid_surface_level(x, y, z, global, lowest, present);
        let mut state = global.state;
        if level <= -10 && level != -32512 && state != st.lava_state {
            let d = self.point(st.lava, x.div_euclid(64), y.div_euclid(40), z.div_euclid(64));
            if d.abs() > 0.3 {
                state = st.lava_state;
            }
        }
        Fluid { level, state }
    }

    fn fluid_surface_level(&mut self, x: i32, y: i32, z: i32, global: Fluid, lowest: i32, present: bool) -> i32 {
        let st = self.st;
        let (a, b);
        // OverworldBiomeBuilder.isDeepDarkRegion
        if self.point(st.climate[3], x, y, z) < -0.225f32 as f64 && self.point(st.climate[4], x, y, z) > 0.9f32 as f64 {
            a = -1.0;
            b = -1.0;
        } else {
            let i = lowest.wrapping_add(8).wrapping_sub(y);
            let d2 = if present { clamped_map(i as f64, 0.0, 64.0, 1.0, 0.0) } else { 0.0 };
            let d3 = self.point(st.floodedness, x, y, z).clamp(-1.0, 1.0);
            let d4 = map(d2, 1.0, 0.0, -0.3, 0.8);
            let d5 = map(d2, 1.0, 0.0, -0.8, 0.4);
            a = d3 - d5;
            b = d3 - d4;
        }
        if b > 0.0 {
            global.level
        } else if a > 0.0 {
            let gy = y.div_euclid(40);
            let d = self.point(st.spread, x.div_euclid(16), gy, z.div_euclid(16)) * 10.0;
            // Mth.quantize(d, 3)
            let q = (d / 3.0).floor() as i32 * 3;
            lowest.min(gy * 40 + 20 + q)
        } else {
            -32512
        }
    }

    /// The fluid every aquifer cell around a height shares, if there is just one. Then no barrier
    /// can form there and the nearest-centre search is pointless.
    fn uniform_fluid(&mut self, y: i32) -> Option<Fluid> {
        if !self.st.aquifers {
            return None;
        }
        let gy = (y + 1).div_euclid(12) - self.grid_min.1;
        if let Some(u) = self.uniform[gy as usize] {
            return u;
        }
        let u = self.shared_fluid(gy);
        self.uniform[gy as usize] = Some(u);
        u
    }

    fn shared_fluid(&mut self, gy: i32) -> Option<Fluid> {
        if gy < 1 || gy + 1 >= self.grid_size.1 {
            return None;
        }
        let mut found: Option<Fluid> = None;
        for j in -1..=1 {
            for k in 0..3 {
                for i in 0..3 {
                    let c = self.center(self.grid_min.0 + i, self.grid_min.1 + gy + j, self.grid_min.2 + k);
                    let f = self.aquifer_status(c);
                    if *found.get_or_insert(f) != f {
                        return None;
                    }
                }
            }
        }
        found
    }

    /// Interpolated inputs of one cell corner column, bottom up, per interpolated function.
    fn corner_column(&mut self, x: i32, z: i32, inputs: &[NodeId]) -> Vec<f64> {
        let st = self.st;
        let ny = (st.height / st.cell_h) as usize;
        self.lanes.set_column(x, z, (0..=ny as i32).map(|j| st.min_y + j * st.cell_h));
        let all = self.lanes.all();
        let mut v = Vec::with_capacity(inputs.len() * (ny + 1));
        for input in inputs {
            self.lanes.eval(&st.graph, *input, all);
            v.extend_from_slice(self.lanes.values(*input));
        }
        v
    }

    /// `NoiseBasedChunkGenerator.doFill`.
    pub fn fill(&mut self, chunk: &mut Proto, beard: Option<&dyn Beard>) {
        let st = self.st;
        let g = &st.graph;
        let (cw, ch) = (st.cell_w, st.cell_h);
        let (nxz, ny) = ((16 / cw) as usize, (st.height / ch) as usize);
        let (x0, z0) = (self.cx * 16, self.cz * 16);
        let inputs: Vec<NodeId> = g
            .interpolated
            .iter()
            .map(|n| match g.nodes[*n as usize] {
                super::density::Node::Interpolated { input, .. } => input,
                _ => unreachable!(),
            })
            .collect();
        // Cell corner values of every interpolated function. Border columns are shared with the
        // neighbouring chunks.
        let mut corners: Vec<Arc<Vec<f64>>> = Vec::with_capacity((nxz + 1) * (nxz + 1));
        for i in 0..=nxz {
            for k in 0..=nxz {
                let (x, z) = (x0 + i as i32 * cw, z0 + k as i32 * cw);
                let border = i == 0 || k == 0 || i == nxz || k == nxz;
                let hit = if border { st.columns.lock().take(x, z) } else { None };
                corners.push(match hit {
                    Some(c) => c,
                    None => {
                        let c = Arc::new(self.corner_column(x, z, &inputs));
                        if border {
                            st.columns.lock().put(x, z, c.clone());
                        }
                        c
                    }
                });
            }
        }
        let stride = ny + 1;
        let vein_slots = self.reachable_slots(&[st.vein_toggle, st.vein_ridged]);
        let final_slots = self.reachable_slots(&[st.final_density]);
        let layers = (LANES as i32 / (cw * cw)).min(ch);
        let beard = beard.filter(|b| !b.is_empty());
        let beard_y = beard.map(|b| b.heights());
        let lava_top = (-54).min(st.sea_level);
        let mut density = [0.0f64; LANES];
        let mut ranges = vec![(0.0f64, 0.0f64); inputs.len()];
        // Rounding slack for the interval tests.
        const EPS: f64 = 1.0e-9;
        for i in 0..nxz {
            for k in 0..nxz {
                let c4 = [
                    &corners[i * (nxz + 1) + k],
                    &corners[(i + 1) * (nxz + 1) + k],
                    &corners[i * (nxz + 1) + k + 1],
                    &corners[(i + 1) * (nxz + 1) + k + 1],
                ];
                for j in (0..ny).rev() {
                    let corner = |slot: usize| -> [f64; 8] {
                        let a = slot * stride + j;
                        [
                            c4[0][a],
                            c4[1][a],
                            c4[0][a + 1],
                            c4[1][a + 1],
                            c4[2][a],
                            c4[3][a],
                            c4[2][a + 1],
                            c4[3][a + 1],
                        ]
                    };
                    let (bx, by, bz) = (x0 + i as i32 * cw, st.min_y + j as i32 * ch, z0 + k as i32 * cw);
                    let top = by + ch - 1;
                    let mut range = |slot: usize| {
                        let c = corner(slot);
                        ranges[slot] = c.iter().fold((c[0], c[0]), |r, v| (r.0.min(*v), r.1.max(*v)));
                    };
                    final_slots.iter().for_each(|s| range(*s));
                    let in_veins = st.ore_veins && top >= -60 && by <= 50;
                    if in_veins {
                        vein_slots.iter().for_each(|s| range(*s));
                    }
                    let shaped = beard_y.is_some_and(|(lo, hi)| top >= lo && by <= hi);
                    // Without a strong enough toggle no block of the cell is part of a vein.
                    let veins = in_veins && {
                        let (lo, hi) = g.bounds(st.vein_toggle, &ranges, (by, top));
                        lo.abs().max(hi.abs()) >= 0.4f32 as f64 - EPS
                    };
                    if !shaped {
                        let (lo, hi) = g.bounds(st.final_density, &ranges, (by, top));
                        if lo > EPS && !veins {
                            chunk.fill_cell(bx, by, bz, cw, ch, |_| st.default_block);
                            continue;
                        }
                        // Open cell: a single fluid level all around means no aquifer barrier.
                        // The layers next to the lava sea have their own rules.
                        if hi < -EPS {
                            let fluid = if !st.aquifers {
                                (by >= lava_top || top < lava_top).then(|| st.global_fluid(by))
                            } else if by > lava_top + 1 {
                                self.uniform_fluid(by).filter(|f| self.uniform_fluid(top) == Some(*f))
                            } else {
                                None
                            };
                            if let Some(f) = fluid {
                                chunk.fill_cell(bx, by, bz, cw, ch, |y| f.at(y));
                                continue;
                            }
                        }
                    }
                    let mut hi = ch;
                    while hi > 0 {
                        let lo = hi - layers;
                        let positions = move || {
                            (lo..hi)
                                .rev()
                                .flat_map(move |dy| (0..cw).flat_map(move |dx| (0..cw).map(move |dz| (dx, dy, dz))))
                        };
                        self.lanes.set_cell(positions().map(|(dx, dy, dz)| (bx + dx, by + dy, bz + dz)));
                        for slot in &final_slots {
                            // `cell_lerp_xyz` with the x and y steps shared along z.
                            let c = corner(*slot);
                            let out = self.lanes.preset(g.interpolated[*slot]);
                            let mut l = 0;
                            for dy in (lo..hi).rev() {
                                let ty = dy as f64 / ch as f64;
                                for dx in 0..cw {
                                    let tx = dx as f64 / cw as f64;
                                    let a = lerp2(tx, ty, c[0], c[1], c[2], c[3]);
                                    let b = lerp2(tx, ty, c[4], c[5], c[6], c[7]);
                                    for dz in 0..cw {
                                        out[l] = lerp(dz as f64 / cw as f64, a, b);
                                        l += 1;
                                    }
                                }
                            }
                        }
                        let all = self.lanes.all();
                        self.lanes.eval(g, st.final_density, all);
                        let n = self.lanes.values(st.final_density).len();
                        density[..n].copy_from_slice(self.lanes.values(st.final_density));
                        let mut toggle = [0.0; LANES];
                        let mut ridged = [0.0; LANES];
                        if veins {
                            for slot in &vein_slots {
                                let c = corner(*slot);
                                let out = self.lanes.preset(g.interpolated[*slot]);
                                for (l, (dx, dy, dz)) in positions().enumerate() {
                                    out[l] = cell_lerp_yxz(
                                        &c,
                                        dx as f64 / cw as f64,
                                        dy as f64 / ch as f64,
                                        dz as f64 / cw as f64,
                                    );
                                }
                            }
                            self.lanes.eval(g, st.vein_toggle, all);
                            self.lanes.eval(g, st.vein_ridged, all);
                            toggle[..n].copy_from_slice(self.lanes.values(st.vein_toggle));
                            ridged[..n].copy_from_slice(self.lanes.values(st.vein_ridged));
                        }
                        for (l, (dx, dy, dz)) in positions().enumerate() {
                            let (x, y, z) = (bx + dx, by + dy, bz + dz);
                            let mut d = density[l];
                            if shaped && let Some(b) = beard {
                                d += b.density(x, y, z);
                            }
                            let state = match self.substance(x, y, z, d) {
                                Some(s) => {
                                    if self.schedule_fluid && s != AIR {
                                        chunk.mark_post_process(x, y, z);
                                    }
                                    s
                                }
                                None if veins => self.vein(x, y, z, toggle[l], ridged[l]).unwrap_or(st.default_block),
                                None => st.default_block,
                            };
                            if state != AIR {
                                chunk.put(x, y, z, state);
                            }
                        }
                        hi = lo;
                    }
                }
            }
        }
        chunk.prime_worldgen_heightmaps();
    }

    /// `iterateNoiseColumn`: the terrain states of one block column before surface rules, bottom
    /// up. Structures are never taken into account.
    pub fn column(&mut self, x: i32, z: i32) -> Vec<u16> {
        let st = self.st;
        let g = &st.graph;
        let (cw, ch) = (st.cell_w, st.cell_h);
        let ny = (st.height / ch) as usize;
        let slots = self.reachable_slots(&[st.final_density]);
        let (bx, bz) = (x.div_euclid(cw) * cw, z.div_euclid(cw) * cw);
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let key = (bx + dx * cw, bz + dz * cw);
            if self.corner_columns.contains_key(&key) {
                continue;
            }
            self.lanes
                .set_column(key.0, key.1, (0..=ny as i32).map(|j| st.min_y + j * ch));
            let all = self.lanes.all();
            let mut v = Vec::with_capacity(slots.len());
            for slot in &slots {
                let super::density::Node::Interpolated { input, .. } =
                    g.nodes[g.interpolated[*slot] as usize]
                else {
                    unreachable!()
                };
                self.lanes.eval(g, input, all);
                v.push(self.lanes.values(input).to_vec());
            }
            self.corner_columns.insert(key, v);
        }
        let c: Vec<&Vec<Vec<f64>>> = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .iter()
            .map(|(dx, dz)| &self.corner_columns[&(bx + dx * cw, bz + dz * cw)])
            .collect();
        let (tx, tz) = ((x - bx) as f64 / cw as f64, (z - bz) as f64 / cw as f64);
        let mut density = Vec::with_capacity(st.height as usize);
        let mut lo = 0;
        while lo < st.height {
            let hi = (lo + LANES as i32).min(st.height);
            self.lanes.set_cell((lo..hi).map(|y| (x, st.min_y + y, z)));
            for (i, slot) in slots.iter().enumerate() {
                let out = self.lanes.preset(g.interpolated[*slot]);
                for (l, y) in (lo..hi).enumerate() {
                    let j = (y / ch) as usize;
                    let k = [
                        c[0][i][j],
                        c[1][i][j],
                        c[0][i][j + 1],
                        c[1][i][j + 1],
                        c[2][i][j],
                        c[3][i][j],
                        c[2][i][j + 1],
                        c[3][i][j + 1],
                    ];
                    out[l] = cell_lerp_xyz(&k, tx, (y % ch) as f64 / ch as f64, tz);
                }
            }
            let all = self.lanes.all();
            self.lanes.eval(g, st.final_density, all);
            density.extend_from_slice(self.lanes.values(st.final_density));
            lo = hi;
        }
        // Top down like the original, so aquifer caches fill in the same way.
        let mut out = vec![AIR; st.height as usize];
        for y in (0..st.height).rev() {
            out[y as usize] = self
                .substance(x, st.min_y + y, z, density[y as usize])
                .unwrap_or(st.default_block);
        }
        out
    }

    fn reachable_slots(&self, roots: &[NodeId]) -> Vec<usize> {
        use super::density::Node;
        let g = &self.st.graph;
        let mut stack = roots.to_vec();
        let mut out = Vec::new();
        while let Some(n) = stack.pop() {
            match &g.nodes[n as usize] {
                Node::Interpolated { slot, .. } => {
                    if !out.contains(slot) {
                        out.push(*slot);
                    }
                }
                Node::Shifted { sx, sy, sz, .. } => stack.extend([sx, sy, sz]),
                Node::Weird { input, .. }
                | Node::Clamp { input, .. }
                | Node::Map { input, .. }
                | Node::AddConst { input, .. }
                | Node::MulConst { input, .. }
                | Node::FlatCache { input, .. } => stack.push(*input),
                Node::RangeChoice { input, inside, outside, .. } => stack.extend([input, inside, outside]),
                Node::Add(a, b) | Node::Mul(a, b) | Node::Min(a, b) | Node::Max(a, b) => stack.extend([a, b]),
                _ => {}
            }
        }
        out
    }

    /// `OreVeinifier`.
    fn vein(&mut self, x: i32, y: i32, z: i32, toggle: f64, ridged: f64) -> Option<u16> {
        let (blocks, lo, hi) =
            if toggle > 0.0 { (&self.st.vein.copper, 0, 50) } else { (&self.st.vein.iron, -60, -8) };
        let (a, b) = (hi - y, y - lo);
        if a < 0 || b < 0 {
            return None;
        }
        let abs = toggle.abs();
        let d1 = clamped_map(a.min(b) as f64, 0.0, 20.0, -0.2, 0.0);
        if abs + d1 < 0.4f32 as f64 {
            return None;
        }
        let mut r = self.st.ore_random.at(x, y, z);
        if r.next_f32() > 0.7 || ridged >= 0.0 {
            return None;
        }
        let d2 = clamped_map(abs, 0.4f32 as f64, 0.6f32 as f64, 0.1f32 as f64, 0.3f32 as f64);
        if (r.next_f32() as f64) < d2 && self.point(self.st.vein_gap, x, y, z) > -0.3f32 as f64 {
            Some(if r.next_f32() < 0.02 { blocks[1] } else { blocks[0] })
        } else {
            Some(blocks[2])
        }
    }
}

/// `Dimension` settings name helper for custom worlds.
pub fn settings_exist(name: &str) -> bool {
    data::get(&format!("worldgen/noise_settings/{}", strip(name))).is_some()
}

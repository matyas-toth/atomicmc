//! Structures: placement grids, starts, references, terrain adaptation and pieces.

pub mod beard;
pub mod fortress;
pub mod jigsaw;
pub mod mansion;
mod maze;
pub mod mineshaft;
pub mod monument;
pub mod piece;
pub mod scattered;
pub mod stronghold;
pub mod templates;

use super::biome::{self, BiomeSource};
use super::data::{self, f32_of, holder_set, i32_of, str_of};
use super::level::{HeightmapKind, Rand, WorldGenLevel};
use super::noise_chunk::{NoiseChunk, NoiseState};
use super::pipeline::Generator;
use super::proto::is_opaque;
use super::random::{LegacyRandom, RandomSource, Rng, WorldgenRandom};
use super::template::BoundingBox;
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// `TerrainAdjustment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adapt {
    None,
    Bury,
    BeardThin,
    BeardBox,
    Encapsulate,
}

/// Where a structure generates within its start chunk, plus the deferred piece builder.
pub type Stub<'a> = Option<(BlockPos, Box<dyn FnOnce(&mut Ctx) -> Vec<Piece> + 'a>)>;

/// One structure type (`Structure`).
pub trait Shape: Send + Sync {
    /// `findGenerationPoint`.
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a>;
    /// `afterPlace`.
    fn after_place(&self, _p: &mut Placing, _start: &Start) {}
}

/// `StructurePiece`.
pub struct Piece {
    pub bb: BoundingBox,
    pub body: Box<dyn Body>,
}

pub trait Body: Send + Sync {
    /// `postProcess`; `bb` is the piece's box.
    fn place(&self, bb: &BoundingBox, p: &mut Placing);
    /// Pool pieces take part in terrain adaptation with their own rules.
    fn pool(&self) -> Option<&jigsaw::PoolPiece> {
        None
    }
    fn facing(&self) -> Option<crate::vredstone::Dir> {
        None
    }
}

/// Arguments of `postProcess`.
pub struct Placing<'a> {
    pub l: &'a mut dyn WorldGenLevel,
    pub r: Rand<'a>,
    /// Writable area of the chunk being decorated.
    pub area: BoundingBox,
    pub cx: i32,
    pub cz: i32,
    /// Centre of the first piece at its lowest y.
    pub pivot: BlockPos,
    pub source: &'a Generator,
    pub def: &'static Def,
    /// Start chunk of the structure (canonical owner of order dependent state).
    pub start: (i32, i32),
}

/// `StructureStart`.
pub struct Start {
    pub def: &'static Def,
    pub cx: i32,
    pub cz: i32,
    pub pieces: Vec<Piece>,
    /// Union of the pieces, inflated when the structure adapts terrain.
    pub bb: BoundingBox,
}

impl Start {
    pub fn place(&self, p: &mut Placing) {
        let first = &self.pieces[0].bb;
        let c = first.center();
        p.pivot = BlockPos::new(c.x, first.min.y, c.z);
        for piece in &self.pieces {
            if piece.bb.intersects(&p.area) {
                piece.body.place(&piece.bb, p);
            }
        }
        self.def.shape.after_place(p, self);
    }
}

/// `Structure.GenerationContext`.
pub struct Ctx<'a> {
    pub source: &'a Generator,
    pub cx: i32,
    pub cz: i32,
    pub r: WorldgenRandom,
    columns: FxHashMap<(i32, i32), Rc<Vec<u16>>>,
    chunks: FxHashMap<(i32, i32), NoiseChunk<'a>>,
}

impl<'a> Ctx<'a> {
    pub fn new(source: &'a Generator, cx: i32, cz: i32) -> Self {
        let mut r = WorldgenRandom::legacy(0);
        r.set_large_feature_seed(source.noise.seed, cx, cz);
        Ctx { source, cx, cz, r, columns: FxHashMap::default(), chunks: FxHashMap::default() }
    }

    pub fn noise(&self) -> &'a NoiseState {
        &self.source.noise
    }

    pub fn min_y(&self) -> i32 {
        self.source.noise.dim.min_y()
    }

    /// Inclusive.
    pub fn max_y(&self) -> i32 {
        self.min_y() + self.source.noise.dim.height() - 1
    }

    pub fn sea_level(&self) -> i32 {
        self.source.noise.sea_level
    }

    /// `getBaseColumn`: states from the generator's `min_y` up.
    pub fn column(&mut self, x: i32, z: i32) -> Rc<Vec<u16>> {
        if let Some(c) = self.columns.get(&(x, z)) {
            return c.clone();
        }
        let st = &self.source.noise;
        let n = self.chunks.entry((x >> 4, z >> 4)).or_insert_with(|| NoiseChunk::new(st, x >> 4, z >> 4));
        let c = Rc::new(n.column(x, z));
        self.columns.insert((x, z), c.clone());
        c
    }

    /// `NoiseColumn.getBlock(y)`.
    pub fn column_block(&mut self, x: i32, y: i32, z: i32) -> u16 {
        let i = y - self.source.noise.min_y;
        let c = self.column(x, z);
        if i < 0 { 0 } else { c.get(i as usize).copied().unwrap_or(0) }
    }

    /// `getFirstFreeHeight` (= `getBaseHeight`).
    pub fn first_free(&mut self, x: i32, z: i32, kind: HeightmapKind) -> i32 {
        let c = self.column(x, z);
        match c.iter().rposition(|s| is_opaque(kind as usize, *s)) {
            Some(y) => self.source.noise.min_y + y as i32 + 1,
            None => self.min_y(),
        }
    }

    /// `getFirstOccupiedHeight`.
    pub fn first_occupied(&mut self, x: i32, z: i32, kind: HeightmapKind) -> i32 {
        self.first_free(x, z, kind) - 1
    }

    /// `getCornerHeights`.
    pub fn corner_heights(&mut self, x: i32, dx: i32, z: i32, dz: i32) -> [i32; 4] {
        let k = HeightmapKind::WorldSurfaceWg;
        [
            self.first_occupied(x, z, k),
            self.first_occupied(x, z + dz, k),
            self.first_occupied(x + dx, z, k),
            self.first_occupied(x + dx, z + dz, k),
        ]
    }

    /// `getLowestY(context, minX, minZ, maxX, maxZ)`.
    pub fn lowest_y(&mut self, x: i32, z: i32, dx: i32, dz: i32) -> i32 {
        self.corner_heights(x, dx, z, dz).into_iter().min().unwrap()
    }

    /// `getMeanFirstOccupiedHeight`.
    pub fn mean_height(&mut self, x: i32, dx: i32, z: i32, dz: i32) -> i32 {
        self.corner_heights(x, dx, z, dz).into_iter().sum::<i32>() / 4
    }

    pub fn biome(&self, p: BlockPos) -> u8 {
        self.source.noise.biome_at_quart(p.x >> 2, p.y >> 2, p.z >> 2)
    }

    /// `ChunkPos.getMiddleBlockX/Z`.
    pub fn middle(&self) -> (i32, i32) {
        (self.cx * 16 + 8, self.cz * 16 + 8)
    }
}

/// A registered structure.
pub struct Def {
    pub name: &'static str,
    /// Decoration step ordinal.
    pub step: usize,
    /// Position among the structures of the same step (`setFeatureSeed` index).
    pub index: i32,
    pub adapt: Adapt,
    /// Allowed biomes as a bit mask.
    pub biomes: u128,
    /// Whether any spawn category is overridden inside the structure.
    pub spawn_overrides: bool,
    pub shape: Box<dyn Shape>,
}

const STEPS: [&str; 11] = [
    "raw_generation",
    "lakes",
    "local_modifications",
    "underground_structures",
    "surface_structures",
    "strongholds",
    "underground_ores",
    "underground_decoration",
    "fluid_springs",
    "vegetal_decoration",
    "top_layer_modification",
];

/// All structures in registry order.
pub fn defs() -> &'static [Def] {
    static D: OnceLock<Vec<Def>> = OnceLock::new();
    D.get_or_init(|| {
        let mut per_step = [0; 11];
        data::list("worldgen/structure")
            .into_iter()
            .filter_map(|(name, v)| {
                let step = STEPS.iter().position(|s| *s == str_of(&v["step"]))?;
                let index = per_step[step];
                per_step[step] += 1;
                let adapt = match str_of(&v["terrain_adaptation"]) {
                    "bury" => Adapt::Bury,
                    "beard_thin" => Adapt::BeardThin,
                    "beard_box" => Adapt::BeardBox,
                    "encapsulate" => Adapt::Encapsulate,
                    _ => Adapt::None,
                };
                let spawn_overrides = v.get("spawn_overrides").and_then(|o| o.as_object()).is_some_and(|o| !o.is_empty());
                Some(Def { name, step, index, adapt, biomes: biome_mask(&v["biomes"]), spawn_overrides, shape: shape(v)? })
            })
            .collect()
    })
}

fn biome_mask(v: &'static Value) -> u128 {
    holder_set("worldgen/biome", v).into_iter().fold(0, |m, b| m | 1 << biome::biome_id(b))
}

fn shape(v: &'static Value) -> Option<Box<dyn Shape>> {
    Some(match str_of(&v["type"]) {
        "jigsaw" => Box::new(jigsaw::Jigsaws::parse(v)),
        "buried_treasure" => Box::new(templates::BuriedTreasure),
        "igloo" => Box::new(templates::Igloo),
        "nether_fossil" => Box::new(templates::NetherFossil(v)),
        "ocean_ruin" => Box::new(templates::OceanRuin::parse(v)),
        "shipwreck" => Box::new(templates::Shipwreck { beached: v["is_beached"].as_bool().unwrap_or(false) }),
        "ruined_portal" => Box::new(templates::RuinedPortal::parse(v)),
        "end_city" => Box::new(templates::EndCity),
        "desert_pyramid" => Box::new(scattered::Scattered::DesertPyramid),
        "jungle_temple" => Box::new(scattered::Scattered::JungleTemple),
        "mineshaft" => Box::new(mineshaft::Mineshaft { mesa: str_of(&v["mineshaft_type"]) == "mesa" }),
        "fortress" => Box::new(fortress::Fortress),
        "woodland_mansion" => Box::new(mansion::Mansion),
        "ocean_monument" => Box::new(monument::Monument),
        "stronghold" => Box::new(stronghold::Stronghold),
        "swamp_hut" => Box::new(scattered::Scattered::SwampHut),
        _ => return None,
    })
}

enum Placement {
    Spread { spacing: i32, separation: i32, triangular: bool },
    Rings { distance: i32, spread: i32, count: i32, biomes: u128 },
}

enum Reducer {
    Default,
    Type1,
    Type2,
    Type3,
}

/// `StructureSet`.
struct Set {
    name: &'static str,
    placement: Placement,
    salt: i32,
    frequency: f32,
    reducer: Reducer,
    /// Structure set that must not start within some chunks.
    exclusion: Option<(&'static str, i32)>,
    /// Structure index (into [`defs`]) and weight.
    entries: Vec<(usize, i32)>,
}

fn sets() -> &'static [Set] {
    static S: OnceLock<Vec<Set>> = OnceLock::new();
    S.get_or_init(|| {
        data::list("worldgen/structure_set")
            .into_iter()
            .map(|(name, v)| {
                let p = &v["placement"];
                let i = |k: &str| i32_of(&p[k]);
                Set {
                    name,
                    placement: match str_of(&p["type"]) {
                        "concentric_rings" => Placement::Rings {
                            distance: i("distance"),
                            spread: i("spread"),
                            count: i("count"),
                            biomes: biome_mask(&p["preferred_biomes"]),
                        },
                        _ => Placement::Spread {
                            spacing: i("spacing"),
                            separation: i("separation"),
                            triangular: str_of(&p["spread_type"]) == "triangular",
                        },
                    },
                    salt: i("salt"),
                    frequency: p.get("frequency").map_or(1.0, f32_of),
                    reducer: match str_of(&p["frequency_reduction_method"]) {
                        "legacy_type_1" => Reducer::Type1,
                        "legacy_type_2" => Reducer::Type2,
                        "legacy_type_3" => Reducer::Type3,
                        _ => Reducer::Default,
                    },
                    exclusion: p.get("exclusion_zone").map(|e| (str_of(&e["other_set"]), i32_of(&e["chunk_count"]))),
                    entries: v["structures"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|e| {
                            let n = str_of(&e["structure"]);
                            Some((defs().iter().position(|d| d.name == n)?, i32_of(&e["weight"])))
                        })
                        .collect(),
                }
            })
            .collect()
    })
}

/// One stronghold slot: the chunk its biome search starts from and that search's random.
#[derive(Clone, Copy)]
struct Ring {
    chunk: (i32, i32),
    random: Rng,
    /// Final chunk once searched.
    found: Option<(i32, i32)>,
}

/// `ChunkGeneratorStructureState` plus the start cache of one generator.
pub struct Structures {
    seed: i64,
    /// Sets that can generate in this dimension.
    sets: Vec<&'static Set>,
    /// Subset of `sets` that can override natural spawns.
    spawn_sets: Vec<&'static Set>,
    rings: Mutex<Vec<Ring>>,
    starts: Mutex<FxHashMap<(i32, i32), Arc<[Arc<Start>]>>>,
    spawn_starts: Mutex<FxHashMap<(i32, i32), Arc<[Arc<Start>]>>>,
    /// Structures by the name of their set and the chunk they start in. All chunks around one ask for it at the same
    /// time, and a large one takes long: the first thread makes it, the others wait.
    made: Mutex<FxHashMap<(&'static str, i32, i32), Cell>>,
}

type Cell = Arc<OnceLock<Option<Arc<Start>>>>;

/// Bound of the start cache. Nearly all entries are empty.
const START_CACHE: usize = 16_384;

/// References of one chunk: per structure the starts whose box touches it, in `LongOpenHashSet`
/// iteration order.
pub type References = Vec<(&'static Def, Vec<Arc<Start>>)>;

impl Structures {
    pub fn new(st: &NoiseState, enabled: bool) -> Self {
        let name = match &st.biomes {
            BiomeSource::MultiNoise(p) if std::ptr::eq(*p, super::biome::ParameterList::nether()) => "nether",
            _ => "overworld",
        };
        let possible = st.biomes.possible(name).into_iter().fold(0u128, |m, b| m | 1 << b);
        let sets: Vec<&'static Set> = if enabled {
            sets().iter().filter(|s| s.entries.iter().any(|e| defs()[e.0].biomes & possible != 0)).collect()
        } else {
            Vec::new()
        };
        let spawn_sets: Vec<&'static Set> = sets
            .iter()
            .copied()
            .filter(|s| s.entries.iter().any(|e| defs()[e.0].spawn_overrides))
            .collect();
        let rings = sets
            .iter()
            .find_map(|s| match s.placement {
                Placement::Rings { distance, spread, count, .. } => Some(ring_slots(st.seed, distance, spread, count)),
                _ => None,
            })
            .unwrap_or_default();
        Structures {
            seed: st.seed,
            sets,
            spawn_sets,
            rings: Mutex::new(rings),
            starts: Mutex::default(),
            spawn_starts: Mutex::default(),
            made: Mutex::default(),
        }
    }

    pub fn trim(&self) {
        self.trim_starts();
        self.spawn_starts.lock().clear();
    }

    pub fn trim_starts(&self) {
        self.starts.lock().clear();
        self.made.lock().clear();
    }

    pub fn enabled(&self) -> bool {
        !self.sets.is_empty()
    }

    /// `isStructureChunk`.
    fn is_start(&self, g: &NoiseState, s: &Set, x: i32, z: i32) -> bool {
        self.in_grid(g, s, x, z)
            && self.passes_frequency(s, x, z)
            && s.exclusion.is_none_or(|(other, n)| {
                let Some(o) = sets().iter().find(|s| s.name == other) else {
                    return true;
                };
                !(x - n..=x + n).any(|i| (z - n..=z + n).any(|k| self.is_start(g, o, i, k)))
            })
    }

    fn in_grid(&self, g: &NoiseState, s: &Set, x: i32, z: i32) -> bool {
        match s.placement {
            Placement::Spread { spacing, separation, .. } => {
                if spacing == 1 && separation == 0 {
                    return true;
                }
                spread_chunk(self.seed, s, x.div_euclid(spacing), z.div_euclid(spacing)) == (x, z)
            }
            Placement::Rings { biomes, .. } => {
                // The biome search moves a slot at most 112 blocks from the chunk centre.
                let mut rings = self.rings.lock();
                for r in rings.iter_mut() {
                    if (r.chunk.0 - x).abs() > 8 || (r.chunk.1 - z).abs() > 8 {
                        continue;
                    }
                    if self.resolve(g, r, biomes) == (x, z) {
                        return true;
                    }
                }
                false
            }
        }
    }

    /// `findBiomeHorizontal(centre, 0, 112)` for a ring slot.
    fn resolve(&self, g: &NoiseState, r: &mut Ring, biomes: u128) -> (i32, i32) {
        if let Some(f) = r.found {
            return f;
        }
        let (qx, qz) = ((r.chunk.0 * 16 + 8) >> 2, (r.chunk.1 * 16 + 8) >> 2);
        let mut n = 0;
        let mut at = None;
        let mut last = None;
        for dz in -28..=28 {
            for dx in -28..=28 {
                if biomes >> g.biome_scan(qx + dx, 0, qz + dz, &mut last) & 1 != 0 {
                    if at.is_none() || r.random.next_int(n + 1) == 0 {
                        at = Some(((qx + dx) * 4 >> 4, (qz + dz) * 4 >> 4));
                    }
                    n += 1;
                }
            }
        }
        let f = at.unwrap_or(r.chunk);
        r.found = Some(f);
        f
    }

    /// `applyAdditionalChunkRestrictions`.
    fn passes_frequency(&self, s: &Set, x: i32, z: i32) -> bool {
        let p = s.frequency;
        if p >= 1.0 {
            return true;
        }
        let mut r = WorldgenRandom::legacy(0);
        match s.reducer {
            Reducer::Default => {
                // The original passes (salt, x, z) into (regionX, regionZ, salt).
                r.set_large_feature_with_salt(self.seed, s.salt, x, z);
                r.next_f32() < p
            }
            Reducer::Type1 => {
                r.set_seed(((x >> 4) ^ ((z >> 4) << 4)) as i64 ^ self.seed);
                r.next_i32();
                r.next_int((1.0 / p) as i32) == 0
            }
            Reducer::Type2 => {
                r.set_large_feature_with_salt(self.seed, x, z, 10_387_320);
                r.next_f32() < p
            }
            Reducer::Type3 => {
                r.set_large_feature_seed(self.seed, x, z);
                r.next_f64() < p as f64
            }
        }
    }

    /// `createStructures` for one chunk, cached.
    pub fn starts(&self, g: &Generator, cx: i32, cz: i32) -> Arc<[Arc<Start>]> {
        self.starts_for(g, &self.sets, &self.starts, cx, cz)
    }

    fn starts_for(
        &self,
        g: &Generator,
        sets: &[&'static Set],
        cache: &Mutex<FxHashMap<(i32, i32), Arc<[Arc<Start>]>>>,
        cx: i32,
        cz: i32,
    ) -> Arc<[Arc<Start>]> {
        if let Some(s) = cache.lock().get(&(cx, cz)) {
            return s.clone();
        }
        let mut out = Vec::new();
        for s in sets {
            if self.is_start(&g.noise, s, cx, cz) {
                out.extend(self.start(g, s, cx, cz));
            }
        }
        let out: Arc<[Arc<Start>]> = out.into();
        let mut c = cache.lock();
        if c.len() >= START_CACHE {
            c.retain(|k, _| (k.0 - cx).abs() <= 24 && (k.1 - cz).abs() <= 24);
        }
        c.entry((cx, cz)).or_insert(out).clone()
    }

    /// The structure of a set that starts in a chunk, made once.
    fn start(&self, g: &Generator, s: &Set, cx: i32, cz: i32) -> Option<Arc<Start>> {
        let cell = {
            let mut made = self.made.lock();
            if made.len() >= START_CACHE {
                made.retain(|k, _| (k.1 - cx).abs() <= 24 && (k.2 - cz).abs() <= 24);
            }
            made.entry((s.name, cx, cz)).or_default().clone()
        };
        cell.get_or_init(|| self.create(g, s, cx, cz)).clone()
    }

    fn create(&self, g: &Generator, s: &Set, cx: i32, cz: i32) -> Option<Arc<Start>> {
        if s.entries.len() == 1 {
            return generate(g, &defs()[s.entries[0].0], cx, cz);
        }
        let mut list = s.entries.clone();
        let mut r = WorldgenRandom::legacy(0);
        r.set_large_feature_seed(self.seed, cx, cz);
        let mut total: i32 = list.iter().map(|e| e.1).sum();
        while !list.is_empty() {
            let mut n = r.next_int(total);
            let i = list
                .iter()
                .position(|e| {
                    n -= e.1;
                    n < 0
                })
                .unwrap_or(0);
            if let Some(s) = generate(g, &defs()[list[i].0], cx, cz) {
                return Some(s);
            }
            total -= list.remove(i).1;
        }
        None
    }

    /// `createReferences`: starts within 8 chunks whose box touches the chunk.
    pub fn references(&self, g: &Generator, cx: i32, cz: i32) -> References {
        if self.sets.is_empty() {
            return Vec::new();
        }
        self.references_for(g, cx, cz, &self.sets, &self.starts)
    }

    /// References restricted to structures that override natural spawns. Spawning only needs
    /// these, and skipping the rest avoids resolving unrelated structure placements (such as
    /// concentric stronghold rings).
    pub fn spawn_references(&self, g: &Generator, cx: i32, cz: i32) -> References {
        if self.spawn_sets.is_empty() {
            return Vec::new();
        }
        self.references_for(g, cx, cz, &self.spawn_sets, &self.spawn_starts)
    }

    fn references_for(
        &self,
        g: &Generator,
        cx: i32,
        cz: i32,
        sets: &[&'static Set],
        cache: &Mutex<FxHashMap<(i32, i32), Arc<[Arc<Start>]>>>,
    ) -> References {
        let mut found: Vec<Arc<Start>> = Vec::new();
        for x in cx - 8..=cx + 8 {
            for z in cz - 8..=cz + 8 {
                for s in self.starts_for(g, sets, cache, x, z).iter() {
                    if s.bb.intersects_xz(cx * 16, cz * 16, cx * 16 + 15, cz * 16 + 15) {
                        found.push(s.clone());
                    }
                }
            }
        }
        let mut out: References = Vec::new();
        for d in defs() {
            let v: Vec<Arc<Start>> = found.iter().filter(|s| std::ptr::eq(s.def, d)).cloned().collect();
            if !v.is_empty() {
                let keys: Vec<i64> = v.iter().map(|s| s.cx as u32 as i64 | (s.cz as i64) << 32).collect();
                out.push((d, long_set_order(&keys).into_iter().map(|i| v[i].clone()).collect()));
            }
        }
        out
    }

    /// Nearest start of any of `wanted` around a chunk (`ChunkGenerator.findNearestMapStructure`);
    /// returns the block position the locate command reports.
    pub fn locate(
        &self,
        g: &Generator,
        wanted: &[&str],
        x: i32,
        z: i32,
        radius: i32,
    ) -> Option<(BlockPos, &'static str)> {
        let (cx, cz) = (x >> 4, z >> 4);
        let mut best: Option<(i64, BlockPos, &'static str)> = None;
        let dist = |p: BlockPos| {
            let (a, b) = ((p.x - x) as i64, (p.z - z) as i64);
            a * a + b * b
        };
        let matching = |s: &Set| s.entries.iter().any(|e| wanted.contains(&defs()[e.0].name));
        for s in self.sets.iter().filter(|s| matching(s)) {
            if let Placement::Rings { biomes, .. } = s.placement {
                let mut rings = self.rings.lock();
                for r in rings.iter_mut() {
                    let f = self.resolve(&g.noise, r, biomes);
                    let p = BlockPos::new(f.0 * 16 + 8, 32, f.1 * 16 + 8);
                    if best.is_none_or(|b| dist(p) < b.0) {
                        best = Some((dist(p), BlockPos::new(f.0 * 16, 0, f.1 * 16), defs()[s.entries[0].0].name));
                    }
                }
            }
        }
        for ring in 0..=radius {
            let mut any = false;
            for s in self.sets.iter().filter(|s| matching(s)) {
                let Placement::Spread { spacing, .. } = s.placement else {
                    continue;
                };
                let offset = if s.name == "buried_treasures" { 9 } else { 0 };
                // Vanilla takes the first one of a ring, whichever is nearer.
                'ring: for i in -ring..=ring {
                    let edge = i.abs() == ring;
                    for k in -ring..=ring {
                        if !edge && k.abs() != ring {
                            continue;
                        }
                        let (qx, qz) = (cx + spacing * i, cz + spacing * k);
                        let (sx, sz) = spread_chunk(self.seed, s, qx.div_euclid(spacing), qz.div_euclid(spacing));
                        if !self.is_start(&g.noise, s, sx, sz) {
                            continue;
                        }
                        for st in self.starts(g, sx, sz).iter() {
                            if wanted.contains(&st.def.name)
                                && s.entries.iter().any(|e| defs()[e.0].name == st.def.name)
                            {
                                let p = BlockPos::new(sx * 16 + offset, 0, sz * 16 + offset);
                                if best.is_none_or(|b| dist(p) < b.0) {
                                    best = Some((dist(p), p, st.def.name));
                                }
                                any = true;
                                break 'ring;
                            }
                        }
                    }
                }
            }
            if any {
                break;
            }
        }
        best.map(|b| (b.1, b.2))
    }
}

/// `RandomSpreadStructurePlacement.getPotentialStructureChunk` for a grid region.
fn spread_chunk(seed: i64, s: &Set, rx: i32, rz: i32) -> (i32, i32) {
    let Placement::Spread { spacing, separation, triangular } = s.placement else {
        return (i32::MIN, i32::MIN);
    };
    let mut r = WorldgenRandom::legacy(0);
    r.set_large_feature_with_salt(seed, rx, rz, s.salt);
    let n = spacing - separation;
    let mut eval = || {
        if triangular { (r.next_int(n) + r.next_int(n)) / 2 } else { r.next_int(n) }
    };
    let (a, b) = (eval(), eval());
    (rx * spacing + a, rz * spacing + b)
}

/// The random part of `generateRingPositions`.
fn ring_slots(seed: i64, distance: i32, mut spread: i32, count: i32) -> Vec<Ring> {
    use std::f64::consts::PI;
    let mut r = LegacyRandom::new(seed);
    let mut d = r.next_f64() * PI * 2.0;
    let (mut i, mut ring) = (0, 0);
    let mut out = Vec::with_capacity(count as usize);
    for n in 0..count {
        let d1 = (4 * distance + distance * ring * 6) as f64 + (r.next_f64() - 0.5) * (distance as f64 * 2.5);
        // Math.round
        let x = (d.cos() * d1 + 0.5).floor() as i32;
        let z = (d.sin() * d1 + 0.5).floor() as i32;
        out.push(Ring { chunk: (x, z), random: r.fork(), found: None });
        d += PI * 2.0 / spread as f64;
        i += 1;
        if i == spread {
            ring += 1;
            i = 0;
            spread += 2 * spread / (ring + 1);
            spread = spread.min(count - n);
            d += r.next_f64() * PI * 2.0;
        }
    }
    out
}

/// `Structure.generate`.
fn generate(g: &Generator, d: &'static Def, cx: i32, cz: i32) -> Option<Arc<Start>> {
    generate_if(g, d, cx, cz, false)
}

/// [`generate`] in any biome (`/place structure`).
pub fn generate_anywhere(g: &Generator, d: &'static Def, cx: i32, cz: i32) -> Option<Arc<Start>> {
    generate_if(g, d, cx, cz, true)
}

fn generate_if(g: &Generator, d: &'static Def, cx: i32, cz: i32, anywhere: bool) -> Option<Arc<Start>> {
    let mut c = Ctx::new(g, cx, cz);
    let (p, build) = d.shape.find(&mut c)?;
    if !anywhere && d.biomes >> c.biome(p) & 1 == 0 {
        return None;
    }
    let pieces = build(&mut c);
    let bb = BoundingBox::union(pieces.iter().map(|p| &p.bb))?;
    let bb = if d.adapt == Adapt::None { bb } else { bb.inflated(12, 12, 12) };
    Some(Arc::new(Start { def: d, cx, cz, pieces, bb }))
}

/// Iteration order of a fastutil `LongOpenHashSet` after inserting `keys` in order.
fn long_set_order(keys: &[i64]) -> Vec<usize> {
    if keys.len() < 2 {
        return (0..keys.len()).collect();
    }
    let slot = |k: i64, mask: usize| {
        let h = (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let h = h ^ (h >> 32);
        (h ^ (h >> 16)) as u32 as usize & mask
    };
    const EMPTY: usize = usize::MAX;
    let mut table = vec![EMPTY; 32];
    let mut zero = None;
    let mut size = 0;
    let put = |t: &mut Vec<usize>, i: usize| {
        let mask = t.len() - 1;
        let mut p = slot(keys[i], mask);
        while t[p] != EMPTY {
            p = (p + 1) & mask;
        }
        t[p] = i;
    };
    for (i, k) in keys.iter().enumerate() {
        if *k == 0 {
            zero = Some(i);
        } else {
            put(&mut table, i);
        }
        let max_fill = (table.len() * 3).div_ceil(4).min(table.len() - 1);
        size += 1;
        if size > max_fill {
            let bigger = vec![EMPTY; table.len() * 2];
            let old = std::mem::replace(&mut table, bigger);
            for i in old.into_iter().rev().filter(|i| *i != EMPTY) {
                put(&mut table, i);
            }
        }
    }
    zero.into_iter().chain(table.into_iter().rev().filter(|i| *i != EMPTY)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DimensionKind::{self, Overworld, TheEnd, TheNether};

    /// Where Paper 1.21.8 sends `/locate structure` from (8, 8), as recorded in the worldgen goldens.
    #[test]
    fn locate_takes_the_first_of_a_ring() {
        let found: [(i64, DimensionKind, &str, (i32, i32)); 9] = [
            (1, Overworld, "mineshaft", (-64, 0)),
            (42, Overworld, "ruined_portal", (-304, -608)),
            (42, TheNether, "bastion_remnant", (-336, 752)),
            (1337, Overworld, "mineshaft", (-128, 96)),
            (1337, TheNether, "bastion_remnant", (-96, -352)),
            (42424242, TheEnd, "end_city", (-896, -928)),
            (-123456789, Overworld, "village_plains", (-208, -496)),
            (-123456789, TheNether, "fortress", (-352, 320)),
            (-123456789, TheEnd, "end_city", (688, 1040)),
        ];
        for (seed, dim, name, at) in found {
            let g = Generator::new(dim, seed);
            let p = g.structures.locate(&g, &[name], 8, 8, 100).map(|f| (f.0.x, f.0.z));
            assert_eq!(p, Some(at), "{name} of {seed}");
        }
    }
    /// Trial chambers, which also decide what spawns in them.
    #[test]
    fn a_structure_is_made_once() {
        let g = Generator::new(Overworld, 42);
        let at = |c: i32| {
            let of = |r: References| r.into_iter().flat_map(|r| r.1).find(|s| s.def.name == "trial_chambers").unwrap();
            [of(g.structures.references(&g, 3005 + c, 998)), of(g.structures.spawn_references(&g, 3005 + c, 998))]
        };
        let all: Vec<Arc<Start>> = std::thread::scope(|s| {
            let at = &at;
            let asked: Vec<_> = (0..8).map(|i| s.spawn(move || at(i % 2))).collect();
            asked.into_iter().flat_map(|a| a.join().unwrap()).collect()
        });
        assert!(all.len() == 16 && all.iter().all(|s| Arc::ptr_eq(s, &all[0])));
    }
}

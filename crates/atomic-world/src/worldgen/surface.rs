//! `SurfaceRules` and `SurfaceSystem`.

use super::biome::{self, biome_id};
use super::data::{block_state, f64_of, i32_of, strip};
use super::density::make_noise;
use super::noise::{NormalNoise, lerp2, map};
use super::noise_chunk::NoiseChunk;
use super::proto::Proto;
use super::random::{PositionalRandom, RandomSource, Rng};
use crate::{Dimension, blocks};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;
use serde_json::Value;

enum Cond {
    Biome(u128),
    Noise {
        noise: usize,
        min: f64,
        max: f64,
    },
    Gradient {
        random: PositionalRandom,
        below: i32,
        above: i32,
    },
    Y {
        y: i32,
        depth_mul: i32,
        add_stone: bool,
    },
    Water {
        offset: i32,
        depth_mul: i32,
        add_stone: bool,
    },
    StoneDepth {
        offset: i32,
        add_surface: bool,
        secondary: i32,
        ceiling: bool,
    },
    Not(Box<Cond>),
    Temperature,
    Steep,
    Hole,
    AbovePreliminary,
}

enum Rule {
    Sequence(Vec<Rule>),
    If(Cond, Box<Rule>),
    Block(u16),
    Bandlands,
}

/// `VerticalAnchor.resolveY` for a generation range.
pub fn anchor(v: &Value, min_y: i32, height: i32) -> i32 {
    if let Some(a) = v.get("absolute") {
        i32_of(a)
    } else if let Some(a) = v.get("above_bottom") {
        min_y + i32_of(a)
    } else {
        height - 1 + min_y - i32_of(&v["below_top"])
    }
}

pub struct SurfaceSystem {
    rule: Rule,
    noises: Vec<NormalNoise>,
    noise_random: PositionalRandom,
    default_block: u16,
    sea_level: i32,
    bands: Vec<u16>,
    offset_noise: NormalNoise,
    surface: NormalNoise,
    secondary: NormalNoise,
    badlands: [NormalNoise; 3],
    iceberg: [NormalNoise; 3],
    eroded_badlands: u8,
    frozen: [u8; 2],
    snow: u16,
    ice: u16,
    water_block: u16,
}

/// `SurfaceRules.Context` for one block.
struct Ctx {
    x: i32,
    y: i32,
    z: i32,
    surface_depth: i32,
    secondary: Option<f64>,
    min_surface: Option<i32>,
    steep: Option<bool>,
    noise: Vec<u8>,
    water: i32,
    above: i32,
    below: i32,
    biome: Option<u8>,
}

struct Parser<'a> {
    random: &'a PositionalRandom,
    noises: Vec<NormalNoise>,
    ids: FxHashMap<String, usize>,
    min_y: i32,
    height: i32,
}

impl Parser<'_> {
    fn rule(&mut self, v: &Value) -> Rule {
        match strip(v["type"].as_str().unwrap_or("")) {
            "sequence" => Rule::Sequence(
                v["sequence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| self.rule(r))
                    .collect(),
            ),
            "condition" => Rule::If(
                self.cond(&v["if_true"]),
                Box::new(self.rule(&v["then_run"])),
            ),
            "block" => Rule::Block(block_state(&v["result_state"])),
            "bandlands" => Rule::Bandlands,
            t => panic!("unknown surface rule {t}"),
        }
    }

    fn cond(&mut self, v: &Value) -> Cond {
        let ty = v["type"].as_str().unwrap_or("");
        match strip(ty) {
            "biome" => {
                let mut m = 0u128;
                for b in v["biome_is"].as_array().unwrap() {
                    m |= 1 << biome_id(strip(b.as_str().unwrap()));
                }
                Cond::Biome(m)
            }
            "noise_threshold" => {
                let name = strip(v["noise"].as_str().unwrap()).to_string();
                let noise = match self.ids.get(&name) {
                    Some(i) => *i,
                    None => {
                        self.noises.push(make_noise(self.random, &name));
                        self.ids.insert(name, self.noises.len() - 1);
                        self.noises.len() - 1
                    }
                };
                Cond::Noise {
                    noise,
                    min: f64_of(&v["min_threshold"]),
                    max: f64_of(&v["max_threshold"]),
                }
            }
            "vertical_gradient" | "paper:optionally_flat_bedrock_condition_source" => {
                let name = v["random_name"].as_str().unwrap();
                Cond::Gradient {
                    random: self
                        .random
                        .from_hash_of(&format!("minecraft:{}", strip(name)))
                        .fork_positional(),
                    below: anchor(&v["true_at_and_below"], self.min_y, self.height),
                    above: anchor(&v["false_at_and_above"], self.min_y, self.height),
                }
            }
            "y_above" => Cond::Y {
                y: anchor(&v["anchor"], self.min_y, self.height),
                depth_mul: i32_of(&v["surface_depth_multiplier"]),
                add_stone: v["add_stone_depth"] == true,
            },
            "water" => Cond::Water {
                offset: i32_of(&v["offset"]),
                depth_mul: i32_of(&v["surface_depth_multiplier"]),
                add_stone: v["add_stone_depth"] == true,
            },
            "stone_depth" => Cond::StoneDepth {
                offset: i32_of(&v["offset"]),
                add_surface: v["add_surface_depth"] == true,
                secondary: i32_of(&v["secondary_depth_range"]),
                ceiling: v["surface_type"] == "ceiling",
            },
            "not" => Cond::Not(Box::new(self.cond(&v["invert"]))),
            "temperature" => Cond::Temperature,
            "steep" => Cond::Steep,
            "hole" => Cond::Hole,
            "above_preliminary_surface" => Cond::AbovePreliminary,
            t => panic!("unknown surface condition {t}"),
        }
    }
}

/// Zoomed biome lookup (`BiomeManager::getBiome`) used by surface rules.
pub type BiomeAt<'a> = dyn FnMut(BlockPos) -> u8 + 'a;

impl SurfaceSystem {
    pub fn new(
        random: &PositionalRandom,
        rule: &Value,
        default_block: u16,
        sea_level: i32,
        dim: Dimension,
    ) -> Self {
        // `WorldGenerationContext`: the level range intersected with the generator range.
        let height = if dim == Dimension::Overworld {
            384
        } else {
            128
        };
        let mut p = Parser {
            random,
            noises: Vec::new(),
            ids: FxHashMap::default(),
            min_y: dim.min_y(),
            height,
        };
        let rule = p.rule(rule);
        let noises = p.noises;
        let n = |s: &str| make_noise(random, s);
        let st = |s: &str| atomic_data::default_state_by_name(s).unwrap();
        SurfaceSystem {
            rule,
            noises,
            noise_random: *random,
            default_block,
            sea_level,
            bands: generate_bands(&mut random.from_hash_of("minecraft:clay_bands")),
            offset_noise: n("clay_bands_offset"),
            surface: n("surface"),
            secondary: n("surface_secondary"),
            badlands: [
                n("badlands_surface"),
                n("badlands_pillar"),
                n("badlands_pillar_roof"),
            ],
            iceberg: [
                n("iceberg_surface"),
                n("iceberg_pillar"),
                n("iceberg_pillar_roof"),
            ],
            eroded_badlands: biome_id("eroded_badlands"),
            frozen: [biome_id("frozen_ocean"), biome_id("deep_frozen_ocean")],
            snow: st("snow_block"),
            ice: st("packed_ice"),
            water_block: st("water"),
        }
    }

    fn surface_depth(&self, x: i32, z: i32) -> i32 {
        let v = self.surface.get(x as f64, 0.0, z as f64);
        (v * 2.75 + 3.0 + self.noise_random.at(x, 0, z).next_f64() * 0.25) as i32
    }

    fn band(&self, x: i32, y: i32, z: i32) -> u16 {
        // Math.round
        let i = (self.offset_noise.get(x as f64, 0.0, z as f64) * 4.0 + 0.5).floor() as i32;
        let n = self.bands.len() as i32;
        self.bands[((y + i + n) % n) as usize]
    }

    fn ctx(&self, x: i32, z: i32) -> Ctx {
        Ctx {
            x,
            y: 0,
            z,
            surface_depth: self.surface_depth(x, z),
            secondary: None,
            min_surface: None,
            steep: None,
            noise: vec![0; self.noises.len()],
            water: i32::MIN,
            above: 0,
            below: 0,
            biome: None,
        }
    }

    fn min_surface_level(&self, c: &mut Ctx, nc: &mut NoiseChunk) -> i32 {
        if let Some(v) = c.min_surface {
            return v;
        }
        let (i, k) = (c.x >> 4 << 4, c.z >> 4 << 4);
        let a = nc.preliminary_surface_level(i, k) as f64;
        let b = nc.preliminary_surface_level(i + 16, k) as f64;
        let d = nc.preliminary_surface_level(i, k + 16) as f64;
        let e = nc.preliminary_surface_level(i + 16, k + 16) as f64;
        let tx = ((c.x & 15) as f32 / 16.0) as f64;
        let tz = ((c.z & 15) as f32 / 16.0) as f64;
        let v = (lerp2(tx, tz, a, b, d, e).floor() as i32)
            .wrapping_add(c.surface_depth)
            .wrapping_sub(8);
        c.min_surface = Some(v);
        v
    }

    fn test(
        &self,
        cond: &Cond,
        c: &mut Ctx,
        nc: &mut NoiseChunk,
        chunk: &Proto,
        biomes: &mut BiomeAt,
    ) -> bool {
        match cond {
            Cond::Biome(m) => {
                let b = *c
                    .biome
                    .get_or_insert_with(|| biomes(BlockPos::new(c.x, c.y, c.z)));
                m >> b & 1 != 0
            }
            Cond::Noise { noise, min, max } => {
                // One threshold test per column; the raw value is cheap enough to recompute only
                // when several thresholds share a noise.
                let _ = &c.noise;
                let v = self.noises[*noise].get(c.x as f64, 0.0, c.z as f64);
                v >= *min && v <= *max
            }
            Cond::Gradient {
                random,
                below,
                above,
            } => {
                if c.y <= *below {
                    true
                } else if c.y >= *above {
                    false
                } else {
                    let d = map(c.y as f64, *below as f64, *above as f64, 1.0, 0.0);
                    (random.at(c.x, c.y, c.z).next_f32() as f64) < d
                }
            }
            Cond::Y {
                y,
                depth_mul,
                add_stone,
            } => c.y + if *add_stone { c.above } else { 0 } >= y + c.surface_depth * depth_mul,
            Cond::Water {
                offset,
                depth_mul,
                add_stone,
            } => {
                c.water == i32::MIN
                    || c.y + if *add_stone { c.above } else { 0 }
                        >= c.water + offset + c.surface_depth * depth_mul
            }
            Cond::StoneDepth {
                offset,
                add_surface,
                secondary,
                ceiling,
            } => {
                let i = if *ceiling { c.below } else { c.above };
                let i1 = if *add_surface { c.surface_depth } else { 0 };
                let i2 = if *secondary == 0 {
                    0
                } else {
                    let s = *c
                        .secondary
                        .get_or_insert_with(|| self.secondary.get(c.x as f64, 0.0, c.z as f64));
                    map(s, -1.0, 1.0, 0.0, *secondary as f64) as i32
                };
                i <= 1 + offset + i1 + i2
            }
            Cond::Not(n) => !self.test(n, c, nc, chunk, biomes),
            Cond::Temperature => {
                let p = BlockPos::new(c.x, c.y, c.z);
                let b = *c.biome.get_or_insert_with(|| biomes(p));
                !biome::warm_enough_to_rain(b, p, self.sea_level)
            }
            Cond::Steep => *c.steep.get_or_insert_with(|| {
                let (i, k) = (c.x & 15, c.z & 15);
                let h = |x: i32, z: i32| chunk.heights[0][((z << 4) | x) as usize] as i32;
                h(i, (k + 1).min(15)) >= h(i, (k - 1).max(0)) + 4
                    || h((i - 1).max(0), k) >= h((i + 1).min(15), k) + 4
            }),
            Cond::Hole => c.surface_depth <= 0,
            Cond::AbovePreliminary => c.y >= self.min_surface_level(c, nc),
        }
    }

    fn apply(
        &self,
        r: &Rule,
        c: &mut Ctx,
        nc: &mut NoiseChunk,
        chunk: &Proto,
        biomes: &mut BiomeAt,
    ) -> Option<u16> {
        match r {
            Rule::Sequence(s) => s.iter().find_map(|r| self.apply(r, c, nc, chunk, biomes)),
            Rule::If(cond, r) => {
                if self.test(cond, c, nc, chunk, biomes) {
                    self.apply(r, c, nc, chunk, biomes)
                } else {
                    None
                }
            }
            Rule::Block(s) => Some(*s),
            Rule::Bandlands => Some(self.band(c.x, c.y, c.z)),
        }
    }

    /// `SurfaceSystem.topMaterial` (carvers uncovering dirt).
    pub fn top_material(
        &self,
        nc: &mut NoiseChunk,
        chunk: &Proto,
        p: BlockPos,
        fluid: bool,
        biomes: &mut BiomeAt,
    ) -> Option<u16> {
        let mut c = self.ctx(p.x, p.z);
        c.y = p.y;
        c.above = 1;
        c.below = 1;
        c.water = if fluid { p.y + 1 } else { i32::MIN };
        self.apply(&self.rule, &mut c, nc, chunk, biomes)
    }

    /// `SurfaceSystem.buildSurface`.
    pub fn build(&self, nc: &mut NoiseChunk, chunk: &mut Proto, biomes: &mut BiomeAt) {
        let (x0, z0) = (chunk.cx * 16, chunk.cz * 16);
        let min_y = chunk.min_y;
        for i in 0..16 {
            for k in 0..16 {
                let (x, z) = (x0 + i, z0 + k);
                let top = |chunk: &Proto| chunk.heights[0][((k << 4) | i) as usize] as i32 + min_y;
                let h = top(chunk);
                let b = biomes(BlockPos::new(x, if nc.st.legacy { 0 } else { h }, z));
                if b == self.eroded_badlands {
                    self.eroded_badlands_extension(chunk, x, z, h);
                }
                let h2 = top(chunk);
                let mut c = self.ctx(x, z);
                let mut above = 0;
                let mut water = i32::MIN;
                let mut stone_floor = i32::MAX;
                for y in (min_y..=h2).rev() {
                    let st = chunk.get(x, y, z);
                    if blocks::is_air(st) {
                        above = 0;
                        water = i32::MIN;
                        continue;
                    }
                    if state_bits::fluid_kind(st) != 0 {
                        if water == i32::MIN {
                            water = y + 1;
                        }
                        continue;
                    }
                    if stone_floor >= y {
                        stone_floor = -32512;
                        for yy in (min_y - 1..y).rev() {
                            let s = chunk.get(x, yy, z);
                            if blocks::is_air(s) || state_bits::fluid_kind(s) != 0 {
                                stone_floor = yy + 1;
                                break;
                            }
                        }
                    }
                    above += 1;
                    if st == self.default_block {
                        c.y = y;
                        c.above = above;
                        c.below = y - stone_floor + 1;
                        c.water = water;
                        c.biome = None;
                        if let Some(s) = self.apply(&self.rule, &mut c, nc, chunk, biomes) {
                            self.column_set(chunk, x, y, z, s);
                        }
                    }
                }
                if self.frozen.contains(&b) {
                    let lvl = self.min_surface_level(&mut c, nc);
                    self.frozen_ocean_extension(chunk, lvl, b, x, z, h);
                }
            }
        }
    }

    fn column_set(&self, chunk: &mut Proto, x: i32, y: i32, z: i32, st: u16) {
        chunk.set(x, y, z, st);
        if state_bits::fluid_kind(st) != 0 {
            chunk.mark_post_process(x, y, z);
        }
    }

    fn eroded_badlands_extension(&self, chunk: &mut Proto, x: i32, z: i32, height: i32) {
        let (fx, fz) = (x as f64, z as f64);
        let min = (self.badlands[0].get(fx, 0.0, fz) * 8.25)
            .abs()
            .min(self.badlands[1].get(fx * 0.2, 0.0, fz * 0.2) * 15.0);
        if min <= 0.0 {
            return;
        }
        let abs = (self.badlands[2].get(fx * 0.75, 0.0, fz * 0.75) * 1.5).abs();
        let top = (64.0 + (min * min * 2.5).min((abs * 50.0).ceil() + 24.0)).floor() as i32;
        if height > top {
            return;
        }
        let bid = atomic_data::state_to_block_id;
        for y in (chunk.min_y..=top).rev() {
            let s = chunk.get(x, y, z);
            if bid(s) == bid(self.default_block) {
                break;
            }
            if bid(s) == bid(self.water_block) {
                return;
            }
        }
        for y in (chunk.min_y..=top).rev() {
            if !blocks::is_air(chunk.get(x, y, z)) {
                break;
            }
            self.column_set(chunk, x, y, z, self.default_block);
        }
    }

    fn frozen_ocean_extension(
        &self,
        chunk: &mut Proto,
        min_level: i32,
        biome: u8,
        x: i32,
        z: i32,
        height: i32,
    ) {
        let (fx, fz) = (x as f64, z as f64);
        let min = (self.iceberg[0].get(fx, 0.0, fz) * 8.25)
            .abs()
            .min(self.iceberg[1].get(fx * 1.28, 0.0, fz * 1.28) * 15.0);
        if min <= 1.8 {
            return;
        }
        let abs = (self.iceberg[2].get(fx * 1.17, 0.0, fz * 1.17) * 1.5).abs();
        let mut top = (min * min * 1.2).min((abs * 40.0).ceil() + 14.0);
        if biome::temperature(biome, BlockPos::new(x, self.sea_level, z), self.sea_level) > 0.1 {
            top -= 2.0;
        }
        let sea = self.sea_level as f64;
        let bottom;
        if top > 2.0 {
            bottom = sea - top - 7.0;
            top += sea;
        } else {
            top = 0.0;
            bottom = 0.0;
        }
        let mut r = self.noise_random.at(x, 0, z);
        let max_snow = 2 + r.next_int(4);
        let snow_line = self.sea_level + 18 + r.next_int(10);
        let mut snow = 0;
        let bid = atomic_data::state_to_block_id;
        for y in (min_level..=height.max(top as i32 + 1)).rev() {
            let s = chunk.get(x, y, z);
            if blocks::is_air(s) && y < top as i32 && r.next_f64() > 0.01
                || bid(s) == bid(self.water_block)
                    && y > bottom as i32
                    && y < self.sea_level
                    && bottom != 0.0
                    && r.next_f64() > 0.15
            {
                if snow <= max_snow && y > snow_line {
                    self.column_set(chunk, x, y, z, self.snow);
                    snow += 1;
                } else {
                    self.column_set(chunk, x, y, z, self.ice);
                }
            }
        }
    }
}

fn generate_bands(r: &mut Rng) -> Vec<u16> {
    let st = |s: &str| atomic_data::default_state_by_name(s).unwrap();
    let mut out = vec![st("terracotta"); 192];
    let n = out.len();
    let mut i = 0usize;
    while i < n {
        i += r.next_int(5) as usize + 1;
        if i < n {
            out[i] = st("orange_terracotta");
        }
        i += 1;
    }
    for (min, block) in [
        (1, "yellow_terracotta"),
        (2, "brown_terracotta"),
        (1, "red_terracotta"),
    ] {
        let count = r.next_between(6, 15);
        for _ in 0..count {
            let len = (min + r.next_int(3)) as usize;
            let at = r.next_int(n as i32) as usize;
            for e in out.iter_mut().skip(at).take(len) {
                *e = st(block);
            }
        }
    }
    let count = r.next_between(9, 15);
    let (mut done, mut i) = (0, 0usize);
    while done < count && i < n {
        out[i] = st("white_terracotta");
        if i > 1 && r.next_bool() {
            out[i - 1] = st("light_gray_terracotta");
        }
        if i + 1 < n && r.next_bool() {
            out[i + 1] = st("light_gray_terracotta");
        }
        done += 1;
        i += r.next_int(16) as usize + 4;
    }
    out
}

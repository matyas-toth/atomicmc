//! Block sets, block predicates, block state providers and rule tests.

use super::super::data::{self, block_state, f32_of, f64_of, i32_of, strip};
use super::super::level::{Rand, WorldGenLevel};
use super::super::noise::{NormalNoise, clamped_map};
use super::super::providers::{IntP, Weighted};
use super::super::random::WorldgenRandom;
use crate::behavior;
use crate::vredstone::{Dir, face_sturdy, set, seti};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use serde_json::Value;

/// Set of blocks as a bitmap over block ids.
#[derive(Debug, Clone, Default)]
pub struct BlockSet(Vec<u64>);

impl BlockSet {
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut v = vec![0u64; 32];
        for n in names {
            if let Some(i) = atomic_data::block_id_by_name(n) {
                v[i as usize >> 6] |= 1 << (i & 63);
            }
        }
        BlockSet(v)
    }

    pub fn parse(v: &'static Value) -> Self {
        Self::from_names(data::holder_set("block", v))
    }

    pub fn tag(name: &str) -> Self {
        Self::from_names(data::tag_entries("block", strip(name)))
    }

    #[inline]
    pub fn has(&self, st: u16) -> bool {
        let i = atomic_data::state_to_block_id(st) as usize;
        self.0[i >> 6] >> (i & 63) & 1 != 0
    }
}

type Off = [i32; 3];

fn offset(v: &Value) -> Off {
    v["offset"]
        .as_array()
        .map_or([0; 3], |a| [i32_of(&a[0]), i32_of(&a[1]), i32_of(&a[2])])
}

/// `BlockPredicate`.
#[derive(Debug, Clone)]
pub enum Predicate {
    True,
    Blocks(Off, BlockSet),
    /// water/lava bits of the allowed fluid kinds, 1 << 0 for `empty`
    Fluids(Off, u8),
    Solid(Off),
    Replaceable(Off),
    WouldSurvive(Off, u16),
    SturdyFace(Off, Dir),
    InsideWorld(Off),
    Unobstructed,
    Not(Box<Predicate>),
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
}

impl Predicate {
    pub fn parse(v: &'static Value) -> Self {
        let list = || {
            v["predicates"]
                .as_array()
                .unwrap()
                .iter()
                .map(Predicate::parse)
                .collect()
        };
        let o = offset(v);
        match strip(v["type"].as_str().unwrap_or("true")) {
            "true" => Predicate::True,
            "matching_blocks" => Predicate::Blocks(o, BlockSet::parse(&v["blocks"])),
            "matching_block_tag" => Predicate::Blocks(o, BlockSet::tag(v["tag"].as_str().unwrap())),
            "matching_fluids" => {
                let mut m = 0;
                for f in data::holder_set("fluid", &v["fluids"]) {
                    // Flowing variants never appear alone in the vanilla data except for `water`.
                    m |= match f {
                        "empty" => 1,
                        "water" => 2,
                        "flowing_water" => 4,
                        "lava" => 8,
                        "flowing_lava" => 16,
                        _ => 0,
                    };
                }
                Predicate::Fluids(o, m)
            }
            "solid" => Predicate::Solid(o),
            "replaceable" => Predicate::Replaceable(o),
            "would_survive" => Predicate::WouldSurvive(o, block_state(&v["state"])),
            "has_sturdy_face" => Predicate::SturdyFace(
                o,
                Dir::from_name(v["direction"].as_str().unwrap()).unwrap_or(Dir::Up),
            ),
            "inside_world_bounds" => Predicate::InsideWorld(o),
            "unobstructed" => Predicate::Unobstructed,
            "not" => Predicate::Not(Box::new(Predicate::parse(&v["predicate"]))),
            "all_of" => Predicate::All(list()),
            "any_of" => Predicate::Any(list()),
            t => panic!("unknown block predicate {t}"),
        }
    }

    pub fn test(&self, l: &dyn WorldGenLevel, p: BlockPos) -> bool {
        let at = |o: &Off| BlockPos::new(p.x + o[0], p.y + o[1], p.z + o[2]);
        match self {
            Predicate::True | Predicate::Unobstructed => true,
            Predicate::Blocks(o, b) => b.has(l.get_block(at(o))),
            Predicate::Fluids(o, m) => {
                let st = l.get_block(at(o));
                let src = state_bits::fluid_source(st);
                let bit = match (state_bits::fluid_kind(st), src) {
                    (0, _) => 1,
                    (1, true) => 2,
                    (1, false) => 4,
                    (_, true) => 8,
                    (_, false) => 16,
                };
                m & bit != 0
            }
            Predicate::Solid(o) => state_bits::legacy_solid(l.get_block(at(o))),
            Predicate::Replaceable(o) => state_bits::replaceable(l.get_block(at(o))),
            Predicate::WouldSurvive(o, st) => behavior::can_survive(l, at(o), *st),
            Predicate::SturdyFace(o, d) => face_sturdy(l.get_block(at(o)), *d),
            Predicate::InsideWorld(o) => (l.min_y()..=l.max_y()).contains(&at(o).y),
            Predicate::Not(n) => !n.test(l, p),
            Predicate::All(v) => v.iter().all(|e| e.test(l, p)),
            Predicate::Any(v) => v.iter().any(|e| e.test(l, p)),
        }
    }
}

fn noise(v: &Value, seed: &Value) -> NormalNoise {
    let amps: Vec<f64> = v["amplitudes"]
        .as_array()
        .unwrap()
        .iter()
        .map(f64_of)
        .collect();
    NormalNoise::new(
        &mut WorldgenRandom::legacy(seed.as_i64().unwrap_or(0)),
        i32_of(&v["firstOctave"]),
        &amps,
    )
}

fn states(v: &Value) -> Vec<u16> {
    v.as_array().unwrap().iter().map(block_state).collect()
}

/// `BlockStateProvider`.
#[derive(Debug, Clone)]
pub enum StateP {
    Simple(u16),
    Weighted(Weighted<u16>),
    RandomInt {
        source: Box<StateP>,
        property: &'static str,
        values: IntP,
    },
    Rotated(u16),
    Noise {
        noise: Box<NormalNoise>,
        scale: f32,
        states: Vec<u16>,
    },
    DualNoise {
        noise: Box<NormalNoise>,
        scale: f32,
        states: Vec<u16>,
        slow: Box<NormalNoise>,
        slow_scale: f32,
        variety: (i32, i32),
    },
    Threshold {
        noise: Box<NormalNoise>,
        scale: f32,
        threshold: f32,
        high_chance: f32,
        default: u16,
        low: Vec<u16>,
        high: Vec<u16>,
    },
}

fn pick_noise(states: &[u16], v: f64) -> u16 {
    let d = ((1.0 + v) / 2.0).clamp(0.0, 0.9999);
    states[(d * states.len() as f64) as usize]
}

impl StateP {
    pub fn parse(v: &'static Value) -> Self {
        let scale = f32_of(&v["scale"]);
        match strip(v["type"].as_str().unwrap_or("")) {
            "simple_state_provider" => StateP::Simple(block_state(&v["state"])),
            "weighted_state_provider" => {
                StateP::Weighted(Weighted::parse(&v["entries"], block_state))
            }
            "randomized_int_state_provider" => StateP::RandomInt {
                source: Box::new(StateP::parse(&v["source"])),
                property: v["property"].as_str().unwrap(),
                values: IntP::parse(&v["values"]),
            },
            "rotated_block_provider" => StateP::Rotated(block_state(&v["state"])),
            "noise_provider" => StateP::Noise {
                noise: Box::new(noise(&v["noise"], &v["seed"])),
                scale,
                states: states(&v["states"]),
            },
            "dual_noise_provider" => {
                let r = &v["variety"];
                let variety = match r.as_array() {
                    Some(a) => (i32_of(&a[0]), i32_of(&a[1])),
                    None => (i32_of(&r["min_inclusive"]), i32_of(&r["max_inclusive"])),
                };
                StateP::DualNoise {
                    noise: Box::new(noise(&v["noise"], &v["seed"])),
                    scale,
                    states: states(&v["states"]),
                    slow: Box::new(noise(&v["slow_noise"], &v["seed"])),
                    slow_scale: f32_of(&v["slow_scale"]),
                    variety,
                }
            }
            "noise_threshold_provider" => StateP::Threshold {
                noise: Box::new(noise(&v["noise"], &v["seed"])),
                scale,
                threshold: f32_of(&v["threshold"]),
                high_chance: f32_of(&v["high_chance"]),
                default: block_state(&v["default_state"]),
                low: states(&v["low_states"]),
                high: states(&v["high_states"]),
            },
            t => panic!("unknown state provider {t}"),
        }
    }

    pub fn state(&self, r: Rand, p: BlockPos) -> u16 {
        let sample = |n: &NormalNoise, s: f64, p: BlockPos| {
            n.get(p.x as f64 * s, p.y as f64 * s, p.z as f64 * s)
        };
        let samplef = |n: &NormalNoise, s: f32, p: BlockPos| {
            n.get(
                (p.x as f32 * s) as f64,
                (p.y as f32 * s) as f64,
                (p.z as f32 * s) as f64,
            )
        };
        match self {
            StateP::Simple(s) => *s,
            StateP::Weighted(w) => w.pick(r).copied().unwrap_or(0),
            StateP::RandomInt {
                source,
                property,
                values,
            } => {
                let s = source.state(r, p);
                if crate::vredstone::prop(s, property).is_none() {
                    return s;
                }
                seti(s, property, values.sample(r) as u8)
            }
            StateP::Rotated(s) => set(*s, "axis", ["x", "y", "z"][r.next_int(3) as usize]),
            StateP::Noise {
                noise,
                scale,
                states,
            } => pick_noise(states, sample(noise, *scale as f64, p)),
            StateP::DualNoise {
                noise,
                scale,
                states,
                slow,
                slow_scale,
                variety,
            } => {
                let v = samplef(slow, *slow_scale, p);
                let n = clamped_map(v, -1.0, 1.0, variety.0 as f64, (variety.1 + 1) as f64) as i32;
                let list: Vec<u16> = (0..n)
                    .map(|i| {
                        let q = BlockPos::new(p.x + i * 54545, p.y, p.z + i * 34234);
                        pick_noise(states, samplef(slow, *slow_scale, q))
                    })
                    .collect();
                pick_noise(&list, sample(noise, *scale as f64, p))
            }
            StateP::Threshold {
                noise,
                scale,
                threshold,
                high_chance,
                default,
                low,
                high,
            } => {
                if sample(noise, *scale as f64, p) < *threshold as f64 {
                    low[r.next_int(low.len() as i32) as usize]
                } else if r.next_f32() < *high_chance {
                    high[r.next_int(high.len() as i32) as usize]
                } else {
                    *default
                }
            }
        }
    }
}

/// `RuleTest`.
#[derive(Debug, Clone)]
pub enum RuleTest {
    True,
    Blocks(BlockSet),
    State(u16),
    RandomBlock(BlockSet, f32),
    RandomState(u16, f32),
}

impl RuleTest {
    pub fn parse(v: &'static Value) -> Self {
        match strip(v["predicate_type"].as_str().unwrap_or("")) {
            "always_true" => RuleTest::True,
            "block_match" => {
                RuleTest::Blocks(BlockSet::from_names([strip(v["block"].as_str().unwrap())]))
            }
            "blockstate_match" => RuleTest::State(block_state(&v["block_state"])),
            "tag_match" => RuleTest::Blocks(BlockSet::tag(v["tag"].as_str().unwrap())),
            "random_block_match" => RuleTest::RandomBlock(
                BlockSet::from_names([strip(v["block"].as_str().unwrap())]),
                f32_of(&v["probability"]),
            ),
            "random_blockstate_match" => {
                RuleTest::RandomState(block_state(&v["block_state"]), f32_of(&v["probability"]))
            }
            t => panic!("unknown rule test {t}"),
        }
    }

    pub fn test(&self, st: u16, r: Rand) -> bool {
        match self {
            RuleTest::True => true,
            RuleTest::Blocks(b) => b.has(st),
            RuleTest::State(s) => *s == st,
            RuleTest::RandomBlock(b, p) => b.has(st) && r.next_f32() < *p,
            RuleTest::RandomState(s, p) => *s == st && r.next_f32() < *p,
        }
    }
}

//! Density functions as a hash-consed node graph, evaluated in lanes.
//!
//! Vanilla walks object trees and wraps them in cache objects per chunk. Here one immutable graph
//! per (settings, seed) is shared by every chunk, and all of vanilla's caches (`cache_once`,
//! `cache_2d`, `cache_all_in_cell`) fall out of the evaluator memoising every node per batch of
//! positions. Results are bit-identical.

use super::data::{self, f32_of, f64_of, i32_of, strip};
use super::noise::{clamped_map, lerp, BlendedNoise, NormalNoise, SimplexNoise, COLUMN};
use super::random::{LegacyRandom, PositionalRandom, RandomSource, Rng};
use rustc_hash::FxHashMap;
use serde_json::Value;

pub type NodeId = u32;
pub const LANES: usize = COLUMN;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MapKind {
    Abs,
    Square,
    Cube,
    HalfNegative,
    QuarterNegative,
    Squeeze,
}

#[inline(always)]
fn map_value(k: MapKind, v: f64) -> f64 {
    match k {
        MapKind::Abs => v.abs(),
        MapKind::Square => v * v,
        MapKind::Cube => v * v * v,
        MapKind::HalfNegative => {
            if v > 0.0 {
                v
            } else {
                v * 0.5
            }
        }
        MapKind::QuarterNegative => {
            if v > 0.0 {
                v
            } else {
                v * 0.25
            }
        }
        MapKind::Squeeze => {
            let d = v.clamp(-1.0, 1.0);
            d / 2.0 - d * d * d / 24.0
        }
    }
}

#[derive(Debug, Clone)]
pub enum Node {
    Const(f64),
    Noise { noise: usize, xz: f64, y: f64 },
    /// `shift_a` / `shift_b` / `shift`.
    Shift { noise: usize, kind: u8 },
    Shifted { sx: NodeId, sy: NodeId, sz: NodeId, xz: f64, y: f64, noise: usize },
    Weird { input: NodeId, noise: usize, three_d: bool },
    RangeChoice { input: NodeId, min: f64, max: f64, inside: NodeId, outside: NodeId },
    Clamp { input: NodeId, min: f64, max: f64 },
    Map { kind: MapKind, input: NodeId },
    AddConst { input: NodeId, c: f64 },
    MulConst { input: NodeId, c: f64 },
    Add(NodeId, NodeId),
    Mul(NodeId, NodeId),
    Min(NodeId, NodeId),
    Max(NodeId, NodeId),
    Spline(usize),
    YGradient { from: i32, to: i32, a: f64, b: f64 },
    Blended(usize),
    EndIslands,
    FlatCache { input: NodeId, slot: usize },
    Interpolated { input: NodeId, slot: usize },
}

#[derive(Debug, Clone)]
pub enum Spline {
    Const(f32),
    Multi { coord: NodeId, loc: Vec<f32>, val: Vec<Spline>, der: Vec<f32>, min: f32, max: f32 },
}

impl Spline {
    fn min(&self) -> f32 {
        match self {
            Spline::Const(c) => *c,
            Spline::Multi { min, .. } => *min,
        }
    }
    fn max(&self) -> f32 {
        match self {
            Spline::Const(c) => *c,
            Spline::Multi { max, .. } => *max,
        }
    }

    fn apply(&self, at: &mut impl FnMut(NodeId) -> f64) -> f32 {
        match self {
            Spline::Const(c) => *c,
            Spline::Multi { coord, loc, val, der, .. } => {
                let f = at(*coord) as f32;
                // Index of the last location <= f (binary search on a sorted array).
                let i = loc.partition_point(|l| !(f < *l)) as isize - 1;
                let last = loc.len() as isize - 1;
                if i < 0 {
                    linear_extend(f, loc, val[0].apply(at), der, 0)
                } else if i == last {
                    linear_extend(f, loc, val[last as usize].apply(at), der, last as usize)
                } else {
                    let i = i as usize;
                    let (f1, f2) = (loc[i], loc[i + 1]);
                    let f3 = (f - f1) / (f2 - f1);
                    let f6 = val[i].apply(at);
                    let f7 = val[i + 1].apply(at);
                    let f8 = der[i] * (f2 - f1) - (f7 - f6);
                    let f9 = -der[i + 1] * (f2 - f1) + (f7 - f6);
                    let l = |t: f32, a: f32, b: f32| a + t * (b - a);
                    l(f3, f6, f7) + f3 * (1.0 - f3) * l(f3, f8, f9)
                }
            }
        }
    }
}

fn linear_extend(c: f32, loc: &[f32], v: f32, der: &[f32], i: usize) -> f32 {
    if der[i] == 0.0 {
        v
    } else {
        v + der[i] * (c - loc[i])
    }
}

/// `EndIslandDensityFunction`.
#[derive(Debug, Clone)]
pub struct EndIslands(SimplexNoise);

impl EndIslands {
    pub fn new(seed: i64) -> Self {
        let mut r = LegacyRandom::new(seed);
        r.consume_count(17_292);
        EndIslands(SimplexNoise::new(&mut r))
    }

    pub fn height(&self, x: i32, z: i32) -> f32 {
        let (i, i1) = (x / 2, z / 2);
        let (i2, i3) = (x % 2, z % 2);
        let sq = |a: i32| a as i64 * a as i64;
        let mut f = 100.0 - ((sq(x) + sq(z)) as f32).sqrt() * 8.0;
        f = f.clamp(-100.0, 80.0);
        for i4 in -12..=12i32 {
            for i5 in -12..=12i32 {
                let l = (i + i4) as i64;
                let l1 = (i1 + i5) as i64;
                if l * l + l1 * l1 > 4096 && self.0.get2(l as f64, l1 as f64) < -0.9f32 as f64 {
                    let f1 = ((l as f32).abs() * 3439.0 + (l1 as f32).abs() * 147.0) % 13.0 + 9.0;
                    let f2 = (i2 - i4 * 2) as f32;
                    let f3 = (i3 - i5 * 2) as f32;
                    let f4 = (100.0 - (f2 * f2 + f3 * f3).sqrt() * f1).clamp(-100.0, 80.0);
                    f = f.max(f4);
                }
            }
        }
        f
    }

    #[inline]
    pub fn get(&self, x: i32, z: i32) -> f64 {
        (self.height(x / 8, z / 8) as f64 - 8.0) / 128.0
    }
}

fn rarity_2d(v: f64) -> f64 {
    if v < -0.75 {
        0.5
    } else if v < -0.5 {
        0.75
    } else if v < 0.5 {
        1.0
    } else if v < 0.75 {
        2.0
    } else {
        3.0
    }
}

fn rarity_3d(v: f64) -> f64 {
    if v < -0.5 {
        0.75
    } else if v < 0.0 {
        1.0
    } else if v < 0.5 {
        1.5
    } else {
        2.0
    }
}

/// Immutable node graph of one noise router.
pub struct Graph {
    pub nodes: Vec<Node>,
    /// Node does not depend on y.
    flat: Vec<bool>,
    range: Vec<(f64, f64)>,
    noises: Vec<NormalNoise>,
    splines: Vec<Spline>,
    blended: Vec<BlendedNoise>,
    pub end: Option<EndIslands>,
    pub interpolated: Vec<NodeId>,
    pub flat_slots: usize,
}

/// Seeds the noises of one `RandomState`.
pub struct Builder {
    pub graph: Graph,
    memo: FxHashMap<String, NodeId>,
    named: FxHashMap<String, NodeId>,
    noise_ids: FxHashMap<String, usize>,
    random: PositionalRandom,
    seed: i64,
    legacy: bool,
}

/// `RandomState.getOrCreateNoise`.
pub fn make_noise(random: &PositionalRandom, name: &str) -> NormalNoise {
    let p = data::require(&format!("worldgen/noise/{name}"));
    let amps: Vec<f64> = p["amplitudes"].as_array().unwrap().iter().map(f64_of).collect();
    NormalNoise::new(&mut random.from_hash_of(&format!("minecraft:{name}")), i32_of(&p["firstOctave"]), &amps)
}

impl Builder {
    pub fn new(random: PositionalRandom, seed: i64, legacy: bool) -> Self {
        Builder {
            graph: Graph {
                nodes: Vec::new(),
                flat: Vec::new(),
                range: Vec::new(),
                noises: Vec::new(),
                splines: Vec::new(),
                blended: Vec::new(),
                end: None,
                interpolated: Vec::new(),
                flat_slots: 0,
            },
            memo: FxHashMap::default(),
            named: FxHashMap::default(),
            noise_ids: FxHashMap::default(),
            random,
            seed,
            legacy,
        }
    }

    fn noise(&mut self, v: &Value) -> usize {
        let name = strip(v.as_str().expect("noise id")).to_string();
        if let Some(i) = self.noise_ids.get(&name) {
            return *i;
        }
        let n = match name.as_str() {
            "temperature" if self.legacy => NormalNoise::new_legacy(&mut LegacyRandom::new(self.seed), -7, &[1.0, 1.0]),
            "vegetation" if self.legacy => {
                NormalNoise::new_legacy(&mut LegacyRandom::new(self.seed.wrapping_add(1)), -7, &[1.0, 1.0])
            }
            "offset" if self.legacy => NormalNoise::new(&mut self.random.from_hash_of("minecraft:offset"), 0, &[0.0]),
            _ => make_noise(&self.random, &name),
        };
        self.graph.noises.push(n);
        self.noise_ids.insert(name, self.graph.noises.len() - 1);
        self.graph.noises.len() - 1
    }

    fn push(&mut self, node: Node) -> NodeId {
        let key = format!("{node:?}");
        // `Spline`/`Blended`/slot indices are assigned by callers that memoise themselves.
        if let Some(i) = self.memo.get(&key) {
            return *i;
        }
        let g = &mut self.graph;
        let r = |i: NodeId| g.range[i as usize];
        let fl = |i: NodeId| g.flat[i as usize];
        let (range, flat) = match &node {
            Node::Const(c) => ((*c, *c), true),
            Node::Noise { noise, y, .. } => {
                let m = g.noises[*noise].max_value;
                ((-m, m), *y == 0.0)
            }
            Node::Shift { noise, kind } => {
                let m = g.noises[*noise].max_value * 4.0;
                ((-m, m), *kind != 2)
            }
            Node::Shifted { sx, sy, sz, y, noise, .. } => {
                let m = g.noises[*noise].max_value;
                ((-m, m), *y == 0.0 && fl(*sx) && fl(*sy) && fl(*sz))
            }
            Node::Weird { noise, three_d, .. } => {
                ((0.0, if *three_d { 2.0 } else { 3.0 } * g.noises[*noise].max_value), false)
            }
            Node::RangeChoice { input, inside, outside, .. } => (
                (r(*inside).0.min(r(*outside).0), r(*inside).1.max(r(*outside).1)),
                fl(*input) && fl(*inside) && fl(*outside),
            ),
            Node::Clamp { input, min, max } => ((*min, *max), fl(*input)),
            Node::Map { kind, input } => {
                let (lo, hi) = r(*input);
                let (a, b) = (map_value(*kind, lo), map_value(*kind, hi));
                let range = if matches!(kind, MapKind::Abs | MapKind::Square) { (lo.max(0.0), a.max(b)) } else { (a, b) };
                (range, fl(*input))
            }
            Node::AddConst { input, c } => ((r(*input).0 + c, r(*input).1 + c), fl(*input)),
            Node::MulConst { input, c } => {
                let (a, b) = (r(*input).0 * c, r(*input).1 * c);
                ((a.min(b), a.max(b)), fl(*input))
            }
            Node::Add(a, b) => ((r(*a).0 + r(*b).0, r(*a).1 + r(*b).1), fl(*a) && fl(*b)),
            Node::Mul(a, b) => {
                let ((a0, a1), (b0, b1)) = (r(*a), r(*b));
                let c = [a0 * b0, a0 * b1, a1 * b0, a1 * b1];
                let nan = c.iter().any(|v| v.is_nan());
                let lo = c.iter().copied().fold(f64::INFINITY, f64::min);
                let hi = c.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                (if nan { (f64::NEG_INFINITY, f64::INFINITY) } else { (lo, hi) }, fl(*a) && fl(*b))
            }
            Node::Min(a, b) => ((r(*a).0.min(r(*b).0), r(*a).1.min(r(*b).1)), fl(*a) && fl(*b)),
            Node::Max(a, b) => ((r(*a).0.max(r(*b).0), r(*a).1.max(r(*b).1)), fl(*a) && fl(*b)),
            Node::Spline(i) => {
                fn flat(s: &Spline, f: &[bool]) -> bool {
                    match s {
                        Spline::Const(_) => true,
                        Spline::Multi { coord, val, .. } => f[*coord as usize] && val.iter().all(|v| flat(v, f)),
                    }
                }
                let s = &g.splines[*i];
                ((s.min() as f64, s.max() as f64), flat(s, &g.flat))
            }
            Node::YGradient { a, b, .. } => ((a.min(*b), a.max(*b)), false),
            Node::Blended(i) => ((-g.blended[*i].max_value, g.blended[*i].max_value), false),
            Node::EndIslands => ((-0.84375, 0.5625), true),
            Node::FlatCache { input, .. } => (r(*input), true),
            Node::Interpolated { input, .. } => (r(*input), false),
        };
        g.nodes.push(node);
        g.range.push(range);
        g.flat.push(flat);
        let id = g.nodes.len() as NodeId - 1;
        self.memo.insert(key, id);
        id
    }

    fn spline(&mut self, v: &'static Value) -> Spline {
        if v.is_number() {
            return Spline::Const(f32_of(v));
        }
        let coord = self.build(&v["coordinate"]);
        let (mut loc, mut val, mut der) = (Vec::new(), Vec::new(), Vec::new());
        for p in v["points"].as_array().unwrap() {
            loc.push(f32_of(&p["location"]));
            der.push(f32_of(&p["derivative"]));
            val.push(self.spline(&p["value"]));
        }
        let (c0, c1) = self.graph.range[coord as usize];
        let (min, max) = spline_range(c0 as f32, c1 as f32, &loc, &val, &der);
        Spline::Multi { coord, loc, val, der, min, max }
    }

    /// Build (or reuse) the node of a density function JSON value.
    pub fn build(&mut self, v: &'static Value) -> NodeId {
        if let Some(n) = v.as_f64() {
            return self.push(Node::Const(n));
        }
        if let Some(s) = v.as_str() {
            let name = strip(s);
            if let Some(i) = self.named.get(name) {
                return *i;
            }
            let id = self.build(data::require(&format!("worldgen/density_function/{name}")));
            self.named.insert(name.to_string(), id);
            return id;
        }
        let ty = strip(v["type"].as_str().expect("density function type"));
        let node = match ty {
            "constant" => Node::Const(f64_of(&v["argument"])),
            "noise" => Node::Noise { noise: self.noise(&v["noise"]), xz: f64_of(&v["xz_scale"]), y: f64_of(&v["y_scale"]) },
            "shift_a" => Node::Shift { noise: self.noise(&v["argument"]), kind: 0 },
            "shift_b" => Node::Shift { noise: self.noise(&v["argument"]), kind: 1 },
            "shift" => Node::Shift { noise: self.noise(&v["argument"]), kind: 2 },
            "shifted_noise" => {
                let (sx, sy, sz) = (self.build(&v["shift_x"]), self.build(&v["shift_y"]), self.build(&v["shift_z"]));
                let noise = self.noise(&v["noise"]);
                Node::Shifted { sx, sy, sz, xz: f64_of(&v["xz_scale"]), y: f64_of(&v["y_scale"]), noise }
            }
            "weird_scaled_sampler" => {
                let input = self.build(&v["input"]);
                Node::Weird { input, noise: self.noise(&v["noise"]), three_d: v["rarity_value_mapper"] == "type_1" }
            }
            "range_choice" => {
                let input = self.build(&v["input"]);
                let inside = self.build(&v["when_in_range"]);
                let outside = self.build(&v["when_out_of_range"]);
                Node::RangeChoice { input, min: f64_of(&v["min_inclusive"]), max: f64_of(&v["max_exclusive"]), inside, outside }
            }
            "clamp" => Node::Clamp { input: self.build(&v["input"]), min: f64_of(&v["min"]), max: f64_of(&v["max"]) },
            "abs" => Node::Map { kind: MapKind::Abs, input: self.build(&v["argument"]) },
            "square" => Node::Map { kind: MapKind::Square, input: self.build(&v["argument"]) },
            "cube" => Node::Map { kind: MapKind::Cube, input: self.build(&v["argument"]) },
            "half_negative" => Node::Map { kind: MapKind::HalfNegative, input: self.build(&v["argument"]) },
            "quarter_negative" => Node::Map { kind: MapKind::QuarterNegative, input: self.build(&v["argument"]) },
            "squeeze" => Node::Map { kind: MapKind::Squeeze, input: self.build(&v["argument"]) },
            "add" | "mul" => {
                let a = self.build(&v["argument1"]);
                let b = self.build(&v["argument2"]);
                let add = ty == "add";
                let (na, nb) = (self.graph.nodes[a as usize].clone(), self.graph.nodes[b as usize].clone());
                match (na, nb) {
                    (Node::Const(c), _) if add => Node::AddConst { input: b, c },
                    (Node::Const(c), _) => Node::MulConst { input: b, c },
                    (_, Node::Const(c)) if add => Node::AddConst { input: a, c },
                    (_, Node::Const(c)) => Node::MulConst { input: a, c },
                    _ if add => Node::Add(a, b),
                    _ => Node::Mul(a, b),
                }
            }
            "min" => Node::Min(self.build(&v["argument1"]), self.build(&v["argument2"])),
            "max" => Node::Max(self.build(&v["argument1"]), self.build(&v["argument2"])),
            "spline" => {
                let s = self.spline(&v["spline"]);
                let key = format!("{s:?}");
                if let Some(i) = self.memo.get(&key) {
                    return *i;
                }
                self.graph.splines.push(s);
                let id = self.push(Node::Spline(self.graph.splines.len() - 1));
                self.memo.insert(key, id);
                return id;
            }
            "y_clamped_gradient" => Node::YGradient {
                from: i32_of(&v["from_y"]),
                to: i32_of(&v["to_y"]),
                a: f64_of(&v["from_value"]),
                b: f64_of(&v["to_value"]),
            },
            "old_blended_noise" => {
                let mut r = if self.legacy {
                    Rng::Legacy(LegacyRandom::new(self.seed))
                } else {
                    self.random.from_hash_of("minecraft:terrain")
                };
                self.graph.blended.push(BlendedNoise::new(
                    &mut r,
                    f64_of(&v["xz_scale"]),
                    f64_of(&v["y_scale"]),
                    f64_of(&v["xz_factor"]),
                    f64_of(&v["y_factor"]),
                    f64_of(&v["smear_scale_multiplier"]),
                ));
                Node::Blended(self.graph.blended.len() - 1)
            }
            "end_islands" => {
                if self.graph.end.is_none() {
                    self.graph.end = Some(EndIslands::new(self.seed));
                }
                Node::EndIslands
            }
            // No old-chunk blending: `Blender.empty()`.
            "blend_alpha" => Node::Const(1.0),
            "blend_offset" => Node::Const(0.0),
            "beardifier" => Node::Const(0.0),
            "blend_density" | "cache_once" | "cache_2d" | "cache_all_in_cell" => return self.build(&v["argument"]),
            "flat_cache" => {
                let input = self.build(&v["argument"]);
                let key = format!("flat:{input}");
                if let Some(i) = self.memo.get(&key) {
                    return *i;
                }
                let slot = self.graph.flat_slots;
                self.graph.flat_slots += 1;
                let id = self.push(Node::FlatCache { input, slot });
                self.memo.insert(key, id);
                return id;
            }
            "interpolated" => {
                let input = self.build(&v["argument"]);
                let key = format!("interp:{input}");
                if let Some(i) = self.memo.get(&key) {
                    return *i;
                }
                let slot = self.graph.interpolated.len();
                let id = self.push(Node::Interpolated { input, slot });
                self.graph.interpolated.push(id);
                self.memo.insert(key, id);
                return id;
            }
            other => panic!("unknown density function {other}"),
        };
        self.push(node)
    }
}

/// Value bounds of `CubicSpline.Multipoint.create`.
fn spline_range(c0: f32, c1: f32, loc: &[f32], val: &[Spline], der: &[f32]) -> (f32, f32) {
    let last = loc.len() - 1;
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut take = |a: f32, b: f32| {
        lo = lo.min(a.min(b));
        hi = hi.max(a.max(b));
    };
    if c0 < loc[0] {
        take(linear_extend(c0, loc, val[0].min(), der, 0), linear_extend(c0, loc, val[0].max(), der, 0));
    }
    if c1 > loc[last] {
        take(linear_extend(c1, loc, val[last].min(), der, last), linear_extend(c1, loc, val[last].max(), der, last));
    }
    for v in val {
        take(v.min(), v.max());
    }
    for i in 0..last {
        let w = loc[i + 1] - loc[i];
        let (a, b) = (&val[i], &val[i + 1]);
        if der[i] != 0.0 || der[i + 1] != 0.0 {
            let (f14, f15) = (der[i] * w, der[i + 1] * w);
            let min = a.min().min(b.min());
            let max = a.max().max(b.max());
            let min1 = (f14 - b.max() + a.min()).min(-f15 + b.min() - a.max());
            let max1 = (f14 - b.min() + a.max()).max(-f15 + b.max() - a.min());
            take(min + 0.25 * min1, max + 0.25 * max1);
        }
    }
    (lo, hi)
}

/// Batch of up to [`LANES`] positions with one memoised value per node and lane.
pub struct Lanes {
    n: usize,
    /// All lanes share x and z, so flat nodes are evaluated once.
    column: bool,
    xs: [i32; LANES],
    ys: [i32; LANES],
    zs: [i32; LANES],
    buf: Vec<[f64; LANES]>,
    valid: Vec<u128>,
}

impl Lanes {
    pub fn new(g: &Graph) -> Self {
        Lanes {
            n: 0,
            column: false,
            xs: [0; LANES],
            ys: [0; LANES],
            zs: [0; LANES],
            buf: vec![[0.0; LANES]; g.nodes.len()],
            valid: vec![0; g.nodes.len()],
        }
    }

    #[inline]
    pub fn all(&self) -> u128 {
        if self.n == LANES { u128::MAX } else { (1u128 << self.n) - 1 }
    }

    /// Start a vertical batch at one (x, z).
    pub fn set_column(&mut self, x: i32, z: i32, ys: impl Iterator<Item = i32>) {
        self.valid.fill(0);
        self.column = true;
        self.n = 0;
        for y in ys {
            self.xs[self.n] = x;
            self.ys[self.n] = y;
            self.zs[self.n] = z;
            self.n += 1;
        }
    }

    /// Start a batch of arbitrary positions.
    pub fn set_cell(&mut self, pos: impl Iterator<Item = (i32, i32, i32)>) {
        self.valid.fill(0);
        self.column = false;
        self.n = 0;
        for (x, y, z) in pos {
            self.xs[self.n] = x;
            self.ys[self.n] = y;
            self.zs[self.n] = z;
            self.n += 1;
        }
    }

    /// Preset a node for every lane (interpolated cell values).
    #[inline]
    pub fn preset(&mut self, node: NodeId) -> &mut [f64; LANES] {
        self.valid[node as usize] = u128::MAX;
        &mut self.buf[node as usize]
    }

    #[inline(always)]
    pub fn get(&self, node: NodeId, lane: usize) -> f64 {
        self.buf[node as usize][lane]
    }

    pub fn values(&self, node: NodeId) -> &[f64] {
        &self.buf[node as usize][..self.n]
    }

    /// Ensure `node` is computed for the lanes in `mask`.
    pub fn eval(&mut self, g: &Graph, node: NodeId, mask: u128) {
        let id = node as usize;
        let mut need = mask & !self.valid[id];
        if need == 0 {
            return;
        }
        if self.column && g.flat[id] {
            let lane = need.trailing_zeros() as usize;
            need = 1u128 << lane;
            self.compute(g, id, need);
            let v = self.buf[id][lane];
            self.buf[id][..self.n].fill(v);
            self.valid[id] = u128::MAX;
            return;
        }
        self.compute(g, id, need);
        self.valid[id] |= need;
    }

    /// Values for the lanes of `need` in order.
    fn spread(&mut self, id: usize, need: u128, from: &[f64], f: impl Fn(f64) -> f64) {
        let (to, mut from) = (&mut self.buf[id], from.iter());
        each_lane(need, |i| {
            if let Some(v) = from.next() {
                to[i] = f(*v);
            }
        });
    }

    /// A noise for some lanes of a column. `y` turns a height into a coordinate, `f` the noise into the value.
    #[allow(clippy::too_many_arguments)]
    fn noise_column(
        &mut self,
        n: &NormalNoise,
        id: usize,
        need: u128,
        x: f64,
        z: f64,
        y: impl Fn(f64) -> f64,
        f: impl Fn(f64) -> f64,
    ) {
        let (mut ys, mut out) = ([0.0; LANES], [0.0; LANES]);
        let mut count = 0;
        each_lane(need, |i| {
            ys[count] = y(self.ys[i] as f64);
            count += 1;
        });
        n.column(x, z, &ys[..count], &mut out[..count]);
        self.spread(id, need, &out, f);
    }

    fn compute(&mut self, g: &Graph, id: usize, need: u128) {
        macro_rules! each {
            ($i:ident => $e:expr) => {{
                let mut m = need;
                while m != 0 {
                    let $i = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let v = $e;
                    self.buf[id][$i] = v;
                }
            }};
        }
        // The same for what is cheap: all lanes at once, unless only a few are needed. Lanes nobody needs get some
        // value, and those that are known get the one they have.
        macro_rules! map {
            ([$($v:ident = $n:expr),+] $e:expr) => {{
                let n = self.n;
                if (need.count_ones() as usize) * 4 < n {
                    each!(i => { $(let $v = self.buf[$n as usize][i];)+ $e });
                } else {
                    // Nodes come after those they are made of.
                    let (from, to) = self.buf.split_at_mut(id);
                    map!(@ to[0][..n], from, n, [$($v = $n),+], $e);
                }
            }};
            (@ $out:expr, $from:ident, $len:ident, [$v:ident = $n:expr], $e:expr) => {
                for (o, $v) in $out.iter_mut().zip(&$from[$n as usize][..$len]) {
                    let $v = *$v;
                    *o = $e;
                }
            };
            (@ $out:expr, $from:ident, $len:ident, [$v:ident = $n:expr, $w:ident = $m:expr], $e:expr) => {
                for ((o, $v), $w) in $out.iter_mut().zip(&$from[$n as usize][..$len]).zip(&$from[$m as usize][..$len]) {
                    let ($v, $w) = (*$v, *$w);
                    *o = $e;
                }
            };
        }
        // Lanes of `need` where something is true of a node.
        macro_rules! lanes {
            ($n:expr, |$v:ident| $e:expr) => {{
                let (mut m, mut out) = (need, 0u128);
                let b = &self.buf[$n as usize];
                while m != 0 {
                    let i = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let $v = b[i];
                    out |= (($e) as u128) << i;
                }
                out
            }};
        }
        match &g.nodes[id] {
            Node::Const(c) => each!(_i => *c),
            Node::Noise { noise, xz, y } => {
                let n = &g.noises[*noise];
                if self.column && need & (need - 1) != 0 {
                    let (x, z) = (self.xs[0] as f64 * xz, self.zs[0] as f64 * xz);
                    self.noise_column(n, id, need, x, z, |v| v * y, |v| v);
                } else {
                    each!(i => n.get(self.xs[i] as f64 * xz, self.ys[i] as f64 * y, self.zs[i] as f64 * xz))
                }
            }
            Node::Shift { noise, kind } => {
                let n = &g.noises[*noise];
                each!(i => shift(n, *kind, self.xs[i], self.ys[i], self.zs[i]))
            }
            Node::Shifted { sx, sy, sz, xz, y, noise } => {
                self.eval(g, *sx, need);
                self.eval(g, *sy, need);
                self.eval(g, *sz, need);
                let n = &g.noises[*noise];
                each!(i => n.get(
                    self.xs[i] as f64 * xz + self.get(*sx, i),
                    self.ys[i] as f64 * y + self.get(*sy, i),
                    self.zs[i] as f64 * xz + self.get(*sz, i),
                ))
            }
            Node::Weird { input, noise, three_d } => {
                self.eval(g, *input, need);
                let n = &g.noises[*noise];
                if self.column {
                    // There are only a few scales.
                    let mut left = need;
                    while left != 0 {
                        let scale = |v: f64| if *three_d { rarity_3d(v) } else { rarity_2d(v) };
                        let d = scale(self.get(*input, left.trailing_zeros() as usize));
                        let same = lanes!(*input, |v| scale(v) == d) & left;
                        left &= !same;
                        let (x, z) = (self.xs[0] as f64 / d, self.zs[0] as f64 / d);
                        self.noise_column(n, id, same, x, z, |y| y / d, |v| d * v.abs());
                    }
                } else {
                    each!(i => weird(n, *three_d, self.get(*input, i), self.xs[i], self.ys[i], self.zs[i]))
                }
            }
            Node::RangeChoice { input, min, max, inside, outside } => {
                self.eval(g, *input, need);
                let in_mask = lanes!(*input, |d| d >= *min && d < *max);
                self.eval(g, *inside, in_mask);
                self.eval(g, *outside, need & !in_mask);
                each!(i => self.get(if in_mask >> i & 1 != 0 { *inside } else { *outside }, i))
            }
            Node::Clamp { input, min, max } => {
                self.eval(g, *input, need);
                map!([v = *input] v.clamp(*min, *max))
            }
            Node::Map { kind, input } => {
                self.eval(g, *input, need);
                match kind {
                    MapKind::Abs => map!([v = *input] map_value(MapKind::Abs, v)),
                    MapKind::Square => map!([v = *input] map_value(MapKind::Square, v)),
                    MapKind::Cube => map!([v = *input] map_value(MapKind::Cube, v)),
                    MapKind::HalfNegative => map!([v = *input] map_value(MapKind::HalfNegative, v)),
                    MapKind::QuarterNegative => map!([v = *input] map_value(MapKind::QuarterNegative, v)),
                    MapKind::Squeeze => map!([v = *input] map_value(MapKind::Squeeze, v)),
                }
            }
            Node::AddConst { input, c } => {
                self.eval(g, *input, need);
                map!([v = *input] v + c)
            }
            Node::MulConst { input, c } => {
                self.eval(g, *input, need);
                map!([v = *input] v * c)
            }
            Node::Add(a, b) => {
                self.eval(g, *a, need);
                self.eval(g, *b, need);
                map!([v = *a, w = *b] v + w)
            }
            Node::Mul(a, b) => {
                self.eval(g, *a, need);
                let nz = lanes!(*a, |v| v != 0.0);
                self.eval(g, *b, nz);
                map!([v = *a, w = *b] if v != 0.0 { v * w } else { 0.0 })
            }
            Node::Min(a, b) => {
                self.eval(g, *a, need);
                let lo = g.range[*b as usize].0;
                let both = lanes!(*a, |v| v >= lo);
                self.eval(g, *b, both);
                map!([v = *a, w = *b] if v >= lo { v.min(w) } else { v })
            }
            Node::Max(a, b) => {
                self.eval(g, *a, need);
                let hi = g.range[*b as usize].1;
                let both = lanes!(*a, |v| v <= hi);
                self.eval(g, *b, both);
                map!([v = *a, w = *b] if v <= hi { v.max(w) } else { v })
            }
            Node::Spline(s) => {
                let s = &g.splines[*s];
                each!(i => s.apply(&mut |c| {
                    self.eval(g, c, 1 << i);
                    self.get(c, i)
                }) as f64)
            }
            Node::YGradient { from, to, a, b } => {
                each!(i => clamped_map(self.ys[i] as f64, *from as f64, *to as f64, *a, *b))
            }
            Node::Blended(b) => {
                let n = &g.blended[*b];
                if self.column {
                    let (mut ys, mut out) = ([0; LANES], [0.0; LANES]);
                    let mut count = 0;
                    each_lane(need, |i| {
                        ys[count] = self.ys[i];
                        count += 1;
                    });
                    n.column(self.xs[0], self.zs[0], &ys[..count], &mut out[..count]);
                    self.spread(id, need, &out, |v| v);
                } else {
                    each!(i => n.get(self.xs[i], self.ys[i], self.zs[i]))
                }
            }
            Node::EndIslands => {
                let e = g.end.as_ref().unwrap();
                each!(i => e.get(self.xs[i], self.zs[i]))
            }
            Node::FlatCache { input, .. } | Node::Interpolated { input, .. } => {
                debug_assert!(self.xs[0] & 3 == 0 && self.zs[0] & 3 == 0);
                self.eval(g, *input, need);
                map!([v = *input] v)
            }
        }
    }
}

#[inline]
fn each_lane(mut mask: u128, mut f: impl FnMut(usize)) {
    while mask != 0 {
        f(mask.trailing_zeros() as usize);
        mask &= mask - 1;
    }
}

#[inline]
fn shift(n: &NormalNoise, kind: u8, x: i32, y: i32, z: i32) -> f64 {
    let (x, y, z) = (x as f64, y as f64, z as f64);
    let (a, b, c) = match kind {
        0 => (x, 0.0, z),
        1 => (z, x, 0.0),
        _ => (x, y, z),
    };
    n.get(a * 0.25, b * 0.25, c * 0.25) * 4.0
}

#[inline]
fn weird(n: &NormalNoise, three_d: bool, v: f64, x: i32, y: i32, z: i32) -> f64 {
    let d = if three_d { rarity_3d(v) } else { rarity_2d(v) };
    d * n.get(x as f64 / d, y as f64 / d, z as f64 / d).abs()
}

/// `NoiseChunk.FlatCache` values of one chunk (5x5 quart columns), filled on demand. Inside the
/// chunk `flat_cache` functions see the quart origin, outside of it the exact position.
pub struct FlatCaches {
    quart_x: i32,
    quart_z: i32,
    size: i32,
    values: Vec<[f64; 25]>,
    valid: Vec<u32>,
}

impl FlatCaches {
    pub fn new(g: &Graph, quart_x: i32, quart_z: i32, size: i32) -> Self {
        FlatCaches { quart_x, quart_z, size, values: vec![[0.0; 25]; g.flat_slots], valid: vec![0; g.flat_slots] }
    }

    /// A cache that can never hit, with no backing allocation (single-point sampling).
    pub fn empty() -> Self {
        FlatCaches { quart_x: i32::MIN / 2, quart_z: i32::MIN / 2, size: -1, values: Vec::new(), valid: Vec::new() }
    }
}

impl Graph {
    /// `compute(new SinglePointContext(x, y, z))`.
    pub fn point(&self, node: NodeId, x: i32, y: i32, z: i32, flat: &mut FlatCaches) -> f64 {
        match &self.nodes[node as usize] {
            Node::Const(c) => *c,
            Node::Noise { noise, xz, y: ys } => {
                self.noises[*noise].get(x as f64 * xz, y as f64 * ys, z as f64 * xz)
            }
            Node::Shift { noise, kind } => shift(&self.noises[*noise], *kind, x, y, z),
            Node::Shifted { sx, sy, sz, xz, y: ys, noise } => {
                let a = x as f64 * xz + self.point(*sx, x, y, z, flat);
                let b = y as f64 * ys + self.point(*sy, x, y, z, flat);
                let c = z as f64 * xz + self.point(*sz, x, y, z, flat);
                self.noises[*noise].get(a, b, c)
            }
            Node::Weird { input, noise, three_d } => {
                let v = self.point(*input, x, y, z, flat);
                weird(&self.noises[*noise], *three_d, v, x, y, z)
            }
            Node::RangeChoice { input, min, max, inside, outside } => {
                let d = self.point(*input, x, y, z, flat);
                self.point(if d >= *min && d < *max { *inside } else { *outside }, x, y, z, flat)
            }
            Node::Clamp { input, min, max } => self.point(*input, x, y, z, flat).clamp(*min, *max),
            Node::Map { kind, input } => map_value(*kind, self.point(*input, x, y, z, flat)),
            Node::AddConst { input, c } => self.point(*input, x, y, z, flat) + c,
            Node::MulConst { input, c } => self.point(*input, x, y, z, flat) * c,
            Node::Add(a, b) => self.point(*a, x, y, z, flat) + self.point(*b, x, y, z, flat),
            Node::Mul(a, b) => {
                let d = self.point(*a, x, y, z, flat);
                if d == 0.0 { 0.0 } else { d * self.point(*b, x, y, z, flat) }
            }
            Node::Min(a, b) => {
                let d = self.point(*a, x, y, z, flat);
                if d < self.range[*b as usize].0 { d } else { d.min(self.point(*b, x, y, z, flat)) }
            }
            Node::Max(a, b) => {
                let d = self.point(*a, x, y, z, flat);
                if d > self.range[*b as usize].1 { d } else { d.max(self.point(*b, x, y, z, flat)) }
            }
            Node::Spline(s) => self.splines[*s].apply(&mut |c| self.point(c, x, y, z, flat)) as f64,
            Node::YGradient { from, to, a, b } => clamped_map(y as f64, *from as f64, *to as f64, *a, *b),
            Node::Blended(b) => self.blended[*b].get(x, y, z),
            Node::EndIslands => self.end.as_ref().unwrap().get(x, z),
            Node::Interpolated { input, .. } => self.point(*input, x, y, z, flat),
            Node::FlatCache { input, slot } => {
                let (i, j) = ((x >> 2) - flat.quart_x, (z >> 2) - flat.quart_z);
                if i >= 0 && j >= 0 && i <= flat.size && j <= flat.size {
                    let k = (i * 5 + j) as usize;
                    if flat.valid[*slot] >> k & 1 == 0 {
                        let v = self.point(*input, x >> 2 << 2, 0, z >> 2 << 2, flat);
                        flat.values[*slot][k] = v;
                        flat.valid[*slot] |= 1 << k;
                    }
                    flat.values[*slot][k]
                } else {
                    self.point(*input, x, y, z, flat)
                }
            }
        }
    }
}

impl Graph {
    /// Value range of a node over one cell, given the ranges of the interpolated functions and
    /// the block heights of the cell. Conservative up to rounding.
    pub fn bounds(&self, node: NodeId, slots: &[(f64, f64)], y: (i32, i32)) -> (f64, f64) {
        let b = |n: &NodeId| self.bounds(*n, slots, y);
        match &self.nodes[node as usize] {
            Node::Const(c) => (*c, *c),
            Node::Interpolated { slot, .. } => slots[*slot],
            Node::Clamp { input, min, max } => {
                let (lo, hi) = b(input);
                (lo.clamp(*min, *max), hi.clamp(*min, *max))
            }
            Node::Map { kind, input } => {
                let (lo, hi) = b(input);
                let (p, q) = (map_value(*kind, lo), map_value(*kind, hi));
                match kind {
                    MapKind::Abs | MapKind::Square if lo < 0.0 && hi > 0.0 => (0.0, p.max(q)),
                    _ => (p.min(q), p.max(q)),
                }
            }
            Node::AddConst { input, c } => {
                let (lo, hi) = b(input);
                (lo + c, hi + c)
            }
            Node::MulConst { input, c } => {
                let (lo, hi) = b(input);
                ((lo * c).min(hi * c), (lo * c).max(hi * c))
            }
            Node::Add(p, q) => {
                let (p, q) = (b(p), b(q));
                (p.0 + q.0, p.1 + q.1)
            }
            Node::Mul(p, q) => {
                let (p, q) = (b(p), b(q));
                let c = [p.0 * q.0, p.0 * q.1, p.1 * q.0, p.1 * q.1];
                if c.iter().any(|v| v.is_nan()) {
                    return (f64::NEG_INFINITY, f64::INFINITY);
                }
                (c.iter().copied().fold(f64::INFINITY, f64::min), c.iter().copied().fold(f64::NEG_INFINITY, f64::max))
            }
            Node::Min(p, q) => {
                let (p, q) = (b(p), b(q));
                (p.0.min(q.0), p.1.min(q.1))
            }
            Node::Max(p, q) => {
                let (p, q) = (b(p), b(q));
                (p.0.max(q.0), p.1.max(q.1))
            }
            Node::RangeChoice { input, min, max, inside, outside } => {
                let (lo, hi) = b(input);
                if lo >= *min && hi < *max {
                    return b(inside);
                }
                if hi < *min || lo >= *max {
                    return b(outside);
                }
                let (p, q) = (b(inside), b(outside));
                (p.0.min(q.0), p.1.max(q.1))
            }
            Node::YGradient { from, to, a, b } => {
                let v = |y: i32| clamped_map(y as f64, *from as f64, *to as f64, *a, *b);
                let (p, q) = (v(y.0), v(y.1));
                (p.min(q), p.max(q))
            }
            _ => self.range[node as usize],
        }
    }
}

/// Interpolated values of a cell, x then y then z (`Mth.lerp3`, used while filling cells).
#[inline]
pub fn cell_lerp_xyz(c: &[f64; 8], tx: f64, ty: f64, tz: f64) -> f64 {
    super::noise::lerp3(tx, ty, tz, c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7])
}

/// Interpolated value, y then x then z (`updateForY/X/Z`, used by the ore vein filler).
#[inline]
pub fn cell_lerp_yxz(c: &[f64; 8], tx: f64, ty: f64, tz: f64) -> f64 {
    let a = lerp(tx, lerp(ty, c[0], c[2]), lerp(ty, c[1], c[3]));
    let b = lerp(tx, lerp(ty, c[4], c[6]), lerp(ty, c[5], c[7]));
    lerp(tz, a, b)
}

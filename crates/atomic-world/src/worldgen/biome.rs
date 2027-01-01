//! Biome sources: the multi-noise parameter R-tree, the End rings, biome properties used by the
//! generator and `BiomeManager` zooming.

use super::data::{self, f32_of, strip};
use super::noise::PerlinSimplexNoise;
use super::random::{RandomSource, WorldgenRandom};
use atomic_protocol::types::BlockPos;
use std::sync::OnceLock;

/// Network registry id of a biome path.
pub fn biome_id(name: &str) -> u8 {
    super::biome_names::BIOME_NAMES.iter().position(|n| *n == name).unwrap_or(0) as u8
}

pub fn biome_name(id: u8) -> &'static str {
    super::biome_names::BIOME_NAMES[id as usize]
}

pub const BIOME_COUNT: usize = 65;

type Space = [(i64, i64); 7];

#[derive(Debug, Clone)]
enum RNode {
    Leaf(Space, u8),
    Tree(Space, Vec<RNode>),
}

impl RNode {
    fn space(&self) -> &Space {
        match self {
            RNode::Leaf(s, _) | RNode::Tree(s, _) => s,
        }
    }

    fn tree(children: Vec<RNode>) -> RNode {
        let mut s = *children[0].space();
        for c in &children[1..] {
            for (a, b) in s.iter_mut().zip(c.space()) {
                *a = (a.0.min(b.0), a.1.max(b.1));
            }
        }
        RNode::Tree(s, children)
    }
}

fn mid(p: (i64, i64)) -> i64 {
    (p.0 + p.1) / 2
}

fn sort_nodes(v: &mut [RNode], axis: usize, absolute: bool) {
    v.sort_by_cached_key(|n| {
        let mut k = [0i64; 7];
        for (i, e) in k.iter_mut().enumerate() {
            let m = mid(n.space()[(axis + i) % 7]);
            *e = if absolute { m.abs() } else { m };
        }
        k
    });
}

fn bucketize(nodes: Vec<RNode>) -> Vec<RNode> {
    let n = nodes.len();
    let size = 6f64.powf(((n as f64 - 0.01).ln() / 6f64.ln()).floor()) as usize;
    let mut out = Vec::new();
    let mut cur = Vec::new();
    for e in nodes {
        cur.push(e);
        if cur.len() >= size {
            out.push(RNode::tree(std::mem::take(&mut cur)));
        }
    }
    if !cur.is_empty() {
        out.push(RNode::tree(cur));
    }
    out
}

fn build_tree(mut nodes: Vec<RNode>) -> RNode {
    if nodes.len() == 1 {
        return nodes.pop().unwrap();
    }
    if nodes.len() <= 6 {
        nodes.sort_by_key(|n| n.space().iter().map(|p| mid(*p).abs()).sum::<i64>());
        return RNode::tree(nodes);
    }
    let mut best: Option<(i64, usize, Vec<RNode>)> = None;
    for axis in 0..7 {
        sort_nodes(&mut nodes, axis, false);
        let buckets = bucketize(nodes.clone());
        let cost: i64 = buckets.iter().map(|b| b.space().iter().map(|p| (p.1 - p.0).abs()).sum::<i64>()).sum();
        if best.as_ref().is_none_or(|b| b.0 > cost) {
            best = Some((cost, axis, buckets));
        }
    }
    let (_, axis, mut buckets) = best.unwrap();
    sort_nodes(&mut buckets, axis, true);
    RNode::tree(
        buckets
            .into_iter()
            .map(|b| match b {
                RNode::Tree(_, c) => build_tree(c),
                leaf => leaf,
            })
            .collect(),
    )
}

/// `Climate.quantizeCoord`.
#[inline]
pub fn quantize(v: f32) -> i64 {
    (v * 10_000.0) as i64
}

/// Children of a node that are looked at together.
const TOGETHER: usize = 8;

/// The spaces of up to [`TOGETHER`] siblings: lowest and highest value per axis, then per sibling.
struct Siblings {
    low: [[i32; TOGETHER]; 7],
    high: [[i32; TOGETHER]; 7],
}

impl Siblings {
    fn new(s: &[Space]) -> Self {
        // No climate is anywhere near the spaces in the places that are left.
        let none = (i32::MAX / 2, i32::MAX / 2);
        let at = |axis: usize, i: usize| s.get(i).map_or(none, |s| (s[axis].0 as i32, s[axis].1 as i32));
        Siblings {
            low: std::array::from_fn(|a| std::array::from_fn(|i| at(a, i).0)),
            high: std::array::from_fn(|a| std::array::from_fn(|i| at(a, i).1)),
        }
    }

    #[inline]
    fn distances(&self, t: &[i32; 7]) -> [u64; TOGETHER] {
        let mut out = [0; TOGETHER];
        for ((low, high), v) in self.low.iter().zip(&self.high).zip(t) {
            for i in 0..TOGETHER {
                let d = (v - high[i]).max(low[i] - v).max(0) as u32 as u64;
                out[i] += d * d;
            }
        }
        out
    }
}

/// `MultiNoiseBiomeSource` parameter index: the R-tree flattened so siblings are contiguous.
pub struct ParameterList {
    spaces: Vec<Space>,
    /// The children of each node, and where they start in it.
    siblings: Vec<Siblings>,
    groups: Vec<u32>,
    /// `(first child, child count)`, or `(biome, 0)` for leaves.
    links: Vec<(u32, u32)>,
}

impl ParameterList {
    fn flatten(root: RNode) -> Self {
        let (siblings, groups) = (Vec::new(), Vec::new());
        let mut out = ParameterList { spaces: vec![*root.space()], siblings, groups, links: vec![(0, 0)] };
        let mut queue = std::collections::VecDeque::from([(0usize, root)]);
        while let Some((at, n)) = queue.pop_front() {
            match n {
                RNode::Leaf(_, b) => out.links[at] = (b as u32, 0),
                RNode::Tree(_, children) => {
                    out.links[at] = (out.spaces.len() as u32, children.len() as u32);
                    for c in children {
                        out.spaces.push(*c.space());
                        out.links.push((0, 0));
                        queue.push_back((out.spaces.len() - 1, c));
                    }
                }
            }
        }
        for (first, count) in &out.links {
            out.groups.push(out.siblings.len() as u32);
            // A leaf has its biome in place of the first child.
            let children = if *count == 0 { &[][..] } else { &out.spaces[*first as usize..][..*count as usize] };
            out.siblings.extend(children.chunks(TOGETHER).map(Siblings::new));
        }
        out
    }

    #[inline]
    fn distance(&self, n: u32, t: &[i64; 7]) -> i64 {
        let mut l = 0;
        for (p, v) in self.spaces[n as usize].iter().zip(t) {
            let d = (v - p.1).max(p.0 - v).max(0);
            l += d * d;
        }
        l
    }

    fn search(&self, n: u32, t: &[i32; 7], best: &mut (u64, u32)) {
        let (first, count) = self.links[n as usize];
        let group = self.groups[n as usize] as usize;
        let siblings = &self.siblings[group..][..(count as usize).div_ceil(TOGETHER)];
        for (k, s) in siblings.iter().enumerate() {
            let (at, distances) = (k * TOGETHER, s.distances(t));
            for (i, d) in distances.into_iter().enumerate() {
                // Places without a child have the greatest distance.
                if best.0 > d {
                    let c = first + (at + i) as u32;
                    if self.links[c as usize].1 == 0 {
                        *best = (d, c);
                    } else {
                        self.search(c, t, best);
                    }
                }
            }
        }
    }

    /// Nearest leaf. Vanilla starts from the previous result of the thread, which decides ties,
    /// so callers iterate in vanilla order and pass the last leaf along.
    #[inline]
    pub fn find_from(&self, t: &[i64; 7], last: Option<u32>) -> u32 {
        let mut best = last.map_or((u64::MAX, 0), |l| (self.distance(l, t) as u64, l));
        // Climate is between -2 and 2, and ten thousand times that here.
        self.search(0, &t.map(|v| v as i32), &mut best);
        best.1
    }

    #[inline]
    pub fn biome(&self, leaf: u32) -> u8 {
        self.links[leaf as usize].0 as u8
    }

    fn load(name: &str) -> Self {
        let rows = data::require(&format!("biome_parameters/{name}")).as_array().unwrap();
        let leaves = rows
            .iter()
            .map(|r| {
                let q = |i: usize| quantize(f32_of(&r[i]));
                let mut s: Space = [(0, 0); 7];
                for (i, e) in s.iter_mut().take(6).enumerate() {
                    *e = (q(i * 2), q(i * 2 + 1));
                }
                s[6] = (q(12), q(12));
                RNode::Leaf(s, biome_id(strip(r[13].as_str().unwrap())))
            })
            .collect();
        Self::flatten(build_tree(leaves))
    }

    pub fn overworld() -> &'static Self {
        static P: OnceLock<ParameterList> = OnceLock::new();
        P.get_or_init(|| Self::load("overworld"))
    }

    pub fn nether() -> &'static Self {
        static P: OnceLock<ParameterList> = OnceLock::new();
        P.get_or_init(|| Self::load("nether"))
    }

    pub fn find(&self, t: &[i64; 7]) -> u8 {
        self.biome(self.find_from(t, None))
    }
}

/// `Biome.ClimateSettings` plus the generation settings used by the pipeline.
pub struct BiomeInfo {
    pub name: &'static str,
    pub temperature: f32,
    pub frozen_modifier: bool,
    pub has_precipitation: bool,
    /// Carvers in order.
    pub carvers: Vec<&'static str>,
    /// Placed features per decoration step.
    pub features: Vec<Vec<&'static str>>,
    pub spawn_probability: f32,
}

pub fn info(id: u8) -> &'static BiomeInfo {
    static B: OnceLock<Vec<BiomeInfo>> = OnceLock::new();
    &B.get_or_init(|| {
        super::biome_names::BIOME_NAMES
            .iter()
            .map(|name| {
                let v = data::require(&format!("worldgen/biome/{name}"));
                let list = |v: &'static serde_json::Value| -> Vec<&'static str> {
                    match v {
                        serde_json::Value::String(s) => vec![strip(s)],
                        serde_json::Value::Array(a) => a.iter().map(data::str_of).collect(),
                        _ => Vec::new(),
                    }
                };
                BiomeInfo {
                    name,
                    temperature: f32_of(&v["temperature"]),
                    frozen_modifier: v["temperature_modifier"] == "frozen",
                    has_precipitation: v["has_precipitation"].as_bool().unwrap_or(false),
                    carvers: list(&v["carvers"]),
                    features: v["features"].as_array().map(|a| a.iter().map(list).collect()).unwrap_or_default(),
                    spawn_probability: v["creature_spawn_probability"].as_f64().unwrap_or(0.1f32 as f64) as f32,
                }
            })
            .collect()
    })[id as usize]
}

struct BiomeNoises {
    temperature: PerlinSimplexNoise,
    frozen: PerlinSimplexNoise,
    info: PerlinSimplexNoise,
}

fn noises() -> &'static BiomeNoises {
    static N: OnceLock<BiomeNoises> = OnceLock::new();
    N.get_or_init(|| BiomeNoises {
        temperature: PerlinSimplexNoise::new(&mut WorldgenRandom::legacy(1234), &[0]),
        frozen: PerlinSimplexNoise::new(&mut WorldgenRandom::legacy(3456), &[-2, -1, 0]),
        info: PerlinSimplexNoise::new(&mut WorldgenRandom::legacy(2345), &[0]),
    })
}

/// `Biome.BIOME_INFO_NOISE.getValue(x, z, false)`.
pub fn biome_info_noise(x: f64, z: f64) -> f64 {
    noises().info.get(x, z, false)
}

/// `Biome.getHeightAdjustedTemperature`.
pub fn temperature(biome: u8, p: BlockPos, sea_level: i32) -> f32 {
    let b = info(biome);
    let n = noises();
    let mut t = b.temperature;
    if b.frozen_modifier {
        let d = n.frozen.get(p.x as f64 * 0.05, p.z as f64 * 0.05, false) * 7.0;
        let d1 = n.info.get(p.x as f64 * 0.2, p.z as f64 * 0.2, false);
        if d + d1 < 0.3 && n.info.get(p.x as f64 * 0.09, p.z as f64 * 0.09, false) < 0.8 {
            t = 0.2;
        }
    }
    let i = sea_level + 17;
    if p.y > i {
        let f = (n.temperature.get((p.x as f32 / 8.0) as f64, (p.z as f32 / 8.0) as f64, false) * 8.0) as f32;
        t - (f + p.y as f32 - i as f32) * 0.05 / 40.0
    } else {
        t
    }
}

pub fn warm_enough_to_rain(biome: u8, p: BlockPos, sea_level: i32) -> bool {
    temperature(biome, p, sea_level) >= 0.15
}

/// `BiomeManager.obfuscateSeed`: the first eight bytes (little endian) of SHA-256 of the seed.
pub fn obfuscate_seed(seed: i64) -> i64 {
    let d = sha256(&seed.to_le_bytes());
    i64::from_le_bytes(d[..8].try_into().unwrap())
}

fn sha256(msg: &[u8]) -> [u8; 32] {
    let frac = |v: f64| ((v - v.floor()) * 4_294_967_296.0) as u32;
    let mut primes = Vec::new();
    let mut n = 2u32;
    while primes.len() < 64 {
        if primes.iter().all(|p| n % p != 0) {
            primes.push(n);
        }
        n += 1;
    }
    // Cube/square root fractions; doubles carry enough bits for the leading 32.
    let k: Vec<u32> = primes.iter().map(|p| frac((*p as f64).cbrt())).collect();
    let mut h: Vec<u32> = primes[..8].iter().map(|p| frac((*p as f64).sqrt())).collect();
    let mut m = msg.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&((msg.len() as u64) * 8).to_be_bytes());
    for block in m.chunks(64) {
        let mut w = [0u32; 64];
        for (i, c) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes(c.try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v: [u32; 8] = h.clone().try_into().unwrap();
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// Lower corner of the 2x2x2 quart cells [`zoom`] chooses from.
#[inline]
pub fn zoom_cell(p: BlockPos) -> (i32, i32, i32) {
    ((p.x - 2) >> 2, (p.y - 2) >> 2, (p.z - 2) >> 2)
}

/// Biome shared by all eight candidates of [`zoom`], if they agree. Most of a chunk does.
#[inline]
pub fn uniform_cell(c: (i32, i32, i32), mut at: impl FnMut(i32, i32, i32) -> u8) -> Option<u8> {
    let first = at(c.0, c.1, c.2);
    (1..8).all(|i| at(c.0 + (i >> 2 & 1), c.1 + (i >> 1 & 1), c.2 + (i & 1)) == first).then_some(first)
}

/// `BiomeManager.getBiome`: the quart cell whose jittered centre is nearest to a block.
pub fn zoom(zoom_seed: i64, p: BlockPos) -> (i32, i32, i32) {
    let next = |s: i64, v: i64| {
        s.wrapping_mul(s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407)).wrapping_add(v)
    };
    let fiddle = |s: i64| (((s >> 24) & 1023) - 512) as f64 * 8.789_062_5E-4;
    let (i, j, k) = (p.x - 2, p.y - 2, p.z - 2);
    let (qx, qy, qz) = (i >> 2, j >> 2, k >> 2);
    let (d, d1, d2) = ((i & 3) as f64 / 4.0, (j & 3) as f64 / 4.0, (k & 3) as f64 / 4.0);
    let mut best = (0, f64::INFINITY);
    for c in 0..8 {
        let (a, b, e) = (c >> 2 & 1, c >> 1 & 1, c & 1);
        let (x, y, z) = ((qx + a) as i64, (qy + b) as i64, (qz + e) as i64);
        let mut l = next(zoom_seed, x);
        for v in [y, z, x, y, z] {
            l = next(l, v);
        }
        let f0 = fiddle(l);
        l = next(l, zoom_seed);
        let f1 = fiddle(l);
        l = next(l, zoom_seed);
        let f2 = fiddle(l);
        let sq = |v: f64| v * v;
        let dist = sq(d2 - e as f64 + f2) + sq(d1 - b as f64 + f1) + sq(d - a as f64 + f0);
        if best.1 > dist {
            best = (c, dist);
        }
    }
    let c = best.0;
    (qx + (c >> 2 & 1), qy + (c >> 1 & 1), qz + (c & 1))
}

/// `MultiNoiseBiomeSource` / `TheEndBiomeSource` / `FixedBiomeSource`.
pub enum BiomeSource {
    MultiNoise(&'static ParameterList),
    End,
    Fixed(u8),
}

impl BiomeSource {
    /// Every biome the source can produce, in vanilla order (used for the feature ordering).
    pub fn possible(&self, name: &str) -> Vec<u8> {
        match self {
            BiomeSource::End => {
                ["the_end", "end_highlands", "end_midlands", "small_end_islands", "end_barrens"].map(biome_id).to_vec()
            }
            BiomeSource::Fixed(b) => vec![*b],
            BiomeSource::MultiNoise(_) => {
                let mut out = Vec::new();
                for r in data::require(&format!("biome_parameters/{name}")).as_array().unwrap() {
                    let b = biome_id(strip(r[13].as_str().unwrap()));
                    if !out.contains(&b) {
                        out.push(b);
                    }
                }
                out
            }
        }
    }
}

/// Seeds a legacy worldgen random (helper for callers without the trait in scope).
pub fn legacy_random(seed: i64) -> WorldgenRandom {
    let mut r = WorldgenRandom::legacy(0);
    r.set_seed(seed);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_biome_is_found() {
        // One child after the other, as vanilla does.
        fn search(p: &ParameterList, n: u32, t: &[i64; 7], best: &mut (i64, u32)) {
            let (first, count) = p.links[n as usize];
            for c in first..first + count {
                let d = p.distance(c, t);
                if best.0 > d {
                    if p.links[c as usize].1 == 0 { *best = (d, c) } else { search(p, c, t, best) }
                }
            }
        }
        let mut r = WorldgenRandom::legacy(5);
        for p in [ParameterList::overworld(), ParameterList::nether()] {
            let mut last = None;
            for i in 0..3000 {
                let wide = if i % 10 == 0 { 60_000 } else { 24_000 };
                let mut t: [i64; 7] = std::array::from_fn(|_| (r.next_int(wide) - wide / 2) as i64);
                t[6] = 0;
                let mut best = last.map_or((i64::MAX, 0), |l| (p.distance(l, &t), l));
                search(p, 0, &t, &mut best);
                assert_eq!(p.find_from(&t, last), best.1);
                last = Some(best.1);
            }
        }
    }

    #[test]
    fn sha256_matches_the_reference() {
        let d = sha256(b"abc");
        assert_eq!(d[..4], [0xba, 0x78, 0x16, 0xbf]);
        assert_eq!(d[28..], [0xf2, 0x00, 0x15, 0xad]);
    }
}

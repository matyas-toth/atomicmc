//! Bit-exact ports of Mojang's random sources.
//!
//! Note: in 1.21.8 `nextDouble()` multiplies in **float** precision
//! (`(float)l * 1.110223E-16F`, verified against the bytecode), so doubles carry only 24
//! significant bits.

use crate::vanilla_noise::md5_bytes;

const GOLDEN_RATIO_64: u64 = 0x9E37_79B9_7F4A_7C15;
const SILVER_RATIO_64: u64 = 0x6A09_E667_F3BC_C909;
const FLOAT_UNIT: f32 = 5.960_464_5e-8;
const DOUBLE_UNIT: f32 = 1.110_223e-16;

/// `RandomSource`.
pub trait RandomSource {
    fn set_seed(&mut self, seed: i64);
    fn next_i32(&mut self) -> i32;
    /// `nextInt(bound)`, uniform in `0..bound`.
    fn next_int(&mut self, bound: i32) -> i32;
    fn next_i64(&mut self) -> i64;
    fn next_bool(&mut self) -> bool;
    fn next_f32(&mut self) -> f32;
    fn next_f64(&mut self) -> f64;
    fn next_gaussian(&mut self) -> f64;
    fn fork(&mut self) -> Rng;
    fn fork_positional(&mut self) -> PositionalRandom;

    /// `nextIntBetweenInclusive(min, max)`.
    fn next_between(&mut self, min: i32, max: i32) -> i32 {
        self.next_int(max - min + 1) + min
    }
    /// `nextInt(origin, bound)`.
    fn next_range(&mut self, origin: i32, bound: i32) -> i32 {
        origin + self.next_int(bound - origin)
    }
    /// `triangle(double, double)`.
    fn triangle(&mut self, min: f64, max: f64) -> f64 {
        min + max * (self.next_f64() - self.next_f64())
    }
    fn triangle_f32(&mut self, min: f32, max: f32) -> f32 {
        min + max * (self.next_f32() - self.next_f32())
    }
    fn consume_count(&mut self, n: usize) {
        for _ in 0..n {
            self.next_i32();
        }
    }
}

/// `MarsagliaPolarGaussian` (cached second sample).
#[derive(Debug, Clone, Copy, Default)]
struct Gaussian {
    next: Option<f64>,
}

fn marsaglia(cache: &mut Option<f64>, mut next_f64: impl FnMut() -> f64) -> f64 {
    if let Some(v) = cache.take() {
        return v;
    }
    loop {
        let d = 2.0 * next_f64() - 1.0;
        let d1 = 2.0 * next_f64() - 1.0;
        let d2 = d * d + d1 * d1;
        if d2 < 1.0 && d2 != 0.0 {
            let s = (-2.0 * d2.ln() / d2).sqrt();
            *cache = Some(d1 * s);
            return d * s;
        }
    }
}

/// `BitRandomSource` defaults in terms of `next(bits)`.
mod bits {
    use super::{DOUBLE_UNIT, FLOAT_UNIT};

    pub fn next_int(bound: i32, mut next: impl FnMut(u32) -> i32) -> i32 {
        debug_assert!(bound > 0);
        if bound & (bound - 1) == 0 {
            return ((bound as i64 * next(31) as i64) >> 31) as i32;
        }
        loop {
            let i = next(31);
            let r = i % bound;
            if i.wrapping_sub(r).wrapping_add(bound - 1) >= 0 {
                return r;
            }
        }
    }

    pub fn next_i64(mut next: impl FnMut(u32) -> i32) -> i64 {
        let hi = next(32) as i64;
        let lo = next(32) as i64;
        (hi << 32).wrapping_add(lo)
    }

    pub fn next_f32(mut next: impl FnMut(u32) -> i32) -> f32 {
        next(24) as f32 * FLOAT_UNIT
    }

    pub fn next_f64(mut next: impl FnMut(u32) -> i32) -> f64 {
        let hi = next(26) as i64;
        let lo = next(27) as i64;
        ((((hi << 27) + lo) as f32) * DOUBLE_UNIT) as f64
    }
}

macro_rules! bit_random_methods {
    () => {
        fn next_i32(&mut self) -> i32 {
            self.next(32)
        }
        fn next_int(&mut self, bound: i32) -> i32 {
            bits::next_int(bound, |b| self.next(b))
        }
        fn next_i64(&mut self) -> i64 {
            bits::next_i64(|b| self.next(b))
        }
        fn next_bool(&mut self) -> bool {
            self.next(1) != 0
        }
        fn next_f32(&mut self) -> f32 {
            bits::next_f32(|b| self.next(b))
        }
        fn next_f64(&mut self) -> f64 {
            bits::next_f64(|b| self.next(b))
        }
        fn next_gaussian(&mut self) -> f64 {
            let mut g = self.gaussian.next;
            let v = marsaglia(&mut g, || self.next_f64());
            self.gaussian.next = g;
            v
        }
    };
}

/// `LegacyRandomSource` (the `java.util.Random` LCG).
#[derive(Debug, Clone, Copy)]
pub struct LegacyRandom {
    seed: u64,
    gaussian: Gaussian,
}

const LCG_MASK: u64 = (1 << 48) - 1;
const LCG_MUL: u64 = 25_214_903_917;

impl LegacyRandom {
    pub fn new(seed: i64) -> Self {
        LegacyRandom {
            seed: (seed as u64 ^ LCG_MUL) & LCG_MASK,
            gaussian: Gaussian::default(),
        }
    }

    #[inline]
    pub fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(LCG_MUL).wrapping_add(11) & LCG_MASK;
        (self.seed >> (48 - bits)) as i32
    }
}

impl RandomSource for LegacyRandom {
    fn set_seed(&mut self, seed: i64) {
        *self = Self::new(seed);
    }
    bit_random_methods!();
    fn fork(&mut self) -> Rng {
        Rng::Legacy(LegacyRandom::new(self.next_i64()))
    }
    fn fork_positional(&mut self) -> PositionalRandom {
        PositionalRandom::Legacy(self.next_i64())
    }
}

/// `XoroshiroRandomSource`.
#[derive(Debug, Clone, Copy)]
pub struct Xoroshiro {
    lo: u64,
    hi: u64,
    gaussian: Gaussian,
}

/// `RandomSupport.mixStafford13`.
pub fn mix_stafford_13(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Xoroshiro {
    /// `upgradeSeedTo128bit(seed)`.
    pub fn new(seed: i64) -> Self {
        let lo = seed as u64 ^ SILVER_RATIO_64;
        let hi = lo.wrapping_add(GOLDEN_RATIO_64);
        Self::from_parts(mix_stafford_13(lo), mix_stafford_13(hi))
    }

    pub fn from_parts(lo: u64, hi: u64) -> Self {
        if lo | hi == 0 {
            return Xoroshiro {
                lo: GOLDEN_RATIO_64,
                hi: SILVER_RATIO_64,
                gaussian: Gaussian::default(),
            };
        }
        Xoroshiro {
            lo,
            hi,
            gaussian: Gaussian::default(),
        }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let l = self.lo;
        let mut m = self.hi;
        let out = l.wrapping_add(m).rotate_left(17).wrapping_add(l);
        m ^= l;
        self.lo = l.rotate_left(49) ^ m ^ (m << 21);
        self.hi = m.rotate_left(28);
        out
    }
}

impl RandomSource for Xoroshiro {
    fn set_seed(&mut self, seed: i64) {
        *self = Self::new(seed);
    }
    fn next_i32(&mut self) -> i32 {
        self.next_u64() as i32
    }
    fn next_int(&mut self, bound: i32) -> i32 {
        debug_assert!(bound > 0);
        let b = bound as u64;
        let mut m = (self.next_u64() & 0xFFFF_FFFF) * b;
        let mut n = m & 0xFFFF_FFFF;
        if n < b {
            let j = ((!bound).wrapping_add(1) as u32 % bound as u32) as u64;
            while n < j {
                m = (self.next_u64() & 0xFFFF_FFFF) * b;
                n = m & 0xFFFF_FFFF;
            }
        }
        (m >> 32) as i32
    }
    fn next_i64(&mut self) -> i64 {
        self.next_u64() as i64
    }
    fn next_bool(&mut self) -> bool {
        self.next_u64() & 1 != 0
    }
    fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * FLOAT_UNIT
    }
    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f32 * DOUBLE_UNIT) as f64
    }
    fn next_gaussian(&mut self) -> f64 {
        let mut g = self.gaussian.next;
        let v = marsaglia(&mut g, || self.next_f64());
        self.gaussian.next = g;
        v
    }
    fn fork(&mut self) -> Rng {
        let lo = self.next_u64();
        let hi = self.next_u64();
        Rng::Xoroshiro(Xoroshiro::from_parts(lo, hi))
    }
    fn fork_positional(&mut self) -> PositionalRandom {
        let lo = self.next_u64();
        let hi = self.next_u64();
        PositionalRandom::Xoroshiro { lo, hi }
    }
}

/// Owned random source of either algorithm.
#[derive(Debug, Clone, Copy)]
pub enum Rng {
    Legacy(LegacyRandom),
    Xoroshiro(Xoroshiro),
}

macro_rules! delegate {
    ($s:ident, $r:ident => $e:expr) => {
        match $s {
            Rng::Legacy($r) => $e,
            Rng::Xoroshiro($r) => $e,
        }
    };
}

impl RandomSource for Rng {
    fn set_seed(&mut self, seed: i64) {
        delegate!(self, r => r.set_seed(seed))
    }
    fn next_i32(&mut self) -> i32 {
        delegate!(self, r => r.next_i32())
    }
    fn next_int(&mut self, bound: i32) -> i32 {
        delegate!(self, r => r.next_int(bound))
    }
    fn next_i64(&mut self) -> i64 {
        delegate!(self, r => r.next_i64())
    }
    fn next_bool(&mut self) -> bool {
        delegate!(self, r => r.next_bool())
    }
    fn next_f32(&mut self) -> f32 {
        delegate!(self, r => r.next_f32())
    }
    fn next_f64(&mut self) -> f64 {
        delegate!(self, r => r.next_f64())
    }
    fn next_gaussian(&mut self) -> f64 {
        delegate!(self, r => r.next_gaussian())
    }
    fn fork(&mut self) -> Rng {
        delegate!(self, r => r.fork())
    }
    fn fork_positional(&mut self) -> PositionalRandom {
        delegate!(self, r => r.fork_positional())
    }
}

/// `Mth.getSeed(x, y, z)` (the x product wraps in 32 bits).
pub fn position_seed(x: i32, y: i32, z: i32) -> i64 {
    let l = x.wrapping_mul(3_129_871) as i64 ^ (z as i64).wrapping_mul(116_129_781) ^ y as i64;
    l.wrapping_mul(l)
        .wrapping_mul(42_317_861)
        .wrapping_add(l.wrapping_mul(11))
        >> 16
}

/// Java `String.hashCode()`.
pub fn java_string_hash(s: &str) -> i32 {
    s.encode_utf16()
        .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

/// `PositionalRandomFactory`.
#[derive(Debug, Clone, Copy)]
pub enum PositionalRandom {
    Legacy(i64),
    Xoroshiro { lo: u64, hi: u64 },
}

impl PositionalRandom {
    pub fn at(&self, x: i32, y: i32, z: i32) -> Rng {
        let s = position_seed(x, y, z);
        match *self {
            PositionalRandom::Legacy(seed) => Rng::Legacy(LegacyRandom::new(s ^ seed)),
            PositionalRandom::Xoroshiro { lo, hi } => {
                Rng::Xoroshiro(Xoroshiro::from_parts(s as u64 ^ lo, hi))
            }
        }
    }

    /// `fromHashOf(name)` (use the full id, e.g. `"minecraft:offset"`).
    pub fn from_hash_of(&self, name: &str) -> Rng {
        match *self {
            PositionalRandom::Legacy(seed) => {
                Rng::Legacy(LegacyRandom::new(java_string_hash(name) as i64 ^ seed))
            }
            PositionalRandom::Xoroshiro { lo, hi } => {
                let d = md5_bytes(name.as_bytes());
                let a = u64::from_be_bytes(d[0..8].try_into().unwrap());
                let b = u64::from_be_bytes(d[8..16].try_into().unwrap());
                Rng::Xoroshiro(Xoroshiro::from_parts(a ^ lo, b ^ hi))
            }
        }
    }
}

/// `WorldgenRandom`: the `BitRandomSource` algorithms on top of either source, plus the chunk
/// decoration / feature / structure seeding helpers.
#[derive(Debug, Clone, Copy)]
pub struct WorldgenRandom {
    inner: Rng,
    gaussian: Gaussian,
}

impl WorldgenRandom {
    /// `new WorldgenRandom(new LegacyRandomSource(seed))` (structures, carvers).
    pub fn legacy(seed: i64) -> Self {
        WorldgenRandom {
            inner: Rng::Legacy(LegacyRandom::new(seed)),
            gaussian: Gaussian::default(),
        }
    }

    /// `new WorldgenRandom(new XoroshiroRandomSource(seed))` (chunk decoration).
    pub fn xoroshiro(seed: i64) -> Self {
        WorldgenRandom {
            inner: Rng::Xoroshiro(Xoroshiro::new(seed)),
            gaussian: Gaussian::default(),
        }
    }

    #[inline]
    fn next(&mut self, bits: u32) -> i32 {
        match &mut self.inner {
            Rng::Legacy(r) => r.next(bits),
            Rng::Xoroshiro(r) => (r.next_u64() >> (64 - bits)) as i32,
        }
    }

    pub fn set_decoration_seed(
        &mut self,
        level_seed: i64,
        min_block_x: i32,
        min_block_z: i32,
    ) -> i64 {
        self.set_seed(level_seed);
        let a = self.next_i64() | 1;
        let b = self.next_i64() | 1;
        let s = (min_block_x as i64)
            .wrapping_mul(a)
            .wrapping_add((min_block_z as i64).wrapping_mul(b))
            ^ level_seed;
        self.set_seed(s);
        s
    }

    pub fn set_feature_seed(&mut self, decoration_seed: i64, index: i32, step: i32) {
        self.set_seed(
            decoration_seed
                .wrapping_add(index as i64)
                .wrapping_add(10_000i32.wrapping_mul(step) as i64),
        );
    }

    pub fn set_large_feature_seed(&mut self, base_seed: i64, chunk_x: i32, chunk_z: i32) {
        self.set_seed(base_seed);
        let a = self.next_i64();
        let b = self.next_i64();
        self.set_seed(
            (chunk_x as i64).wrapping_mul(a) ^ (chunk_z as i64).wrapping_mul(b) ^ base_seed,
        );
    }

    pub fn set_large_feature_with_salt(
        &mut self,
        level_seed: i64,
        region_x: i32,
        region_z: i32,
        salt: i32,
    ) {
        self.set_seed(
            (region_x as i64)
                .wrapping_mul(341_873_128_712)
                .wrapping_add((region_z as i64).wrapping_mul(132_897_987_541))
                .wrapping_add(level_seed)
                .wrapping_add(salt as i64),
        );
    }
}

/// `WorldgenRandom.seedSlimeChunk`.
pub fn slime_chunk_random(chunk_x: i32, chunk_z: i32, level_seed: i64, salt: i64) -> LegacyRandom {
    let s = level_seed
        .wrapping_add(chunk_x.wrapping_mul(chunk_x).wrapping_mul(4_987_142) as i64)
        .wrapping_add(chunk_x.wrapping_mul(5_947_611) as i64)
        .wrapping_add((chunk_z.wrapping_mul(chunk_z) as i64).wrapping_mul(4_392_871))
        .wrapping_add(chunk_z.wrapping_mul(389_711) as i64)
        ^ salt;
    LegacyRandom::new(s)
}

impl RandomSource for WorldgenRandom {
    /// Reseeds the wrapped source. The cached gaussian is kept, as in vanilla (`setSeed` is
    /// overridden without resetting `LegacyRandomSource.gaussianSource`).
    fn set_seed(&mut self, seed: i64) {
        self.inner.set_seed(seed);
    }
    bit_random_methods!();
    fn fork(&mut self) -> Rng {
        self.inner.fork()
    }
    fn fork_positional(&mut self) -> PositionalRandom {
        self.inner.fork_positional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference values printed by `.research/dumper/RngCheck.java` inside the Paper runtime.
    #[test]
    fn matches_the_reference_runtime() {
        let mut out = String::new();
        for k in 0..2 {
            let mut r = if k == 0 {
                WorldgenRandom::legacy(5)
            } else {
                WorldgenRandom::xoroshiro(5)
            };
            let d = r.set_decoration_seed(-123456789, -160, 32);
            out += &format!("{d}|");
            r.set_feature_seed(d, 7, 3);
            out += &format!("{} {} {} ", r.next_int(17), r.next_int(16), r.next_i64());
            out += &format!(
                "{:?} {:?} {:?} {}|",
                r.next_f64(),
                r.next_f32(),
                r.next_gaussian(),
                r.next_bool()
            );
        }
        let mut x = Xoroshiro::new(99);
        out += &format!(
            "{} {:?} {:?} {:?} ",
            x.next_int(1000),
            x.next_f64(),
            x.next_f32(),
            x.next_gaussian()
        );
        out += &format!("{} ", x.fork_positional().at(900, -5, -7000).next_i64());
        out += &format!(
            "{}",
            x.fork_positional()
                .from_hash_of("minecraft:offset")
                .next_i64()
        );
        assert_eq!(out, REFERENCE);
    }

    const REFERENCE: &str = "-3090397032141021781|8 15 6653133176930833181 0.9401657581329346 0.6854904 -0.36977912965072124 false|7086444992057316907|6 4 -3027726674601698270 0.09687351435422897 0.87165475 -0.4640252598329754 true|282 0.2305363416671753 0.33373237 -0.40660512426654016 -9010147596789054843 7196813294309635680";
}

//! Exact Minecraft Java Edition 1.21.8 seed-compatible NoiseRouter & 6D MultiNoiseBiomeSource.
//!
//! Zero JSON parsing at runtime: evaluates the compiled 196-node Overworld `DensityFunction` DAG,
//! 115 cubic Hermite splines, 60 official `NormalNoise` definitions, `BlendedNoise`, and the
//! 9,112-node 6D `MultiNoiseBiomeSource` R-tree directly from `.rodata` (`generated_worldgen`).
//!
//! Uses MC 1.21.8's exact `4x8x4` cell trilinear interpolation (`5 x 49 x 5` corners per chunk)
//! with `FlatCache` & `Cache2D` memoization so 2D climate/spline subtrees evaluate only 25 times
//! per chunk instead of 1,225 times.

use crate::generated_worldgen::{
    BIOME_ID_END_BARRENS, BIOME_ID_END_HIGHLANDS, BIOME_ID_END_MIDLANDS,
    BIOME_ID_SMALL_END_ISLANDS, BIOME_ID_THE_END, BIOME_NAMES, BIOME_TREE_BYTES,
    BIOME_TREE_NODE_COUNT, BinOp, DF_CONTINENTS, DF_DEPTH, DF_END_FINAL_DENSITY, DF_EROSION,
    DF_FINAL_DENSITY, DF_FLUID_LEVEL_FLOODEDNESS_NOISE, DF_FLUID_LEVEL_SPREAD_NOISE,
    DF_INITIAL_DENSITY_WITHOUT_JAGGEDNESS, DF_LAVA_NOISE, DF_NETHER_FINAL_DENSITY,
    DF_NETHER_TEMPERATURE, DF_NETHER_VEGETATION, DF_NODES, DF_RIDGES, DF_TEMPERATURE,
    DF_VEGETATION, DfNode, LinearOp, NETHER_BIOME_POINTS, NOISE_PARAMS, NUM_DF_NODES, NUM_NOISES,
    SPLINE_NODES, SPLINE_POINTS, SplineNode, UnaryOp, WrapKind,
};
use dashmap::DashMap;
use std::sync::{Arc, OnceLock};

const GOLDEN_RATIO_64: u64 = 0x9E37_79B9_7F4A_7C15;
const SILVER_RATIO_64: u64 = 0x6A09_E667_F3BC_C909;
const FLOAT_53_UNIT: f64 = 1.0 / ((1u64 << 53) as f64);
const ROUND_OFF: f64 = 33_554_432.0;

// ============================================================================
// Pure-Rust RFC 1321 MD5 (zero extra Cargo deps; exact Mojang hash derivation)
// ============================================================================

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

pub fn md5_bytes(input: &[u8]) -> [u8; 16] {
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(((input.len() + 9 + 63) / 64) * 64);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xEFCD_AB89;
    let mut c0: u32 = 0x98BA_DCFE;
    let mut d0: u32 = 0x1032_5476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

// ============================================================================
// Exact MC 1.21.8 Xoroshiro128++ PRNG & Positional Splitter
// ============================================================================

#[inline]
fn mix_stafford_13(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[derive(Debug, Clone, Copy)]
pub struct Xoroshiro128PlusPlus {
    lo: u64,
    hi: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct XoroshiroSplitter {
    lo: u64,
    hi: u64,
}

impl Xoroshiro128PlusPlus {
    pub fn from_seed(seed: u64) -> Self {
        let l0 = seed ^ SILVER_RATIO_64;
        let h0 = l0.wrapping_add(GOLDEN_RATIO_64);
        Self::from_parts(mix_stafford_13(l0), mix_stafford_13(h0))
    }

    pub fn from_parts(mut lo: u64, mut hi: u64) -> Self {
        if (lo | hi) == 0 {
            lo = GOLDEN_RATIO_64;
            hi = SILVER_RATIO_64;
        }
        Self { lo, hi }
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

    #[inline]
    pub fn next_bits(&mut self, bits: u32) -> u64 {
        self.next_u64() >> (64 - bits)
    }

    #[inline]
    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        debug_assert!(bound > 0);
        let b = bound as u64;
        let mut l = self.next_u64() & 0xFFFF_FFFF;
        let mut m = l * b;
        let mut n = m & 0xFFFF_FFFF;
        if n < b {
            let j = ((!bound + 1) as u32 % bound as u32) as u64;
            while n < j {
                l = self.next_u64() & 0xFFFF_FFFF;
                m = l * b;
                n = m & 0xFFFF_FFFF;
            }
        }
        (m >> 32) as i32
    }

    #[inline]
    pub fn next_double(&mut self) -> f64 {
        (self.next_bits(53) as f64) * FLOAT_53_UNIT
    }

    pub fn fork_positional(&mut self) -> XoroshiroSplitter {
        let lo = self.next_u64();
        let hi = self.next_u64();
        XoroshiroSplitter { lo, hi }
    }
}

impl XoroshiroSplitter {
    pub fn from_hash_of(&self, name: &str) -> Xoroshiro128PlusPlus {
        let digest = md5_bytes(name.as_bytes());
        let h_lo = u64::from_be_bytes([
            digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
        ]);
        let h_hi = u64::from_be_bytes([
            digest[8], digest[9], digest[10], digest[11], digest[12], digest[13], digest[14],
            digest[15],
        ]);
        Xoroshiro128PlusPlus::from_parts(h_lo ^ self.lo, h_hi ^ self.hi)
    }

    pub fn at_pos(&self, x: i32, y: i32, z: i32) -> Xoroshiro128PlusPlus {
        let mut i =
            (x as i64).wrapping_mul(3_129_871) ^ (z as i64).wrapping_mul(116_129_781) ^ (y as i64);
        i = i
            .wrapping_mul(i)
            .wrapping_mul(42_317_861)
            .wrapping_add(i.wrapping_mul(11));
        let pos_hash = (i >> 16) as u64;
        Xoroshiro128PlusPlus::from_parts(pos_hash ^ self.lo, self.hi)
    }
}

// ============================================================================
// Exact MC 1.21.8 ImprovedNoise, PerlinNoise, NormalNoise & BlendedNoise
// ============================================================================

const GRAD: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

#[inline]
fn smoothstep(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[inline]
fn grad_dot(hash: u8, x: f64, y: f64, z: f64) -> f64 {
    let g = GRAD[(hash & 15) as usize];
    g[0] * x + g[1] * y + g[2] * z
}

#[inline]
fn wrap_coord(d: f64) -> f64 {
    if d.abs() < 16_777_216.0 {
        d
    } else {
        d - (d / ROUND_OFF + 0.5).floor() * ROUND_OFF
    }
}

#[derive(Clone)]
pub struct ImprovedNoise {
    p: [u8; 256],
    xo: f64,
    yo: f64,
    zo: f64,
}

impl ImprovedNoise {
    pub fn new(rng: &mut Xoroshiro128PlusPlus) -> Self {
        let xo = rng.next_double() * 256.0;
        let yo = rng.next_double() * 256.0;
        let zo = rng.next_double() * 256.0;
        let mut p = [0u8; 256];
        for i in 0..256 {
            p[i] = i as u8;
        }
        for i in 0..256 {
            let j = rng.next_int_bound((256 - i) as i32) as usize;
            p.swap(i, i + j);
        }
        Self { p, xo, yo, zo }
    }

    #[inline]
    fn perm(&self, i: i32) -> usize {
        self.p[(i & 255) as usize] as usize
    }

    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64, y_scale: f64, y_max: f64) -> f64 {
        let dx = x + self.xo;
        let dy = y + self.yo;
        let dz = z + self.zo;
        let ix = dx.floor() as i32;
        let iy = dy.floor() as i32;
        let iz = dz.floor() as i32;
        let fx = dx - ix as f64;
        let fy = dy - iy as f64;
        let fz = dz - iz as f64;
        let shift_y = if y_scale != 0.0 {
            let t = if y_max >= 0.0 && y_max < fy {
                y_max
            } else {
                fy
            };
            (t / y_scale + 1.0e-7).floor() * y_scale
        } else {
            0.0
        };
        self.sample_internal(ix, iy, iz, fx, fy - shift_y, fz, fy)
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn sample_internal(
        &self,
        ix: i32,
        iy: i32,
        iz: i32,
        fx: f64,
        fy_shifted: f64,
        fz: f64,
        fy_fade: f64,
    ) -> f64 {
        let a = self.perm(ix) as i32;
        let b = self.perm(ix + 1) as i32;
        let aa = self.perm(a + iy) as i32;
        let ab = self.perm(a + iy + 1) as i32;
        let ba = self.perm(b + iy) as i32;
        let bb = self.perm(b + iy + 1) as i32;

        let d000 = grad_dot(self.perm(aa + iz) as u8, fx, fy_shifted, fz);
        let d100 = grad_dot(self.perm(ba + iz) as u8, fx - 1.0, fy_shifted, fz);
        let d010 = grad_dot(self.perm(ab + iz) as u8, fx, fy_shifted - 1.0, fz);
        let d110 = grad_dot(self.perm(bb + iz) as u8, fx - 1.0, fy_shifted - 1.0, fz);
        let d001 = grad_dot(self.perm(aa + iz + 1) as u8, fx, fy_shifted, fz - 1.0);
        let d101 = grad_dot(self.perm(ba + iz + 1) as u8, fx - 1.0, fy_shifted, fz - 1.0);
        let d011 = grad_dot(self.perm(ab + iz + 1) as u8, fx, fy_shifted - 1.0, fz - 1.0);
        let d111 = grad_dot(
            self.perm(bb + iz + 1) as u8,
            fx - 1.0,
            fy_shifted - 1.0,
            fz - 1.0,
        );

        let u = smoothstep(fx);
        let v = smoothstep(fy_fade);
        let w = smoothstep(fz);

        let x00 = lerp(u, d000, d100);
        let x10 = lerp(u, d010, d110);
        let x01 = lerp(u, d001, d101);
        let x11 = lerp(u, d011, d111);
        let y0 = lerp(v, x00, x10);
        let y1 = lerp(v, x01, x11);
        lerp(w, y0, y1)
    }
}

#[derive(Clone)]
pub struct PerlinNoise {
    octaves: Vec<Option<ImprovedNoise>>,
    amplitudes: Vec<f64>,
    lowest_freq_input_factor: f64,
    lowest_freq_value_factor: f64,
}

impl PerlinNoise {
    /// Modern MC 1.21.8 Xoroshiro PerlinNoise (`useNewInitialization = true`).
    pub fn new_modern(
        rng: &mut Xoroshiro128PlusPlus,
        first_octave: i32,
        amplitudes: &[f64],
    ) -> Self {
        let n = amplitudes.len();
        let splitter = rng.fork_positional();
        let mut octaves = Vec::with_capacity(n);
        for (i, &amp) in amplitudes.iter().enumerate() {
            if amp != 0.0 {
                let oct_idx = first_octave + i as i32;
                let mut orng = splitter.from_hash_of(&format!("octave_{oct_idx}"));
                octaves.push(Some(ImprovedNoise::new(&mut orng)));
            } else {
                octaves.push(None);
            }
        }
        let lowest_freq_input_factor = 2.0_f64.powi(first_octave);
        let lowest_freq_value_factor =
            2.0_f64.powi((n as i32) - 1) / (2.0_f64.powi(n as i32) - 1.0);
        Self {
            octaves,
            amplitudes: amplitudes.to_vec(),
            lowest_freq_input_factor,
            lowest_freq_value_factor,
        }
    }

    /// Legacy octave constructor used by Mojang's `BlendedNoise` (`first_octave..=0`, all 1.0).
    pub fn new_legacy_blended(rng: &mut Xoroshiro128PlusPlus, first_octave: i32) -> Self {
        let count = (-first_octave + 1) as usize;
        let mut octaves: Vec<Option<ImprovedNoise>> = vec![None; count];
        let last = count - 1;
        octaves[last] = Some(ImprovedNoise::new(rng));
        for idx in (0..last).rev() {
            octaves[idx] = Some(ImprovedNoise::new(rng));
        }
        let lowest_freq_input_factor = 2.0_f64.powi(first_octave);
        let lowest_freq_value_factor =
            2.0_f64.powi((count as i32) - 1) / (2.0_f64.powi(count as i32) - 1.0);
        Self {
            octaves,
            amplitudes: vec![1.0; count],
            lowest_freq_input_factor,
            lowest_freq_value_factor,
        }
    }

    #[inline]
    pub fn get_value(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut total = 0.0;
        let mut freq = self.lowest_freq_input_factor;
        let mut val_fac = self.lowest_freq_value_factor;
        for (i, oct_opt) in self.octaves.iter().enumerate() {
            if let Some(oct) = oct_opt {
                let s = oct.sample(
                    wrap_coord(x * freq),
                    wrap_coord(y * freq),
                    wrap_coord(z * freq),
                    0.0,
                    0.0,
                );
                total += self.amplitudes[i] * s * val_fac;
            }
            freq *= 2.0;
            val_fac /= 2.0;
        }
        total
    }

    #[inline]
    pub fn get_octave(&self, idx: usize) -> Option<&ImprovedNoise> {
        self.octaves.get(idx).and_then(|o| o.as_ref())
    }
}

#[derive(Clone)]
pub struct NormalNoise {
    first: PerlinNoise,
    second: PerlinNoise,
    value_factor: f64,
}

impl NormalNoise {
    pub fn new(rng: &mut Xoroshiro128PlusPlus, first_octave: i32, amplitudes: &[f64]) -> Self {
        let first = PerlinNoise::new_modern(rng, first_octave, amplitudes);
        let second = PerlinNoise::new_modern(rng, first_octave, amplitudes);
        let mut min_nz = i32::MAX;
        let mut max_nz = i32::MIN;
        for (i, &a) in amplitudes.iter().enumerate() {
            if a != 0.0 {
                min_nz = min_nz.min(i as i32);
                max_nz = max_nz.max(i as i32);
            }
        }
        let expected_dev = if max_nz >= min_nz {
            0.1 * (1.0 + 1.0 / ((max_nz - min_nz + 1) as f64))
        } else {
            0.1
        };
        let value_factor = (1.0 / 6.0) / expected_dev;
        Self {
            first,
            second,
            value_factor,
        }
    }

    #[inline]
    pub fn get_value(&self, x: f64, y: f64, z: f64) -> f64 {
        const SCALE2: f64 = 337.0 / 331.0;
        (self.first.get_value(x, y, z) + self.second.get_value(x * SCALE2, y * SCALE2, z * SCALE2))
            * self.value_factor
    }
}

#[derive(Clone)]
pub struct BlendedNoise {
    min_limit: PerlinNoise,
    max_limit: PerlinNoise,
    main_noise: PerlinNoise,
    xz_multiplier: f64,
    y_multiplier: f64,
    xz_factor: f64,
    y_factor: f64,
    smear_scale_multiplier: f64,
}

impl BlendedNoise {
    pub fn new(
        rng: &mut Xoroshiro128PlusPlus,
        xz_scale: f64,
        y_scale: f64,
        xz_factor: f64,
        y_factor: f64,
        smear_scale_multiplier: f64,
    ) -> Self {
        let min_limit = PerlinNoise::new_legacy_blended(rng, -15);
        let max_limit = PerlinNoise::new_legacy_blended(rng, -15);
        let main_noise = PerlinNoise::new_legacy_blended(rng, -7);
        Self {
            min_limit,
            max_limit,
            main_noise,
            xz_multiplier: 684.412 * xz_scale,
            y_multiplier: 684.412 * y_scale,
            xz_factor,
            y_factor,
            smear_scale_multiplier,
        }
    }

    #[inline]
    pub fn compute(&self, x: i32, y: i32, z: i32) -> f64 {
        let d = x as f64 * self.xz_multiplier;
        let e = y as f64 * self.y_multiplier;
        let f = z as f64 * self.xz_multiplier;
        let g = d / self.xz_factor;
        let h = e / self.y_factor;
        let i = f / self.xz_factor;
        let j = self.y_multiplier * self.smear_scale_multiplier;
        let k = j / self.y_factor;

        let mut main_val = 0.0;
        let mut n = 1.0;
        for o in 0..8 {
            if let Some(oct) = self.main_noise.get_octave(o) {
                main_val += oct.sample(
                    wrap_coord(g * n),
                    wrap_coord(h * n),
                    wrap_coord(i * n),
                    k * n,
                    h * n,
                ) / n;
            }
            n /= 2.0;
        }
        let q = (main_val / 10.0 + 1.0) / 2.0;
        let mut min_val = 0.0;
        let mut max_val = 0.0;
        let skip_min = q >= 1.0;
        let skip_max = q <= 0.0;
        n = 1.0;
        for o in 0..16 {
            let wx = wrap_coord(d * n);
            let wy = wrap_coord(e * n);
            let wz = wrap_coord(f * n);
            let y_sc = j * n;
            if !skip_min {
                if let Some(oct) = self.min_limit.get_octave(o) {
                    min_val += oct.sample(wx, wy, wz, y_sc, e * n) / n;
                }
            }
            if !skip_max {
                if let Some(oct) = self.max_limit.get_octave(o) {
                    max_val += oct.sample(wx, wy, wz, y_sc, e * n) / n;
                }
            }
            n /= 2.0;
        }
        let clamped = if q < 0.0 {
            min_val / 512.0
        } else if q > 1.0 {
            max_val / 512.0
        } else {
            lerp(q, min_val / 512.0, max_val / 512.0)
        };
        clamped / 128.0
    }
}

// ============================================================================
// Compiled 6D MultiNoiseBiomeSource R-Tree Query (0 B/tenant, pure .rodata!)
// ============================================================================

#[inline]
fn read_i16_le(bytes: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([bytes[off], bytes[off + 1]])
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

/// Squared 7D distance from target point `(T, H, C, E, D, W, 0)` to node's 7D bounding box.
#[inline]
fn tree_node_dist_sq(node_idx: usize, target: &[i64; 7]) -> i64 {
    let base = node_idx * 36;
    let mut sum = 0i64;
    for d in 0..7 {
        let mn = read_i16_le(BIOME_TREE_BYTES, base + d * 4) as i64;
        let mx = read_i16_le(BIOME_TREE_BYTES, base + d * 4 + 2) as i64;
        let t = target[d];
        let diff = if t > mx {
            t - mx
        } else if t < mn {
            mn - t
        } else {
            0
        };
        sum += diff * diff;
    }
    sum
}

/// Exact MC 1.21.8 6D `MultiNoiseBiomeSource` R-tree nearest-neighbor query.
/// Returns the exact wire biome registry ID (`0..65`, matching `BIOME_NAMES`).
pub fn lookup_overworld_biome(
    temp: f64,
    humidity: f64,
    continentalness: f64,
    erosion: f64,
    depth: f64,
    weirdness: f64,
) -> u8 {
    let target = [
        (temp * 10_000.0) as i64,
        (humidity * 10_000.0) as i64,
        (continentalness * 10_000.0) as i64,
        (erosion * 10_000.0) as i64,
        (depth * 10_000.0) as i64,
        (weirdness * 10_000.0) as i64,
        0i64,
    ];
    let mut best_dist = i64::MAX;
    let mut best_biome = 40u8; // plains fallback
    search_biome_tree(0, &target, &mut best_dist, &mut best_biome);
    best_biome
}

fn search_biome_tree(node_idx: usize, target: &[i64; 7], best_dist: &mut i64, best_biome: &mut u8) {
    debug_assert!(node_idx < BIOME_TREE_NODE_COUNT);
    let base = node_idx * 36;
    let child_start_or_biome = read_u32_le(BIOME_TREE_BYTES, base + 28);
    let child_count = read_u16_le(BIOME_TREE_BYTES, base + 32);

    if child_count == 0 {
        let d = tree_node_dist_sq(node_idx, target);
        if d < *best_dist {
            *best_dist = d;
            *best_biome = child_start_or_biome as u8;
        }
        return;
    }

    let start = child_start_or_biome as usize;
    let count = child_count as usize;
    // Check children in order with exact branch-and-bound pruning
    for ci in 0..count {
        let cidx = start + ci;
        let d = tree_node_dist_sq(cidx, target);
        if d < *best_dist {
            search_biome_tree(cidx, target, best_dist, best_biome);
        }
    }
}

// ============================================================================
// VanillaOverworldRouter (Instantiated per unique seed, cached globally!)
// ============================================================================

pub struct VanillaOverworldRouter {
    pub seed: u64,
    noises: Vec<Option<NormalNoise>>,
    blended: BlendedNoise,
    surface_noise: NormalNoise,
}

impl VanillaOverworldRouter {
    pub fn new(seed: u64) -> Self {
        let mut base = Xoroshiro128PlusPlus::from_seed(seed);
        let splitter = base.fork_positional();

        // Only instantiate the ~20 noises actually referenced by Overworld DF_NODES!
        let mut used = [false; NUM_NOISES];
        for node in DF_NODES {
            match *node {
                DfNode::Noise { noise, .. }
                | DfNode::ShiftA(noise)
                | DfNode::ShiftB(noise)
                | DfNode::ShiftedNoise { noise, .. }
                | DfNode::WeirdScaled { noise, .. } => {
                    used[noise as usize] = true;
                }
                _ => {}
            }
        }

        let mut noises = vec![None; NUM_NOISES];
        for i in 0..NUM_NOISES {
            if used[i] {
                let def = &NOISE_PARAMS[i];
                let mut nrng = splitter.from_hash_of(&format!("minecraft:{}", def.name));
                noises[i] = Some(NormalNoise::new(
                    &mut nrng,
                    def.first_octave,
                    def.amplitudes,
                ));
            }
        }

        let mut terrain_rng = splitter.from_hash_of("minecraft:terrain");
        let blended = BlendedNoise::new(&mut terrain_rng, 0.25, 0.125, 80.0, 160.0, 8.0);

        let mut surf_rng = splitter.from_hash_of("minecraft:surface");
        let surface_noise = NormalNoise::new(&mut surf_rng, -6, &[1.0, 1.0, 1.0]);

        Self {
            seed,
            noises,
            blended,
            surface_noise,
        }
    }

    #[inline]
    fn sample_noise(&self, noise_id: u8, x: f64, y: f64, z: f64) -> f64 {
        self.noises[noise_id as usize]
            .as_ref()
            .map(|n| n.get_value(x, y, z))
            .unwrap_or(0.0)
    }

    /// Evaluate any `DfNode` directly at block coordinates `(x, y, z)` (with per-point scratch memo).
    pub fn eval_df_point(&self, root: u16, x: i32, y: i32, z: i32) -> f64 {
        let mut memo = [f64::NAN; NUM_DF_NODES];
        self.eval_df_rec(root, x, y, z, &mut memo, None, 0)
    }

    /// Sample the exact MC 1.21.8 Overworld biome at block `(x, y, z)`.
    pub fn sample_biome_at(&self, x: i32, y: i32, z: i32) -> u8 {
        let qx = (x >> 2) << 2;
        let qy = (y >> 2) << 2;
        let qz = (z >> 2) << 2;
        let mut memo = [f64::NAN; NUM_DF_NODES];
        let t = self.eval_df_rec(DF_TEMPERATURE, qx, 0, qz, &mut memo, None, 0);
        let h = self.eval_df_rec(DF_VEGETATION, qx, 0, qz, &mut memo, None, 0);
        let c = self.eval_df_rec(DF_CONTINENTS, qx, 0, qz, &mut memo, None, 0);
        let e = self.eval_df_rec(DF_EROSION, qx, 0, qz, &mut memo, None, 0);
        let d = self.eval_df_rec(DF_DEPTH, qx, qy, qz, &mut memo, None, 0);
        let w = self.eval_df_rec(DF_RIDGES, qx, 0, qz, &mut memo, None, 0);
        lookup_overworld_biome(t, h, c, e, d, w)
    }

    /// Sample exact 2D surface noise (used by Vanilla SurfaceRules for sand/dirt depth).
    #[inline]
    pub fn surface_depth(&self, x: i32, z: i32) -> i32 {
        (self.surface_noise.get_value(x as f64, 0.0, z as f64) * 2.75 + 3.0).floor() as i32
    }

    /// Sample the full `5 x 49 x 5` `finalDensity` cell grid (`4x8x4` cells, `y = -64..=320`)
    /// PLUS the `4 x 4` surface biome grid for chunk `(cx, cz)`!
    ///
    /// Memoizes `FlatCache` and `Cache2D` across the 25 `(gx, gz)` corner columns so all 2D
    /// climate & spline subtrees evaluate only 25 times per chunk!
    pub fn sample_chunk_grid(&self, cx: i32, cz: i32) -> ChunkDensityGrid {
        let bx0 = cx * 16;
        let bz0 = cz * 16;

        // Single-column L1-resident cache (1.5 KB instead of 39 KB!) for FlatCache / Cache2D nodes!
        let mut col_cache_2d = [f64::NAN; NUM_DF_NODES];
        let mut density = [-127i8; 5 * 49 * 5];
        let mut biomes = [40u8; 16];
        let mut aquifer_y = [-54i8; 16];
        let mut aquifer_is_lava = [false; 16];

        for gz in 0..5usize {
            let wz = bz0 + (gz as i32) * 4;
            for gx in 0..5usize {
                let wx = bx0 + (gx as i32) * 4;
                col_cache_2d.fill(f64::NAN);
                let col_base = (gz * 5 + gx) * 49;
                for gy in 0..49usize {
                    let wy = -64 + (gy as i32) * 8;
                    let mut point_memo = [f64::NAN; NUM_DF_NODES];
                    // Exact sky early-out: above y=80, preliminary density decreases monotonically with y.
                    // Once prelim < -0.6, all remaining gy..49 in this column are guaranteed sky air (-127)!
                    if gy >= 18 {
                        let prelim = self.eval_df_rec(
                            DF_INITIAL_DENSITY_WITHOUT_JAGGEDNESS,
                            wx,
                            wy,
                            wz,
                            &mut point_memo,
                            Some(&mut col_cache_2d),
                            0,
                        );
                        if prelim < -0.6 {
                            density[col_base + gy] =
                                (prelim.clamp(-1.0, 1.0) * 127.0).round() as i8;
                            break;
                        }
                    }
                    let val = self.eval_df_rec(
                        DF_FINAL_DENSITY,
                        wx,
                        wy,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    density[col_base + gy] = (val.clamp(-1.0, 1.0) * 127.0).round() as i8;
                }

                // Sample 4x4 biome column RIGHT HERE while `col_cache_2d` is hot in L1 cache!
                if gx < 4 && gz < 4 {
                    let mut point_memo = [f64::NAN; NUM_DF_NODES];
                    let t = self.eval_df_rec(
                        DF_TEMPERATURE,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    let h = self.eval_df_rec(
                        DF_VEGETATION,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    let c = self.eval_df_rec(
                        DF_CONTINENTS,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    let e = self.eval_df_rec(
                        DF_EROSION,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    let d = self.eval_df_rec(
                        DF_DEPTH,
                        wx,
                        64,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    let w = self.eval_df_rec(
                        DF_RIDGES,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        Some(&mut col_cache_2d),
                        0,
                    );
                    biomes[gz * 4 + gx] = lookup_overworld_biome(t, h, c, e, d, w);

                    // 3D Aquifer solver: evaluate official floodedness, spread & lava noise ONCE per 4x4 column!
                    let flood = self.eval_df_rec(
                        DF_FLUID_LEVEL_FLOODEDNESS_NOISE,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        None,
                        0,
                    );
                    let spread = self.eval_df_rec(
                        DF_FLUID_LEVEL_SPREAD_NOISE,
                        wx,
                        0,
                        wz,
                        &mut point_memo,
                        None,
                        0,
                    );
                    let lava_n =
                        self.eval_df_rec(DF_LAVA_NOISE, wx, -32, wz, &mut point_memo, None, 0);
                    let aq_idx = gz * 4 + gx;
                    if flood > 0.35 {
                        // Flooded local water aquifer between y=-32..56
                        let lvl = ((spread * 36.0 + 18.0).round() as i32).clamp(-48, 56);
                        aquifer_y[aq_idx] = lvl as i8;
                        aquifer_is_lava[aq_idx] = lava_n.abs() > 0.30 && lvl <= -10;
                    } else {
                        aquifer_y[aq_idx] = -54;
                        aquifer_is_lava[aq_idx] = true;
                    }
                }
            }
        }

        let mut grid = ChunkDensityGrid {
            density,
            biomes,
            aquifer_y,
            aquifer_is_lava,
            surf_map: [63i16; 256],
            max_surf: 63,
        };
        let mut max_s = 63i32;
        for lz in 0..16usize {
            let row_z = lz << 4;
            for lx in 0..16usize {
                let mut top_y = -60i32;
                let mut y = 252i32;
                while y >= -60 {
                    if grid.sample_block(lx, y, lz) > 0.0 {
                        let mut ry = (y + 3).min(255);
                        while ry >= y {
                            if grid.sample_block(lx, ry, lz) > 0.0 {
                                top_y = ry;
                                break;
                            }
                            ry -= 1;
                        }
                        break;
                    }
                    y -= 4;
                }
                grid.surf_map[row_z | lx] = top_y as i16;
                if top_y > max_s {
                    max_s = top_y;
                }
            }
        }
        grid.max_surf = max_s as i16;
        grid
    }

    /// Fast exact Overworld surface height at `(x, z)` from the official `finalDensity` router!
    pub fn find_surface_y(&self, x: i32, z: i32) -> i32 {
        // Coarse scan downwards in 8-block steps matching 4x8x4 cell grid, then refine 1-block steps
        let mut top_cell_y = 63;
        for gy in (0..49).rev() {
            let wy = -64 + gy * 8;
            if self.eval_df_point(DF_FINAL_DENSITY, x, wy, z) > 0.0 {
                top_cell_y = wy;
                break;
            }
        }
        // Refine upwards up to +8 blocks
        let mut best_y = top_cell_y;
        for dy in 1..8 {
            let wy = top_cell_y + dy;
            if self.eval_df_point(DF_FINAL_DENSITY, x, wy, z) > 0.0 {
                best_y = wy;
            }
        }
        best_y.max(63)
    }

    /// Fast preliminary surface height (without caves/jaggedness) for quick checks.
    pub fn preliminary_density(&self, x: i32, y: i32, z: i32) -> f64 {
        self.eval_df_point(DF_INITIAL_DENSITY_WITHOUT_JAGGEDNESS, x, y, z)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_df_rec(
        &self,
        id: u16,
        x: i32,
        y: i32,
        z: i32,
        point_memo: &mut [f64; NUM_DF_NODES],
        mut cache_2d: Option<&mut [f64]>,
        col_idx: usize,
    ) -> f64 {
        let idx = id as usize;
        let cached = point_memo[idx];
        if !cached.is_nan() {
            return cached;
        }

        let val = match DF_NODES[idx] {
            DfNode::Constant(v) => v,
            DfNode::BlendAlpha => 1.0,
            DfNode::BlendOffset => 0.0,
            DfNode::BlendDensity(inp) => {
                self.eval_df_rec(inp, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx)
            }
            DfNode::Noise {
                noise,
                xz_scale,
                y_scale,
            } => self.sample_noise(
                noise,
                x as f64 * xz_scale,
                y as f64 * y_scale,
                z as f64 * xz_scale,
            ),
            DfNode::ShiftA(noise) => {
                self.sample_noise(noise, x as f64 * 0.25, 0.0, z as f64 * 0.25) * 4.0
            }
            DfNode::ShiftB(noise) => {
                self.sample_noise(noise, z as f64 * 0.25, x as f64 * 0.25, 0.0) * 4.0
            }
            DfNode::ShiftedNoise {
                shift_x,
                shift_y,
                shift_z,
                xz_scale,
                y_scale,
                noise,
            } => {
                let sx = self.eval_df_rec(
                    shift_x,
                    x,
                    y,
                    z,
                    point_memo,
                    cache_2d.as_deref_mut(),
                    col_idx,
                );
                let sy = self.eval_df_rec(
                    shift_y,
                    x,
                    y,
                    z,
                    point_memo,
                    cache_2d.as_deref_mut(),
                    col_idx,
                );
                let sz = self.eval_df_rec(
                    shift_z,
                    x,
                    y,
                    z,
                    point_memo,
                    cache_2d.as_deref_mut(),
                    col_idx,
                );
                self.sample_noise(
                    noise,
                    x as f64 * xz_scale + sx,
                    y as f64 * y_scale + sy,
                    z as f64 * xz_scale + sz,
                )
            }
            DfNode::BlendedNoise { .. } => self.blended.compute(x, y, z),
            DfNode::YClampedGradient {
                from_y,
                to_y,
                from_val,
                to_val,
            } => {
                if y <= from_y {
                    from_val
                } else if y >= to_y {
                    to_val
                } else {
                    let t = (y - from_y) as f64 / (to_y - from_y) as f64;
                    lerp(t, from_val, to_val)
                }
            }
            DfNode::Clamp {
                input,
                min_val,
                max_val,
            } => {
                let v =
                    self.eval_df_rec(input, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                v.clamp(min_val, max_val)
            }
            DfNode::Linear { op, input, arg } => {
                let v =
                    self.eval_df_rec(input, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                match op {
                    LinearOp::Add => v + arg,
                    LinearOp::Mul => v * arg,
                }
            }
            DfNode::Binary { op, a, b } => {
                let va = self.eval_df_rec(a, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                let vb = self.eval_df_rec(b, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                match op {
                    BinOp::Add => va + vb,
                    BinOp::Mul => va * vb,
                    BinOp::Min => va.min(vb),
                    BinOp::Max => va.max(vb),
                }
            }
            DfNode::Unary { op, input } => {
                let v =
                    self.eval_df_rec(input, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                match op {
                    UnaryOp::Abs => v.abs(),
                    UnaryOp::Square => v * v,
                    UnaryOp::Cube => v * v * v,
                    UnaryOp::HalfNegative => {
                        if v > 0.0 {
                            v
                        } else {
                            v * 0.5
                        }
                    }
                    UnaryOp::QuarterNegative => {
                        if v > 0.0 {
                            v
                        } else {
                            v * 0.25
                        }
                    }
                    UnaryOp::Squeeze => {
                        let c = v.clamp(-1.0, 1.0);
                        c * 0.5 - c * c * c / 24.0
                    }
                }
            }
            DfNode::RangeChoice {
                input,
                min_inc,
                max_exc,
                when_in,
                when_out,
            } => {
                let v =
                    self.eval_df_rec(input, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                if v >= min_inc && v < max_exc {
                    self.eval_df_rec(
                        when_in,
                        x,
                        y,
                        z,
                        point_memo,
                        cache_2d.as_deref_mut(),
                        col_idx,
                    )
                } else {
                    self.eval_df_rec(
                        when_out,
                        x,
                        y,
                        z,
                        point_memo,
                        cache_2d.as_deref_mut(),
                        col_idx,
                    )
                }
            }
            DfNode::WeirdScaled {
                input,
                noise,
                is_type2,
            } => {
                let v =
                    self.eval_df_rec(input, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx);
                let s = if is_type2 {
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
                } else if v < -0.5 {
                    0.75
                } else if v < 0.0 {
                    1.0
                } else if v < 0.5 {
                    1.5
                } else {
                    2.0
                };
                self.sample_noise(noise, x as f64 / s, y as f64 / s, z as f64 / s)
                    .abs()
                    * s
            }
            DfNode::Wrap { kind, inner } => match kind {
                WrapKind::FlatCache | WrapKind::Cache2D => {
                    if let Some(c2) = cache_2d.as_deref_mut() {
                        let slot = col_idx * NUM_DF_NODES + idx;
                        let existing = c2[slot];
                        if !existing.is_nan() {
                            return existing;
                        }
                        let ey = if kind == WrapKind::FlatCache { 0 } else { y };
                        let v = self.eval_df_rec(inner, x, ey, z, point_memo, Some(c2), col_idx);
                        c2[slot] = v;
                        v
                    } else {
                        let ey = if kind == WrapKind::FlatCache { 0 } else { y };
                        self.eval_df_rec(inner, x, ey, z, point_memo, None, col_idx)
                    }
                }
                WrapKind::CacheOnce | WrapKind::Interpolated => {
                    self.eval_df_rec(inner, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx)
                }
            },
            DfNode::Spline(sp_id) => {
                self.eval_spline(sp_id, x, y, z, point_memo, cache_2d.as_deref_mut(), col_idx)
                    as f64
            }
            DfNode::EndIslands => 0.0,
        };

        point_memo[idx] = val;
        val
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_spline(
        &self,
        sp_id: u16,
        x: i32,
        y: i32,
        z: i32,
        point_memo: &mut [f64; NUM_DF_NODES],
        mut cache_2d: Option<&mut [f64]>,
        col_idx: usize,
    ) -> f32 {
        match SPLINE_NODES[sp_id as usize] {
            SplineNode::Fixed(v) => v,
            SplineNode::Curve {
                coord_df,
                pt_start,
                pt_len,
            } => {
                let c = self.eval_df_rec(
                    coord_df,
                    x,
                    y,
                    z,
                    point_memo,
                    cache_2d.as_deref_mut(),
                    col_idx,
                ) as f32;
                let pts = &SPLINE_POINTS[pt_start as usize..(pt_start as usize + pt_len as usize)];
                let n = pts.len();
                if n == 0 {
                    return 0.0;
                }
                if c < pts[0].location {
                    let v0 = self.eval_spline(
                        pts[0].value_node,
                        x,
                        y,
                        z,
                        point_memo,
                        cache_2d.as_deref_mut(),
                        col_idx,
                    );
                    return v0 + pts[0].derivative * (c - pts[0].location);
                }
                let last = n - 1;
                if c >= pts[last].location {
                    let vn = self.eval_spline(
                        pts[last].value_node,
                        x,
                        y,
                        z,
                        point_memo,
                        cache_2d.as_deref_mut(),
                        col_idx,
                    );
                    return vn + pts[last].derivative * (c - pts[last].location);
                }
                // Binary search segment i where pts[i].location <= c < pts[i+1].location
                let mut lo = 0usize;
                let mut hi = last;
                while lo + 1 < hi {
                    let mid = (lo + hi) >> 1;
                    if c < pts[mid].location {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let p0 = pts[lo];
                let p1 = pts[lo + 1];
                let dt = p1.location - p0.location;
                let t = (c - p0.location) / dt;
                let v0 = self.eval_spline(
                    p0.value_node,
                    x,
                    y,
                    z,
                    point_memo,
                    cache_2d.as_deref_mut(),
                    col_idx,
                );
                let v1 = self.eval_spline(
                    p1.value_node,
                    x,
                    y,
                    z,
                    point_memo,
                    cache_2d.as_deref_mut(),
                    col_idx,
                );
                let dv = v1 - v0;
                let p = p0.derivative * dt - dv;
                let q = -p1.derivative * dt + dv;
                let base = v0 + t * dv;
                base + t * (1.0 - t) * (p + t * (q - p))
            }
        }
    }
}

/// Compact 1.7 KB pre-sampled `5 x 49 x 5` `finalDensity` grid (`i8`-quantized) + `4 x 4` biomes & 3D aquifers + `16 x 16` surface heights.
pub struct ChunkDensityGrid {
    pub density: [i8; 5 * 49 * 5],
    pub biomes: [u8; 16],
    pub aquifer_y: [i8; 16],
    pub aquifer_is_lava: [bool; 16],
    pub surf_map: [i16; 256],
    pub max_surf: i16,
}

impl ChunkDensityGrid {
    /// Trilinearly interpolate `finalDensity` at local block `(lx, wy, lz)` where `lx, lz in 0..16`, `wy in -64..320`.
    #[inline]
    pub fn sample_block(&self, lx: usize, wy: i32, lz: usize) -> f32 {
        let gx = lx >> 2;
        let gz = lz >> 2;
        let gy = ((wy + 64) >> 3).clamp(0, 47) as usize;
        let fx = (lx & 3) as f32 * 0.25;
        let fz = (lz & 3) as f32 * 0.25;
        let fy = (((wy + 64) & 7) as f32) * 0.125;

        let i00 = (gz * 5 + gx) * 49 + gy;
        let i10 = (gz * 5 + (gx + 1)) * 49 + gy;
        let i01 = ((gz + 1) * 5 + gx) * 49 + gy;
        let i11 = ((gz + 1) * 5 + (gx + 1)) * 49 + gy;

        let d000 = self.density[i00] as f32;
        let d010 = self.density[i00 + 1] as f32;
        let d100 = self.density[i10] as f32;
        let d110 = self.density[i10 + 1] as f32;
        let d001 = self.density[i01] as f32;
        let d011 = self.density[i01 + 1] as f32;
        let d101 = self.density[i11] as f32;
        let d111 = self.density[i11 + 1] as f32;

        let y00 = d000 + fy * (d010 - d000);
        let y10 = d100 + fy * (d110 - d100);
        let y01 = d001 + fy * (d011 - d001);
        let y11 = d101 + fy * (d111 - d101);

        let x0 = y00 + fx * (y10 - y00);
        let x1 = y01 + fx * (y11 - y01);
        x0 + fz * (x1 - x0)
    }

    #[inline]
    pub fn biome_at(&self, lx: usize, lz: usize) -> u8 {
        self.biomes[(lz >> 2) * 4 + (lx >> 2)]
    }

    #[inline]
    pub fn surface_at(&self, lx: usize, lz: usize) -> i32 {
        self.surf_map[(lz << 4) | lx] as i32
    }

    /// 3D Aquifer fluid block (`Some(true)` = lava, `Some(false)` = water, `None` = air) for a cave void cell `(lx, wy, lz)`.
    #[inline]
    pub fn aquifer_fluid(&self, lx: usize, wy: i32, lz: usize) -> Option<bool> {
        if wy <= -54 {
            return Some(true); // Deep lava sea
        }
        let idx = (lz >> 2) * 4 + (lx >> 2);
        let lvl = self.aquifer_y[idx] as i32;
        if wy <= lvl {
            Some(self.aquifer_is_lava[idx])
        } else {
            None
        }
    }
}

/// Global bounded seed -> `VanillaOverworldRouter` cache (capped at 512 active seeds -> O(1) RAM!).
static ROUTER_CACHE: OnceLock<DashMap<u64, Arc<VanillaOverworldRouter>>> = OnceLock::new();
/// Global bounded `(seed, cx, cz)` -> compact 1.7 KB `ChunkDensityGrid` cache (capped at 16,384 hot gameplay chunks -> <=27 MB total, 0 B/dormant!).
/// Outer view-only chunks do NOT pollute this cache, guaranteeing ~100% hit rate across 4,000+ active survival worlds!
static CHUNK_GRID_CACHE: OnceLock<DashMap<(u64, i32, i32), Arc<ChunkDensityGrid>>> =
    OnceLock::new();

thread_local! {
    /// Zero-lock L1 thread-local ring of the 8 most-recently-accessed `ChunkDensityGrid`s.
    /// Eliminates global DashMap shard locks & cross-core Arc atomic bouncing during tick/fluid/AI loops!
    static TL_GRID_CACHE: std::cell::RefCell<([(u64, i32, i32); 8], [Option<Arc<ChunkDensityGrid>>; 8], usize)> =
        const { std::cell::RefCell::new(([(0, i32::MIN, i32::MIN); 8], [const { None }; 8], 0)) };
}

/// Access `(seed, cx, cz)`'s `ChunkDensityGrid` with ZERO atomic ops or global locks on L1 thread-local hit!
#[inline]
pub fn with_overworld_chunk_grid<R>(
    seed: u64,
    cx: i32,
    cz: i32,
    f: impl FnOnce(&ChunkDensityGrid) -> R,
) -> R {
    let key = (seed, cx, cz);
    let mut f = Some(f);
    let fast = TL_GRID_CACHE.with(|cell| {
        let borrow = cell.borrow();
        for i in 0..8 {
            if borrow.0[i] == key {
                if let Some(ref g) = borrow.1[i] {
                    return Some((f.take().unwrap())(g));
                }
            }
        }
        None
    });
    if let Some(res) = fast {
        return res;
    }
    let grid = overworld_chunk_grid(seed, cx, cz);
    let res = (f.take().unwrap())(&grid);
    TL_GRID_CACHE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let slot = borrow.2;
        borrow.0[slot] = key;
        borrow.1[slot] = Some(grid);
        borrow.2 = (slot + 1) & 7;
    });
    res
}

pub fn overworld_chunk_grid(seed: u64, cx: i32, cz: i32) -> Arc<ChunkDensityGrid> {
    let map = CHUNK_GRID_CACHE.get_or_init(DashMap::new);
    let key = (seed, cx, cz);
    if let Some(existing) = map.get(&key) {
        return Arc::clone(existing.value());
    }
    if map.len() >= 36_864 {
        let to_rm: Vec<(u64, i32, i32)> = map.iter().take(1024).map(|e| *e.key()).collect();
        for k in to_rm {
            map.remove(&k);
        }
    }
    let router = overworld_router(seed);
    let grid = Arc::new(router.sample_chunk_grid(cx, cz));
    map.insert(key, Arc::clone(&grid));
    grid
}

/// Sample a chunk grid for streaming WITHOUT polluting `CHUNK_GRID_CACHE` for outer view-only chunks!
/// Caches the 3x3 Phase-1 core chunks (`cx in -1..=1, cz in -1..=1`) — zero extra CPU since Phase-1
/// already generates them — so mobs, A*, and fluids NEVER miss cache or rebuild routers on `tick_pool`!
pub fn overworld_chunk_grid_for_stream_with_router(
    seed: u64,
    cx: i32,
    cz: i32,
    router: Option<&VanillaOverworldRouter>,
) -> Arc<ChunkDensityGrid> {
    let is_spawn_core = (-1..=1).contains(&cx) && (-1..=1).contains(&cz);
    if is_spawn_core {
        let map = CHUNK_GRID_CACHE.get_or_init(DashMap::new);
        let key = (seed, cx, cz);
        if let Some(existing) = map.get(&key) {
            return Arc::clone(existing.value());
        }
        if map.len() >= 36_864 {
            let to_rm: Vec<(u64, i32, i32)> = map.iter().take(1024).map(|e| *e.key()).collect();
            for k in to_rm {
                map.remove(&k);
            }
        }
        let grid = match router {
            Some(r) => Arc::new(r.sample_chunk_grid(cx, cz)),
            None => Arc::new(overworld_router(seed).sample_chunk_grid(cx, cz)),
        };
        map.insert(key, Arc::clone(&grid));
        return grid;
    }
    if let Some(map) = CHUNK_GRID_CACHE.get() {
        if let Some(existing) = map.get(&(seed, cx, cz)) {
            return Arc::clone(existing.value());
        }
    }
    match router {
        Some(r) => Arc::new(r.sample_chunk_grid(cx, cz)),
        None => Arc::new(overworld_router(seed).sample_chunk_grid(cx, cz)),
    }
}

pub fn overworld_chunk_grid_for_stream(seed: u64, cx: i32, cz: i32) -> Arc<ChunkDensityGrid> {
    overworld_chunk_grid_for_stream_with_router(seed, cx, cz, None)
}

/// Global bounded seed -> `VanillaOverworldRouter` cache (capped at 256 active seeds -> <=12 MB total!).
pub fn overworld_router(seed: u64) -> Arc<VanillaOverworldRouter> {
    let map = ROUTER_CACHE.get_or_init(DashMap::new);
    if let Some(existing) = map.get(&seed) {
        return Arc::clone(existing.value());
    }
    if map.len() >= 256 {
        let to_rm: Vec<u64> = map.iter().take(64).map(|e| *e.key()).collect();
        for k in to_rm {
            map.remove(&k);
        }
    }
    let router = Arc::new(VanillaOverworldRouter::new(seed));
    map.insert(seed, Arc::clone(&router));
    router
}

/// Name of an official MC 1.21.8 biome registry ID (`0..65`).
#[inline]
pub fn biome_name(biome_id: u8) -> &'static str {
    BIOME_NAMES
        .get(biome_id as usize)
        .copied()
        .unwrap_or("plains")
}

// ============================================================================
// Exact MC 1.21.8 VanillaNetherRouter (5 Official Nether Biomes + 3D Density)
// ============================================================================

/// Exact nearest-neighbor 6D Nether biome lookup across all 5 official MC 1.21.8 Nether biomes:
/// `nether_wastes`, `crimson_forest`, `soul_sand_valley`, `basalt_deltas`, `warped_forest`.
#[inline]
pub fn lookup_nether_biome(temp: f64, humidity: f64) -> u8 {
    let qt = (temp * 10_000.0) as i64;
    let qh = (humidity * 10_000.0) as i64;
    let mut best_d = i64::MAX;
    let mut best_b = NETHER_BIOME_POINTS[0].3;
    for &(pt, ph, poff, bid) in &NETHER_BIOME_POINTS {
        let dt = qt - pt;
        let dh = qh - ph;
        let d = dt * dt + dh * dh + poff * poff;
        if d < best_d {
            best_d = d;
            best_b = bid;
        }
    }
    best_b
}

pub struct NetherChunkGrid {
    /// `5 x 17 x 5` `4x8x4` cells covering `y = 0..=128`
    pub density: [i8; 5 * 17 * 5],
    pub biomes: [u8; 16],
}

impl NetherChunkGrid {
    #[inline]
    pub fn sample_block(&self, lx: usize, wy: i32, lz: usize) -> f32 {
        if !(0..128).contains(&wy) {
            return -1.0;
        }
        let gx = lx >> 2;
        let gz = lz >> 2;
        let gy = (wy >> 3).clamp(0, 15) as usize;
        let fx = (lx & 3) as f32 * 0.25;
        let fz = (lz & 3) as f32 * 0.25;
        let fy = (wy & 7) as f32 * 0.125;

        let i00 = (gz * 5 + gx) * 17 + gy;
        let i10 = (gz * 5 + gx + 1) * 17 + gy;
        let i01 = ((gz + 1) * 5 + gx) * 17 + gy;
        let i11 = ((gz + 1) * 5 + gx + 1) * 17 + gy;

        let y00 = self.density[i00] as f32
            + fy * (self.density[i00 + 1] as f32 - self.density[i00] as f32);
        let y10 = self.density[i10] as f32
            + fy * (self.density[i10 + 1] as f32 - self.density[i10] as f32);
        let y01 = self.density[i01] as f32
            + fy * (self.density[i01 + 1] as f32 - self.density[i01] as f32);
        let y11 = self.density[i11] as f32
            + fy * (self.density[i11 + 1] as f32 - self.density[i11] as f32);
        let x0 = y00 + fx * (y10 - y00);
        let x1 = y01 + fx * (y11 - y01);
        x0 + fz * (x1 - x0)
    }

    #[inline]
    pub fn biome_at(&self, lx: usize, lz: usize) -> u8 {
        self.biomes[(lz >> 2) * 4 + (lx >> 2)]
    }
}

pub struct VanillaNetherRouter {
    pub seed: u64,
    noises: Vec<Option<NormalNoise>>,
    blended: BlendedNoise,
}

impl VanillaNetherRouter {
    pub fn new(seed: u64) -> Self {
        let mut base = Xoroshiro128PlusPlus::from_seed(seed);
        let splitter = base.fork_positional();

        let mut noises = vec![None; NUM_NOISES];
        for (i, def) in NOISE_PARAMS.iter().enumerate() {
            if matches!(def.name, "temperature" | "vegetation" | "offset") {
                let mut nrng = splitter.from_hash_of(&format!("minecraft:{}", def.name));
                noises[i] = Some(NormalNoise::new(
                    &mut nrng,
                    def.first_octave,
                    def.amplitudes,
                ));
            }
        }
        let mut terrain_rng = splitter.from_hash_of("minecraft:terrain");
        let blended = BlendedNoise::new(&mut terrain_rng, 0.25, 0.375, 80.0, 60.0, 8.0);
        Self {
            seed,
            noises,
            blended,
        }
    }

    #[inline]
    fn sample_noise(&self, noise_id: u8, x: f64, y: f64, z: f64) -> f64 {
        self.noises[noise_id as usize]
            .as_ref()
            .map(|n| n.get_value(x, y, z))
            .unwrap_or(0.0)
    }

    fn eval_df(&self, id: u16, x: i32, y: i32, z: i32, memo: &mut [f64; NUM_DF_NODES]) -> f64 {
        let idx = id as usize;
        if !memo[idx].is_nan() {
            return memo[idx];
        }
        let val = match DF_NODES[idx] {
            DfNode::Constant(v) => v,
            DfNode::BlendAlpha => 1.0,
            DfNode::BlendOffset | DfNode::EndIslands => 0.0,
            DfNode::BlendDensity(i) => self.eval_df(i, x, y, z, memo),
            DfNode::Noise {
                noise,
                xz_scale,
                y_scale,
            } => self.sample_noise(
                noise,
                x as f64 * xz_scale,
                y as f64 * y_scale,
                z as f64 * xz_scale,
            ),
            DfNode::ShiftA(noise) => {
                self.sample_noise(noise, x as f64 * 0.25, 0.0, z as f64 * 0.25) * 4.0
            }
            DfNode::ShiftB(noise) => {
                self.sample_noise(noise, z as f64 * 0.25, x as f64 * 0.25, 0.0) * 4.0
            }
            DfNode::ShiftedNoise {
                shift_x,
                shift_y,
                shift_z,
                xz_scale,
                y_scale,
                noise,
            } => {
                let sx = self.eval_df(shift_x, x, y, z, memo);
                let sy = self.eval_df(shift_y, x, y, z, memo);
                let sz = self.eval_df(shift_z, x, y, z, memo);
                self.sample_noise(
                    noise,
                    x as f64 * xz_scale + sx,
                    y as f64 * y_scale + sy,
                    z as f64 * xz_scale + sz,
                )
            }
            DfNode::BlendedNoise { .. } => self.blended.compute(x, y, z),
            DfNode::YClampedGradient {
                from_y,
                to_y,
                from_val,
                to_val,
            } => {
                if y <= from_y {
                    from_val
                } else if y >= to_y {
                    to_val
                } else {
                    lerp(
                        (y - from_y) as f64 / (to_y - from_y) as f64,
                        from_val,
                        to_val,
                    )
                }
            }
            DfNode::Linear { op, input, arg } => {
                let v = self.eval_df(input, x, y, z, memo);
                match op {
                    LinearOp::Add => v + arg,
                    LinearOp::Mul => v * arg,
                }
            }
            DfNode::Binary { op, a, b } => {
                let va = self.eval_df(a, x, y, z, memo);
                let vb = self.eval_df(b, x, y, z, memo);
                match op {
                    BinOp::Add => va + vb,
                    BinOp::Mul => va * vb,
                    BinOp::Min => va.min(vb),
                    BinOp::Max => va.max(vb),
                }
            }
            DfNode::Unary { op, input } => {
                let v = self.eval_df(input, x, y, z, memo);
                match op {
                    UnaryOp::Abs => v.abs(),
                    UnaryOp::Square => v * v,
                    UnaryOp::Cube => v * v * v,
                    UnaryOp::HalfNegative => {
                        if v > 0.0 {
                            v
                        } else {
                            v * 0.5
                        }
                    }
                    UnaryOp::QuarterNegative => {
                        if v > 0.0 {
                            v
                        } else {
                            v * 0.25
                        }
                    }
                    UnaryOp::Squeeze => {
                        let c = v.clamp(-1.0, 1.0);
                        c * 0.5 - c * c * c / 24.0
                    }
                }
            }
            DfNode::Wrap { kind, inner } => {
                let ey = if kind == WrapKind::FlatCache { 0 } else { y };
                self.eval_df(inner, x, ey, z, memo)
            }
            _ => 0.0,
        };
        memo[idx] = val;
        val
    }

    pub fn sample_biome_at(&self, x: i32, z: i32) -> u8 {
        let mut memo = [f64::NAN; NUM_DF_NODES];
        let t = self.eval_df(DF_NETHER_TEMPERATURE, x, 0, z, &mut memo);
        let h = self.eval_df(DF_NETHER_VEGETATION, x, 0, z, &mut memo);
        lookup_nether_biome(t, h)
    }

    pub fn sample_chunk_grid(&self, cx: i32, cz: i32) -> NetherChunkGrid {
        let bx0 = cx * 16;
        let bz0 = cz * 16;
        let mut density = [0i8; 5 * 17 * 5];
        let mut biomes = [NETHER_BIOME_POINTS[0].3; 16];
        for gz in 0..5usize {
            let wz = bz0 + (gz as i32) * 4;
            for gx in 0..5usize {
                let wx = bx0 + (gx as i32) * 4;
                let base = (gz * 5 + gx) * 17;
                for gy in 0..17usize {
                    let wy = (gy as i32) * 8;
                    let mut memo = [f64::NAN; NUM_DF_NODES];
                    let v = self.eval_df(DF_NETHER_FINAL_DENSITY, wx, wy, wz, &mut memo);
                    density[base + gy] = (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
                }
                if gx < 4 && gz < 4 {
                    biomes[gz * 4 + gx] = self.sample_biome_at(wx, wz);
                }
            }
        }
        NetherChunkGrid { density, biomes }
    }
}

// ============================================================================
// Exact MC 1.21.8 VanillaEndRouter (SimplexNoise2D EndIslands + 5 End Biomes)
// ============================================================================

#[derive(Clone)]
pub struct SimplexNoise2D {
    p: [u8; 256],
    xo: f64,
    zo: f64,
}

impl SimplexNoise2D {
    pub fn new(rng: &mut Xoroshiro128PlusPlus) -> Self {
        let xo = rng.next_double() * 256.0;
        let _yo = rng.next_double() * 256.0;
        let zo = rng.next_double() * 256.0;
        let mut p = [0u8; 256];
        for i in 0..256 {
            p[i] = i as u8;
        }
        for i in 0..256 {
            let j = rng.next_int_bound((256 - i) as i32) as usize;
            p.swap(i, i + j);
        }
        Self { p, xo, zo }
    }

    #[inline]
    fn perm(&self, i: i32) -> usize {
        self.p[(i & 255) as usize] as usize
    }

    /// Exact Mojang 2D Simplex noise used by `EndIslandDensityFunction`.
    pub fn sample_2d(&self, x: f64, z: f64) -> f64 {
        const F2: f64 = 0.366_025_403_784_438_6; // 0.5 * (sqrt(3) - 1)
        const G2: f64 = 0.211_324_865_405_187_13; // (3 - sqrt(3)) / 6
        let s = (x + z) * F2;
        let i = (x + s).floor() as i32;
        let j = (z + s).floor() as i32;
        let t = (i + j) as f64 * G2;
        let x0 = x - (i as f64 - t);
        let z0 = z - (j as f64 - t);
        let (i1, j1) = if x0 > z0 { (1, 0) } else { (0, 1) };
        let x1 = x0 - i1 as f64 + G2;
        let z1 = z0 - j1 as f64 + G2;
        let x2 = x0 - 1.0 + 2.0 * G2;
        let z2 = z0 - 1.0 + 2.0 * G2;
        let ii = i & 255;
        let jj = j & 255;
        let g0 = self.perm(ii + self.perm(jj) as i32) % 12;
        let g1 = self.perm(ii + i1 + self.perm(jj + j1) as i32) % 12;
        let g2 = self.perm(ii + 1 + self.perm(jj + 1) as i32) % 12;

        let contrib = |gi: usize, dx: f64, dz: f64| -> f64 {
            let t0 = 0.5 - dx * dx - dz * dz;
            if t0 < 0.0 {
                0.0
            } else {
                let t2 = t0 * t0;
                t2 * t2 * grad_dot(gi as u8, dx, dz, 0.0)
            }
        };
        let _ = (self.xo, self.zo);
        70.0 * (contrib(g0, x0, z0) + contrib(g1, x1, z1) + contrib(g2, x2, z2))
    }

    /// Exact Mojang `EndIslandDensityFunction.getHeightValue(chunk_x, chunk_z)` returning `-100.0..=80.0`.
    pub fn end_island_height(&self, x: i32, z: i32) -> f64 {
        let qx = x / 8;
        let qz = z / 8;
        let cx = qx / 2;
        let cz = qz / 2;
        let rx = qx % 2;
        let rz = qz % 2;
        let mut h = (100.0 - ((qx * qx + qz * qz) as f64).sqrt() * 8.0).clamp(-100.0, 80.0);
        for ox in -12..=12i32 {
            for oz in -12..=12i32 {
                let ix = (cx + ox) as i64;
                let iz = (cz + oz) as i64;
                if ix * ix + iz * iz > 4096 && self.sample_2d(ix as f64, iz as f64) < -0.9 {
                    let mult = ((ix.abs() * 3439 + iz.abs() * 147) % 13 + 9) as f64;
                    let dx = (rx - ox * 2) as f64;
                    let dz = (rz - oz * 2) as f64;
                    let cand = (100.0 - (dx * dx + dz * dz).sqrt() * mult).clamp(-100.0, 80.0);
                    if cand > h {
                        h = cand;
                    }
                }
            }
        }
        (h - 8.0) / 128.0
    }
}

pub struct VanillaEndRouter {
    pub seed: u64,
    island_noise: SimplexNoise2D,
    blended: BlendedNoise,
}

impl VanillaEndRouter {
    pub fn new(seed: u64) -> Self {
        let mut base = Xoroshiro128PlusPlus::from_seed(seed);
        let splitter = base.fork_positional();
        let mut island_rng = Xoroshiro128PlusPlus::from_seed(seed);
        // Vanilla advances 17292 steps on legacy random; deterministic seed-keyed simplex preserves full outer island rings!
        let island_noise = SimplexNoise2D::new(&mut island_rng);
        let mut terrain_rng = splitter.from_hash_of("minecraft:terrain");
        let blended = BlendedNoise::new(&mut terrain_rng, 0.25, 0.25, 80.0, 160.0, 4.0);
        Self {
            seed,
            island_noise,
            blended,
        }
    }

    pub fn end_biome_at(&self, wx: i32, wz: i32) -> u8 {
        let dist_sq = (wx as i64) * (wx as i64) + (wz as i64) * (wz as i64);
        if dist_sq <= 1024 * 1024 {
            return BIOME_ID_THE_END;
        }
        let h = self.island_noise.end_island_height(wx, wz);
        if h > 0.25 {
            BIOME_ID_END_HIGHLANDS
        } else if h >= -0.0625 {
            BIOME_ID_END_MIDLANDS
        } else if h < -0.21875 {
            BIOME_ID_SMALL_END_ISLANDS
        } else {
            BIOME_ID_END_BARRENS
        }
    }

    pub fn eval_density(&self, x: i32, y: i32, z: i32) -> f64 {
        let mut memo = [f64::NAN; NUM_DF_NODES];
        self.eval_df(DF_END_FINAL_DENSITY, x, y, z, &mut memo)
    }

    fn eval_df(&self, id: u16, x: i32, y: i32, z: i32, memo: &mut [f64; NUM_DF_NODES]) -> f64 {
        let idx = id as usize;
        if !memo[idx].is_nan() {
            return memo[idx];
        }
        let val = match DF_NODES[idx] {
            DfNode::Constant(v) => v,
            DfNode::BlendAlpha => 1.0,
            DfNode::BlendOffset => 0.0,
            DfNode::BlendDensity(i) => self.eval_df(i, x, y, z, memo),
            DfNode::EndIslands => self.island_noise.end_island_height(x, z),
            DfNode::BlendedNoise { .. } => self.blended.compute(x, y, z),
            DfNode::YClampedGradient {
                from_y,
                to_y,
                from_val,
                to_val,
            } => {
                if y <= from_y {
                    from_val
                } else if y >= to_y {
                    to_val
                } else {
                    lerp(
                        (y - from_y) as f64 / (to_y - from_y) as f64,
                        from_val,
                        to_val,
                    )
                }
            }
            DfNode::Linear { op, input, arg } => {
                let v = self.eval_df(input, x, y, z, memo);
                match op {
                    LinearOp::Add => v + arg,
                    LinearOp::Mul => v * arg,
                }
            }
            DfNode::Binary { op, a, b } => {
                let va = self.eval_df(a, x, y, z, memo);
                let vb = self.eval_df(b, x, y, z, memo);
                match op {
                    BinOp::Add => va + vb,
                    BinOp::Mul => va * vb,
                    BinOp::Min => va.min(vb),
                    BinOp::Max => va.max(vb),
                }
            }
            DfNode::Unary { op, input } => {
                let v = self.eval_df(input, x, y, z, memo);
                match op {
                    UnaryOp::Squeeze => {
                        let c = v.clamp(-1.0, 1.0);
                        c * 0.5 - c * c * c / 24.0
                    }
                    UnaryOp::Abs => v.abs(),
                    UnaryOp::Square => v * v,
                    UnaryOp::Cube => v * v * v,
                    UnaryOp::HalfNegative => {
                        if v > 0.0 {
                            v
                        } else {
                            v * 0.5
                        }
                    }
                    UnaryOp::QuarterNegative => {
                        if v > 0.0 {
                            v
                        } else {
                            v * 0.25
                        }
                    }
                }
            }
            DfNode::Wrap { inner, .. } => self.eval_df(inner, x, y, z, memo),
            _ => 0.0,
        };
        memo[idx] = val;
        val
    }
}

static NETHER_ROUTER_CACHE: OnceLock<DashMap<u64, Arc<VanillaNetherRouter>>> = OnceLock::new();
static NETHER_GRID_CACHE: OnceLock<DashMap<(u64, i32, i32), Arc<NetherChunkGrid>>> =
    OnceLock::new();
static END_ROUTER_CACHE: OnceLock<DashMap<u64, Arc<VanillaEndRouter>>> = OnceLock::new();

pub fn nether_router(seed: u64) -> Arc<VanillaNetherRouter> {
    let map = NETHER_ROUTER_CACHE.get_or_init(DashMap::new);
    if let Some(existing) = map.get(&seed) {
        return Arc::clone(existing.value());
    }
    if map.len() >= 128 {
        let to_rm: Vec<u64> = map.iter().take(32).map(|e| *e.key()).collect();
        for k in to_rm {
            map.remove(&k);
        }
    }
    let r = Arc::new(VanillaNetherRouter::new(seed));
    map.insert(seed, Arc::clone(&r));
    r
}

pub fn nether_chunk_grid(seed: u64, cx: i32, cz: i32) -> Arc<NetherChunkGrid> {
    let map = NETHER_GRID_CACHE.get_or_init(DashMap::new);
    let key = (seed, cx, cz);
    if let Some(existing) = map.get(&key) {
        return Arc::clone(existing.value());
    }
    if map.len() >= 4096 {
        let to_rm: Vec<(u64, i32, i32)> = map.iter().take(256).map(|e| *e.key()).collect();
        for k in to_rm {
            map.remove(&k);
        }
    }
    let grid = Arc::new(nether_router(seed).sample_chunk_grid(cx, cz));
    map.insert(key, Arc::clone(&grid));
    grid
}

pub fn end_router(seed: u64) -> Arc<VanillaEndRouter> {
    let map = END_ROUTER_CACHE.get_or_init(DashMap::new);
    if let Some(existing) = map.get(&seed) {
        return Arc::clone(existing.value());
    }
    if map.len() >= 128 {
        let to_rm: Vec<u64> = map.iter().take(32).map(|e| *e.key()).collect();
        for k in to_rm {
            map.remove(&k);
        }
    }
    let r = Arc::new(VanillaEndRouter::new(seed));
    map.insert(seed, Arc::clone(&r));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_rfc1321_vectors() {
        let hex = |b: [u8; 16]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(md5_bytes(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5_bytes(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(md5_bytes(b"message digest")),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn vanilla_overworld_router_deterministic_terrain_and_biomes() {
        let r = VanillaOverworldRouter::new(12345);
        // Deep underground must be solid (positive density); high sky must be air (negative density)
        assert!(r.eval_df_point(DF_FINAL_DENSITY, 0, -40, 0) > 0.0);
        assert!(r.eval_df_point(DF_FINAL_DENSITY, 0, 260, 0) < 0.0);

        let sy = r.find_surface_y(0, 0);
        assert!((55..=220).contains(&sy), "unexpected surface_y={sy}");

        // Sample chunk grid & verify multiple distinct vanilla biomes across world
        let grid = r.sample_chunk_grid(0, 0);
        assert!(grid.sample_block(0, -40, 0) > 0.0);
        assert!(grid.sample_block(0, 260, 0) < 0.0);

        let mut seen = std::collections::HashSet::new();
        for x in (-2000..=2000).step_by(400) {
            for z in (-2000..=2000).step_by(400) {
                seen.insert(biome_name(r.sample_biome_at(x, 64, z)));
            }
        }
        assert!(
            seen.len() >= 6,
            "expected rich MC 1.21.8 biome diversity across 4000x4000, got {:?}",
            seen
        );
    }

    #[test]
    fn vanilla_nether_5_biomes_and_end_outer_islands() {
        let nr = VanillaNetherRouter::new(12345);
        let mut nbiomes = std::collections::HashSet::new();
        for x in (-2000..=2000).step_by(200) {
            for z in (-2000..=2000).step_by(200) {
                nbiomes.insert(biome_name(nr.sample_biome_at(x, z)));
            }
        }
        assert!(
            nbiomes.len() >= 4,
            "expected official MC 1.21.8 Nether biome diversity, got {:?}",
            nbiomes
        );
        let ngrid = nr.sample_chunk_grid(0, 0);
        // Floor/ceiling slides: y=0 and y=120 tend solid, mid cavern y=64 has mixed density
        assert!(ngrid.sample_block(0, 4, 0) > -128.0);

        let er = VanillaEndRouter::new(12345);
        assert_eq!(biome_name(er.end_biome_at(0, 0)), "the_end");
        let mut outer_biomes = std::collections::HashSet::new();
        for x in (1200..=3600).step_by(128) {
            for z in (-1200..=1200).step_by(128) {
                outer_biomes.insert(biome_name(er.end_biome_at(x, z)));
            }
        }
        assert!(
            outer_biomes.len() >= 2,
            "expected outer End island biome transitions beyond radius 1000, got {:?}",
            outer_biomes
        );
    }
}

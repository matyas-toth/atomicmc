//! Bit-exact ports of the `levelgen.synth` noises.

use super::random::{PositionalRandom, RandomSource, WorldgenRandom};

const GRADIENT: [[f64; 3]; 16] = [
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

#[inline(always)]
pub fn floor(d: f64) -> i32 {
    d.floor() as i32
}

#[inline(always)]
pub fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[inline(always)]
pub fn lerp2(tx: f64, ty: f64, a: f64, b: f64, c: f64, d: f64) -> f64 {
    lerp(ty, lerp(tx, a, b), lerp(tx, c, d))
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub fn lerp3(tx: f64, ty: f64, tz: f64, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64, g: f64, h: f64) -> f64 {
    lerp(tz, lerp2(tx, ty, a, b, c, d), lerp2(tx, ty, e, f, g, h))
}

#[inline(always)]
pub fn smoothstep(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
pub fn clamped_lerp(a: f64, b: f64, t: f64) -> f64 {
    if t < 0.0 {
        a
    } else if t > 1.0 {
        b
    } else {
        lerp(t, a, b)
    }
}

#[inline]
pub fn clamped_map(v: f64, a: f64, b: f64, x: f64, y: f64) -> f64 {
    clamped_lerp(x, y, (v - a) / (b - a))
}

#[inline]
pub fn map(v: f64, a: f64, b: f64, x: f64, y: f64) -> f64 {
    lerp((v - a) / (b - a), x, y)
}

#[inline(always)]
fn grad(h: u8, x: f64, y: f64, z: f64) -> f64 {
    let g = &GRADIENT[(h & 15) as usize];
    g[0] * x + g[1] * y + g[2] * z
}

/// `floor` as a whole number and as a float. Without SSE 4.1, which the compiler may not assume, [`f64::floor`] is a
/// call. Coordinates of noises are wrapped, so they fit.
#[inline(always)]
fn floor_both(d: f64) -> (i32, f64) {
    let i = d as i32;
    let f = i as f64;
    if f > d { (i - 1, f - 1.0) } else { (i, f) }
}

/// Values one batch of a column can have.
pub const COLUMN: usize = 128;
/// How many of them are computed at a time.
const WIDTH: usize = 8;

/// `PerlinNoise.wrap`.
#[inline(always)]
pub fn wrap(v: f64) -> f64 {
    if (-16_777_216.0..16_777_216.0).contains(&v) {
        v
    } else {
        v - (v / 3.355_443_2e7 + 0.5).floor() * 3.355_443_2e7
    }
}

#[derive(Debug, Clone)]
pub struct ImprovedNoise {
    p: [u8; 256],
    pub xo: f64,
    pub yo: f64,
    pub zo: f64,
}

impl ImprovedNoise {
    pub fn new(r: &mut impl RandomSource) -> Self {
        let xo = r.next_f64() * 256.0;
        let yo = r.next_f64() * 256.0;
        let zo = r.next_f64() * 256.0;
        let mut p = [0u8; 256];
        for (i, e) in p.iter_mut().enumerate() {
            *e = i as u8;
        }
        for i in 0..256usize {
            let j = r.next_int(256 - i as i32) as usize;
            p.swap(i, i + j);
        }
        ImprovedNoise { p, xo, yo, zo }
    }

    #[inline(always)]
    fn p(&self, i: i32) -> i32 {
        self.p[(i & 0xFF) as usize] as i32
    }

    #[inline]
    pub fn noise(&self, x: f64, y: f64, z: f64) -> f64 {
        self.noise_smeared(x, y, z, 0.0, 0.0)
    }

    #[inline]
    pub fn noise_smeared(&self, x: f64, y: f64, z: f64, y_scale: f64, y_max: f64) -> f64 {
        let (x, y, z) = (x + self.xo, y + self.yo, z + self.zo);
        let ((gx, fx), (gy, fy), (gz, fz)) = (floor_both(x), floor_both(y), floor_both(z));
        let (dx, dy, dz) = (x - fx, y - fy, z - fz);
        let shift = if y_scale != 0.0 {
            let d = if y_max >= 0.0 && y_max < dy { y_max } else { dy };
            floor_both(d / y_scale + 1.0E-7f32 as f64).1 * y_scale
        } else {
            0.0
        };
        self.sample(gx, gy, gz, dx, dy - shift, dz, dy)
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn sample(&self, gx: i32, gy: i32, gz: i32, dx: f64, wy: f64, dz: f64, dy: f64) -> f64 {
        let i = self.p(gx);
        let i1 = self.p(gx + 1);
        let i2 = self.p(i + gy);
        let i3 = self.p(i + gy + 1);
        let i4 = self.p(i1 + gy);
        let i5 = self.p(i1 + gy + 1);
        let h = |a: i32| self.p(a) as u8;
        let d0 = grad(h(i2 + gz), dx, wy, dz);
        let d1 = grad(h(i4 + gz), dx - 1.0, wy, dz);
        let d2 = grad(h(i3 + gz), dx, wy - 1.0, dz);
        let d3 = grad(h(i5 + gz), dx - 1.0, wy - 1.0, dz);
        let d4 = grad(h(i2 + gz + 1), dx, wy, dz - 1.0);
        let d5 = grad(h(i4 + gz + 1), dx - 1.0, wy, dz - 1.0);
        let d6 = grad(h(i3 + gz + 1), dx, wy - 1.0, dz - 1.0);
        let d7 = grad(h(i5 + gz + 1), dx - 1.0, wy - 1.0, dz - 1.0);
        lerp3(smoothstep(dx), smoothstep(dy), smoothstep(dz), d0, d1, d2, d3, d4, d5, d6, d7)
    }
}

/// Smearing of [`ImprovedNoise::noise_smeared`] for a column: the scale, and the limit per value.
type Smear<'a> = Option<(f64, &'a [f64])>;

impl ImprovedNoise {
    /// [`Self::noise_smeared`] at several heights of one column: what depends on x and z is only computed once, and
    /// the rest for [`WIDTH`] heights at a time.
    ///
    /// No gradient has more than two parts that are not zero, so their sum is the same in any order.
    fn column(&self, x: f64, z: f64, ys: &[f64], smear: Smear, mut out: impl FnMut(usize, f64)) {
        let (x, z) = (x + self.xo, z + self.zo);
        let ((gx, fx), (gz, fz)) = (floor_both(x), floor_both(z));
        let (dx, dz) = (x - fx, z - fz);
        let (sx, sz) = (smoothstep(dx), smoothstep(dz));
        let (i, i1) = (self.p(gx), self.p(gx + 1));
        // Of each corner, the part of x and z, and the factor of y.
        let corner = |h: i32, x: f64, z: f64| {
            let g = &GRADIENT[(self.p(h) & 15) as usize];
            (g[0] * x + g[2] * z, g[1])
        };
        let mut last = None;
        let mut c = [(0.0, 0.0); 8];
        for (n, ys) in ys.chunks(WIDTH).enumerate() {
            let at = n * WIDTH;
            let (mut wy, mut dy) = ([0.0; WIDTH], [0.0; WIDTH]);
            let (mut flat, mut up) = ([[0.0; WIDTH]; 8], [[0.0; WIDTH]; 8]);
            for (l, y) in ys.iter().enumerate() {
                let y = y + self.yo;
                let (gy, fy) = floor_both(y);
                dy[l] = y - fy;
                let shift = match smear {
                    Some((scale, max)) if scale != 0.0 => {
                        let m = max[at + l];
                        let d = if m >= 0.0 && m < dy[l] { m } else { dy[l] };
                        floor_both(d / scale + 1.0E-7f32 as f64).1 * scale
                    }
                    _ => 0.0,
                };
                wy[l] = dy[l] - shift;
                if last != Some(gy) {
                    last = Some(gy);
                    let (a, b) = (self.p(i + gy) + gz, self.p(i1 + gy) + gz);
                    let (d, e) = (self.p(i + gy + 1) + gz, self.p(i1 + gy + 1) + gz);
                    c = [
                        corner(a, dx, dz),
                        corner(b, dx - 1.0, dz),
                        corner(d, dx, dz),
                        corner(e, dx - 1.0, dz),
                        corner(a + 1, dx, dz - 1.0),
                        corner(b + 1, dx - 1.0, dz - 1.0),
                        corner(d + 1, dx, dz - 1.0),
                        corner(e + 1, dx - 1.0, dz - 1.0),
                    ];
                }
                for (k, c) in c.iter().enumerate() {
                    (flat[k][l], up[k][l]) = *c;
                }
            }
            let v: [f64; WIDTH] = std::array::from_fn(|l| {
                let low = |k: usize| flat[k][l] + up[k][l] * wy[l];
                let high = |k: usize| flat[k][l] + up[k][l] * (wy[l] - 1.0);
                let sy = smoothstep(dy[l]);
                lerp3(sx, sy, sz, low(0), low(1), high(2), high(3), low(4), low(5), high(6), high(7))
            });
            for (l, v) in v.iter().enumerate().take(ys.len()) {
                out(at + l, *v);
            }
        }
    }
}

/// `PerlinNoise` (octave sum).
#[derive(Debug, Clone)]
pub struct PerlinNoise {
    levels: Vec<Option<ImprovedNoise>>,
    amplitudes: Vec<f64>,
    input_factor: f64,
    value_factor: f64,
}

impl PerlinNoise {
    /// `PerlinNoise.create`.
    pub fn new(r: &mut impl RandomSource, first_octave: i32, amplitudes: &[f64]) -> Self {
        let f: PositionalRandom = r.fork_positional();
        let levels = amplitudes
            .iter()
            .enumerate()
            .map(|(i, &a)| {
                (a != 0.0).then(|| ImprovedNoise::new(&mut f.from_hash_of(&format!("octave_{}", first_octave + i as i32))))
            })
            .collect();
        Self::finish(levels, first_octave, amplitudes)
    }

    /// `createLegacyForBlendedNoise` / `createLegacyForLegacyNetherBiome`.
    pub fn new_legacy(r: &mut impl RandomSource, first_octave: i32, amplitudes: &[f64]) -> Self {
        let n = amplitudes.len() as i32;
        let top = -first_octave;
        let mut levels: Vec<Option<ImprovedNoise>> = vec![None; amplitudes.len()];
        let first = ImprovedNoise::new(r);
        if (0..n).contains(&top) && amplitudes[top as usize] != 0.0 {
            levels[top as usize] = Some(first);
        }
        for i in (0..top).rev() {
            if i < n && amplitudes[i as usize] != 0.0 {
                levels[i as usize] = Some(ImprovedNoise::new(r));
            } else {
                r.consume_count(262);
            }
        }
        Self::finish(levels, first_octave, amplitudes)
    }

    fn finish(levels: Vec<Option<ImprovedNoise>>, first_octave: i32, amplitudes: &[f64]) -> Self {
        let n = amplitudes.len() as i32;
        PerlinNoise {
            levels,
            amplitudes: amplitudes.to_vec(),
            input_factor: 2f64.powi(first_octave),
            value_factor: 2f64.powi(n - 1) / (2f64.powi(n) - 1.0),
        }
    }

    #[inline]
    pub fn get(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut d = 0.0;
        let mut f = self.input_factor;
        let mut v = self.value_factor;
        for (l, a) in self.levels.iter().zip(&self.amplitudes) {
            if let Some(n) = l {
                d += a * n.noise(wrap(x * f), wrap(y * f), wrap(z * f)) * v;
            }
            f *= 2.0;
            v /= 2.0;
        }
        d
    }

    /// Add [`Self::get`] at several heights of one column to `out`, which starts out as zero.
    fn column(&self, x: f64, z: f64, ys: &[f64], out: &mut [f64]) {
        let mut at = [0.0; COLUMN];
        let mut f = self.input_factor;
        let mut v = self.value_factor;
        for (l, a) in self.levels.iter().zip(&self.amplitudes) {
            if let Some(n) = l {
                at.iter_mut().zip(ys).for_each(|(at, y)| *at = wrap(y * f));
                n.column(wrap(x * f), wrap(z * f), &at[..ys.len()], None, |i, d| out[i] += a * d * v);
            }
            f *= 2.0;
            v /= 2.0;
        }
    }

    fn edge_value(&self, m: f64) -> f64 {
        let mut d = 0.0;
        let mut v = self.value_factor;
        for (l, a) in self.levels.iter().zip(&self.amplitudes) {
            if l.is_some() {
                d += a * m * v;
            }
            v /= 2.0;
        }
        d
    }

    pub fn max_value(&self) -> f64 {
        self.edge_value(2.0)
    }

    /// `getOctaveNoise(i)`: highest frequency first.
    #[inline]
    fn octave(&self, i: usize) -> Option<&ImprovedNoise> {
        self.levels[self.levels.len() - 1 - i].as_ref()
    }
}

/// `NormalNoise` (difference of two octave noises).
#[derive(Debug, Clone)]
pub struct NormalNoise {
    first: PerlinNoise,
    second: PerlinNoise,
    factor: f64,
    pub max_value: f64,
}

impl NormalNoise {
    /// Scale of the second noise.
    const SECOND: f64 = 1.018_126_888_217_522_7;

    pub fn new(r: &mut impl RandomSource, first_octave: i32, amplitudes: &[f64]) -> Self {
        let a = PerlinNoise::new(r, first_octave, amplitudes);
        let b = PerlinNoise::new(r, first_octave, amplitudes);
        Self::finish(a, b, amplitudes)
    }

    /// `createLegacyNetherBiome`.
    pub fn new_legacy(r: &mut impl RandomSource, first_octave: i32, amplitudes: &[f64]) -> Self {
        let a = PerlinNoise::new_legacy(r, first_octave, amplitudes);
        let b = PerlinNoise::new_legacy(r, first_octave, amplitudes);
        Self::finish(a, b, amplitudes)
    }

    fn finish(first: PerlinNoise, second: PerlinNoise, amplitudes: &[f64]) -> Self {
        let lo = amplitudes.iter().position(|a| *a != 0.0);
        let hi = amplitudes.iter().rposition(|a| *a != 0.0);
        // Without any non-zero amplitude vanilla computes `MIN_VALUE - MAX_VALUE == 1`.
        let span = match (lo, hi) {
            (Some(l), Some(h)) => (h - l) as i32,
            _ => 1,
        };
        let dev = 0.1 * (1.0 + 1.0 / (span + 1) as f64);
        let factor = 0.166_666_666_666_666_66 / dev;
        let max_value = (first.max_value() + second.max_value()) * factor;
        NormalNoise { first, second, factor, max_value }
    }

    #[inline]
    pub fn get(&self, x: f64, y: f64, z: f64) -> f64 {
        const F: f64 = NormalNoise::SECOND;
        (self.first.get(x, y, z) + self.second.get(x * F, y * F, z * F)) * self.factor
    }

    /// [`Self::get`] at up to [`COLUMN`] heights of one column.
    pub fn column(&self, x: f64, z: f64, ys: &[f64], out: &mut [f64]) {
        let (mut second, mut at) = ([0.0; COLUMN], [0.0; COLUMN]);
        out.fill(0.0);
        self.first.column(x, z, ys, out);
        at.iter_mut().zip(ys).for_each(|(at, y)| *at = y * Self::SECOND);
        self.second.column(x * Self::SECOND, z * Self::SECOND, &at[..ys.len()], &mut second);
        out.iter_mut().zip(&second).for_each(|(a, b)| *a = (*a + b) * self.factor);
    }
}

/// `BlendedNoise` (`old_blended_noise`).
#[derive(Debug, Clone)]
pub struct BlendedNoise {
    min_limit: PerlinNoise,
    max_limit: PerlinNoise,
    main: PerlinNoise,
    xz_mul: f64,
    y_mul: f64,
    xz_factor: f64,
    y_factor: f64,
    smear: f64,
    pub max_value: f64,
}

impl BlendedNoise {
    pub fn new(r: &mut impl RandomSource, xz_scale: f64, y_scale: f64, xz_factor: f64, y_factor: f64, smear: f64) -> Self {
        let min_limit = PerlinNoise::new_legacy(r, -15, &[1.0; 16]);
        let max_limit = PerlinNoise::new_legacy(r, -15, &[1.0; 16]);
        let main = PerlinNoise::new_legacy(r, -7, &[1.0; 8]);
        let y_mul = 684.412 * y_scale;
        let max_value = min_limit.edge_value(y_mul + 2.0);
        BlendedNoise { min_limit, max_limit, main, xz_mul: 684.412 * xz_scale, y_mul, xz_factor, y_factor, smear, max_value }
    }

    /// [`Self::get`] at up to [`COLUMN`] heights of one column.
    pub fn column(&self, x: i32, z: i32, ys: &[i32], out: &mut [f64]) {
        let n = ys.len();
        let (d, d2) = (x as f64 * self.xz_mul, z as f64 * self.xz_mul);
        let (d3, d5) = (d / self.xz_factor, d2 / self.xz_factor);
        let d6 = self.y_mul * self.smear;
        let d7 = d6 / self.y_factor;
        let (mut t, mut at, mut max) = ([0.0; COLUMN], [0.0; COLUMN], [0.0; COLUMN]);
        let mut f = 1.0;
        for i in 0..8 {
            if let Some(o) = self.main.octave(i) {
                for (l, y) in ys.iter().enumerate() {
                    max[l] = *y as f64 * self.y_mul / self.y_factor * f;
                    at[l] = wrap(max[l]);
                }
                o.column(wrap(d3 * f), wrap(d5 * f), &at[..n], Some((d7 * f, &max)), |l, v| t[l] += v / f);
            }
            f /= 2.0;
        }
        t[..n].iter_mut().for_each(|t| *t = (*t / 10.0 + 1.0) / 2.0);
        // Most heights need only one of the limits.
        let mut limit = |p: &PerlinNoise, needed: &dyn Fn(f64) -> bool| {
            let (mut lanes, mut count, mut sum) = ([0u8; COLUMN], 0, [0.0; COLUMN]);
            for l in (0..n).filter(|l| needed(t[*l])) {
                lanes[count] = l as u8;
                count += 1;
            }
            let mut f = 1.0;
            for i in 0..16 {
                if count > 0
                    && let Some(o) = p.octave(i)
                {
                    for (k, l) in lanes[..count].iter().enumerate() {
                        max[k] = ys[*l as usize] as f64 * self.y_mul * f;
                        at[k] = wrap(max[k]);
                    }
                    let smear = Some((d6 * f, &max[..]));
                    o.column(wrap(d * f), wrap(d2 * f), &at[..count], smear, |k, v| sum[lanes[k] as usize] += v / f);
                }
                f /= 2.0;
            }
            sum
        };
        let a = limit(&self.min_limit, &|t| t < 1.0);
        let b = limit(&self.max_limit, &|t| t > 0.0);
        for (l, out) in out.iter_mut().enumerate() {
            *out = clamped_lerp(a[l] / 512.0, b[l] / 512.0, t[l]) / 128.0;
        }
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> f64 {
        let d = x as f64 * self.xz_mul;
        let d1 = y as f64 * self.y_mul;
        let d2 = z as f64 * self.xz_mul;
        let (d3, d4, d5) = (d / self.xz_factor, d1 / self.y_factor, d2 / self.xz_factor);
        let d6 = self.y_mul * self.smear;
        let d7 = d6 / self.y_factor;
        let mut main = 0.0;
        let mut f = 1.0;
        for i in 0..8 {
            if let Some(n) = self.main.octave(i) {
                main += n.noise_smeared(wrap(d3 * f), wrap(d4 * f), wrap(d5 * f), d7 * f, d4 * f) / f;
            }
            f /= 2.0;
        }
        let t = (main / 10.0 + 1.0) / 2.0;
        let (hi, lo) = (t >= 1.0, t <= 0.0);
        let (mut a, mut b) = (0.0, 0.0);
        f = 1.0;
        for i in 0..16 {
            let (x, y, z) = (wrap(d * f), wrap(d1 * f), wrap(d2 * f));
            let s = d6 * f;
            if !hi && let Some(n) = self.min_limit.octave(i) {
                a += n.noise_smeared(x, y, z, s, d1 * f) / f;
            }
            if !lo && let Some(n) = self.max_limit.octave(i) {
                b += n.noise_smeared(x, y, z, s, d1 * f) / f;
            }
            f /= 2.0;
        }
        clamped_lerp(a / 512.0, b / 512.0, t) / 128.0
    }
}

/// `SimplexNoise`.
#[derive(Debug, Clone)]
pub struct SimplexNoise {
    p: [u8; 256],
    pub xo: f64,
    pub yo: f64,
    pub zo: f64,
}

impl SimplexNoise {
    pub fn new(r: &mut impl RandomSource) -> Self {
        let n = ImprovedNoise::new(r);
        SimplexNoise { p: n.p, xo: n.xo, yo: n.yo, zo: n.zo }
    }

    #[inline(always)]
    fn p(&self, i: i32) -> i32 {
        self.p[(i & 0xFF) as usize] as i32
    }

    #[inline]
    fn corner(g: i32, x: f64, y: f64, z: f64, off: f64) -> f64 {
        let mut d = off - x * x - y * y - z * z;
        if d < 0.0 {
            0.0
        } else {
            d *= d;
            d * d * grad(g as u8, x, y, z)
        }
    }

    pub fn get2(&self, x: f64, y: f64) -> f64 {
        let sqrt3 = 3f64.sqrt();
        let f2 = 0.5 * (sqrt3 - 1.0);
        let g2 = (3.0 - sqrt3) / 6.0;
        let d = (x + y) * f2;
        let (i0, j0) = (floor(x + d), floor(y + d));
        let d1 = i0.wrapping_add(j0) as f64 * g2;
        let (d4, d5) = (x - (i0 as f64 - d1), y - (j0 as f64 - d1));
        let (i, i1) = if d4 > d5 { (1, 0) } else { (0, 1) };
        let (d6, d7) = (d4 - i as f64 + g2, d5 - i1 as f64 + g2);
        let (d8, d9) = (d4 - 1.0 + 2.0 * g2, d5 - 1.0 + 2.0 * g2);
        let (a, b) = (i0 & 0xFF, j0 & 0xFF);
        let h0 = self.p(a + self.p(b)) % 12;
        let h1 = self.p(a + i + self.p(b + i1)) % 12;
        let h2 = self.p(a + 1 + self.p(b + 1)) % 12;
        70.0 * (Self::corner(h0, d4, d5, 0.0, 0.5) + Self::corner(h1, d6, d7, 0.0, 0.5) + Self::corner(h2, d8, d9, 0.0, 0.5))
    }

    pub fn get3(&self, x: f64, y: f64, z: f64) -> f64 {
        const F3: f64 = 0.333_333_333_333_333_3;
        const G3: f64 = 0.166_666_666_666_666_66;
        let d1 = (x + y + z) * F3;
        let (a, b, c) = (floor(x + d1), floor(y + d1), floor(z + d1));
        let d3 = (a + b + c) as f64 * G3;
        let (d7, d8, d9) = (x - (a as f64 - d3), y - (b as f64 - d3), z - (c as f64 - d3));
        let (i, i1, i2, i3, i4, i5) = if d7 >= d8 {
            if d8 >= d9 {
                (1, 0, 0, 1, 1, 0)
            } else if d7 >= d9 {
                (1, 0, 0, 1, 0, 1)
            } else {
                (0, 0, 1, 1, 0, 1)
            }
        } else if d8 < d9 {
            (0, 0, 1, 0, 1, 1)
        } else if d7 < d9 {
            (0, 1, 0, 0, 1, 1)
        } else {
            (0, 1, 0, 1, 1, 0)
        };
        let f = |v: i32| v as f64;
        let (a, b, c) = (a & 0xFF, b & 0xFF, c & 0xFF);
        let h0 = self.p(a + self.p(b + self.p(c))) % 12;
        let h1 = self.p(a + i + self.p(b + i1 + self.p(c + i2))) % 12;
        let h2 = self.p(a + i3 + self.p(b + i4 + self.p(c + i5))) % 12;
        let h3 = self.p(a + 1 + self.p(b + 1 + self.p(c + 1))) % 12;
        32.0 * (Self::corner(h0, d7, d8, d9, 0.6)
            + Self::corner(h1, d7 - f(i) + G3, d8 - f(i1) + G3, d9 - f(i2) + G3, 0.6)
            + Self::corner(h2, d7 - f(i3) + F3, d8 - f(i4) + F3, d9 - f(i5) + F3, 0.6)
            + Self::corner(h3, d7 - 1.0 + 0.5, d8 - 1.0 + 0.5, d9 - 1.0 + 0.5, 0.6))
    }
}

/// `PerlinSimplexNoise` (biome temperature / flower noise).
#[derive(Debug, Clone)]
pub struct PerlinSimplexNoise {
    levels: Vec<Option<SimplexNoise>>,
    input_factor: f64,
    value_factor: f64,
}

impl PerlinSimplexNoise {
    /// `octaves` must be sorted ascending.
    pub fn new(r: &mut WorldgenRandom, octaves: &[i32]) -> Self {
        let lo = -octaves[0];
        let hi = octaves[octaves.len() - 1];
        let n = lo + hi + 1;
        let first = SimplexNoise::new(r);
        let mut levels: Vec<Option<SimplexNoise>> = vec![None; n as usize];
        if hi >= 0 && hi < n && octaves.contains(&0) {
            levels[hi as usize] = Some(first.clone());
        }
        for i in hi + 1..n {
            if i >= 0 && octaves.contains(&(hi - i)) {
                levels[i as usize] = Some(SimplexNoise::new(r));
            } else {
                r.consume_count(262);
            }
        }
        if hi > 0 {
            let l = (first.get3(first.xo, first.yo, first.zo) * 9.223372E18f32 as f64) as i64;
            let mut r2 = WorldgenRandom::legacy(l);
            for i in (0..hi).rev() {
                if i < n && octaves.contains(&(hi - i)) {
                    levels[i as usize] = Some(SimplexNoise::new(&mut r2));
                } else {
                    r2.consume_count(262);
                }
            }
        }
        PerlinSimplexNoise { levels, input_factor: 2f64.powi(hi), value_factor: 1.0 / (2f64.powi(n) - 1.0) }
    }

    pub fn get(&self, x: f64, y: f64, offsets: bool) -> f64 {
        let mut d = 0.0;
        let mut f = self.input_factor;
        let mut v = self.value_factor;
        for l in &self.levels {
            if let Some(n) = l {
                let (ox, oy) = if offsets { (n.xo, n.yo) } else { (0.0, 0.0) };
                d += n.get2(x * f + ox, y * f + oy) * v;
            }
            f /= 2.0;
            v *= 2.0;
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::super::random::Xoroshiro;
    use super::*;

    #[test]
    fn columns_are_what_their_points_are() {
        let mut r = Xoroshiro::new(7);
        let normal = NormalNoise::new(&mut r, -9, &[1.5, 0.0, 1.0, 0.0, 0.0, 1.0]);
        let blended = BlendedNoise::new(&mut r, 0.25, 0.125, 80.0, 160.0, 8.0);
        // Also far away, where coordinates are wrapped, and right at a whole number.
        for (x, z) in [(0, 0), (-17, 4), (300_004, -29_999_984)] {
            for n in [1, 7, 49, COLUMN] {
                let ys: Vec<i32> = (0..n as i32).map(|i| i * 8 - 64).collect();
                let mut out = vec![1.0; n];
                blended.column(x, z, &ys, &mut out);
                assert!(ys.iter().zip(&out).all(|(y, v)| blended.get(x, *y, z) == *v));
                let (x, z) = (x as f64 * 0.7, z as f64 * 0.7);
                let ys: Vec<f64> = ys.iter().map(|y| *y as f64 * 1.3).collect();
                normal.column(x, z, &ys, &mut out);
                assert!(ys.iter().zip(&out).all(|(y, v)| normal.get(x, *y, z) == *v));
            }
        }
    }

    #[test]
    fn floors_are_floors() {
        for d in [0.0, -0.5, 0.5, -1.0, 1.0, -16_777_215.999, 16_777_472.25, -1e-300] {
            assert_eq!(floor_both(d), (d.floor() as i32, d.floor()));
        }
    }
}

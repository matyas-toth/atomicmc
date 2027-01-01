//! `ServerExplosion` block and exposure math: the 1352 rays of `calculateExplodedPositions`
//! and `getSeenFraction`.

use std::sync::OnceLock;

use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;

use crate::blocks;
use crate::fluids::Fluid;
use crate::overlay::TenantWorld;
use crate::physics::{clip_states, floor, Aabb};
use crate::rails::is_rail;

const RAY_COUNT: usize = 16 * 16 * 16 - 14 * 14 * 14;

/// Ray increments (0.3 long) through the shell of a 16³ grid.
fn rays() -> &'static [[f64; 3]] {
    static RAYS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
    RAYS.get_or_init(|| {
        let mut v = Vec::with_capacity(RAY_COUNT);
        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    if x != 0 && x != 15 && y != 0 && y != 15 && z != 0 && z != 15 {
                        continue;
                    }
                    let f = |i: i32| (i as f32 / 15.0 * 2.0 - 1.0) as f64;
                    let (dx, dy, dz) = (f(x), f(y), f(z));
                    let d = (dx * dx + dy * dy + dz * dz).sqrt();
                    let k = 0.3f32 as f64;
                    v.push([dx / d * k, dy / d * k, dz / d * k]);
                }
            }
        }
        v
    })
}

/// [`rays`] in eights: x, y and z of each.
#[cfg(target_arch = "x86_64")]
fn rays_by_eight() -> &'static [[[f64; 8]; 3]] {
    static RAYS: OnceLock<Vec<[[f64; 8]; 3]>> = OnceLock::new();
    RAYS.get_or_init(|| rays().as_chunks::<8>().0.iter().map(|r| [0, 1, 2].map(|a| r.map(|ray| ray[a]))).collect())
}

/// Blast resistance of a block state including its fluid; `None` for plain air.
fn resistance(st: u16) -> Option<f32> {
    let f = Fluid::of(st);
    if blocks::is_air(st) && f.is_empty() {
        return None;
    }
    let block = atomic_data::block_def_for_state(st).blast_resistance;
    let fluid = if f.is_empty() { 0.0 } else { 100.0 };
    Some(block.max(fluid))
}

/// Blocks Paper never lets explosions remove (`BlockState.isDestroyable`).
fn destroyable(st: u16) -> bool {
    !matches!(
        atomic_data::block_def_for_state(st).name,
        "barrier" | "bedrock" | "end_portal_frame" | "end_portal" | "end_gateway" | "command_block" | "repeating_command_block" | "chain_command_block" | "structure_block" | "jigsaw" | "moving_piston" | "piston_head"
    ) || atomic_data::block_def_for_state(st).name == "piston_head"
}

/// A rail, or the block under one.
fn carries_rails(w: &TenantWorld, p: BlockPos, st: u16) -> bool {
    is_rail(st) || is_rail(w.get_block(BlockPos::new(p.x, p.y + 1, p.z)))
}

/// `calculateExplodedPositions` for any radius: reads blocks through a map.
fn far_exploded_positions(w: &mut TenantWorld, center: [f64; 3], radius: f32, fire: bool, cap: Option<f32>, spares_rails: bool) -> Vec<BlockPos> {
    struct Cell {
        resistance: f32,
        out: bool,
        air: bool,
        explode: Option<bool>,
        state: u16,
    }
    let mut cache: FxHashMap<(i32, i32, i32), Cell> = FxHashMap::default();
    let mut out = Vec::new();
    let (min_y, max_y) = (w.dimension.min_y(), w.dimension.max_y());
    for inc in rays() {
        let mut p = center;
        let mut power = radius * (0.7 + w.rand_f32() * 0.6);
        loop {
            let k = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
            let c = cache.entry(k).or_insert_with(|| {
                let st = w.get_block(BlockPos::new(k.0, k.1, k.2));
                let mut r = resistance(st).unwrap_or(-0.3);
                if let (Some(cap), true) = (cap, r > 0.0) {
                    r = r.min(cap);
                }
                if spares_rails && r != -0.3 && carries_rails(w, BlockPos::new(k.0, k.1, k.2), st) {
                    r = 0.0;
                }
                Cell { resistance: (r + 0.3) * 0.3, out: k.1 < min_y || k.1 > max_y, air: blocks::is_air(st), explode: None, state: st }
            });
            if c.out {
                break;
            }
            power -= c.resistance;
            if power > 0.0 && c.explode.is_none() {
                let e = destroyable(c.state);
                c.explode = Some(e);
                if e && (fire || !c.air) {
                    out.push(BlockPos::new(k.0, k.1, k.2));
                }
            }
            power -= 0.225_000_01;
            for i in 0..3 {
                p[i] += inc[i];
            }
            if power <= 0.0 {
                break;
            }
        }
    }
    out
}

/// Cells of a [`Sight`] along an axis.
const SIDE: i32 = 32;
const CELLS: usize = (SIDE * SIDE * SIDE) as usize;
/// A ray loses at least 0.225 of its power, at most 1.3 of the radius, every 0.3 blocks. Up to this radius all
/// of them end inside a [`Sight`].
const FITS: f32 = 8.0;
/// What a ray loses with each step.
const FADE: f32 = 0.225_000_01;

/// What explosions need to know of a block state.
struct Toughness {
    /// Blast resistance, -0.3 for plain air.
    resistance: Vec<f32>,
    destroyable: Vec<bool>,
}

fn toughness() -> &'static Toughness {
    static T: OnceLock<Toughness> = OnceLock::new();
    T.get_or_init(|| {
        let states = 0..atomic_data::state_count() as u16;
        Toughness {
            resistance: states.clone().map(|s| resistance(s).unwrap_or(-0.3)).collect(),
            destroyable: states.map(destroyable).collect(),
        }
    })
}

/// The memory of a [`Sight`], used again by the next explosion on the thread.
struct Cells {
    /// What a ray loses in the cell, NaN where nobody looked yet and infinite outside the world.
    loss: Box<[f32]>,
    states: Box<[u16]>,
    known: Vec<u16>,
    /// A bit for each cell that a ray reached.
    hit: Box<[u64]>,
}

thread_local! {
    static SPARE: std::cell::Cell<Option<Cells>> = const { std::cell::Cell::new(None) };
}

/// Blocks around an explosion, each read once: its rays cross the same ones many times, and in a pile of TNT,
/// thousands of entities look at them.
pub struct Sight {
    center: [f64; 3],
    /// Lowest corner.
    from: [i32; 3],
    /// `None` only while dropping.
    cells: Option<Cells>,
    /// Limit of the resistance (`WitherSkull.getBlockExplosionResistance`).
    cap: Option<f32>,
    /// Rails and what they lie on stay whole and stop nothing (`MinecartTNT`).
    pub spares_rails: bool,
    /// Entities stacked on one spot see the same.
    last: Option<([f64; 6], f32)>,
}

impl Drop for Sight {
    fn drop(&mut self) {
        if let Some(mut c) = self.cells.take() {
            for i in c.known.drain(..) {
                c.loss[i as usize] = f32::NAN;
            }
            SPARE.set(Some(c));
        }
    }
}

impl Sight {
    /// `cap` limits the resistance seen by dangerous wither skulls.
    pub fn new(center: [f64; 3], cap: Option<f32>) -> Self {
        // One explosion can set off another before it is over. That one gets its own memory.
        let cells = SPARE.take().unwrap_or_else(|| Cells {
            loss: vec![f32::NAN; CELLS].into(),
            states: vec![0; CELLS].into(),
            known: Vec::new(),
            hit: vec![0; CELLS / 64].into(),
        });
        let from = center.map(|c| (c.floor() as i32).wrapping_sub(SIDE / 2));
        Sight { center, from, cells: Some(cells), cap, spares_rails: false, last: None }
    }

    fn cells(&mut self) -> &mut Cells {
        self.cells.as_mut().unwrap()
    }

    /// Reads the block of a cell.
    #[cold]
    #[inline(never)]
    fn look(&mut self, w: &TenantWorld, i: usize) {
        let d = [i as i32 >> 10, i as i32 >> 5 & 31, i as i32 & 31];
        let p = BlockPos::new(self.from[0] + d[0], self.from[1] + d[1], self.from[2] + d[2]);
        let st = w.get_block(p);
        let loss = if p.y < w.dimension.min_y() || p.y > w.dimension.max_y() {
            f32::INFINITY
        } else {
            let r = toughness().resistance.get(st as usize).copied().unwrap_or(-0.3);
            let r = self.cap.filter(|_| r > 0.0).map_or(r, |cap| r.min(cap));
            let r = if self.spares_rails && r != -0.3 && carries_rails(w, p, st) { 0.0 } else { r };
            (r + 0.3) * 0.3
        };
        let c = self.cells();
        (c.loss[i], c.states[i]) = (loss, st);
        c.known.push(i as u16);
    }

    fn state(&mut self, w: &TenantWorld, p: BlockPos) -> u16 {
        let d = [p.x.wrapping_sub(self.from[0]), p.y.wrapping_sub(self.from[1]), p.z.wrapping_sub(self.from[2])];
        if d.iter().any(|d| !(0..SIDE).contains(d)) {
            return w.get_block(p);
        }
        let i = (d[0] << 10 | d[1] << 5 | d[2]) as usize;
        if self.cells().loss[i].is_nan() {
            self.look(w, i);
        }
        self.cells().states[i]
    }

    /// `calculateExplodedPositions`, in the order of the cells.
    pub fn exploded_positions(&mut self, w: &mut TenantWorld, radius: f32, fire: bool) -> Vec<BlockPos> {
        let mut out = self.reached(w, radius, fire);
        if self.spares_rails {
            out.retain(|p| !carries_rails(w, *p, w.get_block(*p)));
        }
        out
    }

    fn reached(&mut self, w: &mut TenantWorld, radius: f32, fire: bool) -> Vec<BlockPos> {
        if radius > FITS {
            return far_exploded_positions(w, self.center, radius, fire, self.cap, self.spares_rails);
        }
        let mut power = [0.0f32; RAY_COUNT];
        for p in &mut power {
            *p = radius * (0.7 + w.rand_f32() * 0.6);
        }
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has AVX2.
            unsafe { self.trace_eight(w, &power, fire) };
            return self.take_hit(fire);
        }
        self.trace(w, &power);
        self.take_hit(fire)
    }

    /// Follows the rays one by one.
    fn trace(&mut self, w: &TenantWorld, power: &[f32; RAY_COUNT]) {
        let (from, center) = (self.from, self.center);
        for (inc, &power) in rays().iter().zip(power) {
            let (mut p, mut power) = (center, power);
            while power > 0.0 {
                let d = [0, 1, 2].map(|a| floor(p[a]).wrapping_sub(from[a]));
                let i = (d[0] << 10 | d[1] << 5 | d[2]) as usize % CELLS;
                if self.cells().loss[i].is_nan() {
                    self.look(w, i);
                }
                let c = self.cells();
                power -= c.loss[i];
                if power > 0.0 {
                    c.hit[i / 64] |= 1 << (i % 64);
                }
                power -= FADE;
                for a in 0..3 {
                    p[a] += inc[a];
                }
            }
        }
    }

    /// The same as [`Sight::trace`] for eight rays at a time.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn trace_eight(&mut self, w: &TenantWorld, power: &[f32; RAY_COUNT], fire: bool) {
        use std::arch::x86_64::*;
        let from = self.from.map(|v| _mm_set1_epi32(v));
        let start = self.center.map(|v| _mm256_set1_pd(v));
        let (zero, fade) = (_mm256_setzero_ps(), _mm256_set1_ps(FADE));
        let inside = _mm256_set1_epi32(CELLS as i32 - 1);
        // Plain air takes nothing and only matters to fire. Nothing is equal to NaN.
        let air = _mm256_set1_ps(if fire { f32::NAN } else { 0.0 });
        for (rays, power) in rays_by_eight().iter().zip(power.as_chunks::<8>().0) {
            // SAFETY: each half is four numbers.
            let inc = rays.each_ref().map(|a| unsafe { [_mm256_loadu_pd(a.as_ptr()), _mm256_loadu_pd(a[4..].as_ptr())] });
            let mut p = start.map(|v| [v, v]);
            // SAFETY: eight numbers.
            let mut power = unsafe { _mm256_loadu_ps(power.as_ptr()) };
            loop {
                let alive = _mm256_cmp_ps::<_CMP_GT_OQ>(power, zero);
                if _mm256_movemask_ps(alive) == 0 {
                    break;
                }
                let cell = |a: usize| {
                    let [lo, hi] = p[a].map(|v| _mm_sub_epi32(_mm256_cvttpd_epi32(_mm256_floor_pd(v)), from[a]));
                    _mm256_set_m128i(hi, lo)
                };
                let at = _mm256_or_si256(_mm256_slli_epi32::<10>(cell(0)), _mm256_slli_epi32::<5>(cell(1)));
                let at = _mm256_and_si256(_mm256_or_si256(at, cell(2)), inside);
                let mut index = [0i32; 8];
                // SAFETY: room for eight numbers.
                unsafe { _mm256_storeu_si256(index.as_mut_ptr().cast(), at) };
                // SAFETY: `inside` keeps the indices below the length, whatever the position is.
                let losses = |c: &Cells| unsafe { _mm256_i32gather_ps::<4>(c.loss.as_ptr(), at) };
                let mut loss = losses(self.cells());
                let new = _mm256_movemask_ps(_mm256_and_ps(_mm256_cmp_ps::<_CMP_UNORD_Q>(loss, loss), alive));
                if new != 0 {
                    for (k, &i) in index.iter().enumerate() {
                        if new >> k & 1 != 0 && self.cells().loss[i as usize].is_nan() {
                            self.look(w, i as usize);
                        }
                    }
                    loss = losses(self.cells());
                }
                power = _mm256_blendv_ps(power, _mm256_sub_ps(power, loss), alive);
                let reached = _mm256_cmp_ps::<_CMP_GT_OQ>(power, zero);
                let hit = _mm256_movemask_ps(_mm256_and_ps(reached, _mm256_cmp_ps::<_CMP_NEQ_UQ>(loss, air)));
                if hit != 0 {
                    let c = self.cells();
                    for (k, &i) in index.iter().enumerate() {
                        if hit >> k & 1 != 0 {
                            c.hit[i as usize / 64] |= 1 << (i % 64);
                        }
                    }
                }
                power = _mm256_sub_ps(power, fade);
                for (p, inc) in p.iter_mut().zip(&inc) {
                    *p = [_mm256_add_pd(p[0], inc[0]), _mm256_add_pd(p[1], inc[1])];
                }
            }
        }
    }

    /// The blocks that rays reached and break.
    fn take_hit(&mut self, fire: bool) -> Vec<BlockPos> {
        let (from, t) = (self.from, toughness());
        let c = self.cells();
        let mut out = Vec::new();
        for (n, bits) in c.hit.iter_mut().enumerate() {
            let mut bits = std::mem::take(bits);
            while bits != 0 {
                let i = n * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let st = c.states[i];
                if t.destroyable.get(st as usize).is_none_or(|d| *d) && (fire || !blocks::is_air(st)) {
                    let d = [i as i32 >> 10, i as i32 >> 5 & 31, i as i32 & 31];
                    out.push(BlockPos::new(from[0] + d[0], from[1] + d[1], from[2] + d[2]));
                }
            }
        }
        out
    }

    /// `getSeenFraction`: share of the target's box visible from the explosion center.
    pub fn seen(&mut self, w: &TenantWorld, bb: &Aabb) -> f32 {
        let (center, [a, b, c], [d, e, f]) = (self.center, bb.min, bb.max);
        let key = [a, b, c, d, e, f];
        if let Some((_, seen)) = self.last.filter(|l| l.0 == key) {
            return seen;
        }
        let seen = seen_fraction(bb, |from| clip_states(|p| self.state(w, p), from, center).is_none());
        self.last = Some((key, seen));
        seen
    }
}

fn seen_fraction(bb: &Aabb, mut sees: impl FnMut([f64; 3]) -> bool) -> f32 {
    let d = [bb.max[0] - bb.min[0], bb.max[1] - bb.min[1], bb.max[2] - bb.min[2]];
    let inc = [1.0 / (d[0] * 2.0 + 1.0), 1.0 / (d[1] * 2.0 + 1.0), 1.0 / (d[2] * 2.0 + 1.0)];
    let ox = (1.0 - (1.0 / inc[0]).floor() * inc[0]) * 0.5 + bb.min[0];
    let oz = (1.0 - (1.0 / inc[2]).floor() * inc[2]) * 0.5 + bb.min[2];
    let (mut total, mut missed) = (0, 0);
    let mut dx = 0.0;
    while dx <= 1.0 {
        let mut dy = 0.0;
        while dy <= 1.0 {
            let mut dz = 0.0;
            while dz <= 1.0 {
                total += 1;
                let from = [ox + dx * d[0], bb.min[1] + dy * d[1], oz + dz * d[2]];
                if sees(from) {
                    missed += 1;
                }
                dz += inc[2];
            }
            dy += inc[1];
        }
        dx += inc[0];
    }
    missed as f32 / total as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What entities see does not depend on who looked before.
    #[test]
    fn sight_is_what_the_world_says() {
        let interner = crate::section::SectionInterner::new();
        let mut w = TenantWorld::flat(7);
        let mut seed = 1u64;
        let mut rnd = move |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let states = [blocks::STONE, blocks::SAND, 11000, 4000, 8000];
        for _ in 0..900 {
            let p = BlockPos::new(rnd(24) as i32 - 12, 100 + rnd(24) as i32 - 12, rnd(24) as i32 - 12);
            w.set_block_with_events(p, states[rnd(5) as usize], 1, &interner);
        }
        let (mut some, mut all) = (0, 0);
        for _ in 0..40 {
            let mut at = |n: u64| rnd(n * 1000) as f64 / 1000.0 - n as f64 / 2.0;
            let center = [at(8), 100.0 + at(8), at(8)];
            let mut sight = Sight::new(center, None);
            for size in [0.25, 0.98, 4.0] {
                for _ in 0..20 {
                    let bb = Aabb::of_entity(center[0] + at(14), center[1] + at(14), center[2] + at(14), size, size);
                    let plain = seen_fraction(&bb, |from| crate::physics::clip_blocks(&w, from, center).is_none());
                    assert_eq!(sight.seen(&w, &bb), plain);
                    some += (plain > 0.0 && plain < 1.0) as i32;
                    all += (plain == 1.0) as i32;
                }
            }
        }
        assert!(some > 100 && all > 10, "{some} {all}");
    }

    /// One by one, by eight and through the map, rays break the same blocks with the same dice.
    #[test]
    fn rays_agree() {
        let interner = crate::section::SectionInterner::new();
        let mut w = TenantWorld::flat(7);
        let names = ["stone", "dirt", "tnt", "oak_slab", "water", "obsidian", "bedrock", "short_grass", "cave_air", "rail"];
        let states = names.map(|n| atomic_data::default_state_by_name(n).unwrap());
        let sorted = |mut v: Vec<BlockPos>| {
            v.sort_unstable_by_key(|p| (p.x, p.y, p.z));
            v
        };
        let mut broken = 0;
        // full of blocks, then with more and more holes
        for (round, holes) in [0, 1, 4, 30].into_iter().enumerate() {
            for (x, y, z) in (-16..16).flat_map(|x| (280..=319).flat_map(move |y| (-16..16).map(move |z| (x, y, z)))) {
                let k = w.rand_int(states.len() as u32 + holes * 9) as usize;
                let st = states.get(k).copied().unwrap_or(blocks::AIR);
                w.set_block_raw(BlockPos::new(x, y, z), st, &interner);
            }
            for n in 0..60u32 {
                let at = |w: &mut TenantWorld, low: f64, n: f64| low + w.rand_f64() * n;
                // on whole numbers too, and near the top of the world
                let mut center = [at(&mut w, -8.0, 16.0), at(&mut w, 290.0, 34.0), at(&mut w, -8.0, 16.0)];
                if n % 5 == 0 {
                    center = center.map(f64::floor);
                }
                let radius = [0.0, 1.0, 2.5, 4.0, 4.0, 5.0, 6.0, FITS][n as usize % 8];
                let (fire, cap) = (n % 3 == 0, (n % 4 == 0).then_some(0.8));
                let dice = w.rng;
                let spares_rails = n % 2 == 1;
                let mut want = far_exploded_positions(&mut w, center, radius, fire, cap, spares_rails);
                let after = w.rng;
                w.rng = dice;
                let mut sight = Sight::new(center, cap);
                sight.spares_rails = spares_rails;
                let got = sight.exploded_positions(&mut w, radius, fire);
                assert_eq!(w.rng, after);
                w.rng = dice;
                let power = std::array::from_fn(|_| radius * (0.7 + w.rand_f32() * 0.6));
                sight.trace(&w, &power);
                let mut traced = sight.take_hit(fire);
                for l in [&mut want, &mut traced] {
                    l.retain(|p| !spares_rails || !carries_rails(&w, *p, w.get_block(*p)));
                }
                assert_eq!(got, traced, "round {round}, explosion {n}");
                assert_eq!(got, sorted(want), "round {round}, explosion {n}");
                broken += got.len();
            }
        }
        assert!(broken > 10_000, "{broken}");
    }

    /// An explosion inside another one does not get its memory, and nothing is left for the next.
    #[test]
    fn sights_do_not_mix() {
        let interner = crate::section::SectionInterner::new();
        let mut w = TenantWorld::flat(7);
        let (p, center) = (BlockPos::new(0, 100, 0), [0.5, 100.5, 0.5]);
        w.set_block_raw(p, blocks::STONE, &interner);
        let mut a = Sight::new(center, None);
        assert_eq!(a.state(&w, p), blocks::STONE);
        w.set_block_raw(p, blocks::SAND, &interner);
        assert_eq!(Sight::new(center, None).state(&w, p), blocks::SAND);
        assert_eq!(a.state(&w, p), blocks::STONE);
        drop(a);
        assert_eq!(Sight::new(center, None).state(&w, p), blocks::SAND);
    }

    #[test]
    fn ray_shell() {
        assert_eq!(rays().len(), RAY_COUNT);
    }
}

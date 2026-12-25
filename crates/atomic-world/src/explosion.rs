//! `ServerExplosion` block and exposure math: the 1352 rays of `calculateExplodedPositions`
//! and `getSeenFraction`.

use std::sync::OnceLock;

use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;

use crate::blocks;
use crate::fluids::Fluid;
use crate::overlay::TenantWorld;
use crate::physics::{Aabb, clip_blocks};

/// Ray increments (0.3 long) through the shell of a 16³ grid.
fn rays() -> &'static [[f64; 3]] {
    static RAYS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
    RAYS.get_or_init(|| {
        let mut v = Vec::with_capacity(1352);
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
        "barrier"
            | "bedrock"
            | "end_portal_frame"
            | "end_portal"
            | "end_gateway"
            | "command_block"
            | "repeating_command_block"
            | "chain_command_block"
            | "structure_block"
            | "jigsaw"
            | "moving_piston"
            | "piston_head"
    ) || atomic_data::block_def_for_state(st).name == "piston_head"
}

/// `calculateExplodedPositions`; `cap` limits the resistance seen by dangerous wither skulls
/// (`WitherSkull.getBlockExplosionResistance`).
pub fn exploded_positions(
    w: &mut TenantWorld,
    center: [f64; 3],
    radius: f32,
    fire: bool,
    cap: Option<f32>,
) -> Vec<BlockPos> {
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
            let k = (
                p[0].floor() as i32,
                p[1].floor() as i32,
                p[2].floor() as i32,
            );
            let c = cache.entry(k).or_insert_with(|| {
                let st = w.get_block(BlockPos::new(k.0, k.1, k.2));
                let mut r = resistance(st).unwrap_or(-0.3);
                if let (Some(cap), true) = (cap, r > 0.0) {
                    r = r.min(cap);
                }
                Cell {
                    resistance: (r + 0.3) * 0.3,
                    out: k.1 < min_y || k.1 > max_y,
                    air: blocks::is_air(st),
                    explode: None,
                    state: st,
                }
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

/// `getSeenFraction`: share of the target's box visible from the explosion center.
pub fn seen_fraction(w: &TenantWorld, center: [f64; 3], bb: &Aabb) -> f32 {
    let d = [
        bb.max[0] - bb.min[0],
        bb.max[1] - bb.min[1],
        bb.max[2] - bb.min[2],
    ];
    let inc = [
        1.0 / (d[0] * 2.0 + 1.0),
        1.0 / (d[1] * 2.0 + 1.0),
        1.0 / (d[2] * 2.0 + 1.0),
    ];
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
                if clip_blocks(w, from, center).is_none() {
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

    #[test]
    fn ray_shell() {
        assert_eq!(rays().len(), 1352);
    }
}

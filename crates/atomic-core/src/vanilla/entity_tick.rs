//! Vanilla per-entity physics ticks (`ItemEntity.tick`, shared `Entity.move` handling).

use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{collide, fluid_push, friction_below, Aabb};
use atomic_world::Dimension;

use crate::mob_ai::DroppedItemEntity;

pub const WATER_PUSH: f64 = 0.014;

pub fn lava_push(dim: Dimension) -> f64 {
    if dim == Dimension::TheNether { 0.007 } else { 0.002_333_333_333_333_333_5 }
}

/// Result of an `Entity.move` call.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveResult {
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
}

fn block_at(world: &TenantWorld, x: f64, y: f64, z: f64) -> u16 {
    world.get_block(BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32))
}

fn block_name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

/// `Entity.getBlockSpeedFactor()` (soul sand / honey slow horizontal motion).
fn block_speed_factor(world: &TenantWorld, x: f64, y: f64, z: f64) -> f64 {
    let f = |st: u16| match block_name(st) {
        "soul_sand" | "honey_block" => 0.4,
        _ => 1.0,
    };
    let here = f(block_at(world, x, y, z));
    if here != 1.0 {
        return here;
    }
    f(world.get_block(BlockPos::new(x.floor() as i32, (y - 0.500_000_1).floor() as i32, z.floor() as i32)))
}

/// `Entity.move(SELF, movement)` for non-living entities (no step-up). Updates position and
/// velocity (collision stops, fall-on handling, block speed factor).
pub fn entity_move(
    world: &TenantWorld,
    pos: &mut [f64; 3],
    vel: &mut [f64; 3],
    dims: (f64, f64),
    living: bool,
) -> MoveResult {
    let movement = *vel;
    let bb = Aabb::of_entity(pos[0], pos[1], pos[2], dims.0, dims.1);
    let v = collide(world, &bb, movement);
    let d2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let m2 = movement[0] * movement[0] + movement[1] * movement[1] + movement[2] * movement[2];
    if d2 > 1.0e-7 || m2 - d2 < 1.0e-7 {
        pos[0] += v[0];
        pos[1] += v[1];
        pos[2] += v[2];
    }
    let hx = (movement[0] - v[0]).abs() > 1.0e-5;
    let hz = (movement[2] - v[2]).abs() > 1.0e-5;
    let vert = movement[1] != v[1];
    let on_ground = vert && movement[1] < 0.0;
    if hx {
        vel[0] = 0.0;
    }
    if hz {
        vel[2] = 0.0;
    }
    if vert {
        // Block.updateEntityMovementAfterFallOn (block at getOnPosLegacy: y - 0.2)
        let on = block_at(world, pos[0], pos[1] - 0.2, pos[2]);
        match block_name(on) {
            "slime_block" if vel[1] < 0.0 => vel[1] = -vel[1] * if living { 1.0 } else { 0.8 },
            n if n.ends_with("_bed") && vel[1] < 0.0 => vel[1] = -vel[1] * 0.66 * if living { 1.0 } else { 0.8 },
            _ => vel[1] = 0.0,
        }
    }
    let sf = block_speed_factor(world, pos[0], pos[1], pos[2]);
    vel[0] *= sf;
    vel[2] *= sf;
    MoveResult { on_ground, horizontal_collision: hx || hz, vertical_collision: vert }
}

/// `Entity.applyEffectsFromBlocks` subset: bubble columns push vertically.
pub fn apply_block_effects(world: &TenantWorld, pos: &[f64; 3], vel: &mut [f64; 3], dims: (f64, f64)) {
    let bb = Aabb::of_entity(pos[0], pos[1], pos[2], dims.0, dims.1).deflate(1.0e-5);
    for x in bb.min[0].floor() as i32..=bb.max[0].floor() as i32 {
        for y in bb.min[1].floor() as i32..=bb.max[1].floor() as i32 {
            for z in bb.min[2].floor() as i32..=bb.max[2].floor() as i32 {
                let st = world.get_block(BlockPos::new(x, y, z));
                if !blocks::is_bubble_column(st) {
                    continue;
                }
                let drag = st == blocks::BUBBLE_COLUMN_DOWN;
                let above_air = blocks::is_air(world.get_block(BlockPos::new(x, y + 1, z)));
                vel[1] = match (above_air, drag) {
                    (true, true) => (vel[1] - 0.03).max(-0.9),
                    (true, false) => (vel[1] + 0.1).min(1.8),
                    (false, true) => (vel[1] - 0.03).max(-0.3),
                    (false, false) => (vel[1] + 0.06).min(0.7),
                };
            }
        }
    }
}

/// `Entity.updateInWaterStateAndDoFluidPushing` for an item (water then lava).
fn item_fluids(world: &TenantWorld, dim: Dimension, it: &mut DroppedItemEntity) {
    let bb = Aabb::of_entity(it.x, it.y, it.z, 0.25, 0.25);
    let mut v = [it.vx, it.vy, it.vz];
    let w = fluid_push(world, &bb, &mut v, true, WATER_PUSH, true, false);
    let l = fluid_push(world, &bb, &mut v, false, lava_push(dim), true, false);
    it.in_water = w.touching;
    it.water_h = w.height;
    it.lava_h = l.height;
    it.vx = v[0];
    it.vy = v[1];
    it.vz = v[2];
}

/// Vanilla `ItemEntity.tick` physics. Returns `true` if the item moved this tick.
pub fn tick_item(world: &TenantWorld, it: &mut DroppedItemEntity, no_gravity: bool) -> bool {
    let dim = it.dimension;
    it.tick_count = it.tick_count.wrapping_add(1);
    // Entity.baseTick -> updateInWaterStateAndDoFluidPushing
    item_fluids(world, dim, it);
    if it.pickup_delay > 0 && it.pickup_delay != 32767 {
        it.pickup_delay -= 1;
    }
    if it.in_water && it.water_h > 0.1 {
        it.vx *= 0.99;
        it.vy += if it.vy < 0.06 { 5.0e-4 } else { 0.0 };
        it.vz *= 0.99;
    } else if it.lava_h > 0.1 {
        it.vx *= 0.95;
        it.vy += if it.vy < 0.06 { 5.0e-4 } else { 0.0 };
        it.vz *= 0.95;
    } else if !no_gravity {
        it.vy -= 0.04;
    }
    let start = (it.x, it.y, it.z);
    let h2 = it.vx * it.vx + it.vz * it.vz;
    if !it.on_ground || h2 > 1.0e-5 || (it.tick_count as i64 + it.entity_id as i64) % 4 == 0 {
        let mut pos = [it.x, it.y, it.z];
        let mut vel = [it.vx, it.vy, it.vz];
        let r = entity_move(world, &mut pos, &mut vel, (0.25, 0.25), false);
        apply_block_effects(world, &pos, &mut vel, (0.25, 0.25));
        it.on_ground = r.on_ground;
        // `float f = 0.98F` / `getFriction() * 0.98F`, widened to double; Y drag is the double 0.98.
        let f: f32 = if it.on_ground { friction_below(world, pos[0], pos[1], pos[2]) * 0.98f32 } else { 0.98f32 };
        vel[0] *= f as f64;
        vel[1] *= 0.98;
        vel[2] *= f as f64;
        if it.on_ground && vel[1] < 0.0 {
            vel[1] *= -0.5;
        }
        it.x = pos[0];
        it.y = pos[1];
        it.z = pos[2];
        it.vx = vel[0];
        it.vy = vel[1];
        it.vz = vel[2];
    }
    // second fluid update at the end of ItemEntity.tick
    item_fluids(world, dim, it);
    (it.x, it.y, it.z) != start
}

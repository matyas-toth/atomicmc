//! Boat and minecart simulation: `AbstractBoat.tick` / `floatBoat` and `AbstractMinecart` with
//! `OldMinecartBehavior`.

use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::fluids::{self, Fluid};
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, fluid_push, Aabb};
use atomic_world::rails::is_rail;
use atomic_world::Dimension;

use super::entity_tick::{apply_block_effects, entity_move, lava_push};
use crate::mob_ai::{VehicleEntity, VehicleKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoatStatus {
    #[default]
    None,
    InWater,
    UnderWater,
    UnderFlowingWater,
    OnLand,
    InAir,
}

/// Simulation state of a vehicle besides position and motion.
#[derive(Debug, Clone, Copy, Default)]
pub struct VehiclePhys {
    /// `moveDist` and `nextStep`
    pub dist: f32,
    pub next_step: f32,
    /// `DATA_ID_PADDLE_LEFT`, `DATA_ID_PADDLE_RIGHT`
    pub paddles: [bool; 2],
    /// When its command last ran.
    pub last_activated: i64,
    pub on_ground: bool,
    pub in_water: bool,
    pub status: BoatStatus,
    pub water_level: f64,
    pub land_friction: f32,
    pub last_yd: f64,
    pub out_of_control: u8,
    pub bubble_time: u8,
    pub bubble_down: bool,
    pub flipped: bool,
    pub collided: bool,
    /// `MinecartFurnace`: ticks of fuel left and the way it pushes.
    pub no_gravity: bool,
    /// `hurtTime`, `hurtDir` below zero, `damage`
    pub hurt_time: i32,
    pub hurt_side: bool,
    pub damage: f32,
    pub fuel: i32,
    pub push: [f64; 2],
}

/// What the server must do after a vehicle tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct VehicleStep {
    pub eject: bool,
    /// A rail under the cart whose state depends on it (detector rail).
    pub detector: Option<BlockPos>,
    /// A TNT minecart on a powered activator rail.
    pub prime: bool,
    /// A command block minecart on one.
    pub commands: bool,
}

const BOAT: (f64, f64) = (1.375, 0.5625);
const CART: (f64, f64) = (0.98, 0.7);

fn water_height(w: &TenantWorld, p: BlockPos) -> Option<(f32, bool)> {
    let f = Fluid::of(w.get_block(p));
    if f.kind != fluids::WATER {
        return None;
    }
    let above = Fluid::of(w.get_block(BlockPos::new(p.x, p.y + 1, p.z)));
    Some((if above.kind == fluids::WATER { 1.0 } else { f.own_height() }, f.source))
}

fn floor(v: f64) -> i32 {
    v.floor() as i32
}

fn ceil(v: f64) -> i32 {
    v.ceil() as i32
}

fn boat_box(v: &VehicleEntity) -> Aabb {
    Aabb::of_entity(v.x, v.y, v.z, BOAT.0, BOAT.1)
}

/// `AbstractBoat.getStatus`.
fn boat_status(w: &TenantWorld, v: &mut VehicleEntity) -> BoatStatus {
    let b = boat_box(v);
    // isUnderwater
    let d = b.max[1] + 0.001;
    let mut under = false;
    for x in floor(b.min[0])..ceil(b.max[0]) {
        for y in floor(b.max[1])..ceil(d) {
            for z in floor(b.min[2])..ceil(b.max[2]) {
                if let Some((h, source)) = water_height(w, BlockPos::new(x, y, z)) {
                    if d < (y as f32 + h) as f64 {
                        if !source {
                            v.phys.water_level = b.max[1];
                            return BoatStatus::UnderFlowingWater;
                        }
                        under = true;
                    }
                }
            }
        }
    }
    if under {
        v.phys.water_level = b.max[1];
        return BoatStatus::UnderWater;
    }
    // checkInWater
    v.phys.water_level = -f64::MAX;
    let mut inside = false;
    for x in floor(b.min[0])..ceil(b.max[0]) {
        for y in floor(b.min[1])..ceil(b.min[1] + 0.001) {
            for z in floor(b.min[2])..ceil(b.max[2]) {
                if let Some((h, _)) = water_height(w, BlockPos::new(x, y, z)) {
                    let f = (y as f32 + h) as f64;
                    v.phys.water_level = v.phys.water_level.max(f);
                    inside |= b.min[1] < f;
                }
            }
        }
    }
    if inside {
        return BoatStatus::InWater;
    }
    let f = ground_friction(w, &b);
    if f > 0.0 {
        v.phys.land_friction = f;
        BoatStatus::OnLand
    } else {
        BoatStatus::InAir
    }
}

/// `getGroundFriction`: average friction of the blocks touched just below the hull.
fn ground_friction(w: &TenantWorld, b: &Aabb) -> f32 {
    let q = Aabb { min: [b.min[0], b.min[1] - 0.001, b.min[2]], max: [b.max[0], b.min[1], b.max[2]] };
    let (x0, x1) = (floor(q.min[0]) - 1, ceil(q.max[0]) + 1);
    let (y0, y1) = (floor(q.min[1]) - 1, ceil(q.max[1]) + 1);
    let (z0, z1) = (floor(q.min[2]) - 1, ceil(q.max[2]) + 1);
    let (mut sum, mut n) = (0.0f32, 0);
    for x in x0..x1 {
        for z in z0..z1 {
            let edge = (x == x0 || x == x1 - 1) as i32 + (z == z0 || z == z1 - 1) as i32;
            if edge == 2 {
                continue;
            }
            for y in y0..y1 {
                if edge > 0 && (y == y0 || y == y1 - 1) {
                    continue;
                }
                let st = w.get_block(BlockPos::new(x, y, z));
                let def = atomic_data::block_def_for_state(st);
                if def.name == "lily_pad" {
                    continue;
                }
                let hit = atomic_data::collision_boxes(st).iter().any(|c| {
                    let cb = Aabb {
                        min: [x as f64 + c[0], y as f64 + c[1], z as f64 + c[2]],
                        max: [x as f64 + c[3], y as f64 + c[4], z as f64 + c[5]],
                    };
                    cb.intersects(&q)
                });
                if hit {
                    sum += def.slipperiness;
                    n += 1;
                }
            }
        }
    }
    if n == 0 {
        0.0
    } else {
        sum / n as f32
    }
}

fn water_level_above(w: &TenantWorld, v: &VehicleEntity) -> f32 {
    let b = boat_box(v);
    let top = ceil(b.max[1] - v.phys.last_yd);
    'layers: for y in floor(b.max[1])..top {
        let mut f = 0.0f32;
        for x in floor(b.min[0])..ceil(b.max[0]) {
            for z in floor(b.min[2])..ceil(b.max[2]) {
                if let Some((h, _)) = water_height(w, BlockPos::new(x, y, z)) {
                    f = f.max(h);
                }
                if f >= 1.0 {
                    continue 'layers;
                }
            }
        }
        return y as f32 + f;
    }
    (top + 1) as f32
}

fn no_collision(w: &TenantWorld, b: &Aabb) -> bool {
    !block_collisions(w, b).iter().any(|c| c.intersects(b))
}

/// `AbstractBoat.tick` for a boat the server simulates (no player at the oars).
pub fn tick_boat(w: &TenantWorld, v: &mut VehicleEntity) -> VehicleStep {
    let mut step = VehicleStep::default();
    let old = v.phys.status;
    let mut status = boat_status(w, v);
    if matches!(status, BoatStatus::UnderWater | BoatStatus::UnderFlowingWater) {
        v.phys.out_of_control = v.phys.out_of_control.saturating_add(1);
    } else {
        v.phys.out_of_control = 0;
    }
    step.eject = v.phys.out_of_control >= 60;
    // Entity.baseTick: water and lava currents
    let mut vel = [v.vx, v.vy, v.vz];
    let bb = boat_box(v).deflate(0.001);
    fluid_push(w, &bb, &mut vel, true, 0.014, true, false);
    fluid_push(w, &bb, &mut vel, false, lava_push(v.dimension), true, false);
    // floatBoat
    let mut pos = [v.x, v.y, v.z];
    if old == BoatStatus::InAir && !matches!(status, BoatStatus::InAir | BoatStatus::OnLand) {
        v.phys.water_level = v.y + BOAT.1;
        let d = water_level_above(w, v) as f64 - BOAT.1 as f32 as f64 + 0.101;
        let target = Aabb::of_entity(v.x, d, v.z, BOAT.0, BOAT.1);
        if no_collision(w, &target) {
            let mut mv = [0.0, d - v.y, 0.0];
            entity_move(w, &mut pos, &mut mv, BOAT, false);
            vel[1] = 0.0;
            v.phys.last_yd = 0.0;
        }
        status = BoatStatus::InWater;
    } else {
        let mut dy = if v.phys.no_gravity { 0.0 } else { -0.04 };
        let mut lift = 0.0;
        let mut f = 0.05f32;
        match status {
            BoatStatus::InWater => {
                lift = (v.phys.water_level - v.y) / BOAT.1 as f32 as f64;
                f = 0.9;
            }
            BoatStatus::UnderFlowingWater => {
                dy = -7.0e-4;
                f = 0.9;
            }
            BoatStatus::UnderWater => {
                lift = 0.01f32 as f64;
                f = 0.45;
            }
            BoatStatus::InAir => f = 0.9,
            BoatStatus::OnLand => f = v.phys.land_friction,
            BoatStatus::None => {}
        }
        vel = [vel[0] * f as f64, vel[1] + dy, vel[2] * f as f64];
        if lift > 0.0 {
            vel[1] = (vel[1] + lift * (0.04 / 0.65)) * 0.75;
        }
    }
    v.phys.status = status;
    let r = entity_move(w, &mut pos, &mut vel, BOAT, false);
    v.phys.on_ground = r.on_ground;
    v.phys.last_yd = vel[1];
    boat_bubbles(w, v, &pos, &mut vel, &mut step);
    apply_block_effects(w, &pos, &mut vel, BOAT);
    (v.x, v.y, v.z) = (pos[0], pos[1], pos[2]);
    (v.vx, v.vy, v.vz) = (vel[0], vel[1], vel[2]);
    step
}

/// `onAboveBubbleColumn` + `tickBubbleColumn`.
fn boat_bubbles(w: &TenantWorld, v: &mut VehicleEntity, pos: &[f64; 3], vel: &mut [f64; 3], step: &mut VehicleStep) {
    let b = Aabb::of_entity(pos[0], pos[1], pos[2], BOAT.0, BOAT.1);
    let mut above = false;
    for x in floor(b.min[0])..ceil(b.max[0]) {
        for y in floor(b.min[1])..ceil(b.max[1]) {
            for z in floor(b.min[2])..ceil(b.max[2]) {
                let st = w.get_block(BlockPos::new(x, y, z));
                if blocks::is_bubble_column(st) && blocks::is_air(w.get_block(BlockPos::new(x, y + 1, z))) {
                    above = true;
                    v.phys.bubble_down = atomic_data::block_state::get_property(st, "drag") == Some("true");
                }
            }
        }
    }
    if !above {
        v.phys.bubble_time = 0;
        return;
    }
    if v.phys.bubble_time == 0 {
        v.phys.bubble_time = 60;
    }
    v.phys.bubble_time -= 1;
    if v.phys.bubble_time == 0 {
        if v.phys.bubble_down {
            vel[1] -= 0.7;
            step.eject = true;
        } else {
            vel[1] = if v.passenger_eid.is_some() { 2.7 } else { 0.6 };
        }
    }
}

/// `AbstractMinecart.EXITS`.
fn exits(shape: &str) -> ([i32; 3], [i32; 3]) {
    let (w, e, n, s) = ([-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1]);
    let down = |mut v: [i32; 3]| {
        v[1] = -1;
        v
    };
    match shape {
        "north_south" => (n, s),
        "east_west" => (w, e),
        "ascending_east" => (down(w), e),
        "ascending_west" => (w, down(e)),
        "ascending_north" => (n, down(s)),
        "ascending_south" => (down(n), s),
        "south_east" => (s, e),
        "south_west" => (s, w),
        "north_west" => (n, w),
        _ => (n, e),
    }
}

fn rail_shape(st: u16) -> &'static str {
    atomic_data::block_state::get_property(st, "shape").unwrap_or("north_south")
}

/// `getCurrentBlockPosOrRailBelow`.
fn rail_pos(w: &TenantWorld, x: f64, y: f64, z: f64) -> BlockPos {
    let p = BlockPos::new(floor(x), floor(y), floor(z));
    let below = BlockPos::new(p.x, p.y - 1, p.z);
    if is_rail(w.get_block(below)) {
        below
    } else {
        p
    }
}

/// `OldMinecartBehavior.getPos`: the point on the track nearest to a position.
fn track_pos(w: &TenantWorld, x: f64, y: f64, z: f64) -> Option<[f64; 3]> {
    let p = rail_pos(w, x, y, z);
    let st = w.get_block(p);
    if !is_rail(st) {
        return None;
    }
    let (a, b) = exits(rail_shape(st));
    let at = |v: [i32; 3]| {
        [p.x as f64 + 0.5 + v[0] as f64 * 0.5, p.y as f64 + 0.0625 + v[1] as f64 * 0.5, p.z as f64 + 0.5 + v[2] as f64 * 0.5]
    };
    let (d, d3) = (at(a), at(b));
    let d6 = d3[0] - d[0];
    let d7 = (d3[1] - d[1]) * 2.0;
    let d8 = d3[2] - d[2];
    let t = if d6 == 0.0 {
        z - p.z as f64
    } else if d8 == 0.0 {
        x - p.x as f64
    } else {
        ((x - d[0]) * d6 + (z - d[2]) * d8) * 2.0
    };
    let mut y = d[1] + d7 * t;
    if d7 < 0.0 {
        y += 1.0;
    } else if d7 > 0.0 {
        y += 0.5;
    }
    Some([d[0] + d6 * t, y, d[2] + d8 * t])
}

fn hdist(v: &[f64; 3]) -> f64 {
    (v[0] * v[0] + v[2] * v[2]).sqrt()
}

/// `OldMinecartBehavior.moveAlongTrack`.
fn move_along_track(w: &TenantWorld, v: &mut VehicleEntity, pos: &mut [f64; 3], vel: &mut [f64; 3], max_speed: f64) {
    let rp = rail_pos(w, pos[0], pos[1], pos[2]);
    let st = w.get_block(rp);
    let start = track_pos(w, pos[0], pos[1], pos[2]);
    let mut y = rp.y as f64;
    let powered_rail = atomic_data::block_def_for_state(st).name == "powered_rail";
    let on = atomic_data::block_state::get_property(st, "powered") == Some("true");
    let (boost, brake) = (powered_rail && on, powered_rail && !on);
    let slope = if v.phys.in_water { 0.0078125 * 0.2 } else { 0.0078125 };
    let shape = rail_shape(st);
    match shape {
        "ascending_east" => vel[0] -= slope,
        "ascending_west" => vel[0] += slope,
        "ascending_north" => vel[2] += slope,
        "ascending_south" => vel[2] -= slope,
        _ => {}
    }
    if shape.starts_with("ascending") {
        y += 1.0;
    }
    let (a, b) = exits(shape);
    let mut d1 = (b[0] - a[0]) as f64;
    let mut d2 = (b[2] - a[2]) as f64;
    let len = (d1 * d1 + d2 * d2).sqrt();
    if vel[0] * d1 + vel[2] * d2 < 0.0 {
        d1 = -d1;
        d2 = -d2;
    }
    let speed = hdist(vel).min(2.0);
    vel[0] = speed * d1 / len;
    vel[2] = speed * d2 / len;
    if brake {
        if hdist(vel) < 0.03 {
            *vel = [0.0; 3];
        } else {
            *vel = [vel[0] * 0.5, 0.0, vel[2] * 0.5];
        }
    }
    let d5 = rp.x as f64 + 0.5 + a[0] as f64 * 0.5;
    let d6 = rp.z as f64 + 0.5 + a[2] as f64 * 0.5;
    let d7 = rp.x as f64 + 0.5 + b[0] as f64 * 0.5;
    let d8 = rp.z as f64 + 0.5 + b[2] as f64 * 0.5;
    let (dx, dz) = (d7 - d5, d8 - d6);
    let t = if dx == 0.0 {
        pos[2] - rp.z as f64
    } else if dz == 0.0 {
        pos[0] - rp.x as f64
    } else {
        ((pos[0] - d5) * dx + (pos[2] - d6) * dz) * 2.0
    };
    *pos = [d5 + dx * t, y, d6 + dz * t];
    let k = if v.passenger_eid.is_some() { 0.75 } else { 1.0 };
    let want = [(k * vel[0]).clamp(-max_speed, max_speed), 0.0, (k * vel[2]).clamp(-max_speed, max_speed)];
    // Entity.move with its own movement vector: collisions zero the real motion's components
    let mut mv = want;
    entity_move(w, pos, &mut mv, CART, false);
    if mv[0] == 0.0 && want[0] != 0.0 {
        vel[0] = 0.0;
    }
    if mv[2] == 0.0 && want[2] != 0.0 {
        vel[2] = 0.0;
    }
    for e in [a, b] {
        if e[1] != 0 && floor(pos[0]) - rp.x == e[0] && floor(pos[2]) - rp.z == e[2] {
            pos[1] += e[1] as f64;
            break;
        }
    }
    // applyNaturalSlowdown
    let slow = if v.passenger_eid.is_none() { 0.96 } else { 0.997 };
    if v.kind == VehicleKind::FurnaceMinecart {
        let [px, pz] = v.phys.push;
        let len = (px * px + pz * pz).sqrt();
        if len * len > 1.0e-7 {
            let h2 = vel[0] * vel[0] + vel[2] * vel[2];
            if len * len > 1.0e-4 && h2 > 0.001 {
                // The push turns the way it goes
                let k = (px * vel[0] + pz * vel[2]) / h2;
                let (x, z) = (vel[0] * k, vel[2] * k);
                let l = (x * x + z * z).sqrt();
                v.phys.push = if l < 1.0e-5 { [0.0; 2] } else { [x / l * len, z / l * len] };
            }
            let s = if v.phys.in_water { 0.1 } else { 1.0 };
            *vel = [(vel[0] * 0.8 + v.phys.push[0]) * s, 0.0, (vel[2] * 0.8 + v.phys.push[1]) * s];
        } else {
            *vel = [vel[0] * 0.98, 0.0, vel[2] * 0.98];
        }
    }
    *vel = [vel[0] * slow, 0.0, vel[2] * slow];
    if v.phys.in_water {
        let s = 0.95f32 as f64;
        *vel = [vel[0] * s, vel[1] * s, vel[2] * s];
    }
    if let (Some(p1), Some(p0)) = (track_pos(w, pos[0], pos[1], pos[2]), start) {
        let d12 = (p0[1] - p1[1]) * 0.05;
        let h = hdist(vel);
        if h > 0.0 {
            let s = (h + d12) / h;
            vel[0] *= s;
            vel[2] *= s;
        }
        pos[1] = p1[1];
    }
    let (fx, fz) = (floor(pos[0]), floor(pos[2]));
    if fx != rp.x || fz != rp.z {
        let h = hdist(vel);
        vel[0] = h * (fx - rp.x) as f64;
        vel[2] = h * (fz - rp.z) as f64;
    }
    if boost {
        let h = hdist(vel);
        if h > 0.01 {
            vel[0] += vel[0] / h * 0.06;
            vel[2] += vel[2] / h * 0.06;
        } else {
            let solid = |x: i32, z: i32| atomic_world::vredstone::is_conductor(w.get_block(BlockPos::new(rp.x + x, rp.y, rp.z + z)));
            if shape == "east_west" {
                if solid(-1, 0) {
                    vel[0] = 0.02;
                } else if solid(1, 0) {
                    vel[0] = -0.02;
                }
            } else if shape == "north_south" {
                if solid(0, -1) {
                    vel[2] = 0.02;
                } else if solid(0, 1) {
                    vel[2] = -0.02;
                }
            }
        }
    }
}

/// `AbstractMinecart.tick`.
pub fn tick_minecart(w: &TenantWorld, v: &mut VehicleEntity) -> VehicleStep {
    let mut step = VehicleStep::default();
    let mut pos = [v.x, v.y, v.z];
    let mut vel = [v.vx, v.vy, v.vz];
    vel[1] -= if v.phys.no_gravity { 0.0 } else if v.phys.in_water { 0.005 } else { 0.04 };
    let max = if v.phys.in_water { 0.2 } else { 0.4 };
    let furnace = v.kind == VehicleKind::FurnaceMinecart;
    let max = if furnace { max * if v.phys.in_water { 0.75 } else { 0.5 } } else { max };
    if furnace {
        v.phys.fuel = (v.phys.fuel - 1).max(0);
    }
    let rp = rail_pos(w, pos[0], pos[1], pos[2]);
    let st = w.get_block(rp);
    if is_rail(st) {
        move_along_track(w, v, &mut pos, &mut vel, max);
        let name = atomic_data::block_def_for_state(st).name;
        if name == "activator_rail" && v.kind == VehicleKind::Minecart {
            step.eject = atomic_data::block_state::get_property(st, "powered") == Some("true");
        }
        if name == "activator_rail" && v.kind == VehicleKind::TntMinecart {
            step.prime = atomic_data::block_state::get_property(st, "powered") == Some("true");
        }
        if name == "activator_rail" && v.kind == VehicleKind::CommandMinecart {
            step.commands = atomic_data::block_state::get_property(st, "powered") == Some("true");
        }
    } else {
        // comeOffTrack
        vel = [vel[0].clamp(-max, max), vel[1], vel[2].clamp(-max, max)];
        if v.phys.on_ground {
            vel = [vel[0] * 0.5, vel[1] * 0.5, vel[2] * 0.5];
        }
        let r = entity_move(w, &mut pos, &mut vel, CART, false);
        v.phys.on_ground = r.on_ground;
        v.phys.collided = r.horizontal_collision;
        if !r.on_ground {
            vel = [vel[0] * 0.95, vel[1] * 0.95, vel[2] * 0.95];
        }
    }
    apply_block_effects(w, &pos, &mut vel, CART);
    // rotation follows the direction of travel
    let (dx, dz) = (v.x - pos[0], v.z - pos[2]);
    let yaw_o = v.yaw;
    if dx * dx + dz * dz > 0.001 {
        v.yaw = (crate::mob::atan2(dz, dx) * 180.0 / std::f64::consts::PI) as f32;
        if v.phys.flipped {
            v.yaw += 180.0;
        }
    }
    let diff = (v.yaw - yaw_o + 180.0).rem_euclid(360.0) - 180.0;
    if !(-170.0..170.0).contains(&diff) {
        v.yaw += 180.0;
        v.phys.flipped = !v.phys.flipped;
    }
    v.yaw %= 360.0;
    // updateInWaterStateAndDoFluidPushing
    let bb = Aabb::of_entity(pos[0], pos[1], pos[2], CART.0, CART.1).deflate(0.001);
    let c = fluid_push(w, &bb, &mut vel, true, 0.014, true, false);
    fluid_push(w, &bb, &mut vel, false, lava_push(v.dimension), true, false);
    v.phys.in_water = c.height > 0.0;
    let here = rail_pos(w, pos[0], pos[1], pos[2]);
    if atomic_data::block_def_for_state(w.get_block(here)).name == "detector_rail" {
        step.detector = Some(here);
    }
    (v.x, v.y, v.z) = (pos[0], pos[1], pos[2]);
    (v.vx, v.vy, v.vz) = (vel[0], vel[1], vel[2]);
    if furnace && v.phys.fuel <= 0 {
        v.phys.push = [0.0; 2];
    }
    step
}

/// Ultrawarm dimensions burn boats and carts in lava; kept for callers deciding damage.
pub fn in_lava(w: &TenantWorld, v: &VehicleEntity) -> bool {
    let _: Dimension = v.dimension;
    Fluid::of(w.get_block(BlockPos::new(floor(v.x), floor(v.y), floor(v.z)))).kind == fluids::LAVA
}

impl crate::tenant::TenantRuntime {
    /// `applyMovementEmissionAndPlaySound` and `applyEffectsFromBlocks` of boats and minecarts.
    pub(crate) fn vehicle_moved(&self, g: &mut crate::tenant::TenantInner, id: i32, from: [f64; 3]) {
        use atomic_world::sculk::Event;
        let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) else { return };
        let (dim, at) = (v.dimension, [v.x, v.y, v.z]);
        let d = [at[0] - from[0], at[2] - from[2]];
        let size = if v.kind == crate::mob_ai::VehicleKind::Boat { (1.375, 0.5625) } else { (0.98f32 as f64, 0.7f32 as f64) };
        v.phys.dist += ((d[0] * d[0] + d[1] * d[1]).sqrt() * 0.6f32 as f64) as f32;
        let steps = v.phys.dist > v.phys.next_step;
        if steps && g.listening(dim) {
            let w = g.world_for_mut(dim);
            let st = w.get_block(BlockPos::new(at[0].floor() as i32, (at[1] - 1.0e-5).floor() as i32, at[2].floor() as i32));
            let here = w.get_block(BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32));
            let event = match atomic_data::state_bits::fluid_kind(st) {
                _ if blocks::is_air(st) => None,
                1 => Some((Event::Swim, 0)),
                _ => Some((Event::Step, st)),
            };
            let on_rail = atomic_world::rails::is_rail(here).then_some((Event::Step, here));
            if let Some((e, st)) = event.or(on_rail) {
                g.game_event(dim, e, at, id, st);
                if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) {
                    v.phys.next_step = v.phys.dist.trunc() + 1.0;
                }
            }
        }
        self.touch_blocks(g, id, dim, from, at, size, false);
    }
}

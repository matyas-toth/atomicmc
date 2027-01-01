//! Vanilla per-entity physics ticks (`ItemEntity.tick`, shared `Entity.move` handling).

use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, block_collisions_for, clip_blocks, collide, fluid_push, friction_below, Aabb, Stance};
use atomic_world::Dimension;

use crate::mob_ai::{ArrowProjectile, DroppedItemEntity, ExperienceOrbEntity, FallingBlockEntity, PrimedTntEntity, ProjectileKind};

pub const WATER_PUSH: f64 = 0.014;

pub fn lava_push(dim: Dimension) -> f64 {
    if dim.is_nether() { 0.007 } else { 0.002_333_333_333_333_333_5 }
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
pub fn block_speed_factor(world: &TenantWorld, [x, y, z]: [f64; 3], below: BlockPos) -> f64 {
    let f = |st: u16| match block_name(st) {
        "soul_sand" | "honey_block" => 0.4,
        _ => 1.0,
    };
    let here = f(block_at(world, x, y, z));
    if here != 1.0 {
        return here;
    }
    f(world.get_block(below))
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
        after_landing(world, pos, vel, living);
    }
    let below = BlockPos::new(pos[0].floor() as i32, (pos[1] - 0.500_000_1).floor() as i32, pos[2].floor() as i32);
    let sf = block_speed_factor(world, *pos, below);
    vel[0] *= sf;
    vel[2] *= sf;
    MoveResult { on_ground, horizontal_collision: hx || hz, vertical_collision: vert }
}

/// `Block.updateEntityMovementAfterFallOn` (block at getOnPosLegacy: y - 0.2)
pub fn after_landing(world: &TenantWorld, pos: &[f64; 3], vel: &mut [f64; 3], living: bool) {
    let on = block_at(world, pos[0], pos[1] - 0.2, pos[2]);
    match block_name(on) {
        "slime_block" if vel[1] < 0.0 => vel[1] = -vel[1] * if living { 1.0 } else { 0.8 },
        n if n.ends_with("_bed") && vel[1] < 0.0 => vel[1] = -vel[1] * 0.66 * if living { 1.0 } else { 0.8 },
        _ => vel[1] = 0.0,
    }
}

/// `HoneyBlock.isSlidingDown`: something `width` wide falls along the side of the honey at `p`.
pub fn slides_down(p: BlockPos, at: &[f64; 3], width: f64, vy: f64) -> bool {
    let fell = vy / 0.98f32 as f64 + 0.08;
    if at[1] > p.y as f64 + 0.9375 - 1.0e-7 || fell >= -0.08 {
        return false;
    }
    let d = 0.4375 + (width as f32 / 2.0) as f64;
    (p.x as f64 + 0.5 - at[0]).abs() + 1.0e-7 > d || (p.z as f64 + 0.5 - at[2]).abs() + 1.0e-7 > d
}

/// `HoneyBlock.doSlideMovement`
pub fn slid(v: [f64; 3]) -> [f64; 3] {
    let fell = v[1] / 0.98f32 as f64 + 0.08;
    let k = if fell < -0.13 { -0.05 / fell } else { 1.0 };
    [v[0] * k, (-0.05 - 0.08) * 0.98f32 as f64, v[2] * k]
}

/// `Entity.applyEffectsFromBlocks` subset: bubble columns push vertically.
pub fn apply_block_effects(world: &TenantWorld, pos: &[f64; 3], vel: &mut [f64; 3], dims: (f64, f64)) {
    apply_block_effects_between(world, pos, pos, vel, dims);
}

/// `Entity.applyEffectsFromBlocks(from, to)`: every block the entity box passes through during
/// this tick's movement applies its inside effect once (1.21.5+ `checkInsideBlocks`).
pub fn apply_block_effects_between(world: &TenantWorld, from: &[f64; 3], pos: &[f64; 3], vel: &mut [f64; 3], dims: (f64, f64)) {
    let a = Aabb::of_entity(from[0], from[1], from[2], dims.0, dims.1);
    let b = Aabb::of_entity(pos[0], pos[1], pos[2], dims.0, dims.1);
    let bb = Aabb {
        min: [a.min[0].min(b.min[0]), a.min[1].min(b.min[1]), a.min[2].min(b.min[2])],
        max: [a.max[0].max(b.max[0]), a.max[1].max(b.max[1]), a.max[2].max(b.max[2])],
    }
    .deflate(1.0e-5);
    for x in bb.min[0].floor() as i32..=bb.max[0].floor() as i32 {
        for y in bb.min[1].floor() as i32..=bb.max[1].floor() as i32 {
            for z in bb.min[2].floor() as i32..=bb.max[2].floor() as i32 {
                let st = world.get_block(BlockPos::new(x, y, z));
                if !blocks::is_bubble_column(st) {
                    if vel[1] < -0.15 && block_name(st) == "honey_block" && slides_down(BlockPos::new(x, y, z), pos, dims.0, vel[1]) {
                        *vel = slid(*vel);
                    }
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
pub fn tick_item(world: &TenantWorld, it: &mut DroppedItemEntity) -> bool {
    let dim = it.dimension;
    if !world.awake(it.x, it.z) {
        return it.on_ground;
    }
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
    } else if !it.no_gravity {
        it.vy -= 0.04;
    }
    let start = (it.x, it.y, it.z);
    // Whatever is in a block goes through it on its way out.
    let bb = Aabb::of_entity(it.x, it.y, it.z, 0.25, 0.25);
    let stuck = !block_collisions_for(world, &bb.deflate(1.0e-7), Stance::at(it.y)).is_empty();
    if stuck {
        let r = crate::tenant::rnd_unit((it.entity_id as u64) << 16 ^ it.tick_count as u64) as f32;
        let mut v = [it.vx, it.vy, it.vz];
        super::lying::nudge_out(world, [it.x, it.y + 0.125, it.z], &mut v, r);
        (it.vx, it.vy, it.vz) = (v[0], v[1], v[2]);
    }
    let h2 = it.vx * it.vx + it.vz * it.vz;
    if !it.on_ground || h2 > 1.0e-5 || (it.tick_count as i64 + it.entity_id as i64) % 4 == 0 {
        let mut pos = [it.x, it.y, it.z];
        let mut vel = [it.vx, it.vy, it.vz];
        let r = if stuck {
            (0..3).for_each(|k| pos[k] += vel[k]);
            MoveResult { on_ground: it.on_ground, horizontal_collision: false, vertical_collision: false }
        } else {
            entity_move(world, &mut pos, &mut vel, (0.25, 0.25), false)
        };
        apply_block_effects(world, &pos, &mut vel, (0.25, 0.25));
        it.on_ground = r.on_ground;
        let dy = pos[1] - it.y;
        let fell = if r.on_ground { it.fall_distance + if it.in_water { 0.0 } else { (-dy).max(0.0) } } else { 0.0 };
        it.step = Some(crate::mob_ai::ItemStep { from: [it.x, it.y, it.z], fell });
        fall(&mut it.fall_distance, dy, r.on_ground, it.in_water);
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

/// `Entity.checkFallDamage` of things that do not mind falling.
fn fall(distance: &mut f64, dy: f64, on_ground: bool, wet: bool) {
    if on_ground || wet {
        *distance = 0.0;
    } else if dy < 0.0 {
        *distance -= dy as f32 as f64;
    }
}

/// How far the clock of a trident in the ground runs that will not despawn: `inGroundTime` above 4 is all
/// that matters for it.
const WAITS: u16 = 5;

/// A potential projectile target (player entity id or mob index) with its bounding box.
#[derive(Debug, Clone, Copy)]
pub struct HitBox {
    pub target: HitTarget,
    pub bb: Aabb,
}

/// Ids, as what an arrow kills on its way changes where the others are in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Player(i32),
    Mob(i32),
    /// A dragon and which part of it
    Part(i32, u8),
    /// A boat or a minecart
    Vehicle(i32),
    /// An end crystal, a painting, a frame or a knot
    Thing(i32),
    /// Another projectile
    Shot(i32),
    /// Primed TNT or a falling block, which nothing hurts
    Solid(i32),
}

/// What happened to a projectile during one tick.
#[derive(Debug, Default)]
pub struct ProjectileStep {
    /// It has just come into water, that fast.
    pub splash: Option<[f64; 3]>,
    /// Position at the start of the tick (`oldPosition()`).
    pub old_pos: [f64; 3],
    /// Entities hit this tick, in hit order (several only for piercing arrows).
    pub entity_hits: Vec<HitTarget>,
    pub block_hit: Option<atomic_world::physics::BlockHit>,
    /// The projectile despawned (arrow `life` limit or fell out of the world).
    pub despawn: bool,
    /// Position changed (needs a client position sync).
    pub moved: bool,
}

/// `ProjectileUtil.getEntityHitResult`: nearest target whose box (inflated by `margin`) the
/// segment enters.
fn nearest_entity_hit(
    from: [f64; 3],
    to: [f64; 3],
    targets: &[HitBox],
    margin: f64,
    skip: &[HitTarget],
) -> Option<(HitTarget, [f64; 3])> {
    let mut best: Option<(HitTarget, [f64; 3], f64)> = None;
    for t in targets {
        if skip.contains(&t.target) {
            continue;
        }
        if let Some(p) = t.bb.inflate(margin).clip(from, to) {
            let d = (p[0] - from[0]).powi(2) + (p[1] - from[1]).powi(2) + (p[2] - from[2]).powi(2);
            if best.as_ref().is_none_or(|b| d < b.2) {
                best = Some((t.target, p, d));
            }
        }
    }
    best.map(|(t, p, _)| (t, p))
}

fn projectile_in_water(world: &TenantWorld, pos: [f64; 3], dims: (f64, f64)) -> bool {
    let bb = Aabb::of_entity(pos[0], pos[1], pos[2], dims.0, dims.1);
    let mut v = [0.0; 3];
    fluid_push(world, &bb, &mut v, true, WATER_PUSH, false, false).touching
}

fn min_build_y(dim: Dimension) -> f64 {
    if dim.is_overworld() {
        -64.0
    } else {
        0.0
    }
}

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// Width and height
pub fn projectile_size(k: &ProjectileKind) -> (f64, f64) {
    use ProjectileKind::*;
    match k {
        Arrow { .. } | Trident { .. } => (0.5, 0.5),
        WindCharge | BreezeWindCharge | WitherSkull { .. } | SmallFireball | ShulkerBullet { .. } => (0.3125, 0.3125),
        Fireball { .. } | DragonFireball => (1.0, 1.0),
        _ => (0.25, 0.25),
    }
}

/// Vanilla projectile tick (`AbstractArrow.tick` for arrows/tridents, `ThrowableProjectile.tick`
/// for pearls/snowballs/eggs, a straight unpowered flight for wind charges and skulls).
/// Applies motion and reports hits; the caller applies hit consequences.
pub fn tick_projectile(world: &TenantWorld, a: &mut ArrowProjectile, targets: &[HitBox]) -> ProjectileStep {
    a.age_ticks = a.age_ticks.saturating_add(1);
    let tick_count = a.age_ticks as f64;
    let dims = projectile_size(&a.kind);
    let mut step = ProjectileStep { old_pos: [a.x, a.y, a.z], ..Default::default() };
    if !a.in_ground {
        let wet = projectile_in_water(world, step.old_pos, dims);
        step.splash = (a.wet.replace(wet) == Some(false) && wet).then_some([a.vx, a.vy, a.vz]);
    }
    let margin = ((tick_count - 2.0) / 20.0).clamp(0.0, 0.3) as f32 as f64;
    let mut pos = [a.x, a.y, a.z];
    let mut v = [a.vx, a.vy, a.vz];

    if a.y < min_build_y(a.dimension) - 64.0 {
        step.despawn = true;
        return step;
    }

    if a.no_physics {
        a.x += a.vx;
        a.y += a.vy;
        a.z += a.vz;
        a.turns(v);
        step.moved = true;
        return step;
    }
    if a.kind.is_arrow_like() {
        let bp = BlockPos::new(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
        let st = world.get_block(bp);
        if !blocks::is_air(st) {
            for b in atomic_data::collision_boxes(st) {
                let wb = Aabb {
                    min: [bp.x as f64 + b[0], bp.y as f64 + b[1], bp.z as f64 + b[2]],
                    max: [bp.x as f64 + b[3], bp.y as f64 + b[4], bp.z as f64 + b[5]],
                };
                if wb.contains(pos) {
                    v = [0.0; 3];
                    a.in_ground = true;
                    break;
                }
            }
        }
        if a.in_ground {
            // shouldFall(): the stuck-in block changed and nothing collides around the arrow
            let bb = Aabb::of_entity(pos[0], pos[1], pos[2], dims.0, dims.1).inflate(0.06);
            if st != a.last_state && block_collisions(world, &bb).is_empty() {
                a.in_ground = false;
                a.life = 0;
                v = [v[0] * 0.1, v[1] * 0.1, v[2] * 0.1];
            } else {
                a.life = a.life.saturating_add(1);
                if a.waits_for_owner() {
                    a.life = a.life.min(WAITS);
                }
                step.despawn = a.life >= 1200;
            }
            a.vx = v[0];
            a.vy = v[1];
            a.vz = v[2];
            return step;
        }
        if tick_count > 200.0 && !a.waits_for_owner() {
            a.life = a.life.saturating_add(1);
            if a.life >= 1200 {
                step.despawn = true;
                return step;
            }
        }
        a.turns(v);
        let in_water = projectile_in_water(world, pos, dims);
        if in_water {
            let wi = if matches!(a.kind, ProjectileKind::Trident { .. }) { 0.99f32 } else { 0.6f32 } as f64;
            v = [v[0] * wi, v[1] * wi, v[2] * wi];
        }
        let target = [pos[0] + v[0], pos[1] + v[1], pos[2] + v[2]];
        let block = clip_blocks(world, pos, target);
        let block_loc = block.map_or(target, |b| b.loc);
        // stepMoveAndHit: entity hits along the segment (piercing arrows continue)
        loop {
            match nearest_entity_hit(pos, block_loc, targets, margin, &step.entity_hits) {
                Some((t, loc)) => {
                    pos = loc;
                    step.entity_hits.push(t);
                    let pierce = matches!(a.kind, ProjectileKind::Arrow { pierce_left, .. } if pierce_left as usize >= step.entity_hits.len());
                    if !pierce {
                        break;
                    }
                }
                None => {
                    pos = block_loc;
                    if let Some(b) = block {
                        // onHitBlock: back off along the motion signs and stick
                        let back = 0.05f32 as f64;
                        pos = [pos[0] - sign(v[0]) * back, pos[1] - sign(v[1]) * back, pos[2] - sign(v[2]) * back];
                        v = [0.0; 3];
                        a.in_ground = true;
                        a.last_state = world.get_block(b.pos);
                        step.block_hit = Some(b);
                        if let ProjectileKind::Arrow { pierce_left, .. } = &mut a.kind {
                            *pierce_left = 0;
                        }
                    }
                    break;
                }
            }
        }
        if !in_water {
            let i = 0.99f32 as f64;
            v = [v[0] * i, v[1] * i, v[2] * i];
        }
        if !a.in_ground {
            v[1] -= if a.no_gravity { 0.0 } else { 0.05 };
        }
    } else if matches!(a.kind, ProjectileKind::LlamaSpit | ProjectileKind::ShulkerBullet { .. }) {
        let target = [pos[0] + v[0], pos[1] + v[1], pos[2] + v[2]];
        let block = clip_blocks(world, pos, target);
        let end = block.map_or(target, |b| b.loc);
        match nearest_entity_hit(pos, end, targets, margin, &[]) {
            Some((t, _)) => step.entity_hits.push(t),
            None => step.block_hit = block,
        }
        a.turns(v);
        if matches!(a.kind, ProjectileKind::LlamaSpit) {
            // It does not get anywhere through blocks or water.
            let b = Aabb::of_entity(pos[0], pos[1], pos[2], dims.0, dims.1);
            let r = |k: usize| b.min[k].floor() as i32..=b.max[k].floor() as i32;
            let air = r(0).any(|x| r(1).any(|y| r(2).any(|z| blocks::is_air(world.get_block(BlockPos::new(x, y, z))))));
            if !air || projectile_in_water(world, pos, dims) {
                step.despawn = step.block_hit.is_none() && step.entity_hits.is_empty();
                return step;
            }
            v = v.map(|x| x * 0.99f32 as f64);
            v[1] -= if a.no_gravity { 0.0 } else { 0.06 };
        }
        pos = target;
    } else {
        let (gravity, inertia) = match a.kind {
            k if k.flies() => {
                // applyInertia
                let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                if len > 1.0e-5 {
                    v = v.map(|x| x + x / len * a.power);
                }
                let wind = matches!(k, ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge);
                let keep = match k {
                    _ if wind => 1.0f32,
                    _ if projectile_in_water(world, pos, dims) => 0.8,
                    ProjectileKind::WitherSkull { blue: true } => 0.73,
                    _ => 0.95,
                };
                (0.0, keep as f64)
            }
            ProjectileKind::ExperienceBottle | ProjectileKind::Potion { .. } => {
                let in_water = projectile_in_water(world, pos, dims);
                let g = if matches!(a.kind, ProjectileKind::ExperienceBottle) { 0.07 } else { 0.05 };
                (g, if in_water { 0.8f32 } else { 0.99f32 } as f64)
            }
            _ => {
                let in_water = projectile_in_water(world, pos, dims);
                (0.03, if in_water { 0.8f32 } else { 0.99f32 } as f64)
            }
        };
        v[1] -= if a.no_gravity { 0.0 } else { gravity };
        v = [v[0] * inertia, v[1] * inertia, v[2] * inertia];
        a.turns(v);
        let target = [pos[0] + v[0], pos[1] + v[1], pos[2] + v[2]];
        let block = clip_blocks(world, pos, target);
        let end = block.map_or(target, |b| b.loc);
        if let Some((t, loc)) = nearest_entity_hit(pos, end, targets, margin, &[]) {
            pos = loc;
            step.entity_hits.push(t);
        } else {
            pos = end;
            step.block_hit = block;
        }
    }
    step.moved = pos != step.old_pos;
    a.x = pos[0];
    a.y = pos[1];
    a.z = pos[2];
    a.vx = v[0];
    a.vy = v[1];
    a.vz = v[2];
    step
}

/// Vanilla `PrimedTnt.tick` motion. Returns `true` when the fuse ran out (explode now).
pub fn tick_tnt(world: &TenantWorld, t: &mut PrimedTntEntity) -> bool {
    if !world.awake(t.x, t.z) {
        return false;
    }
    let mut pos = [t.x, t.y, t.z];
    let mut vel = [t.vx, t.vy - if t.no_gravity { 0.0 } else { 0.04 }, t.vz];
    let r = entity_move(world, &mut pos, &mut vel, (0.98, 0.98), false);
    apply_block_effects(world, &pos, &mut vel, (0.98, 0.98));
    t.on_ground = r.on_ground;
    fall(&mut t.fall_distance, pos[1] - t.y, r.on_ground, false);
    vel = [vel[0] * 0.98, vel[1] * 0.98, vel[2] * 0.98];
    if t.on_ground {
        vel = [vel[0] * 0.7, vel[1] * -0.5, vel[2] * 0.7];
    }
    t.x = pos[0];
    t.y = pos[1];
    t.z = pos[2];
    t.vx = vel[0];
    t.vy = vel[1];
    t.vz = vel[2];
    if t.fuse_ticks <= 1 {
        t.fuse_ticks = 0;
        return true;
    }
    t.fuse_ticks -= 1;
    let bb = Aabb::of_entity(t.x, t.y, t.z, 0.98, 0.98);
    let mut v = [t.vx, t.vy, t.vz];
    fluid_push(world, &bb, &mut v, true, WATER_PUSH, true, false);
    t.vx = v[0];
    t.vy = v[1];
    t.vz = v[2];
    false
}

/// Player data an experience orb needs to pick a target.
#[derive(Debug, Clone, Copy)]
pub struct OrbPlayer {
    pub eid: i32,
    pub dim: Dimension,
    pub pos: [f64; 3],
    pub eye: f64,
    /// Alive and not a spectator.
    pub active: bool,
}

/// Vanilla `ExperienceOrb.tick` (movement part). Returns `true` when the orb despawns.
pub fn tick_xp_orb(world: &TenantWorld, o: &mut ExperienceOrbEntity, players: &[OrbPlayer]) -> bool {
    const GRAVITY: f64 = 0.03;
    if !world.awake(o.x, o.z) {
        return false;
    }
    o.tick_count = o.tick_count.wrapping_add(1);
    // Entity.baseTick -> updateInWaterStateAndDoFluidPushing
    let bb = Aabb::of_entity(o.x, o.y, o.z, 0.5, 0.5);
    let mut v = [o.vx, o.vy, o.vz];
    fluid_push(world, &bb, &mut v, true, WATER_PUSH, true, false);
    fluid_push(world, &bb, &mut v, false, lava_push(o.dimension), true, false);

    let colliding = !block_collisions_for(world, &bb.deflate(1.0e-7), Stance::at(o.y)).is_empty();
    let eye = BlockPos::new(o.x.floor() as i32, (o.y + 0.425).floor() as i32, o.z.floor() as i32);
    let eye_state = world.get_block(eye);
    if blocks::is_water_or_waterlogged(eye_state) {
        // setUnderwaterMovement
        v = [v[0] * 0.99, (v[1] + 5.0e-4).min(0.06), v[2] * 0.99];
    } else if !colliding {
        v[1] -= if o.no_gravity { 0.0 } else { GRAVITY };
    }
    let here = world.get_block(BlockPos::new(o.x.floor() as i32, o.y.floor() as i32, o.z.floor() as i32));
    if blocks::is_lava(here) {
        let r = |k: u64| crate::tenant::rnd_unit((o.entity_id as u64) << 16 ^ o.tick_count as u64 ^ k) as f32;
        v = [((r(1) - r(2)) * 0.2) as f64, 0.2f32 as f64, ((r(3) - r(4)) * 0.2) as f64];
    }

    // followNearbyPlayer
    let dist2 = |p: &OrbPlayer| (p.pos[0] - o.x).powi(2) + (p.pos[1] - o.y).powi(2) + (p.pos[2] - o.z).powi(2);
    let current = o.following.and_then(|id| players.iter().find(|p| p.eid == id && p.dim == o.dimension));
    if current.is_none_or(|p| !p.active || dist2(p) > 64.0) {
        o.following = players
            .iter()
            .filter(|p| p.dim == o.dimension && dist2(p) < 64.0)
            .min_by(|a, b| dist2(a).total_cmp(&dist2(b)))
            .filter(|p| p.active)
            .map(|p| p.eid);
    }
    if let Some(p) = o.following.and_then(|id| players.iter().find(|p| p.eid == id)) {
        let d = [p.pos[0] - o.x, p.pos[1] + p.eye / 2.0 - o.y, p.pos[2] - o.z];
        let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        let f = 1.0 - len2.sqrt() / 8.0;
        let n = atomic_world::physics::normalize(d);
        let s = f * f * 0.1;
        v = [v[0] + n[0] * s, v[1] + n[1] * s, v[2] + n[2] * s];
    } else if colliding && !block_collisions_for(world, &bb.moved(v), Stance::at(o.y)).is_empty() {
        let r = crate::tenant::rnd_unit((o.entity_id as u64) << 16 ^ o.tick_count as u64 ^ 5) as f32;
        super::lying::nudge_out(world, [o.x, o.y + 0.25, o.z], &mut v, r);
    }

    let dy = v[1];
    let mut pos = [o.x, o.y, o.z];
    let r = entity_move(world, &mut pos, &mut v, (0.5, 0.5), false);
    apply_block_effects(world, &pos, &mut v, (0.5, 0.5));
    o.on_ground = r.on_ground;
    fall(&mut o.fall_distance, pos[1] - o.y, r.on_ground, blocks::is_water_or_waterlogged(here));
    let f: f32 = if o.on_ground { friction_below(world, pos[0], pos[1], pos[2]) * 0.98f32 } else { 0.98f32 };
    v = [v[0] * f as f64, v[1] * f as f64, v[2] * f as f64];
    if r.on_ground && dy < -GRAVITY {
        v[1] = -dy * 0.4;
    }
    o.x = pos[0];
    o.y = pos[1];
    o.z = pos[2];
    o.vx = v[0];
    o.vy = v[1];
    o.vz = v[2];
    o.age = o.age.saturating_add(1);
    o.age >= 6000
}

/// Result of a falling block tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallOutcome {
    Falling,
    /// Place the block at this position and remove the entity.
    Land(BlockPos),
    /// Could not land (or expired): remove and drop the block's item.
    Drop,
    /// Remove without drops.
    Discard,
}

/// Vanilla `FallingBlockEntity.tick` (without concrete-powder water solidification).
pub fn tick_falling_block(world: &TenantWorld, fb: &mut FallingBlockEntity) -> FallOutcome {
    if blocks::is_air(fb.state) {
        return FallOutcome::Discard;
    }
    if !world.awake(fb.x, fb.z) {
        return FallOutcome::Falling;
    }
    fb.time += 1;
    let mut pos = [fb.x, fb.y, fb.z];
    let mut v = [fb.vx, fb.vy - if fb.no_gravity { 0.0 } else { 0.04 }, fb.vz];
    let r = entity_move(world, &mut pos, &mut v, (0.98, 0.98), false);
    apply_block_effects(world, &pos, &mut v, (0.98, 0.98));
    fb.on_ground = r.on_ground;
    fall(&mut fb.fall_distance, pos[1] - fb.y, r.on_ground, false);
    fb.x = pos[0];
    fb.y = pos[1];
    fb.z = pos[2];
    let bp = BlockPos::new(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
    let mut outcome = FallOutcome::Falling;
    if !fb.on_ground {
        let (min_y, max_y) = (fb.dimension.min_y(), fb.dimension.max_y());
        if (fb.time > 100 && (bp.y <= min_y || bp.y > max_y)) || fb.time > 600 {
            outcome = FallOutcome::Drop;
        }
    } else {
        let here = world.get_block(bp);
        v = [v[0] * 0.7, v[1] * -0.5, v[2] * 0.7];
        if atomic_data::block_def_for_state(here).name != "moving_piston" {
            let below_free = blocks::is_falling_free(world.get_block(BlockPos::new(bp.x, bp.y - 1, bp.z)));
            if blocks::is_replaceable(here) && !below_free {
                if blocks::is_water(here) && atomic_data::block_state::get_property(fb.state, "waterlogged").is_some() {
                    fb.state = atomic_data::block_state::with_property(fb.state, "waterlogged", "true").unwrap_or(fb.state);
                }
                outcome = FallOutcome::Land(bp);
            } else {
                outcome = FallOutcome::Drop;
            }
        }
    }
    fb.vx = v[0] * 0.98;
    fb.vy = v[1] * 0.98;
    fb.vz = v[2] * 0.98;
    outcome
}

/// `RandomSource.triangle(0, deviation)`
pub fn triangle(w: &mut TenantWorld, deviation: f64) -> f64 {
    deviation * (w.rand_f64() - w.rand_f64())
}

/// `ExperienceOrb.getExperienceValue`: the largest orb denomination for `v` remaining points.
pub fn xp_orb_value(v: i32) -> i32 {
    const TIERS: [i32; 26] = [
        81335063, 40667527, 20333759, 10166857, 5083423, 2541701, 1270849, 635413, 317701, 158849, 79423, 39709,
        19853, 9923, 4957, 2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1,
    ];
    if v > 162670129 {
        return v - 100000;
    }
    // Above 4957 the thresholds are strict (`>`), below inclusive (`>=`).
    for (i, &t) in TIERS.iter().enumerate() {
        let hit = if i <= 14 { v > t } else { v >= t };
        if hit {
            return t;
        }
    }
    1
}

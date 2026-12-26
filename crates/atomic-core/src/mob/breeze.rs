//! The breeze: sliding around whom it fights, jumping and blowing (`Breeze`, `BreezeAi`,
//! `Shoot`, `LongJump`, `Slide`).

use super::brain::{beh, bit, move_sink, run_one, Activity, Brain, Mem, Needs, Sensor, Spot, Val, B};
use super::goals::COMBAT;
use super::minds::Own;
use super::{Cx, Ent};
use crate::mob_ai::ProjectileKind;
use crate::combat::effect_id;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::physics::clip_blocks;
use atomic_world::vredstone::{rel, Dir};

const JUMPING: u8 = 6;
const SLIDING: u8 = 15;
const SHOOTING: u8 = 16;
const INHALING: u8 = 17;

/// What only breezes do.
#[derive(Debug, Clone, Copy)]
pub enum Gust {
    /// `StartAttacking` for the nearest one, or for the one it was hurt by
    Attack { back: bool },
    /// `StopAttackingIfTargetInvalid`; for how long it remembers to have seen its target
    Stop { seen: i32 },
    Shoot,
    Jump,
    /// `ShootWhenStuck`
    Stuck,
    Slide,
}

pub const SENSORS: &[Sensor] = &[Sensor::Living, Sensor::HurtBy, Sensor::Players, Sensor::Attackable];

pub fn wants(b: &Gust) -> (&'static [Mem], &'static [Mem]) {
    use Mem::*;
    match b {
        Gust::Attack { .. } => (&[], &[Target]),
        Gust::Stop { .. } => (&[Target], &[]),
        Gust::Shoot => (&[Target, BreezeShoot], &[BreezeShootCooldown, BreezeCharging, BreezeRecovering, WalkTarget, BreezeJumpTarget]),
        Gust::Jump => (&[Target], &[BreezeJumpCooldown, BreezeShoot, WalkTarget]),
        Gust::Stuck => (&[Target], &[BreezeInhaling, BreezeJumpTarget, WalkTarget, BreezeShoot]),
        Gust::Slide => (&[Target], &[WalkTarget, BreezeJumpCooldown, BreezeShoot]),
    }
}

pub fn fill(br: &mut Brain) {
    let own = |g: Gust| beh(B::Own(Own::Gust(g)));
    br.add(Activity::Core, 0, vec![(0, beh(B::Swim(0.8))), (0, beh(B::LookSink).lasts(45, 90))]);
    br.add(
        Activity::Idle,
        0,
        vec![
            (0, own(Gust::Attack { back: false })),
            (1, own(Gust::Attack { back: true })),
            (2, move_sink().lasts(20, 40)),
            (3, run_one(vec![(beh(B::DoNothing).lasts(20, 100), 1), (beh(B::Own(Own::Stroll { speed: 0.6, h: 10, v: 7 })), 2)])),
        ],
    );
    br.add_when(
        Activity::Fight,
        Needs { need: bit(Mem::Target), absent: bit(Mem::WalkTarget), forget: 0 },
        vec![
            (0, own(Gust::Stop { seen: 0 })),
            (1, own(Gust::Shoot).lasts(20, 20)),
            (2, own(Gust::Jump).lasts(200, 200)),
            (3, own(Gust::Stuck)),
            (4, own(Gust::Slide)),
        ],
    );
}

pub fn after(c: &mut Cx) {
    c.brm().first_valid(&[Activity::Fight, Activity::Idle]);
}

/// `Sensor.isEntityAttackable`
fn attackable(c: &mut Cx, e: &Ent) -> bool {
    let kind = atomic_data::entity_def(e.kind).map_or("", |d| d.name);
    let target = c.br().who(Mem::Target);
    let same = target.and_then(|t| c.ent(t)).map_or(e.player || kind == "iron_golem", |t| t.kind == e.kind && t.player == e.player);
    let mut cond = COMBAT.range(c.follow_range());
    cond.invisible = target != Some(e.id);
    same && c.test(cond, e)
}

/// `BreezeAttackEntitySensor`
pub fn sense(c: &mut Cx) {
    let l = c.br().crowd(Mem::Living).to_vec();
    let mut found = None;
    for id in l {
        let Some(e) = c.ent(id).filter(|e| e.vulnerable_player()) else { continue };
        if attackable(c, &e) {
            found = Some(Val::Who(id));
            break;
        }
    }
    c.brm().put(Mem::Attackable, found);
}

/// `SlideToTargetSink`
pub fn slides(c: &mut Cx, on: bool) {
    c.aim().pose = if on { SLIDING } else { 0 };
    if on {
        c.sound("entity.breeze.slide", 1.0, 1.0);
    } else if c.br().has(Mem::Target) {
        c.brm().set_for(Mem::BreezeShoot, Val::Yes, 60);
    }
}

fn can_attack(c: &Cx, e: &Ent) -> bool {
    e.alive && !(e.player && (c.difficulty() == 0 || !e.vulnerable_player())) && !e.invulnerable
}

/// Things done as soon as they are begun; `None` for those that last.
pub fn shot(c: &mut Cx, g: &mut Gust) -> Option<bool> {
    Some(match g {
        Gust::Attack { back } => {
            let id = c.br().who(if *back { Mem::HurtByEntity } else { Mem::Attackable });
            // What hurt it is only known as long as the blow is.
            let id = id.filter(|_| !*back || c.br().has(Mem::HurtBy));
            let Some(e) = id.and_then(|i| c.ent(i)).filter(|e| can_attack(c, e)) else { return Some(false) };
            c.brm().set(Mem::Target, Val::Who(e.id));
            c.brm().erase(Mem::CantReachSince);
            true
        }
        Gust::Stop { seen } => {
            let Some(id) = c.br().who(Mem::Target) else { return Some(false) };
            let e = c.ent(id);
            let sees = e.is_some_and(|e| attackable(c, &e));
            *seen = if sees { 100 } else { *seen - 1 };
            let tired = c.br().time(Mem::CantReachSince).is_some_and(|t| c.now as i64 - t > 200);
            if tired || *seen < 0 || !e.is_some_and(|e| can_attack(c, &e)) {
                c.brm().erase(Mem::Target);
            }
            true
        }
        Gust::Stuck => {
            let stuck = c.m().vehicle.is_some() || c.ai().in_water || has(c, effect_id::LEVITATION) > 0;
            if stuck {
                c.brm().set_for(Mem::BreezeShoot, Val::Yes, 60);
            }
            stuck
        }
        Gust::Slide => slide(c),
        Gust::Shoot | Gust::Jump => return None,
    })
}

fn target(c: &Cx) -> Option<Ent> {
    c.br().who(Mem::Target).and_then(|i| c.ent(i))
}

/// How strong an effect on it is; 0 when there is none.
fn has(c: &Cx, id: u8) -> u8 {
    c.m().ext.as_ref().map_or(0, |x| x.effects.level(id))
}

/// `LivingEntity.lookAt` with the eyes
fn face(c: &mut Cx, to: [f64; 3]) {
    let p = c.pos();
    let (yaw, pitch) = crate::vanilla::cmd_execute::look((p[0], c.eye_y(), p[2]), (to[0], to[1], to[2]));
    c.mm().yaw = yaw;
    let a = c.aim();
    (a.pitch, a.head_yaw, a.body_yaw) = (pitch, yaw, yaw);
}

/// `BreezeUtil.hasLineOfSight`
fn sees(c: &Cx, to: [f64; 3]) -> bool {
    let from = c.pos();
    let far = (0..3).map(|k| (to[k] - from[k]).powi(2)).sum::<f64>().sqrt();
    far <= c.follow_range().max(50.0) && clip_blocks(c.w(), from, to).is_none()
}

/// `BreezeUtil.randomPointBehindTarget`
fn behind(c: &mut Cx, t: &Ent) -> [f64; 3] {
    let yaw = t.yaw + 180.0 + c.rng().gaussian() as f32 * 90.0 / 2.0;
    let far = 4.0 + c.rng().f32() * 4.0;
    let a = yaw * (std::f32::consts::PI / 180.0);
    [t.x - (super::sin(a) * far) as f64, t.y, t.z + (super::cos(a) * far) as f64]
}

fn slide(c: &mut Cx) -> bool {
    let a = c.ai();
    if !a.on_ground || a.in_water || a.pose != 0 {
        return false;
    }
    let Some(t) = target(c) else { return true };
    let mid = super::brain::center(c.block());
    let near = (t.x - mid[0]).powi(2) + (t.z - mid[2]).powi(2) < 16.0 && (t.y - mid[1]).abs() < 10.0;
    let mut to = None;
    if near {
        to = c.random_pos_away(5, 5, t.pos()).filter(|p| sees(c, *p) && t.dist2(*p) > c.dist2_to(&t));
    }
    let to = match to {
        Some(p) => p,
        None if c.rng().int(2) == 0 => behind(c, &t),
        None => {
            // randomPointInMiddleCircle
            let p = c.pos();
            let v = [t.x - p[0], t.y - p[1], t.z - p[2]];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let d = len - (8.0 + c.rng().f64() * -4.0);
            let k = if len < 1.0e-5 { 0.0 } else { d / len };
            [p[0] + v[0] * k, p[1] + v[1] * k, p[2] + v[2] * k]
        }
    };
    c.brm().walk_to(Spot::Block(crate::vanilla::sculk::block_of(to)), 0.6, 1);
    true
}

pub fn can_start(c: &mut Cx, g: &mut Gust) -> bool {
    match g {
        Gust::Shoot => {
            let Some(t) = target(c).filter(|_| c.ai().pose == 0) else { return false };
            let near = c.dist2_to(&t) < 256.0;
            if !near {
                c.brm().erase(Mem::BreezeShoot);
            }
            near
        }
        Gust::Jump => can_jump(c),
        _ => false,
    }
}

/// `LongJump.canRun`
fn can_jump(c: &mut Cx) -> bool {
    if !c.ai().on_ground && !c.ai().in_water || super::brain::should_swim(c) {
        return false;
    }
    if c.br().has(Mem::BreezeJumpTarget) {
        return true;
    }
    let Some(t) = target(c) else { return false };
    let r = c.follow_range();
    if c.dist2_to(&t) >= r * r {
        c.brm().erase(Mem::Target);
        return false;
    }
    if (c.dist2_to(&t).sqrt() as f32) - 4.0 <= 0.0 {
        return false;
    }
    let at = c.block();
    if atomic_data::block_def_for_state(c.state(at)).name == "honey_block" {
        return false;
    }
    let open = |c: &Cx, p: BlockPos| blocks::is_air(c.state(p)) || blocks::is_water_or_waterlogged(c.state(p));
    if !(1..=4).all(|i| open(c, BlockPos::new(at.x, at.y + i, at.z))) {
        return false;
    }
    let to = behind(c, &t);
    let Some(p) = surface(c, to) else { return false };
    if crate::vanilla::respawn::dangerous(c.state(rel(p, Dir::Down))) {
        return false;
    }
    let mid = super::brain::center(p);
    if !sees(c, mid) && !sees(c, [mid[0], mid[1] + 4.0, mid[2]]) {
        return false;
    }
    let dim = c.dim;
    c.brm().set(Mem::BreezeJumpTarget, Val::At(dim, p));
    true
}

/// `snapToSurface`
fn surface(c: &Cx, p: [f64; 3]) -> Option<BlockPos> {
    let hit = |y: f64| clip_blocks(c.w(), p, [p[0], p[1] + y, p[2]]);
    hit(-10.0).or_else(|| hit(10.0)).map(|h| rel(crate::vanilla::sculk::block_of(h.loc), Dir::Up))
}

pub fn goes_on(c: &mut Cx, g: &mut Gust) -> bool {
    match g {
        Gust::Shoot => c.br().has(Mem::Target) && c.br().has(Mem::BreezeShoot),
        Gust::Jump => c.ai().pose != 0 && !c.br().has(Mem::BreezeJumpCooldown),
        _ => false,
    }
}

pub fn start(c: &mut Cx, g: &mut Gust) {
    match g {
        Gust::Shoot => {
            c.aim().pose = SHOOTING;
            c.brm().set_for(Mem::BreezeCharging, Val::Yes, 15);
            c.sound("entity.breeze.inhale", 1.0, 1.0);
        }
        Gust::Jump => {
            if !c.br().has(Mem::BreezeInhaling) {
                c.brm().set_for(Mem::BreezeInhaling, Val::Yes, 10);
            }
            c.aim().pose = INHALING;
            c.sound("entity.breeze.charge", 1.0, 1.0);
            if let Some((_, p)) = c.br().at(Mem::BreezeJumpTarget) {
                let at = super::brain::center(p);
                face(c, at);
            }
        }
        _ => {}
    }
}

pub fn tick(c: &mut Cx, g: &mut Gust) {
    match g {
        Gust::Shoot => {
            let Some(t) = target(c) else { return };
            face(c, t.pos());
            if c.br().has(Mem::BreezeCharging) || c.br().has(Mem::BreezeRecovering) {
                return;
            }
            c.brm().set_for(Mem::BreezeRecovering, Val::Yes, 4);
            let (p, h) = (c.pos(), c.dims().1);
            let firing = p[1] + (h as f32 / 2.0) as f64 + 0.3f32 as f64;
            let rides = c.g.players.get(&t.id).map_or_else(|| super::index_of(c.g, t.id).is_some_and(|i| c.g.mobs[i].vehicle.is_some()), |p| p.riding_vehicle.is_some());
            let high = if rides { 0.8 } else { 0.3 };
            let d = [t.x - p[0], t.y + t.h * high - firing, t.z - p[2]];
            let spread = 5 - c.difficulty() as i32 * 4;
            super::special::blow(c, [p[0], firing, p[2]], d, 0.7, spread as f64, ProjectileKind::BreezeWindCharge, ItemStack::EMPTY);
            c.sound("entity.breeze.shoot", 1.5, 1.0);
        }
        Gust::Jump => {
            let wet = c.ai().in_water;
            if !wet {
                c.brm().erase(Mem::BreezeLeavingWater);
            }
            let pose = c.ai().pose;
            if !c.br().has(Mem::BreezeInhaling) && pose == INHALING {
                let to = c.br().at(Mem::BreezeJumpTarget).map(|t| super::brain::bottom(t.1));
                let Some(v) = to.and_then(|to| leap(c, to)) else {
                    c.aim().pose = 0;
                    return;
                };
                if wet {
                    c.brm().set(Mem::BreezeLeavingWater, Val::Yes);
                }
                c.sound("entity.breeze.jump", 1.0, 1.0);
                let yaw = c.ai().body_yaw;
                c.mm().yaw = yaw;
                let a = c.aim();
                (a.pose, a.frictionless) = (JUMPING, true);
                c.set_vel(v);
            } else if pose == JUMPING && (c.ai().on_ground || wet && !c.br().has(Mem::BreezeLeavingWater)) {
                c.sound("entity.breeze.land", 1.0, 1.0);
                let a = c.aim();
                (a.pose, a.frictionless) = (0, false);
                let wait = if c.br().has(Mem::HurtBy) { 2 } else { 10 };
                c.brm().set_for(Mem::BreezeJumpCooldown, Val::Yes, wait);
                c.brm().set_for(Mem::BreezeShoot, Val::Yes, 100);
            }
        }
        _ => {}
    }
}

/// `calculateOptimalJumpVector`
fn leap(c: &mut Cx, to: [f64; 3]) -> Option<[f64; 3]> {
    let mut angles = [40, 55, 60, 75, 80];
    for i in (1..angles.len()).rev() {
        let j = c.rng().int(i as i32 + 1) as usize;
        angles.swap(i, j);
    }
    let most = 0.058_333_334f32 * c.follow_range() as f32;
    let mut v = angles.into_iter().find_map(|a| super::beasts::jump_at(c, to, most, a, false))?;
    let up = has(c, effect_id::JUMP_BOOST);
    if up > 0 {
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v[1] += v[1] / len * (0.1f32 * up as f32) as f64;
    }
    Some(v)
}

pub fn stop(c: &mut Cx, g: &mut Gust) {
    match g {
        Gust::Shoot => {
            if c.ai().pose == SHOOTING {
                c.aim().pose = 0;
            }
            c.brm().set_for(Mem::BreezeShootCooldown, Val::Yes, 10);
            c.brm().erase(Mem::BreezeShoot);
        }
        Gust::Jump => {
            if matches!(c.ai().pose, JUMPING | INHALING) {
                c.aim().pose = 0;
            }
            let b = c.brm();
            b.erase(Mem::BreezeJumpTarget);
            b.erase(Mem::BreezeInhaling);
            b.erase(Mem::BreezeLeavingWater);
        }
        _ => {}
    }
}

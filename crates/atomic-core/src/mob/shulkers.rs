//! Shulkers: holding on, opening, shooting and going elsewhere (`Shulker`).

use super::goals::{LOOK, MOVE};
use super::{Cx, Rng};
use crate::mob_ai::{ArrowProjectile, ProjectileKind, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::{attr, get_mut, Modifier, Op};
use crate::vanilla::nbt::Tag;
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::sculk::Event;
use atomic_world::vredstone::{rel, Dir};

/// Its own goals.
#[derive(Debug, Clone, Copy)]
pub enum Shell {
    Attack { time: i32 },
    Peek { time: i32 },
}

pub fn traits(g: &Shell) -> (u8, bool) {
    match g {
        Shell::Attack { .. } => (MOVE | LOOK, true),
        Shell::Peek { .. } => (0, false),
    }
}

fn note(m: &WorldMob, k: &str) -> f64 {
    super::hurt::note(m, k)
}

/// `getAttachFace`
pub fn holds(m: &WorldMob) -> Dir {
    Dir::ALL[note(m, "AttachFace") as usize % 6]
}

fn put(m: &mut WorldMob, k: &str, v: i8) {
    m.keep_mut().nbt.get_or_insert_with(Default::default).put(k, Tag::Byte(v));
}

/// `getPhysicalPeek`
fn physical(open: f32) -> f32 {
    0.5 - ((0.5 + open) * std::f32::consts::PI).sin() * 0.5
}

/// `getProgressAabb`: how much room it takes when open by `open`.
fn room(m_scale: f64, away: Dir, open: f64, p: [f64; 3]) -> Aabb {
    let h = m_scale * 0.5;
    let mut b = Aabb { min: [p[0] - h, p[1], p[2] - h], max: [p[0] + h, p[1] + m_scale, p[2] + h] };
    let o = away.offset();
    for (k, d) in [o.0, o.1, o.2].into_iter().enumerate() {
        match d {
            1 => b.max[k] += open * m_scale,
            -1 => b.min[k] -= open * m_scale,
            _ => {}
        }
    }
    b
}

/// `canStayAt`
fn may_stay(c: &Cx, p: BlockPos, face: Dir) -> bool {
    let st = c.state(p);
    let own = atomic_data::block_def_for_state(st).name == "moving_piston" && p == c.block();
    if !blocks::is_air(st) && !own {
        return false;
    }
    let away = face.opposite();
    let side = Dir::ALL.iter().position(|d| *d == away).unwrap_or(1) as u8;
    if !atomic_data::state_props::face_sturdy(c.state(rel(p, face)), side) {
        return false;
    }
    let b = room(c.attr(attr::SCALE), away, 1.0, super::brain::bottom(p)).deflate(1.0e-6);
    block_collisions(c.w(), &b).is_empty()
}

fn surface(c: &Cx, p: BlockPos) -> Option<Dir> {
    Dir::ALL.into_iter().find(|d| may_stay(c, p, *d))
}

/// `setRawPeekAmount`
pub fn open(c: &mut Cx, n: i8) {
    let l = get_mut(&mut c.mm().ext_mut().attributes, attr::ARMOR);
    l.modifiers.retain(|m| m.id != "minecraft:covered");
    if n == 0 {
        l.modifiers.push(Modifier { id: "minecraft:covered".into(), amount: 20.0, op: Op::AddValue });
    }
    let id = c.id;
    c.sound(if n == 0 { "entity.shulker.close" } else { "entity.shulker.open" }, 1.0, 1.0);
    c.g.entity_event(if n == 0 { Event::ContainerClose } else { Event::ContainerOpen }, id, id);
    put(c.mm(), "Peek", n);
}

/// `teleportSomewhere`
pub fn moves(c: &mut Cx) -> bool {
    if c.m().no_ai() || c.m().health <= 0.0 {
        return false;
    }
    let at = c.block();
    for _ in 0..5 {
        let mut off = || c.rng().int(17) - 8;
        let p = BlockPos::new(at.x + off(), at.y + off(), at.z + off());
        let b = Aabb { min: [p.x as f64, p.y as f64, p.z as f64], max: [p.x as f64 + 1.0, p.y as f64 + 1.0, p.z as f64 + 1.0] }.deflate(1.0e-6);
        if p.y <= c.dim.min_y() || !blocks::is_air(c.state(p)) || !c.g.state.in_border(p) || !block_collisions(c.w(), &b).is_empty() {
            continue;
        }
        let Some(d) = surface(c, p) else { continue };
        let id = c.id;
        if c.m().vehicle.is_some() {
            c.rt.stop_riding(c.g, id);
        }
        c.sound("entity.shulker.teleport", 1.0, 1.0);
        c.g.game_event(c.dim, Event::Teleport, super::brain::center(at), id, 0);
        let m = c.mm();
        put(m, "AttachFace", Dir::ALL.iter().position(|x| *x == d).unwrap_or(0) as i8);
        put(m, "Peek", 0);
        (m.x, m.y, m.z) = (p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5);
        c.set_target(None);
        c.aim().impulse = true;
        return true;
    }
    false
}

/// `Shulker.tick`: it always sits in the middle of a block, and looks for another when that is
/// not a good one.
pub fn tick(c: &mut Cx) {
    c.set_vel([0.0; 3]);
    if c.m().vehicle.is_some() {
        return;
    }
    let m = c.mm();
    (m.x, m.y, m.z) = (m.x.floor() + 0.5, (m.y + 0.5).floor(), m.z.floor() + 0.5);
    let (p, d) = (c.block(), holds(c.m()));
    if may_stay(c, p, d) {
        return;
    }
    match surface(c, p) {
        Some(d) => put(c.mm(), "AttachFace", Dir::ALL.iter().position(|x| *x == d).unwrap_or(0) as i8),
        None => {
            moves(c);
        }
    }
}

/// How far it is open, as others bump into it.
pub fn height(m: &WorldMob) -> f64 {
    if holds(m) == Dir::Down { 1.0 + physical(note(m, "Peek") as f32 * 0.01) as f64 } else { 1.0 }
}

pub fn can_use(c: &mut Cx, g: &mut Shell) -> bool {
    match g {
        Shell::Attack { .. } => c.difficulty() != 0 && c.target().is_some_and(|t| t.alive),
        Shell::Peek { .. } => {
            let n = super::goals::half(40);
            c.ai().target.is_none() && c.rng().int(n) == 0 && {
                let (p, d) = (c.block(), holds(c.m()));
                may_stay(c, p, d)
            }
        }
    }
}

pub fn continues(c: &mut Cx, g: &mut Shell) -> bool {
    match g {
        Shell::Attack { .. } => can_use(c, g),
        Shell::Peek { time } => c.ai().target.is_none() && *time > 0,
    }
}

pub fn start(c: &mut Cx, g: &mut Shell) {
    match g {
        Shell::Attack { time } => {
            *time = 20;
            open(c, 100);
        }
        Shell::Peek { time } => {
            *time = super::goals::half(20 * (1 + c.rng().int(3)));
            open(c, 30);
        }
    }
}

pub fn stop(c: &mut Cx, g: &mut Shell) {
    if matches!(g, Shell::Attack { .. }) || c.ai().target.is_none() {
        open(c, 0);
    }
}

pub fn run(c: &mut Cx, g: &mut Shell) {
    match g {
        Shell::Peek { time } => *time -= 1,
        Shell::Attack { time } => {
            *time -= 1;
            let Some(t) = c.target() else { return };
            c.look_at_ent(&t, 180.0, 180.0);
            if c.dist2_to(&t) >= 400.0 {
                c.set_target(None);
                return;
            }
            if *time > 0 {
                return;
            }
            *time = 20 + c.rng().int(10) * 20 / 2;
            shoots(c, t.id);
            let pitch = (c.rng().f32() - c.rng().f32()) * 0.2 + 1.0;
            c.sound("entity.shulker.shoot", 2.0, pitch);
        }
    }
}

fn shoots(c: &mut Cx, target: i32) {
    let p = c.pos();
    let axis = holds(c.m()).axis();
    let h = height(c.m());
    let kind = ProjectileKind::ShulkerBullet { target, dir: 1, steps: 0, d: [0.0; 3] };
    let mut a = ArrowProjectile::new(c.dim, kind, [p[0], p[1] + h / 2.0, p[2]], [0.0; 3], 0.0);
    a.shooter_id = c.id;
    let i = c.rt.launch(c.g, a);
    c.rt.aim_bullet(c.g, i, Some(axis));
}

impl TenantRuntime {
    /// `Shulker.hurtServer` after it was hurt.
    pub(super) fn shulker_hurt(&self, g: &mut TenantInner, i: usize, bullet: bool) {
        let m = &g.mobs[i];
        if m.ai.is_none() {
            return;
        }
        let (id, dim, now) = (m.entity_id, m.dimension, g.meta.world_age.max(0) as u64);
        let (low, shut) = (m.health < super::living::max_health(m) * 0.5, note(m, "Peek") == 0.0);
        let mut c = Cx { rt: self, g, interner: &self.interner, id, i, dim, now };
        if low && c.rng().int(4) == 0 {
            moves(&mut c);
        } else if bullet && !shut {
            let (p, b) = (c.pos(), c.bb().inflate(8.0));
            let color = c.m().color;
            if !moves(&mut c) {
                return;
            }
            let near = c.g.mobs.iter().filter(|m| m.dimension == dim && m.health > 0.0 && m.def().name == "shulker" && super::mob_ent(m).bb().intersects(&b)).count();
            let mut r = Rng(c.g.world_for_mut(dim).rand_u64());
            if r.f32() < (near as f32 - 1.0) / 5.0 {
                return;
            }
            let kind = c.m().entity_type_id;
            let mut n = WorldMob::new(self.alloc_entity_id(), uuid::Uuid::new_v4(), kind, dim, p[0], p[1], p[2]);
            n.color = color;
            self.add_mob(c.g, n);
        }
    }
}

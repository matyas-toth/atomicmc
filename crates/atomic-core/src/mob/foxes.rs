//! Foxes: whom they trust, how they stalk, pounce and end up in the snow, where they sleep and
//! what they carry about (`Fox`).

use super::goals::{half, Cond, Goal, COMBAT, JUMP, LOOK, MOVE, TARGET};
use super::nav::bottom_center;
use super::special::Special;
use super::{cos, index_of, sin, Cx, Ent, ItemStack, RAD};
use crate::mob_ai::WorldMob;
use crate::vanilla::nbt::Tag;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::worldgen::level::HeightmapKind;
use uuid::Uuid;

pub const CROUCHES: u8 = 4;
pub const CURIOUS: u8 = 8;
pub const POUNCES: u8 = 16;
pub const SLEEPS: u8 = 32;
pub const STUCK: u8 = 64;
pub const DEFENDS: u8 = 128;

#[derive(Debug, Clone, Copy, Default)]
pub struct Fox {
    /// What is shown of it, besides sitting
    pub flags: u8,
    crouched: f32,
    since_eaten: i32,
}

#[derive(Debug, Clone, Copy)]
pub enum Trick {
    /// `FaceplantGoal`
    Faceplant {
        time: i32,
    },
    Stalk,
    Pounce,
    /// `SeekShelterGoal`
    Shelter {
        wait: i32,
        to: [f64; 3],
    },
    Sleep {
        wait: i32,
    },
    /// `StrollThroughVillageGoal`
    Village {
        to: BlockPos,
    },
    Search,
    Perch {
        x: f64,
        z: f64,
        time: i32,
        left: i32,
    },
    /// `DefendTrustedTargetGoal`
    Defend {
        at: u64,
        whom: i32,
        found: i32,
    },
}

pub fn traits(t: &Trick) -> (u8, bool) {
    match t {
        Trick::Faceplant { .. } | Trick::Sleep { .. } => (LOOK | JUMP | MOVE, false),
        Trick::Stalk | Trick::Perch { .. } => (MOVE | LOOK, false),
        Trick::Pounce => (MOVE | JUMP, false),
        Trick::Shelter { .. } | Trick::Village { .. } | Trick::Search => (MOVE, false),
        Trick::Defend { .. } => (TARGET, false),
    }
}

pub fn state(m: &WorldMob) -> Option<Fox> {
    match m.ai.as_ref().map(|a| a.special) {
        Some(Special::Fox(f)) => Some(f),
        _ => None,
    }
}

fn fox<'a>(c: &'a mut Cx) -> &'a mut Fox {
    if !matches!(c.ai().special, Special::Fox(_)) {
        c.aim().special = Special::Fox(Fox::default());
    }
    match &mut c.aim().special {
        Special::Fox(f) => f,
        _ => unreachable!(),
    }
}

pub fn is(c: &Cx, flag: u8) -> bool {
    matches!(c.ai().special, Special::Fox(f) if f.flags & flag != 0)
}

fn set(c: &mut Cx, flag: u8, on: bool) {
    let f = fox(c);
    if on {
        f.flags |= flag;
    } else {
        f.flags &= !flag;
    }
}

/// It stops being curious before it bites.
pub fn settles(c: &mut Cx) {
    if matches!(c.ai().special, Special::Fox(_)) {
        set(c, CURIOUS, false);
    }
}

/// `clearStates`
pub fn clear(c: &mut Cx) {
    set(c, CURIOUS | CROUCHES | SLEEPS | DEFENDS | STUCK, false);
    c.mm().sitting = false;
}

/// `canMove`
pub fn stays(c: &Cx) -> bool {
    c.m().sitting || is(c, SLEEPS | STUCK)
}

fn trusted(m: &WorldMob) -> Vec<Uuid> {
    match m.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("Trusted")) {
        Some(Tag::List(l)) => l.iter().filter_map(|t| crate::vanilla::entity_state::uuid_from(Some(t))).collect(),
        _ => Vec::new(),
    }
}

/// `addTrustedEntity`; only two fit.
pub fn befriend(m: &mut WorldMob, who: Uuid) {
    let mut l = trusted(m);
    if l.contains(&who) {
        return;
    }
    if l.len() >= 2 {
        l.truncate(1);
    }
    l.push(who);
    let l = l.into_iter().map(crate::vanilla::entity_nbt::uuid_tag).collect();
    super::raids::set_note(m, "Trusted", Tag::List(l));
}

fn trusts(c: &Cx, e: &Ent) -> bool {
    let u = c.g.players.get(&e.id).map(|p| p.uuid).or_else(|| index_of(c.g, e.id).map(|i| c.g.mobs[i].uuid));
    u.is_some_and(|u| trusted(c.m()).contains(&u))
}

/// Whether it keeps away from somebody.
pub fn shies(c: &Cx, e: &Ent) -> bool {
    !is(c, DEFENDS)
        && if e.player {
            !trusts(c, e)
        } else {
            !index_of(c.g, e.id).is_some_and(|i| c.g.mobs[i].def().name == "wolf" && c.g.mobs[i].tame())
        }
}

/// `isPathClear`
fn clear_way(c: &Cx, t: &Ent) -> bool {
    let p = c.pos();
    let (dz, dx) = (t.z - p[2], t.x - p[0]);
    let k = dz / dx;
    (0..6).all(|i| {
        let f = (i as f32 / 6.0) as f64;
        let z = if k == 0.0 { 0.0 } else { dz * f };
        let x = if k == 0.0 { dx * f } else { z / k };
        (1..4).all(|y| {
            let q =
                BlockPos::new((p[0] + x).floor() as i32, (p[1] + y as f64).floor() as i32, (p[2] + z).floor() as i32);
            atomic_data::state_bits::replaceable(c.state(q))
        })
    })
}

/// `alertable`: somebody is around it would rather keep an eye on.
fn alert(c: &mut Cx) -> bool {
    let b = c.bb();
    let b = Aabb {
        min: [b.min[0] - 12.0, b.min[1] - 6.0, b.min[2] - 12.0],
        max: [b.max[0] + 12.0, b.max[1] + 6.0, b.max[2] + 12.0],
    };
    let l: Vec<Ent> = c.mobs_in(&b).chain(c.players().filter(|p| p.bb().intersects(&b))).collect();
    let cond = Cond { see: false, ..COMBAT }.range(12.0);
    for e in l {
        let n = atomic_data::entity_def(e.kind).map_or("", |d| d.name);
        let worries = if e.player {
            e.vulnerable_player()
                && !trusts(c, &e)
                && !e.sneaking
                && c.g.players.get(&e.id).is_none_or(|p| p.sleep.bed.is_none())
        } else {
            let Some(i) = index_of(c.g, e.id) else { continue };
            let m = &c.g.mobs[i];
            match n {
                "fox" => false,
                "chicken" | "rabbit" => true,
                "cat" | "wolf" | "parrot" => !m.tame(),
                _ => m.is_hostile() || !trusts(c, &e) && m.sleeping().is_none(),
            }
        };
        if worries && c.test(cond, &e) {
            return true;
        }
    }
    false
}

/// `hasShelter`
fn sheltered(c: &Cx) -> bool {
    let b = c.bb();
    let q = BlockPos::new(c.m().x.floor() as i32, b.max[1].floor() as i32, c.m().z.floor() as i32);
    !c.sky(q) && c.walk_value(q) >= 0.0
}

/// Things lying around within reach, the first one it comes across.
pub fn lies_near(c: &Cx, r: f64, ok: impl Fn(&ItemStack) -> bool) -> Option<[f64; 3]> {
    let b = c.bb().inflate(r);
    let l = c.g.dropped_items.iter().filter(|i| {
        i.dimension == c.dim && i.pickup_delay == 0 && Aabb::of_entity(i.x, i.y, i.z, 0.25, 0.25).intersects(&b)
    });
    l.filter(|i| ok(&i.item)).map(|i| [i.x, i.y, i.z]).next()
}

fn mouth(c: &Cx) -> ItemStack {
    c.m().worn(0)
}

pub fn can_use(c: &mut Cx, t: &mut Trick) -> bool {
    match t {
        Trick::Faceplant { .. } => is(c, STUCK),
        Trick::Stalk => {
            if is(c, SLEEPS | CROUCHES | CURIOUS) || c.ai().jumping {
                return false;
            }
            let Some(t) = c.target().filter(|t| t.alive) else { return false };
            let n = atomic_data::entity_def(t.kind).map_or("", |d| d.name);
            matches!(n, "chicken" | "rabbit") && c.dist2_to(&t) > 36.0
        }
        Trick::Pounce => {
            if fox(c).crouched != 3.0 {
                return false;
            }
            let Some(t) = c.target().filter(|t| t.alive) else { return false };
            // It has to look where it goes.
            let moves = super::atan2(t.vel[2], t.vel[0]);
            let still = t.vel[0] == 0.0 && t.vel[2] == 0.0;
            let side = |a: f64| (a / 90.0).round().rem_euclid(4.0);
            let goes = if still { 0.0 } else { side(moves * 180.0 / std::f64::consts::PI - 90.0) };
            if goes != side(t.yaw as f64) {
                return false;
            }
            let clear = clear_way(c, &t);
            if !clear {
                set(c, CROUCHES | CURIOUS, false);
            }
            clear
        }
        Trick::Shelter { wait, to } => {
            if is(c, SLEEPS) || c.ai().target.is_some() {
                return false;
            }
            let b = c.block();
            if c.g.thundering(c.dim) && c.sky(b) {
                return hides(c, to);
            }
            if *wait > 0 {
                *wait -= 1;
                return false;
            }
            *wait = 100;
            c.bright_outside() && c.sky(b) && !c.is_village(b) && hides(c, to)
        }
        Trick::Sleep { wait } => {
            let a = c.ai();
            a.xxa == 0.0 && a.zza == 0.0 && (may_sleep(c, wait) || is(c, SLEEPS))
        }
        Trick::Village { to } => {
            if c.ridden()
                || c.bright_outside()
                || c.rng().int(half(200)) != 0
                || stays(c)
                || is(c, DEFENDS)
                || c.ai().target.is_some()
            {
                return false;
            }
            let b = c.block();
            if c.w().sections_to_village(b) > 6 {
                return false;
            }
            let Some(p) = c.land_pos_by(15, 7, |c, p| -c.w().sections_to_village(p) as f64) else { return false };
            *to = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
            true
        }
        Trick::Search => {
            mouth(c).is_empty()
                && c.ai().target.is_none()
                && c.m().last_hurt_by.is_none()
                && !stays(c)
                && c.rng().int(half(10)) == 0
                && lies_near(c, 8.0, |_| true).is_some()
        }
        Trick::Perch { .. } => {
            c.m().last_hurt_by.is_none()
                && c.rng().f32() < 0.02
                && !is(c, SLEEPS | POUNCES | CROUCHES)
                && c.ai().target.is_none()
                && c.ai().nav.done()
                && !alert(c)
        }
        Trick::Defend { at, whom, found } => {
            if c.rng().int(half(10)) != 0 {
                return false;
            }
            for u in trusted(c.m()) {
                let p = c.g.players.values().find(|p| p.uuid == u).map(|p| (p.entity_id, p.last_hurt_by));
                let Some((id, hurt)) =
                    p.or_else(|| c.g.mobs.iter().find(|m| m.uuid == u).map(|m| (m.entity_id, m.last_hurt_by)))
                else {
                    continue;
                };
                *whom = id;
                let Some((by, when)) = hurt.filter(|h| h.1 != *at) else { return false };
                let r = c.follow_range();
                let cond = Cond { see: false, ..COMBAT }.range(r);
                let Some(e) = c.ent(by).filter(|e| !trusts(c, e)) else { return false };
                *found = by;
                // TRUSTED_TARGET_SELECTOR: those that have just hurt somebody
                let fresh = c.now.saturating_sub(when) < 600;
                return fresh && c.test(cond, &e);
            }
            false
        }
    }
}

/// `FleeSunGoal.setWantedPos`
fn hides(c: &mut Cx, to: &mut [f64; 3]) -> bool {
    let b = c.block();
    for _ in 0..10 {
        let r = c.rng();
        let (x, y, z) = (r.int(20) - 10, r.int(6) - 3, r.int(20) - 10);
        let q = BlockPos::new(b.x + x, b.y + y, b.z + z);
        if !c.sky(q) && c.walk_value(q) < 0.0 {
            *to = bottom_center(q);
            return true;
        }
    }
    false
}

fn may_sleep(c: &mut Cx, wait: &mut i32) -> bool {
    if *wait > 0 {
        *wait -= 1;
        return false;
    }
    c.bright_outside() && sheltered(c) && !alert(c) && !c.ai().in_powder_snow
}

pub fn continues(c: &mut Cx, t: &mut Trick) -> bool {
    match t {
        Trick::Faceplant { time } => is(c, STUCK) && *time > 0,
        Trick::Stalk | Trick::Search => can_use(c, t),
        Trick::Pounce => {
            if c.target().is_none_or(|t| !t.alive) {
                return false;
            }
            let y = c.vel()[1];
            (y * y >= 0.05f32 as f64 || c.ai().pitch.abs() >= 15.0 || !c.ai().on_ground) && !is(c, STUCK)
        }
        Trick::Shelter { .. } => !c.ai().nav.done(),
        Trick::Sleep { wait } => may_sleep(c, wait),
        Trick::Village { .. } => !c.ai().nav.done() && !stays(c) && !is(c, DEFENDS) && c.ai().target.is_none(),
        Trick::Perch { left, .. } => *left > 0,
        Trick::Defend { found, .. } => {
            let r = c.follow_range();
            c.ent(*found).is_some_and(|e| e.alive && c.dist2_to(&e) <= r * r)
        }
    }
}

fn looks(c: &mut Cx, x: &mut f64, z: &mut f64, time: &mut i32) {
    let d = std::f64::consts::TAU * c.rng().f64();
    (*x, *z) = (d.cos(), d.sin());
    *time = half(80 + c.rng().int(20));
}

fn leaps_at(c: &mut Cx, t: &Ent) {
    c.look_at_ent(t, 60.0, 30.0);
    let p = c.pos();
    let d = [t.x - p[0], t.y - p[1], t.z - p[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let k = if l < 1.0e-5 { 0.0 } else { 0.8 / l };
    let v = c.vel();
    c.set_vel([v[0] + d[0] * k, v[1] + 0.9, v[2] + d[2] * k]);
}

pub fn start(c: &mut Cx, t: &mut Trick) {
    match t {
        Trick::Faceplant { time } => *time = half(40),
        Trick::Stalk => {
            c.mm().sitting = false;
            set(c, STUCK, false);
        }
        Trick::Pounce => {
            c.aim().jumping = true;
            set(c, POUNCES, true);
            set(c, CURIOUS, false);
            if let Some(t) = c.target() {
                leaps_at(c, &t);
            }
            c.aim().nav.stop();
        }
        Trick::Shelter { to, .. } => {
            clear(c);
            let to = *to;
            c.go_to(to, 1.25);
        }
        Trick::Sleep { .. } => {
            c.mm().sitting = false;
            set(c, CROUCHES | CURIOUS, false);
            set(c, SLEEPS, true);
            let p = c.pos();
            let a = c.aim();
            a.jumping = false;
            a.nav.stop();
            a.mv.to(p, 0.0);
        }
        Trick::Village { .. } => clear(c),
        Trick::Search => {
            if let Some(p) = lies_near(c, 8.0, |_| true) {
                c.go_to(p, 1.2f32 as f64);
            }
        }
        Trick::Perch { x, z, time, left } => {
            looks(c, x, z, time);
            *left = 2 + c.rng().int(3);
            c.mm().sitting = true;
            c.aim().nav.stop();
        }
        Trick::Defend { at, whom, found } => {
            c.set_target(Some(*found));
            let hurt =
                c.g.players
                    .get(whom)
                    .map(|p| p.last_hurt_by)
                    .unwrap_or_else(|| index_of(c.g, *whom).and_then(|i| c.g.mobs[i].last_hurt_by));
            *at = hurt.map_or(0, |h| h.1);
            c.sound("entity.fox.aggro", 1.0, 1.0);
            set(c, DEFENDS, true);
            set(c, SLEEPS, false);
        }
    }
}

pub fn stop(c: &mut Cx, t: &mut Trick) {
    match t {
        Trick::Faceplant { .. } => set(c, STUCK, false),
        Trick::Stalk => {
            let t = c.target().filter(|t| clear_way(c, t));
            set(c, CURIOUS | CROUCHES, t.is_some());
            if let Some(t) = t {
                c.aim().nav.stop();
                c.look_at_ent(&t, 10.0, 40.0);
            }
        }
        Trick::Pounce => {
            set(c, CROUCHES | CURIOUS | POUNCES, false);
            fox(c).crouched = 0.0;
        }
        Trick::Shelter { .. } => c.aim().nav.stop(),
        Trick::Sleep { wait } => {
            *wait = c.rng().int(half(140));
            clear(c);
        }
        Trick::Perch { .. } => c.mm().sitting = false,
        Trick::Defend { .. } => c.set_target(None),
        _ => {}
    }
}

pub fn run(c: &mut Cx, t: &mut Trick) {
    match t {
        Trick::Faceplant { time } => *time -= 1,
        Trick::Stalk => {
            let Some(t) = c.target() else { return };
            c.look_at_ent(&t, 10.0, 40.0);
            if c.dist2_to(&t) <= 36.0 {
                set(c, CURIOUS | CROUCHES, true);
                c.aim().nav.stop();
            } else {
                c.go_to_ent(&t, 1.5);
            }
        }
        Trick::Pounce => {
            let t = c.target();
            if let Some(t) = &t {
                c.look_at_ent(t, 60.0, 30.0);
            }
            if !is(c, STUCK) {
                let v = c.vel();
                let a = c.aim();
                if v[1] * v[1] < 0.03f32 as f64 && a.pitch != 0.0 {
                    a.pitch *= 0.8;
                } else {
                    let flat = (v[0] * v[0] + v[2] * v[2]).sqrt();
                    let len = (flat * flat + v[1] * v[1]).sqrt();
                    a.pitch = ((-v[1]).signum() * (flat / len).acos() * 180.0 / std::f32::consts::PI as f64) as f32;
                }
            }
            if let Some(t) = t.filter(|t| c.dist2_to(t) <= 4.0) {
                c.attack(&t);
            } else if c.ai().pitch > 0.0
                && c.ai().on_ground
                && c.vel()[1] as f32 != 0.0
                && atomic_data::block_def_for_state(c.state(c.block())).name == "snow"
            {
                c.aim().pitch = 60.0;
                c.set_target(None);
                set(c, STUCK, true);
            }
        }
        Trick::Village { to } => {
            let p = c.pos();
            if c.ai().nav.done() && c.dist2([to.x as f64 + 0.5, to.y as f64 + 0.5, to.z as f64 + 0.5]) >= 100.0 {
                let t = bottom_center(*to);
                let t = [0, 1, 2].map(|k| (p[k] - t[k]) * 0.4 + t[k]);
                let d = [0, 1, 2].map(|k| t[k] - p[k]);
                let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-9);
                let q = [0, 1, 2].map(|k| p[k] + d[k] / l * 10.0);
                walk_on(c, q[0], q[2]);
            }
        }
        Trick::Search => {
            if mouth(c).is_empty() {
                if let Some(p) = lies_near(c, 8.0, |_| true) {
                    c.go_to(p, 1.2f32 as f64);
                }
            }
        }
        Trick::Perch { x, z, time, left } => {
            *time -= 1;
            if *time <= 0 {
                *left -= 1;
                looks(c, x, z, time);
            }
            let p = c.pos();
            let y = c.eye_y();
            c.look_at([p[0] + *x, y, p[2] + *z], 10.0, 40.0);
        }
        _ => {}
    }
}

/// On to the surface at a column, or anywhere near.
fn walk_on(c: &mut Cx, x: f64, z: f64) {
    let (x, z) = (x.floor() as i32, z.floor() as i32);
    let y = c.w().height(HeightmapKind::MotionBlockingNoLeaves, x, z);
    if !c.go_to([x as f64, y as f64, z as f64], 1.0) {
        let b = c.block();
        let (x, z) = (b.x - 8 + c.rng().int(16), b.z - 8 + c.rng().int(16));
        let y = c.w().height(HeightmapKind::MotionBlockingNoLeaves, x, z);
        c.go_to([x as f64, y as f64, z as f64], 1.0);
    }
}

/// Goals every fox has for prey; which comes first depends on where it is from.
pub fn prey(snowy: bool) -> [(i32, Goal); 3] {
    use super::goals::{nearest, Class};
    let fish = match nearest(Class::SchoolingFish, false) {
        Goal::Nearest { class, see, reach, pred, memory, unseen, found, wild_only, .. } => {
            Goal::Nearest { class, interval: 20, see, reach, pred, memory, unseen, found, wild_only }
        }
        g => g,
    };
    let (land, water) = if snowy { (6, 4) } else { (4, 6) };
    [(land, nearest(Class::FoxPrey, false)), (land, nearest(Class::BabyTurtle, false)), (water, fish)]
}

/// The first part of `Fox.aiStep`: what it carries is eaten in time.
pub fn before(c: &mut Cx) {
    let s = mouth(c);
    let eats = !s.is_empty()
        && crate::vanilla::traits::has(&s, "food")
        && c.ai().target.is_none()
        && c.ai().on_ground
        && !is(c, SLEEPS);
    let f = fox(c);
    f.since_eaten += 1;
    let t = f.since_eaten;
    if eats {
        if t > 600 {
            let (id, at) = (c.id, c.i);
            let left = c.rt.mob_eats(c.g, at, s);
            if !c.sync() || c.id != id {
                return;
            }
            c.mm().wear(0, left);
            fox(c).since_eaten = 0;
        } else if t > 560 && c.rng().f32() < 0.1 {
            c.sound("entity.fox.eat", 1.0, 1.0);
            c.event(45);
        }
    }
    if c.target().is_none_or(|t| !t.alive) {
        set(c, CROUCHES | CURIOUS, false);
    }
    if is(c, SLEEPS) {
        let a = c.aim();
        (a.jumping, a.xxa, a.zza) = (false, 0.0, 0.0);
    }
}

/// The rest of `aiStep` and `tick`
pub fn after(c: &mut Cx) {
    if is(c, DEFENDS) {
        if c.ai().target.is_none() {
            set(c, DEFENDS, false);
        } else if c.rng().f32() < 0.05 {
            c.sound("entity.fox.aggro", 1.0, 1.0);
        }
    }
    let wet = c.ai().in_water;
    if wet || c.ai().target.is_some() || c.g.thundering(c.dim) {
        set(c, SLEEPS, false);
    }
    if wet || is(c, SLEEPS) {
        c.mm().sitting = false;
    }
    if is(c, STUCK) && c.rng().f32() < 0.2 {
        let b = c.block();
        let st = c.state(b);
        c.g.level_event(c.dim, 2001, b, st as i32, false, c.rt.compression());
    }
    let low = is(c, CROUCHES);
    let f = fox(c);
    f.crouched = if low { (f.crouched + 0.2).min(3.0) } else { 0.0 };
}

/// `canHoldItem`
pub fn can_hold(c: &Cx, s: &ItemStack) -> bool {
    let has = mouth(c);
    let food = |s: &ItemStack| crate::vanilla::traits::has(s, "food");
    let hungry = matches!(c.ai().special, Special::Fox(f) if f.since_eaten > 0);
    has.is_empty() || hungry && food(s) && !food(&has)
}

/// `pickUpItem`: one of them, and what it had before is spat out. How many it takes away.
pub fn picks(c: &mut Cx, s: ItemStack) -> u8 {
    let p = c.pos();
    if s.count > 1 {
        let rest = ItemStack { count: s.count - 1, ..s };
        c.rt.spawn_dropped_item_locked(c.g, c.dim, rest, p[0], p[1], p[2]);
    }
    let old = mouth(c);
    if !old.is_empty() {
        let (yaw, pitch) = (c.m().yaw * RAD, c.ai().pitch * RAD);
        let look = [-sin(yaw) * cos(pitch), cos(yaw) * cos(pitch)];
        c.sound("entity.fox.spit", 1.0, 1.0);
        c.rt.spawn_dropped_item_locked(c.g, c.dim, old, p[0] + look[0] as f64, p[1] + 1.0, p[2] + look[1] as f64);
        if let Some(i) = c.g.dropped_items.last_mut() {
            i.pickup_delay = 40;
        }
    }
    let m = c.mm();
    m.wear(0, ItemStack { count: 1, ..s });
    m.always_drop(0);
    fox(c).since_eaten = 0;
    s.count
}

/// Berries it can reach (`FoxEatBerriesGoal.isValidTarget`).
pub fn berries(st: u16) -> bool {
    use atomic_data::block_state::get_property;
    let n = atomic_data::block_def_for_state(st).name;
    n == "sweet_berry_bush" && matches!(get_property(st, "age"), Some("2" | "3"))
        || n.starts_with("cave_vines") && get_property(st, "berries") == Some("true")
}

/// `onReachedTarget`
pub fn picks_berries(c: &mut Cx, p: BlockPos) {
    use atomic_data::block_state::{get_property, with_property};
    if !c.mob_griefing() {
        return;
    }
    let st = c.state(p);
    if !berries(st) {
        return;
    }
    let item = |n: &str, k: u8| ItemStack::new(atomic_data::item_id_by_name(n).unwrap_or(0) as i32, k);
    let at = [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
    let id = c.id;
    if atomic_data::block_def_for_state(st).name == "sweet_berry_bush" {
        let mut n = 1 + c.rng().int(2) + (get_property(st, "age") == Some("3")) as i32;
        if mouth(c).is_empty() {
            c.mm().wear(0, item("sweet_berries", 1));
            n -= 1;
        }
        if n > 0 && c.g.rules(c.dim).get_bool(crate::vanilla::gamerules::rule::DO_TILE_DROPS) {
            c.rt.spawn_dropped_item_locked(c.g, c.dim, item("sweet_berries", n as u8), at[0], at[1], at[2]);
        }
        c.sound("block.sweet_berry_bush.pick_berries", 1.0, 1.0);
        c.set_block(p, with_property(st, "age", "1").unwrap_or(st), 2);
    } else {
        c.rt.spawn_dropped_item_locked(c.g, c.dim, item("glow_berries", 1), at[0], at[1], at[2]);
        let pitch = 0.8 + c.rng().f32() * 0.4;
        c.g.play_sound(
            c.dim,
            (at[0], at[1], at[2]),
            "block.cave_vines.pick_berries",
            4,
            1.0,
            pitch,
            None,
            c.rt.compression(),
        );
        c.set_block(p, with_property(st, "berries", "false").unwrap_or(st), 2);
    }
    c.g.block_event(c.dim, atomic_world::sculk::Event::BlockChange, p, id);
}

//! What patrols and raiders do: long walks behind a leader, picking up their banner, raiding a
//! village, celebrating; and the spells of evokers and illusioners.

use super::goals::{half, Class, COMBAT, LOOK, MOVE, PEACEFUL, TARGET};
use super::nav::bottom_center;
use super::raids::{forget, is_banner, note, set_note, wear_banner, Status};
use super::special::Special;
use super::{cos, sin, Cx, Ent};
use crate::combat::effect_id;
use crate::mob_ai::{GenericEntity, WorldMob};
use crate::vanilla::nbt::{Compound, Tag};
use atomic_protocol::packets::encode_take_item_entity;
use atomic_protocol::types::BlockPos;
use atomic_world::poi::{Occupancy, HOME};
use atomic_world::vredstone::{face_sturdy, rel, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use std::f64::consts::{FRAC_PI_2, PI};
use uuid::Uuid;

/// `SpellcasterIllager.IllagerSpell`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spell {
    Vex = 1,
    Fangs,
    Wololo,
    Disappear,
    Blindness,
}

impl Spell {
    /// Warm-up, how long it takes and how often it may be.
    fn times(self) -> (i32, i32, u32) {
        match self {
            Spell::Vex => (20, 100, 340),
            Spell::Fangs => (20, 40, 100),
            Spell::Wololo => (40, 60, 140),
            Spell::Disappear => (20, 20, 340),
            Spell::Blindness => (20, 20, 180),
        }
    }

    fn sound(self) -> &'static str {
        match self {
            Spell::Vex => "entity.evoker.prepare_summon",
            Spell::Fangs => "entity.evoker.prepare_attack",
            Spell::Wololo => "entity.evoker.prepare_wololo",
            Spell::Disappear => "entity.illusioner.prepare_mirror",
            Spell::Blindness => "entity.illusioner.prepare_blindness",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Raiding {
    /// `LongDistancePatrolGoal`
    Patrol { until: i64 },
    /// `ObtainRaidLeaderBannerGoal`; `avoid`: a banner out of reach, and until when.
    Banner { item: i32, avoid: (i32, i64) },
    /// `PathfindToRaidGoal`
    ToRaid { next: u32 },
    /// `RaiderMoveThroughVillageGoal`
    Through { to: BlockPos, seen: [Option<BlockPos>; 2], stuck: bool },
    Celebrate,
    /// `HoldGroundAttackGoal`
    Hold,
    /// `SpellcasterCastingSpellGoal`
    Casting,
    Cast { spell: Spell, delay: i32, next: u32, last: i32 },
    /// `NearestHealableRaiderTargetGoal`
    Heal { cooldown: i32 },
    /// `VexCopyOwnerTargetGoal`
    OwnersTarget,
}

/// Goals every raider has, before those of its kind.
pub fn shared() -> [(i32, Raiding); 5] {
    [
        (4, Raiding::Patrol { until: -1 }),
        (1, Raiding::Banner { item: 0, avoid: (0, 0) }),
        (3, Raiding::ToRaid { next: 0 }),
        (4, Raiding::Through { to: BlockPos::new(0, 0, 0), seen: [None; 2], stuck: false }),
        (5, Raiding::Celebrate),
    ]
}

fn flag(m: &WorldMob, k: &str) -> bool {
    note(m, k).unwrap_or(0) != 0
}

pub fn place(m: &WorldMob, k: &str) -> Option<BlockPos> {
    match m.keep.as_ref()?.nbt.as_ref()?.get(k)? {
        Tag::IntArray(a) if a.len() == 3 => Some(BlockPos::new(a[0], a[1], a[2])),
        _ => None,
    }
}

fn set_place(m: &mut WorldMob, k: &str, p: BlockPos) {
    set_note(m, k, Tag::IntArray(vec![p.x, p.y, p.z]));
}

fn casting(c: &Cx) -> bool {
    matches!(c.ai().special, Special::Illager { casting, .. } if casting > 0)
}

fn in_raid(c: &Cx) -> bool {
    c.g.raid_of(c.m()).is_some_and(|r| r.active())
}

/// In a raid that is not over yet.
fn raiding(c: &Cx) -> bool {
    c.g.raid_of(c.m()).is_some_and(|r| r.active() && !r.over())
}

fn village(c: &mut Cx) -> bool {
    let (dim, p) = (c.dim, c.block());
    c.rt.is_village(c.g, dim, p)
}

fn top(c: &Cx, x: i32, z: i32) -> BlockPos {
    BlockPos::new(x, c.w().height(HeightmapKind::MotionBlockingNoLeaves, x, z), z)
}

/// Closer than `d` to the middle of a block (`closerToCenterThan`).
fn closer(c: &Cx, p: BlockPos, d: f64) -> bool {
    c.dist2([p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]) < d * d
}

fn corner(p: BlockPos) -> [f64; 3] {
    [p.x as f64, p.y as f64, p.z as f64]
}

/// Lies here a banner this one wants?
fn banner(c: &mut Cx, avoid: (i32, i64)) -> Option<i32> {
    let r = c.follow_range();
    let b = c.bb();
    let near = |v: f64, k: usize, d: f64| v + 0.125 > b.min[k] - d && v - 0.125 < b.max[k] + d;
    let now = c.now as i64;
    let l = c.g.dropped_items.iter().filter(|i| i.dimension == c.dim && i.pickup_delay == 0);
    let l = l.filter(|i| near(i.x, 0, r) && near(i.y, 1, 8.0) && near(i.z, 2, r) && is_banner(&i.item));
    l.filter(|i| i.entity_id != avoid.0 || now >= avoid.1).map(|i| i.entity_id).next()
}

fn no_banner(c: &Cx) -> bool {
    let m = c.m();
    let led = c.g.raid_of(m).is_some_and(|r| {
        let wave = note(m, "Wave").unwrap_or(0);
        r.leaders.iter().any(|l| l.0 == wave && super::index_of(c.g, l.1).is_some())
    });
    !c.mob_griefing()
        || !raiding(c)
        || matches!(c.name(), "ravager" | "witch")
        || m.equipment.as_ref().is_some_and(|e| is_banner(&e[5]))
        || led
}

pub fn traits(g: &Raiding) -> (u8, bool) {
    match g {
        Raiding::Hold => (MOVE | LOOK, true),
        Raiding::Casting => (MOVE | LOOK, false),
        Raiding::Celebrate | Raiding::Cast { .. } => (0, false),
        Raiding::Heal { .. } | Raiding::OwnersTarget => (TARGET, false),
        _ => (MOVE, false),
    }
}

fn owner_target(c: &Cx) -> Option<Ent> {
    let Tag::IntArray(a) = c.m().keep.as_ref()?.nbt.as_ref()?.get("owner")? else { return None };
    let u = Uuid::from_u128(a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128));
    let o = c.g.mobs.iter().find(|m| m.uuid == u && m.health > 0.0)?;
    c.ent(o.ai.as_ref()?.target?)
}

pub fn can_use(c: &mut Cx, g: &mut Raiding) -> bool {
    match g {
        Raiding::Patrol { until } => {
            let m = c.m();
            flag(m, "Patrolling") && c.ai().target.is_none() && !c.ridden() && place(m, "patrol_target").is_some() && c.now as i64 >= *until
        }
        Raiding::Banner { item, avoid } => {
            if no_banner(c) {
                return false;
            }
            let Some(id) = banner(c, *avoid) else { return false };
            let Some(p) = c.g.dropped_items.iter().find(|i| i.entity_id == id).map(|i| [i.x, i.y, i.z]) else { return false };
            let to = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
            if c.path_to_block(to, 1).is_some_and(|p| p.reached) {
                *item = id;
                return true;
            }
            *avoid = (id, c.now as i64 + 600);
            false
        }
        Raiding::ToRaid { .. } => c.ai().target.is_none() && !c.ridden() && raiding(c) && !village(c),
        Raiding::Through { to, seen, .. } => {
            if !raiding(c) || c.ai().target.is_some() {
                return false;
            }
            let at = c.block();
            c.index_pois(at, 48);
            let l: Vec<BlockPos> = c.w().pois_near(at, 48, Occupancy::Any, |k| k == HOME).iter().map(|p| p.pos).filter(|p| !seen.contains(&Some(*p))).collect();
            if l.is_empty() {
                return false;
            }
            *to = l[c.rng().int(l.len() as i32) as usize];
            true
        }
        Raiding::Celebrate => c.ai().target.is_none() && c.g.raid_of(c.m()).is_some_and(|r| r.status == Status::Loss),
        Raiding::Hold => {
            let m = c.m();
            let by_player = m.last_hurt_by.is_some_and(|(id, _)| c.g.players.contains_key(&id));
            c.g.raid_of(m).is_none() && flag(m, "Patrolling") && c.ai().target.is_some() && !c.ai().aggressive && !by_player
        }
        Raiding::Casting => casting(c),
        Raiding::Cast { spell, next, last, .. } => {
            let now = c.ai().tick_count;
            if casting(c) || now < *next {
                return false;
            }
            let t = c.target().filter(|t| t.alive);
            match spell {
                Spell::Wololo => {
                    if c.ai().target.is_some() || !c.mob_griefing() {
                        return false;
                    }
                    let l = c.around(Class::Is("sheep"), 16.0, 4.0);
                    let blue = |c: &Cx, e: &Ent| super::index_of(c.g, e.id).is_some_and(|i| c.g.mobs[i].color == 11);
                    let l: Vec<i32> = l.into_iter().filter(|e| blue(c, e) && c.test(PEACEFUL.range(10.0), e)).map(|e| e.id).collect();
                    if l.is_empty() {
                        return false;
                    }
                    let id = l[c.rng().int(l.len() as i32) as usize];
                    if let Special::Illager { sheep, .. } = &mut c.aim().special {
                        *sheep = id;
                    }
                    true
                }
                Spell::Vex => {
                    let Some(_) = t else { return false };
                    let l = c.around(Class::Is("vex"), 16.0, 16.0);
                    let n = l.into_iter().filter(|e| c.test(PEACEFUL.range(16.0).blind(), e)).count() as i32;
                    c.rng().int(8) + 1 > n
                }
                Spell::Fangs => t.is_some(),
                Spell::Disappear => t.is_some() && !c.m().ext.as_ref().is_some_and(|e| e.effects.has(effect_id::INVISIBILITY)),
                Spell::Blindness => {
                    // isHarderThan(NORMAL)
                    let p = c.pos();
                    let b = c.g.birth_at(c.dim, p, super::birth::Reason::Natural);
                    t.is_some_and(|t| t.id != *last) && b.effective > 2.0
                }
            }
        }
        Raiding::Heal { cooldown } => {
            // Counted down twice for every look (aiStep).
            *cooldown -= 2;
            if *cooldown > 0 || !c.rng().bool() || !in_raid(c) {
                return false;
            }
            let r = c.follow_range();
            let l: Vec<Ent> = c.around(Class::Raider, r, 4.0).into_iter().filter(|e| atomic_data::entity_def(e.kind).is_some_and(|d| d.name != "witch")).collect();
            let from = [c.pos()[0], c.eye_y(), c.pos()[2]];
            let t = c.nearest_of(l, COMBAT.range(r), from, super::goals::Pred::Any);
            c.set_target(t.map(|t| t.id));
            t.is_some()
        }
        Raiding::OwnersTarget => owner_target(c).is_some_and(|t| c.test(PEACEFUL.blind(), &t)),
    }
}

pub fn continues(c: &mut Cx, g: &mut Raiding) -> bool {
    match g {
        Raiding::Banner { item, .. } => {
            !c.ai().nav.done() && !no_banner(c) && c.g.dropped_items.iter().any(|i| i.entity_id == *item)
        }
        Raiding::ToRaid { .. } => raiding(c) && !village(c),
        Raiding::Through { to, stuck, .. } => {
            let w = c.dims().0;
            !c.ai().nav.done() && c.ai().target.is_none() && !closer(c, *to, w + 1.0) && !*stuck
        }
        Raiding::Cast { spell: Spell::Wololo, delay, .. } => {
            matches!(c.ai().special, Special::Illager { sheep, .. } if sheep != 0) && *delay > 0
        }
        Raiding::Cast { delay, .. } => *delay > 0 && c.target().is_some_and(|t| t.alive),
        Raiding::Heal { .. } => {
            let r = c.follow_range();
            c.target().is_some_and(|t| t.alive && c.dist2_to(&t) <= r * r && c.sees(&t))
        }
        _ => can_use(c, g),
    }
}

pub fn start(c: &mut Cx, g: &mut Raiding) {
    match g {
        Raiding::Banner { item, .. } => {
            if let Some(p) = c.g.dropped_items.iter().find(|i| i.entity_id == *item).map(|i| [i.x, i.y, i.z]) {
                c.go_to_within(p, 1, 1.15f32 as f64);
            }
        }
        Raiding::Through { to, stuck, .. } => {
            c.mm().no_action = 0;
            c.go_to(corner(*to), 1.05f32 as f64);
            *stuck = false;
        }
        Raiding::Celebrate => celebrating(c, true),
        Raiding::Hold => {
            c.aim().nav.stop();
            let t = c.ai().target;
            shout(c, |m| {
                if let Some(a) = m.ai.as_mut() {
                    a.target = t;
                }
            });
        }
        Raiding::Casting => c.aim().nav.stop(),
        Raiding::Cast { spell, delay, next, last } => {
            let (warm, takes, every) = spell.times();
            *delay = half(warm);
            *next = c.ai().tick_count + every;
            if let Special::Illager { casting, spell: now, .. } = &mut c.aim().special {
                *casting = takes;
                *now = *spell as u8;
            }
            c.sound(spell.sound(), 1.0, 1.0);
            if let Some(t) = c.ai().target {
                *last = t;
            }
        }
        Raiding::Heal { cooldown } => *cooldown = half(200),
        Raiding::OwnersTarget => {
            let t = owner_target(c).map(|t| t.id);
            c.set_target(t);
        }
        _ => {}
    }
}

pub fn stop(c: &mut Cx, g: &mut Raiding) {
    match g {
        Raiding::Banner { item, .. } => *item = 0,
        Raiding::Through { to, seen, .. } if closer(c, *to, 1.0) => *seen = [seen[1], Some(*to)],
        Raiding::Celebrate => celebrating(c, false),
        Raiding::Hold => {
            if let Some(t) = c.ai().target {
                shout(c, |m| {
                    if let Some(a) = m.ai.as_mut() {
                        a.target = Some(t);
                        a.aggressive = true;
                    }
                });
                c.aim().aggressive = true;
            }
        }
        Raiding::Casting => {
            if let Special::Illager { spell, .. } = &mut c.aim().special {
                *spell = 0;
            }
        }
        Raiding::Cast { spell: Spell::Wololo, .. } => {
            if let Special::Illager { sheep, .. } = &mut c.aim().special {
                *sheep = 0;
            }
        }
        Raiding::Heal { .. } | Raiding::OwnersTarget => c.set_target(None),
        _ => {}
    }
}

fn celebrating(c: &mut Cx, v: bool) {
    c.aim().celebrating = v;
}

/// Raiders within eight blocks hear of it.
fn shout(c: &mut Cx, f: impl Fn(&mut WorldMob)) {
    for e in c.around(Class::Raider, 8.0, 8.0) {
        if c.test(PEACEFUL.range(8.0).blind(), &e) {
            if let Some(i) = super::index_of(c.g, e.id) {
                f(&mut c.g.mobs[i]);
            }
        }
    }
}

pub fn tick(c: &mut Cx, g: &mut Raiding) {
    match g {
        Raiding::Patrol { until } => patrol(c, until),
        Raiding::Banner { item, .. } => {
            let Some(k) = c.g.dropped_items.iter().position(|i| i.entity_id == *item) else { return };
            let i = &c.g.dropped_items[k];
            if c.dist2([i.x, i.y, i.z]) >= 1.414 * 1.414 {
                return;
            }
            let (id, n) = (i.entity_id, i.item.count as i32);
            let old = c.m().equipment.as_ref().map(|e| e[5]).filter(|s| !s.is_empty());
            if let Some(s) = old {
                let p = c.pos();
                c.rt.spawn_dropped_item_locked(c.g, c.dim, s, p[0], p[1], p[2]);
            }
            wear_banner(c.mm());
            set_note(c.mm(), "PatrolLeader", Tag::Byte(1));
            set_note(c.mm(), "Patrolling", Tag::Byte(1));
            let pkt = encode_take_item_entity(id, c.id, n, c.rt.compression());
            c.g.to_watchers(id, pkt);
            c.g.dropped_items.remove(k);
            let (me, wave) = (c.id, note(c.m(), "Wave").unwrap_or(0));
            if let Some(raid) = note(c.m(), "RaidId") {
                if let Some(r) = c.g.state.raids.iter_mut().find(|r| r.id == raid) {
                    r.leaders.retain(|l| l.0 != wave);
                    r.leaders.push((wave, me));
                }
            }
        }
        Raiding::ToRaid { next } => {
            let Some((center, id, wave)) = c.g.raid_of(c.m()).filter(|r| r.active()).map(|r| (r.center(), r.id, r.groups)) else { return };
            if c.ai().tick_count > *next {
                *next = c.ai().tick_count + 20;
                for e in c.around(Class::Raider, 16.0, 16.0) {
                    let Some(i) = super::index_of(c.g, e.id) else { continue };
                    let m = &c.g.mobs[i];
                    if flag(m, "CanJoinRaid") && m.no_action <= 2400 && c.g.raid_of(m).is_none_or(|r| !r.active()) {
                        c.rt.recruit(c.g, i, id, wave);
                    }
                }
            }
            if c.ai().nav.done() {
                if let Some(p) = c.random_pos_towards(15, 4, bottom_center(center), FRAC_PI_2) {
                    c.go_to(p, 1.0);
                }
            }
        }
        Raiding::Through { to, stuck, .. } => {
            if c.ai().nav.done() {
                let t = bottom_center(*to);
                match c.random_pos_towards(16, 7, t, PI / 10.0).or_else(|| c.random_pos_towards(8, 7, t, FRAC_PI_2)) {
                    Some(p) => {
                        c.go_to(p, 1.05f32 as f64);
                    }
                    None => *stuck = true,
                }
            }
        }
        Raiding::Celebrate => {
            if c.rng().int(half(100)) == 0 {
                let n = c.name();
                let s = if n == "illusioner" { "entity.illusioner.ambient".to_string() } else { format!("entity.{n}.celebrate") };
                let pitch = 1.0 + (c.rng().f32() - c.rng().f32()) * 0.2;
                c.sound(&s, 1.0, pitch);
            }
            if c.m().vehicle.is_none() && c.rng().int(half(50)) == 0 {
                c.aim().jump = true;
            }
        }
        Raiding::Hold => {
            let Some(t) = c.target() else { return };
            if c.dist2_to(&t) > 100.0 {
                c.look_at_ent(&t, 30.0, 30.0);
                if c.rng().int(50) == 0 {
                    c.rt.mob_sound(c.g, &c.g.mobs[c.i], super::sounds::Kind::Ambient);
                }
            } else {
                c.aim().aggressive = true;
            }
        }
        Raiding::Casting => {
            let sheep = if let Special::Illager { sheep, .. } = c.ai().special { sheep } else { 0 };
            if let Some(t) = c.target().or_else(|| c.ent(sheep)) {
                let n = c.name();
                let (y, x) = (super::control::head_speed(n), super::control::max_head_pitch(n));
                c.look_at_ent(&t, y, x);
            }
        }
        Raiding::Cast { spell, delay, .. } => {
            *delay -= 1;
            if *delay == 0 {
                cast(c, *spell);
                let s = if c.name() == "evoker" { "entity.evoker.cast_spell" } else { "entity.illusioner.cast_spell" };
                c.sound(s, 1.0, 1.0);
            }
        }
        Raiding::Heal { .. } | Raiding::OwnersTarget => {}
    }
}

fn patrol(c: &mut Cx, until: &mut i64) {
    if !c.ai().nav.done() {
        return;
    }
    let leads = flag(c.m(), "PatrolLeader");
    let near: Vec<i32> = c.around(Class::Raider, 16.0, 16.0).into_iter().map(|e| e.id).collect();
    let near: Vec<i32> =
        near.into_iter().filter(|id| super::index_of(c.g, *id).is_some_and(|i| c.g.raid_of(&c.g.mobs[i]).is_none_or(|r| !r.active()))).collect();
    let Some(to) = place(c.m(), "patrol_target") else { return };
    if near.is_empty() {
        set_note(c.mm(), "Patrolling", Tag::Byte(0));
        return;
    }
    if leads && closer(c, to, 10.0) {
        find_target(c.mm());
        return;
    }
    // A little to the side of the straight way
    let (t, p) = (bottom_center(to), c.pos());
    let d = [p[0] - t[0], p[1] - t[1], p[2] - t[2]];
    let (co, s) = (cos(90.0) as f64, sin(90.0) as f64);
    let t = [(d[0] * co + d[2] * s) * 0.4 + t[0], d[1] * 0.4 + t[1], (d[2] * co - d[0] * s) * 0.4 + t[2]];
    let d = [t[0] - p[0], t[1] - p[1], t[2] - p[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let k = if len < 1.0e-5 { 0.0 } else { 10.0 / len };
    let q = top(c, (d[0] * k + p[0]).floor() as i32, (d[2] * k + p[2]).floor() as i32);
    if !c.go_to(corner(q), if leads { 0.595 } else { 0.7 }) {
        let b = c.block();
        let (x, z) = (b.x - 8 + c.rng().int(16), b.z - 8 + c.rng().int(16));
        let q = top(c, x, z);
        c.go_to(corner(q), 0.7);
        *until = c.now as i64 + 200;
    } else if leads {
        for id in near {
            if let Some(i) = super::index_of(c.g, id) {
                set_place(&mut c.g.mobs[i], "patrol_target", q);
                set_note(&mut c.g.mobs[i], "Patrolling", Tag::Byte(1));
            }
        }
    }
}

/// `findPatrolTarget`
pub fn find_target(m: &mut WorldMob) {
    let mut r = super::Rng(m.uuid.as_u128() as u64 ^ m.x.to_bits() ^ m.z.to_bits().rotate_left(17));
    let p = BlockPos::new(m.x.floor() as i32 - 500 + r.int(1000), m.y.floor() as i32, m.z.floor() as i32 - 500 + r.int(1000));
    set_place(m, "patrol_target", p);
    set_note(m, "Patrolling", Tag::Byte(1));
}

fn cast(c: &mut Cx, spell: Spell) {
    match spell {
        Spell::Fangs => {
            let Some(t) = c.target() else { return };
            let p = c.pos();
            let (lo, hi) = (t.y.min(p[1]), t.y.max(p[1]) + 1.0);
            let a = crate::mob::atan2(t.z - p[2], t.x - p[0]) as f32;
            let pi = std::f32::consts::PI;
            let put = |c: &mut Cx, a: f32, d: f64, turn: f32, wait: i32| {
                fang(c, p[0] + cos(a) as f64 * d, p[2] + sin(a) as f64 * d, lo, hi, turn, wait);
            };
            if c.dist2_to(&t) < 9.0 {
                for i in 0..5 {
                    let b = a + i as f32 * pi * 0.4;
                    put(c, b, 1.5, b, 0);
                }
                for i in 0..8 {
                    let b = a + i as f32 * pi * 2.0 / 8.0 + pi * 2.0 / 5.0;
                    put(c, b, 2.5, b, 3);
                }
            } else {
                for i in 0..16 {
                    put(c, a, 1.25 * (i + 1) as f64, a, i);
                }
            }
        }
        Spell::Vex => {
            let Some(kind) = atomic_data::entity_id_by_name("vex") else { return };
            let (b, owner) = (c.block(), c.m().uuid);
            for _ in 0..3 {
                let q = BlockPos::new(b.x - 2 + c.rng().int(5), b.y + 1, b.z - 2 + c.rng().int(5));
                let at = [q.x as f64 + 0.5, q.y as f64, q.z as f64 + 0.5];
                let mut m = WorldMob::new(c.rt.alloc_entity_id(), Uuid::new_v4(), kind, c.dim, at[0], at[1], at[2]);
                let birth = c.g.birth_at(c.dim, at, super::birth::Reason::Event);
                super::birth::be_born(&mut m, &birth, &mut Default::default(), c.rng());
                let u = owner.as_u128();
                set_note(&mut m, "owner", Tag::IntArray((0..4).map(|k| (u >> (96 - 32 * k)) as u32 as i32).collect()));
                set_place(&mut m, "bound_pos", q);
                m.keep_mut().life = 20 * (30 + c.rng().int(90));
                c.rt.add_mob(c.g, m);
            }
        }
        Spell::Wololo => {
            let Special::Illager { sheep, .. } = c.ai().special else { return };
            if let Some(i) = super::index_of(c.g, sheep).filter(|i| c.g.mobs[*i].health > 0.0) {
                c.g.mobs[i].color = 14;
                c.rt.sync_sheep(c.g, i);
            }
        }
        Spell::Disappear => {
            let me = c.id;
            c.rt.add_effect(c.g, me, effect_id::INVISIBILITY, 0, 1200);
        }
        Spell::Blindness => {
            if let Some(t) = c.ai().target {
                c.rt.add_effect(c.g, t, effect_id::BLINDNESS, 0, 400);
            }
        }
    }
}

/// `createSpellEntity`: fangs come out of the first firm ground from above.
fn fang(c: &mut Cx, x: f64, z: f64, lo: f64, hi: f64, turn: f32, wait: i32) {
    let mut p = BlockPos::new(x.floor() as i32, hi.floor() as i32, z.floor() as i32);
    let y = loop {
        let below = rel(p, Dir::Down);
        if face_sturdy(c.state(below), Dir::Up) {
            break p.y as f64 + atomic_data::collision_boxes(c.state(p)).iter().map(|b| b[4]).fold(0.0, f64::max);
        }
        p = below;
        if p.y < lo.floor() as i32 - 1 {
            return;
        }
    };
    let mut n = Compound::new();
    n.put("Warmup", Tag::Int(wait));
    let u = c.m().uuid.as_u128();
    n.put("Owner", Tag::IntArray((0..4).map(|k| (u >> (96 - 32 * k)) as u32 as i32).collect()));
    c.g.generic_entities.push(GenericEntity {
        entity_id: c.rt.alloc_entity_id(),
        uuid: Uuid::new_v4(),
        entity_type_id: atomic_data::entity_id_by_name("evoker_fangs").unwrap_or(0),
        dimension: c.dim,
        x,
        y,
        z,
        yaw: turn * 180.0 / std::f32::consts::PI,
        pitch: 0.0,
        vel: [0.0; 3],
        age: 0,
        state: [0; 5],
        collided: false,
        nbt: Some(Box::new(n)),
    });
}

/// `Raider.aiStep` and `SpellcasterIllager.customServerAiStep`
pub fn step(c: &mut Cx) {
    if !c.g.state.raids.is_empty() {
        if c.now % 20 == 0 {
            let i = c.i;
            c.rt.raider_joins(c.g, i);
        }
        if note(c.m(), "RaidId").is_some() {
            let golem = |e: &Ent| atomic_data::entity_def(e.kind).is_some_and(|d| d.name == "iron_golem");
            if c.target().is_some_and(|t| t.player || golem(&t)) {
                c.mm().no_action = 0;
            }
        }
    } else if note(c.m(), "RaidId").is_some() {
        forget(c.mm(), "RaidId");
    }
    if c.name() == "vindicator" {
        // Doors are only for raids.
        let raided = c.g.raid_at(c.dim, c.block()).is_some();
        c.aim().nav.open_doors = raided;
    }
    if let Special::Illager { casting, .. } = &mut c.aim().special {
        *casting = (*casting - 1).max(0);
    }
}

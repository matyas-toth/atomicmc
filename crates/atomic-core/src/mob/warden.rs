//! The warden: what it hears, whom it is angry at and what it does about it (`Warden`, `WardenAi`,
//! `AngerManagement` and the behaviors of their own).

use super::brain::{beh, bit, brain, brain_mut, move_sink, run_one, Activity, Brain, Mem, Needs, Sensor, Spot, Val, B};
use super::minds::{self, Own};
use super::{Cx, Ent, Rng};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::nbt::{Compound, Tag};
use crate::vanilla::player_hurt::Blame;
use crate::vanilla::sculk::{block_of, dist2, vibration_particle, Ears, Vibration};
use atomic_protocol::types::BlockPos;
use atomic_world::sculk::{Event, Heard};
use atomic_world::Dimension;
use uuid::Uuid;

pub const EMERGING: u8 = 13;
pub const DIGGING: u8 = 14;
const ROARING: u8 = 11;
const SNIFFING: u8 = 12;

const EMERGE: i32 = 134;
const DIG: i32 = 100;
const ROAR: i32 = 84;
const SNIFF: i32 = 84;
const BOOM: i32 = 60;
const BEFORE_BOOM: i64 = 34;

const LISTEN: f64 = 16.0;

/// What a warden has heard and holds against others.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub ears: Ears,
    /// Those that are around, most suspicious first.
    suspects: Vec<(i32, i32)>,
    /// Those that are not.
    others: Vec<(Uuid, i32)>,
    highest: i32,
    convert_in: i32,
    /// `CLIENT_ANGER_LEVEL`
    pub shown: i32,
}

impl State {
    /// `AngerManagement.getActiveAnger`
    fn anger(&self, at: Option<i32>) -> i32 {
        match at {
            None => self.highest,
            Some(id) => self.suspects.iter().find(|s| s.0 == id).map_or(0, |s| s.1),
        }
    }

    fn sort(&mut self, g: &TenantInner) {
        let key = |s: &(i32, i32)| (s.1 < 80, !g.players.contains_key(&s.0), -s.1);
        self.suspects.sort_by_key(key);
        self.highest = self.suspects.iter().map(|s| s.1).max().unwrap_or(0);
    }

    pub fn save(&self, g: &TenantInner) -> Tag {
        let known = |id: i32| g.players.get(&id).map(|p| p.uuid).or_else(|| g.mobs.iter().find(|m| m.entity_id == id).map(|m| m.uuid));
        let all = self.suspects.iter().filter_map(|s| Some((known(s.0)?, s.1))).chain(self.others.iter().copied());
        let one = |(u, n): (Uuid, i32)| {
            let mut c = Compound::new();
            c.put("uuid", crate::vanilla::entity_nbt::uuid_tag(u));
            c.put("anger", Tag::Int(n));
            Tag::Compound(c)
        };
        let mut c = Compound::new();
        c.put("suspects", Tag::List(all.map(one).collect()));
        Tag::Compound(c)
    }

    pub fn load(&mut self, anger: Option<&Tag>, listener: Option<&Tag>) {
        if let Some(Tag::List(l)) = anger.and_then(Tag::as_compound).and_then(|c| c.get("suspects")) {
            self.others = l
                .iter()
                .filter_map(Tag::as_compound)
                .filter_map(|c| Some((crate::vanilla::entity_state::uuid_from(c.get("uuid"))?, c.get("anger")?.as_f64()? as i32)))
                .collect();
        }
        if let Some(c) = listener.and_then(Tag::as_compound) {
            self.ears = crate::vanilla::sculk::ears_from(c);
        }
    }
}

pub fn state(m: &WorldMob) -> Option<&State> {
    m.keep.as_ref()?.warden.as_deref()
}

fn state_mut(m: &mut WorldMob) -> Option<&mut State> {
    m.keep.as_mut()?.warden.as_deref_mut()
}

pub fn pose(m: &WorldMob) -> u8 {
    m.ai.as_ref().map_or(0, |a| a.pose)
}

/// `isDiggingOrEmerging`
pub fn underground(m: &WorldMob) -> bool {
    matches!(pose(m), EMERGING | DIGGING)
}

/// `getActiveAnger`
pub fn active_anger(m: &WorldMob) -> i32 {
    let at = brain(m).and_then(|b| b.who(Mem::Target));
    state(m).map_or(0, |s| s.anger(at))
}

pub const SENSORS: &[Sensor] = &[Sensor::Players, Sensor::Living, Sensor::Attackable];

pub fn fill(br: &mut Brain) {
    let own = |o: Own| beh(B::Own(o));
    let roar = || own(Own::SetRoarTarget);
    br.add(
        Activity::Core,
        0,
        vec![
            (0, beh(B::Swim(0.8))),
            (0, own(Own::WardenLook)),
            (0, beh(B::LookSink).lasts(45, 90)),
            (0, move_sink()),
        ],
    );
    let needs = |need: u128, absent: u128, forget: Mem| Needs { need, absent, forget: bit(forget) };
    br.add_when(Activity::Emerge, needs(bit(Mem::Emerging), 0, Mem::Emerging), vec![(5, own(Own::Emerging).lasts(EMERGE, EMERGE))]);
    br.add_when(
        Activity::Dig,
        Needs { need: 0, absent: bit(Mem::RoarTarget) | bit(Mem::DigCooldown), forget: 0 },
        vec![(0, own(Own::ForceUnmount)), (1, own(Own::Digging).lasts(DIG, DIG))],
    );
    br.add(
        Activity::Idle,
        0,
        vec![
            (10, roar()),
            (10, own(Own::TryToSniff)),
            (10, run_one(vec![(own(Own::Stroll { speed: 0.5, h: 10, v: 7 }), 2), (beh(B::DoNothing).lasts(30, 60), 1)]).without(Mem::Sniffing)),
        ],
    );
    br.add_when(
        Activity::Investigate,
        needs(bit(Mem::Disturbance), 0, Mem::Disturbance),
        vec![(5, roar()), (5, own(Own::GoToTarget { mem: Mem::Disturbance, close: 2, speed: 0.7 }))],
    );
    br.add_when(Activity::Sniff, needs(bit(Mem::Sniffing), 0, Mem::Sniffing), vec![(5, roar()), (5, own(Own::Sniffing).lasts(SNIFF, SNIFF))]);
    br.add_when(Activity::Roar, needs(bit(Mem::RoarTarget), 0, Mem::RoarTarget), vec![(10, own(Own::Roar).lasts(ROAR, ROAR))]);
    br.add_when(
        Activity::Fight,
        needs(bit(Mem::Target), 0, Mem::Target),
        vec![
            (10, own(Own::KeepAwake)),
            (10, own(Own::StopAttacking { tires: false })),
            (10, own(Own::LookAtTarget)),
            (10, own(Own::WalkToTarget(1.2))),
            (10, own(Own::SonicBoom).lasts(BOOM, BOOM)),
            (10, own(Own::Melee(18))),
        ],
    );
}

/// `WardenAi.updateActivity` and the rest of `customServerAiStep`.
pub fn after(c: &mut Cx) {
    let (id, t) = (c.id, c.ai().tick_count as i32);
    if t.wrapping_add(id) % 120 == 0 {
        let (dim, p) = (c.dim, c.pos());
        c.rt.darken(c.g, dim, p, 20.0);
    }
    if t % 20 == 0 {
        cool_down(c);
        let n = active_anger(c.m());
        if let Some(s) = state_mut(c.mm()) {
            s.shown = n;
        }
    }
    use Activity::*;
    c.brm().first_valid(&[Emerge, Dig, Roar, Fight, Investigate, Sniff, Idle]);
}

/// `AngerManagement.tick`
fn cool_down(c: &mut Cx) {
    let Some(mut s) = c.mm().keep.as_mut().and_then(|k| k.warden.take()) else { return };
    s.convert_in -= 1;
    if s.convert_in <= 0 {
        s.convert_in = 2;
        let g = &*c.g;
        let dim = c.dim;
        s.others.retain(|(u, n)| {
            let p = g.players.values().find(|p| p.uuid == *u && p.dimension == dim).map(|p| p.entity_id);
            match p.or_else(|| g.mobs.iter().find(|m| m.uuid == *u && m.dimension == dim).map(|m| m.entity_id)) {
                Some(id) => {
                    s.suspects.push((id, *n));
                    false
                }
                None => true,
            }
        });
    }
    s.others.retain_mut(|o| {
        o.1 -= 1;
        o.1 > 0
    });
    let l = std::mem::take(&mut s.suspects);
    for (id, n) in l {
        match c.ent(id) {
            Some(e) if n > 1 && can_target(c, &e) => s.suspects.push((id, n - 1)),
            None if n > 1 => {
                // Gone to another world, it is not forgotten.
                if let Some(u) = c.g.players.get(&id).map(|p| p.uuid) {
                    s.others.push((u, n - 1));
                }
            }
            _ => {}
        }
    }
    s.sort(c.g);
    if let Some(k) = c.mm().keep.as_mut() {
        k.warden = Some(s);
    }
}

/// `Warden.canTargetEntity`
fn can_target(c: &Cx, e: &Ent) -> bool {
    let kind = atomic_data::entity_def(e.kind).map_or("", |d| d.name);
    e.vulnerable_player() && !matches!(kind, "armor_stand" | "warden") && !e.invulnerable && e.alive && c.g.state.box_in_border(&e.bb())
}

/// `getEntityAngryAt`
fn angry_at(c: &Cx) -> Option<Ent> {
    if active_anger(c.m()) < 80 {
        return None;
    }
    top_suspect(c)
}

fn top_suspect(c: &Cx) -> Option<Ent> {
    state(c.m())?.suspects.iter().filter_map(|s| c.ent(s.0)).find(|e| can_target(c, e))
}

/// `setDigCooldown`
fn stay(c: &mut Cx) {
    if c.br().has(Mem::DigCooldown) {
        c.brm().set_for(Mem::DigCooldown, Val::Yes, 1200);
    }
}

/// `increaseAngerAt`
fn suspect(c: &mut Cx, id: i32, by: i32, heard: bool) {
    let Some(e) = c.ent(id).filter(|e| can_target(c, e)) else { return };
    if c.m().no_ai() {
        return;
    }
    stay(c);
    let hunting = c.br().who(Mem::Target).is_some_and(|t| c.g.players.contains_key(&t));
    let Some(mut s) = c.mm().keep.as_mut().and_then(|k| k.warden.take()) else { return };
    let uuid = c.g.players.get(&id).map(|p| p.uuid).or_else(|| super::index_of(c.g, id).map(|i| c.g.mobs[i].uuid));
    let n = match s.suspects.iter_mut().find(|x| x.0 == id) {
        Some(x) => {
            x.1 = (x.1 + by).min(150);
            x.1
        }
        None => {
            let old = s.others.iter().position(|o| Some(o.0) == uuid).map_or(0, |i| s.others.remove(i).1);
            let n = by.min(150) + old;
            s.suspects.push((id, n));
            n
        }
    };
    s.sort(c.g);
    if let Some(k) = c.mm().keep.as_mut() {
        k.warden = Some(s);
    }
    if e.player && !hunting && n >= 80 {
        c.brm().erase(Mem::Target);
        c.aim().target = None;
    }
    if heard && c.ai().pose != ROARING {
        let what = if active_anger(c.m()) >= 40 { "entity.warden.listening_angry" } else { "entity.warden.listening" };
        let p = super::sounds::voice_pitch(c);
        c.sound(what, 10.0, p);
    }
}

/// `WardenAi.setDisturbanceLocation`
fn disturbed(c: &mut Cx, p: BlockPos) {
    if angry_at(c).is_some() || c.br().has(Mem::Target) || !c.g.state.in_border(p) {
        return;
    }
    stay(c);
    let dim = c.dim;
    let b = c.brm();
    b.set_for(Mem::SniffCooldown, Val::Yes, 100);
    b.set_for(Mem::LookTarget, Val::Look(Spot::Block(p)), 100);
    b.set_for(Mem::Disturbance, Val::At(dim, p), 100);
    b.erase(Mem::WalkTarget);
}

/// `Warden.setAttackTarget`
fn set_target(c: &mut Cx, id: i32) {
    let b = c.brm();
    b.erase(Mem::RoarTarget);
    b.set(Mem::Target, Val::Who(id));
    b.erase(Mem::CantReachSince);
    b.set_for(Mem::SonicCooldown, Val::Yes, 200);
    c.aim().target = Some(id);
}

/// `Warden.hurtServer`, whatever came of the blow.
pub fn hurt(rt: &TenantRuntime, g: &mut TenantInner, i: usize, from: &Blame) {
    let m = &g.mobs[i];
    if m.no_ai() || underground(m) || brain(m).is_none() || m.ai.is_none() {
        return;
    }
    let (Some(by), id, dim, now) = (from.by, m.entity_id, m.dimension, g.meta.world_age.max(0) as u64) else { return };
    let interner = rt.interner.clone();
    let c = &mut Cx { rt, g, interner: &interner, id, i, dim, now };
    suspect(c, by, 100, false);
    let Some(e) = c.ent(by) else { return };
    let direct = from.direct.is_none_or(|d| d == by);
    if !c.br().has(Mem::Target) && (direct || c.dist2_to(&e) < 25.0) {
        set_target(c, by);
    }
}

/// `Warden.doPush`
pub fn pushed(c: &mut Cx, e: &Ent) {
    if c.m().no_ai() || c.br().has(Mem::TouchCooldown) {
        return;
    }
    c.brm().set_for(Mem::TouchCooldown, Val::Yes, 20);
    suspect(c, e.id, 35, true);
    disturbed(c, e.block());
}

// ---------------------------------------------------------------------------------------------
// Hearing
// ---------------------------------------------------------------------------------------------

/// `VibrationSystem.Listener.handleGameEvent` of every warden near.
pub fn hear(g: &mut TenantInner, dim: Dimension, h: Heard, source: Option<Uuid>, owner: Option<Uuid>, now: u64) {
    if h.event == Event::ItemInteractStart {
        return;
    }
    let from = block_of(h.at);
    for i in 0..g.mobs.len() {
        let m = &g.mobs[i];
        if m.dimension != dim || m.def().name != "warden" || m.health <= 0.0 || m.no_ai() || underground(m) || m.entity_id == h.by {
            continue;
        }
        let ears = [m.x, m.y + super::dims(m).2, m.z];
        if dist2(block_of(ears), from) > (LISTEN * LISTEN) as i64 {
            continue;
        }
        let (Some(b), Some(s)) = (brain(m), state(m)) else { continue };
        if b.has(Mem::VibrationCooldown) || s.ears.coming.is_some() || !g.state.in_border(from) {
            continue;
        }
        let blameless = g.players.get(&h.by).is_some_and(|p| matches!(p.gamemode, 1 | 3) || p.vitals.is_dead)
            || g.mobs.iter().any(|o| o.entity_id == h.by && (matches!(o.def().name, "armor_stand" | "warden") || o.health <= 0.0 || o.ext.as_ref().is_some_and(|x| x.invulnerable)));
        if blameless || g.world_for(dim).is_some_and(|w| atomic_world::sculk::occluded(w, from, block_of(ears))) {
            continue;
        }
        let d = (0..3).map(|k| (ears[k] - h.at[k]).powi(2)).sum::<f64>().sqrt() as f32;
        let v = Vibration { event: h.event, distance: d, at: h.at, source, owner, by: h.by };
        if let Some(s) = state_mut(&mut g.mobs[i]) {
            s.ears.offer(v, now);
        }
    }
}

/// `VibrationSystem.Ticker.tick`, before anything else a warden does.
pub fn tick_ears(c: &mut Cx) {
    let now = c.now;
    if c.m().ext.as_ref().is_some_and(|e| e.persistence_required || e.custom_name.is_some()) {
        stay(c);
    }
    let up = c.dims().2 as f32;
    let id = c.id;
    let Some(s) = state_mut(c.mm()) else { return };
    let e = &mut s.ears;
    if e.coming.is_none() {
        if let Some((v, _)) = e.pick.take_if(|p| p.1 < now) {
            e.delay = v.distance.floor() as i32;
            let (from, ticks) = (v.at, e.delay);
            e.coming = Some(v);
            vibration_particle(c.rt, c.g, c.dim, from, Err((id, up)), ticks);
        }
    }
    let Some(s) = state_mut(c.mm()) else { return };
    let e = &mut s.ears;
    if e.coming.is_none() {
        return;
    }
    e.delay = (e.delay - 1).max(0);
    if e.delay > 0 {
        return;
    }
    let Some(v) = e.coming.take() else { return };
    if c.m().health > 0.0 {
        receive(c, &v);
    }
}

/// `onReceiveVibration`
fn receive(c: &mut Cx, v: &Vibration) {
    c.brm().set_for(Mem::VibrationCooldown, Val::Yes, 40);
    c.event(61);
    let p = super::sounds::voice_pitch(c);
    c.sound("entity.warden.tendril_clicks", 5.0, p);
    let find = |g: &TenantInner, u: Uuid| {
        g.players.values().find(|p| p.uuid == u).map(|p| p.entity_id).or_else(|| g.mobs.iter().find(|m| m.uuid == u).map(|m| m.entity_id))
    };
    let mut at = block_of(v.at);
    let shooter = v.owner.and_then(|u| find(c.g, u)).and_then(|i| c.ent(i));
    let source = v.source.and_then(|u| find(c.g, u)).or(Some(v.by).filter(|b| *b >= 0));
    if let Some(e) = &shooter {
        if c.dist2_to(e) < 900.0 {
            if c.br().has(Mem::RecentProjectile) {
                if can_target(c, e) {
                    at = e.block();
                }
                suspect(c, e.id, 35, true);
            } else {
                suspect(c, e.id, 10, true);
            }
        }
        c.brm().set_for(Mem::RecentProjectile, Val::Yes, 100);
    } else if let Some(s) = source {
        suspect(c, s, 35, true);
    }
    if active_anger(c.m()) < 80 {
        let top = top_suspect(c).map(|e| e.id);
        if shooter.is_some() || top.is_none() || top == source {
            disturbed(c, at);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Behaviors
// ---------------------------------------------------------------------------------------------

/// Behaviors that are over as soon as they have run.
pub fn shot(c: &mut Cx, b: &mut Own) -> Option<bool> {
    Some(match b {
        Own::WardenLook => {
            if c.br().has(Mem::Target) {
                return Some(false);
            }
            let at = c.br().who(Mem::RoarTarget).and_then(|i| c.ent(i)).map(|e| e.block()).or_else(|| c.br().at(Mem::Disturbance).map(|a| a.1));
            if let Some(p) = at {
                c.brm().look_to(Spot::Block(p));
            }
            at.is_some()
        }
        Own::SetRoarTarget => {
            let Some(e) = angry_at(c).filter(|_| !c.br().has(Mem::RoarTarget) && !c.br().has(Mem::Target)) else { return Some(false) };
            let b = c.brm();
            b.set(Mem::RoarTarget, Val::Who(e.id));
            b.erase(Mem::CantReachSince);
            true
        }
        Own::TryToSniff => {
            let b = c.br();
            if b.has(Mem::SniffCooldown) || !b.has(Mem::Attackable) || b.has(Mem::Disturbance) {
                return Some(false);
            }
            let n = 100 + c.rng().int(101) as i64;
            let b = c.brm();
            b.set(Mem::Sniffing, Val::Yes);
            b.set_for(Mem::SniffCooldown, Val::Yes, n);
            b.erase(Mem::WalkTarget);
            c.aim().pose = SNIFFING;
            true
        }
        Own::KeepAwake => {
            stay(c);
            true
        }
        _ => return None,
    })
}

/// `StopAttackingIfTargetInvalid`: whether it still wants this one, and what it does if not.
pub fn wants(c: &Cx, e: &Ent) -> bool {
    active_anger(c.m()) >= 80 && can_target(c, e)
}

pub fn lost(c: &mut Cx, id: i32) {
    if !c.ent(id).is_some_and(|e| can_target(c, &e)) {
        if let Some(mut s) = c.mm().keep.as_mut().and_then(|k| k.warden.take()) {
            s.suspects.retain(|x| x.0 != id);
            s.sort(c.g);
            if let Some(k) = c.mm().keep.as_mut() {
                k.warden = Some(s);
            }
        }
    }
    stay(c);
}

/// `Warden.doHurtTarget`
pub fn strike(c: &mut Cx, e: &Ent) {
    c.event(4);
    let p = super::sounds::voice_pitch(c);
    c.sound("entity.warden.attack_impact", 10.0, p);
    c.brm().set_for(Mem::SonicCooldown, Val::Yes, 40);
    c.attack(e);
}

fn close(c: &Cx, e: &Ent, h: f64, v: f64) -> bool {
    let p = c.pos();
    (e.x - p[0]).powi(2) + (e.z - p[2]).powi(2) < h * h && (e.y - p[1]).abs() < v
}

pub fn can_start(c: &mut Cx, b: &mut Own) -> bool {
    match b {
        Own::Digging => c.ai().on_ground || c.ai().in_water || c.ai().in_lava,
        Own::ForceUnmount => c.m().vehicle.is_some(),
        Own::SonicBoom => minds::target(c).is_some_and(|t| close(c, &t, 15.0, 20.0)),
        _ => true,
    }
}

pub fn start(c: &mut Cx, b: &mut Own) {
    match b {
        Own::Emerging => {
            c.aim().pose = EMERGING;
            c.sound("entity.warden.emerge", 5.0, 1.0);
        }
        Own::Digging => {
            if c.ai().on_ground {
                c.aim().pose = DIGGING;
                c.sound("entity.warden.dig", 5.0, 1.0);
            } else {
                c.sound("entity.warden.agitated", 5.0, 1.0);
                vanish(c);
            }
        }
        Own::Sniffing => c.sound("entity.warden.sniff", 5.0, 1.0),
        Own::ForceUnmount => {
            let id = c.id;
            c.rt.stop_riding(c.g, id);
            c.sync();
        }
        Own::Roar => {
            let Some(id) = c.br().who(Mem::RoarTarget) else { return };
            let b = c.brm();
            b.set_for(Mem::RoarSoundDelay, Val::Yes, 25);
            b.erase(Mem::WalkTarget);
            b.look_to(Spot::Ent(id, true));
            c.aim().pose = ROARING;
            suspect(c, id, 20, false);
        }
        Own::SonicBoom => {
            let b = c.brm();
            b.set_for(Mem::AttackCooling, Val::Yes, BOOM as i64);
            b.set_for(Mem::SonicSoundDelay, Val::Yes, BEFORE_BOOM);
            c.event(62);
            c.sound("entity.warden.sonic_charge", 3.0, 1.0);
        }
        _ => {}
    }
}

fn vanish(c: &mut Cx) {
    let id = c.id;
    c.g.mobs.retain(|m| m.entity_id != id);
}

pub fn tick(c: &mut Cx, b: &mut Own) {
    match b {
        Own::Roar => {
            if !c.br().has(Mem::RoarSoundDelay) && !c.br().has(Mem::RoarSoundCooldown) {
                c.brm().set_for(Mem::RoarSoundCooldown, Val::Yes, ROAR as i64 - 25);
                c.sound("entity.warden.roar", 3.0, 1.0);
            }
        }
        Own::SonicBoom => {
            let Some(t) = minds::target(c) else { return };
            c.look_at(t.pos(), 10.0, 40.0);
            if c.br().has(Mem::SonicSoundDelay) || c.br().has(Mem::SonicSoundCooldown) {
                return;
            }
            c.brm().set_for(Mem::SonicSoundCooldown, Val::Yes, BOOM as i64 - BEFORE_BOOM);
            if can_target(c, &t) && close(c, &t, 15.0, 20.0) {
                boom(c, &t);
            }
        }
        _ => {}
    }
}

fn boom(c: &mut Cx, t: &Ent) {
    let p = c.pos();
    let from = [p[0], p[1] + 1.6f32 as f64, p[2]];
    let to = [t.x, t.eye_y(), t.z];
    let d = [0, 1, 2].map(|k| to[k] - from[k]);
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = if len < 1.0e-5 { [0.0; 3] } else { d.map(|v| v / len) };
    for i in 1..len.floor() as i32 + 7 {
        let q = [0, 1, 2].map(|k| from[k] + n[k] * i as f64);
        c.rt.send_particles(c.g, c.dim, "sonic_boom", q, 1, [0.0; 3], 0.0);
    }
    c.sound("entity.warden.sonic_boom", 3.0, 1.0);
    if c.hurt(t, 10.0, "sonic_boom") {
        let resist = match super::index_of(c.g, t.id) {
            Some(i) => super::attribute(&c.g.mobs[i], crate::vanilla::attributes::attr::KNOCKBACK_RESISTANCE),
            None => c.g.players.get(&t.id).map_or(0.0, |p| crate::vanilla::living::player_attribute(p, "knockback_resistance")),
        };
        let (up, out) = (0.5 * (1.0 - resist), 2.5 * (1.0 - resist));
        c.rt.shove(c.g, t.id, [n[0] * out, n[1] * up, n[2] * out]);
    }
}

pub fn stop(c: &mut Cx, b: &mut Own) {
    let stand = |c: &mut Cx, p: u8| {
        if c.ai().pose == p {
            c.aim().pose = 0;
        }
    };
    match b {
        Own::Emerging => stand(c, EMERGING),
        Own::Digging => vanish(c),
        Own::Roar => {
            stand(c, ROARING);
            if let Some(id) = c.br().who(Mem::RoarTarget) {
                set_target(c, id);
            }
            c.brm().erase(Mem::RoarTarget);
        }
        Own::Sniffing => {
            stand(c, SNIFFING);
            c.brm().erase(Mem::Sniffing);
            let Some(e) = c.br().who(Mem::Attackable).and_then(|i| c.ent(i)).filter(|e| can_target(c, e)) else { return };
            if close(c, &e, 6.0, 20.0) {
                suspect(c, e.id, 35, true);
            }
            if !c.br().has(Mem::Disturbance) {
                disturbed(c, e.block());
            }
        }
        Own::SonicBoom => c.brm().set_for(Mem::SonicCooldown, Val::Yes, 40),
        _ => {}
    }
}

/// `WardenEntitySensor`: the nearest it could attack, players first.
pub fn sense_attackable(c: &mut Cx) {
    let l: Vec<Ent> = c.br().crowd(Mem::Living).to_vec().into_iter().filter_map(|i| c.ent(i)).filter(|e| can_target(c, e)).collect();
    let near = l.iter().find(|e| e.player).or(l.first()).map(|e| Val::Who(e.id));
    c.brm().put(Mem::Attackable, near);
}

// ---------------------------------------------------------------------------------------------
// Coming up
// ---------------------------------------------------------------------------------------------

/// `finalizeSpawn`
pub fn born(m: &mut WorldMob) {
    if let Some(b) = brain_mut(m) {
        b.set_for(Mem::DigCooldown, Val::Yes, 1200);
    }
}

/// `SculkShriekerBlockEntity.trySummonWarden`
pub fn emerge(rt: &TenantRuntime, g: &mut TenantInner, dim: Dimension, pos: BlockPos) -> bool {
    use atomic_data::state_props::face_sturdy;
    let seed = g.world_for_mut(dim).rand_u64();
    let mut r = Rng(seed);
    let Some(kind) = atomic_data::entity_id_by_name("warden") else { return false };
    for _ in 0..20 {
        let (x, z) = (pos.x + r.int(11) - 5, pos.z + r.int(11) - 5);
        if !g.state.in_border(BlockPos::new(x, pos.y + 6, z)) {
            continue;
        }
        let w = g.world_for_mut(dim);
        let mut above = w.get_block(BlockPos::new(x, pos.y + 6, z));
        // ON_TOP_OF_COLLIDER
        let floor = (pos.y - 7..pos.y + 6).rev().find(|y| {
            let st = w.get_block(BlockPos::new(x, *y, z));
            let ok = atomic_data::collision_boxes(above).is_empty() && face_sturdy(st, 1);
            above = st;
            ok
        });
        let Some(y) = floor.map(|y| y + 1) else { continue };
        let mut m = WorldMob::new(rt.alloc_entity_id(), Uuid::new_v4(), kind, dim, x as f64 + 0.5, y as f64, z as f64 + 0.5);
        m.yaw = r.f32() * 360.0 - 180.0;
        let b = crate::vanilla::dispenser::mob_box(&m);
        let w = g.world_for_mut(dim);
        let wet = (0..3).any(|dy| atomic_data::state_bits::fluid_kind(w.get_block(BlockPos::new(x, y + dy, z))) != 0);
        if wet || !atomic_world::physics::block_collisions(w, &b).is_empty() || !super::spawner::unobstructed(g, &m) {
            continue;
        }
        born(&mut m);
        if let Some(b) = brain_mut(&mut m) {
            b.set_for(Mem::Emerging, Val::Yes, EMERGE as i64);
        }
        let mut ai = super::kinds::create_ai(&m, g.meta.world_age.max(0) as u64);
        ai.pose = EMERGING;
        m.ai = Some(Box::new(ai));
        g.play_sound(dim, (m.x, m.y, m.z), "entity.warden.agitated", 5, 5.0, 1.0, None, rt.compression());
        rt.add_mob(g, m);
        g.survival_dirty = true;
        return true;
    }
    false
}

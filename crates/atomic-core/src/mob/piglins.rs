//! Piglins, piglin brutes, hoglins and zoglins: gold, hunting, anger and what the overworld does to
//! them (`PiglinAi`, `PiglinBruteAi`, `HoglinAi`, `Zoglin`).

use super::brain::{beh, bit, manhattan, move_sink, run_one, someone, Activity, Beh, Brain, Kind, Mem, Needs, Sensor, Spot, Val, Walk, B};
use super::goals::{Tempt, COMBAT};
use super::minds::{self, Own};
use super::turning::Takes;
use super::{index_of, Cx, Ent};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::attr;
use crate::vanilla::gamerules::rule;
use crate::vanilla::nbt::Tag;
use crate::vanilla::player_hurt::Blame;
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::types::BlockPos;
use atomic_world::vredstone::{flag, tagged};

pub fn is_one(name: &str) -> bool {
    matches!(name, "piglin" | "piglin_brute" | "hoglin" | "zoglin")
}

fn is_piglin(name: &str) -> bool {
    matches!(name, "piglin" | "piglin_brute")
}

fn kind_name(e: &Ent) -> &'static str {
    if e.player {
        return "player";
    }
    atomic_data::entity_def(e.kind).map_or("", |d| d.name)
}

fn zombified(e: &Ent) -> bool {
    matches!(kind_name(e), "zombified_piglin" | "zoglin")
}

/// `PiglinAi.isLovedItem`
pub fn loved(s: &ItemStack) -> bool {
    !s.is_empty() && Tempt::Tag("piglin_loved").is(s.item_id)
}

fn gold(s: &ItemStack) -> bool {
    !s.is_empty() && item_name(s.item_id) == "gold_ingot"
}

fn has(m: &WorldMob, k: Mem) -> bool {
    super::brain::brain(m).is_some_and(|b| b.has(k))
}

fn between(c: &mut Cx, lo: i32, hi: i32) -> i64 {
    (lo + c.rng().int(hi - lo + 1)) as i64
}

/// `isConverting`
pub fn converting(m: &WorldMob) -> bool {
    !m.dimension.is_nether() && !m.no_ai() && m.def().name != "zoglin" && super::hurt::note(m, "IsImmuneToZombification") == 0.0
}

pub fn dances(m: &WorldMob) -> bool {
    has(m, Mem::Dancing)
}

// ---------------------------------------------------------------------------------------------
// What is in their heads
// ---------------------------------------------------------------------------------------------

pub fn sensors(name: &str) -> &'static [Sensor] {
    use Sensor::*;
    match name {
        "piglin" => &[Living, Players, Items, HurtBy, Piglins],
        "piglin_brute" => &[Living, Players, Items, HurtBy, Brutes],
        "hoglin" => &[Living, Players, Adult, Hoglins],
        _ => &[Living, Players],
    }
}

fn own(o: Own) -> Beh {
    beh(B::Own(o))
}

fn nothing(lo: i32, hi: i32) -> Beh {
    beh(B::DoNothing).lasts(lo, hi)
}

fn stroll(speed: f32) -> Beh {
    own(Own::Stroll { speed, h: 10, v: 7 })
}

fn meet(who: &'static str) -> Beh {
    beh(B::WalkUp { who: Kind::Is(who), mem: Mem::Interaction, speed: 0.6 })
}

fn avoid(mem: Mem, speed: f32, dist: f64, always: bool) -> Beh {
    own(Own::Avoid { mem, speed, dist, always })
}

fn while_there(m: Mem) -> Needs {
    Needs { need: bit(m), absent: 0, forget: bit(m) }
}

pub fn fill(br: &mut Brain, name: &str) {
    use Activity::*;
    let look = || beh(B::LookSink).lasts(45, 90);
    let doors = || beh(B::Doors { node: None, wait: 0 });
    let at = |k: Kind| (beh(B::LookAt(k, 8.0)), 1);
    let every = |prio: i32, l: Vec<Beh>| l.into_iter().map(|b| (prio, b)).collect::<Vec<_>>();
    match name {
        "piglin" => {
            let looks = || run_one(vec![at(Kind::Player), at(Kind::Is("piglin")), at(Kind::Any), (nothing(30, 60), 1)]);
            let moves = || run_one(vec![(stroll(0.6), 2), (meet("piglin"), 2), (own(Own::ToLookCalm(0.6)), 2), (nothing(30, 60), 1)]);
            let core = vec![
                look(),
                move_sink(),
                doors(),
                own(Own::Copy { from: Mem::Nemesis, to: Mem::AvoidTarget, baby: true }),
                own(Own::Copy { from: Mem::Zombified, to: Mem::AvoidTarget, baby: false }),
                own(Own::StopHolding),
                own(Own::Admire),
                own(Own::Celebrate),
                own(Own::Calm),
            ];
            br.add(Core, 0, every(0, core));
            let idle = vec![
                beh(B::LookAt(Kind::Gold, 14.0)),
                own(Own::Attack),
                own(Own::Hunt),
                avoid(Mem::Repellent, 1.0, 8.0, false),
                own(Own::RideBaby(0)),
                looks(),
                moves(),
                beh(B::Interact(Kind::Player, 4.0)),
            ];
            br.add(Idle, 0, every(10, idle));
            let fight = vec![
                own(Own::StopAttacking { tires: true }),
                own(Own::BackUp),
                own(Own::WalkToTarget(1.0)),
                own(Own::Melee(20)),
                own(Own::Crossbow { state: 0, delay: 0 }).lasts(1200, 1200),
                own(Own::RememberKill),
                own(Own::FleeZombified),
            ];
            br.add_when(Fight, while_there(Mem::Target), every(10, fight));
            let party = vec![
                avoid(Mem::Repellent, 1.0, 8.0, false),
                beh(B::LookAt(Kind::Gold, 14.0)),
                own(Own::Attack),
                own(Own::ToParty),
                run_one(vec![at(Kind::Is("piglin")), (own(Own::Stroll { speed: 0.6, h: 2, v: 1 }), 1), (nothing(10, 20), 1)]),
            ];
            br.add_when(Celebrate, while_there(Mem::CelebrateAt), every(10, party));
            let admire = vec![own(Own::ToItem { speed: 1.0, far: 9.0 }), own(Own::TooFar), own(Own::Tired)];
            br.add_when(Activity::Admire, while_there(Mem::AdmiringItem), every(10, admire));
            let flee = vec![avoid(Mem::AvoidTarget, 1.0, 12.0, true), looks(), moves(), own(Own::StopFleeing)];
            br.add_when(Avoid, while_there(Mem::AvoidTarget), every(10, flee));
            let ride = vec![own(Own::Mount(0.8)), beh(B::LookAt(Kind::Gold, 8.0)), own(Own::RideLook), own(Own::Dismount)];
            br.add_when(Ride, while_there(Mem::RideTarget), every(10, ride));
        }
        "piglin_brute" => {
            br.add(Core, 0, every(0, vec![look(), move_sink(), doors(), own(Own::Calm)]));
            let idle = vec![
                own(Own::Attack),
                run_one(vec![at(Kind::Player), at(Kind::Is("piglin")), at(Kind::Is("piglin_brute")), at(Kind::Any), (nothing(30, 60), 1)]),
                run_one(vec![
                    (stroll(0.6), 2),
                    (meet("piglin"), 2),
                    (meet("piglin_brute"), 2),
                    (beh(B::StrollTo { mem: Mem::Home, speed: 0.6, close: 2, far: 100.0, next: 0 }), 2),
                    (beh(B::StrollAround { mem: Mem::Home, speed: 0.6, far: 5.0, next: 0 }), 2),
                    (nothing(30, 60), 1),
                ]),
                beh(B::Interact(Kind::Player, 4.0)),
            ];
            br.add(Idle, 0, every(10, idle));
            let fight = vec![own(Own::StopAttacking { tires: true }), own(Own::WalkToTarget(1.0)), own(Own::Melee(20))];
            br.add_when(Fight, while_there(Mem::Target), every(10, fight));
        }
        "hoglin" => {
            let moves = || run_one(vec![(stroll(0.4), 2), (own(Own::ToLook { speed: 0.4, same: false }), 2), (nothing(30, 60), 1)]);
            let glance = || own(Own::Glance { who: None, wait: 0 });
            let breed = || own(Own::Breed { speed: 0.6, close: 2, birth: 0 }).lasts(110, 110);
            br.add(Core, 0, every(0, vec![look(), move_sink()]));
            let idle = vec![
                own(Own::Passive),
                breed(),
                avoid(Mem::Repellent, 1.0, 8.0, true),
                own(Own::Attack),
                avoid(Mem::AdultPiglin, 0.4, 8.0, false),
                glance(),
                own(Own::FollowAdult(0.6)),
                moves(),
            ];
            br.add(Idle, 0, every(10, idle));
            let fight = vec![
                own(Own::Passive),
                breed(),
                own(Own::WalkToTarget(1.0)),
                own(Own::Melee(0)),
                own(Own::StopAttacking { tires: true }),
                own(Own::EraseIfBreeding(Mem::Target)),
            ];
            br.add_when(Fight, while_there(Mem::Target), every(10, fight));
            let flee = vec![avoid(Mem::AvoidTarget, 1.3, 15.0, false), moves(), glance(), own(Own::StopFleeing)];
            br.add_when(Avoid, while_there(Mem::AvoidTarget), every(10, flee));
        }
        _ => {
            br.add(Core, 0, every(0, vec![look(), move_sink()]));
            let idle = vec![
                own(Own::Attack),
                own(Own::Glance { who: None, wait: 0 }),
                run_one(vec![(stroll(0.4), 2), (own(Own::ToLook { speed: 0.4, same: false }), 2), (nothing(30, 60), 1)]),
            ];
            br.add(Idle, 0, every(10, idle));
            let fight = vec![own(Own::WalkToTarget(1.0)), own(Own::Melee(0)), own(Own::StopAttacking { tires: true })];
            br.add_when(Fight, while_there(Mem::Target), every(10, fight));
        }
    }
}

/// Memories a behavior needs, and those there must not be.
pub fn wants(b: &Own) -> Option<(&'static [Mem], &'static [Mem])> {
    use Mem::*;
    Some(match b {
        Own::ToLookCalm(_) => (&[LookTarget], &[WalkTarget]),
        Own::StopHolding => (&[], &[AdmiringItem]),
        Own::Admire => (&[Item], &[AdmiringItem, AdmiringDisabled, NoWalkToAdmire]),
        Own::Celebrate => (&[Target], &[CelebrateAt]),
        Own::Calm => (&[AngryAt], &[]),
        Own::Attack => (&[], &[Target]),
        Own::Hunt => (&[HuntableHoglin], &[AngryAt, HuntedRecently, VisiblePiglins]),
        Own::BackUp => (&[Target, Visible], &[WalkTarget]),
        Own::Crossbow { .. } | Own::RememberKill | Own::FleeZombified => (&[Target], &[]),
        Own::ToParty => (&[CelebrateAt], &[Target, WalkTarget]),
        Own::ToItem { .. } => (&[Item], &[]),
        Own::TooFar => (&[AdmiringItem], &[]),
        Own::Tired => (&[AdmiringItem, Item], &[]),
        Own::StopFleeing => (&[AvoidTarget], &[]),
        Own::Mount(_) => (&[RideTarget], &[WalkTarget]),
        Own::RideLook => (&[Visible], &[LookTarget]),
        Own::Passive => (&[Repellent], &[Pacified]),
        Own::RideBaby(_) => (&[BabyHoglin], &[RideTarget]),
        _ => return None,
    })
}

/// `updateActivity`, and the rest of `customServerAiStep`.
pub fn after(c: &mut Cx) {
    use Activity::*;
    let was = c.br().active;
    let name = c.name();
    c.brm().first_valid(match name {
        "piglin" => &[Admire, Fight, Avoid, Celebrate, Ride, Idle],
        "hoglin" => &[Fight, Avoid, Idle],
        _ => &[Fight, Idle],
    });
    let now = c.br().active;
    let angry = c.br().has(Mem::Target);
    c.aim().aggressive = angry;
    if was != now || name == "piglin_brute" && now == Fight && c.rng().f32() < 0.0125 {
        match name {
            "piglin" | "hoglin" => {
                let s = voice(c.m(), near_avoided(c));
                c.say(s);
            }
            _ if now == Fight => c.say(&format!("entity.{name}.angry")),
            _ => {}
        }
    }
    if name == "piglin" {
        let baby_on_baby = c.m().is_baby && c.m().vehicle.and_then(|v| index_of(c.g, v)).is_some_and(|i| {
            let v = &c.g.mobs[i];
            v.is_baby && matches!(v.def().name, "piglin" | "hoglin")
        });
        if baby_on_baby && !c.br().has(Mem::RideTarget) {
            let id = c.id;
            c.rt.stop_riding(c.g, id);
        }
        if !c.br().has(Mem::CelebrateAt) {
            c.brm().erase(Mem::Dancing);
        }
    }
    zombify(c);
}

/// What the overworld makes of them after fifteen seconds.
fn zombify(c: &mut Cx) {
    let turns = converting(c.m());
    let had = super::hurt::note(c.m(), "TimeInOverworld") as i32;
    if !turns && had == 0 {
        return;
    }
    let n = if turns { had + 1 } else { 0 };
    c.mm().keep_mut().nbt.get_or_insert_with(Default::default).put("TimeInOverworld", Tag::Int(n));
    if n <= 300 {
        return;
    }
    let name = c.name();
    c.say(&format!("entity.{name}.converted_to_zombified"));
    if name == "piglin" {
        if c.br().has(Mem::AdmiringItem) {
            let s = c.m().worn(1);
            c.mm().wear(1, ItemStack::EMPTY);
            drop_at_feet(c, s);
        }
        for s in std::mem::take(&mut c.mm().keep_mut().items) {
            drop_at_feet(c, s);
        }
    }
    let i = c.i;
    let into = if name == "hoglin" { "zoglin" } else { "zombified_piglin" };
    if let Some(id) = c.rt.convert_mob(c.g, i, into, Takes { gear: true, loot: name != "hoglin" }) {
        let nausea = atomic_data::status_effect_by_name("nausea").map_or(9, |d| d.id);
        c.rt.add_effect(c.g, id, nausea, 0, 200);
    }
}

fn drop_at_feet(c: &mut Cx, s: ItemStack) {
    let p = c.pos();
    c.rt.spawn_dropped_item_locked(c.g, c.dim, s, p[0], p[1], p[2]);
}

/// `getSoundForCurrentActivity`; `flees` tells that what it avoids is near.
pub fn voice(m: &WorldMob, flees: bool) -> &'static str {
    let act = super::brain::brain(m).map(|b| b.active).unwrap_or_default();
    if m.def().name == "hoglin" {
        return match act {
            _ if act == Activity::Avoid || converting(m) => "entity.hoglin.retreat",
            Activity::Fight => "entity.hoglin.angry",
            _ if has(m, Mem::Repellent) => "entity.hoglin.retreat",
            _ => "entity.hoglin.ambient",
        };
    }
    match act {
        Activity::Fight => "entity.piglin.angry",
        _ if converting(m) => "entity.piglin.retreat",
        Activity::Avoid if flees => "entity.piglin.retreat",
        Activity::Admire => "entity.piglin.admiring_item",
        Activity::Celebrate => "entity.piglin.celebrate",
        _ if has(m, Mem::GoldBearer) => "entity.piglin.jealous",
        _ if has(m, Mem::Repellent) => "entity.piglin.retreat",
        _ => "entity.piglin.ambient",
    }
}

fn near_avoided(c: &Cx) -> bool {
    someone(c, Mem::AvoidTarget).is_some_and(|e| c.dist2_to(&e) < 144.0)
}

// ---------------------------------------------------------------------------------------------
// Senses
// ---------------------------------------------------------------------------------------------

/// `Sensor.isEntityAttackable`, whether it is seen or not when `blind`.
fn may_attack(c: &mut Cx, e: &Ent, blind: bool) -> bool {
    let r = c.follow_range();
    let mut cond = COMBAT.range(r);
    cond.invisible = c.br().who(Mem::Target) != Some(e.id);
    c.test(if blind { cond.blind() } else { cond }, e)
}

/// `NEAREST_VISIBLE_ATTACKABLE_PLAYER`
pub fn sense_players(c: &mut Cx) {
    let r = c.follow_range();
    let mut all: Vec<Ent> = c.players().filter(|p| !p.spectator() && c.dist2_to(p) < r * r).collect();
    let p = c.pos();
    all.sort_by(|a, b| a.dist2(p).total_cmp(&b.dist2(p)));
    let e = all.into_iter().find(|e| may_attack(c, e, false));
    c.brm().put(Mem::AttackablePlayer, e.map(|e| Val::Who(e.id)));
}

fn repellent(c: &Cx, tag: &str) -> Option<BlockPos> {
    let b = c.block();
    let mut best: Option<(i32, BlockPos)> = None;
    for y in -4..=4 {
        for x in -8..=8 {
            for z in -8i32..=8 {
                let p = BlockPos::new(b.x + x, b.y + y, b.z + z);
                let st = c.state(p);
                if atomic_world::blocks::is_air(st) {
                    continue;
                }
                let d = manhattan(p, b);
                let lit = || !atomic_data::block_def_for_state(st).name.ends_with("campfire") || flag(st, "lit");
                if best.is_none_or(|b| d < b.0) && tagged(st, tag) && lit() {
                    best = Some((d, p));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// `isWearingSafeArmor`
fn wears_gold(c: &Cx, id: i32) -> bool {
    c.g.players.get(&id).is_some_and(|p| (5..9).any(|i| !p.inventory.slots[i].is_empty() && Tempt::Tag("piglin_safe_armor").is(p.inventory.slots[i].item_id)))
}

pub fn holds_gold(c: &Cx, e: &Ent) -> bool {
    e.player && c.holds(e, Tempt::Tag("piglin_loved"))
}

fn who(o: Option<i32>) -> Option<Val> {
    o.map(Val::Who)
}

fn hunted(c: &Cx, id: i32) -> bool {
    index_of(c.g, id).is_some_and(|i| super::hurt::note(&c.g.mobs[i], "CannotBeHunted") == 0.0)
}

pub fn sense(c: &mut Cx, s: Sensor) {
    let dim = c.dim;
    if s != Sensor::Brutes {
        let r = repellent(c, if s == Sensor::Hoglins { "hoglin_repellents" } else { "piglin_repellents" });
        c.brm().put(Mem::Repellent, r.map(|p| Val::At(dim, p)));
    }
    let l = c.br().crowd(Mem::Living).to_vec();
    let (mut nemesis, mut prey, mut baby, mut undead, mut bare, mut bearer) = (None, None, None, None, None, None);
    let (mut piglins, mut seen, mut hoglins, mut first) = (Vec::new(), Vec::new(), Vec::new(), None);
    for id in l {
        let Some(e) = c.ent(id) else { continue };
        let n = kind_name(&e);
        let matters = e.player || is_piglin(n) || matches!(n, "hoglin" | "wither_skeleton" | "wither" | "zoglin" | "zombified_piglin");
        if !matters {
            continue;
        }
        if is_piglin(n) && !e.baby {
            piglins.push(id);
        }
        if !c.visible(&e) {
            continue;
        }
        match n {
            "hoglin" if e.baby => baby = baby.or(Some(id)),
            "hoglin" => {
                hoglins.push(id);
                if prey.is_none() && hunted(c, id) {
                    prey = Some(id);
                }
            }
            "piglin" | "piglin_brute" if !e.baby => {
                seen.push(id);
                if n == "piglin" {
                    first = first.or(Some(id));
                }
            }
            "player" => {
                if bare.is_none() && !wears_gold(c, id) && c.difficulty() != 0 && !e.invulnerable {
                    bare = Some(id);
                }
                if bearer.is_none() && !e.spectator() && holds_gold(c, &e) {
                    bearer = Some(id);
                }
            }
            "wither_skeleton" | "wither" => nemesis = nemesis.or(Some(id)),
            _ if zombified(&e) => undead = undead.or(Some(id)),
            _ => {}
        }
    }
    let b = c.brm();
    match s {
        Sensor::Brutes => {
            b.put(Mem::Nemesis, who(nemesis));
            b.set(Mem::Piglins, Val::Crowd(piglins));
        }
        Sensor::Hoglins => {
            b.put(Mem::AdultPiglin, who(first));
            // Only piglins count here, not brutes.
            let n = seen.len() as i64;
            b.set(Mem::PiglinCount, Val::Time(n));
            b.set(Mem::HoglinCount, Val::Time(hoglins.len() as i64));
            b.set(Mem::VisibleHoglins, Val::Crowd(hoglins));
        }
        _ => {
            b.put(Mem::Nemesis, who(nemesis));
            b.put(Mem::HuntableHoglin, who(prey));
            b.put(Mem::BabyHoglin, who(baby));
            b.put(Mem::Zombified, who(undead));
            b.put(Mem::BarePlayer, who(bare));
            b.put(Mem::GoldBearer, who(bearer));
            b.set(Mem::PiglinCount, Val::Time(seen.len() as i64));
            b.set(Mem::HoglinCount, Val::Time(hoglins.len() as i64));
            b.set(Mem::Piglins, Val::Crowd(piglins));
            b.set(Mem::VisiblePiglins, Val::Crowd(seen));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Whom they are after
// ---------------------------------------------------------------------------------------------

/// The one it is angry at (`ANGRY_AT`).
fn grudge(c: &mut Cx) -> Option<Ent> {
    let (id, uuid) = c.br().known(Mem::AngryAt)?;
    if let Some(e) = c.ent(id) {
        return Some(e);
    }
    // It was loaded from somewhere.
    let found = c
        .g
        .players
        .values()
        .find(|p| p.uuid.as_u128() == uuid)
        .map(|p| p.entity_id)
        .or_else(|| c.g.mobs.iter().find(|m| m.uuid.as_u128() == uuid).map(|m| m.entity_id))?;
    c.brm().learn(Mem::AngryAt, found);
    c.ent(found)
}

fn near_zombified(c: &Cx) -> bool {
    c.br().who(Mem::Zombified).and_then(|i| c.ent(i)).is_some_and(|e| c.dist2_to(&e) < 36.0)
}

/// `findNearestValidAttackTarget`
fn prey(c: &mut Cx) -> Option<Ent> {
    let get = |c: &Cx, m: Mem| c.br().who(m).and_then(|i| c.ent(i));
    match c.name() {
        "hoglin" => {
            if c.br().has(Mem::Pacified) || c.br().has(Mem::Breed) {
                return None;
            }
            get(c, Mem::AttackablePlayer)
        }
        "zoglin" => {
            for id in c.br().crowd(Mem::Living).to_vec() {
                let Some(e) = c.ent(id).filter(|e| !matches!(kind_name(e), "zoglin" | "creeper")) else { continue };
                if c.visible(&e) && may_attack(c, &e, false) {
                    return Some(e);
                }
            }
            None
        }
        name => {
            let piglin = name == "piglin";
            if piglin && near_zombified(c) {
                return None;
            }
            if let Some(e) = grudge(c) {
                if may_attack(c, &e, true) {
                    return Some(e);
                }
            }
            if !piglin {
                return get(c, Mem::AttackablePlayer).or_else(|| get(c, Mem::Nemesis));
            }
            if c.br().has(Mem::UniversalAnger) {
                if let Some(e) = get(c, Mem::AttackablePlayer) {
                    return Some(e);
                }
            }
            if let Some(e) = get(c, Mem::Nemesis) {
                return Some(e);
            }
            let e = get(c, Mem::BarePlayer)?;
            may_attack(c, &e, false).then_some(e)
        }
    }
}

/// Whether the one it attacks is still the one to attack.
pub fn still_wanted(c: &mut Cx, e: &Ent) -> bool {
    if is_piglin(c.name()) {
        return prey(c).is_some_and(|p| p.id == e.id);
    }
    e.vulnerable_player() && !(e.player && c.difficulty() == 0)
}

/// Do something as another mob.
fn with<R>(c: &mut Cx, id: i32, f: impl FnOnce(&mut Cx) -> R) -> Option<R> {
    let i = index_of(c.g, id).filter(|i| c.g.mobs[*i].dimension == c.dim)?;
    let mut o = Cx { rt: c.rt, g: &mut *c.g, interner: c.interner, id, i, dim: c.dim, now: c.now };
    super::brain::brain(o.m())?;
    Some(f(&mut o))
}

fn universal(c: &Cx) -> bool {
    c.g.rules(c.dim).get_bool(rule::UNIVERSAL_ANGER)
}

fn hunts(c: &Cx) -> bool {
    c.name() == "piglin" && super::hurt::note(c.m(), "CannotHunt") == 0.0
}

fn no_more_hoglins(c: &mut Cx) {
    let n = rest(c, 600, 2400);
    c.brm().set_for(Mem::HuntedRecently, Val::Yes, n);
}

/// A number that does not need it to be awake.
fn rest(c: &mut Cx, lo: i32, hi: i32) -> i64 {
    if c.m().ai.is_some() {
        return between(c, lo, hi);
    }
    lo as i64 + c.g.world_for_mut(c.dim).rand_int((hi - lo + 1) as u32) as i64
}

/// `setAngerTarget`
fn set_grudge(c: &mut Cx, id: i32) {
    let Some(e) = c.ent(id) else { return };
    if !may_attack(c, &e, true) {
        return;
    }
    let uuid = if e.player { c.g.players[&id].uuid } else { index_of(c.g, id).map_or(uuid::Uuid::nil(), |i| c.g.mobs[i].uuid) };
    let b = c.brm();
    b.erase(Mem::CantReachSince);
    b.set_for(Mem::AngryAt, Val::Known(id, uuid.as_u128()), 600);
    if kind_name(&e) == "hoglin" && hunts(c) {
        no_more_hoglins(c);
    }
    if e.player && universal(c) {
        c.brm().set_for(Mem::UniversalAnger, Val::Yes, 600);
    }
}

/// `setAngerTargetToNearestTargetablePlayerIfFound`
fn set_grudge_or_nearest(c: &mut Cx, id: i32) {
    let to = c.br().who(Mem::AttackablePlayer).unwrap_or(id);
    set_grudge(c, to);
}

fn nearer(c: &Cx, a: Option<Ent>, b: Ent) -> Ent {
    match a {
        Some(a) if c.dist2_to(&a) < c.dist2_to(&b) => a,
        _ => b,
    }
}

/// `broadcastAngerTarget`
fn tell_grudge(c: &mut Cx, id: i32) {
    let Some(e) = c.ent(id) else { return };
    let hoglin = kind_name(&e) == "hoglin";
    if hoglin && (e.baby || !hunted(c, id)) {
        return;
    }
    for k in c.br().crowd(Mem::Piglins).to_vec() {
        with(c, k, |c| {
            if hoglin && !hunts(c) {
                return;
            }
            let old = grudge(c);
            let to = nearer(c, old, e);
            if old.is_none_or(|o| o.id != to.id) {
                set_grudge(c, to.id);
            }
        });
    }
}

/// `isOtherTargetMuchFurtherAwayThanCurrentAttackTarget`
fn much_further(c: &Cx, e: &Ent) -> bool {
    c.br().who(Mem::Target).and_then(|i| c.ent(i)).is_some_and(|t| c.dist2_to(e) > c.dist2_to(&t) + 16.0)
}

/// `PiglinAi.maybeRetaliate`
fn retaliate(c: &mut Cx, e: &Ent) {
    if c.br().active == Activity::Avoid || !may_attack(c, e, true) || much_further(c, e) {
        return;
    }
    if e.player && universal(c) {
        set_grudge_or_nearest(c, e.id);
        for k in c.br().crowd(Mem::Piglins).to_vec() {
            with(c, k, |c| {
                if let Some(p) = c.br().who(Mem::AttackablePlayer) {
                    set_grudge(c, p);
                }
            });
        }
    } else {
        set_grudge(c, e.id);
        tell_grudge(c, e.id);
    }
}

/// `setAvoidTarget` of hoglins, and what piglins add to it.
fn flee_from(c: &mut Cx, id: i32) {
    let n = rest(c, 100, 400);
    let b = c.brm();
    b.erase(Mem::AngryAt);
    b.erase(Mem::Target);
    b.erase(Mem::WalkTarget);
    b.set_for(Mem::AvoidTarget, Val::Who(id), n);
    if c.name() == "piglin" {
        no_more_hoglins(c);
    }
}

fn flee_from_nearest(c: &mut Cx, e: Ent) {
    let get = |c: &Cx, m: Mem| c.br().who(m).and_then(|i| c.ent(i));
    let e = nearer(c, get(c, Mem::AvoidTarget), e);
    let e = nearer(c, get(c, Mem::Target), e);
    flee_from(c, e.id);
}

/// `broadcastRetreat`
fn tell_to_flee(c: &mut Cx, e: Ent) {
    let l = if c.name() == "hoglin" { Mem::VisibleHoglins } else { Mem::VisiblePiglins };
    for k in c.br().crowd(l).to_vec() {
        with(c, k, |c| {
            if c.name() != "piglin_brute" {
                flee_from_nearest(c, e);
            }
        });
    }
}

fn count(c: &Cx, m: Mem) -> i64 {
    c.br().time(m).unwrap_or(0)
}

fn hoglins_outnumber(c: &Cx) -> bool {
    count(c, Mem::HoglinCount) > count(c, Mem::PiglinCount) + 1
}

fn piglins_outnumber(c: &Cx) -> bool {
    !c.m().is_baby && count(c, Mem::PiglinCount) > count(c, Mem::HoglinCount) + 1
}

fn set_target(c: &mut Cx, id: i32) {
    let b = c.brm();
    b.erase(Mem::CantReachSince);
    b.erase(Mem::Breed);
    b.set_for(Mem::Target, Val::Who(id), 200);
}

/// `broadcastAttackTarget`
fn tell_target(c: &mut Cx, e: Ent) {
    for k in c.br().crowd(Mem::VisibleHoglins).to_vec() {
        with(c, k, |c| {
            if !c.br().has(Mem::Pacified) {
                let t = c.br().who(Mem::Target).and_then(|i| c.ent(i));
                let to = nearer(c, t, e);
                set_target(c, to.id);
            }
        });
    }
}

/// `wasHurtBy`
fn hurt_by(c: &mut Cx, e: Ent) {
    let n = kind_name(&e);
    match c.name() {
        "piglin" => {
            if n == "piglin" {
                return;
            }
            if !c.m().worn(1).is_empty() {
                stop_holding(c, false);
            }
            let b = c.brm();
            for m in [Mem::CelebrateAt, Mem::Dancing, Mem::AdmiringItem] {
                b.erase(m);
            }
            if e.player {
                b.set_for(Mem::AdmiringDisabled, Val::Yes, 400);
            }
            if c.br().who(Mem::AvoidTarget).and_then(|i| c.ent(i)).is_some_and(|a| a.kind != e.kind) {
                c.brm().erase(Mem::AvoidTarget);
            }
            if c.m().is_baby {
                c.brm().set_for(Mem::AvoidTarget, Val::Who(e.id), 100);
                if may_attack(c, &e, true) {
                    tell_grudge(c, e.id);
                }
            } else if n == "hoglin" && hoglins_outnumber(c) {
                flee_from(c, e.id);
                tell_to_flee(c, e);
            } else {
                retaliate(c, &e);
            }
        }
        "piglin_brute" => {
            if !is_piglin(n) {
                retaliate(c, &e);
            }
        }
        "hoglin" => {
            let b = c.brm();
            b.erase(Mem::Pacified);
            b.erase(Mem::Breed);
            if c.m().is_baby {
                flee_from_nearest(c, e);
            } else if (c.br().active != Activity::Avoid || n != "piglin") && n != "hoglin" && !much_further(c, &e) && may_attack(c, &e, false) {
                set_target(c, e.id);
                tell_target(c, e);
            }
        }
        _ => {
            if e.vulnerable_player() && !much_further(c, &e) {
                set_target(c, e.id);
            }
        }
    }
}

impl TenantRuntime {
    pub(super) fn nether_hurt(&self, g: &mut TenantInner, i: usize, from: &Blame) {
        let m = &g.mobs[i];
        let (id, dim, now) = (m.entity_id, m.dimension, g.meta.world_age.max(0) as u64);
        let Some(by) = from.by.filter(|_| m.ai.is_some()) else { return };
        let mut c = Cx { rt: self, g, interner: &self.interner, id, i, dim, now };
        if let Some(e) = c.ent(by) {
            hurt_by(&mut c, e);
        }
    }

    /// `PiglinAi.angerNearbyPiglins`: piglins mind their gold.
    pub(crate) fn anger_piglins(&self, g: &mut TenantInner, eid: i32, unseen: bool) {
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, b, now) = (p.dimension, crate::vanilla::player_move::bb(p).inflate(16.0), g.meta.world_age.max(0) as u64);
        let l: Vec<i32> = g
            .mobs
            .iter()
            .filter(|m| m.dimension == dim && m.def().name == "piglin" && m.ai.is_some() && super::mob_ent(m).bb().intersects(&b))
            .map(|m| m.entity_id)
            .collect();
        for id in l {
            let Some(i) = index_of(g, id) else { continue };
            let mut c = Cx { rt: self, g, interner: &self.interner, id, i, dim, now };
            if c.br().active != Activity::Idle || !unseen && !c.aware_of(eid) {
                continue;
            }
            if universal(&c) {
                set_grudge_or_nearest(&mut c, eid);
            } else {
                set_grudge(&mut c, eid);
            }
        }
    }

    /// `PiglinAi.mobInteract`; whether it takes the item.
    pub(crate) fn offer_gold(&self, g: &mut TenantInner, id: i32, s: ItemStack) -> bool {
        let Some(i) = index_of(g, id) else { return false };
        let m = &g.mobs[i];
        if !gold(&s) || m.is_baby || has(m, Mem::AdmiringItem) || has(m, Mem::AdmiringDisabled) {
            return false;
        }
        let (dim, now) = (m.dimension, g.meta.world_age.max(0) as u64);
        let mut c = Cx { rt: self, g, interner: &self.interner, id, i, dim, now };
        hold(&mut c, s);
        c.brm().set_for(Mem::AdmiringItem, Val::Yes, 119);
        stop_walking(&mut c);
        true
    }
}

fn stop_walking(c: &mut Cx) {
    c.brm().erase(Mem::WalkTarget);
    if let Some(a) = c.mm().ai.as_mut() {
        a.nav.stop();
    }
}

/// `initMemories`
pub fn born(m: &mut WorldMob, r: &mut super::Rng) {
    let home = Val::At(m.dimension, BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32));
    let hunt = 600 + r.int(1801) as i64;
    let brute = m.def().name == "piglin_brute";
    if let Some(b) = super::brain::brain_mut(m) {
        if brute {
            b.set(Mem::Home, home);
        } else {
            b.set_for(Mem::HuntedRecently, Val::Yes, hunt);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Gold
// ---------------------------------------------------------------------------------------------

/// `holdInOffhand`
fn hold(c: &mut Cx, s: ItemStack) {
    let old = c.m().worn(1);
    if !old.is_empty() {
        drop_at_feet(c, old);
    }
    let m = c.mm();
    m.wear(1, s);
    m.always_drop(1);
    if !gold(&s) {
        m.ext_mut().persistence_required = true;
    }
}

/// `Piglin.addToInventory`; what does not fit comes back.
fn put_away(m: &mut WorldMob, mut s: ItemStack) -> ItemStack {
    let l = &mut m.keep_mut().items;
    for i in l.iter_mut() {
        if i.is_empty() || !i.can_stack_with(&s) {
            continue;
        }
        let n = s.count.min(i.max_stack_size().saturating_sub(i.count));
        i.count += n;
        s.count -= n;
        if s.count == 0 {
            return ItemStack::EMPTY;
        }
    }
    if l.len() < 8 {
        l.push(s);
        return ItemStack::EMPTY;
    }
    s
}

fn has_room(m: &WorldMob, s: &ItemStack) -> bool {
    let l = m.keep.as_ref().map_or(&[][..], |k| &k.items);
    l.len() < 8 || l.iter().any(|i| i.can_stack_with(s) && i.count < i.max_stack_size())
}

/// `throwItems`
fn throw(c: &mut Cx, l: Vec<ItemStack>, to_player: bool) {
    let l: Vec<ItemStack> = l.into_iter().filter(|s| !s.is_empty()).collect();
    if l.is_empty() {
        return;
    }
    let p = if to_player { c.br().who(Mem::Player).and_then(|i| c.ent(i)).map(|e| e.pos()) } else { None };
    let p = p.or_else(|| c.land_pos(4, 2)).unwrap_or(c.pos());
    c.swing_off();
    for s in l {
        c.throw(s, [p[0], p[1] + 1.0, p[2]]);
    }
}

fn put_in_inventory(c: &mut Cx, s: ItemStack) {
    let left = put_away(c.mm(), s);
    throw(c, vec![left], false);
}

/// `stopHoldingOffHandItem`
fn stop_holding(c: &mut Cx, barter: bool) {
    let s = c.m().worn(1);
    c.mm().wear(1, ItemStack::EMPTY);
    if !c.m().is_baby {
        if gold(&s) {
            if barter {
                let who = crate::vanilla::drops::mob_who(c.m());
                let at = c.block();
                let l = c.rt.roll_at(c.g, "gameplay/piglin_bartering", c.dim, at, who, ItemStack::EMPTY);
                throw(c, l, true);
            }
        } else if super::gear::equip(c, s).is_empty() {
            put_in_inventory(c, s);
        }
    } else if super::gear::equip(c, s).is_empty() {
        let held = c.m().worn(0);
        if loved(&held) {
            put_in_inventory(c, held);
        } else {
            throw(c, vec![held], true);
        }
        let m = c.mm();
        m.wear(0, s);
        m.always_drop(0);
        m.ext_mut().persistence_required = true;
    }
}

/// `PiglinAi.wantsToPickup`
pub fn wants_item(m: &WorldMob, s: &ItemStack) -> bool {
    let is = |t: &'static str| Tempt::Tag(t).is(s.item_id);
    let free = || m.worn(1).is_empty() || !loved(&m.worn(1));
    if m.is_baby && is("ignored_by_piglin_babies") || is("piglin_repellents") || has(m, Mem::AdmiringDisabled) && has(m, Mem::Target) {
        return false;
    }
    if gold(s) {
        return free();
    }
    let room = has_room(m, s);
    if item_name(s.item_id) == "gold_nugget" {
        room
    } else if is("piglin_food") {
        !has(m, Mem::AteRecently) && room
    } else if !loved(s) {
        let slot = crate::vanilla::mob_interact::slot_for("piglin", s).unwrap_or(0);
        super::gear::replaces(m, s, &m.worn(slot), slot)
    } else {
        free() && room
    }
}

/// `Piglin.canReplaceCurrentItem`: gold and good weapons come first.
pub fn prefers(m: &WorldMob, new: &ItemStack, old: &ItemStack) -> Option<bool> {
    let good = |s: &ItemStack| loved(s) || !s.is_empty() && !m.is_baby && Tempt::Tag("piglin_preferred_weapons").is(s.item_id);
    match (good(new), good(old)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// `PiglinAi.pickUpItem`; how much of it is taken.
pub fn pick_up(c: &mut Cx, s: ItemStack) -> u8 {
    stop_walking(c);
    if item_name(s.item_id) == "gold_nugget" {
        // Paper leaves them where they are.
        return 0;
    }
    let one = ItemStack { count: 1, ..s };
    if loved(&one) {
        c.brm().erase(Mem::TryingToReach);
        hold(c, one);
        c.brm().set_for(Mem::AdmiringItem, Val::Yes, 119);
    } else if Tempt::Tag("piglin_food").is(one.item_id) && !c.br().has(Mem::AteRecently) {
        c.brm().set_for(Mem::AteRecently, Val::Yes, 200);
    } else if super::gear::equip(c, one).is_empty() {
        put_in_inventory(c, one);
    }
    1
}

// ---------------------------------------------------------------------------------------------
// Behaviors
// ---------------------------------------------------------------------------------------------

/// Where the one it attacks died, and what it was.
fn fallen(c: &Cx, id: i32) -> Option<(bool, bool, BlockPos)> {
    if let Some(d) = c.g.dying.iter().find(|d| d.id == id) {
        let hoglin = atomic_data::entity_def(d.kind).is_some_and(|d| d.name == "hoglin");
        return Some((false, hoglin, crate::vanilla::sculk::block_of(d.at)));
    }
    c.g.players.get(&id).filter(|p| p.vitals.is_dead).map(|p| (true, false, crate::vanilla::sculk::block_of([p.x, p.y, p.z])))
}

fn forgives(c: &Cx) -> bool {
    c.g.rules(c.dim).get_bool(rule::FORGIVE_DEAD_PLAYERS)
}

/// Those that are over as soon as they have run.
pub fn shot(c: &mut Cx, b: &mut Own) -> Option<bool> {
    let ent = |c: &Cx, m: Mem| c.br().who(m).and_then(|i| c.ent(i));
    Some(match b {
        Own::Attack => {
            if c.name() == "piglin" && c.m().is_baby {
                return Some(false);
            }
            let Some(e) = prey(c) else { return Some(false) };
            let b = c.brm();
            b.set(Mem::Target, Val::Who(e.id));
            b.erase(Mem::CantReachSince);
            true
        }
        Own::ToLookCalm(speed) => {
            let Some(s) = c.br().look().filter(|_| !c.br().has(Mem::GoldBearer)) else { return Some(false) };
            c.brm().walk_to(s, *speed, 3);
            true
        }
        Own::Avoid { mem, speed, dist, always } => {
            if *mem == Mem::AdultPiglin && c.m().is_baby {
                return Some(false);
            }
            let from = match c.br().at(*mem) {
                Some((_, p)) => super::brain::bottom(p),
                None => match ent(c, *mem) {
                    Some(e) => e.pos(),
                    None => return Some(false),
                },
            };
            let old: Option<Walk> = c.br().walk();
            if old.is_some() && !*always || c.dist2(from) >= *dist * *dist {
                return Some(false);
            }
            let p = c.pos();
            if let Some(to) = old.filter(|w| w.speed == *speed).and_then(|w| c.spot(w.to)) {
                let dot: f64 = (0..3).map(|k| (to.0[k] - p[k]) * (from[k] - p[k])).sum();
                if dot < 0.0 {
                    return Some(false);
                }
            }
            for _ in 0..10 {
                if let Some(t) = c.land_pos_dir(16, 7, p[0] - from[0], p[2] - from[2]) {
                    c.brm().walk_to(Spot::Block(crate::vanilla::sculk::block_of(t)), *speed, 0);
                    break;
                }
            }
            true
        }
        Own::Copy { from, to, baby } => {
            if *baby && !c.m().is_baby || !*baby && !near_zombified(c) || c.br().has(*to) {
                return Some(false);
            }
            let Some(id) = c.br().who(*from) else { return Some(false) };
            let n = between(c, 100, 140);
            c.brm().set_for(*to, Val::Who(id), n);
            true
        }
        Own::RideBaby(wait) => {
            if !c.m().is_baby {
                return Some(false);
            }
            if *wait == 0 {
                *wait = between(c, 200, 800) as i32 - 1;
                return Some(false);
            }
            *wait -= 1;
            if *wait != 0 {
                return Some(false);
            }
            let Some(id) = c.br().who(Mem::BabyHoglin) else { return Some(false) };
            let n = between(c, 200, 600);
            c.brm().set_for(Mem::RideTarget, Val::Who(id), n);
            true
        }
        Own::StopHolding => {
            if c.m().worn(1).is_empty() || item_name(c.m().worn(1).item_id) == "shield" {
                return Some(false);
            }
            stop_holding(c, true);
            true
        }
        Own::Admire => {
            let id = c.br().who(Mem::Item);
            if !c.g.dropped_items.iter().any(|i| Some(i.entity_id) == id && loved(&i.item)) {
                return Some(false);
            }
            c.brm().set_for(Mem::AdmiringItem, Val::Yes, 119);
            true
        }
        Own::Celebrate => {
            let Some((player, hoglin, at)) = c.br().who(Mem::Target).and_then(|i| fallen(c, i)) else { return Some(false) };
            let (dances, over, dim) = (hoglin && c.rng().f32() < 0.1, !player || forgives(c), c.dim);
            let b = c.brm();
            if dances {
                b.set_for(Mem::Dancing, Val::Yes, 300);
            }
            b.set_for(Mem::CelebrateAt, Val::At(dim, at), 300);
            if over {
                b.erase(Mem::Target);
                b.erase(Mem::AngryAt);
            }
            true
        }
        Own::Calm => {
            let gone = c.br().known(Mem::AngryAt).and_then(|k| fallen(c, k.0)).is_some_and(|f| !f.0 || forgives(c));
            if gone {
                c.brm().erase(Mem::AngryAt);
            }
            true
        }
        Own::Hunt => {
            if c.m().is_baby || !hunts(c) {
                return Some(false);
            }
            let Some(id) = c.br().who(Mem::HuntableHoglin) else { return Some(false) };
            set_grudge(c, id);
            no_more_hoglins(c);
            tell_grudge(c, id);
            true
        }
        Own::BackUp => {
            let Some(t) = minds::target(c).filter(|_| c.holding("crossbow")) else { return Some(false) };
            if c.dist2_to(&t) >= 25.0 || !c.aware_of(t.id) {
                return Some(false);
            }
            c.brm().look_to(Spot::Ent(t.id, true));
            let head = c.ai().head_yaw;
            c.aim().mv.strafe(-0.75, 0.0);
            let m = c.mm();
            m.yaw = super::rotate_if_necessary(m.yaw, head, 0.0);
            true
        }
        Own::RememberKill => {
            if c.br().who(Mem::Target).and_then(|i| fallen(c, i)).is_some_and(|f| f.1) {
                no_more_hoglins(c);
            }
            true
        }
        Own::FleeZombified => {
            let yes = near_zombified(c);
            if yes {
                c.brm().erase(Mem::Target);
            }
            yes
        }
        Own::ToParty => {
            let (close, speed) = if dances(c.m()) { (4, 0.6) } else { (2, 1.0) };
            return minds::shot(c, &mut Own::GoToTarget { mem: Mem::CelebrateAt, close, speed });
        }
        Own::ToItem { speed, far } => {
            let Some(id) = c.br().who(Mem::Item) else { return Some(false) };
            let Some(at) = c.g.dropped_items.iter().find(|i| i.entity_id == id).map(|i| [i.x, i.y, i.z]) else { return Some(false) };
            let free = c.m().worn(1).is_empty() || !loved(&c.m().worn(1));
            if !free || c.dist2(at) >= *far * *far || !c.g.in_border(c.dim, crate::vanilla::sculk::block_of(at)) {
                return Some(false);
            }
            let b = c.brm();
            b.look_to(Spot::Ent(id, true));
            b.walk_to(Spot::Ent(id, false), *speed, 0);
            true
        }
        Own::TooFar => {
            if !c.m().worn(1).is_empty() {
                return Some(false);
            }
            let id = c.br().who(Mem::Item);
            let near = c.g.dropped_items.iter().find(|i| Some(i.entity_id) == id).is_some_and(|i| c.dist2([i.x, i.y, i.z]) < 81.0);
            if !near {
                c.brm().erase(Mem::AdmiringItem);
            }
            !near
        }
        Own::Tired => {
            if !c.m().worn(1).is_empty() {
                return Some(false);
            }
            let n = c.br().time(Mem::TryingToReach);
            let b = c.brm();
            match n {
                None => b.set(Mem::TryingToReach, Val::Time(0)),
                Some(n) if n > 200 => {
                    b.erase(Mem::AdmiringItem);
                    b.erase(Mem::TryingToReach);
                    b.set_for(Mem::NoWalkToAdmire, Val::Yes, 200);
                }
                Some(n) => b.set(Mem::TryingToReach, Val::Time(n + 1)),
            }
            true
        }
        Own::StopFleeing => {
            let stops = if c.name() == "hoglin" {
                !c.m().is_baby && !piglins_outnumber(c)
            } else {
                match ent(c, Mem::AvoidTarget) {
                    None => true,
                    Some(e) if kind_name(&e) == "hoglin" => !hoglins_outnumber(c),
                    Some(e) => zombified(&e) && c.br().who(Mem::Zombified) != Some(e.id),
                }
            };
            if stops {
                c.brm().erase(Mem::AvoidTarget);
            }
            stops
        }
        Own::Mount(speed) => {
            let Some(e) = ent(c, Mem::RideTarget).filter(|_| c.m().vehicle.is_none()) else { return Some(false) };
            if c.dist2_to(&e) < 1.0 {
                // getTopPassenger: up to three of them on a hoglin
                let mut on = e.id;
                for _ in 0..2 {
                    match c.g.riding.passengers(on).first() {
                        Some(p) => on = *p,
                        None => break,
                    }
                }
                let id = c.id;
                c.rt.start_riding(c.g, id, on, false);
            } else {
                let b = c.brm();
                b.look_to(Spot::Ent(e.id, true));
                b.walk_to(Spot::Ent(e.id, false), *speed, 1);
            }
            true
        }
        Own::RideLook => {
            if c.m().vehicle.is_none() {
                return Some(false);
            }
            let k = match c.rng().int(4) {
                0 => Kind::Player,
                1 => Kind::Is("piglin"),
                2 => Kind::Any,
                _ => return Some(true),
            };
            if let Some(e) = c.closest(|c, e| k.matches(c, e) && c.dist2_to(e) <= 64.0) {
                c.brm().look_to(Spot::Ent(e.id, true));
            }
            true
        }
        Own::Dismount => {
            let v = c.m().vehicle;
            let Some(id) = v.or(c.br().who(Mem::RideTarget)) else { return Some(false) };
            let ok = c.ent(id).filter(|e| e.alive && c.dist2_to(e) < 64.0).is_some_and(|e| {
                let hurt = c.br().has(Mem::HurtBy) || index_of(c.g, id).is_some_and(|i| has(&c.g.mobs[i], Mem::HurtBy));
                let pile = kind_name(&e) == "piglin" && c.g.vehicle_of(id).is_none();
                e.player || e.baby && !hurt && !pile
            });
            if ok {
                return Some(false);
            }
            let id = c.id;
            if v.is_some() {
                c.rt.stop_riding(c.g, id);
            }
            c.brm().erase(Mem::RideTarget);
            true
        }
        Own::Passive => {
            let b = c.brm();
            b.set_for(Mem::Pacified, Val::Yes, 200);
            b.erase(Mem::Target);
            true
        }
        Own::Melee(n) if *n == 0 => {
            let n = if c.m().is_baby { 15 } else { 40 };
            return minds::shot(c, &mut Own::Melee(n));
        }
        _ => return None,
    })
}

/// Whether a shot reaches the one it attacks (`isWithinAttackRange`).
fn in_range(c: &mut Cx, t: &Ent) -> bool {
    c.holding("crossbow") && c.aware_of(t.id) && c.dist2_to(t) < 64.0
}

/// `CrossbowAttack.checkExtraStartConditions`
pub fn aims(c: &mut Cx) -> bool {
    minds::target(c).is_some_and(|t| in_range(c, &t))
}

/// `CrossbowAttack.tick`
pub fn shoots(c: &mut Cx, state: &mut u8, delay: &mut i32) {
    let Some(t) = minds::target(c) else { return };
    c.brm().look_to(Spot::Ent(t.id, true));
    match *state {
        0 => {
            c.aim().using = 1;
            *state = 1;
        }
        1 => {
            let a = c.aim();
            if a.using == 0 {
                *state = 0;
                return;
            }
            a.using += 1;
            super::special::winds_up(c);
            if c.ai().using > 25 {
                c.aim().using = 0;
                *state = 2;
                *delay = 20 + c.rng().int(20);
            }
        }
        2 => {
            *delay -= 1;
            if *delay == 0 {
                *state = 3;
            }
        }
        _ => {
            super::special::shoot(c, &t, 1.0);
            c.mm().no_action = 0;
            *state = 0;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tusks
// ---------------------------------------------------------------------------------------------

/// `doHurtTarget` of hoglins and zoglins
pub fn strike(c: &mut Cx, e: &Ent) {
    let name = c.name();
    c.event(4);
    c.say(&format!("entity.{name}.attack"));
    if name == "hoglin" && !c.m().is_baby {
        if kind_name(e) == "piglin" && piglins_outnumber(c) {
            flee_from(c, e.id);
            tell_to_flee(c, *e);
        } else {
            tell_target(c, *e);
        }
    }
    // HoglinBase.hurtAndThrowTarget
    let f = c.attr(attr::ATTACK_DAMAGE) as f32;
    let baby = c.m().is_baby;
    let f = if !baby && f as i32 > 0 { f / 2.0 + c.rng().int(f as i32) as f32 } else { f };
    if c.hurt(e, f, "mob_attack") && c.alive() {
        c.post_attack(e.id);
        if !baby {
            throw_up(c, e);
        }
    }
}

/// `HoglinBase.throwTarget`
pub fn throw_up(c: &mut Cx, e: &Ent) {
    let resists = match index_of(c.g, e.id) {
        Some(i) => super::attribute(&c.g.mobs[i], attr::KNOCKBACK_RESISTANCE),
        None => c.g.players.get(&e.id).map_or(0.0, |p| crate::vanilla::living::player_attribute(p, "knockback_resistance")),
    };
    let d = c.attr(attr::ATTACK_KNOCKBACK) - resists;
    if d <= 0.0 {
        return;
    }
    let p = c.pos();
    let (dx, dz) = (e.x - p[0], e.z - p[2]);
    let len = (dx * dx + dz * dz).sqrt().max(1.0e-9);
    let a = (c.rng().int(21) - 10) as f32;
    let k = d * (c.rng().f32() * 0.5 + 0.2) as f64;
    let (s, co) = (super::sin(a) as f64, super::cos(a) as f64);
    let (x, z) = (dx / len * k, dz / len * k);
    let v = [x * co + z * s, d * c.rng().f32() as f64 * 0.5, z * co - x * s];
    c.rt.shove(c.g, e.id, v);
}

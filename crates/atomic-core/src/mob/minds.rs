//! Mobs other than villagers whose AI is a brain: what each of them has in it, and the behaviors
//! they share.

use super::beasts::{self, Cond};
use super::piglins;
use super::brain::{Brain, Kind, Mem, Sensor, Spot, Val};
use super::{Cx, Ent};
use crate::mob_ai::WorldMob;
use crate::vanilla::attributes::attr;
use atomic_protocol::types::BlockPos;

/// Behaviors that villagers do not have.
#[derive(Debug, Clone)]
pub enum Own {
    /// `RandomStroll.stroll`
    Stroll { speed: f32, h: i32, v: i32 },
    /// `GoToTargetLocation`
    GoToTarget { mem: Mem, close: i32, speed: f32 },
    /// `StopAttackingIfTargetInvalid`
    StopAttacking { tires: bool },
    /// `SetEntityLookTarget` for the one it attacks
    LookAtTarget,
    /// `SetWalkTargetFromAttackTargetIfTargetOutOfReach`
    WalkToTarget(f32),
    /// `MeleeAttack`
    Melee(i64),
    ForceUnmount,
    // Wardens
    WardenLook,
    SetRoarTarget,
    TryToSniff,
    KeepAwake,
    Emerging,
    Digging,
    Sniffing,
    Roar,
    SonicBoom,
    // Animals
    /// `SetEntityLookTargetSometimes`
    Glance { who: Option<Kind>, wait: i32 },
    /// `SetWalkTargetFromLookTarget`; with `same`, only to where it is as wet as here
    ToLook { speed: f32, same: bool },
    SwimStroll(f32),
    /// `RandomStroll.stroll` that stays out of the water
    DryStroll(f32),
    FlyStroll(f32),
    When(Cond),
    /// `CountDownCooldownTicks`
    Countdown(Mem),
    /// `AnimalPanic`
    Panic { speed: f32 },
    /// `AnimalMakeLove`
    Breed { speed: f32, close: i32, birth: i64 },
    /// `FollowTemptation`: how close it comes, and how close a baby does
    Tempted { speed: f32, close: f64, baby: f64 },
    /// `BabyFollowAdult`
    FollowAdult(f32),
    /// `LongJumpMidJump`
    MidJump,
    /// `LongJumpToRandomPos`, and `LongJumpToPreferredBlock` for frogs
    LongJump {
        high: i32,
        wide: i32,
        frog: bool,
        from: Option<[f64; 3]>,
        tries: i32,
        left: Vec<(BlockPos, i32)>,
        rest: Vec<(BlockPos, i32)>,
        picky: bool,
        chosen: Option<[f64; 3]>,
        since: i64,
    },
    PrepareRam { target: i32, from: Option<BlockPos>, at: BlockPos, there: i64 },
    /// `RamTarget`
    Ram { dir: [f64; 2] },
    /// `StartAttacking`
    StartAttack,
    /// `EraseMemoryIf(isBreeding, ...)`
    EraseIfBreeding(Mem),
    PlayDead,
    ValidatePlayDead,
    /// `TryFindWater`, `TryFindLand` and `TryFindLandNearWater`
    FindWater { range: i32, speed: f32, next: i64 },
    FindLand { range: i32, speed: f32, next: i64 },
    LandNearWater { range: i32, speed: f32, next: i64 },
    /// `TryLaySpawnOnWaterNearLand`
    LaySpawn,
    Croak(i32),
    /// `ShootTongue`
    Tongue { step: u8, time: i32, path: i32 },
    /// `RandomLookAround`
    LookAbout { lo: i32, hi: i32, yaw: f32 },
    // Armadillos
    RollOut,
    BallUp { peek: i32, near: bool },
    /// `RandomSitting` of camels
    Sit,
    // Sniffers
    DigUp { until: i64 },
    Rise { until: i64 },
    Happy,
    Scent,
    Search,
    SniffAbout { until: i64 },
    // Allays
    /// `GoToWantedItem`
    Fetch { speed: f32, far: f64 },
    /// `GoAndGiveItemsToTarget`
    Give,
    /// `StayCloseToTarget`
    StayClose,
    // Piglins and hoglins
    /// `StartAttacking` for the one it finds itself
    Attack,
    /// `SetWalkTargetAwayFrom`; with `always`, even if it is on its way
    Avoid { mem: Mem, speed: f32, dist: f64, always: bool },
    /// `CopyMemoryWithExpiry`: what babies, or those near the undead, take to heart
    Copy { from: Mem, to: Mem, baby: bool },
    ToLookCalm(f32),
    StopHolding,
    Admire,
    Celebrate,
    Calm,
    Hunt,
    RideBaby(i32),
    BackUp,
    Crossbow { state: u8, delay: i32 },
    RememberKill,
    FleeZombified,
    ToParty,
    ToItem { speed: f32, far: f64 },
    TooFar,
    Tired,
    StopFleeing,
    Mount(f32),
    RideLook,
    Dismount,
    /// `BecomePassiveIfMemoryPresent`
    Passive,
    Gust(super::breeze::Gust),
    Stalk(super::creaking::Stalk),
}

/// Memories a behavior needs, and those there must not be.
pub fn wants(b: &Own) -> (&'static [Mem], &'static [Mem]) {
    use Mem::*;
    match b {
        Own::Stroll { .. } => (&[], &[WalkTarget]),
        Own::GoToTarget { .. } => (&[], &[Target, WalkTarget]),
        Own::StopAttacking { .. } | Own::WalkToTarget(_) => (&[Target], &[]),
        Own::LookAtTarget => (&[Target, Visible], &[LookTarget]),
        Own::Melee(_) => (&[Target, Visible], &[AttackCooling]),
        Own::Emerging => (&[Emerging], &[WalkTarget]),
        Own::Digging => (&[], &[Target, WalkTarget]),
        Own::Sniffing => (&[Sniffing], &[Target, WalkTarget]),
        Own::Roar => (&[RoarTarget], &[Target]),
        Own::SonicBoom => (&[Target], &[SonicCooldown]),
        Own::Gust(g) => super::breeze::wants(g),
        Own::Stalk(s) => super::creaking::wants(s),
        _ => piglins::wants(b).unwrap_or_else(|| beasts::wants(b)),
    }
}

/// Kinds that think with what is in here.
pub fn has_mind(name: &str) -> bool {
    matches!(name, "warden" | "breeze" | "creaking") || beasts::is_beast(name) || piglins::is_one(name)
}

pub fn sensors(name: &str) -> &'static [Sensor] {
    match name {
        "warden" => super::warden::SENSORS,
        "breeze" => super::breeze::SENSORS,
        "creaking" => super::creaking::SENSORS,
        _ if piglins::is_one(name) => piglins::sensors(name),
        _ => beasts::sensors(name),
    }
}

pub fn fill(br: &mut Brain, m: &WorldMob) {
    match m.def().name {
        "warden" => super::warden::fill(br),
        "breeze" => super::breeze::fill(br),
        "creaking" => super::creaking::fill(br),
        name if piglins::is_one(name) => piglins::fill(br, name),
        name => beasts::fill(br, name),
    }
}

/// What a mob does after its brain has ticked (`updateActivity`).
pub fn after(c: &mut Cx) {
    if c.name() == "warden" {
        super::warden::after(c);
    } else {
        if c.name() == "breeze" {
            super::breeze::after(c);
        } else if c.name() == "creaking" {
            super::creaking::after(c);
        } else if piglins::is_one(c.name()) {
            piglins::after(c);
        } else {
            beasts::after(c);
        }
        if !c.alive() {
            return;
        }
    }
    let t = c.br().who(Mem::Target);
    c.aim().target = t;
}

/// `getTargetFromBrain`
pub fn target(c: &Cx) -> Option<Ent> {
    c.br().who(Mem::Target).and_then(|i| c.ent(i))
}

/// `StopAttackingIfTargetInvalid.isTiredOfTryingToReachTarget`
fn tired(c: &Cx) -> bool {
    c.br().time(Mem::CantReachSince).is_some_and(|t| c.now as i64 - t > 200)
}

/// Behaviors that are over as soon as they have run; `None` for those that last.
pub fn shot(c: &mut Cx, b: &mut Own) -> Option<bool> {
    Some(match b {
        Own::Stroll { .. } if beasts::refuses(c) => false,
        Own::Stroll { speed, h, v } => {
            let to = c.land_pos(*h, *v);
            c.walk_or_forget(to, *speed, 0);
            true
        }
        Own::GoToTarget { mem, close, speed } => {
            let Some((_, p)) = c.br().at(*mem) else { return Some(false) };
            if crate::vanilla::sculk::dist2(p, c.block()) >= (*close * *close) as i64 {
                let (x, z) = (c.rng().int(3) - 1, c.rng().int(3) - 1);
                let to = Spot::Block(atomic_protocol::types::BlockPos::new(p.x + x, p.y, p.z + z));
                let (s, n) = (*speed, *close);
                let b = c.brm();
                b.look_to(to);
                b.walk_to(to, s, n);
            }
            true
        }
        Own::StopAttacking { tires } => {
            let Some(id) = c.br().who(Mem::Target) else { return Some(false) };
            let e = c.ent(id).filter(|e| e.alive);
            let ok = e.is_some_and(|e| still_wanted(c, &e)) && !(*tires && tired(c));
            if !ok {
                lost(c, id);
                c.brm().erase(Mem::Target);
                c.aim().target = None;
            }
            true
        }
        Own::LookAtTarget => {
            let Some(t) = target(c) else { return Some(false) };
            let r = c.attr(attr::FOLLOW_RANGE);
            if !c.aware_of(t.id) || c.dist2_to(&t) > r * r {
                return Some(false);
            }
            c.brm().look_to(Spot::Ent(t.id, true));
            true
        }
        Own::WalkToTarget(speed) => {
            let Some(t) = target(c) else { return Some(false) };
            // isWithinAttackRange
            let shoots = c.name() == "piglin" && c.holding("crossbow");
            if c.aware_of(t.id) && if shoots { c.dist2_to(&t) < 49.0 } else { c.in_melee_range(&t) } {
                c.brm().erase(Mem::WalkTarget);
            } else {
                let s = beasts::swims_at(c, *speed);
                let b = c.brm();
                b.look_to(Spot::Ent(t.id, true));
                b.walk_to(Spot::Ent(t.id, false), s, 0);
            }
            true
        }
        Own::Melee(cooldown) if *cooldown > 0 => {
            let Some(t) = target(c) else { return Some(false) };
            let shoots = c.name() == "piglin" && c.holding("crossbow");
            if shoots || !c.in_melee_range(&t) || !c.aware_of(t.id) {
                return Some(false);
            }
            let n = *cooldown;
            c.brm().look_to(Spot::Ent(t.id, true));
            c.swing();
            strike(c, &t);
            if c.alive() {
                c.brm().set_for(Mem::AttackCooling, Val::Yes, n);
            }
            true
        }
        Own::Gust(g) => return super::breeze::shot(c, g),
        Own::Stalk(s) => return super::creaking::shot(c, s),
        _ if c.name() == "warden" => return super::warden::shot(c, b),
        _ if piglins::is_one(c.name()) => match piglins::shot(c, b) {
            Some(r) => r,
            None => return beasts::shot(c, b),
        },
        _ => return beasts::shot(c, b),
    })
}

fn still_wanted(c: &mut Cx, e: &Ent) -> bool {
    match c.name() {
        "warden" => super::warden::wants(c, e),
        n if piglins::is_one(n) => piglins::still_wanted(c, e),
        _ => e.vulnerable_player(),
    }
}

fn lost(c: &mut Cx, id: i32) {
    if c.name() == "warden" {
        super::warden::lost(c, id);
    } else {
        beasts::lost(c, id);
    }
}

fn strike(c: &mut Cx, e: &Ent) {
    match c.name() {
        "warden" => super::warden::strike(c, e),
        "hoglin" | "zoglin" => piglins::strike(c, e),
        _ => {
            c.attack(e);
        }
    }
}

/// `checkExtraStartConditions`
pub fn can_start(c: &mut Cx, b: &mut Own) -> bool {
    if let Own::Gust(g) = b {
        return super::breeze::can_start(c, g);
    }
    if let Own::Stalk(_) = b {
        return super::creaking::can_start(c);
    }
    match c.name() {
        "warden" => super::warden::can_start(c, b),
        "piglin" if matches!(b, Own::Crossbow { .. }) => piglins::aims(c),
        _ => beasts::can_start(c, b),
    }
}

pub fn start(c: &mut Cx, b: &mut Own) {
    if let Own::Gust(g) = b {
        return super::breeze::start(c, g);
    }
    if let Own::Stalk(_) = b {
        return;
    }
    match c.name() {
        "warden" => super::warden::start(c, b),
        _ => beasts::start(c, b),
    }
}

/// `canStillUse`
pub fn goes_on(c: &mut Cx, b: &mut Own) -> bool {
    if let Own::Gust(g) = b {
        return super::breeze::goes_on(c, g);
    }
    if let Own::Stalk(_) = b {
        return super::creaking::can_start(c);
    }
    match c.name() {
        "warden" => !matches!(b, Own::ForceUnmount),
        "piglin" if matches!(b, Own::Crossbow { .. }) => piglins::aims(c),
        _ => beasts::goes_on(c, b),
    }
}

pub fn tick(c: &mut Cx, b: &mut Own) {
    if let Own::Gust(g) = b {
        return super::breeze::tick(c, g);
    }
    if let Own::Stalk(_) = b {
        if c.rng().f32() < 0.8 {
            c.aim().jump = true;
        }
        return;
    }
    if let Own::Crossbow { state, delay } = b {
        return piglins::shoots(c, state, delay);
    }
    match c.name() {
        "warden" => super::warden::tick(c, b),
        _ => beasts::tick_one(c, b),
    }
}

/// `timed_out` tells that it was not its own idea.
pub fn stop(c: &mut Cx, b: &mut Own, timed_out: bool) {
    if let Own::Gust(g) = b {
        return super::breeze::stop(c, g);
    }
    if let Own::Stalk(_) = b {
        return;
    }
    if let Own::Crossbow { .. } = b {
        c.aim().using = 0;
        return;
    }
    match c.name() {
        "warden" => super::warden::stop(c, b),
        _ => beasts::stop(c, b, timed_out),
    }
}

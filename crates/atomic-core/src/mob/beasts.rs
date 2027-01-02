//! Animals that think: goats, axolotls, frogs, tadpoles, allays, armadillos, camels and sniffers.

use super::brain::{beh, bit, bottom, center, move_sink, run_one, try_all, Activity, Beh, Brain, Kind, Mem, Needs, Sensor, Spot, Val, Walk, B};
use super::minds::Own;
use super::path::PathType;
use super::special::Special;
use super::{sin, cos, Cx, Ent, RAD};
use crate::combat::effect_id;
use crate::mob_ai::WorldMob;
use crate::vanilla::attributes::attr;
use crate::vanilla::nbt::Tag;
use crate::vanilla::sculk::{block_of, dist2};
use atomic_data::state_bits;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::sculk::Event;
use atomic_world::vredstone::{rel, tagged, Dir};
use atomic_world::blocks;
use std::f64::consts::FRAC_PI_2;

/// What such an animal is in the middle of.
#[derive(Debug, Clone, Copy, Default)]
pub struct State {
    /// `ArmadilloState` or `Sniffer.State`, and for how long.
    pub state: u8,
    pub since: i32,
    /// `DATA_DROP_SEED_AT_TICK`
    pub drop_at: i32,
    /// `scuteTime`
    pub scute: i32,
    pub dancing: bool,
    pub jukebox: Option<BlockPos>,
    /// `DATA_TONGUE_TARGET_ID` + 1
    pub tongue: i32,
    /// `isPlayingDead`
    pub dead: bool,
    /// What an allay carries for others.
    pub bag: ItemStack,
}

pub fn is_beast(name: &str) -> bool {
    matches!(name, "goat" | "axolotl" | "frog" | "tadpole" | "allay" | "armadillo" | "camel" | "sniffer")
}

pub fn state(m: &WorldMob) -> Option<&State> {
    match m.ai.as_deref().map(|a| &a.special) {
        Some(Special::Beast(s)) => Some(s),
        _ => None,
    }
}

fn st<'a>(c: &'a mut Cx<'_>) -> &'a mut State {
    if !matches!(c.ai().special, Special::Beast(_)) {
        c.aim().special = Special::Beast(State::default());
    }
    match &mut c.aim().special {
        Special::Beast(s) => s,
        _ => unreachable!(),
    }
}

fn note(m: &WorldMob, k: &str) -> f64 {
    super::hurt::note(m, k)
}

pub fn screams(m: &WorldMob) -> bool {
    note(m, "IsScreamingGoat") != 0.0
}

fn between(c: &mut Cx, lo: i32, hi: i32) -> i32 {
    lo + c.rng().int(hi - lo + 1)
}

pub fn in_love(m: &WorldMob) -> bool {
    m.love_ticks > 0
}

/// `ArmadilloState`
pub const STATES: [&str; 4] = ["idle", "rolling", "scared", "unrolling"];

/// Width, height and eye height where the pose has its own.
pub fn dims(m: &WorldMob, name: &str) -> Option<[f64; 3]> {
    match name {
        "goat" if m.ai.as_ref().is_some_and(|a| a.pose == LONG_JUMPING) => Some([0.63, 0.91, 0.7735]),
        "camel" if sits(m) => Some([1.7f32 as f64, (2.375f32 - 1.43) as f64, 0.845f32 as f64]),
        "sniffer" if state(m).is_some_and(|s| s.state == DIGGING) => Some([1.9f32 as f64, (1.75f32 - 0.4) as f64, 0.81f32 as f64]),
        _ => None,
    }
}

pub fn plays_dead(m: &WorldMob) -> bool {
    m.def().name == "axolotl" && state(m).is_some_and(|s| s.dead)
}

/// It does not even turn its body.
pub fn keeps_still(c: &Cx) -> bool {
    scared(c.m()) || refuses(c)
}

pub fn panicking(m: &WorldMob) -> bool {
    super::brain::brain(m).is_some_and(|b| b.has(Mem::Panicking))
}

// ---------------------------------------------------------------------------------------------
// What is in their heads
// ---------------------------------------------------------------------------------------------

pub fn sensors(name: &str) -> &'static [Sensor] {
    use Sensor::*;
    match name {
        "goat" => &[Living, Players, Items, Adult, HurtBy, Tempting],
        "axolotl" => &[Living, Adult, HurtBy, Attackable, Tempting],
        "frog" => &[Living, HurtBy, Attackable, Tempting, InWater],
        "tadpole" => &[Living, Players, HurtBy, Tempting],
        "allay" => &[Living, Players, HurtBy, Items],
        "armadillo" => &[Living, HurtBy, Tempting, Adult, Scare],
        "camel" => &[Living, HurtBy, Tempting, Adult],
        "happy_ghast" => &[Living, HurtBy, Tempting, Adult, Players],
        _ => &[Living, HurtBy, Players, Tempting],
    }
}

fn own(o: Own) -> Beh {
    beh(B::Own(o))
}

fn glance() -> Beh {
    own(Own::Glance { who: Some(Kind::Player), wait: 0 })
}

fn stroll(speed: f32) -> Beh {
    own(Own::Stroll { speed, h: 10, v: 7 })
}

fn to_look(speed: f32) -> Beh {
    own(Own::ToLook { speed, same: false })
}

fn nothing(lo: i32, hi: i32) -> Beh {
    beh(B::DoNothing).lasts(lo, hi)
}

fn panic(speed: f32) -> Beh {
    own(Own::Panic { speed }).lasts(100, 120)
}

fn breed(speed: f32, close: i32) -> Beh {
    own(Own::Breed { speed, close, birth: 0 }).lasts(110, 110)
}

fn tempted(speed: f32, close: f64, baby: f64) -> Beh {
    own(Own::Tempted { speed, close, baby })
}

fn when(c: Cond) -> Beh {
    own(Own::When(c))
}

/// `BehaviorBuilder.triggerIf`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    OnGround,
    InWater,
}

fn needs(need: &[Mem], absent: &[Mem], forget: &[Mem]) -> Needs {
    let all = |l: &[Mem]| l.iter().fold(0, |a, m| a | bit(*m));
    Needs { need: all(need), absent: all(absent), forget: all(forget) }
}

pub fn fill(br: &mut Brain, name: &str) {
    use Mem::*;
    let look = || beh(B::LookSink).lasts(45, 90);
    let count = |m: Mem| own(Own::Countdown(m));
    let jump = |high: i32, wide: i32, frog: bool| {
        own(Own::LongJump { high, wide, frog, from: None, tries: 0, left: Vec::new(), rest: Vec::new(), picky: false, chosen: None, since: 0 }).lasts(200, 200)
    };
    match name {
        "goat" => {
            let core = vec![beh(B::Swim(0.8)), panic(2.0), look(), move_sink(), count(TemptationCooldown), count(LongJumpCooldown), count(RamCooldown)];
            br.add(Activity::Core, 0, core.into_iter().map(|b| (0, b)).collect());
            br.add_when(
                Activity::Idle,
                needs(&[], &[RamTarget, LongJumpMid], &[]),
                vec![
                    (0, glance()),
                    (0, breed(1.0, 2)),
                    (1, tempted(1.25, 2.5, 2.5)),
                    (2, own(Own::FollowAdult(1.25))),
                    (3, run_one(vec![(stroll(1.0), 2), (to_look(1.0), 2), (nothing(30, 60), 1)])),
                ],
            );
            br.add_when(
                Activity::LongJump,
                needs(&[], &[TemptingPlayer, Breed, WalkTarget, LongJumpCooldown], &[]),
                vec![(0, own(Own::MidJump).lasts(100, 100)), (1, jump(5, 5, false))],
            );
            br.add_when(
                Activity::Ram,
                needs(&[], &[TemptingPlayer, Breed, RamCooldown], &[]),
                vec![
                    (0, own(Own::Ram { dir: [0.0; 2] }).lasts(200, 200)),
                    (1, own(Own::PrepareRam { target: 0, from: None, at: BlockPos::new(0, 0, 0), there: 0 }).lasts(160, 160)),
                ],
            );
        }
        "axolotl" => {
            br.add(
                Activity::Core,
                0,
                vec![(0, look()), (0, move_sink()), (0, own(Own::ValidatePlayDead)), (0, count(TemptationCooldown))],
            );
            br.add(
                Activity::Idle,
                0,
                vec![
                    (0, glance()),
                    (1, breed(0.2, 2)),
                    (2, run_one(vec![(tempted(0.5, 2.5, 2.5), 1), (own(Own::FollowAdult(0.6)), 1)])),
                    (3, own(Own::StartAttack)),
                    (3, own(Own::FindWater { range: 6, speed: 0.15, next: 0 })),
                    (
                        4,
                        try_all(vec![
                            (own(Own::SwimStroll(0.5)), 2),
                            (own(Own::DryStroll(0.15)), 2),
                            (own(Own::ToLook { speed: 0.5, same: true }), 3),
                            (when(Cond::InWater), 5),
                            (when(Cond::OnGround), 5),
                        ])
                        .without(WalkTarget),
                    ),
                ],
            );
            br.add_when(
                Activity::Fight,
                needs(&[Target], &[], &[Target]),
                vec![
                    (0, own(Own::StopAttacking { tires: true })),
                    (0, own(Own::WalkToTarget(0.6))),
                    (0, own(Own::Melee(20))),
                    (0, own(Own::EraseIfBreeding(Target))),
                ],
            );
            br.add_when(
                Activity::PlayDead,
                needs(&[PlayDeadTicks], &[], &[PlayDeadTicks]),
                vec![(0, own(Own::PlayDead).lasts(200, 200)), (1, own(Own::EraseIfBreeding(PlayDeadTicks)))],
            );
        }
        "frog" => {
            br.add(
                Activity::Core,
                0,
                vec![(0, panic(2.0)), (0, look()), (0, move_sink()), (0, count(TemptationCooldown)), (0, count(LongJumpCooldown))],
            );
            let croak = || own(Own::Croak(0)).lasts(100, 100);
            br.add_when(
                Activity::Idle,
                needs(&[], &[LongJumpMid, InWater], &[]),
                vec![
                    (0, glance()),
                    (0, breed(1.0, 2)),
                    (1, tempted(1.25, 2.5, 2.5)),
                    (2, own(Own::StartAttack)),
                    (3, own(Own::FindLand { range: 6, speed: 1.0, next: 0 })),
                    (4, run_one(vec![(stroll(1.0), 1), (to_look(1.0), 1), (croak(), 3), (when(Cond::OnGround), 2)]).without(WalkTarget)),
                ],
            );
            br.add_when(
                Activity::Swim,
                needs(&[InWater], &[LongJumpMid], &[]),
                vec![
                    (0, glance()),
                    (1, tempted(1.25, 2.5, 2.5)),
                    (2, own(Own::StartAttack)),
                    (3, own(Own::FindLand { range: 8, speed: 1.5, next: 0 })),
                    (
                        5,
                        try_all(vec![(own(Own::SwimStroll(0.75)), 1), (stroll(1.0), 1), (to_look(1.0), 1), (when(Cond::InWater), 5)]).without(WalkTarget),
                    ),
                ],
            );
            br.add_when(
                Activity::LaySpawn,
                needs(&[Pregnant], &[LongJumpMid], &[]),
                vec![
                    (0, glance()),
                    (1, own(Own::StartAttack)),
                    (2, own(Own::LandNearWater { range: 8, speed: 1.0, next: 0 })),
                    (3, own(Own::LaySpawn)),
                    (4, run_one(vec![(stroll(1.0), 2), (to_look(1.0), 1), (croak(), 2), (when(Cond::OnGround), 1)])),
                ],
            );
            br.add_when(
                Activity::LongJump,
                needs(&[], &[TemptingPlayer, Breed, LongJumpCooldown, InWater], &[]),
                vec![(0, own(Own::MidJump).lasts(100, 100)), (1, jump(2, 4, true))],
            );
            br.add_when(
                Activity::Tongue,
                needs(&[Target], &[], &[Target]),
                vec![(0, own(Own::StopAttacking { tires: true })), (0, own(Own::Tongue { step: 0, time: 0, path: 0 }).lasts(100, 100))],
            );
        }
        "tadpole" => {
            br.add(Activity::Core, 0, vec![(0, panic(2.0)), (0, look()), (0, move_sink()), (0, count(TemptationCooldown))]);
            br.add(
                Activity::Idle,
                0,
                vec![
                    (0, glance()),
                    (1, tempted(1.25, 2.5, 2.5)),
                    (2, try_all(vec![(own(Own::SwimStroll(0.5)), 2), (to_look(0.5), 3), (when(Cond::InWater), 5)]).without(WalkTarget)),
                ],
            );
        }
        "allay" => {
            let core = vec![beh(B::Swim(0.8)), panic(2.5), look(), move_sink(), count(NoteblockCooldown), count(PickupCooldown)];
            br.add(Activity::Core, 0, core.into_iter().map(|b| (0, b)).collect());
            br.add(
                Activity::Idle,
                0,
                vec![
                    (0, own(Own::Fetch { speed: 1.75, far: 32.0 })),
                    (1, own(Own::Give).lasts(20, 20)),
                    (2, own(Own::StayClose)),
                    (3, own(Own::Glance { who: None, wait: 0 })),
                    (4, run_one(vec![(own(Own::FlyStroll(1.0)), 2), (to_look(1.0), 2), (nothing(30, 60), 1)])),
                ],
            );
        }
        "armadillo" => {
            let core = vec![
                beh(B::Swim(0.8)),
                panic(2.0),
                look(),
                move_sink(),
                count(TemptationCooldown),
                count(GazeCooldown),
                own(Own::RollOut),
            ];
            br.add(Activity::Core, 0, core.into_iter().map(|b| (0, b)).collect());
            br.add(
                Activity::Idle,
                0,
                vec![
                    (0, glance()),
                    (1, breed(1.0, 1)),
                    (2, run_one(vec![(tempted(1.25, 2.0, 1.0), 1), (own(Own::FollowAdult(1.25)), 1)])),
                    (3, own(Own::LookAbout { lo: 150, hi: 250, yaw: 30.0 })),
                    (4, run_one(vec![(stroll(1.0), 1), (to_look(1.0), 1), (nothing(30, 60), 1)]).without(WalkTarget)),
                ],
            );
            br.add_when(
                Activity::Panic,
                needs(&[Danger], &[Panicking], &[]),
                vec![(0, own(Own::BallUp { peek: 0, near: false }).lasts(6000, 6000))],
            );
        }
        "happy_ghast" => {
            let core = vec![beh(B::Swim(0.8)), panic(2.0), look(), move_sink(), count(TemptationCooldown)];
            br.add(Activity::Core, 0, core.into_iter().map(|b| (0, b)).collect());
            br.add(
                Activity::Idle,
                0,
                vec![
                    (1, tempted(1.25, 3.0, 3.0)),
                    (2, own(Own::Trail(Player, 1.1))),
                    (3, own(Own::Trail(Adult, 1.1))),
                    (4, run_one(vec![(own(Own::FlyStroll(1.0)), 1), (to_look(1.0), 1)])),
                ],
            );
            br.add_when(Activity::Panic, needs(&[Panicking], &[], &[]), vec![]);
        }
        "camel" => {
            let core = vec![beh(B::Swim(0.8)), panic(4.0), look(), move_sink(), count(TemptationCooldown), count(GazeCooldown)];
            br.add(Activity::Core, 0, core.into_iter().map(|b| (0, b)).collect());
            br.add(
                Activity::Idle,
                0,
                vec![
                    (0, glance()),
                    (1, breed(1.0, 2)),
                    (2, run_one(vec![(tempted(2.5, 3.5, 2.5), 1), (own(Own::FollowAdult(2.5)), 1)])),
                    (3, own(Own::LookAbout { lo: 150, hi: 250, yaw: 30.0 })),
                    (4, run_one(vec![(stroll(2.0), 1), (to_look(2.0), 1), (own(Own::Sit).lasts(60, 60), 1), (nothing(30, 60), 1)]).without(WalkTarget)),
                ],
            );
        }
        _ => {
            br.add(
                Activity::Core,
                0,
                vec![(0, beh(B::Swim(0.8))), (0, panic(2.0)), (0, move_sink().lasts(500, 700)), (0, count(TemptationCooldown))],
            );
            br.add_when(
                Activity::Sniff,
                needs(&[SniffTarget, WalkTarget], &[Panicking], &[]),
                vec![(0, own(Own::Search).lasts(600, 600))],
            );
            br.add_when(
                Activity::Dig,
                needs(&[SnifferDigging], &[Panicking, WalkTarget], &[]),
                vec![(0, own(Own::DigUp { until: 0 }).lasts(160, 180)), (0, own(Own::Rise { until: 0 }).lasts(40, 40))],
            );
            br.add_when(
                Activity::Idle,
                needs(&[], &[SnifferDigging], &[]),
                vec![
                    (0, breed(1.0, 2)),
                    (1, tempted(1.25, 3.5, 2.5)),
                    (2, look()),
                    (3, own(Own::Happy).lasts(40, 100)),
                    (
                        4,
                        run_one(vec![
                            (to_look(1.0), 2),
                            (own(Own::Scent).lasts(40, 80), 1),
                            (own(Own::SniffAbout { until: 0 }).lasts(40, 80), 1),
                            (beh(B::LookAt(Kind::Player, 6.0)), 1),
                            (stroll(1.0), 1),
                            (nothing(5, 20), 2),
                        ]),
                    ),
                ],
            );
        }
    }
}

/// Memories a behavior needs, and those there must not be.
pub fn wants(b: &Own) -> (&'static [Mem], &'static [Mem]) {
    use Mem::*;
    match b {
        Own::Glance { .. } => (&[Visible], &[LookTarget]),
        Own::ToLook { .. } => (&[LookTarget], &[WalkTarget]),
        Own::SwimStroll(_) | Own::DryStroll(_) | Own::FlyStroll(_) => (&[], &[WalkTarget]),
        Own::Breed { .. } => (&[Visible], &[Breed, Panicking]),
        Own::Tempted { .. } => (&[TemptingPlayer], &[TemptationCooldown, IsTempted, Breed, Panicking]),
        Own::FollowAdult(_) => (&[Adult], &[WalkTarget]),
        Own::Trail(Player, _) => (&[Player], &[WalkTarget]),
        Own::Trail(..) => (&[Adult], &[WalkTarget]),
        Own::MidJump => (&[LongJumpMid], &[]),
        Own::LongJump { .. } => (&[], &[LongJumpCooldown, LongJumpMid]),
        Own::PrepareRam { .. } => (&[Visible], &[RamCooldown, RamTarget]),
        Own::Ram { .. } => (&[RamTarget], &[RamCooldown]),
        Own::StartAttack => (&[Attackable], &[Target]),
        Own::PlayDead => (&[PlayDeadTicks, HurtByEntity], &[]),
        Own::ValidatePlayDead => (&[PlayDeadTicks], &[]),
        Own::FindWater { .. } | Own::FindLand { .. } | Own::LandNearWater { .. } => (&[], &[Target, WalkTarget]),
        Own::LaySpawn => (&[WalkTarget, Pregnant], &[Target]),
        Own::Croak(_) => (&[], &[WalkTarget]),
        Own::Tongue { .. } => (&[Target], &[WalkTarget, Panicking]),
        Own::LookAbout { .. } => (&[], &[LookTarget, GazeCooldown]),
        Own::RollOut => (&[], &[Danger]),
        Own::Fetch { .. } => (&[Item], &[PickupCooldown]),
        Own::DigUp { .. } => (&[SnifferDigging], &[Panicking, WalkTarget, SniffCooldown]),
        Own::Rise { .. } => (&[SnifferDigging, SniffCooldown], &[Panicking, WalkTarget]),
        Own::Happy => (&[SnifferHappy], &[]),
        Own::Scent => (&[], &[Panicking, SnifferDigging, SniffTarget, SnifferHappy, Breed]),
        Own::Search => (&[WalkTarget, SniffTarget], &[Panicking]),
        Own::SniffAbout { .. } => (&[], &[WalkTarget, SniffTarget, SniffCooldown]),
        _ => (&[], &[]),
    }
}

/// `updateActivity` and what else happens in `customServerAiStep`.
pub fn after(c: &mut Cx) {
    use Activity::*;
    match c.name() {
        "goat" => c.brm().first_valid(&[Ram, LongJump, Idle]),
        "happy_ghast" => c.brm().first_valid(&[Panic, Idle]),
        "axolotl" => {
            let was = c.br().active;
            if was != PlayDead {
                c.brm().first_valid(&[PlayDead, Fight, Idle]);
                if was == Fight && c.br().active != Fight {
                    c.brm().set_for(Mem::HuntingCooldown, Val::Yes, 2400);
                }
            }
            let dead = c.br().time(Mem::PlayDeadTicks).is_some_and(|t| t > 0);
            st(c).dead = dead;
        }
        "frog" => c.brm().first_valid(&[Tongue, LaySpawn, LongJump, Swim, Idle]),
        "armadillo" => {
            c.brm().first_valid(&[Panic, Idle]);
            shed(c);
        }
        "sniffer" => c.brm().first_valid(&[Dig, Sniff, Idle]),
        _ => c.brm().first_valid(&[Idle]),
    }
}

/// An armadillo loses a scute now and then.
fn shed(c: &mut Cx) {
    if c.m().is_baby {
        return;
    }
    let s = st(c);
    s.scute -= 1;
    if s.scute > 0 {
        return;
    }
    let p = c.pos();
    for i in gift(c, "gameplay/armadillo_shed") {
        c.rt.spawn_dropped_item_locked(c.g, c.dim, i, p[0], p[1], p[2]);
    }
    let pitch = (c.rng().f32() - c.rng().f32()) * 0.2 + 1.0;
    c.sound("entity.armadillo.scute_drop", 1.0, pitch);
    let id = c.id;
    c.g.entity_event(Event::EntityPlace, id, id);
    let n = c.rng().int(6000) + 6000;
    st(c).scute = n;
}

pub fn gift(c: &mut Cx, table: &str) -> Vec<ItemStack> {
    let who = crate::vanilla::drops::mob_who(c.m());
    let at = c.block();
    c.rt.roll_at(c.g, table, c.dim, at, who, ItemStack::EMPTY)
}

/// The part of `tick` that is neither brain nor body.
pub fn tick(c: &mut Cx, no_ai: bool) {
    match c.name() {
        "armadillo" => st(c).since += 1,
        "sniffer" => {
            let t = c.ai().tick_count as i32;
            let s = *st(c);
            if s.state == DIGGING {
                let head = head_block(c);
                if t % 10 == 0 {
                    let id = c.id;
                    c.g.block_event(c.dim, Event::EntityAction, head, id);
                }
                if s.drop_at == t {
                    for i in gift(c, "gameplay/sniffer_digging") {
                        c.rt.spawn_dropped_item_locked(c.g, c.dim, i, head.x as f64, head.y as f64, head.z as f64);
                    }
                    c.sound("entity.sniffer.drop_seed", 1.0, 1.0);
                }
            }
        }
        "camel" => {
            if sits(c.m()) && c.ai().in_water {
                stand_at_once(c);
            }
        }
        "allay" => {
            if c.ai().tick_count % 10 == 0 {
                let max = super::living::max_health(c.m());
                let m = c.mm();
                m.health = (m.health + 1.0).min(max);
            }
            let s = *st(c);
            if s.dancing && (panicking(c.m()) || c.ai().tick_count % 20 == 0 && !dances_on(c, s.jukebox)) {
                let s = st(c);
                (s.dancing, s.jukebox) = (false, None);
            }
        }
        "axolotl" if !no_ai => {}
        _ => {}
    }
}

fn dances_on(c: &Cx, at: Option<BlockPos>) -> bool {
    at.is_some_and(|p| c.near(p, 10.0) && atomic_data::block_def_for_state(c.state(p)).name == "jukebox")
}

// ---------------------------------------------------------------------------------------------
// Senses
// ---------------------------------------------------------------------------------------------

/// `Sensor.isEntityAttackable`
fn may_attack(c: &mut Cx, e: &Ent) -> bool {
    let r = c.follow_range();
    c.test(super::goals::COMBAT.range(r), e)
}

pub fn sense_attackable(c: &mut Cx) {
    let hunts = !c.br().has(Mem::HuntingCooldown);
    let frog = c.name() == "frog";
    let lost = c.br().crowd(Mem::Unreachable).to_vec();
    let l = c.br().crowd(Mem::Living).to_vec();
    let mut found = None;
    for id in l {
        let Some(e) = c.ent(id) else { continue };
        let is = |t: &str| !e.player && atomic_data::entity_tag_id_by_name(t).is_some_and(|t| atomic_data::entity_has_tag(t, e.kind));
        let d = c.dist2_to(&e);
        let ok = if frog {
            hunts && d < 100.0 && edible(c, &e) && !lost.contains(&id)
        } else {
            d <= 64.0 && e.in_water && (is("axolotl_always_hostiles") || hunts && is("axolotl_hunt_targets"))
        };
        if ok && c.visible(&e) && may_attack(c, &e) {
            found = Some(id);
            break;
        }
    }
    c.brm().put(Mem::Attackable, found.map(Val::Who));
}

/// `Frog.canEat`
fn edible(c: &Cx, e: &Ent) -> bool {
    let tag = atomic_data::entity_tag_id_by_name("frog_food").is_some_and(|t| !e.player && atomic_data::entity_has_tag(t, e.kind));
    let big = super::index_of(c.g, e.id).is_some_and(|i| matches!(c.g.mobs[i].extra, crate::mob_ai::MobExtra::Slime { size } if size != 1));
    tag && !big
}

pub fn sense_adult(c: &mut Cx) {
    let kind = c.m().entity_type_id;
    let any = c.name() == "happy_ghast";
    let friend = |e: &Ent| atomic_data::entity_def(e.kind).is_some_and(|d| atomic_world::vdata::tag("entity_type", "followable_friendly_mobs").contains(&d.name));
    let e = c.closest(|_, e| !e.player && !e.baby && if any { friend(e) } else { e.kind == kind });
    c.brm().put(Mem::Adult, e.map(|e| Val::Who(e.id)));
}

pub fn sense_tempting(c: &mut Cx) {
    let food = match c.name() {
        "tadpole" => "frog_food",
        "goat" => "goat_food",
        "axolotl" => "axolotl_food",
        "frog" => "frog_food",
        "armadillo" => "armadillo_food",
        "camel" => "camel_food",
        "sniffer" => "sniffer_food",
        "hoglin" => "hoglin_food",
        "happy_ghast" => "happy_ghast_food",
        _ => return,
    };
    let r = c.attr(attr::TEMPT_RANGE);
    let p = c.pos();
    let id = c.id;
    let all: Vec<Ent> = c.players().filter(|e| c.holds(e, super::goals::Tempt::Tag(food)) && c.g.vehicle_of(e.id) != Some(id)).collect();
    let near = c.nearest_of(all, super::goals::PEACEFUL.range(r).blind(), p, super::goals::Pred::Any);
    c.brm().put(Mem::TemptingPlayer, near.map(|e| Val::Who(e.id)));
}

/// `MobSensor` of armadillos
pub fn sense_danger(c: &mut Cx) {
    if !can_stay_rolled(c) {
        c.brm().erase(Mem::Danger);
        return;
    }
    let b = c.bb();
    let near = Aabb { min: [b.min[0] - 7.0, b.min[1] - 2.0, b.min[2] - 7.0], max: [b.max[0] + 7.0, b.max[1] + 2.0, b.max[2] + 7.0] };
    let by = c.m().last_hurt_by.map(|h| h.0);
    let undead = atomic_data::entity_tag_id_by_name("undead");
    let scary = c.br().crowd(Mem::Living).iter().filter_map(|i| c.ent(*i)).any(|e| {
        near.intersects(&e.bb())
            && (undead.is_some_and(|t| !e.player && atomic_data::entity_has_tag(t, e.kind))
                || by == Some(e.id)
                || !e.spectator() && c.g.players.get(&e.id).is_some_and(|p| p.vitals.is_sprinting || p.riding_vehicle.is_some()))
    });
    if scary {
        c.brm().set_for(Mem::Danger, Val::Yes, 80);
    }
}

// ---------------------------------------------------------------------------------------------
// Hearing (allays)
// ---------------------------------------------------------------------------------------------

/// `Allay.onReceiveVibration`, at once: only note blocks matter, and they are not far.
pub fn hear_note(g: &mut crate::tenant::TenantInner, dim: atomic_world::Dimension, at: BlockPos) {
    for i in 0..g.mobs.len() {
        let m = &g.mobs[i];
        if m.dimension != dim || m.def().name != "allay" || m.no_ai() || dist2(block_of([m.x, m.y, m.z]), at) > 256 {
            continue;
        }
        let Some(b) = super::brain::brain_mut(&mut g.mobs[i]) else { continue };
        match b.at(Mem::LikedNoteblock) {
            None => {
                b.set(Mem::LikedNoteblock, Val::At(dim, at));
                b.set(Mem::NoteblockCooldown, Val::Time(600));
            }
            Some((d, p)) if d == dim && p == at => b.set(Mem::NoteblockCooldown, Val::Time(600)),
            _ => {}
        }
    }
}

/// `Allay.JukeboxListener`
pub fn hear_music(g: &mut crate::tenant::TenantInner, dim: atomic_world::Dimension, at: BlockPos, plays: bool) {
    for m in g.mobs.iter_mut().filter(|m| m.dimension == dim && m.def().name == "allay") {
        if dist2(block_of([m.x, m.y, m.z]), at) > 100 {
            continue;
        }
        let calm = !panicking(m) && !m.no_ai();
        let Some(Special::Beast(s)) = m.ai.as_deref_mut().map(|a| &mut a.special) else { continue };
        if plays {
            if !s.dancing && calm {
                (s.dancing, s.jukebox) = (true, Some(at));
            }
        } else if s.jukebox.is_none_or(|j| j == at) {
            (s.dancing, s.jukebox) = (false, None);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Picking up (allays)
// ---------------------------------------------------------------------------------------------

fn same_kind(a: &ItemStack, b: &ItemStack) -> bool {
    let potion = |s: &ItemStack| s.component("potion_contents");
    a.item_id == b.item_id && potion(a) == potion(b)
}

/// `Allay.wantsToPickUp`
pub fn wants_item(m: &WorldMob, s: &ItemStack) -> bool {
    let held = m.worn(0);
    if held.is_empty() || !same_kind(&held, s) {
        return false;
    }
    state(m).is_none_or(|b| b.bag.is_empty() || b.bag.can_stack_with(s) && b.bag.count < b.bag.max_stack_size())
}

/// `Allay.canPickUpLoot`
pub fn may_pick_up(m: &WorldMob) -> bool {
    !m.worn(0).is_empty() && !super::brain::brain(m).is_some_and(|b| b.has(Mem::PickupCooldown))
}

/// Puts what fits into the bag; what is left comes back.
pub fn take_in(m: &mut WorldMob, s: ItemStack) -> ItemStack {
    let Some(Special::Beast(b)) = m.ai.as_deref_mut().map(|a| &mut a.special) else { return s };
    if b.bag.is_empty() {
        b.bag = s;
        return ItemStack::EMPTY;
    }
    let n = s.count.min(b.bag.max_stack_size().saturating_sub(b.bag.count));
    b.bag.count += n;
    if n == s.count { ItemStack::EMPTY } else { ItemStack { count: s.count - n, ..s } }
}

/// Empties the bag.
pub fn empty_bag(m: &mut WorldMob) -> ItemStack {
    match m.ai.as_deref_mut().map(|a| &mut a.special) {
        Some(Special::Beast(b)) => std::mem::replace(&mut b.bag, ItemStack::EMPTY),
        _ => ItemStack::EMPTY,
    }
}

// ---------------------------------------------------------------------------------------------
// Armadillos
// ---------------------------------------------------------------------------------------------

const ROLLING: u8 = 1;
const SCARED: u8 = 2;
const UNROLLING: u8 = 3;

pub fn scared(m: &WorldMob) -> bool {
    m.def().name == "armadillo" && state(m).is_some_and(|s| s.state != 0)
}

/// `Armadillo.canStayRolledUp`
fn can_stay_rolled(c: &Cx) -> bool {
    let m = c.m();
    !panicking(m) && !c.ai().in_water && !c.ai().in_lava && c.g.holder_of(c.id).is_none() && m.vehicle.is_none() && m.rider.is_none()
}

fn switch(c: &mut Cx, to: u8) {
    let s = st(c);
    (s.state, s.since) = (to, 0);
}

fn roll_up(c: &mut Cx) {
    if scared(c.m()) {
        return;
    }
    c.aim().nav.stop();
    let a = c.aim();
    (a.xxa, a.yya, a.zza, a.speed) = (0.0, 0.0, 0.0, 0.0);
    let m = c.mm();
    (m.vx, m.vy, m.vz, m.love_ticks) = (0.0, 0.0, 0.0, 0);
    let id = c.id;
    c.g.entity_event(Event::EntityAction, id, id);
    c.say("entity.armadillo.roll");
    switch(c, ROLLING);
}

fn roll_out(c: &mut Cx) {
    if !scared(c.m()) {
        return;
    }
    let id = c.id;
    c.g.entity_event(Event::EntityAction, id, id);
    c.say("entity.armadillo.unroll_finish");
    switch(c, 0);
}

/// `actuallyHurt` of the ones that react to it at once.
pub fn hurt(c: &mut Cx, by_living: bool, environmental: bool) {
    match c.name() {
        "armadillo" if !c.m().no_ai() && c.m().health > 0.0 => {
            if by_living {
                c.brm().set_for(Mem::Danger, Val::Yes, 80);
                if can_stay_rolled(c) {
                    roll_up(c);
                }
            } else if environmental {
                roll_out(c);
            }
        }
        "camel" => stand_at_once(c),
        _ => {}
    }
}

/// `Axolotl.hurtServer`: it may play dead.
pub fn may_play_dead(m: &mut WorldMob, amount: f32, blamed: bool, r: &mut super::Rng) {
    let max = super::living::max_health(m);
    let wet = m.ai.as_ref().is_some_and(|a| a.in_water);
    let dead = state(m).is_some_and(|s| s.dead);
    let hurt = m.health;
    let willing = !m.no_ai() && r.int(3) == 0 && ((r.int(3) as f32) < amount || hurt / max < 0.5);
    if willing && amount < hurt && wet && blamed && !dead {
        if let Some(b) = super::brain::brain_mut(m) {
            b.set(Mem::PlayDeadTicks, Val::Time(200));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Camels
// ---------------------------------------------------------------------------------------------

pub fn pose_tick(m: &WorldMob) -> i64 {
    note(m, "LastPoseTick") as i64
}

fn set_pose_tick(m: &mut WorldMob, t: i64) {
    m.keep_mut().nbt.get_or_insert_with(Default::default).put("LastPoseTick", Tag::Long(t));
}

/// `isCamelSitting`
pub fn sits(m: &WorldMob) -> bool {
    m.def().name == "camel" && pose_tick(m) < 0
}

fn pose_time(c: &Cx) -> i64 {
    c.now as i64 - pose_tick(c.m()).abs()
}

/// `Camel.refuseToMove`
pub fn refuses(c: &Cx) -> bool {
    c.name() == "camel" && (sits(c.m()) || pose_time(c) < 52)
}

/// `Camel.getBodyAnchorAnimationYOffset`, as far as it depends on what the camel does.
pub fn saddle_lift(m: &WorldMob, now: i64, first: bool, scale: f64) -> f64 {
    if m.def().name != "camel" {
        return 0.0;
    }
    let (t, sits) = (now - pose_tick(m).abs(), sits(m));
    let f = scale as f32 * 1.43;
    let f1 = f - scale as f32 * 0.2;
    let f2 = f - f1;
    let whole = if sits { 40 } else { 52 };
    if t >= whole {
        return if sits { f2 as f64 } else { 0.0 };
    }
    let (turn, part) = match (sits, first) {
        (true, true) => (28.0, 0.5),
        (true, false) => (28.0, 0.1),
        (false, true) => (24.0, 0.6),
        (false, false) => (32.0, 0.35f32),
    };
    let t = (t as f32).clamp(0.0, whole as f32);
    let early = t < turn;
    let k = if early { t / turn } else { (t - turn) / (whole as f32 - turn) };
    let mid = f - part * f1;
    let (a, b) = match (sits, early) {
        (true, true) => (f, mid),
        (true, false) => (mid, f2),
        (false, true) => (f2 - f, f2 - mid),
        (false, false) => (f2 - mid, 0.0),
    };
    (a + k * (b - a)) as f64
}

/// `Camel.handleStartJump`, and what dashing brings with it
pub fn dash(c: &mut Cx) {
    let id = c.id;
    c.say("entity.camel.dash");
    c.g.entity_event(Event::EntityAction, id, id);
    let n = c.mm().keep_mut().nbt.get_or_insert_with(Default::default);
    n.put("Dashing", Tag::Byte(1));
    if n.get("DashCooldown").and_then(Tag::as_f64).unwrap_or(0.0) == 0.0 {
        n.put("DashCooldown", Tag::Int(55));
    }
}

/// `Camel.tick`
pub fn camel_dashes(c: &mut Cx) {
    let left = note(c.m(), "DashCooldown") as i32;
    if note(c.m(), "Dashing") != 0.0 && left < 50 && (c.ai().on_ground || c.ai().in_water || c.ai().in_lava || c.m().vehicle.is_some()) {
        if let Some(n) = c.mm().keep_mut().nbt.as_mut() {
            n.remove("Dashing");
        }
    }
    if left > 0 {
        if let Some(n) = c.mm().keep_mut().nbt.as_mut() {
            if left > 1 {
                n.put("DashCooldown", Tag::Int(left - 1));
            } else {
                n.remove("DashCooldown");
            }
        }
        if left == 1 {
            let p = c.block();
            let (dim, comp) = (c.dim, c.rt.compression());
            c.g.play_sound(dim, (p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5), "entity.camel.dash_ready", 6, 1.0, 1.0, None, comp);
        }
    }
}

fn stand_at_once(c: &mut Cx) {
    let (id, now) = (c.id, c.now as i64);
    c.g.entity_event(Event::EntityAction, id, id);
    set_pose_tick(c.mm(), (now - 52 - 1).max(0));
}

/// It gets up to go where it wants to.
pub fn gets_up(c: &mut Cx) {
    if sits(c.m()) && pose_time(c) >= 40 && c.g.holder_of(c.id).is_none() && fits(c, 2.375) {
        stand_up(c);
    }
}

fn stand_up(c: &mut Cx) {
    let (id, now) = (c.id, c.now as i64);
    c.say("entity.camel.stand");
    c.g.entity_event(Event::EntityAction, id, id);
    set_pose_tick(c.mm(), now);
}

fn sit_down(c: &mut Cx) {
    let (id, now) = (c.id, c.now as i64);
    c.say("entity.camel.sit");
    c.g.entity_event(Event::EntityAction, id, id);
    set_pose_tick(c.mm(), -now);
}

/// `wouldNotSuffocateAtTargetPose`
fn fits(c: &Cx, h: f64) -> bool {
    let (w, own, _) = c.dims();
    let k = if c.m().is_baby { 0.45 } else { 1.0 };
    let p = c.pos();
    let b = Aabb::of_entity(p[0], p[1], p[2], w, (h * k).max(own)).deflate(1.0e-7);
    block_collisions(c.w(), &b).is_empty()
}

// ---------------------------------------------------------------------------------------------
// Sniffers
// ---------------------------------------------------------------------------------------------

const HAPPY: u8 = 1;
const SCENTING: u8 = 2;
const SNIFFING: u8 = 3;
const SEARCHING: u8 = 4;
const DIGGING: u8 = 5;
const RISING: u8 = 6;

fn becomes(c: &mut Cx, s: u8) {
    match s {
        HAPPY => c.sound("entity.sniffer.happy", 1.0, 1.0),
        SCENTING => {
            let p = if c.m().is_baby { 1.3 } else { 1.0 };
            c.sound("entity.sniffer.scenting", 1.0, p);
        }
        SNIFFING => c.sound("entity.sniffer.sniffing", 1.0, 1.0),
        DIGGING => {
            let t = c.ai().tick_count as i32 + 120;
            st(c).drop_at = t;
            c.event(63);
        }
        RISING => c.sound("entity.sniffer.digging_stop", 1.0, 1.0),
        _ => {}
    }
    switch(c, s);
}

/// `SnifferAi.resetSniffing`
fn give_up(c: &mut Cx) {
    let b = c.brm();
    b.erase(Mem::SnifferDigging);
    b.erase(Mem::SniffTarget);
    becomes(c, 0);
}

/// `Sniffer.canSniff`
fn can_sniff(c: &Cx) -> bool {
    !c.br().has(Mem::IsTempted)
        && !panicking(c.m())
        && !c.ai().in_water
        && !in_love(c.m())
        && c.ai().on_ground
        && c.m().vehicle.is_none()
        && c.g.holder_of(c.id).is_none()
}

fn head_block(c: &Cx) -> BlockPos {
    let p = c.pos();
    let y = c.m().yaw * RAD;
    block_of([p[0] - sin(y) as f64 * 2.25, p[1] + 0.2f32 as f64, p[2] + cos(y) as f64 * 2.25])
}

fn can_dig_here(c: &mut Cx) -> bool {
    let ok = !panicking(c.m()) && !c.br().has(Mem::IsTempted) && !c.m().is_baby && !c.ai().in_water && c.ai().on_ground && c.m().vehicle.is_none();
    ok && {
        let h = head_block(c);
        can_dig(c, BlockPos::new(h.x, h.y - 1, h.z))
    }
}

fn can_dig(c: &mut Cx, p: BlockPos) -> bool {
    tagged(c.state(p), "sniffer_diggable_block") && !c.br().places(Mem::Explored).contains(&p) && c.path_to_block(p, 1).is_some_and(|p| p.reached)
}

fn dig_position(c: &mut Cx) -> Option<BlockPos> {
    for i in 0..5 {
        let Some(p) = c.land_pos(10 + 2 * i, 3) else { continue };
        let q = block_of(p);
        let q = BlockPos::new(q.x, q.y - 1, q.z);
        if c.g.in_border(c.dim, q) && can_dig(c, q) {
            return Some(q);
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Jumping far
// ---------------------------------------------------------------------------------------------

fn between_jumps(c: &mut Cx) -> i64 {
    if c.name() == "frog" { between(c, 100, 140) as i64 } else { between(c, 600, 1200) as i64 }
}

fn between_rams(c: &mut Cx) -> i64 {
    if screams(c.m()) { between(c, 100, 300) as i64 } else { between(c, 600, 6000) as i64 }
}

/// `initMemories`
pub fn born(m: &mut WorldMob, r: &mut super::Rng) {
    let name = m.def().name;
    let mut between = |lo: i32, hi: i32| Val::Time((lo + r.int(hi - lo + 1)) as i64);
    let (jump, ram) = match name {
        "goat" => (between(600, 1200), Some(between(600, 6000))),
        "frog" => (between(100, 140), None),
        _ => return,
    };
    if let Some(b) = super::brain::brain_mut(m) {
        b.set(Mem::LongJumpCooldown, jump);
        if let Some(r) = ram {
            b.set(Mem::RamCooldown, r);
        }
    }
}

/// How hard goats and hoglins hit at their age.
pub fn damage_of_age(m: &mut WorldMob) {
    let (young, old) = match m.def().name {
        "goat" => (1.0, 2.0),
        "hoglin" => (0.5, 6.0),
        "zoglin" if m.is_baby => (0.5, 6.0),
        _ => return,
    };
    let v = if m.is_baby { young } else { old };
    crate::vanilla::attributes::get_mut(&mut m.ext_mut().attributes, attr::ATTACK_DAMAGE).base = Some(v);
}

/// `ageBoundaryReached`
pub fn came_of_age(m: &mut WorldMob) {
    damage_of_age(m);
    if m.def().name != "goat" {
        return;
    }
    let baby = m.is_baby;
    let n = m.keep_mut().nbt.get_or_insert_with(Default::default);
    for k in ["HasLeftHorn", "HasRightHorn"] {
        n.put(k, Tag::Byte(!baby as i8));
    }
}

/// `getBreedOffspring` of these animals
pub fn takes_after(baby: &mut WorldMob, a: &WorldMob, b: &WorldMob) {
    let mut r = super::Rng(baby.uuid.as_u128() as u64);
    match baby.def().name {
        "goat" => {
            born(baby, &mut r);
            if screams(if r.bool() { a } else { b }) || r.f64() < 0.02 {
                baby.keep_mut().nbt.get_or_insert_with(Default::default).put("IsScreamingGoat", Tag::Byte(1));
            }
            came_of_age(baby);
        }
        "axolotl" => {
            baby.variant = if r.int(1200) == 0 { 4 } else if r.bool() { a.variant } else { b.variant };
            baby.ext_mut().persistence_required = true;
        }
        _ => {}
    }
}

/// `LongJumpToRandomPos.defaultAcceptableLandingSpot`, and what frogs think of it.
fn lands_on(c: &mut Cx, p: BlockPos, frog: bool) -> bool {
    let below = rel(p, Dir::Down);
    if frog {
        let wet = |c: &Cx, p: BlockPos| state_bits::fluid_kind(c.state(p)) != 0;
        if wet(c, p) || wet(c, below) || wet(c, rel(p, Dir::Up)) {
            return false;
        }
        if tagged(c.state(p), "frog_prefer_jump_to") || tagged(c.state(below), "frog_prefer_jump_to") {
            return true;
        }
        if c.path_type(p) == PathType::Trapdoor || blocks::is_air(c.state(p)) && c.path_type(below) == PathType::Trapdoor {
            return true;
        }
    }
    let t = c.path_type(p);
    state_bits::solid_render(c.state(below)) && c.ai().malus[t as usize] == 0.0
}

/// `LongJumpUtil.calculateJumpVectorForAngle`
pub fn jump_at(c: &Cx, to: [f64; 3], most: f32, angle: i32, freely: bool) -> Option<[f64; 3]> {
    let p = c.pos();
    let flat = [to[0] - p[0], to[2] - p[2]];
    let len = (flat[0] * flat[0] + flat[1] * flat[1]).sqrt();
    let n = if len < 1.0e-5 { [0.0; 2] } else { [flat[0] / len * 0.5, flat[1] / len * 0.5] };
    let d = [to[0] - n[0] - p[0], to[1] - p[1], to[2] - n[1] - p[2]];
    let f = (angle as f32 * std::f32::consts::PI / 180.0) as f64;
    let way = d[2].atan2(d[0]);
    let far2 = d[0] * d[0] + d[2] * d[2];
    let far = far2.sqrt();
    let g = c.attr(attr::GRAVITY);
    let (s, co) = (f.sin(), f.cos());
    let v2 = far2 * g / (far * (2.0f32 as f64 * f).sin() - 2.0 * d[1] * co * co);
    if !(v2 >= 0.0) || v2.sqrt() > most as f64 {
        return None;
    }
    let v = v2.sqrt();
    let (out, up) = (v * co, v * s);
    // Whether nothing may be in the way
    let steps = if freely { (far / out).ceil() as i32 * 2 } else { 0 };
    let (w, h, _) = c.dims();
    let mut along = 0.0;
    let mut last: Option<[f64; 3]> = None;
    for _ in 0..steps - 1 {
        along += far / steps as f64;
        let y = s / co * along - along * along * g / (2.0 * v2 * co * co);
        let q = [p[0] + along * way.cos(), p[1] + y, p[2] + along * way.sin()];
        if last.is_some_and(|l| !clear(c, l, q, w, h)) {
            return None;
        }
        last = Some(q);
    }
    Some([out * way.cos(), up, out * way.sin()].map(|v| v * 0.95f32 as f64))
}

fn clear(c: &Cx, from: [f64; 3], to: [f64; 3], w: f64, h: f64) -> bool {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let size = w.min(h);
    let n = (len / size).ceil() as i32;
    let mut at = from;
    for i in 0..n {
        at = if i == n - 1 { to } else { [0, 1, 2].map(|k| at[k] + d[k] / len * size * 0.9f32 as f64) };
        if !block_collisions(c.w(), &Aabb::of_entity(at[0], at[1], at[2], w, h)).is_empty() {
            return false;
        }
    }
    true
}

type Spots = Vec<(BlockPos, i32)>;

fn draw(c: &mut Cx, l: &mut Spots) -> Option<(BlockPos, i32)> {
    let total: i32 = l.iter().map(|x| x.1).sum();
    if total <= 0 {
        return None;
    }
    let mut n = c.rng().int(total);
    let i = l.iter().position(|x| {
        n -= x.1;
        n < 0
    })?;
    Some(l.remove(i))
}

/// `getJumpCandidate`
fn candidate(c: &mut Cx, left: &mut Spots, rest: &mut Spots, picky: bool) -> Option<BlockPos> {
    if !picky {
        return draw(c, left).map(|x| x.0);
    }
    while let Some(x) = draw(c, left) {
        if tagged(c.state(rel(x.0, Dir::Down)), "frog_prefer_jump_to") {
            return Some(x.0);
        }
        rest.push(x);
    }
    (!rest.is_empty()).then(|| rest.remove(0).0)
}

// ---------------------------------------------------------------------------------------------
// Behaviors that are over as soon as they have run
// ---------------------------------------------------------------------------------------------

/// Speeds that are for the water, and what they come to on land.
pub fn swims_at(c: &Cx, speed: f32) -> f32 {
    if c.name() == "axolotl" && !c.ai().in_water { 0.15 } else { speed }
}

fn walk(c: &mut Cx, to: Option<[f64; 3]>, speed: f32) -> bool {
    c.walk_or_forget(to, speed, 0);
    true
}

/// `Wolf.aiStep` and `Wolf.tick`: out of the water it shakes itself dry.
pub(super) fn wolf_dries(c: &mut Cx) {
    let Special::Wolf { mut wet, mut shaking } = c.ai().special else { return };
    if wet && shaking.is_none() && c.ai().nav.done() && c.ai().on_ground {
        shaking = Some(0.0);
        c.event(8);
    }
    if c.ai().in_water || c.in_rain() {
        wet = true;
        if shaking.take().is_some() {
            c.event(56);
        }
    } else if let Some(t) = shaking {
        if t == 0.0 {
            let pitch = (c.rng().f32() - c.rng().f32()) * 0.2 + 1.0;
            c.sound("entity.wolf.shake", 0.4, pitch);
            let id = c.id;
            c.g.entity_event(Event::EntityAction, id, id);
        }
        shaking = Some(t + 0.05);
        if t >= 2.0 {
            (wet, shaking) = (false, None);
        }
    }
    c.aim().special = Special::Wolf { wet, shaking };
}

fn wet(c: &Cx, p: BlockPos) -> bool {
    state_bits::fluid_kind(c.state(p)) == 1
}

fn still_water(c: &Cx, p: BlockPos) -> bool {
    atomic_data::block_def_for_state(c.state(p)).name == "water"
}

/// `BlockPos.withinManhattan`, nearest first.
fn around(p: BlockPos, r: i32) -> Vec<BlockPos> {
    let mut l: Vec<(i32, BlockPos)> = Vec::with_capacity(((2 * r + 1) * (2 * r + 1) * (2 * r + 1)) as usize);
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                l.push((x.abs() + y.abs() + z.abs(), BlockPos::new(p.x + x, p.y + y, p.z + z)));
            }
        }
    }
    l.sort_by_key(|e| e.0);
    l.into_iter().map(|e| e.1).collect()
}

fn go(c: &mut Cx, p: BlockPos, speed: f32, close: i32) {
    let b = c.brm();
    b.look_to(Spot::Block(p));
    b.walk_to(Spot::Block(p), speed, close);
}

pub fn shot(c: &mut Cx, b: &mut Own) -> Option<bool> {
    let now = c.now as i64;
    Some(match b {
        Own::When(Cond::OnGround) => c.ai().on_ground,
        Own::When(Cond::InWater) => c.ai().in_water,
        Own::Countdown(m) => {
            let Some(n) = c.br().time(*m) else { return Some(false) };
            if n > 1 {
                c.brm().set(*m, Val::Time(n - 1));
            } else {
                c.brm().erase(*m);
            }
            true
        }
        Own::Glance { who, wait } => {
            let k = *who;
            let far = if c.name() == "creaking" { 64.0 } else { 36.0 };
            let Some(e) = c.closest(|c, e| k.is_none_or(|k| k.matches(c, e)) && c.dist2_to(e) <= far) else { return Some(false) };
            if *wait == 0 {
                *wait = between(c, 30, 60) - 1;
                return Some(false);
            }
            *wait -= 1;
            if *wait != 0 {
                return Some(false);
            }
            c.brm().look_to(Spot::Ent(e.id, true));
            true
        }
        Own::ToLook { speed, same } => {
            if refuses(c) {
                return Some(false);
            }
            let Some(s) = c.br().look() else { return Some(false) };
            if *same {
                let Some((_, p)) = c.spot(s) else { return Some(false) };
                if wet(c, p) != c.ai().in_water {
                    return Some(false);
                }
            }
            let v = swims_at(c, *speed);
            c.brm().walk_to(s, v, 3);
            true
        }
        Own::DryStroll(speed) => {
            if c.ai().in_water {
                return Some(false);
            }
            let to = c.land_pos(10, 7);
            walk(c, to, *speed)
        }
        Own::SwimStroll(speed) => {
            if !c.ai().in_water {
                return Some(false);
            }
            // getTargetSwimPos
            let mut at: Option<[f64; 3]> = None;
            for (r, v) in [(1, 1), (3, 3), (5, 5), (6, 5), (7, 7), (10, 7)] {
                let next = match at {
                    None => c.swim_pos(r, v),
                    Some(q) => {
                        let p = c.pos();
                        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-9);
                        Some([p[0] + d[0] / l * r as f64, p[1] + d[1] / l * v as f64, p[2] + d[2] / l * r as f64])
                    }
                };
                match next {
                    Some(q) if state_bits::fluid_kind(c.state(block_of(q))) != 0 => at = Some(q),
                    _ => break,
                }
            }
            walk(c, at, *speed)
        }
        Own::FlyStroll(speed) => {
            let y = c.m().yaw * RAD;
            let to = c.air_water_pos(10, 7, -2, -sin(y) as f64, cos(y) as f64, FRAC_PI_2);
            walk(c, to, *speed)
        }
        Own::FollowAdult(speed) => {
            let Some(e) = c.br().who(Mem::Adult).and_then(|i| c.ent(i)).filter(|_| c.m().is_baby && !refuses(c)) else { return Some(false) };
            let d = c.dist2_to(&e);
            if d >= 17.0 * 17.0 || d < 25.0 {
                return Some(false);
            }
            let v = swims_at(c, *speed);
            let b = c.brm();
            b.look_to(Spot::Ent(e.id, true));
            b.walk_to(Spot::Ent(e.id, false), v, 4);
            true
        }
        Own::Trail(whom, speed) => {
            let Some(e) = c.br().who(*whom).and_then(|i| c.ent(i)).filter(|_| c.m().is_baby) else { return Some(false) };
            let d = c.dist2_to(&e);
            if d >= 17.0 * 17.0 || d < 9.0 {
                return Some(false);
            }
            let b = c.brm();
            b.look_to(Spot::Ent(e.id, true));
            b.walk_to(Spot::Ent(e.id, true), *speed, 2);
            true
        }
        Own::StartAttack => {
            if c.br().has(Mem::Breed) {
                return Some(false);
            }
            let Some(id) = c.br().who(Mem::Attackable) else { return Some(false) };
            let b = c.brm();
            b.set(Mem::Target, Val::Who(id));
            b.erase(Mem::CantReachSince);
            true
        }
        Own::EraseIfBreeding(m) => {
            let yes = c.br().has(*m) && c.br().has(Mem::Breed);
            if yes {
                c.brm().erase(*m);
            }
            yes
        }
        Own::ValidatePlayDead => {
            let n = c.br().time(Mem::PlayDeadTicks).unwrap_or(0);
            let b = c.brm();
            if n <= 0 {
                b.erase(Mem::PlayDeadTicks);
                b.erase(Mem::HurtByEntity);
                b.enter(Activity::Idle);
            } else {
                b.set(Mem::PlayDeadTicks, Val::Time(n - 1));
            }
            true
        }
        Own::FindWater { range, speed, next } => {
            let me = c.block();
            if wet(c, me) {
                return Some(false);
            }
            if now < *next {
                *next = now + 22;
                return Some(true);
            }
            let mut second = None;
            let mut found = None;
            for q in around(me, *range) {
                if q.x == me.x && q.z == me.z || !still_water(c, q) {
                    continue;
                }
                if blocks::is_air(c.state(rel(q, Dir::Up))) {
                    found = Some(q);
                    break;
                }
                if second.is_none() && !c.near(q, 1.5) {
                    second = Some(q);
                }
            }
            if let Some(q) = found.or(second) {
                go(c, q, *speed, 0);
            }
            *next = now + 40;
            true
        }
        Own::FindLand { range, speed, next } => {
            let me = c.block();
            if !wet(c, me) {
                return Some(false);
            }
            if now < *next {
                *next = now + 60;
                return Some(true);
            }
            let found = around(me, *range).into_iter().find(|q| {
                let s = c.state(*q);
                !(q.x == me.x && q.z == me.z)
                    && state_bits::fluid_kind(s) == 0
                    && atomic_data::collision_boxes(s).is_empty()
                    && atomic_data::state_props::face_sturdy(c.state(rel(*q, Dir::Down)), 1)
            });
            if let Some(q) = found {
                go(c, q, *speed, 1);
            }
            *next = now + 60;
            true
        }
        Own::LandNearWater { range, speed, next } => {
            let me = c.block();
            if wet(c, me) {
                return Some(false);
            }
            if now < *next {
                *next = now + 40;
                return Some(true);
            }
            let empty = |c: &Cx, p: BlockPos| atomic_data::collision_boxes(c.state(p)).is_empty();
            let found = around(me, *range).into_iter().find(|q| {
                !(q.x == me.x && q.z == me.z)
                    && empty(c, *q)
                    && !empty(c, rel(*q, Dir::Down))
                    && [Dir::North, Dir::East, Dir::South, Dir::West].iter().any(|d| {
                        let n = rel(*q, *d);
                        blocks::is_air(c.state(n)) && still_water(c, rel(n, Dir::Down))
                    })
            });
            if let Some(q) = found {
                go(c, q, *speed, 0);
            }
            *next = now + 40;
            true
        }
        Own::LaySpawn => {
            if c.ai().in_water || !c.ai().on_ground {
                return Some(false);
            }
            let below = rel(c.block(), Dir::Down);
            for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
                let q = rel(below, d);
                let up = rel(q, Dir::Up);
                if still_water(c, q) && state_bits::fluid_source(c.state(q)) && blocks::is_air(c.state(up)) {
                    let Some(s) = atomic_data::default_state_by_name("frogspawn") else { break };
                    c.set_block(up, s, 3);
                    let id = c.id;
                    c.g.game_event(c.dim, Event::BlockPlace, center(up), id, s);
                    let p = c.pos();
                    c.g.play_sound(c.dim, p.into(), "entity.frog.lay_spawn", 4, 1.0, 1.0, None, c.rt.compression());
                    c.brm().erase(Mem::Pregnant);
                    break;
                }
            }
            true
        }
        Own::LookAbout { lo, hi, yaw } => {
            let turn = 2.0 * c.rng().f32() * *yaw - *yaw;
            let y = super::wrap_degrees(c.m().yaw + turn) * RAD;
            let p = c.pos();
            let at = [p[0] - sin(y) as f64, c.eye_y(), p[2] + cos(y) as f64];
            let n = between(c, *lo, *hi) as i64;
            let b = c.brm();
            b.look_to(Spot::Block(block_of(at)));
            b.set(Mem::GazeCooldown, Val::Time(n));
            true
        }
        Own::RollOut => {
            let was = scared(c.m());
            roll_out(c);
            was
        }
        Own::Fetch { speed, far } => {
            let Some(id) = c.br().who(Mem::Item) else { return Some(false) };
            let p = c.pos();
            let near = c.g.dropped_items.iter().find(|i| i.entity_id == id).is_some_and(|i| {
                (i.x - p[0]).powi(2) + (i.y - p[1]).powi(2) + (i.z - p[2]).powi(2) < *far * *far && c.g.in_border(c.dim, block_of([i.x, i.y, i.z]))
            });
            if !near || c.m().worn(0).is_empty() {
                return Some(false);
            }
            let v = *speed;
            let b = c.brm();
            b.look_to(Spot::Ent(id, true));
            b.walk_to(Spot::Ent(id, false), v, 0);
            true
        }
        Own::StayClose => {
            let Some(s) = deposit(c).filter(|_| !c.br().has(Mem::Item)) else { return Some(false) };
            let Some((at, _)) = c.spot(s) else { return Some(false) };
            let p = c.pos();
            if (0..3).map(|k| (at[k] - p[k]).powi(2)).sum::<f64>() < 256.0 {
                return Some(false);
            }
            let b = c.brm();
            b.look_to(s);
            b.walk_to(s, 2.25, 4);
            true
        }
        _ => return None,
    })
}

/// `AllayAi.getItemDepositPosition`
fn deposit(c: &mut Cx) -> Option<Spot> {
    if let Some((d, p)) = c.br().at(Mem::LikedNoteblock) {
        let near = d == c.dim && super::brain::manhattan(p, c.block()) <= 1024;
        if near && c.br().has(Mem::NoteblockCooldown) && atomic_data::block_def_for_state(c.state(p)).name == "note_block" {
            return Some(Spot::Block(rel(p, Dir::Up)));
        }
        c.brm().erase(Mem::LikedNoteblock);
    }
    let e = liked(c)?;
    Some(Spot::Ent(e.id, true))
}

fn liked(c: &Cx) -> Option<Ent> {
    let u = c.m().owner_uuid?;
    let id = c.g.players.values().find(|p| p.uuid == u && matches!(p.gamemode, 0 | 1)).map(|p| p.entity_id)?;
    c.ent(id).filter(|e| c.dist2_to(e) < 4096.0)
}

// ---------------------------------------------------------------------------------------------
// Behaviors that last
// ---------------------------------------------------------------------------------------------

fn can_mate(c: &Cx, e: &Ent) -> bool {
    let calm = |s: Option<&State>| s.is_none_or(|s| s.state <= SCENTING);
    if e.player || e.id == c.id || e.kind != c.m().entity_type_id {
        return false;
    }
    let Some(i) = super::index_of(c.g, e.id) else { return false };
    let o = &c.g.mobs[i];
    in_love(c.m()) && in_love(o) && !panicking(o) && (c.name() != "sniffer" || calm(state(c.m())) && calm(state(o)))
}

pub fn can_start(c: &mut Cx, b: &mut Own) -> bool {
    match b {
        Own::Panic { .. } => {
            let tag = if c.name() == "armadillo" { "panic_environmental_causes" } else { "panic_causes" };
            c.br().has(Mem::Panicking)
                || c.br().has(Mem::HurtBy) && c.m().last_damage.is_some_and(|d| crate::vanilla::damage_data::has_tag(d.0, tag))
        }
        Own::Breed { .. } => in_love(c.m()) && c.closest(can_mate).is_some(),
        Own::LongJump { .. } => {
            let honey = atomic_data::block_def_for_state(c.state(c.block())).name == "honey_block";
            let ok = c.ai().on_ground && !c.ai().in_water && !c.ai().in_lava && !honey;
            if !ok {
                let n = between_jumps(c) / 2;
                c.brm().set(Mem::LongJumpCooldown, Val::Time(n));
            }
            ok
        }
        Own::Croak(_) => c.ai().pose == 0,
        Own::Tongue { .. } => {
            let Some(t) = super::minds::target(c) else { return false };
            let reach = c.path_to_ent(&t, 0).is_some_and(|p| {
                let q = p.target;
                p.reached || p.nodes.last().is_some_and(|n| super::brain::manhattan(BlockPos::new(n.x, n.y, n.z), q) < 2)
            });
            if !reach {
                let mut l = c.br().crowd(Mem::Unreachable).to_vec();
                if !l.contains(&t.id) {
                    if l.len() == 5 {
                        l.remove(0);
                    }
                    l.push(t.id);
                }
                let b = c.brm();
                b.erase(Mem::Target);
                b.set_for(Mem::Unreachable, Val::Crowd(l), 100);
            }
            reach && c.ai().pose != CROAKING && edible(c, &t)
        }
        Own::PlayDead => c.ai().in_water,
        Own::BallUp { .. } => c.ai().on_ground,
        Own::Sit => {
            !c.ai().in_water
                && pose_time(c) >= 400
                && c.g.holder_of(c.id).is_none()
                && c.ai().on_ground
                && c.g.driver(c.id).is_none()
                && fits(c, if sits(c.m()) { 2.375 } else { 0.945 })
        }
        Own::Give => holds_things(c) && deposit(c).is_some(),
        Own::DigUp { .. } | Own::Search => can_sniff(c),
        Own::SniffAbout { .. } => !c.m().is_baby && can_sniff(c),
        Own::Scent => !c.br().has(Mem::IsTempted),
        _ => true,
    }
}

fn holds_things(c: &mut Cx) -> bool {
    !st(c).bag.is_empty()
}

const CROAKING: u8 = 8;
const LONG_JUMPING: u8 = 6;
const TONGUE_OUT: u8 = 9;

pub fn start(c: &mut Cx, b: &mut Own) {
    let now = c.now as i64;
    match b {
        Own::Panic { .. } => {
            match c.name() {
                "armadillo" => roll_out(c),
                "camel" => stand_at_once(c),
                "sniffer" => give_up(c),
                _ => {}
            }
            let b = c.brm();
            b.set(Mem::Panicking, Val::Yes);
            b.erase(Mem::WalkTarget);
            c.aim().nav.stop();
        }
        Own::Breed { speed, close, birth } => {
            if c.name() == "sniffer" {
                give_up(c);
            }
            let Some(e) = c.closest(can_mate) else { return };
            let me = c.id;
            c.brm().set(Mem::Breed, Val::Who(e.id));
            if let Some(b) = super::brain::brain_of(c.g, e.id) {
                b.set(Mem::Breed, Val::Who(me));
            }
            c.meet(e.id, *speed, *close);
            *birth = now + 60 + c.rng().int(50) as i64;
        }
        Own::Tempted { .. } => {
            if c.name() == "sniffer" {
                give_up(c);
            }
            c.brm().set(Mem::IsTempted, Val::Yes);
        }
        Own::MidJump => {
            let a = c.aim();
            a.frictionless = true;
            a.pose = LONG_JUMPING;
        }
        Own::LongJump { high, wide, frog, from, tries, left, rest, picky, chosen, .. } => {
            (*chosen, *tries, *from) = (None, 20, Some(c.pos()));
            let me = c.block();
            left.clear();
            rest.clear();
            let (h, w) = (*high, *wide);
            for x in -w..=w {
                for y in -h..=h {
                    for z in -w..=w {
                        if (x, y, z) != (0, 0, 0) {
                            left.push((BlockPos::new(me.x + x, me.y + y, me.z + z), x * x + y * y + z * z));
                        }
                    }
                }
            }
            *picky = *frog && c.rng().f32() < 0.5;
        }
        Own::PrepareRam { target, from, at, there } => {
            let griefs = c.mob_griefing();
            let found = c.closest(|c, e| {
                let n = atomic_data::entity_def(e.kind).map_or("", |d| d.name);
                n != "goat" && (griefs || n != "armor_stand") && c.g.box_in_border(c.dim, &e.bb()) && e.vulnerable_player() && !e.invulnerable
            });
            *target = 0;
            if let Some(e) = found {
                ram_from(c, &e, target, from, at, there);
            }
        }
        Own::Ram { dir } => {
            let Some(to) = c.br().point(Mem::RamTarget) else { return };
            let p = c.block();
            let d = [p.x as f64 - to[0], p.z as f64 - to[2]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            *dir = if l < 1.0e-5 { [0.0; 2] } else { [d[0] / l, d[1] / l] };
            c.brm().walk_to(Spot::Block(block_of(to)), 3.0, 0);
        }
        Own::PlayDead => {
            let b = c.brm();
            b.erase(Mem::WalkTarget);
            b.erase(Mem::LookTarget);
            let id = c.id;
            c.rt.add_effect(c.g, id, effect_id::REGENERATION, 0, 200);
        }
        Own::Croak(n) => {
            if !c.ai().in_water && !c.ai().in_lava {
                c.aim().pose = CROAKING;
                *n = 0;
            }
        }
        Own::Tongue { step, path, .. } => {
            let Some(t) = super::minds::target(c) else { return };
            let b = c.brm();
            b.look_to(Spot::Ent(t.id, true));
            b.walk_to(Spot::Block(t.block()), 2.0, 0);
            st(c).tongue = t.id + 1;
            (*path, *step) = (10, 1);
        }
        Own::BallUp { .. } => roll_up(c),
        Own::Sit => {
            if sits(c.m()) {
                stand_up(c);
            } else if !panicking(c.m()) {
                sit_down(c);
            }
        }
        Own::Give => {
            if let Some(s) = deposit(c) {
                let b = c.brm();
                b.look_to(s);
                b.walk_to(s, 2.25, 3);
            }
        }
        Own::DigUp { until } => {
            *until = c.now as i64;
            becomes(c, DIGGING);
        }
        Own::Rise { until } => {
            *until = c.now as i64;
            becomes(c, RISING);
        }
        Own::Happy => becomes(c, HAPPY),
        Own::Scent => becomes(c, SCENTING),
        Own::Search => becomes(c, SEARCHING),
        Own::SniffAbout { until } => {
            *until = c.now as i64;
            becomes(c, SNIFFING);
        }
        _ => {}
    }
}

/// `canStillUse`
pub fn goes_on(c: &mut Cx, b: &mut Own) -> bool {
    match b {
        Own::Breed { birth, .. } => {
            let Some(e) = c.br().who(Mem::Breed).and_then(|i| c.ent(i)) else { return false };
            e.alive && can_mate(c, &e) && c.aware_of(e.id) && c.now as i64 <= *birth && !panicking(c.m())
        }
        Own::Tempted { .. } => c.br().has(Mem::TemptingPlayer) && !c.br().has(Mem::Breed) && !c.br().has(Mem::Panicking),
        Own::MidJump => !c.ai().on_ground,
        Own::LongJump { from, tries, left, chosen, .. } => {
            let ok = *from == Some(c.pos()) && *tries > 0 && !c.ai().in_water && (chosen.is_some() || !left.is_empty());
            if !ok && !c.br().has(Mem::LongJumpMid) {
                let n = between_jumps(c) / 2;
                let b = c.brm();
                b.set(Mem::LongJumpCooldown, Val::Time(n));
                b.erase(Mem::LookTarget);
            }
            ok
        }
        Own::PrepareRam { target, .. } => *target != 0 && c.ent(*target).is_some_and(|e| e.alive),
        Own::Ram { .. } => c.br().has(Mem::RamTarget),
        Own::PlayDead => c.ai().in_water && c.br().has(Mem::PlayDeadTicks),
        Own::Croak(n) => *n < 60,
        Own::Tongue { step, .. } => *step != 0 && c.br().has(Mem::Target) && !c.br().has(Mem::Panicking),
        Own::BallUp { .. } => scared(c.m()),
        Own::Sit => false,
        Own::Give => holds_things(c) && deposit(c).is_some(),
        Own::DigUp { .. } => c.br().has(Mem::SnifferDigging) && can_dig_here(c) && !in_love(c.m()),
        Own::Rise { .. } => c.br().has(Mem::SnifferDigging),
        Own::SniffAbout { .. } => can_sniff(c),
        Own::Search => {
            if !can_sniff(c) {
                becomes(c, 0);
                return false;
            }
            let to = c.br().walk().and_then(|w: Walk| c.spot(w.to)).map(|s| s.1);
            to.is_some() && to == c.br().at(Mem::SniffTarget).map(|a| a.1)
        }
        _ => true,
    }
}

pub fn tick_one(c: &mut Cx, b: &mut Own) {
    let now = c.now as i64;
    match b {
        Own::Panic { speed } => {
            if !c.ai().nav.done() {
                return;
            }
            let water = if c.m().fire_ticks > 0 { c.find_water(5, 1).map(bottom) } else { None };
            let to = match water {
                Some(p) => Some(p),
                None => c.land_pos(5, 4),
            };
            if let Some(p) = to {
                c.brm().walk_to(Spot::Block(block_of(p)), *speed, 0);
            }
        }
        Own::Breed { speed, close, birth } => {
            let Some(e) = c.br().who(Mem::Breed).and_then(|i| c.ent(i)) else { return };
            c.meet(e.id, *speed, *close);
            if c.dist2_to(&e) < 9.0 && now >= *birth {
                bears(c, &e);
            }
        }
        Own::Tempted { speed, close, baby } => {
            let Some(e) = c.br().who(Mem::TemptingPlayer).and_then(|i| c.ent(i)) else { return };
            let near = if c.m().is_baby { *baby } else { *close };
            let v = swims_at(c, *speed);
            let d = c.dist2_to(&e);
            let b = c.brm();
            b.look_to(Spot::Ent(e.id, true));
            if d < near * near {
                b.erase(Mem::WalkTarget);
            } else {
                b.walk_to(Spot::Ent(e.id, false), v, 2);
            }
        }
        Own::LongJump { frog, tries, left, rest, picky, chosen, since, .. } => {
            if let Some(v) = *chosen {
                if now - *since >= 40 {
                    let yaw = c.ai().body_yaw;
                    c.mm().yaw = yaw;
                    c.aim().frictionless = true;
                    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    let boost = c.m().ext.as_ref().map_or(0, |e| e.effects.level(effect_id::JUMP_BOOST)) as f64 * 0.1f32 as f64;
                    c.set_vel(v.map(|x| x * (len + boost) / len));
                    c.aim().impulse = true;
                    c.brm().set(Mem::LongJumpMid, Val::Yes);
                    let s = if *frog {
                        "entity.frog.long_jump"
                    } else if screams(c.m()) {
                        "entity.goat.screaming.long_jump"
                    } else {
                        "entity.goat.long_jump"
                    };
                    c.neutral_sound(s, 1.0, 1.0);
                }
                return;
            }
            *tries -= 1;
            // pickCandidate
            while !left.is_empty() {
                let Some(q) = candidate(c, left, rest, *picky) else { continue };
                let me = c.block();
                if q.x == me.x && q.z == me.z || !lands_on(c, q, *frog) {
                    continue;
                }
                let most = (c.attr(attr::JUMP_STRENGTH) * 3.5714288f32 as f64) as f32;
                let mut angles = [65, 70, 75, 80];
                for i in (1..4usize).rev() {
                    let j = c.rng().int(i as i32 + 1) as usize;
                    angles.swap(i, j);
                }
                let Some(v) = angles.iter().find_map(|a| jump_at(c, center(q), most, *a, true)) else { continue };
                c.brm().look_to(Spot::Block(q));
                if c.path_within(&[q], 0, 8.0).is_none_or(|p| !p.reached) {
                    (*chosen, *since) = (Some(v), now);
                    return;
                }
            }
        }
        Own::PrepareRam { target, from, at, there } => {
            let Some(e) = c.ent(*target) else { return };
            let Some(f) = *from else { return };
            let b = c.brm();
            b.walk_to(Spot::Block(f), 1.25, 0);
            b.look_to(Spot::Ent(e.id, true));
            if e.block() != *at {
                c.event(59);
                c.aim().nav.stop();
                ram_from(c, &e, target, from, at, there);
                return;
            }
            let me = c.block();
            if me == f {
                c.event(58);
                if *there == 0 {
                    *there = now;
                }
                if now - *there >= 20 {
                    let edge = |a: i32, b: i32| 0.5 * (b - a).signum() as f64;
                    let t = *at;
                    c.brm().set(Mem::RamTarget, Val::Point([t.x as f64 + 0.5 + edge(me.x, t.x), t.y as f64, t.z as f64 + 0.5 + edge(me.z, t.z)]));
                    let p = super::sounds::voice_pitch(c);
                    let s = if screams(c.m()) { "entity.goat.screaming.prepare_ram" } else { "entity.goat.prepare_ram" };
                    c.neutral_sound(s, 1.0, p);
                    *target = 0;
                }
            }
        }
        Own::Ram { dir } => rams(c, *dir),
        Own::Croak(n) => *n += 1,
        Own::Tongue { step, time, path } => {
            let Some(t) = super::minds::target(c) else { return };
            st(c).tongue = t.id + 1;
            match *step {
                1 => {
                    let d = c.dist2_to(&t);
                    if d < 1.75 * 1.75 {
                        c.neutral_sound("entity.frog.tongue", 2.0, 1.0);
                        c.aim().pose = TONGUE_OUT;
                        let p = c.pos();
                        let v = [p[0] - t.x, p[1] - t.y, p[2] - t.z];
                        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1.0e-9);
                        if let Some(i) = super::index_of(c.g, t.id) {
                            let m = &mut c.g.mobs[i];
                            (m.vx, m.vy, m.vz) = (v[0] / l * 0.75, v[1] / l * 0.75, v[2] / l * 0.75);
                        }
                        (*time, *step) = (0, 2);
                    } else if *path <= 0 {
                        c.brm().walk_to(Spot::Block(t.block()), 2.0, 0);
                        *path = 10;
                    } else {
                        *path -= 1;
                    }
                }
                2 => {
                    *time += 1;
                    if *time > 6 {
                        *step = 3;
                        c.neutral_sound("entity.frog.eat", 2.0, 1.0);
                        if t.alive {
                            let id = t.id;
                            c.attack(&t);
                            // It is swallowed, there is nothing left to fall over.
                            c.g.dying.retain(|d| d.id != id);
                        }
                    }
                }
                _ => {
                    if *time >= 10 {
                        *step = 0;
                    } else {
                        *time += 1;
                    }
                }
            }
        }
        Own::BallUp { peek, near } => {
            *peek = (*peek - 1).max(0);
            let s = *st(c);
            if s.state == ROLLING && s.since > 10 {
                switch(c, SCARED);
                if c.ai().on_ground {
                    c.sound("entity.armadillo.land", 1.0, 1.0);
                }
                return;
            }
            let left = c.br().left(Mem::Danger);
            let around = left > 75;
            if around != *near {
                *peek = 50 + between(c, 100, 400);
            }
            *near = around;
            if s.state == SCARED {
                if *peek == 0 && c.ai().on_ground && around {
                    c.event(64);
                    *peek = 50 + between(c, 100, 400);
                }
                if left < 30 {
                    c.sound("entity.armadillo.unroll_start", 1.0, 1.0);
                    switch(c, UNROLLING);
                }
            } else if s.state == UNROLLING && left > 30 {
                switch(c, SCARED);
            }
        }
        Own::Give => {
            let Some(s) = deposit(c) else { return };
            let Some((at, block)) = c.spot(s) else { return };
            let p = [c.pos()[0], c.eye_y(), c.pos()[2]];
            if (0..3).map(|k| (at[k] - p[k]).powi(2)).sum::<f64>() < 9.0 {
                let mut bag = st(c).bag;
                if bag.is_empty() {
                    return;
                }
                let one = ItemStack { count: 1, ..bag };
                bag.count -= 1;
                st(c).bag = if bag.count == 0 { ItemStack::EMPTY } else { bag };
                toss(c, one, [at[0], at[1] + 1.0, at[2]]);
                if let Some(e) = liked(c) {
                    c.rt.criterion_block(c.g, e.id, "allay_drop_item_on_block", rel(block, Dir::Down), one);
                }
                c.brm().set(Mem::PickupCooldown, Val::Time(60));
            }
        }
        _ => {}
    }
}

/// `GoAndGiveItemsToTarget.throwItem`
fn toss(c: &mut Cx, s: ItemStack, to: [f64; 3]) {
    let p = c.pos();
    let y = c.eye_y() - 0.2f32 as f64;
    c.rt.spawn_dropped_item_locked(c.g, c.dim, s, p[0], y, p[2]);
    let d = [to[0] - p[0], to[1] - p[1], to[2] - p[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-9);
    if let Some(i) = c.g.dropped_items.last_mut() {
        (i.vx, i.vy, i.vz) = (d[0] / len * 0.2f32 as f64, d[1] / len * 0.3f32 as f64, d[2] / len * 0.2f32 as f64);
        i.pickup_delay = 10;
        let (id, u) = (i.entity_id, c.m().uuid);
        c.g.extras.entry(id).or_default().put("Thrower", crate::vanilla::entity_nbt::uuid_tag(u));
    }
    if c.now % 7 == 0 && c.rng().f64() < 0.9 {
        const PITCHES: [f32; 16] = [0.5625, 0.625, 0.75, 0.9375, 1.0, 1.0, 1.125, 1.25, 1.5, 1.875, 2.0, 2.25, 2.5, 3.0, 3.75, 4.0];
        let p = PITCHES[c.rng().int(16) as usize];
        c.neutral_sound("entity.allay.item_thrown", 1.0, p);
    }
}

/// `spawnChildFromBreeding`, or what takes its place.
fn bears(c: &mut Cx, e: &Ent) {
    let id = c.id;
    match c.name() {
        "frog" => {
            c.rt.bred(c.g, id, e.id, None);
            c.brm().set(Mem::Pregnant, Val::Yes);
        }
        "sniffer" => {
            c.rt.bred(c.g, id, e.id, None);
            let p = c.pos();
            if let Some(i) = atomic_data::item_id_by_name("sniffer_egg") {
                c.rt.spawn_dropped_item_locked(c.g, c.dim, ItemStack::new(i as i32, 1), p[0], p[1], p[2]);
            }
            let pitch = (c.rng().f32() - c.rng().f32()) * 0.2 + 0.5;
            c.sound("entity.sniffer.egg_plop", 1.0, pitch);
        }
        _ => c.rt.spawn_child_from_breeding(c.g, id, e.id),
    }
    c.sync();
    c.brm().erase(Mem::Breed);
    if let Some(b) = super::brain::brain_of(c.g, e.id) {
        b.erase(Mem::Breed);
    }
}

/// `PrepareRamNearestTarget.chooseRamPosition`
fn ram_from(c: &mut Cx, e: &Ent, target: &mut i32, from: &mut Option<BlockPos>, at: &mut BlockPos, there: &mut i64) {
    (*there, *target, *from) = (0, 0, None);
    let walkable = |c: &mut Cx, p: BlockPos| {
        let t = c.path_type(p);
        c.stable_destination(p) && c.ai().malus[t as usize] == 0.0
    };
    let p = e.block();
    if !walkable(c, p) {
        return;
    }
    let mut l: Vec<BlockPos> = Vec::new();
    for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
        let mut q = p;
        for _ in 0..7 {
            let n = rel(q, d);
            if !walkable(c, n) {
                break;
            }
            q = n;
        }
        if super::brain::manhattan(q, p) >= 4 {
            l.push(q);
        }
    }
    let me = c.block();
    l.sort_by_key(|q| dist2(*q, me));
    let found = l.into_iter().find(|q| c.path_to_block(*q, 0).is_some_and(|p| p.reached));
    if let Some(q) = found {
        (*target, *from, *at) = (e.id, Some(q), p);
    }
}

fn ram_over(c: &mut Cx) {
    c.event(59);
    let n = between_rams(c);
    let b = c.brm();
    b.set(Mem::RamCooldown, Val::Time(n));
    b.erase(Mem::RamTarget);
}

fn rams(c: &mut Cx, dir: [f64; 2]) {
    let b = c.bb();
    let griefs = c.mob_griefing();
    let scream = screams(c.m());
    let impact = if scream { "entity.goat.screaming.ram_impact" } else { "entity.goat.ram_impact" };
    let near: Vec<Ent> = c.mobs_in(&b).chain(c.players().filter(|p| p.alive && p.bb().intersects(&b))).collect();
    let hit = near.into_iter().find(|e| {
        let n = atomic_data::entity_def(e.kind).map_or("", |d| d.name);
        (e.player || n != "goat") && (griefs || n != "armor_stand") && e.vulnerable_player() && !e.invulnerable && c.test(super::goals::COMBAT, e)
    });
    if let Some(e) = hit {
        let f = c.attr(attr::ATTACK_DAMAGE) as f32;
        if c.hurt(&e, f, "mob_attack_no_aggro") && c.sync() {
            c.post_attack(e.id);
        }
        let level = |c: &Cx, id: u8| c.m().ext.as_ref().map_or(0, |x| x.effects.level(id)) as f32;
        let more = 0.25 * (level(c, effect_id::SPEED) - level(c, effect_id::SLOWNESS));
        let v = (c.ai().speed * 1.65).clamp(0.2, 3.0) + more;
        let blocks = c.g.players.get(&e.id).is_some_and(|p| p.vitals.is_blocking);
        let force = if blocks { 0.5 } else { 1.0 } * v as f64 * if c.m().is_baby { 1.0 } else { 2.5 };
        c.knock(e.id, force, dir[0], dir[1]);
        ram_over(c);
        c.neutral_sound(impact, 1.0, 1.0);
        return;
    }
    let v = c.vel();
    let l = (v[0] * v[0] + v[2] * v[2]).sqrt();
    let n = if l < 1.0e-5 { [0.0; 2] } else { [v[0] / l, v[2] / l] };
    let p = c.pos();
    let q = block_of([p[0] + n[0], p[1], p[2] + n[1]]);
    if tagged(c.state(q), "snaps_goat_horn") || tagged(c.state(rel(q, Dir::Up)), "snaps_goat_horn") {
        c.neutral_sound(impact, 1.0, 1.0);
        if drop_horn(c) {
            c.neutral_sound("entity.goat.horn_break", 1.0, 1.0);
        }
        ram_over(c);
        return;
    }
    let to = c.br().walk().and_then(|w: Walk| c.spot(w.to)).map(|s| s.0);
    let done = match (to, c.br().point(Mem::RamTarget)) {
        (Some(a), Some(b)) => (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>() < 0.0625,
        _ => true,
    };
    if done {
        ram_over(c);
    }
}

/// `Goat.dropHorn`
fn drop_horn(c: &mut Cx) -> bool {
    let has = |m: &WorldMob, k: &str| m.keep.as_ref().and_then(|x| x.nbt.as_ref()).and_then(|n| n.get(k)).and_then(Tag::as_f64) != Some(0.0) && !m.is_baby;
    let (l, r) = (has(c.m(), "HasLeftHorn"), has(c.m(), "HasRightHorn"));
    if !l && !r {
        return false;
    }
    let left = if l && r { c.rng().bool() } else { l };
    c.mm().keep_mut().nbt.get_or_insert_with(Default::default).put(if left { "HasLeftHorn" } else { "HasRightHorn" }, Tag::Byte(0));
    // Which horn it is depends on the goat alone (`RandomSource.create(getUUID().hashCode())`).
    let (hi, lo) = c.m().uuid.as_u64_pair();
    let h = hi ^ lo;
    let seed = (h ^ h >> 32) as i32 as i64 as u64 ^ 0x5_DEEC_E66D;
    let i = (seed.wrapping_mul(0x5_DEEC_E66D).wrapping_add(11) & 0xFFFF_FFFF_FFFF) as usize >> 46;
    let which = if screams(c.m()) { ["admire", "call", "yearn", "dream"][i] } else { ["ponder", "sing", "seek", "feel"][i] };
    let Some(id) = atomic_data::item_id_by_name("goat_horn") else { return false };
    let mut s = ItemStack::new(id as i32, 1);
    s.set_component("instrument", &format!("\"minecraft:{which}_goat_horn\""));
    let p = c.pos();
    c.rt.spawn_dropped_item_locked(c.g, c.dim, s, p[0], p[1], p[2]);
    let v = [c.rng().f32() * 0.4 - 0.2, c.rng().f32() * 0.4 + 0.3, c.rng().f32() * 0.4 - 0.2];
    if let Some(i) = c.g.dropped_items.last_mut() {
        (i.vx, i.vy, i.vz) = (v[0] as f64, v[1] as f64, v[2] as f64);
    }
    true
}

pub fn stop(c: &mut Cx, b: &mut Own, timed_out: bool) {
    match b {
        Own::Panic { .. } => c.brm().erase(Mem::Panicking),
        Own::Breed { birth, .. } => {
            let b = c.brm();
            b.erase(Mem::Breed);
            b.erase(Mem::WalkTarget);
            b.erase(Mem::LookTarget);
            *birth = 0;
        }
        Own::Tempted { .. } => {
            let b = c.brm();
            b.set(Mem::TemptationCooldown, Val::Time(100));
            b.erase(Mem::IsTempted);
            b.erase(Mem::WalkTarget);
            b.erase(Mem::LookTarget);
        }
        Own::MidJump => {
            if c.ai().on_ground {
                let m = c.mm();
                m.vx *= 0.1f32 as f64;
                m.vz *= 0.1f32 as f64;
                let s = if c.name() == "frog" { "entity.frog.step" } else { "entity.goat.step" };
                c.neutral_sound(s, 2.0, 1.0);
            }
            let a = c.aim();
            (a.frictionless, a.pose) = (false, 0);
            let n = between_jumps(c);
            let b = c.brm();
            b.erase(Mem::LongJumpMid);
            b.set(Mem::LongJumpCooldown, Val::Time(n));
        }
        Own::PrepareRam { target, .. } => {
            *target = 0;
            if !c.br().has(Mem::RamTarget) {
                c.event(59);
                let n = if screams(c.m()) { 100 } else { 600 };
                c.brm().set(Mem::RamCooldown, Val::Time(n));
            }
        }
        Own::Croak(_) => c.aim().pose = 0,
        Own::Tongue { step, .. } => {
            *step = 0;
            c.brm().erase(Mem::Target);
            st(c).tongue = 0;
            c.aim().pose = 0;
        }
        Own::BallUp { .. } => {
            if !can_stay_rolled(c) {
                roll_out(c);
            }
        }
        Own::DigUp { .. } => {
            if timed_out {
                c.brm().set_for(Mem::SniffCooldown, Val::Yes, 9600);
            } else {
                give_up(c);
            }
        }
        Own::Rise { .. } => {
            becomes(c, 0);
            if timed_out {
                let p = c.pos();
                let on = block_of([p[0], p[1] - 1.0e-5, p[2]]);
                let mut l = c.br().places(Mem::Explored).to_vec();
                l.truncate(20);
                l.insert(0, on);
                c.brm().set(Mem::Explored, Val::Places(l));
            }
            let b = c.brm();
            b.erase(Mem::SnifferDigging);
            b.set(Mem::SnifferHappy, Val::Yes);
        }
        Own::Happy => {
            becomes(c, 0);
            c.brm().erase(Mem::SnifferHappy);
        }
        Own::Scent => becomes(c, 0),
        Own::Search => {
            if can_dig_here(c) && can_sniff(c) {
                c.brm().set(Mem::SnifferDigging, Val::Yes);
            }
            let b = c.brm();
            b.erase(Mem::WalkTarget);
            b.erase(Mem::SniffTarget);
        }
        Own::SniffAbout { .. } => {
            becomes(c, 0);
            if timed_out {
                if let Some(p) = dig_position(c) {
                    let dim = c.dim;
                    let b = c.brm();
                    b.set(Mem::SniffTarget, Val::At(dim, p));
                    b.walk_to(Spot::Block(p), 1.25, 0);
                }
            }
        }
        _ => {}
    }
}

/// `Axolotl.onStopAttacking`: whoever helped is thanked.
pub fn lost(c: &mut Cx, id: i32) {
    if c.name() != "axolotl" {
        return;
    }
    let dead = c.g.dying.iter().any(|d| d.id == id);
    if !dead {
        return;
    }
    let b = c.bb();
    let near = Aabb { min: b.min.map(|v| v - 20.0), max: b.max.map(|v| v + 20.0) };
    let (dim, now) = (c.dim, c.now);
    for p in c.g.players.values_mut().filter(|p| p.dimension == dim && p.last_hurt_mob.is_some_and(|h| h.0 == id && now.saturating_sub(h.1) < 40)) {
        if !crate::vanilla::player_move::bb(p).intersects(&near) {
            continue;
        }
        let left = p.vitals.effects.list.iter().find(|e| e.effect_id == effect_id::REGENERATION).map(|e| e.duration_ticks);
        if left.is_none_or(|l| l != -1 && l <= 2399) {
            p.vitals.effects.add(effect_id::REGENERATION, 0, (100 + left.unwrap_or(0)).min(2400));
        }
        p.vitals.effects.remove(effect_id::MINING_FATIGUE);
    }
}

//! Minds made of memories, sensors and behaviors (`Brain`, `Behavior`, `GateBehavior`, `Sensor`),
//! and the behaviors more than one kind of mob has.
//!
//! What a mob remembers is a short list with a bit set in front of it, so asking whether a
//! behavior may start is a comparison of two numbers.

use super::goals::PEACEFUL;
use super::path::Path;
use super::villagers as v;
use super::{ent, Cx, Ent};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::nbt::{Compound, Tag};
use atomic_data::block_state::{get_property, with_property};
use atomic_data::{is_instance, BlockClass, MobCategory};
use atomic_world::poi::{self, Occupancy};
use atomic_world::vredstone::tagged;
use atomic_protocol::types::BlockPos;
use atomic_world::{ChunkPos, Dimension, DimensionKind};

pub type Mask = u128;

/// `MemoryModuleType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mem {
    WalkTarget,
    LookTarget,
    Path,
    CantReachSince,
    Interaction,
    Breed,
    Home,
    JobSite,
    PotentialJobSite,
    Meeting,
    SecondaryJobSite,
    /// Living things around, nearest first; `Visible` tells that they have been looked at.
    Living,
    Visible,
    Player,
    Item,
    Bed,
    HurtBy,
    HurtByEntity,
    Hostile,
    Babies,
    Golem,
    LastSlept,
    LastWoken,
    LastWorked,
    Doors,
    Hiding,
    HeardBell,
    /// Whom it attacks (`ATTACK_TARGET`), and when it has to wait before the next blow.
    Target,
    AttackCooling,
    Attackable,
    RoarTarget,
    Disturbance,
    RecentProjectile,
    Sniffing,
    Emerging,
    RoarSoundDelay,
    RoarSoundCooldown,
    DigCooldown,
    SniffCooldown,
    TouchCooldown,
    VibrationCooldown,
    SonicCooldown,
    SonicSoundCooldown,
    SonicSoundDelay,
    // Animals
    TemptingPlayer,
    TemptationCooldown,
    IsTempted,
    GazeCooldown,
    LongJumpCooldown,
    LongJumpMid,
    RamTarget,
    RamCooldown,
    Panicking,
    Adult,
    PlayDeadTicks,
    HuntingCooldown,
    InWater,
    Pregnant,
    /// `DANGER_DETECTED_RECENTLY`
    Danger,
    LikedNoteblock,
    NoteblockCooldown,
    PickupCooldown,
    SniffTarget,
    SnifferDigging,
    SnifferHappy,
    Explored,
    /// `UNREACHABLE_TONGUE_TARGETS`
    Unreachable,
    // Those of the nether
    AngryAt,
    UniversalAnger,
    AdmiringItem,
    AdmiringDisabled,
    /// `TIME_TRYING_TO_REACH_ADMIRE_ITEM`, `DISABLE_WALK_TO_ADMIRE_ITEM`
    TryingToReach,
    NoWalkToAdmire,
    HuntedRecently,
    CelebrateAt,
    Dancing,
    AvoidTarget,
    RideTarget,
    /// Wither skeletons and withers
    Nemesis,
    Zombified,
    BabyHoglin,
    HuntableHoglin,
    /// Grown piglins around, those that are seen, and how many
    Piglins,
    VisiblePiglins,
    PiglinCount,
    VisibleHoglins,
    HoglinCount,
    AdultPiglin,
    /// `NEAREST_TARGETABLE_PLAYER_NOT_WEARING_GOLD`, `NEAREST_PLAYER_HOLDING_WANTED_ITEM`
    BarePlayer,
    GoldBearer,
    AttackablePlayer,
    Repellent,
    AteRecently,
    Pacified,
    BreezeJumpCooldown,
    BreezeShoot,
    BreezeCharging,
    BreezeRecovering,
    BreezeShootCooldown,
    BreezeInhaling,
    BreezeJumpTarget,
    BreezeLeavingWater,
    /// `NEAREST_PLAYERS`, `NEAREST_VISIBLE_ATTACKABLE_PLAYERS`
    Players,
    AttackablePlayers,
}

pub const fn bit(m: Mem) -> Mask {
    1 << m as u8
}

const fn bits(l: &[Mem]) -> Mask {
    let mut out = 0;
    let mut i = 0;
    while i < l.len() {
        out |= bit(l[i]);
        i += 1;
    }
    out
}

/// Memories that are saved, under the name they have there.
const SAVED: [(Mem, &str); 46] = [
    (Mem::BreezeJumpCooldown, "breeze_jump_cooldown"),
    (Mem::BreezeShoot, "breeze_shoot"),
    (Mem::BreezeCharging, "breeze_shoot_charging"),
    (Mem::BreezeRecovering, "breeze_shoot_recover"),
    (Mem::BreezeShootCooldown, "breeze_shoot_cooldown"),
    (Mem::BreezeInhaling, "breeze_jump_inhaling"),
    (Mem::BreezeJumpTarget, "breeze_jump_target"),
    (Mem::BreezeLeavingWater, "breeze_leaving_water"),
    (Mem::AngryAt, "angry_at"),
    (Mem::UniversalAnger, "universal_anger"),
    (Mem::AdmiringItem, "admiring_item"),
    (Mem::AdmiringDisabled, "admiring_disabled"),
    (Mem::HuntedRecently, "hunted_recently"),
    (Mem::TemptationCooldown, "temptation_cooldown_ticks"),
    (Mem::IsTempted, "is_tempted"),
    (Mem::GazeCooldown, "gaze_cooldown_ticks"),
    (Mem::LongJumpCooldown, "long_jump_cooling_down"),
    (Mem::RamCooldown, "ram_cooldown_ticks"),
    (Mem::Panicking, "is_panicking"),
    (Mem::PlayDeadTicks, "play_dead_ticks"),
    (Mem::HuntingCooldown, "has_hunting_cooldown"),
    (Mem::InWater, "is_in_water"),
    (Mem::Pregnant, "is_pregnant"),
    (Mem::Danger, "danger_detected_recently"),
    (Mem::LikedNoteblock, "liked_noteblock"),
    (Mem::NoteblockCooldown, "liked_noteblock_cooldown_ticks"),
    (Mem::PickupCooldown, "item_pickup_cooldown_ticks"),
    (Mem::Explored, "sniffer_explored_positions"),
    (Mem::Home, "home"),
    (Mem::JobSite, "job_site"),
    (Mem::PotentialJobSite, "potential_job_site"),
    (Mem::Meeting, "meeting_point"),
    (Mem::Golem, "golem_detected_recently"),
    (Mem::LastSlept, "last_slept"),
    (Mem::LastWoken, "last_woken"),
    (Mem::LastWorked, "last_worked_at_poi"),
    (Mem::DigCooldown, "dig_cooldown"),
    (Mem::Emerging, "is_emerging"),
    (Mem::SniffCooldown, "sniff_cooldown"),
    (Mem::TouchCooldown, "touch_cooldown"),
    (Mem::VibrationCooldown, "vibration_cooldown"),
    (Mem::RecentProjectile, "recent_projectile"),
    (Mem::SonicCooldown, "sonic_boom_cooldown"),
    (Mem::SonicSoundCooldown, "sonic_boom_sound_cooldown"),
    (Mem::SonicSoundDelay, "sonic_boom_sound_delay"),
    (Mem::RoarSoundCooldown, "roar_sound_cooldown"),
];

/// Whether a memory is saved as a number of 32 bits.
fn counts(m: Mem) -> bool {
    matches!(
        m,
        Mem::TemptationCooldown | Mem::GazeCooldown | Mem::LongJumpCooldown | Mem::RamCooldown | Mem::PlayDeadTicks | Mem::NoteblockCooldown | Mem::PickupCooldown
    )
}

/// Whether a memory is saved as true or false, and not as nothing at all.
fn tells(m: Mem) -> bool {
    matches!(
        m,
        Mem::Golem
            | Mem::IsTempted
            | Mem::Panicking
            | Mem::HuntingCooldown
            | Mem::Danger
            | Mem::UniversalAnger
            | Mem::AdmiringItem
            | Mem::AdmiringDisabled
            | Mem::HuntedRecently
    )
}

/// Memories that hold a ticket of a point of interest.
const SITES: [Mem; 4] = [Mem::Home, Mem::JobSite, Mem::PotentialJobSite, Mem::Meeting];

/// `PositionTracker`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Block(BlockPos),
    /// An entity, followed at its feet or at its eyes.
    Ent(i32, bool),
}

/// `WalkTarget`
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Walk {
    pub to: Spot,
    pub speed: f32,
    pub close: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Yes,
    Time(i64),
    At(Dimension, BlockPos),
    Look(Spot),
    Walk(Walk),
    Who(i32),
    Crowd(Vec<i32>),
    Places(Vec<BlockPos>),
    Point([f64; 3]),
    /// Somebody by UUID, and who that is as far as it is known (-1 when not)
    Known(i32, u128),
}

#[derive(Debug, Clone)]
struct Memory {
    key: Mem,
    val: Val,
    /// Ticks left, `i64::MAX` for ever.
    ttl: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Activity {
    Core,
    #[default]
    Idle,
    Work,
    Play,
    Rest,
    Meet,
    Panic,
    Hide,
    Emerge,
    Dig,
    Roar,
    Fight,
    Investigate,
    Sniff,
    LongJump,
    Ram,
    PlayDead,
    Swim,
    LaySpawn,
    Tongue,
    Admire,
    Avoid,
    Celebrate,
    Ride,
}

/// What an activity needs, what there must not be, and what is forgotten when it ends.
#[derive(Debug, Clone, Copy, Default)]
pub struct Needs {
    pub need: Mask,
    pub absent: Mask,
    pub forget: Mask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensor {
    Living,
    Players,
    Items,
    Bed,
    HurtBy,
    Hostiles,
    Babies,
    Secondary,
    Golem,
    Attackable,
    Tempting,
    Adult,
    InWater,
    /// What armadillos are afraid of
    Scare,
    /// `PiglinSpecificSensor` and those of brutes and hoglins
    Piglins,
    Brutes,
    Hoglins,
}

impl Sensor {
    fn rate(self) -> i32 {
        match self {
            Sensor::Secondary => 40,
            Sensor::Golem => 200,
            Sensor::Scare => 5,
            _ => 20,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Slot {
    prio: i32,
    act: Activity,
    b: Beh,
}

#[derive(Debug, Clone, Default)]
pub struct Brain {
    mem: Vec<Memory>,
    /// Which memories there are.
    has: Mask,
    pub active: Activity,
    list: Vec<Slot>,
    sensors: Vec<(Sensor, i32)>,
    /// What an activity cannot go without.
    pub needs: Vec<(Activity, Needs)>,
    pub schedule: &'static [(i32, Activity)],
    last_schedule: i64,
    /// Line of sight to the living things around since they were last looked for.
    sight: Vec<(i32, bool)>,
    /// What the behaviors were made for; they are made anew when it changes.
    made_for: Option<u32>,
}

impl Brain {
    pub fn get(&self, m: Mem) -> Option<&Val> {
        if self.has & bit(m) == 0 {
            return None;
        }
        self.mem.iter().find(|x| x.key == m).map(|x| &x.val)
    }

    pub fn has(&self, m: Mem) -> bool {
        self.has & bit(m) != 0
    }

    pub fn set(&mut self, m: Mem, v: Val) {
        self.set_for(m, v, i64::MAX);
    }

    /// `setMemoryWithExpiry`; empty lists are nothing to remember.
    pub fn set_for(&mut self, m: Mem, v: Val, ttl: i64) {
        if matches!(&v, Val::Crowd(l) if l.is_empty()) || matches!(&v, Val::Places(l) if l.is_empty()) {
            return self.erase(m);
        }
        self.has |= bit(m);
        match self.mem.iter_mut().find(|x| x.key == m) {
            Some(x) => (x.val, x.ttl) = (v, ttl),
            None => self.mem.push(Memory { key: m, val: v, ttl }),
        }
    }

    pub fn put(&mut self, m: Mem, v: Option<Val>) {
        match v {
            Some(v) => self.set(m, v),
            None => self.erase(m),
        }
    }

    pub fn erase(&mut self, m: Mem) {
        if self.has(m) {
            self.has &= !bit(m);
            self.mem.retain(|x| x.key != m);
        }
    }

    fn erase_all(&mut self, l: &[Mem]) {
        l.iter().for_each(|m| self.erase(*m));
    }

    pub fn at(&self, m: Mem) -> Option<(Dimension, BlockPos)> {
        match self.get(m)? {
            Val::At(d, p) => Some((*d, *p)),
            _ => None,
        }
    }

    pub fn who(&self, m: Mem) -> Option<i32> {
        match self.get(m)? {
            Val::Who(i) => Some(*i),
            _ => None,
        }
    }

    pub fn time(&self, m: Mem) -> Option<i64> {
        match self.get(m)? {
            Val::Time(t) => Some(*t),
            _ => None,
        }
    }

    pub fn crowd(&self, m: Mem) -> &[i32] {
        match self.get(m) {
            Some(Val::Crowd(l)) => l,
            _ => &[],
        }
    }

    pub fn places(&self, m: Mem) -> &[BlockPos] {
        match self.get(m) {
            Some(Val::Places(l)) => l,
            _ => &[],
        }
    }

    pub fn point(&self, m: Mem) -> Option<[f64; 3]> {
        match self.get(m)? {
            Val::Point(p) => Some(*p),
            _ => None,
        }
    }

    pub fn known(&self, m: Mem) -> Option<(i32, u128)> {
        match self.get(m)? {
            Val::Known(i, u) => Some((*i, *u)),
            _ => None,
        }
    }

    /// Who the one remembered by UUID is.
    pub fn learn(&mut self, m: Mem, id: i32) {
        if let Some(Val::Known(i, _)) = self.mem.iter_mut().find(|x| x.key == m).map(|x| &mut x.val) {
            *i = id;
        }
    }

    /// `getTimeUntilExpiry`
    pub fn left(&self, m: Mem) -> i64 {
        self.mem.iter().find(|x| x.key == m).map_or(0, |x| x.ttl)
    }

    pub fn walk(&self) -> Option<Walk> {
        match self.get(Mem::WalkTarget)? {
            Val::Walk(w) => Some(*w),
            _ => None,
        }
    }

    pub fn look(&self) -> Option<Spot> {
        match self.get(Mem::LookTarget)? {
            Val::Look(s) => Some(*s),
            _ => None,
        }
    }

    pub fn walk_to(&mut self, to: Spot, speed: f32, close: i32) {
        self.set(Mem::WalkTarget, Val::Walk(Walk { to, speed, close }));
    }

    pub fn look_to(&mut self, s: Spot) {
        self.set(Mem::LookTarget, Val::Look(s));
    }

    /// `setActiveActivityIfPossible`
    pub fn enter(&mut self, a: Activity) {
        let a = if self.may(a) { a } else { Activity::Idle };
        if a != self.active {
            // eraseMemoriesForOtherActivitesThan
            let gone = self.needs.iter().filter(|n| n.0 == self.active).fold(0, |m, n| m | n.1.forget);
            if gone & self.has != 0 {
                self.has &= !gone;
                self.mem.retain(|m| gone & bit(m.key) == 0);
            }
        }
        self.active = a;
    }

    /// `activityRequirementsAreMet`
    fn may(&self, a: Activity) -> bool {
        self.needs.iter().find(|n| n.0 == a).is_some_and(|n| self.has & n.1.need == n.1.need && self.has & n.1.absent == 0)
    }

    /// `setActiveActivityToFirstValid`
    pub fn first_valid(&mut self, l: &[Activity]) {
        if let Some(a) = l.iter().copied().find(|a| self.may(*a)) {
            if a != self.active {
                self.enter(a);
            }
        }
    }

    /// `updateActivityFromSchedule`
    pub fn by_schedule(&mut self, day: i64, now: i64) {
        if now - self.last_schedule <= 20 {
            return;
        }
        self.last_schedule = now;
        let t = day.rem_euclid(24000) as i32;
        let a = self.schedule.iter().rev().find(|s| s.0 <= t).or(self.schedule.last()).map_or(Activity::Idle, |s| s.1);
        if a != self.active {
            self.enter(a);
        }
    }

    /// Behaviors of an activity, in the order they are asked.
    pub fn add(&mut self, act: Activity, needs: Mask, l: Vec<(i32, Beh)>) {
        self.add_when(act, Needs { need: needs, ..Default::default() }, l);
    }

    pub fn add_when(&mut self, act: Activity, needs: Needs, l: Vec<(i32, Beh)>) {
        self.needs.push((act, needs));
        self.list.extend(l.into_iter().map(|(prio, b)| Slot { prio, act, b }));
    }

    pub fn sense(&mut self, l: &[Sensor], mut first: impl FnMut(i32) -> i32) {
        self.sensors = l.iter().map(|s| (*s, first(s.rate()))).collect();
    }

    /// Places whose tickets this one holds.
    pub fn held(&self) -> impl Iterator<Item = (Dimension, BlockPos)> + '_ {
        SITES.iter().filter_map(|m| self.at(*m))
    }

    pub fn save(&self) -> Tag {
        let mut l = Compound::new();
        for (m, name) in SAVED {
            let Some(x) = self.mem.iter().find(|x| x.key == m) else { continue };
            let v = match &x.val {
                Val::At(_, p) if m == Mem::BreezeJumpTarget => Tag::IntArray(vec![p.x, p.y, p.z]),
                Val::At(d, p) => {
                    let mut c = Compound::new();
                    c.put("pos", Tag::IntArray(vec![p.x, p.y, p.z]));
                    // Without the name of the World, which may change: memories are about where one is.
                    c.put("dimension", Tag::String(d.kind.registry_name().to_string()));
                    Tag::Compound(c)
                }
                Val::Known(_, u) => crate::vanilla::entity_nbt::uuid_tag(uuid::Uuid::from_u128(*u)),
                Val::Time(t) if counts(m) => Tag::Int(*t as i32),
                Val::Time(t) => Tag::Long(*t),
                Val::Places(l) => {
                    let one = |p: &BlockPos| {
                        let mut c = Compound::new();
                        c.put("pos", Tag::IntArray(vec![p.x, p.y, p.z]));
                        c.put("dimension", Tag::String("minecraft:overworld".into()));
                        Tag::Compound(c)
                    };
                    Tag::List(l.iter().map(one).collect())
                }
                _ if tells(m) => Tag::Byte(1),
                // `Unit`
                _ => Tag::Compound(Compound::new()),
            };
            let mut c = Compound::new();
            c.put("value", v);
            if x.ttl != i64::MAX {
                c.put("ttl", Tag::Long(x.ttl));
            }
            l.put(&format!("minecraft:{name}"), Tag::Compound(c));
        }
        let mut c = Compound::new();
        c.put("memories", Tag::Compound(l));
        Tag::Compound(c)
    }

    pub fn load(&mut self, t: &Tag, here: Dimension) {
        let Some(l) = t.as_compound().and_then(|c| c.get("memories")).and_then(Tag::as_compound) else { return };
        for (m, name) in SAVED {
            let Some(c) = l.get(&format!("minecraft:{name}")).or_else(|| l.get(name)).and_then(Tag::as_compound) else { continue };
            let ttl = c.get("ttl").and_then(Tag::as_f64).map_or(i64::MAX, |v| v as i64);
            let v = match c.get("value") {
                Some(Tag::Compound(g)) if g.is_empty() => Val::Yes,
                Some(Tag::Compound(g)) => {
                    let Some(Tag::IntArray(p)) = g.get("pos") else { continue };
                    let d = g.get("dimension").and_then(Tag::as_str).and_then(DimensionKind::from_name).map(|k| here.beside(k));
                    match (d, <[i32; 3]>::try_from(&p[..])) {
                        (Some(d), Ok([x, y, z])) => Val::At(d, BlockPos::new(x, y, z)),
                        _ => continue,
                    }
                }
                v @ Some(Tag::IntArray(_)) if m == Mem::AngryAt => match crate::vanilla::entity_state::uuid_from(v) {
                    Some(u) => Val::Known(-1, u.as_u128()),
                    None => continue,
                },
                Some(Tag::IntArray(p)) if m == Mem::BreezeJumpTarget && p.len() == 3 => {
                    Val::At(here, BlockPos::new(p[0], p[1], p[2]))
                }
                Some(Tag::List(l)) => {
                    let one = |t: &Tag| match t.as_compound()?.get("pos")? {
                        Tag::IntArray(p) => <[i32; 3]>::try_from(&p[..]).ok().map(|[x, y, z]| BlockPos::new(x, y, z)),
                        _ => None,
                    };
                    Val::Places(l.iter().filter_map(one).collect())
                }
                Some(v) if tells(m) => match v.as_f64() {
                    Some(1.0) => Val::Yes,
                    _ => continue,
                },
                Some(v) => match v.as_f64() {
                    Some(t) => Val::Time(t as i64),
                    None => continue,
                },
                None => continue,
            };
            self.set_for(m, v, ttl);
        }
    }
}

pub fn brain(m: &WorldMob) -> Option<&Brain> {
    m.keep.as_ref()?.brain.as_deref()
}

pub fn brain_mut(m: &mut WorldMob) -> Option<&mut Brain> {
    m.keep.as_mut()?.brain.as_deref_mut()
}

pub fn brain_of(g: &mut TenantInner, id: i32) -> Option<&mut Brain> {
    super::index_of(g, id).and_then(|i| brain_mut(&mut g.mobs[i]))
}

// ---------------------------------------------------------------------------------------------
// Behaviors
// ---------------------------------------------------------------------------------------------

/// A point of interest that could not be reached (`AcquirePoi.JitteredLinearRetry`).
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    at: BlockPos,
    last: i64,
    next: i64,
    delay: i64,
}

/// What `SetEntityLookTarget` and `InteractWith` look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Is(&'static str),
    Player,
    Of(MobCategory),
    /// Villagers with enough to eat for a child
    Parent,
    /// Players with what piglins love in their hands
    Gold,
    Any,
}

impl Kind {
    pub fn matches(self, c: &Cx, e: &Ent) -> bool {
        let d = atomic_data::entity_def(e.kind);
        match self {
            Kind::Player => e.player,
            Kind::Gold => super::piglins::holds_gold(c, e),
            Kind::Any => true,
            Kind::Is(n) => !e.player && d.is_some_and(|d| d.name == n),
            Kind::Of(k) => !e.player && d.is_some_and(|d| d.category == k),
            Kind::Parent => !e.player && super::index_of(c.g, e.id).is_some_and(|i| v::can_breed(&c.g.mobs[i])),
        }
    }
}

#[derive(Debug, Clone)]
pub enum B {
    /// `GateBehavior`: starts the first of its behaviors that wants to, forgets things at the end.
    /// With `all`, everything that may start does.
    Gate { shuffled: bool, all: bool, exit: Mask, list: Vec<(Beh, i32)> },
    /// `TriggerGate.triggerOneShuffled`
    OneOf(Vec<(Beh, i32)>),
    DoNothing,
    Swim(f32),
    Doors { node: Option<BlockPos>, wait: i32 },
    LookSink,
    MoveSink { cooldown: i32, last: Option<BlockPos>, speed: f32, path: Option<Path> },
    WakeUp,
    HearBell,
    Schedule,
    /// `ValidateNearbyPoi`; types of points as bits
    ValidatePoi(u32, Mem),
    AcquirePoi { kinds: u32, mem: Mem, adult: bool, event: bool, next: i64, tried: Vec<Retry> },
    WantedItem(f32, f64),
    ToMemory { mem: Mem, speed: f32, close: i32, far: i32, long: i64 },
    StrollAround { mem: Mem, speed: f32, far: f64, next: i64 },
    StrollTo { mem: Mem, speed: f32, close: i32, far: f64, next: i64 },
    LookAt(Kind, f64),
    /// `SetLookAndInteract`
    Interact(Kind, f64),
    /// `InteractWith`: who, who may, what to remember
    WalkUp { who: Kind, mem: Mem, speed: f32 },
    ToLookTarget(f32, i32),
    VillageStroll { speed: f32, h: i32, v: i32 },
    AwayFrom { mem: Mem, speed: f32, dist: f64 },
    ClosestHome { speed: f32, last: i64, tried: Vec<(BlockPos, i64)> },
    IndoorWalk(f32),
    ToVillage(f32, i32),
    Sleep { next: i64 },
    JumpOnBed { speed: f32, bed: Option<BlockPos>, reach: i32, jumps: i32, wait: i32 },
    Hide { radius: i32, speed: f32, close: i32 },
    Hidden { n: i32 },
    // Villagers
    Panic,
    CalmDown,
    PoiRivals,
    FollowCustomer(f32),
    GoToJobSite(f32),
    YieldJobSite(f32),
    TakeJob,
    LoseJob,
    Work { last: i64 },
    StrollToFarm { next: i64 },
    Harvest { at: Option<BlockPos>, around: Vec<BlockPos>, next: i64, worked: i32 },
    Bonemeal { at: Option<BlockPos>, next: i64, last: i64, worked: i32 },
    ShowTrades { shown: Vec<atomic_protocol::items::ItemStack>, held: i32, cycle: i32, index: usize, time: i32 },
    Gift { wait: i32, given: bool, since: i64 },
    Tag,
    Socialize,
    Trade { give: Vec<i32> },
    MakeLove { birth: i64 },
    /// Of mobs that are no villagers
    Own(super::minds::Own),
}

pub fn move_sink() -> Beh {
    beh(B::MoveSink { cooldown: 0, last: None, speed: 0.0, path: None }).lasts(150, 250)
}

/// A behavior with what it needs to start.
#[derive(Debug, Clone)]
pub struct Beh {
    pub b: B,
    need: Mask,
    absent: Mask,
    min: i32,
    max: i32,
    on: bool,
    end: i64,
}

pub fn beh(b: B) -> Beh {
    use Mem::*;
    let (need, absent): (&[Mem], &[Mem]) = match &b {
        B::Doors { .. } => (&[Path], &[]),
        B::LookSink => (&[LookTarget], &[]),
        B::MoveSink { .. } => (&[WalkTarget], &[Path]),
        B::HearBell => (&[HeardBell], &[]),
        B::WantedItem(..) => (&[Item], &[WalkTarget]),
        B::LookAt(..) => (&[Visible], &[LookTarget]),
        B::Interact(..) => (&[Visible], &[Interaction]),
        B::WalkUp { .. } => (&[Visible], &[WalkTarget]),
        B::ToLookTarget(..) => (&[LookTarget], &[WalkTarget]),
        B::VillageStroll { .. } | B::IndoorWalk(_) | B::ToVillage(..) | B::Hide { .. } => (&[], &[WalkTarget]),
        B::ClosestHome { .. } => (&[], &[WalkTarget, Home]),
        B::Sleep { .. } => (&[Home], &[]),
        B::JumpOnBed { .. } => (&[Bed], &[WalkTarget]),
        B::Hidden { .. } => (&[Hiding, HeardBell], &[]),
        B::PoiRivals => (&[JobSite, Living], &[]),
        B::GoToJobSite(_) | B::TakeJob => (&[PotentialJobSite], &[]),
        B::YieldJobSite(_) => (&[PotentialJobSite, Living], &[JobSite]),
        B::LoseJob => (&[], &[JobSite]),
        B::Work { .. } => (&[JobSite], &[]),
        B::StrollToFarm { .. } => (&[SecondaryJobSite, JobSite], &[]),
        B::Harvest { .. } => (&[SecondaryJobSite], &[LookTarget, WalkTarget]),
        B::Bonemeal { .. } => (&[], &[LookTarget, WalkTarget]),
        B::ShowTrades { .. } => (&[Interaction], &[]),
        B::Gift { .. } => (&[Player], &[]),
        B::Tag => (&[Babies], &[WalkTarget]),
        B::Socialize => (&[Meeting, Visible], &[Interaction]),
        B::Trade { .. } => (&[Interaction, Visible], &[]),
        B::MakeLove { .. } => (&[Breed, Visible], &[]),
        B::Own(o) => super::minds::wants(o),
        _ => (&[], &[]),
    };
    let (mut need, mut absent) = (bits(need), bits(absent));
    match &b {
        B::ValidatePoi(_, m) | B::StrollAround { mem: m, .. } | B::StrollTo { mem: m, .. } | B::AwayFrom { mem: m, .. } => need |= bit(*m),
        B::ToMemory { mem, .. } => {
            need |= bit(*mem);
            absent |= bit(WalkTarget);
        }
        B::AcquirePoi { mem: PotentialJobSite, .. } => absent |= bit(PotentialJobSite) | bit(JobSite),
        B::AcquirePoi { mem, .. } => absent |= bit(*mem),
        B::Own(super::minds::Own::GoToTarget { mem, .. } | super::minds::Own::Avoid { mem, .. }) => need |= bit(*mem),
        B::Own(super::minds::Own::Copy { from, to, .. }) => {
            need |= bit(*from);
            absent |= bit(*to);
        }
        _ => {}
    }
    Beh { b, need, absent, min: 60, max: 60, on: false, end: 0 }
}

impl Beh {
    /// How long it lasts at least and at most.
    pub fn lasts(self, min: i32, max: i32) -> Self {
        Beh { min, max, ..self }
    }
    pub fn without(self, m: Mem) -> Self {
        Beh { absent: self.absent | bit(m), ..self }
    }
}

/// `RunOne`
pub fn run_one(list: Vec<(Beh, i32)>) -> Beh {
    beh(B::Gate { shuffled: true, all: false, exit: 0, list })
}

/// A `GateBehavior` that is `ORDERED` and tries everything.
pub fn try_all(list: Vec<(Beh, i32)>) -> Beh {
    beh(B::Gate { shuffled: false, all: true, exit: 0, list })
}

/// Turn a list into the order `ShufflingList` gives it.
fn shuffle(c: &mut Cx, l: &mut [(Beh, i32)]) {
    let mut keyed: Vec<f64> = l.iter().map(|x| -(c.rng().f32() as f64).powf(1.0 / x.1 as f64)).collect();
    for i in 1..l.len() {
        let mut j = i;
        while j > 0 && keyed[j - 1] > keyed[j] {
            keyed.swap(j - 1, j);
            l.swap(j - 1, j);
            j -= 1;
        }
    }
}

fn try_start(c: &mut Cx, b: &mut Beh) -> bool {
    let has = c.br().has;
    if has & b.need != b.need || has & b.absent != 0 {
        return false;
    }
    let now = c.now as i64;
    match &mut b.b {
        B::Gate { shuffled, all, list, .. } => {
            b.on = true;
            if *shuffled {
                shuffle(c, list);
            }
            for (x, _) in list.iter_mut().filter(|x| !x.0.on) {
                if try_start(c, x) && !*all || !c.alive() {
                    break;
                }
            }
            return true;
        }
        B::OneOf(list) => {
            shuffle(c, list);
            for (x, _) in list.iter_mut() {
                if try_start(c, x) || !c.alive() {
                    break;
                }
            }
            return true;
        }
        _ => {}
    }
    if let Some(r) = shot(c, &mut b.b) {
        return r;
    }
    if !can_start(c, &mut b.b) {
        return false;
    }
    b.on = true;
    b.end = now + b.min as i64 + c.rng().int(b.max + 1 - b.min) as i64;
    start(c, &mut b.b);
    true
}

fn tick_or_stop(c: &mut Cx, b: &mut Beh) {
    if let B::Gate { list, .. } = &mut b.b {
        for (x, _) in list.iter_mut().filter(|x| x.0.on) {
            tick_or_stop(c, x);
        }
        if !list.iter().any(|x| x.0.on) {
            do_stop(c, b);
        }
        return;
    }
    let timeless = matches!(b.b, B::FollowCustomer(_) | B::Sleep { .. } | B::JumpOnBed { .. } | B::Own(super::minds::Own::Tempted { .. }));
    if (timeless || c.now as i64 <= b.end) && goes_on(c, &mut b.b) {
        tick_one(c, &mut b.b);
    } else {
        do_stop(c, b);
    }
}

fn do_stop(c: &mut Cx, b: &mut Beh) {
    b.on = false;
    if let B::Gate { list, exit, .. } = &mut b.b {
        list.iter_mut().filter(|x| x.0.on).for_each(|x| do_stop(c, &mut x.0));
        let exit = *exit;
        let br = c.brm();
        br.has &= !exit;
        br.mem.retain(|m| exit & bit(m.key) == 0);
        return;
    }
    if let B::Own(o) = &mut b.b {
        let over = c.now as i64 > b.end;
        return super::minds::stop(c, o, over);
    }
    stop(c, &mut b.b);
}

/// `Brain.tick`
pub fn tick(c: &mut Cx) {
    if brain(c.m()).is_none() {
        return;
    }
    rebuild(c);
    // forgetOutdatedMemories
    let br = c.brm();
    let mut gone = 0;
    for m in br.mem.iter_mut().filter(|m| m.ttl != i64::MAX) {
        if m.ttl <= 0 {
            gone |= bit(m.key);
        }
        m.ttl -= 1;
    }
    if gone != 0 {
        br.has &= !gone;
        br.mem.retain(|m| gone & bit(m.key) == 0);
    }
    for k in 0..c.br().sensors.len() {
        let s = &mut c.brm().sensors[k];
        s.1 -= 1;
        if s.1 <= 0 {
            s.1 = s.0.rate();
            let s = s.0;
            sense(c, s);
        }
    }
    let mut list = std::mem::take(&mut c.brm().list);
    let changed = |c: &mut Cx| !c.alive() || brain(c.m()).is_none() || c.br().made_for != Some(v::made_for(c.m()));
    for s in list.iter_mut() {
        let active = s.act == Activity::Core || s.act == c.br().active;
        if active && !s.b.on && try_start(c, &mut s.b) && changed(c) {
            break;
        }
    }
    if !c.alive() {
        return;
    }
    if !changed(c) {
        for s in list.iter_mut().filter(|s| s.b.on) {
            tick_or_stop(c, &mut s.b);
            if !c.alive() {
                return;
            }
        }
    }
    c.brm().list = list;
    rebuild(c);
}

/// `Villager.refreshBrain`: it grew up or has another job.
fn rebuild(c: &mut Cx) {
    let key = v::made_for(c.m());
    if c.br().made_for == Some(key) {
        return;
    }
    stop_all(c);
    if c.br().sensors.is_empty() {
        let mut r = c.rng().clone();
        let name = c.name();
        let l = if super::minds::has_mind(name) { super::minds::sensors(name) } else { v::SENSORS };
        c.brm().sense(l, |n| r.int(n));
        *c.rng() = r;
        // Whatever it holds has to be known as taken.
        let dim = c.dim;
        for (_, p) in c.br().held().filter(|h| h.0 == dim).collect::<Vec<_>>() {
            c.index_pois(p, 0);
        }
    }
    let own = super::minds::has_mind(c.name());
    let i = c.i;
    let Some(mut b) = c.g.mobs[i].keep.as_mut().and_then(|k| k.brain.take()) else { return };
    b.made_for = Some(key);
    b.needs.clear();
    b.last_schedule = -9999;
    if own {
        super::minds::fill(&mut b, c.m());
    } else {
        v::fill(&mut b, key);
    }
    b.list.sort_by_key(|s| s.prio);
    b.enter(Activity::Idle);
    if let Some(k) = c.g.mobs[i].keep.as_mut() {
        k.brain = Some(b);
    }
    if own {
        return;
    }
    let day = c.g.day_time(c.dim);
    let now = c.now as i64;
    c.brm().by_schedule(day, now);
}

/// `Brain.stopAll`
pub fn stop_all(c: &mut Cx) {
    let mut list = std::mem::take(&mut c.brm().list);
    list.iter_mut().filter(|s| s.b.on).for_each(|s| do_stop(c, &mut s.b));
}

// ---------------------------------------------------------------------------------------------
// Sensors
// ---------------------------------------------------------------------------------------------

fn sense(c: &mut Cx, s: Sensor) {
    match s {
        Sensor::Living => {
            let r = c.follow_range();
            let mut l: Vec<(f64, i32)> = c.living_within(r, r).into_iter().map(|e| (c.dist2_to(&e), e.id)).collect();
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
            let br = c.brm();
            br.sight.clear();
            br.set(Mem::Living, Val::Crowd(l.into_iter().map(|e| e.1).collect()));
            br.set(Mem::Visible, Val::Yes);
        }
        Sensor::Players => {
            let r = c.follow_range();
            let all: Vec<Ent> = c.players().filter(|p| !p.spectator() && c.dist2_to(p) < r * r).collect();
            let p = c.pos();
            let near = c.nearest_of(all, PEACEFUL.range(r), p, super::goals::Pred::Any);
            c.brm().put(Mem::Player, near.map(|e| Val::Who(e.id)));
            if super::piglins::is_one(c.name()) {
                super::piglins::sense_players(c);
            } else if c.name() == "creaking" {
                super::creaking::sense_players(c);
            }
        }
        Sensor::Items => {
            let b = c.bb();
            let p = c.pos();
            let near = |a: f64, b: f64, by: f64, half: f64, v: f64| v + half > a - by && v - half < b + by;
            let mut l: Vec<(f64, i32, [f64; 3])> = c
                .g
                .dropped_items
                .iter()
                .filter(|i| i.dimension == c.dim)
                .filter(|i| {
                    near(b.min[0], b.max[0], 32.0, 0.125, i.x)
                        && near(b.min[2], b.max[2], 32.0, 0.125, i.z)
                        && i.y + 0.25 > b.min[1] - 16.0
                        && i.y < b.max[1] + 16.0
                })
                .map(|i| ((i.x - p[0]).powi(2) + (i.y - p[1]).powi(2) + (i.z - p[2]).powi(2), i.entity_id, [i.x, i.y + ITEM_EYE, i.z]))
                .filter(|i| i.0 < 1024.0)
                .collect();
            l.retain(|x| c.g.dropped_items.iter().find(|i| i.entity_id == x.1).is_some_and(|i| super::life::wants(c.m(), &i.item)));
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
            let eye = [p[0], c.eye_y(), p[2]];
            let found = l.into_iter().find(|i| atomic_world::physics::clip_blocks(c.w(), eye, i.2).is_none());
            c.brm().put(Mem::Item, found.map(|i| Val::Who(i.1)));
        }
        Sensor::Attackable if c.name() == "warden" => super::warden::sense_attackable(c),
        Sensor::Attackable if c.name() == "breeze" => super::breeze::sense(c),
        Sensor::Attackable => super::beasts::sense_attackable(c),
        Sensor::Tempting => super::beasts::sense_tempting(c),
        Sensor::Adult => super::beasts::sense_adult(c),
        Sensor::Scare => super::beasts::sense_danger(c),
        Sensor::Piglins | Sensor::Brutes | Sensor::Hoglins => super::piglins::sense(c, s),
        Sensor::InWater => {
            let wet = c.ai().in_water;
            c.brm().put(Mem::InWater, wet.then_some(Val::Yes));
        }
        Sensor::Bed => {
            if !c.m().is_baby {
                return;
            }
            let at = c.block();
            c.index_pois(at, 48);
            let beds: Vec<BlockPos> = c.w().pois_near(at, 48, Occupancy::Any, |k| k == poi::HOME).iter().take(4).map(|p| p.pos).collect();
            if let Some(p) = c.path_to(&beds, 1).filter(|p| p.reached) {
                let dim = c.dim;
                c.brm().set(Mem::Bed, Val::At(dim, p.target));
            }
        }
        Sensor::HurtBy => {
            let now = c.now;
            // getLastDamageSource is forgotten after two seconds.
            let hurt = c.m().last_damage.is_some_and(|(_, t)| now.saturating_sub(t) <= 40);
            let by = c.m().last_hurt_by.filter(|(_, t)| hurt && c.m().last_damage.is_some_and(|d| d.1 == *t)).map(|b| b.0);
            let br = c.brm();
            br.put(Mem::HurtBy, hurt.then_some(Val::Yes));
            if let Some(b) = by {
                br.set(Mem::HurtByEntity, Val::Who(b));
            }
            let gone = c.br().who(Mem::HurtByEntity).is_some_and(|i| !c.ent(i).is_some_and(|e| e.alive));
            if gone {
                c.brm().erase(Mem::HurtByEntity);
            }
        }
        Sensor::Hostiles => {
            let e = c.closest(|c, e| {
                let n = if e.player { "" } else { atomic_data::entity_def(e.kind).map_or("", |d| d.name) };
                let far = match n {
                    "drowned" | "husk" | "vex" | "zombie" | "zombie_villager" => 8.0,
                    "evoker" | "illusioner" | "ravager" => 12.0,
                    "pillager" => 15.0,
                    "vindicator" | "zoglin" => 10.0,
                    _ => return false,
                };
                c.dist2_to(e) <= far * far
            });
            c.brm().put(Mem::Hostile, e.map(|e| Val::Who(e.id)));
        }
        Sensor::Babies => {
            let l = c.br().crowd(Mem::Living).to_vec();
            let babies = l.into_iter().filter_map(|i| c.ent(i)).filter(|e| e.baby && Kind::Is("villager").matches(c, e)).collect::<Vec<_>>();
            let seen = babies.into_iter().filter(|e| c.visible(e)).map(|e| e.id).collect();
            c.brm().set(Mem::Babies, Val::Crowd(seen));
        }
        Sensor::Secondary => {
            let l = if v::is_farmer(c.m()) { c.blocks_near(4, 2, |st| is_instance(st, BlockClass::FarmBlock)) } else { Vec::new() };
            c.brm().set(Mem::SecondaryJobSite, Val::Places(l));
        }
        Sensor::Golem => {
            let near = c.br().crowd(Mem::Living).iter().any(|i| c.ent(*i).is_some_and(|e| Kind::Is("iron_golem").matches(c, &e)));
            if near {
                golem_seen(c.brm());
            }
        }
    }
}

/// `GolemSensor.golemDetected`
pub fn golem_seen(b: &mut Brain) {
    b.set_for(Mem::Golem, Val::Yes, 599);
}

/// Eye height of an item on the ground.
const ITEM_EYE: f64 = 0.2125;

pub fn center(p: BlockPos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

pub fn bottom(p: BlockPos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

pub fn manhattan(a: BlockPos, b: BlockPos) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs()
}

fn block_of(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

pub fn is_bed(st: u16) -> bool {
    tagged(st, "beds")
}

fn occupied(st: u16) -> bool {
    is_bed(st) && get_property(st, "occupied") == Some("true")
}

impl Cx<'_> {
    pub fn br(&self) -> &Brain {
        brain(self.m()).expect("a mob with a brain")
    }
    pub fn brm(&mut self) -> &mut Brain {
        brain_mut(self.mm()).expect("a mob with a brain")
    }

    /// `pos.closerToCenterThan(position(), d)`
    pub fn near(&self, p: BlockPos, d: f64) -> bool {
        self.dist2(center(p)) < d * d
    }

    fn living_within(&self, h: f64, v: f64) -> Vec<Ent> {
        self.around(super::goals::Class::Living, h, v)
    }

    /// `NearestVisibleLivingEntities.contains(entity)`, for one that is around.
    pub fn visible(&mut self, e: &Ent) -> bool {
        if let Some(s) = self.br().sight.iter().find(|s| s.0 == e.id) {
            return s.1;
        }
        let r = self.follow_range();
        let s = self.test(PEACEFUL.range(r), e);
        self.brm().sight.push((e.id, s));
        s
    }

    /// `BehaviorUtils.entityIsVisible`
    pub fn aware_of(&mut self, id: i32) -> bool {
        self.br().crowd(Mem::Living).contains(&id) && self.ent(id).is_some_and(|e| self.visible(&e))
    }

    /// `NearestVisibleLivingEntities.findClosest`
    pub fn closest(&mut self, f: impl Fn(&Self, &Ent) -> bool) -> Option<Ent> {
        for k in 0..self.br().crowd(Mem::Living).len() {
            let id = self.br().crowd(Mem::Living)[k];
            let Some(e) = self.ent(id) else { continue };
            if f(self, &e) && self.visible(&e) {
                return Some(e);
            }
        }
        None
    }

    pub fn blocks_near(&self, h: i32, v: i32, f: impl Fn(u16) -> bool) -> Vec<BlockPos> {
        let b = self.block();
        let mut out = Vec::new();
        for x in -h..=h {
            for y in -v..=v {
                for z in -h..=h {
                    let p = BlockPos::new(b.x + x, b.y + y, b.z + z);
                    if f(self.state(p)) {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    /// Know the points of interest around `at`, and who holds them.
    pub fn index_pois(&mut self, at: BlockPos, radius: i32) {
        self.rt.know_pois(self.g, self.dim, at, radius);
    }
}

/// Every place somebody with a brain holds.
pub fn held_by_all(g: &TenantInner, dim: Dimension) -> impl Iterator<Item = BlockPos> + '_ {
    g.mobs.iter().filter_map(brain).flat_map(Brain::held).filter(move |h| h.0 == dim).map(|h| h.1)
}

impl Cx<'_> {
    pub fn poi_at(&mut self, p: BlockPos) -> Option<poi::Poi> {
        self.index_pois(p, 0);
        self.w().poi(p)
    }

    /// `Villager.releasePoi`
    pub fn release(&mut self, m: Mem) {
        if let Some((d, p)) = self.br().at(m) {
            if let Some(k) = self.poi_at(p).filter(|_| d == self.dim) {
                if v::holds(self.m(), m) >> k.kind & 1 != 0 {
                    self.g.world_for_mut(d).release_poi(p);
                }
            }
        }
    }

    /// Where a tracked thing is: `currentPosition` and `currentBlockPosition`.
    pub fn spot(&self, s: Spot) -> Option<([f64; 3], BlockPos)> {
        match s {
            Spot::Block(p) => Some((center(p), p)),
            Spot::Ent(id, eyes) => {
                let (p, eye) = match self.ent(id) {
                    Some(e) => (e.pos(), e.eye),
                    None => {
                        let i = self.g.dropped_items.iter().find(|i| i.entity_id == id && i.dimension == self.dim)?;
                        ([i.x, i.y, i.z], ITEM_EYE)
                    }
                };
                Some(([p[0], p[1] + if eyes { eye } else { 0.0 }, p[2]], block_of(p)))
            }
        }
    }

    fn arrived(&self, w: &Walk) -> bool {
        self.spot(w.to).is_none_or(|s| manhattan(s.1, self.block()) <= w.close)
    }

    /// `BehaviorUtils.throwItem`
    pub fn throw(&mut self, s: atomic_protocol::items::ItemStack, to: [f64; 3]) {
        if s.is_empty() {
            return;
        }
        let p = self.pos();
        let y = self.eye_y() - 0.3f32 as f64;
        self.rt.spawn_dropped_item_locked(self.g, self.dim, s, p[0], y, p[2]);
        let d = [to[0] - p[0], to[1] - p[1], to[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let k = if len < 1.0e-5 { 0.0 } else { 0.3f32 as f64 / len };
        if let Some(i) = self.g.dropped_items.last_mut() {
            (i.vx, i.vy, i.vz) = (d[0] * k, d[1] * k, d[2] * k);
        }
    }

    /// `playSound(null, entity, sound, NEUTRAL, ...)`
    pub fn neutral_sound(&mut self, name: &str, volume: f32, pitch: f32) {
        let p = self.pos();
        self.g.play_sound_of(self.id, self.dim, (p[0], p[1], p[2]), name, 6, volume, pitch, self.rt.compression());
    }

    /// `makeSound`
    pub fn say(&mut self, name: &str) {
        let (v, p) = (super::sounds::volume(self.m()), super::sounds::voice_pitch(self));
        self.sound(name, v, p);
    }

    /// `WalkNodeEvaluator.getPathTypeStatic`
    pub fn path_type(&self, p: BlockPos) -> super::path::PathType {
        super::path::static_type(self.w(), p)
    }

    /// `BehaviorUtils.lockGazeAndWalkToEachOther`
    pub fn meet(&mut self, id: i32, speed: f32, close: i32) {
        let me = self.id;
        let b = self.brm();
        b.look_to(Spot::Ent(id, true));
        b.walk_to(Spot::Ent(id, true), speed, close);
        if let Some(b) = brain_of(self.g, id) {
            b.look_to(Spot::Ent(me, true));
            b.walk_to(Spot::Ent(me, true), speed, close);
        }
    }

    /// `DoorBlock.setOpen`
    pub fn set_door(&mut self, p: BlockPos, open: bool) {
        let st = self.state(p);
        let Some(to) = with_property(st, "open", if open { "true" } else { "false" }).filter(|to| *to != st) else { return };
        self.set_block(p, to, 10);
        let name = atomic_world::vredstone::set_sound(st, open);
        let pitch = self.rng().f32() * 0.1 + 0.9;
        self.g.play_sound(self.dim, (p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5), &name, 4, 1.0, pitch, None, self.rt.compression());
    }

    /// `InteractWithDoor.closeDoorsThatIHaveOpenedOrPassedThrough`
    fn close_doors(&mut self, on: [Option<BlockPos>; 2]) {
        let mut left = Vec::new();
        for p in self.br().places(Mem::Doors).to_vec() {
            if on.contains(&Some(p)) {
                left.push(p);
                continue;
            }
            let st = self.state(p);
            if !self.near(p, 3.0) || !is_door(st) || !is_open(st) || self.others_come_through(p) {
                continue;
            }
            self.set_door(p, false);
        }
        self.brm().set(Mem::Doors, Val::Places(left));
    }

    fn others_come_through(&self, p: BlockPos) -> bool {
        self.br().crowd(Mem::Living).iter().filter_map(|i| super::index_of(self.g, *i)).map(|i| &self.g.mobs[i]).any(|m| {
            m.entity_type_id == self.m().entity_type_id
                && (m.x - p.x as f64 - 0.5).powi(2) + (m.y - p.y as f64 - 0.5).powi(2) + (m.z - p.z as f64 - 0.5).powi(2) < 4.0
                && m.ai.as_ref().and_then(|a| a.nav.path.as_ref()).is_some_and(|q| {
                    let is = |i: usize| q.nodes.get(i).is_some_and(|n| BlockPos::new(n.x, n.y, n.z) == p);
                    !q.done() && q.next > 0 && (is(q.next - 1) || is(q.next))
                })
        })
    }
}

fn is_door(st: u16) -> bool {
    tagged(st, "mob_interactable_doors") && is_instance(st, BlockClass::DoorBlock)
}

fn is_open(st: u16) -> bool {
    get_property(st, "open") == Some("true")
}

// ---------------------------------------------------------------------------------------------
// One-shot behaviors
// ---------------------------------------------------------------------------------------------

/// Behaviors that are over as soon as they have run; `None` for those that last.
fn shot(c: &mut Cx, b: &mut B) -> Option<bool> {
    let now = c.now as i64;
    if let B::Own(o) = b {
        return super::minds::shot(c, o);
    }
    Some(match b {
        B::WakeUp => {
            let up = c.br().active != Activity::Rest && c.m().sleeping().is_some();
            if up {
                c.rt.mob_wakes(c.g, c.i);
            }
            up
        }
        B::HearBell => {
            c.brm().enter(Activity::Hide);
            true
        }
        B::Schedule => {
            let day = c.g.day_time(c.dim);
            c.brm().by_schedule(day, now);
            true
        }
        B::Doors { node, wait } => doors(c, node, wait),
        B::ValidatePoi(kinds, m) => {
            let Some((d, p)) = c.br().at(*m) else { return Some(false) };
            if d != c.dim || !c.near(p, 16.0) || !c.w().is_ready(ChunkPos::from_block(p.x, p.z)) {
                return Some(false);
            }
            if !c.poi_at(p).is_some_and(|k| *kinds >> k.kind & 1 != 0) {
                c.brm().erase(*m);
            } else if occupied(c.state(p)) && c.m().sleeping().is_none() {
                c.brm().erase(*m);
                let asleep = c.g.mobs.iter().any(|o| o.sleeping() == Some(p) && o.def().name == "villager");
                if !asleep {
                    let dim = c.dim;
                    c.g.world_for_mut(dim).release_poi(p);
                }
            }
            true
        }
        B::AcquirePoi { kinds, mem, adult, event, next, tried } => {
            if *adult && c.m().is_baby {
                return Some(false);
            }
            if *next == 0 {
                *next = now + c.rng().int(20) as i64;
                return Some(false);
            }
            if now < *next {
                return Some(false);
            }
            *next = now + 20 + c.rng().int(20) as i64;
            tried.retain(|r| now - r.last < 400);
            let at = c.block();
            c.index_pois(at, 48);
            let k = *kinds;
            let mut found = Vec::new();
            for p in c.w().pois_near(at, 48, Occupancy::HasSpace, |t| k >> t & 1 != 0) {
                match tried.iter_mut().find(|r| r.at == p.pos) {
                    Some(r) if now < r.next => continue,
                    Some(r) => attempt(c, r, now),
                    None => {}
                }
                found.push(p);
                if found.len() == 5 {
                    break;
                }
            }
            if k == 1 << poi::HOME {
                found.retain(|p| is_bed(c.state(p.pos)) && !occupied(c.state(p.pos)));
            }
            let range = found.iter().map(|p| poi::valid_range(p.kind)).max().unwrap_or(1);
            let to: Vec<BlockPos> = found.iter().map(|p| p.pos).collect();
            match c.path_to(&to, range).filter(|p| p.reached) {
                Some(p) => {
                    let (dim, t) = (c.dim, p.target);
                    c.g.world_for_mut(dim).take_poi(t);
                    c.brm().set(*mem, Val::At(dim, t));
                    if *event {
                        c.event(14);
                    }
                    tried.clear();
                }
                None => {
                    for p in to {
                        if !tried.iter().any(|r| r.at == p) {
                            let mut r = Retry { at: p, last: 0, next: 0, delay: 0 };
                            attempt(c, &mut r, now);
                            tried.push(r);
                        }
                    }
                }
            }
            true
        }
        B::WantedItem(speed, far) => {
            let Some(id) = c.br().who(Mem::Item) else { return Some(false) };
            let Some(i) = c.g.dropped_items.iter().find(|i| i.entity_id == id) else { return Some(false) };
            if c.m().sleeping().is_some() || !c.m().picks_up() || c.dist2([i.x, i.y, i.z]) >= *far * *far {
                return Some(false);
            }
            let b = c.brm();
            b.look_to(Spot::Ent(id, true));
            b.walk_to(Spot::Ent(id, false), *speed, 0);
            true
        }
        B::ToMemory { mem, speed, close, far, long } => {
            let Some((d, p)) = c.br().at(*mem) else { return Some(false) };
            let since = c.br().time(Mem::CantReachSince);
            if d != c.dim || since.is_some_and(|t| now - t > *long) {
                c.release(*mem);
                let b = c.brm();
                b.erase(*mem);
                b.set(Mem::CantReachSince, Val::Time(now));
                return Some(true);
            }
            let away = manhattan(p, c.block());
            if away > *far {
                let mut to = None;
                for n in 1.. {
                    to = c.random_pos_towards(15, 7, bottom(p), std::f64::consts::FRAC_PI_2).or(to);
                    if to.is_some_and(|t| manhattan(block_of(t), c.block()) <= *far) {
                        break;
                    }
                    if n == 1000 {
                        c.release(*mem);
                        let b = c.brm();
                        b.erase(*mem);
                        b.set(Mem::CantReachSince, Val::Time(now));
                        return Some(true);
                    }
                }
                if let Some(t) = to {
                    c.brm().walk_to(Spot::Block(block_of(t)), *speed, *close);
                }
            } else if away > *close {
                c.brm().walk_to(Spot::Block(p), *speed, *close);
            }
            true
        }
        B::StrollAround { mem, speed, far, next } => {
            let Some((d, p)) = c.br().at(*mem) else { return Some(false) };
            if d != c.dim || !c.near(p, *far) {
                return Some(false);
            }
            if now > *next {
                let to = c.land_pos(8, 6);
                c.walk_or_forget(to, *speed, 1);
                *next = now + 180;
            }
            true
        }
        B::StrollTo { mem, speed, close, far, next } => {
            let Some((d, p)) = c.br().at(*mem) else { return Some(false) };
            if d != c.dim || !c.near(p, *far) {
                return Some(false);
            }
            if now > *next {
                c.brm().walk_to(Spot::Block(p), *speed, *close);
                *next = now + 80;
            }
            true
        }
        B::LookAt(kind, far) => {
            let (k, d2) = (*kind, *far * *far);
            let rider = c.m().rider;
            match c.closest(|c, e| k.matches(c, e) && c.dist2_to(e) <= d2 && rider != Some(e.id)) {
                Some(e) => {
                    c.brm().look_to(Spot::Ent(e.id, true));
                    true
                }
                None => false,
            }
        }
        B::Interact(kind, far) => {
            let (k, d2) = (*kind, *far * *far);
            match c.closest(|c, e| k.matches(c, e) && c.dist2_to(e) <= d2) {
                Some(e) => {
                    let b = c.brm();
                    b.set(Mem::Interaction, Val::Who(e.id));
                    b.look_to(Spot::Ent(e.id, true));
                    true
                }
                None => false,
            }
        }
        B::WalkUp { who, mem, speed } => {
            let k = *who;
            if k == Kind::Parent && !v::can_breed(c.m()) || c.closest(|c, e| k.matches(c, e)).is_none() {
                return Some(false);
            }
            if let Some(e) = c.closest(|c, e| c.dist2_to(e) <= 64.0 && k.matches(c, e)) {
                let b = c.brm();
                b.set(*mem, Val::Who(e.id));
                b.look_to(Spot::Ent(e.id, true));
                b.walk_to(Spot::Ent(e.id, false), *speed, 2);
            }
            true
        }
        B::ToLookTarget(speed, close) => {
            let Some(s) = c.br().look() else { return Some(false) };
            c.brm().walk_to(s, *speed, *close);
            true
        }
        B::VillageStroll { speed, h, v } => {
            let at = c.block();
            let to = if c.is_village(at) {
                c.land_pos(*h, *v)
            } else {
                match c.w().closest_village_section(at, 2) {
                    Some(p) => c.random_pos_towards(*h, *v, bottom(p), std::f64::consts::FRAC_PI_2),
                    None => c.land_pos(*h, *v),
                }
            };
            c.walk_or_forget(to, *speed, 0);
            true
        }
        B::AwayFrom { mem, speed, dist } => {
            let from = c.br().who(*mem).and_then(|i| c.ent(i));
            let Some(e) = from.filter(|_| !c.br().has(Mem::WalkTarget)) else { return Some(false) };
            if c.dist2_to(&e) >= *dist * *dist {
                return Some(false);
            }
            for _ in 0..10 {
                let p = c.pos();
                if let Some(t) = c.land_pos_dir(16, 7, p[0] - e.x, p[2] - e.z) {
                    c.brm().walk_to(Spot::Block(block_of(t)), *speed, 0);
                    break;
                }
            }
            true
        }
        B::ClosestHome { speed, last, tried } => {
            if now - *last < 20 {
                return Some(false);
            }
            let at = c.block();
            c.index_pois(at, 48);
            let beds = c.w().pois_near(at, 48, Occupancy::Any, |k| k == poi::HOME);
            let far = |p: BlockPos| (p.x - at.x).pow(2) + (p.y - at.y).pow(2) + (p.z - at.z).pow(2) > 4;
            if !beds.first().is_some_and(|b| far(b.pos)) {
                return Some(false);
            }
            *last = now + c.rng().int(20) as i64;
            let mut to = Vec::new();
            let mut n = 0;
            for b in beds {
                if tried.iter().any(|t| t.0 == b.pos) {
                    continue;
                }
                n += 1;
                if n >= 5 {
                    break;
                }
                tried.push((b.pos, *last + 40));
                to.push(b.pos);
            }
            match c.path_to(&to, 1).filter(|p| p.reached) {
                Some(p) => c.brm().walk_to(Spot::Block(p.target), *speed, 1),
                None if n < 5 => tried.retain(|t| t.1 >= *last),
                None => {}
            }
            true
        }
        B::IndoorWalk(speed) => {
            let at = c.block();
            if c.sky(at) {
                return Some(false);
            }
            let mut l = c.blocks_near(1, 1, |_| true);
            for i in (1..l.len()).rev() {
                let j = c.rng().int(i as i32 + 1) as usize;
                l.swap(i, j);
            }
            let free = !super::living::blocked(c);
            let to = l.into_iter().find(|p| !c.sky(*p) && free && atomic_data::state_props::face_sturdy(c.state(*p), 1));
            if let Some(p) = to {
                c.brm().walk_to(Spot::Block(p), *speed, 0);
            }
            true
        }
        B::ToVillage(speed, close) => {
            let at = c.block();
            if c.is_village(at) {
                return Some(false);
            }
            let here = c.w().sections_to_village(at);
            let mut to = None;
            for _ in 0..5 {
                let Some(p) = c.land_pos_by(15, 7, |c, p| -c.w().sections_to_village(p) as f64) else { continue };
                let n = c.w().sections_to_village(block_of(p));
                if n < here {
                    to = Some(p);
                    break;
                }
                if n == here {
                    to = Some(p);
                }
            }
            if let Some(p) = to {
                c.brm().walk_to(Spot::Block(block_of(p)), *speed, *close);
            }
            true
        }
        B::Hide { radius, speed, close } => {
            let at = c.block();
            c.index_pois(at, *radius);
            let near = c.w().pois_near(at, *close + 1, Occupancy::Any, |k| k == poi::HOME).first().map(|p| p.pos).filter(|p| c.near(*p, *close as f64));
            let to = near.or_else(|| {
                let l = c.w().pois_near(at, *radius, Occupancy::Any, |k| k == poi::HOME);
                (!l.is_empty()).then(|| l[c.rng().int(l.len() as i32) as usize].pos)
            });
            if let Some(p) = to.or(c.br().at(Mem::Home).map(|h| h.1)) {
                let dim = c.dim;
                let there = c.near(p, *close as f64);
                let b = c.brm();
                b.erase_all(&[Mem::Path, Mem::LookTarget, Mem::Breed, Mem::Interaction]);
                b.set(Mem::Hiding, Val::At(dim, p));
                if !there {
                    b.walk_to(Spot::Block(p), *speed, *close);
                }
            }
            true
        }
        B::Hidden { n } => {
            let heard = c.br().time(Mem::HeardBell).unwrap_or(0);
            if *n <= 300 && heard + 300 > now {
                let at = c.br().at(Mem::Hiding).map(|h| h.1);
                let b = c.block();
                if at.is_some_and(|p| (p.x - b.x).pow(2) + (p.y - b.y).pow(2) + (p.z - b.z).pow(2) < 9) {
                    *n += 1;
                }
            } else {
                let day = c.g.day_time(c.dim);
                let b = c.brm();
                b.erase_all(&[Mem::HeardBell, Mem::Hiding]);
                b.by_schedule(day, now);
                *n = 0;
            }
            true
        }
        _ => return v::shot(c, b),
    })
}

/// `JitteredLinearRetry.markAttempt`
fn attempt(c: &mut Cx, r: &mut Retry, now: i64) {
    r.last = now;
    r.delay = (r.delay + c.rng().int(40) as i64 + 40).min(400);
    r.next = now + r.delay;
}

impl Cx<'_> {
    pub fn walk_or_forget(&mut self, to: Option<[f64; 3]>, speed: f32, close: i32) {
        match to {
            Some(t) => self.brm().walk_to(Spot::Block(block_of(t)), speed, close),
            None => self.brm().erase(Mem::WalkTarget),
        }
    }

    /// `ServerLevel.isVillage`
    pub fn is_village(&mut self, p: BlockPos) -> bool {
        self.w().is_village(p)
    }
}

fn doors(c: &mut Cx, node: &mut Option<BlockPos>, wait: &mut i32) -> bool {
    let Some((prev, next)) = c.ai().nav.path.as_ref().filter(|p| p.next > 0 && !p.done()).map(|p| {
        let at = |i: usize| BlockPos::new(p.nodes[i].x, p.nodes[i].y, p.nodes[i].z);
        (at(p.next - 1), at(p.next))
    }) else {
        return false;
    };
    if *node == Some(next) {
        *wait = 20;
    } else {
        *wait -= 1;
        if *wait > 0 {
            return false;
        }
    }
    *node = Some(next);
    let remember = |c: &mut Cx, p: BlockPos| {
        let mut l = c.br().places(Mem::Doors).to_vec();
        if !l.contains(&p) {
            l.push(p);
            c.brm().set(Mem::Doors, Val::Places(l));
        }
    };
    let st = c.state(prev);
    if is_door(st) {
        if !is_open(st) {
            c.set_door(prev, true);
        }
        remember(c, prev);
    }
    let st = c.state(next);
    if is_door(st) && !is_open(st) {
        c.set_door(next, true);
        remember(c, next);
    }
    if c.br().has(Mem::Doors) {
        c.close_doors([Some(prev), Some(next)]);
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Lasting behaviors
// ---------------------------------------------------------------------------------------------

pub fn should_swim(c: &Cx) -> bool {
    let a = c.ai();
    a.in_water && a.water_h > super::living::jump_threshold(c) || a.in_lava
}

/// `checkExtraStartConditions`
fn can_start(c: &mut Cx, b: &mut B) -> bool {
    match b {
        B::DoNothing | B::LookSink => true,
        B::Swim(_) => should_swim(c),
        B::MoveSink { .. } if super::beasts::scared(c.m()) => false,
        B::MoveSink { cooldown, .. } if *cooldown > 0 => {
            *cooldown -= 1;
            false
        }
        B::MoveSink { last, speed, path, .. } => {
            let Some(w) = c.br().walk() else { return false };
            let there = c.arrived(&w);
            if !there && find_way(c, &w, speed, path) {
                *last = c.spot(w.to).map(|s| s.1);
                return true;
            }
            let b = c.brm();
            b.erase(Mem::WalkTarget);
            if there {
                b.erase(Mem::CantReachSince);
            }
            false
        }
        B::Sleep { .. } => {
            if c.m().vehicle.is_some() {
                return false;
            }
            let Some((d, p)) = c.br().at(Mem::Home).filter(|h| h.0 == c.dim) else { return false };
            let since = c.br().time(Mem::LastWoken).map_or(0, |t| c.now as i64 - t);
            if since > 0 && since < 100 || !c.w().is_ready(ChunkPos::from_block(p.x, p.z)) {
                return false;
            }
            let _ = d;
            let st = c.state(p);
            c.near(p, 2.0) && is_bed(st) && !occupied(st)
        }
        B::JumpOnBed { .. } => c.m().is_baby,
        B::Own(o) => super::minds::can_start(c, o),
        _ => v::can_start(c, b),
    }
}

/// `MoveToTargetSink.tryComputePath`
fn find_way(c: &mut Cx, w: &Walk, speed: &mut f32, path: &mut Option<Path>) -> bool {
    let Some((_, p)) = c.spot(w.to) else { return false };
    let now = c.now as i64;
    *path = c.path_to_block(p, 0);
    *speed = w.speed;
    if c.arrived(w) {
        c.brm().erase(Mem::CantReachSince);
        return false;
    }
    let b = c.brm();
    if path.as_ref().is_some_and(|p| p.reached) {
        b.erase(Mem::CantReachSince);
    } else if !b.has(Mem::CantReachSince) {
        b.set(Mem::CantReachSince, Val::Time(now));
    }
    if path.is_some() {
        return true;
    }
    if let Some(t) = c.random_pos_towards(10, 7, bottom(p), std::f64::consts::FRAC_PI_2) {
        *path = c.path_to_block(block_of(t), 0);
        return path.is_some();
    }
    false
}

fn start(c: &mut Cx, b: &mut B) {
    match b {
        B::MoveSink { speed, path, .. } => {
            c.brm().set(Mem::Path, Val::Yes);
            let (p, s) = (path.take(), *speed as f64);
            c.follow(p, s);
            if c.name() == "breeze" {
                super::breeze::slides(c, true);
            }
        }
        B::Sleep { next } => {
            if c.now as i64 > *next {
                if c.br().has(Mem::Doors) {
                    c.close_doors([None, None]);
                }
                if let Some((_, p)) = c.br().at(Mem::Home) {
                    c.rt.mob_sleeps(c.g, c.i, p);
                }
            }
        }
        B::JumpOnBed { speed, bed, reach, jumps, wait } => {
            if let Some((_, p)) = c.br().at(Mem::Bed) {
                *bed = Some(p);
                *reach = 100;
                *jumps = 3 + c.rng().int(4);
                *wait = 0;
                c.brm().walk_to(Spot::Block(p), *speed, 0);
            }
        }
        B::Own(o) => super::minds::start(c, o),
        _ => v::start(c, b),
    }
}

fn on_bed(c: &Cx) -> bool {
    let p = c.block();
    is_bed(c.state(p)) || is_bed(c.state(BlockPos::new(p.x, p.y - 1, p.z)))
}

/// `canStillUse`
fn goes_on(c: &mut Cx, b: &mut B) -> bool {
    match b {
        B::DoNothing => true,
        B::Swim(_) => should_swim(c),
        B::LookSink => match c.br().look() {
            Some(Spot::Block(_)) => true,
            Some(Spot::Ent(id, _)) => match c.ent(id) {
                Some(e) => e.alive && c.aware_of(id),
                None => c.g.dropped_items.iter().any(|i| i.entity_id == id),
            },
            None => false,
        },
        B::MoveSink { last, .. } => {
            let Some(w) = c.br().walk().filter(|_| last.is_some()) else { return false };
            let ghost = matches!(w.to, Spot::Ent(id, _) if c.ent(id).is_some_and(|e| e.spectator()));
            !c.ai().nav.done() && !c.arrived(&w) && !ghost
        }
        B::Sleep { .. } => {
            let Some((_, p)) = c.br().at(Mem::Home) else { return false };
            c.br().active == Activity::Rest && c.m().y > p.y as f64 + 0.4 && c.near(p, 1.14)
        }
        B::JumpOnBed { bed, reach, jumps, .. } => {
            let on = on_bed(c);
            c.m().is_baby && bed.is_some_and(|p| is_bed(c.state(p))) && !(!on && *reach <= 0) && !(on && *jumps <= 0)
        }
        B::Own(o) => super::minds::goes_on(c, o),
        _ => v::goes_on(c, b),
    }
}

fn tick_one(c: &mut Cx, b: &mut B) {
    match b {
        B::Swim(chance) => {
            let p = *chance;
            if c.rng().f32() < p {
                c.aim().jump = true;
            }
        }
        B::LookSink => {
            if let Some((p, _)) = c.br().look().and_then(|s| c.spot(s)) {
                let n = c.name();
                c.look_at(p, super::control::head_speed(n), super::control::max_head_pitch(n));
            }
        }
        B::MoveSink { last, speed, path, .. } => {
            let Some(w) = c.br().walk() else { return };
            let (Some(old), Some((_, at))) = (*last, c.spot(w.to)) else { return };
            let d2 = (at.x - old.x).pow(2) + (at.y - old.y).pow(2) + (at.z - old.z).pow(2);
            if d2 > 4 && find_way(c, &w, speed, path) {
                *last = Some(at);
                let (p, s) = (path.take(), *speed as f64);
                c.follow(p, s);
            }
        }
        B::JumpOnBed { reach, jumps, wait, .. } => {
            if !on_bed(c) {
                *reach -= 1;
            } else if *wait > 0 {
                *wait -= 1;
            } else if is_bed(c.state(c.block())) {
                c.aim().jump = true;
                *jumps -= 1;
                *wait = 5;
            }
        }
        B::Own(o) => super::minds::tick(c, o),
        _ => v::tick(c, b),
    }
}

fn stop(c: &mut Cx, b: &mut B) {
    match b {
        B::LookSink => c.brm().erase(Mem::LookTarget),
        B::MoveSink { cooldown, last, path, .. } => {
            if c.br().walk().is_some_and(|w| !c.arrived(&w)) && c.ai().nav.stuck {
                *cooldown = c.rng().int(40);
            }
            c.aim().nav.stop();
            c.brm().erase_all(&[Mem::WalkTarget, Mem::Path]);
            (*path, *last) = (None, None);
            if c.name() == "breeze" {
                super::breeze::slides(c, false);
            }
        }
        B::Sleep { next } => {
            if c.m().sleeping().is_some() {
                c.rt.mob_wakes(c.g, c.i);
                *next = c.now as i64 + 40;
            }
        }
        B::JumpOnBed { bed, .. } => *bed = None,
        _ => v::stop(c, b),
    }
}

// ---------------------------------------------------------------------------------------------
// Sleeping and bells
// ---------------------------------------------------------------------------------------------

impl WorldMob {
    /// `getSleepingPos`
    pub fn sleeping(&self) -> Option<BlockPos> {
        self.keep.as_ref()?.sleeping
    }
}

impl TenantRuntime {
    /// `LivingEntity.startSleeping`
    pub(crate) fn mob_sleeps(&self, g: &mut TenantInner, i: usize, p: BlockPos) {
        let (id, dim, now) = (g.mobs[i].entity_id, g.mobs[i].dimension, g.meta.world_age);
        if g.mobs[i].vehicle.is_some() {
            self.stop_riding(g, id);
        }
        let st = g.world_for_mut(dim).get_block(p);
        if let Some(to) = with_property(st, "occupied", "true").filter(|_| is_bed(st)) {
            let interner = self.interner.clone();
            self.set_state(g, dim, &interner, p, to, 3);
        }
        let m = &mut g.mobs[i];
        (m.x, m.y, m.z) = (p.x as f64 + 0.5, p.y as f64 + 0.6875, p.z as f64 + 0.5);
        (m.vx, m.vy, m.vz) = (0.0, 0.0, 0.0);
        m.keep_mut().sleeping = Some(p);
        if let Some(a) = m.ai.as_mut() {
            a.impulse = true;
        }
        if let Some(b) = brain_mut(m) {
            b.set(Mem::LastSlept, Val::Time(now));
            b.erase_all(&[Mem::WalkTarget, Mem::CantReachSince]);
        }
    }

    /// `LivingEntity.stopSleeping`
    pub(crate) fn mob_wakes(&self, g: &mut TenantInner, i: usize) {
        let Some(p) = g.mobs[i].sleeping() else { return };
        let (dim, now, yaw) = (g.mobs[i].dimension, g.meta.world_age, g.mobs[i].yaw);
        let st = g.world_for_mut(dim).get_block(p);
        if is_bed(st) {
            if let Some(to) = with_property(st, "occupied", "false") {
                let interner = self.interner.clone();
                self.set_state(g, dim, &interner, p, to, 3);
            }
            let d = crate::vanilla::entity_data::VANILLA_ENTITY_TYPES[g.mobs[i].entity_type_id as usize];
            let to = crate::vanilla::respawn::leave_bed(g.world_for_mut(dim), p, st, yaw, (d.width as f64, d.height as f64))
                .unwrap_or([p.x as f64 + 0.5, p.y as f64 + 1.1, p.z as f64 + 0.5]);
            let b = bottom(p);
            let m = &mut g.mobs[i];
            m.yaw = super::wrap_degrees(super::yaw_to(b[0] - to[0], b[2] - to[2]));
            (m.x, m.y, m.z) = (to[0], to[1], to[2]);
            if let Some(a) = m.ai.as_mut() {
                a.pitch = 0.0;
            }
        }
        let m = &mut g.mobs[i];
        m.keep_mut().sleeping = None;
        if let Some(b) = brain_mut(m) {
            b.set(Mem::LastWoken, Val::Time(now));
        }
        let id = m.entity_id;
        super::near::moved(g, id);
    }

    /// Everything with a mind among those who hear a bell knows of it.
    pub(crate) fn bell_heard(&self, g: &mut TenantInner, who: &[i32]) {
        let now = g.meta.world_age;
        for m in g.mobs.iter_mut().filter(|m| who.contains(&m.entity_id)) {
            if let Some(b) = brain_mut(m) {
                b.set(Mem::HeardBell, Val::Time(now));
            }
        }
    }
}

/// The one a memory is about, wherever it is.
pub fn someone(c: &Cx, m: Mem) -> Option<Ent> {
    c.br().who(m).and_then(|i| ent(c.g, i))
}

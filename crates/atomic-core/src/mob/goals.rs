//! `GoalSelector`, targeting conditions and the goals shared by many mobs.

use super::control::{head_speed, max_head_pitch};
use super::path::{Path, PathType};
use super::special::Special;
use super::{ent, Cx, Ent};
use crate::vanilla::attributes::attr;
use crate::vanilla::gamerules::rule;
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use std::f64::consts::FRAC_PI_2;

pub const MOVE: u8 = 1;
pub const LOOK: u8 = 2;
pub const JUMP: u8 = 4;
pub const TARGET: u8 = 8;

/// Entity classes goals look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Player,
    Mob,
    /// `Enemy` that is not a creeper (iron golems)
    EnemyNoCreeper,
    Enemy,
    Animal,
    Monster,
    Raider,
    AbstractVillager,
    AdultVillager,
    AbstractIllager,
    AbstractSkeleton,
    AbstractPiglin,
    /// Prey of untamed wolves: sheep, rabbits and foxes.
    WolfPrey,
    FoxPrey,
    SchoolingFish,
    BabyTurtle,
    ZombieNotPiglin,
    Living,
    WitherTarget,
    GuardianTarget,
    Is(&'static str),
}

fn is_raider(n: &str) -> bool {
    matches!(n, "evoker" | "illusioner" | "pillager" | "ravager" | "vindicator" | "witch")
}

pub fn is_enemy(e: &Ent) -> bool {
    !e.player && enemies(e.kind)
}

fn enemies(kind: u16) -> bool {
    atomic_data::entity_def(kind).is_some_and(|d| {
        matches!(d.category, atomic_data::MobCategory::Monster) && !matches!(d.name, "giant") || matches!(d.name, "ghast" | "phantom" | "shulker" | "slime" | "hoglin")
    })
}

impl Class {
    pub fn matches(self, e: &Ent) -> bool {
        if self == Class::Player || self == Class::Living {
            return e.player || self == Class::Living;
        }
        if e.player {
            return self == Class::GuardianTarget || self == Class::WitherTarget;
        }
        self.has(e.kind)
            && match self {
                Class::AdultVillager => !e.baby,
                Class::BabyTurtle => e.baby && !e.in_water,
                _ => true,
            }
    }

    /// Whether mobs of a kind can be in it.
    pub fn has(self, kind: u16) -> bool {
        let Some(d) = atomic_data::entity_def(kind) else { return false };
        let n = d.name;
        match self {
            Class::Player => false,
            Class::Living => true,
            Class::Mob => n != "armor_stand",
            Class::Enemy => enemies(kind),
            Class::EnemyNoCreeper => enemies(kind) && n != "creeper",
            Class::Animal => matches!(d.category, atomic_data::MobCategory::Creature) && !matches!(n, "wandering_trader" | "villager"),
            Class::Monster => enemies(kind) && !matches!(n, "ghast" | "phantom" | "shulker" | "slime" | "magma_cube" | "hoglin" | "ender_dragon"),
            Class::Raider => is_raider(n),
            Class::AbstractVillager | Class::AdultVillager => matches!(n, "villager" | "wandering_trader"),
            Class::AbstractIllager => matches!(n, "evoker" | "illusioner" | "pillager" | "vindicator"),
            Class::AbstractSkeleton => matches!(n, "skeleton" | "stray" | "wither_skeleton" | "bogged"),
            Class::AbstractPiglin => matches!(n, "piglin" | "piglin_brute"),
            Class::WolfPrey => matches!(n, "sheep" | "rabbit" | "fox"),
            Class::FoxPrey => matches!(n, "chicken" | "rabbit"),
            Class::SchoolingFish => matches!(n, "cod" | "salmon" | "tropical_fish"),
            Class::BabyTurtle => n == "turtle",
            Class::ZombieNotPiglin => matches!(n, "zombie" | "husk" | "drowned" | "zombie_villager"),
            Class::WitherTarget => !matches!(n, "armor_stand") && !undead(kind),
            Class::GuardianTarget => matches!(n, "squid" | "glow_squid" | "axolotl"),
            Class::Is(x) => n == x,
        }
    }
}

fn undead(kind: u16) -> bool {
    atomic_data::entity_def(kind).is_some_and(|d| d.flags & atomic_data::entity_flags::UNDEAD != 0)
}

/// `TargetingConditions`
#[derive(Debug, Clone, Copy)]
pub struct Cond {
    pub combat: bool,
    pub range: f64,
    pub see: bool,
    pub invisible: bool,
}

pub const COMBAT: Cond = Cond { combat: true, range: -1.0, see: true, invisible: true };
pub const PEACEFUL: Cond = Cond { combat: false, range: -1.0, see: true, invisible: true };

impl Cond {
    pub fn range(self, range: f64) -> Self {
        Cond { range, ..self }
    }
    pub fn blind(self) -> Self {
        Cond { see: false, ..self }
    }
}

/// Extra tests a target has to pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pred {
    Any,
    /// `isAngryAt`
    Angry,
    /// At most four blocks above or below (slimes, ghasts)
    Level4,
    /// Not tame (avoided wolves)
    Wild,
    /// Armadillo that is not rolled up
    Unrolled,
    NoCreative,
    GuardianRange,
    /// Not far along the way a shulker opens
    ShellReach,
    /// Whom a fox does not trust
    Shy,
    /// Everybody, for a panda that worries
    Worries,
    /// Everybody, unless it is the killer bunny
    Killer,
    /// Llamas a wolf had better leave alone
    Strong,
}

#[derive(Debug, Clone)]
pub enum Goal {
    Float,
    Panic { speed: f64, environmental: bool, to: [f64; 3] },
    Breed { speed: f64, partner: i32, time: i32 },
    Tempt { speed: f64, item: Tempt, scare: bool, player: i32, calm: i32, seen: [f64; 3], rot: (f32, f32) },
    FollowParent { speed: f64, parent: i32, recalc: i32 },
    /// `RandomStrollGoal`; `land` is the probability of leaving the land preference (water avoiding).
    Stroll { speed: f64, interval: i32, land: Option<f32>, check_idle: bool, to: [f64; 3] },
    Swim { speed: f64, interval: i32, to: [f64; 3] },
    /// `WaterAvoidingRandomFlyingGoal`
    FlyAround { speed: f64, to: [f64; 3] },
    LookAt { class: Class, dist: f32, prob: f32, flat: bool, at: i32, time: i32 },
    LookAround { x: f64, z: f64, time: i32 },
    Melee(Melee),
    Leap { up: f32 },
    Avoid { class: Class, dist: f32, walk: f64, sprint: f64, pred: Pred, from: i32, path: Option<Path> },
    RestrictSun,
    FleeSun { speed: f64, to: [f64; 3] },
    Swell { target: i32 },
    Bow { speed: f64, interval: i32, radius2: f32, attack: i32, see: i32, clockwise: bool, back: bool, strafe: i32 },
    Ranged { speed: f64, min: i32, max: i32, radius: f32, target: i32, attack: i32, see: i32 },
    Crossbow { speed: f64, radius2: f32, state: u8, see: i32, delay: i32, path_delay: i32 },
    EatBlock { time: i32 },
    ToHome { speed: f64, to: [f64; 3] },
    ToTarget { speed: f64, within: f32, target: i32, to: [f64; 3] },
    FollowOwner { speed: f64, start: f32, stop: f32, recalc: i32, water: f32 },
    Sit,
    Ocelot { target: i32, attack: i32 },
    Beg { dist: f32, player: i32, time: i32 },
    ClimbPowderSnow,
    FollowFlock { recalc: i32, next: i32 },
    // Target selectors
    Nearest { class: Class, interval: i32, see: bool, reach: bool, pred: Pred, memory: i32, unseen: i32, found: i32, wild_only: bool },
    HurtBy { ignore: Option<Class>, alert: bool, ignore_alert: Option<Class>, at: u64, unseen: i32, found: i32 },
    OwnerHurtBy { at: u64, found: i32 },
    OwnerHurt { at: u64, found: i32 },
    DefendVillage { found: i32 },
    ResetAnger { alert: bool, at: u64 },
    Special(super::special::SpecialGoal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeleeKind {
    Plain,
    Zombie,
    Spider,
    PolarBear,
    Fox,
    Panda,
    Bee,
}

#[derive(Debug, Clone)]
pub struct Melee {
    pub kind: MeleeKind,
    pub speed: f64,
    pub unseen: bool,
    pub path: Option<Path>,
    pub at: [f64; 3],
    pub recalc: i32,
    pub attack: i32,
    pub last_check: u64,
    pub raise: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tempt {
    Tag(&'static str),
    Item(&'static str),
}

impl Tempt {
    pub fn is(self, id: i32) -> bool {
        id > 0
            && match self {
                Tempt::Tag(t) => atomic_data::generated::tags::ITEM_TAG_NAMES
                    .iter()
                    .find(|n| n.0 == t)
                    .is_some_and(|n| atomic_data::item_has_tag(n.1, id as u16)),
                Tempt::Item(n) => atomic_protocol::items::item_name(id) == n,
            }
    }
}

pub fn melee(speed: f64, unseen: bool, kind: MeleeKind) -> Goal {
    Goal::Melee(Melee { kind, speed, unseen, path: None, at: [0.0; 3], recalc: 0, attack: 0, last_check: 0, raise: 0 })
}

pub fn stroll(speed: f64) -> Goal {
    Goal::Stroll { speed, interval: 120, land: Some(0.001), check_idle: true, to: [0.0; 3] }
}

pub fn look_at(class: Class, dist: f32) -> Goal {
    Goal::LookAt { class, dist, prob: 0.02, flat: false, at: 0, time: 0 }
}

pub fn avoid(class: Class, dist: f32, walk: f64, sprint: f64) -> Goal {
    Goal::Avoid { class, dist, walk, sprint, pred: Pred::Any, from: 0, path: None }
}

pub fn nearest(class: Class, see: bool) -> Goal {
    Goal::Nearest { class, interval: 10, see, reach: false, pred: Pred::Any, memory: 60, unseen: 0, found: 0, wild_only: false }
}

pub fn hurt_by(alert: bool) -> Goal {
    Goal::HurtBy { ignore: None, alert, ignore_alert: None, at: 0, unseen: 0, found: 0 }
}

/// `WrappedGoal`
#[derive(Debug, Clone)]
pub struct Slot {
    pub prio: i32,
    pub flags: u8,
    pub every_tick: bool,
    pub running: bool,
    pub goal: Goal,
}

pub fn slot(prio: i32, goal: Goal) -> Slot {
    let (flags, every_tick) = goal.traits();
    Slot { prio, flags, every_tick, running: false, goal }
}

/// `reducedTickDelay`: goals that do not update every tick run on every second one.
pub fn half(n: i32) -> i32 {
    (n + 1).div_euclid(2)
}

impl Goal {
    fn traits(&self) -> (u8, bool) {
        match self {
            Goal::Float => (JUMP, true),
            Goal::Panic { .. } => (MOVE, false),
            Goal::Breed { .. } | Goal::Tempt { .. } => (MOVE | LOOK, false),
            Goal::FollowParent { .. } | Goal::FollowFlock { .. } => (0, false),
            Goal::Stroll { .. } | Goal::Swim { .. } | Goal::FlyAround { .. } => (MOVE, false),
            Goal::LookAt { .. } => (LOOK, false),
            Goal::LookAround { .. } => (MOVE | LOOK, true),
            Goal::Melee(_) => (MOVE | LOOK, true),
            Goal::Leap { .. } => (JUMP | MOVE, false),
            Goal::Avoid { .. } => (MOVE, false),
            Goal::RestrictSun => (0, false),
            Goal::FleeSun { .. } => (MOVE, false),
            Goal::Swell { .. } => (MOVE, true),
            Goal::Bow { .. } | Goal::Ranged { .. } | Goal::Crossbow { .. } => (MOVE | LOOK, true),
            Goal::EatBlock { .. } => (MOVE | LOOK | JUMP, false),
            Goal::ToHome { .. } | Goal::ToTarget { .. } => (MOVE, false),
            Goal::FollowOwner { .. } => (MOVE | LOOK, false),
            Goal::Sit => (JUMP | MOVE, false),
            Goal::Ocelot { .. } => (MOVE | LOOK, true),
            Goal::Beg { .. } => (LOOK, false),
            Goal::ClimbPowderSnow => (JUMP, true),
            Goal::Nearest { .. }
            | Goal::HurtBy { .. }
            | Goal::OwnerHurtBy { .. }
            | Goal::OwnerHurt { .. }
            | Goal::DefendVillage { .. } => (TARGET, false),
            Goal::ResetAnger { .. } => (0, false),
            Goal::Special(s) => s.traits(),
        }
    }
}

impl Cx<'_> {
    /// `GoalSelector.tick` (full) or `tickRunningGoals(false)`.
    pub fn tick_selector(&mut self, targets: bool, full: bool) {
        let a = self.aim();
        let mut list = std::mem::take(if targets { &mut a.targets } else { &mut a.goals });
        if list.is_empty() {
            return;
        }
        let off = a.disabled;
        if full {
            for i in 0..list.len() {
                if list[i].running && (list[i].flags & off != 0 || !self.goal_continues(&mut list[i])) {
                    list[i].running = false;
                    self.goal_stop(&mut list[i]);
                }
            }
            for i in 0..list.len() {
                let (flags, prio) = (list[i].flags, list[i].prio);
                if list[i].running || flags & off != 0 {
                    continue;
                }
                // goalCanBeReplacedForAllFlags
                let blocked = list.iter().any(|s| {
                    s.running && s.flags & flags != 0 && !(s.goal.interruptible() && prio < s.prio)
                });
                if blocked || !self.goal_can_use(&mut list[i]) {
                    continue;
                }
                for j in 0..list.len() {
                    if j != i && list[j].running && list[j].flags & flags != 0 {
                        list[j].running = false;
                        self.goal_stop(&mut list[j]);
                    }
                }
                list[i].running = true;
                self.goal_start(&mut list[i]);
                if !self.alive() {
                    break;
                }
            }
        }
        for s in list.iter_mut() {
            if s.running && (full || s.every_tick) && self.alive() {
                self.goal_tick(s);
            }
        }
        if self.alive() {
            let a = self.aim();
            *(if targets { &mut a.targets } else { &mut a.goals }) = list;
        }
    }

    /// The mob is still there (goals can kill it).
    pub fn alive(&mut self) -> bool {
        self.g.mobs.get(self.i).is_some_and(|m| m.entity_id == self.id) || self.sync()
    }

    /// `adjustedTickDelay`
    fn delay(s: &Slot, n: i32) -> i32 {
        if s.every_tick { n } else { half(n) }
    }

    /// `TargetingConditions.test`
    pub fn test(&mut self, cond: Cond, t: &Ent) -> bool {
        if t.id == self.id || !t.alive || t.spectator() {
            return false;
        }
        if cond.combat {
            if !self.g.features().combat {
                return false;
            }
            if t.player && self.difficulty() == 0 || t.invulnerable || !self.can_attack_type(t) || self.allied(t) {
                return false;
            }
        }
        if cond.range > 0.0 {
            let mut v = 1.0;
            if cond.invisible {
                v = self.visibility(t);
            }
            let max = (cond.range * v).max(2.0);
            if self.dist2_to(t) > max * max {
                return false;
            }
        }
        !cond.see || self.sees(t)
    }

    /// `getVisibilityPercent`
    fn visibility(&self, t: &Ent) -> f64 {
        let mut d = 1.0;
        if t.sneaking {
            d *= 0.8;
        }
        let head = if t.player { self.g.players.get(&t.id).map_or(0, |p| p.inventory.slots[5].item_id) } else { 0 };
        if t.invisible {
            let worn = self.g.players.get(&t.id).map_or(0, |p| (5..9).filter(|i| !p.inventory.slots[*i].is_empty()).count());
            d *= 0.7 * (worn as f64 / 4.0).max(0.1);
        }
        if head > 0 {
            let h = atomic_protocol::items::item_name(head);
            let fooled = matches!(
                (self.name(), h),
                ("skeleton", "skeleton_skull")
                    | ("zombie", "zombie_head")
                    | ("piglin" | "piglin_brute", "piglin_head")
                    | ("creeper", "creeper_head")
            );
            if fooled {
                d *= 0.5;
            }
        }
        d
    }

    /// `canAttackType`: ghasts are left alone by most, golems spare creepers and their makers.
    fn can_attack_type(&self, t: &Ent) -> bool {
        let n = atomic_data::entity_def(t.kind).map_or("", |d| d.name);
        match self.name() {
            "iron_golem" => {
                let made = matches!(self.ai().special, Special::IronGolem { player_created: true });
                !(made && t.player) && n != "creeper"
            }
            // Dolphins and turtles that are small leave everybody alone.
            "dolphin" if self.m().is_baby => false,
            _ => t.player || n != "ghast",
        }
    }

    fn allied(&self, t: &Ent) -> bool {
        let n = atomic_data::entity_def(t.kind).map_or("", |d| d.name);
        let me = self.name();
        let owner = self.m().owner();
        !t.player
            && (matches!(me, "evoker" | "illusioner" | "pillager" | "vindicator")
                && matches!(n, "evoker" | "illusioner" | "pillager" | "vindicator")
                || matches!((me, n), ("evoker", "vex") | ("vex", "evoker")))
            || owner.is_some() && (Some(t.id) == owner || ent_owner(self, t.id) == owner)
    }

    pub fn nearest_player(&mut self, cond: Cond, from: [f64; 3], pred: Pred) -> Option<Ent> {
        let all: Vec<Ent> = self.players().collect();
        self.nearest_of(all, cond, from, pred)
    }

    pub fn nearest_of(&mut self, mut all: Vec<Ent>, cond: Cond, from: [f64; 3], pred: Pred) -> Option<Ent> {
        all.sort_by(|a, b| a.dist2(from).total_cmp(&b.dist2(from)));
        all.into_iter().find(|e| self.pred(pred, e) && self.test(cond, e))
    }

    pub fn pred(&self, p: Pred, e: &Ent) -> bool {
        match p {
            Pred::Any => true,
            Pred::Angry => self.angry_at(e),
            Pred::Level4 => (e.y - self.m().y).abs() <= 4.0,
            Pred::Wild => ent_owner(self, e.id).is_none(),
            Pred::Unrolled => true,
            Pred::NoCreative => e.vulnerable_player(),
            Pred::ShellReach => {
                let b = self.bb();
                let k = super::shulkers::holds(self.m()).axis() as usize;
                let e = e.bb();
                e.min[k] < b.max[k] + 4.0 && e.max[k] > b.min[k] - 4.0
            }
            Pred::GuardianRange => self.dist2_to(e) > 9.0,
            Pred::Shy => super::foxes::shies(self, e),
            Pred::Worries => super::pandas::worries(self) && super::pandas::free(self),
            Pred::Killer => !super::habits::evil(self.m()),
            Pred::Strong => {
                let strength = super::index_of(self.g, e.id).map_or(0, |i| self.g.mobs[i].strength() as i32);
                !self.m().tame() && strength >= super::Rng(self.now ^ (self.id as u64) << 32).int(5)
            }
        }
    }

    /// `NeutralMob.isAngryAt`
    pub fn angry_at(&self, e: &Ent) -> bool {
        e.alive
            && e.vulnerable_player()
            && (self.m().anger_target == Some(e.id)
                || e.player && self.m().anger_ticks > 0 && super::angry::angry_at(self.m()).is_none() && self.g.rules(self.dim).get_bool(rule::UNIVERSAL_ANGER))
    }

    /// Mobs of a class within a box around this mob.
    pub fn around(&self, class: Class, h: f64, v: f64) -> Vec<Ent> {
        let b = self.bb();
        let b = Aabb { min: [b.min[0] - h, b.min[1] - v, b.min[2] - h], max: [b.max[0] + h, b.max[1] + v, b.max[2] + h] };
        let mut out: Vec<Ent> = match super::near::kinds(self.g) {
            // Most look for something that is not in this world at all.
            Some(all) => {
                let wanted: Vec<u16> = all.iter().copied().filter(|k| class.has(*k)).collect();
                if wanted.is_empty() {
                    Vec::new()
                } else {
                    self.mobs_of(&b, |m| wanted.contains(&m.entity_type_id)).filter(|e| class.matches(e)).collect()
                }
            }
            None => self.mobs_in(&b).filter(|e| class.matches(e)).collect(),
        };
        if matches!(class, Class::Living | Class::GuardianTarget | Class::WitherTarget) {
            out.extend(self.players().filter(|p| p.alive && p.bb().intersects(&b)));
        }
        out
    }

    pub fn holds(&self, e: &Ent, t: Tempt) -> bool {
        self.g.players.get(&e.id).is_some_and(|p| t.is(p.inventory.hotbar_slot(p.held_slot).item_id) || t.is(p.inventory.slots[45].item_id))
    }

    fn goal_can_use(&mut self, s: &mut Slot) -> bool {
        let every = s.every_tick;
        match &mut s.goal {
            Goal::Float => {
                let a = self.ai();
                let threshold = if self.name() == "fox" { 0.25 } else if self.dims().2 < 0.4 { 0.0 } else { 0.4 };
                a.in_water && a.water_h > threshold || a.in_lava
            }
            Goal::Panic { environmental, to, .. } => {
                let baby_bear = self.name() == "polar_bear" && self.m().is_baby;
                if super::foxes::is(self, super::foxes::DEFENDS) || !self.panics(*environmental && !baby_bear) {
                    return false;
                }
                if self.m().fire_ticks > 0 {
                    if let Some(p) = self.find_water(5, 1) {
                        *to = [p.x as f64, p.y as f64, p.z as f64];
                        return true;
                    }
                }
                match self.random_pos(5, 4) {
                    Some(p) => {
                        *to = p;
                        true
                    }
                    None => false,
                }
            }
            Goal::Breed { partner, .. } => {
                if self.m().love_ticks == 0 {
                    return false;
                }
                let me = self.name();
                if !super::heirs::may_parent(self.m()) || matches!(self.ai().special, Special::Turtle { eggs: true, .. }) {
                    return false;
                }
                let mut best: Option<(f64, i32)> = None;
                for e in self.around(Class::Mob, 8.0, 8.0) {
                    if !atomic_data::entity_def(e.kind).is_some_and(|d| super::heirs::suits(me, d.name)) {
                        continue;
                    }
                    let love = super::index_of(self.g, e.id).is_some_and(|i| {
                        let o = &self.g.mobs[i];
                        o.love_ticks > 0 && super::heirs::may_parent(o)
                    });
                    if love && !self.is_panicking(e.id) && self.test(PEACEFUL.range(8.0).blind(), &e) {
                        let d = self.dist2_to(&e);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, e.id));
                        }
                    }
                }
                *partner = best.map_or(0, |b| b.1);
                best.is_some() && (me != "panda" || super::pandas::in_the_mood(self))
            }
            Goal::Tempt { item, player, calm, .. } => {
                if *calm > 0 {
                    *calm -= 1;
                    return false;
                }
                let item = *item;
                let range = self.attr(attr::TEMPT_RANGE);
                let p = self.pos();
                let all: Vec<Ent> = self.players().filter(|e| self.holds(e, item)).collect();
                *player = self.nearest_of(all, PEACEFUL.range(range).blind(), p, Pred::Any).map_or(0, |e| e.id);
                *player != 0
            }
            Goal::FollowParent { parent, .. } => {
                if self.m().age >= 0 || super::foxes::is(self, super::foxes::DEFENDS) || matches!(self.ai().special, Special::Llama { head: Some(_), .. }) {
                    return false;
                }
                let me = self.name();
                let near = self
                    .around(Class::Is(me), 8.0, 4.0)
                    .into_iter()
                    .filter(|e| !e.baby)
                    .map(|e| (self.dist2_to(&e), e.id))
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                match near {
                    Some((d, id)) if d >= 9.0 => {
                        *parent = id;
                        true
                    }
                    _ => false,
                }
            }
            Goal::Stroll { interval, land, check_idle, to, .. } => {
                if self.ridden() || *check_idle && self.m().no_action >= 100 || self.rng().int(half(*interval)) != 0 {
                    return false;
                }
                let p = match land {
                    None => self.random_pos(10, 7),
                    Some(prob) => {
                        if self.ai().in_water {
                            self.land_pos(15, 7).or_else(|| self.random_pos(10, 7))
                        } else if self.rng().f32() >= *prob {
                            self.land_pos(10, 7)
                        } else {
                            self.random_pos(10, 7)
                        }
                    }
                };
                p.is_some_and(|p| {
                    *to = p;
                    true
                })
            }
            Goal::Swim { interval, to, .. } => {
                if self.ridden() || self.m().no_action >= 100 || self.rng().int(half(*interval)) != 0 {
                    return false;
                }
                self.swim_pos(10, 7).is_some_and(|p| {
                    *to = p;
                    true
                })
            }
            Goal::FlyAround { to, .. } => {
                if self.m().no_action >= 100 || self.rng().int(half(120)) != 0 {
                    return false;
                }
                // getViewVector
                let yaw = self.m().yaw * super::RAD;
                let (x, z) = (-super::sin(yaw) as f64, super::cos(yaw) as f64);
                self.hover_pos(8, 7, x, z, FRAC_PI_2, 3, 1).or_else(|| self.air_water_pos(8, 4, -2, x, z, FRAC_PI_2)).is_some_and(|p| {
                    *to = p;
                    true
                })
            }
            Goal::LookAt { class, dist, prob, at, .. } => {
                if self.rng().f32() >= *prob || super::foxes::is(self, super::foxes::STUCK | super::foxes::CURIOUS) || self.name() == "panda" && !super::pandas::free(self) {
                    return false;
                }
                let cond = PEACEFUL.range(*dist as f64);
                let from = [self.m().x, self.eye_y(), self.m().z];
                let e = if *class == Class::Player {
                    self.nearest_player(cond, from, Pred::Any)
                } else {
                    let all = self.around(*class, *dist as f64, 3.0);
                    self.nearest_of(all, cond, from, Pred::Any)
                };
                *at = e.map_or(0, |e| e.id);
                *at != 0
            }
            Goal::LookAround { .. } => self.rng().f32() < 0.02,
            Goal::Melee(m) => {
                if self.now.saturating_sub(m.last_check) < 20 && m.last_check != 0 || !super::special::melee_allowed(self, m.kind) {
                    return false;
                }
                m.last_check = self.now;
                let Some(t) = self.target().filter(|t| t.alive) else { return false };
                m.path = self.path_to_ent(&t, 0);
                m.path.is_some() || self.in_melee_range(&t)
            }
            Goal::Leap { .. } => {
                if self.ridden() || super::special::sitting(self) {
                    return false;
                }
                let Some(t) = self.target() else { return false };
                let d = self.dist2_to(&t);
                (4.0..=16.0).contains(&d) && self.ai().on_ground && self.rng().int(half(5)) == 0
            }
            Goal::Avoid { class, dist, pred, from, path, .. } => {
                let (dist, pred, class) = (*dist as f64, *pred, *class);
                let all = if class == Class::Player {
                    let b = self.bb();
                    let near = |e: &Ent| {
                        e.x + 0.3 > b.min[0] - dist
                            && e.x - 0.3 < b.max[0] + dist
                            && e.z + 0.3 > b.min[2] - dist
                            && e.z - 0.3 < b.max[2] + dist
                            && e.y + e.h > b.min[1] - 3.0
                            && e.y < b.max[1] + 3.0
                    };
                    self.players().filter(|e| near(e) && e.vulnerable_player()).collect()
                } else {
                    self.around(class, dist, 3.0)
                };
                let p = self.pos();
                let Some(e) = self.nearest_of(all, COMBAT.range(dist), p, pred) else { return false };
                let Some(to) = self.random_pos_away(16, 7, e.pos()) else { return false };
                if e.dist2(to) < self.dist2_to(&e) {
                    return false;
                }
                *from = e.id;
                *path = self.path_to_block(BlockPos::new(to[0].floor() as i32, to[1].floor() as i32, to[2].floor() as i32), 0);
                path.is_some()
            }
            Goal::RestrictSun => self.bright_outside() && !self.has_helmet() && self.ai().nav.ground(),
            Goal::FleeSun { to, .. } => {
                if self.ai().target.is_some() || !self.bright_outside() || self.m().fire_ticks == 0 || self.has_helmet() {
                    return false;
                }
                let b = self.block();
                if !self.sky(b) {
                    return false;
                }
                for _ in 0..10 {
                    let r = self.rng();
                    let (x, y, z) = (r.int(20) - 10, r.int(6) - 3, r.int(20) - 10);
                    let q = BlockPos::new(b.x + x, b.y + y, b.z + z);
                    if !self.sky(q) && self.walk_value(q) < 0.0 {
                        *to = super::nav::bottom_center(q);
                        return true;
                    }
                }
                false
            }
            Goal::Swell { .. } => {
                let up = matches!(self.ai().special, Special::Creeper { dir, .. } if dir > 0);
                up || self.target().is_some_and(|t| self.dist2_to(&t) < 9.0)
            }
            Goal::Bow { .. } => self.ai().target.is_some() && self.holding("bow"),
            Goal::Ranged { target, .. } => {
                if !super::special::ranged_allowed(self) {
                    return false;
                }
                match self.target().filter(|t| t.alive) {
                    Some(t) => {
                        *target = t.id;
                        true
                    }
                    None => false,
                }
            }
            Goal::Crossbow { .. } => self.target().is_some_and(|t| t.alive) && self.holding("crossbow"),
            Goal::EatBlock { .. } => {
                let n = if self.m().is_baby { 50 } else { 1000 };
                if self.rng().int(n) != 0 {
                    return false;
                }
                let b = self.block();
                atomic_world::vredstone::tagged(self.state(b), "edible_for_sheep") || self.on_grass(b)
            }
            Goal::ToHome { to, .. } => {
                let b = self.block();
                if self.within_home(b) {
                    return false;
                }
                let Some((h, _)) = self.m().home() else { return false };
                self.random_pos_towards(16, 7, super::nav::bottom_center(h), FRAC_PI_2).is_some_and(|p| {
                    *to = p;
                    true
                })
            }
            Goal::ToTarget { within, target, to, .. } => {
                let Some(t) = self.target() else { return false };
                if self.dist2_to(&t) > (*within * *within) as f64 {
                    return false;
                }
                *target = t.id;
                self.random_pos_towards(16, 7, t.pos(), FRAC_PI_2).is_some_and(|p| {
                    *to = p;
                    true
                })
            }
            Goal::FollowOwner { start, .. } => {
                let start = *start as f64;
                let Some(o) = self.owner_ent() else { return false };
                !super::special::sitting(self) && !self.ridden() && !o.spectator() && self.dist2_to(&o) >= start * start
            }
            Goal::Sit => {
                let ordered = super::special::sitting(self);
                if !ordered && self.m().owner().is_none() || self.ai().in_water || !self.ai().on_ground {
                    return false;
                }
                match self.owner_ent() {
                    None => true,
                    Some(o) => (self.dist2_to(&o) >= 144.0 || !self.recently_hurt(o.id)) && ordered,
                }
            }
            Goal::Ocelot { target, .. } => match self.target() {
                Some(t) => {
                    *target = t.id;
                    true
                }
                None => false,
            },
            Goal::Beg { dist, player, .. } => {
                let p = self.pos();
                let e = self.nearest_player(PEACEFUL.range(*dist as f64), p, Pred::Any);
                *player = e.map_or(0, |e| e.id);
                e.is_some_and(|e| self.holds_meat(&e))
            }
            Goal::ClimbPowderSnow => {
                let a = self.ai();
                (a.was_in_powder_snow || a.in_powder_snow) && {
                    let b = self.block();
                    let up = self.state(BlockPos::new(b.x, b.y + 1, b.z));
                    atomic_data::block_def_for_state(up).name == "powder_snow" || atomic_data::collision_boxes(up).is_empty()
                }
            }
            Goal::FollowFlock { next, .. } => super::special::flock_can_use(self, next),
            Goal::Nearest { class, interval, see, reach, pred, found, wild_only, .. } => {
                if *wild_only && self.m().owner().is_some() || !super::special::target_allowed(self, *class) {
                    return false;
                }
                if *interval > 0 && {
                    let n = half(*interval);
                    self.rng().int(n) != 0
                } {
                    return false;
                }
                let range = self.follow_range();
                let cond = Cond { see: *see, ..COMBAT }.range(range);
                let from = [self.m().x, self.eye_y(), self.m().z];
                let (class, pred) = (*class, *pred);
                let e = if class == Class::Player {
                    self.nearest_player(cond, from, pred)
                } else {
                    let all = self.around(class, range, range);
                    self.nearest_of(all, cond, from, pred)
                };
                let e = e.filter(|e| !*reach || self.can_reach(e));
                *found = e.map_or(0, |e| e.id);
                e.is_some()
            }
            Goal::HurtBy { ignore, at, .. } => {
                let Some((id, t)) = self.m().last_hurt_by else { return false };
                if t == *at {
                    return false;
                }
                let Some(e) = self.ent(id) else { return false };
                if e.player && self.g.rules(self.dim).get_bool(rule::UNIVERSAL_ANGER) || ignore.is_some_and(|c| c.matches(&e)) {
                    return false;
                }
                let cond = Cond { see: false, invisible: false, ..COMBAT };
                self.test(cond, &e) && self.within_home(e.block())
            }
            Goal::OwnerHurtBy { at, found } => {
                let Some(o) = self.m().owner().filter(|_| !super::special::sitting(self)) else { return false };
                let Some((by, t)) = self.hurt_memory(o).0 else { return false };
                self.owner_fight(by, t, at, found, o)
            }
            Goal::OwnerHurt { at, found } => {
                let Some(o) = self.m().owner().filter(|_| !super::special::sitting(self)) else { return false };
                let Some((by, t)) = self.hurt_memory(o).1 else { return false };
                self.owner_fight(by, t, at, found, o)
            }
            Goal::DefendVillage { found } => super::golem::culprit(self).is_some_and(|p| {
                *found = p;
                true
            }),
            Goal::ResetAnger { at, .. } => {
                self.g.rules(self.dim).get_bool(rule::UNIVERSAL_ANGER)
                    && self.m().last_hurt_by.is_some_and(|(id, t)| t > *at && self.g.players.contains_key(&id))
            }
            Goal::Special(g) => super::special::can_use(self, g, every),
        }
    }

    fn owner_fight(&mut self, by: i32, t: u64, at: &mut u64, found: &mut i32, owner: i32) -> bool {
        let Some(e) = self.ent(by) else { return false };
        if t == *at || !self.test(COMBAT, &e) || !super::special::wants_to_attack(self, &e, owner) {
            return false;
        }
        *found = by;
        *at = t;
        true
    }

    fn goal_continues(&mut self, s: &mut Slot) -> bool {
        let every = s.every_tick;
        match &mut s.goal {
            Goal::Panic { .. } if super::pandas::state(self.m()).is_some_and(|p| p.flags & super::pandas::SITS != 0) => {
                self.aim().nav.stop();
                false
            }
            Goal::Panic { .. } | Goal::FleeSun { .. } | Goal::ToHome { .. } | Goal::Avoid { .. } => !self.ai().nav.done(),
            Goal::Breed { partner, time, .. } => {
                let love = super::index_of(self.g, *partner).is_some_and(|i| self.g.mobs[i].love_ticks > 0 && self.g.mobs[i].health > 0.0);
                love && *time < 60 && !self.is_panicking(*partner)
            }
            Goal::Tempt { scare: true, player, seen, rot, .. } => {
                let Some(e) = self.ent(*player) else { return false };
                if self.dist2_to(&e) < 36.0 {
                    if e.dist2(*seen) > 0.010_000_000_000_000_002 || (e.pitch - rot.0).abs() > 5.0 || (e.yaw - rot.1).abs() > 5.0 {
                        return false;
                    }
                } else {
                    *seen = e.pos();
                }
                *rot = (e.pitch, e.yaw);
                self.goal_can_use(s)
            }
            Goal::FollowParent { parent, .. } => {
                self.m().age < 0
                    && self.ent(*parent).is_some_and(|p| {
                        let d = self.dist2_to(&p);
                        p.alive && (9.0..=256.0).contains(&d)
                    })
            }
            Goal::Stroll { .. } | Goal::Swim { .. } | Goal::FlyAround { .. } => !self.ai().nav.done() && !self.ridden(),
            Goal::LookAt { at, dist, time, .. } => {
                let (at, d) = (*at, *dist as f64);
                *time > 0 && self.ent(at).is_some_and(|e| e.alive && self.dist2_to(&e) <= d * d)
            }
            Goal::LookAround { time, .. } => *time >= 0,
            Goal::Melee(m) => {
                let Some(t) = self.target().filter(|t| t.alive) else { return false };
                if !super::special::melee_continues(self, m.kind, &t) {
                    return false;
                }
                if !m.unseen {
                    return !self.ai().nav.done();
                }
                self.within_home(t.block()) && t.vulnerable_player()
            }
            Goal::Leap { .. } => !self.ai().on_ground,
            Goal::Swell { .. } => self.target().is_none_or(|t| t.vulnerable_player()) && self.goal_can_use(s),
            Goal::Bow { .. } => (self.ai().target.is_some() || !self.ai().nav.done()) && self.holding("bow"),
            Goal::Ranged { target, .. } => {
                super::special::ranged_allowed(self)
                    && (self.target().is_some_and(|t| t.alive) || self.ent(*target).is_some_and(|t| t.alive) && !self.ai().nav.done())
            }
            Goal::EatBlock { time } => *time > 0,
            Goal::ToTarget { within, target, .. } => {
                let w = (*within * *within) as f64;
                !self.ai().nav.done() && self.ent(*target).is_some_and(|t| t.alive && self.dist2_to(&t) < w)
            }
            Goal::FollowOwner { stop, .. } => {
                let stop = (*stop * *stop) as f64;
                !self.ai().nav.done() && !super::special::sitting(self) && self.owner_ent().is_some_and(|o| self.dist2_to(&o) > stop)
            }
            Goal::Sit => super::special::sitting(self),
            Goal::Ocelot { target, .. } => {
                self.ent(*target).is_some_and(|t| t.alive && self.dist2_to(&t) <= 225.0)
                    && (!self.ai().nav.done() || self.ai().target.is_some())
            }
            Goal::Beg { dist, player, time } => {
                let d = (*dist * *dist) as f64;
                *time > 0 && self.ent(*player).is_some_and(|e| e.alive && self.dist2_to(&e) <= d && self.holds_meat(&e))
            }
            Goal::FollowFlock { .. } => super::special::flock_continues(self),
            Goal::Nearest { unseen, memory, see, found, .. } => {
                let (see, memory, found) = (*see, *memory, *found);
                self.keep_target(unseen, memory, see, found)
            }
            Goal::HurtBy { .. } if matches!(self.ai().special, Special::Llama { spat: true, .. }) => {
                if let Special::Llama { spat, .. } = &mut self.aim().special {
                    *spat = false;
                }
                false
            }
            Goal::HurtBy { .. } if super::pandas::had_enough(self.m()) => {
                self.set_target(None);
                false
            }
            Goal::HurtBy { unseen, found, .. } => {
                let found = *found;
                self.keep_target(unseen, 300, true, found)
            }
            Goal::OwnerHurtBy { found, .. } | Goal::OwnerHurt { found, .. } | Goal::DefendVillage { found } => {
                let found = *found;
                self.keep_target(&mut 0, 60, false, found)
            }
            Goal::Special(g) => super::special::continues(self, g, every),
            _ => self.goal_can_use(s),
        }
    }

    /// `TargetGoal.canContinueToUse`
    fn keep_target(&mut self, unseen: &mut i32, memory: i32, see: bool, found: i32) -> bool {
        let Some(t) = self.target().or_else(|| self.ent(found)) else { return false };
        if !t.alive || t.spectator() || t.invulnerable || t.player && self.difficulty() == 0 {
            return false;
        }
        let r = self.follow_range();
        if self.dist2_to(&t) > r * r {
            return false;
        }
        if see {
            if self.sees(&t) {
                *unseen = 0;
            } else {
                *unseen += 1;
                if *unseen > half(memory) {
                    return false;
                }
            }
        }
        self.set_target(Some(t.id));
        true
    }

    fn goal_start(&mut self, s: &mut Slot) {
        let every = s.every_tick;
        match &mut s.goal {
            Goal::Panic { speed, to, .. }
            | Goal::Stroll { speed, to, .. }
            | Goal::Swim { speed, to, .. }
            | Goal::FlyAround { speed, to }
            | Goal::FleeSun { speed, to }
            | Goal::ToHome { speed, to }
            | Goal::ToTarget { speed, to, .. } => {
                let (speed, to) = (*speed, *to);
                self.go_to(to, speed);
            }
            Goal::Breed { time, .. } => {
                *time = 0;
                self.clears();
            }
            Goal::Float | Goal::FollowParent { .. } if self.name() == "fox" => {
                if let Goal::FollowParent { recalc, .. } = &mut s.goal {
                    *recalc = 0;
                }
                self.clears();
            }
            Goal::Tempt { player, seen, .. } => {
                if let Some(e) = self.ent(*player) {
                    *seen = e.pos();
                }
            }
            Goal::FollowParent { recalc, .. } => *recalc = 0,
            Goal::LookAt { time, .. } => *time = half(40 + self.rng().int(40)),
            Goal::LookAround { x, z, time } => {
                let d = std::f64::consts::TAU * self.rng().f64();
                (*x, *z) = (d.cos(), d.sin());
                *time = 20 + self.rng().int(20);
            }
            Goal::Melee(m) => {
                super::foxes::settles(self);
                let (path, speed) = (m.path.take(), m.speed);
                self.follow(path, speed);
                self.aim().aggressive = true;
                m.recalc = 0;
                m.attack = 0;
                m.raise = 0;
            }
            Goal::Leap { up } => {
                let up = *up as f64;
                let Some(t) = self.target() else { return };
                let (dx, dz) = (t.x - self.m().x, t.z - self.m().z);
                let d = (dx * dx + dz * dz).sqrt();
                let m = self.mm();
                if d * d > 1.0e-7 {
                    m.vx = dx / d * 0.4 + m.vx * 0.2;
                    m.vz = dz / d * 0.4 + m.vz * 0.2;
                } else {
                    (m.vx, m.vz) = (0.0, 0.0);
                }
                m.vy = up;
            }
            Goal::Avoid { path, walk, .. } => {
                let (p, w) = (path.take(), *walk);
                self.follow(p, w);
            }
            Goal::RestrictSun => self.aim().nav.avoid_sun = true,
            Goal::Swell { target } => {
                self.aim().nav.stop();
                *target = self.ai().target.unwrap_or(0);
            }
            Goal::Bow { .. } => self.aim().aggressive = true,
            Goal::EatBlock { time } => {
                *time = half(40);
                self.event(10);
                self.aim().nav.stop();
            }
            Goal::FollowOwner { recalc, water, .. } => {
                *recalc = 0;
                let m = &mut self.aim().malus[PathType::Water as usize];
                *water = std::mem::replace(m, 0.0);
            }
            Goal::Sit => {
                self.aim().nav.stop();
                self.aim().sits = true;
            }
            Goal::Beg { time, .. } => *time = half(40 + self.rng().int(40)),
            Goal::FollowFlock { recalc, .. } => *recalc = 0,
            Goal::Nearest { found, unseen, .. } => {
                *unseen = 0;
                self.set_target(Some(*found));
            }
            Goal::HurtBy { alert, ignore_alert, at, unseen, found, .. } => {
                let Some((id, t)) = self.m().last_hurt_by else { return };
                (*at, *unseen, *found) = (t, 0, id);
                self.set_target(Some(id));
                if *alert {
                    let ignore = *ignore_alert;
                    self.alert_others(id, ignore);
                }
                if self.name() == "polar_bear" && self.m().is_baby {
                    self.alert_others(id, None);
                    self.set_target(None);
                }
            }
            Goal::OwnerHurtBy { found, .. } | Goal::OwnerHurt { found, .. } | Goal::DefendVillage { found } => {
                self.set_target(Some(*found));
            }
            Goal::ResetAnger { at, alert } => {
                *at = self.now;
                super::angry::refresh(self, *alert);
            }
            Goal::Special(g) => super::special::start(self, g, every),
            _ => {}
        }
    }

    /// Foxes and what they were up to
    fn clears(&mut self) {
        if self.name() == "fox" {
            super::foxes::clear(self);
        }
    }

    /// `HurtByTargetGoal.alertOthers`
    fn alert_others(&mut self, target: i32, ignore: Option<Class>) {
        let r = self.follow_range();
        let p = self.pos();
        let (me, dim, id) = (self.m().entity_type_id, self.dim, self.id);
        let owner = self.m().owner();
        let list: Vec<i32> = self
            .g
            .mobs
            .iter()
            .filter(|m| {
                m.entity_type_id == me
                    && m.entity_id != id
                    && m.dimension == dim
                    && m.health > 0.0
                    && (m.x - p[0] - 0.5).abs() < r + 1.0
                    && (m.z - p[2] - 0.5).abs() < r + 1.0
                    && (m.y - p[1] - 0.5).abs() < 11.0
                    && m.owner() == owner
                    && !ignore.is_some_and(|c| c.matches(&super::mob_ent(m)))
                    && match m.def().name {
                        "polar_bear" => !m.is_baby,
                        "panda" => super::pandas::aggressive(m),
                        _ => true,
                    }
            })
            .map(|m| m.entity_id)
            .collect();
        for o in list {
            let Some(i) = super::index_of(self.g, o) else { continue };
            let m = &mut self.g.mobs[i];
            if let Some(a) = m.ai.as_mut().filter(|a| a.target.is_none()) {
                a.target = Some(target);
            }
        }
    }

    fn goal_stop(&mut self, s: &mut Slot) {
        if !self.alive() {
            return;
        }
        match &mut s.goal {
            Goal::Breed { partner, time, .. } => (*partner, *time) = (0, 0),
            Goal::Sit => self.aim().sits = false,
            Goal::Tempt { player, calm, .. } => {
                *player = 0;
                *calm = half(100);
                self.aim().nav.stop();
            }
            Goal::Stroll { .. } | Goal::Swim { .. } | Goal::FlyAround { .. } => self.aim().nav.stop(),
            Goal::Melee(m) => {
                if self.target().is_some_and(|t| !t.vulnerable_player()) {
                    self.set_target(None);
                }
                self.aim().aggressive = false;
                self.aim().nav.stop();
                super::special::melee_stopped(self, m.kind);
            }
            Goal::RestrictSun => self.aim().nav.avoid_sun = false,
            Goal::Swell { target } => *target = 0,
            Goal::Bow { see, attack, .. } => {
                let a = self.aim();
                a.aggressive = false;
                a.using = 0;
                (*see, *attack) = (0, -1);
            }
            Goal::Ranged { target, see, attack, .. } => (*target, *see, *attack) = (0, 0, -1),
            Goal::Crossbow { state, see, .. } => {
                self.set_target(None);
                let a = self.aim();
                a.aggressive = false;
                a.using = 0;
                *see = 0;
                if *state == 1 {
                    *state = 0;
                }
            }
            Goal::EatBlock { time } => *time = 0,
            Goal::FollowOwner { water, .. } => {
                let w = *water;
                let a = self.aim();
                a.nav.stop();
                a.malus[PathType::Water as usize] = w;
            }
            Goal::Ocelot { target, .. } => {
                *target = 0;
                self.aim().nav.stop();
            }
            Goal::Nearest { found, .. } | Goal::HurtBy { found, .. } | Goal::OwnerHurtBy { found, .. } | Goal::OwnerHurt { found, .. } => {
                *found = 0;
                self.set_target(None);
            }
            Goal::Special(g) => super::special::stop(self, g),
            _ => {}
        }
    }

    fn goal_tick(&mut self, s: &mut Slot) {
        let pitch = max_head_pitch(self.name());
        let recalc_delay = Self::delay(s, 10);
        let breed_time = Self::delay(s, 60);
        let eat_at = Self::delay(s, 4);
        let every = s.every_tick;
        match &mut s.goal {
            Goal::Float => {
                if self.rng().f32() < 0.8 {
                    self.aim().jump = true;
                }
            }
            Goal::ClimbPowderSnow => self.aim().jump = true,
            Goal::Breed { speed, partner, time } => {
                let Some(e) = self.ent(*partner) else { return };
                self.look_at_ent(&e, 10.0, pitch);
                self.go_to_ent(&e, *speed);
                *time += 1;
                if *time >= breed_time && self.dist2_to(&e) < 9.0 {
                    super::special::breed(self, e.id);
                }
            }
            Goal::Tempt { speed, player, .. } => {
                let Some(e) = self.ent(*player) else { return };
                self.look_at_ent(&e, 95.0, pitch);
                if self.dist2_to(&e) < 6.25 {
                    self.aim().nav.stop();
                } else {
                    self.go_to_ent(&e, *speed);
                }
            }
            Goal::FollowParent { speed, parent, recalc } => {
                *recalc -= 1;
                if *recalc <= 0 {
                    *recalc = recalc_delay;
                    if let Some(e) = self.ent(*parent) {
                        self.go_to_ent(&e, *speed);
                    }
                }
            }
            Goal::LookAt { flat, at, time, .. } => {
                if let Some(e) = self.ent(*at).filter(|e| e.alive) {
                    let y = if *flat { self.eye_y() } else { e.eye_y() };
                    let speed = head_speed(self.name());
                    self.look_at([e.x, y, e.z], speed, pitch);
                    *time -= 1;
                }
            }
            Goal::LookAround { x, z, time } => {
                *time -= 1;
                let p = [self.m().x + *x, self.eye_y(), self.m().z + *z];
                let speed = head_speed(self.name());
                self.look_at(p, speed, pitch);
            }
            Goal::Melee(m) => self.melee_tick(m),
            Goal::Avoid { walk, sprint, from, .. } => {
                if let Some(e) = self.ent(*from) {
                    let v = if self.dist2_to(&e) < 49.0 { *sprint } else { *walk };
                    self.aim().nav.speed = v;
                    if matches!(self.ai().special, Special::Rabbit { .. }) {
                        self.rabbit_speed(v);
                    }
                }
            }
            Goal::Swell { target } => {
                let on = self.ent(*target).is_some_and(|t| self.dist2_to(&t) <= 49.0 && self.sees(&t));
                if let Special::Creeper { dir, .. } = &mut self.aim().special {
                    *dir = if on { 1 } else { -1 };
                }
            }
            Goal::Bow { speed, interval, radius2, attack, see, clockwise, back, strafe } => {
                let Some(t) = self.target() else { return };
                let d = self.dist2_to(&t);
                let visible = self.sees(&t);
                if visible != (*see > 0) {
                    *see = 0;
                }
                *see += if visible { 1 } else { -1 };
                if d <= *radius2 as f64 && *see >= 20 {
                    self.aim().nav.stop();
                    *strafe += 1;
                } else {
                    self.go_to_ent(&t, *speed);
                    *strafe = -1;
                }
                if *strafe >= 20 {
                    if self.rng().f32() < 0.3 {
                        *clockwise = !*clockwise;
                    }
                    if self.rng().f32() < 0.3 {
                        *back = !*back;
                    }
                    *strafe = 0;
                }
                if *strafe > -1 {
                    if d > (*radius2 * 0.75) as f64 {
                        *back = false;
                    } else if d < (*radius2 * 0.25) as f64 {
                        *back = true;
                    }
                    self.aim().mv.strafe(if *back { -0.5 } else { 0.5 }, if *clockwise { 0.5 } else { -0.5 });
                    self.face(&t, 30.0, 30.0);
                } else {
                    self.look_at_ent(&t, 30.0, 30.0);
                }
                let using = self.ai().using;
                if using > 0 {
                    if !visible && *see < -60 {
                        self.aim().using = 0;
                    } else if visible && using > 20 {
                        self.aim().using = 0;
                        let power = super::special::bow_power(using as i32 - 1);
                        super::special::shoot(self, &t, power);
                        // Skeletons shoot faster on hard.
                        *attack = *interval;
                    } else {
                        self.aim().using += 1;
                    }
                } else {
                    *attack -= 1;
                    if *attack <= 0 && *see >= -60 {
                        self.aim().using = 1;
                    }
                }
            }
            Goal::Ranged { speed, min, max, radius, target, attack, see } => {
                let Some(t) = self.ent(*target) else { return };
                let d = self.dist2_to(&t);
                let visible = self.sees(&t);
                *see = if visible { *see + 1 } else { 0 };
                if d <= (*radius * *radius) as f64 && *see >= 5 {
                    self.aim().nav.stop();
                } else {
                    self.go_to_ent(&t, *speed);
                }
                self.look_at_ent(&t, 30.0, 30.0);
                *attack -= 1;
                let f = d.sqrt() as f32 / *radius;
                if *attack == 0 {
                    if visible {
                        super::special::shoot(self, &t, f.clamp(0.1, 1.0));
                        *attack = (f * (*max - *min) as f32 + *min as f32).floor() as i32;
                    }
                } else if *attack < 0 {
                    *attack = (*min as f64 + (d.sqrt() / *radius as f64) * (*max - *min) as f64).floor() as i32;
                }
            }
            Goal::Crossbow { speed, radius2, state, see, delay, path_delay } => {
                let Some(t) = self.target() else { return };
                let visible = self.sees(&t);
                if visible != (*see > 0) {
                    *see = 0;
                }
                *see += if visible { 1 } else { -1 };
                let far = (self.dist2_to(&t) > *radius2 as f64 || *see < 5) && *delay == 0;
                if far {
                    *path_delay -= 1;
                    if *path_delay <= 0 {
                        let v = if *state == 0 { *speed } else { *speed * 0.5 };
                        self.go_to_ent(&t, v);
                        *path_delay = 20 + self.rng().int(21);
                    }
                } else {
                    *path_delay = 0;
                    self.aim().nav.stop();
                }
                self.look_at_ent(&t, 30.0, 30.0);
                match *state {
                    0 if !far => {
                        self.aim().using = 1;
                        *state = 1;
                    }
                    1 => {
                        self.aim().using += 1;
                        super::special::winds_up(self);
                        if self.ai().using > 25 {
                            self.aim().using = 0;
                            *state = 2;
                            *delay = 20 + self.rng().int(20);
                        }
                    }
                    2 => {
                        *delay -= 1;
                        if *delay == 0 {
                            *state = 3;
                        }
                    }
                    3 if visible => {
                        super::special::shoot(self, &t, 1.0);
                        *state = 0;
                    }
                    _ => {}
                }
            }
            Goal::EatBlock { time } => {
                *time = (*time - 1).max(0);
                if *time == eat_at {
                    let b = self.block();
                    if atomic_world::vredstone::tagged(self.state(b), "edible_for_sheep") {
                        if self.mob_griefing() && self.may_alter(b) {
                            self.rt.world_act(self.g, self.dim, self.interner, |w, cx| {
                                atomic_world::vredstone::destroy_block(w, cx, b, false, atomic_world::vredstone::UPDATE_LIMIT)
                            });
                        }
                        super::special::ate_grass(self);
                    } else if self.on_grass(b) {
                        let below = BlockPos::new(b.x, b.y - 1, b.z);
                        if self.mob_griefing() && self.may_alter(below) {
                            let grass = self.state(below);
                            self.g.level_event(self.dim, 2001, below, grass as i32, false, self.rt.compression());
                            let dirt = atomic_data::default_state_by_name("dirt").unwrap_or(0);
                            self.set_block(below, dirt, 2);
                        }
                        super::special::ate_grass(self);
                    }
                }
            }
            Goal::FollowOwner { speed, recalc, .. } => {
                let Some(o) = self.owner_ent() else { return };
                let far = self.dist2_to(&o) >= 144.0;
                if !far {
                    self.look_at_ent(&o, 10.0, pitch);
                }
                *recalc -= 1;
                if *recalc <= 0 {
                    *recalc = recalc_delay;
                    if far {
                        super::special::teleport_to_owner(self, &o);
                    } else {
                        self.go_to_ent(&o, *speed);
                    }
                }
            }
            Goal::Ocelot { target, attack } => {
                let Some(t) = self.ent(*target) else { return };
                self.look_at_ent(&t, 30.0, 30.0);
                let w = self.dims().0;
                let near = w * 2.0 * w * 2.0;
                let d = self.dist2_to(&t);
                let speed = if d > near && d < 16.0 { 1.33 } else if d < 225.0 { 0.6 } else { 0.8 };
                self.go_to_ent(&t, speed);
                *attack = (*attack - 1).max(0);
                if d <= near && *attack <= 0 {
                    *attack = 20;
                    self.attack(&t);
                }
            }
            Goal::Beg { player, time, .. } => {
                if let Some(e) = self.ent(*player) {
                    self.look_at_ent(&e, 10.0, pitch);
                }
                *time -= 1;
            }
            Goal::FollowFlock { recalc, .. } => super::special::flock_tick(self, recalc),
            Goal::Special(g) => super::special::tick(self, g, every),
            _ => {}
        }
    }

    /// `MeleeAttackGoal.tick`
    fn melee_tick(&mut self, m: &mut Melee) {
        let Some(t) = self.target() else { return };
        self.look_at_ent(&t, 30.0, 30.0);
        m.recalc = (m.recalc - 1).max(0);
        if (m.unseen || self.sees(&t)) && m.recalc <= 0 && (m.at == [0.0; 3] || t.dist2(m.at) >= 1.0 || self.rng().f32() < 0.05) {
            m.at = t.pos();
            m.recalc = 4 + self.rng().int(7);
            let d = self.dist2_to(&t);
            if d > 1024.0 {
                m.recalc += 10;
            } else if d > 256.0 {
                m.recalc += 5;
            }
            if !self.go_to_ent(&t, m.speed) {
                m.recalc += 15;
            }
        }
        m.attack = (m.attack - 1).max(0);
        let in_range = self.in_melee_range(&t);
        super::special::melee_attack(self, m, &t, in_range);
        if self.alive() && m.kind == MeleeKind::Zombie {
            m.raise += 1;
            self.aim().aggressive = m.raise >= 5 && m.attack < 10;
        }
    }

    /// `isWithinMeleeAttackRange`
    pub fn in_melee_range(&self, t: &Ent) -> bool {
        const REACH: f64 = 0.828_427_124_746_190_1; // sqrt(2.04) - 0.6
        let r = (2.04f32 as f64).sqrt() - 0.6f32 as f64;
        let _ = REACH;
        let b = self.bb();
        let b = if self.name() == "ravager" {
            Aabb { min: [b.min[0] + 0.05, b.min[1], b.min[2] + 0.05], max: [b.max[0] - 0.05, b.max[1], b.max[2] - 0.05] }
        } else {
            b
        };
        Aabb { min: [b.min[0] - r, b.min[1], b.min[2] - r], max: [b.max[0] + r, b.max[1], b.max[2] + r] }.intersects(&t.bb())
    }

    pub fn follow_range(&self) -> f64 {
        self.attr(attr::FOLLOW_RANGE)
    }

    /// `TargetGoal.canReach`
    fn can_reach(&mut self, e: &Ent) -> bool {
        let Some(p) = self.path_to_ent(e, 0) else { return false };
        let Some(n) = p.nodes.last() else { return false };
        let b = e.block();
        let (dx, dz) = (n.x - b.x, n.z - b.z);
        (dx * dx + dz * dz) as f64 <= 2.25
    }

    /// `PanicGoal.shouldPanic`: the last damage is of a kind that scares.
    fn panics(&self, environmental: bool) -> bool {
        let m = self.m();
        m.last_damage.is_some_and(|(kind, t)| {
            let tag = if environmental { "panic_environmental_causes" } else { "panic_causes" };
            self.now.saturating_sub(t) <= 40 && crate::vanilla::damage_data::has_tag(kind, tag)
        })
    }

    fn is_panicking(&self, id: i32) -> bool {
        super::index_of(self.g, id)
            .and_then(|i| self.g.mobs[i].ai.as_ref())
            .is_some_and(|a| a.goals.iter().any(|s| s.running && matches!(s.goal, Goal::Panic { .. })))
    }

    pub fn find_water(&self, h: i32, v: i32) -> Option<BlockPos> {
        let b = self.block();
        if !atomic_data::collision_boxes(self.state(b)).is_empty() {
            return None;
        }
        let mut best: Option<(i32, BlockPos)> = None;
        for y in -v..=v {
            for x in -h..=h {
                for z in -h..=h {
                    let q = BlockPos::new(b.x + x, b.y + y, b.z + z);
                    let d = x.abs() + y.abs() + z.abs();
                    if best.is_none_or(|b| d < b.0) && state_bits::fluid_kind(self.state(q)) == 1 {
                        best = Some((d, q));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    pub fn ridden(&self) -> bool {
        self.m().rider.is_some()
    }

    /// Any helmet keeps the sun away.
    pub fn has_helmet(&self) -> bool {
        self.m().equipment.as_ref().is_some_and(|e| !e[5].is_empty())
    }

    pub fn holding(&self, item: &str) -> bool {
        self.m()
            .equipment
            .as_ref()
            .is_some_and(|e| e[..2].iter().any(|s| !s.is_empty() && atomic_protocol::items::item_name(s.item_id) == item))
    }

    fn on_grass(&self, b: BlockPos) -> bool {
        atomic_data::block_def_for_state(self.state(BlockPos::new(b.x, b.y - 1, b.z))).name == "grass_block"
    }

    fn holds_meat(&self, e: &Ent) -> bool {
        let tame = self.m().owner().is_some();
        self.g.players.get(&e.id).is_some_and(|p| {
            [p.inventory.hotbar_slot(p.held_slot), p.inventory.slots[45]].iter().any(|s| {
                !s.is_empty()
                    && (atomic_protocol::items::item_name(s.item_id) == "bone" && !tame || Tempt::Tag("wolf_food").is(s.item_id))
            })
        })
    }

    pub fn owner_ent(&self) -> Option<Ent> {
        self.m().owner().and_then(|o| self.ent(o)).filter(|e| e.alive)
    }

    fn recently_hurt(&self, player: i32) -> bool {
        self.hurt_memory(player).0.is_some()
    }

    /// `(last hurt by, last hurt)` of a player, forgotten after 100 ticks.
    fn hurt_memory(&self, player: i32) -> (Option<(i32, u64)>, Option<(i32, u64)>) {
        let fresh = |v: Option<(i32, u64)>| v.filter(|v| self.now.saturating_sub(v.1) <= 100);
        self.g.players.get(&player).map_or((None, None), |p| (fresh(p.last_hurt_by), fresh(p.last_hurt_mob)))
    }
}

fn ent_owner(c: &Cx, id: i32) -> Option<i32> {
    super::index_of(c.g, id).and_then(|i| c.g.mobs[i].owner())
}

impl Goal {
    fn interruptible(&self) -> bool {
        !matches!(self, Goal::Nearest { .. } if false) && !matches!(self, Goal::Special(s) if !s.interruptible())
    }
}

/// Entities by id even if they are in another dimension.
#[allow(dead_code)]
pub fn any_ent(c: &Cx, id: i32) -> Option<Ent> {
    ent(c.g, id)
}

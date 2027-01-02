//! `registerGoals`, controls, navigation and path costs of every mob.

use super::control::{Look, LookKind, Move, MoveKind};
use super::goals::{avoid, hurt_by, look_at, melee, nearest, slot, stroll, Class, Goal, MeleeKind, Pred, Slot, Tempt};
use super::bees::Buzz;
use super::foxes::Trick;
use super::habits::{errand, Habit, What};
use super::pandas::Mood;
use super::illagers::{Raiding, Spell};
use super::nav::{Nav, NavKind};
use super::path::{PathType, DEFAULT_MALUS};
use super::special::{Special, SpecialGoal as S};
use super::wanderers::Trading;
use super::{MobAi, Rng, Sent};
use crate::mob_ai::WorldMob;
use atomic_protocol::types::BlockPos;

struct B {
    goals: Vec<Slot>,
    targets: Vec<Slot>,
}

impl B {
    fn g(&mut self, prio: i32, goal: Goal) -> &mut Self {
        self.goals.push(slot(prio, goal));
        self
    }
    fn t(&mut self, prio: i32, goal: Goal) -> &mut Self {
        self.targets.push(slot(prio, goal));
        self
    }
    fn s(&mut self, prio: i32, goal: S) -> &mut Self {
        self.g(prio, Goal::Special(goal))
    }

    /// Farm animals: panic, breed, follow food and parents, wander, look around.
    fn animal(&mut self, panic: f64, breed: f64, tempt: f64, food: &'static str, follow: f64, walk: f64) -> &mut Self {
        self.g(0, Goal::Float)
            .g(1, panic_goal(panic))
            .g(2, breed_goal(breed))
            .g(3, tempt_goal(tempt, Tempt::Tag(food), false))
            .g(4, Goal::FollowParent { speed: follow, parent: 0, recalc: 0 })
            .g(5, stroll(walk))
            .g(6, look_at(Class::Player, 6.0))
            .g(7, look_around())
    }

    fn h(&mut self, prio: i32, h: Habit) -> &mut Self {
        self.s(prio, S::Habit(h))
    }

    fn zombie(&mut self, villagers: bool) -> &mut Self {
        self.h(4, errand(What::Trample)).h(1, door(240)).h(6, village()).g(8, look_at(Class::Player, 8.0))
            .g(8, look_around())
            .g(2, melee(1.0, false, MeleeKind::Zombie))
            .g(7, stroll(1.0))
            .t(1, Goal::HurtBy { ignore: None, alert: true, ignore_alert: Some(Class::Is("zombified_piglin")), at: 0, unseen: 0, found: 0 })
            .t(2, nearest(Class::Player, true));
        if villagers {
            self.t(3, nearest(Class::AbstractVillager, false));
        }
        self.t(3, nearest(Class::Is("iron_golem"), true)).t(5, nearest(Class::BabyTurtle, true))
    }

    fn skeleton(&mut self, bow: bool, interval: i32) -> &mut Self {
        self.g(2, Goal::RestrictSun)
            .g(3, Goal::FleeSun { speed: 1.0, to: [0.0; 3] })
            .g(3, avoid(Class::Is("wolf"), 6.0, 1.0, 1.2));
        if bow {
            self.g(4, bow_goal(1.0, interval, 15.0));
        } else {
            self.g(4, melee(1.2, false, MeleeKind::Plain));
        }
        self.g(5, stroll(1.0))
            .g(6, look_at(Class::Player, 8.0))
            .g(6, look_around())
            .t(1, hurt_by(false))
            .t(2, nearest(Class::Player, true))
            .t(3, nearest(Class::Is("iron_golem"), true))
            .t(3, nearest(Class::BabyTurtle, true))
    }

    /// What every raider does, before the goals of its kind.
    fn raids(&mut self) -> &mut Self {
        for (prio, goal) in super::illagers::shared() {
            self.s(prio, S::Raiding(goal));
        }
        self
    }

    fn casts(&mut self, prio: i32, spell: Spell) -> &mut Self {
        self.s(prio, S::Raiding(Raiding::Cast { spell, delay: 0, next: 0, last: 0 }))
    }

    fn raider(&mut self) -> &mut Self {
        self.t(1, Goal::HurtBy { ignore: Some(Class::Raider), alert: true, ignore_alert: None, at: 0, unseen: 0, found: 0 })
    }
}

fn panic_goal(speed: f64) -> Goal {
    Goal::Panic { speed, environmental: false, to: [0.0; 3] }
}

fn breed_goal(speed: f64) -> Goal {
    Goal::Breed { speed, partner: 0, time: 0 }
}

fn tempt_goal(speed: f64, item: Tempt, scare: bool) -> Goal {
    Goal::Tempt { speed, item, scare, player: 0, calm: 0, seen: [0.0; 3], rot: (0.0, 0.0) }
}

fn look_around() -> Goal {
    Goal::LookAround { x: 0.0, z: 0.0, time: 0 }
}

fn random_stroll(speed: f64, interval: i32) -> Goal {
    Goal::Stroll { speed, interval, land: None, check_idle: true, to: [0.0; 3] }
}

fn stroll_with(speed: f64, prob: f32) -> Goal {
    Goal::Stroll { speed, interval: 120, land: Some(prob), check_idle: true, to: [0.0; 3] }
}

fn swim_around(speed: f64, interval: i32) -> Goal {
    Goal::Swim { speed, interval, to: [0.0; 3] }
}

fn bow_goal(speed: f64, interval: i32, radius: f32) -> Goal {
    Goal::Bow { speed, interval, radius2: radius * radius, attack: -1, see: 0, clockwise: false, back: false, strafe: -1 }
}

fn ranged(speed: f64, interval: i32, radius: f32) -> Goal {
    Goal::Ranged { speed, min: interval, max: interval, radius, target: 0, attack: -1, see: 0 }
}

fn follow_parent(speed: f64) -> Goal {
    Goal::FollowParent { speed, parent: 0, recalc: 0 }
}

fn leap(up: f32) -> Goal {
    Goal::Leap { up }
}

fn look_with(class: Class, dist: f32, prob: f32) -> Goal {
    Goal::LookAt { class, dist, prob, flat: false, at: 0, time: 0 }
}

fn nearest_if(class: Class, see: bool, pred: Pred) -> Goal {
    match nearest(class, see) {
        Goal::Nearest { class, interval, see, reach, memory, unseen, found, wild_only, .. } => {
            Goal::Nearest { class, interval, see, reach, pred, memory, unseen, found, wild_only }
        }
        g => g,
    }
}

fn wild_prey(class: Class) -> Goal {
    match nearest(class, false) {
        Goal::Nearest { class, interval, see, reach, pred, memory, unseen, found, .. } => {
            Goal::Nearest { class, interval, see, reach, pred, memory, unseen, found, wild_only: true }
        }
        g => g,
    }
}

fn every_scan(class: Class, see: bool, interval: i32, memory: i32) -> Goal {
    match nearest(class, see) {
        Goal::Nearest { class, see, reach, pred, unseen, found, wild_only, .. } => {
            Goal::Nearest { class, interval, see, reach, pred, memory, unseen, found, wild_only }
        }
        g => g,
    }
}

fn follow_owner(speed: f64, start: f32, stop: f32) -> Goal {
    Goal::FollowOwner { speed, start, stop, recalc: 0, water: 0.0 }
}

fn reset_anger(alert: bool) -> Goal {
    Goal::ResetAnger { alert, at: 0 }
}

fn door(takes: i32) -> Habit {
    Habit::Door { takes, at: BlockPos::new(0, 0, 0), way: [0.0; 2], time: 0, last: -1, passed: false }
}

fn village() -> Habit {
    Habit::Village { to: BlockPos::new(0, 0, 0), seen: [0; 8], n: 0 }
}

fn avoid_if(class: Class, dist: f32, walk: f64, sprint: f64, pred: Pred) -> Goal {
    match avoid(class, dist, walk, sprint) {
        Goal::Avoid { class, dist, walk, sprint, from, path, .. } => Goal::Avoid { class, dist, walk, sprint, pred, from, path },
        g => g,
    }
}

/// AI state of a mob that starts ticking.
/// `getMaxAirSupply`
pub fn max_air(name: &str) -> i16 {
    match name {
        "axolotl" => 6000,
        "dolphin" => 4800,
        _ => 300,
    }
}

pub fn create_ai(m: &WorldMob, now: u64) -> MobAi {
    let mut rng = Rng(now ^ (m.entity_id as u64) << 32 ^ m.uuid.as_u128() as u64);
    rng.next();
    let name = m.def().name;
    let mut b = B { goals: Vec::new(), targets: Vec::new() };
    let mut malus = DEFAULT_MALUS;
    let mut nav = NavKind::Ground;
    let mut mv = MoveKind::Ground;
    let mut look = LookKind::Normal;
    let mut special = Special::None;
    let mut float = false;
    let mut cost = |t: PathType, v: f32| malus[t as usize] = v;
    let equipped = |item: &str| {
        m.equipment.as_ref().is_some_and(|e| e[..2].iter().any(|s| !s.is_empty() && atomic_protocol::items::item_name(s.item_id) == item))
    };
    if matches!(m.def().category, atomic_data::MobCategory::Creature) {
        // Animal: fire is a danger worth walking around
        cost(PathType::DangerFire, 16.0);
        cost(PathType::DamageFire, -1.0);
    }
    match name {
        "cow" | "mooshroom" => {
            b.animal(2.0, 1.0, 1.25, "cow_food", 1.25, 1.0);
        }
        "pig" => {
            special = Special::Steered(Default::default());
            b.g(0, Goal::Float)
                .g(1, panic_goal(1.25))
                .g(3, breed_goal(1.0))
                .g(4, tempt_goal(1.2, Tempt::Item("carrot_on_a_stick"), false))
                .g(4, tempt_goal(1.2, Tempt::Tag("pig_food"), false))
                .g(5, follow_parent(1.1))
                .g(6, stroll(1.0))
                .g(7, look_at(Class::Player, 6.0))
                .g(8, look_around());
        }
        "sheep" => {
            b.g(0, Goal::Float)
                .g(1, panic_goal(1.25))
                .g(2, breed_goal(1.0))
                .g(3, tempt_goal(1.1, Tempt::Tag("sheep_food"), false))
                .g(4, follow_parent(1.1))
                .g(5, Goal::EatBlock { time: 0 })
                .g(6, stroll(1.0))
                .g(7, look_at(Class::Player, 6.0))
                .g(8, look_around());
        }
        "chicken" => {
            cost(PathType::Water, 0.0);
            b.animal(1.4, 1.0, 1.0, "chicken_food", 1.1, 1.0);
        }
        "goat" | "armadillo" | "sniffer" | "camel" | "axolotl" | "frog" | "tadpole" | "allay" => {
            float = !matches!(name, "axolotl" | "tadpole");
            special = Special::Beast(super::beasts::State { scute: rng.int(6000) + 6000, ..Default::default() });
            match name {
                "goat" => {
                    cost(PathType::PowderSnow, -1.0);
                    cost(PathType::DangerPowderSnow, -1.0);
                }
                "axolotl" => {
                    nav = NavKind::Amphibious;
                    mv = MoveKind::Swim { max_x: 85.0, max_y: 10.0, water: 0.1, land: 0.5, buoyant: false };
                    look = LookKind::Swim { max: 20 };
                    cost(PathType::Water, 0.0);
                }
                "frog" => {
                    nav = NavKind::Amphibious;
                    mv = MoveKind::Swim { max_x: 85.0, max_y: 10.0, water: 0.02, land: 0.1, buoyant: true };
                    cost(PathType::Water, 4.0);
                    cost(PathType::Trapdoor, -1.0);
                }
                "tadpole" => {
                    nav = NavKind::Water;
                    mv = MoveKind::Swim { max_x: 85.0, max_y: 10.0, water: 0.02, land: 0.1, buoyant: true };
                    look = LookKind::Swim { max: 10 };
                    cost(PathType::Water, 0.0);
                }
                "allay" => {
                    nav = NavKind::Flying;
                    mv = MoveKind::Fly { max_turn: 20.0, hover: true };
                }
                "sniffer" => {
                    cost(PathType::Water, -1.0);
                    cost(PathType::DangerPowderSnow, -1.0);
                    cost(PathType::DamageCautious, -1.0);
                }
                _ => {}
            }
        }
        "rabbit" => {
            special = Special::Rabbit { ticks: 0, duration: 0, delay: 0, on_ground: false };
            mv = MoveKind::Rabbit { next: 0.0 };
            b.g(1, Goal::Float)
                .g(1, Goal::ClimbPowderSnow)
                .g(1, panic_goal(2.2))
                .g(2, breed_goal(0.8))
                .g(3, tempt_goal(1.0, Tempt::Tag("rabbit_food"), false))
                .g(4, avoid_if(Class::Player, 8.0, 2.2, 2.2, Pred::Killer))
                .g(4, avoid_if(Class::Is("wolf"), 10.0, 2.2, 2.2, Pred::Killer))
                .g(4, avoid_if(Class::Monster, 4.0, 2.2, 2.2, Pred::Killer))
                .h(5, errand(What::Garden))
                .g(6, stroll(0.6))
                .g(11, look_at(Class::Player, 10.0));
            if super::habits::evil(m) {
                // Rabbit.setVariant
                b.g(4, melee(1.4, true, MeleeKind::Plain)).t(1, hurt_by(true)).t(2, nearest(Class::Player, true)).t(2, nearest(Class::Is("wolf"), true));
            }
        }
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" => {
            b.g(1, panic_goal(1.2))
                .g(2, breed_goal(1.0))
                .g(4, follow_parent(1.0))
                .g(6, stroll(0.7))
                .g(7, look_at(Class::Player, 6.0))
                .g(8, look_around())
                .s(1, S::Crazy { to: [0.0; 3] });
            b.h(9, Habit::Rear { next: -400 });
            if !matches!(name, "skeleton_horse" | "zombie_horse") {
                b.g(0, Goal::Float).g(3, tempt_goal(1.25, Tempt::Tag("horse_tempt_items"), false));
            }
        }
        "llama" | "trader_llama" => {
            special = Special::Llama { head: None, tail: None, spat: false };
            b.g(0, Goal::Float)
                .s(1, S::Crazy { to: [0.0; 3] })
                .h(2, Habit::Caravan { speed: 2.1f32 as f64, wait: 0 })
                .g(3, ranged(1.25, 40, 20.0))
                .g(3, panic_goal(1.2))
                .g(4, breed_goal(1.0))
                .g(5, tempt_goal(1.25, Tempt::Tag("llama_tempt_items"), false))
                .g(6, follow_parent(1.0))
                .g(7, stroll(0.7))
                .g(8, look_at(Class::Player, 6.0))
                .g(9, look_around())
                .t(1, hurt_by(false))
                .t(2, wild_prey(Class::Is("wolf")));
            if name == "trader_llama" {
                b.g(1, panic_goal(2.0)).t(1, Goal::Special(S::Trading(Trading::Defend { at: 0 }))).t(2, nearest(Class::ZombieNotPiglin, true)).t(2, nearest(Class::AbstractIllager, true));
            }
        }
        "wolf" => {
            special = Special::Wolf { wet: false, shaking: None };
            cost(PathType::PowderSnow, -1.0);
            cost(PathType::DangerPowderSnow, -1.0);
            b.g(1, Goal::Float)
                .g(1, Goal::Panic { speed: 1.5, environmental: true, to: [0.0; 3] })
                .g(2, Goal::Sit)
                .g(3, avoid_if(Class::Is("llama"), 24.0, 1.5, 1.5, Pred::Strong))
                .g(4, leap(0.4))
                .g(5, melee(1.0, true, MeleeKind::Plain))
                .g(6, follow_owner(1.0, 10.0, 2.0))
                .g(7, breed_goal(1.0))
                .g(8, stroll(1.0))
                .g(9, Goal::Beg { dist: 8.0, player: 0, time: 0 })
                .g(10, look_at(Class::Player, 8.0))
                .g(10, look_around())
                .t(1, Goal::OwnerHurtBy { at: 0, found: 0 })
                .t(2, Goal::OwnerHurt { at: 0, found: 0 })
                .t(3, hurt_by(true))
                .t(4, nearest_if(Class::Player, true, Pred::Angry))
                .t(5, wild_prey(Class::WolfPrey))
                .t(6, wild_prey(Class::BabyTurtle))
                .t(7, nearest(Class::AbstractSkeleton, false))
                .t(8, reset_anger(true));
        }
        "cat" => {
            special = Special::Cat { lies: false, relaxes: false };
            b.h(3, Habit::Cuddle { owner: 0, at: BlockPos::new(0, 0, 0), time: 0 }).h(5, errand(What::Bed)).h(7, errand(What::Seat));
            b.g(1, Goal::Float)
                .g(1, panic_goal(1.5))
                .g(2, Goal::Sit)
                .g(4, tempt_goal(0.6, Tempt::Tag("cat_food"), true))
                .g(6, follow_owner(1.0, 10.0, 5.0))
                .g(8, leap(0.3))
                .g(9, Goal::Ocelot { target: 0, attack: 0 })
                .g(10, breed_goal(0.8))
                .g(11, stroll_with(0.8, 1.000_000_1e-5))
                .g(12, look_at(Class::Player, 10.0))
                .t(1, wild_prey(Class::Is("rabbit")))
                .t(1, wild_prey(Class::BabyTurtle));
            if m.owner().is_none() {
                b.g(4, avoid(Class::Player, 16.0, 0.8, 1.33));
            }
        }
        "ocelot" => {
            b.g(1, Goal::Float)
                .g(3, tempt_goal(0.6, Tempt::Tag("ocelot_food"), true))
                .g(4, avoid(Class::Player, 16.0, 0.8, 1.33))
                .g(7, leap(0.3))
                .g(8, Goal::Ocelot { target: 0, attack: 0 })
                .g(9, breed_goal(0.8))
                .g(10, stroll_with(0.8, 1.000_000_1e-5))
                .g(11, look_at(Class::Player, 10.0))
                .t(1, nearest(Class::Is("chicken"), false))
                .t(1, nearest(Class::BabyTurtle, false));
        }
        "parrot" => {
            nav = NavKind::Flying;
            mv = MoveKind::Fly { max_turn: 10.0, hover: false };
            cost(PathType::DangerFire, -1.0);
            cost(PathType::DamageFire, -1.0);
            cost(PathType::Cocoa, -1.0);
            float = true;
            b.g(0, panic_goal(1.25))
                .g(0, Goal::Float)
                .g(1, look_at(Class::Player, 8.0))
                .g(2, Goal::Sit)
                .g(2, follow_owner(1.0, 5.0, 1.0))
                .g(2, Goal::FlyAround { speed: 1.0, to: [0.0; 3] })
                .h(3, Habit::Shoulder { sat: false })
                .h(3, Habit::Follow { whom: 0, recalc: 0, water: 0.0 });
        }
        "fox" => {
            special = Special::Fox(Default::default());
            cost(PathType::DangerOther, 0.0);
            cost(PathType::DamageOther, 0.0);
            b.g(0, Goal::Float)
                .g(0, Goal::ClimbPowderSnow)
                .s(1, S::Fox(Trick::Faceplant { time: 0 }))
                .g(2, panic_goal(2.2))
                .g(3, breed_goal(1.0))
                .g(4, avoid_if(Class::Player, 16.0, 1.6, 1.4, Pred::Shy))
                .g(4, avoid_if(Class::Is("wolf"), 8.0, 1.6, 1.4, Pred::Shy))
                .g(4, avoid_if(Class::Is("polar_bear"), 8.0, 1.6, 1.4, Pred::Shy))
                .s(5, S::Fox(Trick::Stalk))
                .s(6, S::Fox(Trick::Pounce))
                .s(6, S::Fox(Trick::Shelter { wait: 100, to: [0.0; 3] }))
                .g(7, melee(1.2f32 as f64, true, MeleeKind::Fox))
                .s(7, S::Fox(Trick::Sleep { wait: rng.int(140) }))
                .g(8, follow_parent(1.25))
                .s(9, S::Fox(Trick::Village { to: BlockPos::new(0, 0, 0) }))
                .h(10, errand(What::Berries))
                .g(10, leap(0.4))
                .g(11, stroll(1.0))
                .s(11, S::Fox(Trick::Search))
                .g(12, look_at(Class::Player, 24.0))
                .s(13, S::Fox(Trick::Perch { x: 0.0, z: 0.0, time: 0, left: 0 }))
                .t(3, Goal::Special(S::Fox(Trick::Defend { at: 0, whom: 0, found: 0 })));
            for (prio, goal) in super::foxes::prey(m.variant == 1) {
                b.t(prio, goal);
            }
        }
        "panda" => {
            special = Special::Panda(Default::default());
            b.g(0, Goal::Float)
                .g(2, Goal::Panic { speed: 2.0, environmental: true, to: [0.0; 3] })
                .g(2, breed_goal(1.0))
                .g(3, melee(1.2f32 as f64, true, MeleeKind::Panda))
                .g(4, tempt_goal(1.0, Tempt::Tag("panda_food"), false))
                .g(6, avoid_if(Class::Player, 8.0, 2.0, 2.0, Pred::Worries))
                .g(6, avoid_if(Class::Monster, 4.0, 2.0, 2.0, Pred::Worries))
                .s(7, S::Panda(Mood::Sit { cooldown: 0 }))
                .s(8, S::Panda(Mood::Lie { cooldown: 0 }))
                .s(8, S::Panda(Mood::Sneeze))
                .g(9, look_at(Class::Player, 6.0))
                .g(10, look_around())
                .s(12, S::Panda(Mood::Roll))
                .g(13, follow_parent(1.25))
                .g(14, stroll(1.0))
                .t(1, hurt_by(true));
        }
        "polar_bear" => {
            special = Special::Bear { stands: false, warned: 0 };
            b.g(0, Goal::Float)
                .g(1, melee(1.25, true, MeleeKind::PolarBear))
                .g(1, Goal::Panic { speed: 2.0, environmental: true, to: [0.0; 3] })
                .g(4, follow_parent(1.25))
                .g(5, random_stroll(1.0, 120))
                .g(6, look_at(Class::Player, 6.0))
                .g(7, look_around())
                .t(1, hurt_by(false))
                .t(2, Goal::Special(S::Habit(Habit::Cubs { found: 0 })))
                .t(3, nearest_if(Class::Player, true, Pred::Angry))
                .t(4, nearest(Class::Is("fox"), true))
                .t(5, reset_anger(false));
        }
        "turtle" => {
            let home = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
            special = Special::Turtle { home, going_home: false, eggs: false, laying: 0 };
            nav = NavKind::Amphibious;
            mv = MoveKind::Turtle;
            cost(PathType::Water, 0.0);
            cost(PathType::DoorIronClosed, -1.0);
            cost(PathType::DoorWoodClosed, -1.0);
            cost(PathType::DoorOpen, -1.0);
            b.g(0, panic_goal(1.2))
                .g(1, breed_goal(1.0))
                .h(1, errand(What::Lay))
                .g(2, tempt_goal(1.1, Tempt::Tag("turtle_food"), false))
                .s(3, S::ToWater { speed: 1.0, tries: 0, at: None })
                .s(4, S::TurtleHome { speed: 1.0, stuck: false })
                .h(7, Habit::Travel { to: None, stuck: false })
                .g(8, look_at(Class::Player, 8.0))
                .g(9, random_stroll(1.0, 100));
        }
        "strider" => {
            special = Special::Steered(Default::default());
            cost(PathType::Water, -1.0);
            cost(PathType::Lava, 0.0);
            cost(PathType::DangerFire, 0.0);
            cost(PathType::DamageFire, 0.0);
            b.g(1, panic_goal(1.65))
                .g(2, breed_goal(1.0))
                .g(3, tempt_goal(1.4, Tempt::Tag("strider_tempt_items"), false))
                .s(4, S::ToLava { speed: 1.0, at: None, tries: 0 })
                .g(5, follow_parent(1.0))
                .g(7, random_stroll(1.0, 60))
                .g(8, look_at(Class::Player, 8.0))
                .g(8, look_around())
                .g(9, look_at(Class::Is("strider"), 8.0));
        }
        "bee" => {
            special = Special::Bee(Default::default());
            nav = NavKind::Flying;
            mv = MoveKind::Fly { max_turn: 20.0, hover: true };
            cost(PathType::DangerFire, -1.0);
            cost(PathType::Water, -1.0);
            cost(PathType::WaterBorder, 16.0);
            cost(PathType::Cocoa, -1.0);
            cost(PathType::Fence, -1.0);
            b.g(0, melee(1.4f32 as f64, true, MeleeKind::Bee))
                .s(1, S::Buzz(Buzz::Enter))
                .g(2, breed_goal(1.0))
                .g(3, tempt_goal(1.25, Tempt::Tag("bee_food"), false))
                .s(3, S::Buzz(Buzz::CheckHive { last: 0 }))
                .s(3, S::Buzz(Buzz::CheckFlower { last: 0, wait: 0 }))
                .s(4, S::Buzz(Buzz::Pollinate { good: 0, all: 0, sang: 0, hover: None }))
                .g(5, follow_parent(1.25))
                .s(5, S::Buzz(Buzz::Locate))
                .s(5, S::Buzz(Buzz::ToHive { travelling: 0, stuck: 0, last: 0 }))
                .s(6, S::Buzz(Buzz::ToFlower { travelling: 0 }))
                .s(7, S::Buzz(Buzz::Grow))
                .s(8, S::Buzz(Buzz::Wander))
                .g(9, Goal::Float)
                .t(1, hurt_by(true))
                .t(2, nearest_if(Class::Player, true, Pred::Angry))
                .t(3, reset_anger(true));
        }
        "bat" => {
            special = Special::Bat { resting: m.sitting, to: None };
        }
        "cod" | "salmon" | "tropical_fish" | "pufferfish" => {
            special = Special::Fish { leader: 0, followers: 0 };
            nav = NavKind::Water;
            mv = MoveKind::Fish;
            cost(PathType::Water, 0.0);
            b.g(0, panic_goal(1.25)).g(2, avoid(Class::Player, 8.0, 1.6, 1.4)).g(4, swim_around(1.0, 40));
            if matches!(name, "cod" | "salmon" | "tropical_fish") {
                b.g(5, Goal::FollowFlock { recalc: 0, next: 0 });
            } else {
                special = Special::Puffer { swells: 0, shrinks: 0 };
                b.s(1, S::Puff);
            }
        }
        "squid" | "glow_squid" => {
            special = Special::Squid { v: [0.0; 3], movement: 0.0, speed: 1.0 / (rng.f32() + 1.0) * 0.2 };
            b.s(0, S::SquidMove).s(1, S::SquidFlee { time: 0 });
        }
        "dolphin" => {
            nav = NavKind::Water;
            mv = MoveKind::Swim { max_x: 85.0, max_y: 10.0, water: 0.02, land: 0.1, buoyant: true };
            look = LookKind::Swim { max: 10 };
            cost(PathType::Water, 0.0);
            b.h(0, Habit::Breathe)
                .h(0, Habit::Land)
                .h(1, Habit::Treasure { stuck: false, to: None })
                .h(2, Habit::SwimWith { whom: 0 })
                .g(4, swim_around(1.0, 10))
                .g(4, look_around())
                .g(5, look_at(Class::Player, 6.0))
                .h(5, Habit::Leap { breached: false })
                .g(6, melee(1.2f32 as f64, true, MeleeKind::Plain))
                .h(8, Habit::Play { cooldown: 0 })
                .g(9, avoid(Class::Is("guardian"), 8.0, 1.0, 1.0))
                .t(1, Goal::HurtBy { ignore: Some(Class::Is("guardian")), alert: true, ignore_alert: None, at: 0, unseen: 0, found: 0 });
        }
        "iron_golem" => {
            special = Special::IronGolem { player_created: m.player_created };
            b.g(1, melee(1.0, true, MeleeKind::Plain))
                .g(2, Goal::ToTarget { speed: 0.9, within: 32.0, target: 0, to: [0.0; 3] })
                .s(2, S::Golem(super::golem::Duty::Back { to: [0.0; 3] }))
                .s(4, S::Golem(super::golem::Duty::Rounds { to: [0.0; 3] }))
                .s(5, S::Golem(super::golem::Duty::Flower { to: 0, time: 0 }))
                .g(7, look_at(Class::Player, 6.0))
                .g(8, look_around())
                .t(1, Goal::DefendVillage { found: 0 })
                .t(2, hurt_by(false))
                .t(3, nearest_if(Class::Player, true, Pred::Angry))
                .t(3, every_scan(Class::EnemyNoCreeper, false, 5, 60))
                .t(4, reset_anger(false));
        }
        "snow_golem" => {
            b.g(1, ranged(1.25, 20, 10.0))
                .g(2, stroll_with(1.0, 1.000_000_1e-5))
                .g(3, look_at(Class::Player, 6.0))
                .g(4, look_around())
                .t(1, nearest(Class::Enemy, true));
        }
        "villager" => {}
        "wandering_trader" => {
            let v = 0.35;
            special = Special::Trader { hidden: false };
            b.g(0, Goal::Float)
                .s(0, S::Trading(Trading::Drink { milk: false }))
                .s(0, S::Trading(Trading::Drink { milk: true }))
                .s(1, S::Trading(Trading::Stay));
            for (class, dist) in [("zombie", 8.0), ("evoker", 12.0), ("vindicator", 8.0), ("vex", 8.0), ("pillager", 15.0), ("illusioner", 12.0), ("zoglin", 10.0)] {
                b.g(1, avoid(Class::Is(class), dist, 0.5, 0.5));
            }
            b.g(1, avoid(Class::ZombieNotPiglin, 8.0, 0.5, 0.5))
                .g(1, panic_goal(0.5))
                .s(1, S::Trading(Trading::Look { time: 0 }))
                .s(2, S::Trading(Trading::Wander))
                .g(4, Goal::ToHome { speed: 0.35, to: [0.0; 3] })
                .g(8, stroll(v))
                .g(9, look_with(Class::Player, 3.0, 1.0))
                .g(10, look_at(Class::Mob, 8.0));
        }
        "zombie" | "zombie_villager" | "husk" => {
            b.zombie(true);
        }
        "drowned" => {
            special = Special::Drowned { searching: false };
            mv = MoveKind::Drowned;
            cost(PathType::Water, 0.0);
            b.h(4, errand(What::Trample))
                .h(1, Habit::IntoWater { to: [0.0; 3] })
                .h(5, errand(What::Beach))
                .h(6, Habit::Surface { stuck: false })
                .g(2, ranged(1.0, 40, 10.0))
                .g(2, melee(1.0, false, MeleeKind::Zombie))
                .g(7, random_stroll(1.0, 120))
                .g(8, look_at(Class::Player, 8.0))
                .g(8, look_around())
                .t(1, Goal::HurtBy { ignore: Some(Class::Is("drowned")), alert: true, ignore_alert: Some(Class::Is("zombified_piglin")), at: 0, unseen: 0, found: 0 })
                .t(2, nearest(Class::Player, true))
                .t(3, nearest(Class::AbstractVillager, false))
                .t(3, nearest(Class::Is("iron_golem"), true))
                .t(3, nearest(Class::Is("axolotl"), true))
                .t(5, nearest(Class::BabyTurtle, true));
        }
        "zombified_piglin" => {
            cost(PathType::Lava, 8.0);
            b.h(4, errand(What::Trample))
                .h(1, door(240))
                .g(8, look_at(Class::Player, 8.0))
                .g(8, look_around())
                .g(2, melee(1.0, false, MeleeKind::Zombie))
                .g(7, stroll(1.0))
                .t(1, hurt_by(true))
                .t(2, nearest_if(Class::Player, true, Pred::Angry))
                .t(3, reset_anger(true));
        }
        "skeleton" | "stray" => {
            b.skeleton(equipped("bow"), 40);
        }
        "bogged" => {
            b.skeleton(equipped("bow"), 70);
        }
        "wither_skeleton" => {
            cost(PathType::Lava, 8.0);
            b.t(3, nearest(Class::AbstractPiglin, true)).skeleton(equipped("bow"), 40);
        }
        "creeper" => {
            special = Special::Creeper { swell: 0, dir: -1, ignited: false };
            b.g(1, Goal::Float)
                .g(2, Goal::Swell { target: 0 })
                .g(3, avoid(Class::Is("ocelot"), 6.0, 1.0, 1.2))
                .g(3, avoid(Class::Is("cat"), 6.0, 1.0, 1.2))
                .g(4, melee(1.0, false, MeleeKind::Plain))
                .g(5, stroll(0.8))
                .g(6, look_at(Class::Player, 8.0))
                .g(6, look_around())
                .t(1, nearest(Class::Player, true))
                .t(2, hurt_by(false));
        }
        "spider" | "cave_spider" => {
            special = Special::Spider;
            nav = NavKind::Climber;
            b.g(1, Goal::Float)
                .g(2, avoid(Class::Is("armadillo"), 6.0, 1.0, 1.2))
                .g(3, leap(0.4))
                .g(4, melee(1.0, true, MeleeKind::Spider))
                .g(5, stroll(0.8))
                .g(6, look_at(Class::Player, 8.0))
                .g(6, look_around())
                .t(1, hurt_by(false))
                .t(2, nearest(Class::Player, true))
                .t(3, nearest(Class::Is("iron_golem"), true));
        }
        "enderman" => {
            special = Special::Enderman { changed: 0, stared: false, flee: false };
            cost(PathType::Water, -1.0);
            b.g(0, Goal::Float)
                .s(1, S::EndermanFreeze { target: 0 })
                .g(2, melee(1.0, false, MeleeKind::Plain))
                .g(7, stroll_with(1.0, 0.0))
                .g(8, look_at(Class::Player, 8.0))
                .g(8, look_around())
                .s(10, S::EndermanPlace)
                .s(11, S::EndermanTake)
                .t(1, Goal::Special(S::EndermanStare { pending: 0, aggro: 0, tp: 0 }))
                .t(2, hurt_by(false))
                .t(3, nearest(Class::Is("endermite"), true))
                .t(4, reset_anger(false));
        }
        "endermite" => {
            b.g(1, Goal::Float)
                .g(1, Goal::ClimbPowderSnow)
                .g(2, melee(1.0, false, MeleeKind::Plain))
                .g(3, stroll(1.0))
                .g(7, look_at(Class::Player, 8.0))
                .g(8, look_around())
                .t(1, hurt_by(true))
                .t(2, nearest(Class::Player, true));
        }
        "silverfish" => {
            special = Special::Silverfish { friends: 0 };
            b.g(1, Goal::Float)
                .g(1, Goal::ClimbPowderSnow)
                .s(3, S::SilverfishFriends)
                .g(4, melee(1.0, false, MeleeKind::Plain))
                .s(5, S::SilverfishMerge { dir: 0, merge: false, to: [0.0; 3] })
                .t(1, hurt_by(true))
                .t(2, nearest(Class::Player, true));
        }
        "slime" | "magma_cube" => {
            special = Special::Slime { on_ground: false };
            mv = MoveKind::Slime { yaw: 180.0 * m.yaw / std::f32::consts::PI, delay: 0, aggressive: false };
            look = LookKind::None;
            float = true;
            if name == "magma_cube" {
                cost(PathType::Lava, 0.0);
                cost(PathType::DangerFire, 0.0);
                cost(PathType::DamageFire, 0.0);
            }
            b.s(1, S::SlimeFloat)
                .s(2, S::SlimeAttack { tired: 0 })
                .s(3, S::SlimeTurn { yaw: 0.0, next: 0 })
                .s(5, S::SlimeJump)
                .t(1, nearest_if(Class::Player, true, Pred::Level4))
                .t(3, nearest(Class::Is("iron_golem"), true));
        }
        "ghast" => {
            mv = MoveKind::Ghast { duration: 0, careful: false };
            look = LookKind::None;
            b.s(5, S::GhastFloat { near: 0 })
                .s(7, S::GhastLook)
                .s(7, S::GhastShoot { charge: 0 })
                .t(1, nearest_if(Class::Player, true, Pred::Level4));
        }
        "happy_ghast" => {
            special = Special::Happy(super::ghasts::Happy { baby: m.is_baby, ..Default::default() });
            float = true;
            if m.is_baby {
                // Its brain does the rest.
                nav = NavKind::Flying;
                mv = MoveKind::Fly { max_turn: 180.0, hover: true };
            } else {
                mv = MoveKind::Ghast { duration: 0, careful: true };
                look = LookKind::None;
                b.g(3, Goal::Float)
                    .s(4, S::GhastTempt { player: 0, calm: 0 })
                    .s(5, S::GhastFloat { near: 16 })
                    .s(7, S::GhastLook);
            }
        }
        "blaze" => {
            special = Special::Blaze { offset: 0.5, next: 0 };
            cost(PathType::Water, -1.0);
            cost(PathType::Lava, 8.0);
            cost(PathType::DangerFire, 0.0);
            cost(PathType::DamageFire, 0.0);
            b.s(4, S::BlazeAttack { step: 0, time: 0, unseen: 0 })
                .g(5, Goal::ToHome { speed: 1.0, to: [0.0; 3] })
                .g(7, stroll_with(1.0, 0.0))
                .g(8, look_at(Class::Player, 8.0))
                .g(8, look_around())
                .t(1, hurt_by(true))
                .t(2, nearest(Class::Player, true));
        }
        "guardian" | "elder_guardian" => {
            nav = NavKind::Water;
            mv = MoveKind::Guardian;
            cost(PathType::Water, 0.0);
            let interval = if name == "guardian" { 80 } else { 400 };
            b.s(4, S::GuardianAttack { time: 0 })
                .g(5, Goal::ToHome { speed: 1.0, to: [0.0; 3] })
                .g(7, random_stroll(1.0, interval))
                .g(8, look_at(Class::Player, 8.0))
                .g(8, look_with(Class::Is("guardian"), 12.0, 0.01))
                .g(9, look_around())
                .t(1, nearest_if(Class::GuardianTarget, true, Pred::GuardianRange))
                .t(1, nearest_if(Class::Player, true, Pred::GuardianRange));
        }
        "witch" => {
            special = Special::Witch { drinking: 0, potion: 0 };
            b.raids()
                .g(1, Goal::Float)
                .g(2, ranged(1.0, 60, 10.0))
                .g(2, stroll(1.0))
                .g(3, look_at(Class::Player, 8.0))
                .g(3, look_around())
                .t(1, Goal::HurtBy { ignore: Some(Class::Raider), alert: false, ignore_alert: None, at: 0, unseen: 0, found: 0 })
                .t(2, Goal::Special(S::Raiding(Raiding::Heal { cooldown: 0 })))
                .t(3, nearest(Class::Player, true));
        }
        "phantom" => {
            mv = MoveKind::Phantom { speed: 0.1 };
            look = LookKind::None;
            special = Special::Phantom { anchor: None, to: [m.x, m.y, m.z], swoop: false };
            b.s(1, S::PhantomStrategy { next: 0 })
                .s(2, S::PhantomSweep)
                .s(3, S::PhantomCircle { angle: 0.0, distance: 0.0, height: 0.0, clockwise: 1.0 })
                .t(1, Goal::Special(S::PhantomTarget { next: 20 }));
        }
        "vex" => {
            let home = super::illagers::place(m, "bound_pos");
            special = Special::Vex { charging: false, life: m.keep.as_ref().map_or(0, |k| k.life), home };
            mv = MoveKind::Vex;
            b.g(0, Goal::Float)
                .s(4, S::VexCharge)
                .s(8, S::VexMove)
                .g(9, look_with(Class::Player, 3.0, 1.0))
                .g(10, look_at(Class::Mob, 8.0))
                .raider()
                .t(2, Goal::Special(S::Raiding(Raiding::OwnersTarget)))
                .t(3, nearest(Class::Player, true));
        }
        "pillager" => {
            special = Special::Illager { casting: 0, spell: 0, sheep: 0 };
            b.raids()
                .g(0, Goal::Float)
                .g(1, avoid(Class::Is("creaking"), 8.0, 1.0, 1.2))
                .s(2, S::Raiding(Raiding::Hold))
                .g(3, Goal::Crossbow { speed: 1.0, radius2: 64.0, state: 0, see: 0, delay: 0, path_delay: 0 })
                .g(8, random_stroll(0.6, 120))
                .g(9, look_with(Class::Player, 15.0, 1.0))
                .g(10, look_at(Class::Mob, 15.0))
                .raider()
                .t(2, nearest(Class::Player, true))
                .t(3, nearest(Class::AbstractVillager, false))
                .t(3, nearest(Class::Is("iron_golem"), true));
        }
        "vindicator" => {
            special = Special::Illager { casting: 0, spell: 0, sheep: 0 };
            b.raids()
                .g(0, Goal::Float)
                .g(1, avoid(Class::Is("creaking"), 8.0, 1.0, 1.2))
                .h(2, door(6))
                .h(3, door(0))
                .t(4, Goal::Special(S::Habit(Habit::Johnny { found: 0 })))
                .s(4, S::Raiding(Raiding::Hold))
                .g(5, melee(1.0, false, MeleeKind::Plain))
                .g(8, random_stroll(0.6, 120))
                .g(9, look_with(Class::Player, 3.0, 1.0))
                .g(10, look_at(Class::Mob, 8.0))
                .raider()
                .t(2, nearest(Class::Player, true))
                .t(3, nearest(Class::AbstractVillager, true))
                .t(3, nearest(Class::Is("iron_golem"), true));
        }
        "evoker" | "illusioner" => {
            special = Special::Illager { casting: 0, spell: 0, sheep: 0 };
            b.raids().g(0, Goal::Float).s(1, S::Raiding(Raiding::Casting));
            if name == "evoker" {
                b.g(2, avoid(Class::Player, 8.0, 0.6, 1.0))
                    .g(3, avoid(Class::Is("creaking"), 8.0, 0.6, 1.0))
                    .casts(4, Spell::Vex)
                    .casts(5, Spell::Fangs)
                    .casts(6, Spell::Wololo);
            } else {
                b.g(3, avoid(Class::Is("creaking"), 8.0, 1.0, 1.2))
                    .casts(4, Spell::Disappear)
                    .casts(5, Spell::Blindness)
                    .g(6, bow_goal(0.5, 20, 15.0));
            }
            b.g(8, random_stroll(0.6, 120))
                .g(9, look_with(Class::Player, 3.0, 1.0))
                .g(10, look_at(Class::Mob, 8.0))
                .raider()
                .t(2, every_scan(Class::Player, true, 10, 300))
                .t(3, every_scan(Class::AbstractVillager, false, 10, 300))
                .t(3, nearest(Class::Is("iron_golem"), false));
        }
        "ravager" => {
            cost(PathType::Leaves, 0.0);
            special = Special::Illager { casting: 0, spell: 0, sheep: 0 };
            b.raids()
                .g(0, Goal::Float)
                .g(4, melee(1.0, true, MeleeKind::Plain))
                .g(5, stroll(0.4))
                .g(6, look_at(Class::Player, 6.0))
                .g(10, look_at(Class::Mob, 8.0))
                .t(2, Goal::HurtBy { ignore: Some(Class::Raider), alert: true, ignore_alert: None, at: 0, unseen: 0, found: 0 })
                .t(3, nearest(Class::Player, true))
                .t(4, nearest(Class::AdultVillager, true))
                .t(4, nearest(Class::Is("iron_golem"), true));
        }
        "wither" => {
            special = Special::Wither { next: [0; 2], idle: [0; 2], heads: [0; 2], breaks: 0 };
            nav = NavKind::Flying;
            mv = MoveKind::Fly { max_turn: 10.0, hover: false };
            b.g(0, Goal::Special(S::WitherIdle))
                .g(2, ranged(1.0, 40, 20.0))
                .g(5, Goal::FlyAround { speed: 1.0, to: [0.0; 3] })
                .g(6, look_at(Class::Player, 8.0))
                .g(7, look_around())
                .t(1, hurt_by(false))
                .t(2, every_scan(Class::Player, false, 0, 60))
                .t(2, every_scan(Class::WitherTarget, false, 0, 60));
        }
        "warden" => {
            float = true;
            cost(PathType::UnpassableRail, 0.0);
            cost(PathType::DamageOther, 8.0);
            cost(PathType::PowderSnow, 8.0);
            cost(PathType::Lava, 8.0);
            cost(PathType::DamageFire, 0.0);
            cost(PathType::DangerFire, 0.0);
        }
        "piglin" | "piglin_brute" => {
            cost(PathType::DangerFire, 16.0);
            cost(PathType::DamageFire, -1.0);
        }
        "hoglin" | "zoglin" => {}
        "breeze" => {
            // Its brain does the rest.
            cost(PathType::DangerTrapdoor, -1.0);
            cost(PathType::DamageFire, -1.0);
        }
        "creaking" => {
            float = true;
            let home = super::creaking::home_of(m);
            special = Special::Creaking(super::creaking::Creak { home, ..Default::default() });
            // setTransient
            if home.is_some() {
                for t in [PathType::DamageOther, PathType::PowderSnow, PathType::Lava] {
                    cost(t, 8.0);
                }
                cost(PathType::DamageFire, 0.0);
                cost(PathType::DangerFire, 0.0);
            }
        }
        "shulker" => {
            look = LookKind::KeepPitch;
            use super::shulkers::Shell;
            b.g(1, look_at(Class::Player, 8.0))
                .s(4, S::Shell(Shell::Attack { time: 0 }))
                .s(7, S::Shell(Shell::Peek { time: 0 }))
                .g(8, look_around())
                .t(1, hurt_by(true))
                .t(2, nearest_if(Class::Player, true, Pred::ShellReach));
        }
        "giant" => {}
        _ => {
            b.g(0, Goal::Float).g(5, stroll(1.0)).g(6, look_at(Class::Player, 6.0)).g(7, look_around());
            if m.is_hostile() {
                b.g(2, melee(1.0, false, MeleeKind::Plain)).t(1, hurt_by(false)).t(2, nearest(Class::Player, true));
            }
        }
    }
    // Baby animals and floaters keep their heads above water.
    let mut n = Nav::new(nav);
    n.can_float = float || name == "villager" || b.goals.iter().any(|s| matches!(s.goal, Goal::Float));
    if super::hurt::note(m, "CanBreakDoors") != 0.0 {
        n.open_doors = true;
    }
    if matches!(name, "wolf" | "villager" | "wandering_trader" | "vindicator" | "piglin" | "piglin_brute") {
        n.open_doors = matches!(name, "villager" | "wandering_trader" | "vindicator" | "piglin" | "piglin_brute");
    }
    let yaw = m.yaw;
    MobAi {
        rng,
        tick_count: 0,
        pitch: m.laid,
        head_yaw: yaw,
        body_yaw: yaw,
        on_ground: false,
        h_collision: false,
        in_water: false,
        in_lava: false,
        eye_in_water: false,
        water_h: 0.0,
        lava_h: 0.0,
        fall_distance: 0.0,
        gallop: 0,
        fly_dist: 0.0,
        next_flap: 1.0,
        stuck: [0.0; 3],
        in_powder_snow: false,
        was_in_powder_snow: false,
        frozen_ticks: 0,
        soaked: super::raids::note(m, "InWaterTime").unwrap_or(0),
        air: max_air(name),
        xxa: 0.0,
        yya: 0.0,
        zza: 0.0,
        speed: 0.0,
        jumping: false,
        no_jump_delay: 0,
        impulse: false,
        follow: None,
        bar: 1.0,
        pose: 0,
        celebrating: false,
        sits: m.sitting,
        size: {
            // A scale takes effect with the second tick.
            let (w, h, _) = super::dims(m);
            let k = super::attribute(m, crate::vanilla::attributes::attr::SCALE);
            [w / k, h / k]
        },
        sent_gear: None,
        boots: super::ItemStack::EMPTY,
        soul: 0,
        grudge: Default::default(),
        darts: Default::default(),
        unsent: false,
        sent_attributes: Vec::new(),
        no_physics: false,
        frictionless: false,
        old: [m.x, m.y, m.z],
        swing: 0,
        mv: Move { kind: mv, ..Default::default() },
        look: Look { kind: look, yaw_speed: 10.0, pitch_speed: 40.0, ..Default::default() },
        body: Default::default(),
        jump: false,
        nav: n,
        goals: b.goals,
        targets: b.targets,
        disabled: 0,
        target: None,
        aggressive: false,
        using: 0,
        seen: Vec::new(),
        malus,
        special,
        sent: Sent::default(),
        ambient_time: 0,
        move_dist: 0.0,
        next_step: 1.0,
    }
}

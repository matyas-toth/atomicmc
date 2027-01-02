//! What single kinds of mobs do beyond the shared goals.

use atomic_world::sculk::Event;
use super::control::{MoveKind, Op};
use super::goals::{half, is_enemy, Class, Melee, MeleeKind, Pred, COMBAT, JUMP, LOOK, MOVE, TARGET};
use super::nav::bottom_center;
use super::{cos, rotate_towards, sin, wrap_degrees, yaw_to, Cx, Ent, RAD};
use crate::combat::effect_id;
use crate::mob_ai::{MobExtra, ProjectileKind, WorldMob};
use crate::vanilla::attributes::attr;
use crate::vanilla::blast::{Blast, Interaction};
use crate::vanilla::gamerules::rule;
use crate::vanilla::nbt::Tag;
use atomic_data::state_bits;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::physics::{block_collisions, clip_outline, ClipFluid};
use atomic_world::vredstone::{rel, tagged, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use std::f64::consts::FRAC_PI_2;

/// State only one kind of mob has.
#[derive(Debug, Clone, Copy, Default)]
pub enum Special {
    #[default]
    None,
    Creeper { swell: i32, dir: i32, ignited: bool },
    Spider,
    /// `isWet`, and `shakeAnim` while it shakes
    Wolf { wet: bool, shaking: Option<f32> },
    Enderman { changed: u32, stared: bool, flee: bool },
    Slime { on_ground: bool },
    Blaze { offset: f32, next: i32 },
    Phantom { anchor: Option<BlockPos>, to: [f64; 3], swoop: bool },
    Rabbit { ticks: u8, duration: u8, delay: u8, on_ground: bool },
    Drowned { searching: bool },
    Turtle { home: BlockPos, going_home: bool, eggs: bool, laying: u16 },
    IronGolem { player_created: bool },
    Bat { resting: bool, to: Option<BlockPos> },
    Bee(super::bees::Bee),
    Squid { v: [f32; 3], movement: f32, speed: f32 },
    Fish { leader: i32, followers: u8 },
    Vex { charging: bool, life: i32, home: Option<BlockPos> },
    Silverfish { friends: i32 },
    /// `breaks`: ticks until it breaks the blocks around it
    Wither { next: [u16; 2], idle: [u16; 2], heads: [i32; 2], breaks: u8 },
    Witch { drinking: u8, potion: u8 },
    /// Ticks a spell still takes, which one, and the sheep it is about.
    Illager { casting: i32, spell: u8, sheep: i32 },
    Trader { hidden: bool },
    Beast(super::beasts::State),
    Creaking(super::creaking::Creak),
    Fox(super::foxes::Fox),
    Happy(super::ghasts::Happy),
    Steered(super::steered::Steered),
    Panda(super::pandas::Panda),
    Cat { lies: bool, relaxes: bool },
    /// Who goes ahead of it and who follows it in a caravan
    Llama { head: Option<i32>, tail: Option<i32>, spat: bool },
    /// Polar bears on their hind legs
    Bear { stands: bool, warned: u8 },
    /// `inflateCounter`, `deflateTimer`
    Puffer { swells: i32, shrinks: i32 },
}

/// Goals of single kinds of mobs.
#[derive(Debug, Clone, Copy)]
pub enum SpecialGoal {
    EndermanFreeze { target: i32 },
    EndermanStare { pending: i32, aggro: i32, tp: i32 },
    EndermanPlace,
    EndermanTake,
    Golem(super::golem::Duty),
    SlimeFloat,
    SlimeAttack { tired: i32 },
    SlimeTurn { yaw: f32, next: i32 },
    SlimeJump,
    GhastLook,
    GhastShoot { charge: i32 },
    GhastFloat { near: i32 },
    BlazeAttack { step: i32, time: i32, unseen: i32 },
    GuardianAttack { time: i32 },
    VexCharge,
    VexMove,
    PhantomTarget { next: i32 },
    PhantomStrategy { next: i32 },
    PhantomCircle { angle: f32, distance: f32, height: f32, clockwise: f32 },
    PhantomSweep,
    SilverfishFriends,
    SilverfishMerge { dir: u8, merge: bool, to: [f64; 3] },
    SquidMove,
    SquidFlee { time: i32 },
    /// Turtles and drowned looking for water
    ToWater { speed: f64, tries: i32, at: Option<BlockPos> },
    TurtleHome { speed: f64, stuck: bool },
    ToLava { speed: f64, at: Option<BlockPos>, tries: i32 },
    /// `RunAroundLikeCrazyGoal`
    Crazy { to: [f64; 3] },
    /// Golems walk about their village more slowly and stay near players.
    WitherIdle,
    Raiding(super::illagers::Raiding),
    Trading(super::wanderers::Trading),
    Buzz(super::bees::Buzz),
    Shell(super::shulkers::Shell),
    Fox(super::foxes::Trick),
    Panda(super::pandas::Mood),
    Habit(super::habits::Habit),
    /// `PufferfishPuffGoal`
    Puff,
    /// `TemptGoal.ForNonPathfinders`
    GhastTempt { player: i32, calm: i32 },
}

impl SpecialGoal {
    pub fn traits(&self) -> (u8, bool) {
        use SpecialGoal::*;
        match self {
            EndermanFreeze { .. } => (JUMP | MOVE, false),
            EndermanStare { .. } | PhantomTarget { .. } => (TARGET, false),
            EndermanPlace | EndermanTake | SilverfishFriends | SquidMove => (0, false),
            SquidFlee { .. } => (0, true),
            SlimeFloat => (JUMP | MOVE, true),
            SlimeAttack { .. } => (LOOK, true),
            SlimeTurn { .. } => (LOOK, false),
            SlimeJump => (JUMP | MOVE, false),
            GhastLook => (LOOK, true),
            GhastShoot { .. } => (0, true),
            GhastFloat { .. } => (MOVE, false),
            BlazeAttack { .. } | GuardianAttack { .. } => (MOVE | LOOK, true),
            VexCharge => (MOVE, true),
            VexMove => (MOVE, false),
            PhantomStrategy { .. } => (0, false),
            PhantomCircle { .. } | PhantomSweep => (MOVE, false),
            SilverfishMerge { .. } => (MOVE, false),
            ToWater { .. } | TurtleHome { .. } | ToLava { .. } | Crazy { .. } => (MOVE, false),
            WitherIdle => (MOVE | JUMP | LOOK, false),
            Raiding(g) => super::illagers::traits(g),
            Trading(g) => super::wanderers::traits(g),
            Buzz(g) => super::bees::traits(g),
            Shell(g) => super::shulkers::traits(g),
            Golem(d) => super::golem::traits(d),
            Fox(t) => super::foxes::traits(t),
            Panda(t) => super::pandas::traits(t),
            Habit(h) => super::habits::traits(h),
            Puff => (0, false),
            GhastTempt { .. } => (MOVE | LOOK, false),
        }
    }

    pub fn interruptible(&self) -> bool {
        match self {
            SpecialGoal::Fox(super::foxes::Trick::Pounce) => false,
            SpecialGoal::Panda(super::pandas::Mood::Roll | super::pandas::Mood::Sneeze) => false,
            SpecialGoal::Habit(h) => super::habits::interruptible(h),
            _ => true,
        }
    }
}

pub fn sitting(c: &Cx) -> bool {
    c.m().sitting
}

pub fn wants_to_attack(c: &Cx, t: &Ent, owner: i32) -> bool {
    let n = atomic_data::entity_def(t.kind).map_or("", |d| d.name);
    if t.player {
        return t.id != owner;
    }
    !matches!(n, "creeper" | "ghast" | "armor_stand")
        && !super::index_of(c.g, t.id).is_some_and(|i| c.g.mobs[i].owner() == Some(owner) || c.g.mobs[i].saddled())
}

/// `getLightLevelDependentMagicValue`
fn brightness(c: &Cx) -> f32 {
    let p = c.pos();
    c.light_cost(BlockPos::new(p[0].floor() as i32, c.eye_y().floor() as i32, p[2].floor() as i32)) + 0.5
}

pub fn target_allowed(c: &mut Cx, class: Class) -> bool {
    match c.name() {
        "spider" | "cave_spider" => brightness(c) < 0.5,
        "witch" => matches!(class, Class::Raider) || true,
        "zombified_piglin" | "wolf" | "polar_bear" | "iron_golem" if class == Class::Player => c.m().anger_ticks > 0,
        "bee" => c.m().anger_ticks > 0 && !matches!(c.ai().special, Special::Bee(b) if b.stung > 0),
        "drowned" if class == Class::Player => true,
        _ => true,
    }
}

pub fn melee_allowed(c: &mut Cx, kind: MeleeKind) -> bool {
    match kind {
        MeleeKind::Spider => !c.ridden(),
        MeleeKind::Bee => c.m().anger_ticks > 0 && !matches!(c.ai().special, Special::Bee(b) if b.stung > 0),
        MeleeKind::Fox => !c.m().sitting && !super::foxes::is(c, super::foxes::SLEEPS | super::foxes::CROUCHES | super::foxes::STUCK),
        MeleeKind::Panda => super::pandas::free(c),
        MeleeKind::PolarBear => true,
        _ => !sitting(c),
    }
}

pub fn melee_continues(c: &mut Cx, kind: MeleeKind, _t: &Ent) -> bool {
    match kind {
        MeleeKind::Spider => {
            if brightness(c) >= 0.5 && c.rng().int(100) == 0 {
                c.set_target(None);
                return false;
            }
            true
        }
        MeleeKind::Bee => melee_allowed(c, kind),
        _ => true,
    }
}

pub fn melee_stopped(c: &mut Cx, kind: MeleeKind) {
    if kind == MeleeKind::PolarBear {
        super::habits::rears_up(c, false);
    }
}

/// `MeleeAttackGoal.checkAndPerformAttack`
pub fn melee_attack(c: &mut Cx, m: &mut Melee, t: &Ent, in_range: bool) {
    if m.kind == MeleeKind::PolarBear {
        let hits = m.attack <= 0 && in_range && c.sees(t);
        let near = t.w + 3.0;
        if hits {
            m.attack = 20;
            c.attack(t);
            super::habits::rears_up(c, false);
        } else if c.dist2_to(t) < near * near {
            if m.attack <= 0 {
                super::habits::rears_up(c, false);
                m.attack = 20;
            }
            if m.attack <= 10 {
                super::habits::rears_up(c, true);
                super::habits::warns(c);
            }
        } else {
            m.attack = 20;
            super::habits::rears_up(c, false);
        }
        return;
    }
    if m.attack > 0 || !in_range || !c.sees(t) {
        return;
    }
    m.attack = 20;
    if m.kind == MeleeKind::Fox {
        c.attack(t);
        c.sound("entity.fox.bite", 1.0, 1.0);
        return;
    }
    if m.kind == MeleeKind::Panda && !super::pandas::aggressive(c.m()) {
        super::pandas::bites(c.mm());
    }
    c.swing();
    c.attack(t);
}

/// What kinds do to those they hit, besides hurting.
pub fn struck(c: &mut Cx, t: &Ent) {
    let dif = c.difficulty() as i32;
    let hard = |c: &Cx| c.g.birth_at(c.dim, c.pos(), super::birth::Reason::Event).effective;
    match c.name() {
        // Burning zombies set their victim on fire.
        "zombie" | "husk" | "zombie_villager" | "drowned" => {
            if c.m().equipment.as_ref().is_some_and(|e| !e[0].is_empty()) {
                return;
            }
            let f = hard(c);
            if c.m().fire_ticks > 0 && c.rng().f32() < f * 0.3 {
                ignite(c, t.id, 2 * f as i32 * 20);
            }
            if c.name() == "husk" {
                c.rt.add_effect(c.g, t.id, effect_id::HUNGER, 0, 140 * f as i32);
            }
        }
        "cave_spider" => {
            let secs = [0, 0, 7, 15][dif.clamp(0, 3) as usize];
            if secs > 0 {
                c.rt.add_effect(c.g, t.id, effect_id::POISON, 0, secs * 20);
            }
        }
        "wither_skeleton" => c.rt.add_effect(c.g, t.id, effect_id::WITHER, 0, 200),
        "bee" => {
            crate::vanilla::enchants::sticks(c.g, t.id, true);
            let secs = [0, 0, 10, 18][dif.clamp(0, 3) as usize];
            if secs > 0 {
                c.rt.add_effect(c.g, t.id, effect_id::POISON, 0, secs * 20);
            }
            if let Special::Bee(b) = &mut c.aim().special {
                b.stung = 1;
            }
            super::angry::calm(c.mm());
            c.sound("entity.bee.sting", 1.0, 1.0);
        }
        _ => {}
    }
}

fn ignite(c: &mut Cx, id: i32, ticks: i32) {
    c.rt.set_alight(c.g, id, ticks);
}

pub fn ranged_allowed(c: &Cx) -> bool {
    match c.name() {
        "drowned" => c.holding("trident"),
        "witch" => !matches!(c.ai().special, Special::Witch { drinking, .. } if drinking > 0),
        _ => true,
    }
}

/// `BowItem.getPowerForTime`
pub fn bow_power(ticks: i32) -> f32 {
    let f = ticks as f32 / 20.0;
    ((f * f + f * 2.0) / 3.0).min(1.0)
}

/// `Projectile.shoot`: direction, speed and inaccuracy.
fn aim(c: &mut Cx, d: [f64; 3], speed: f64, spread: f64) -> [f64; 3] {
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-7);
    // RandomSource.triangle(0, 0.0172275 * inaccuracy)
    let k = 0.017_227_5 * spread;
    let r = c.rng();
    let mut t = || k * (r.f64() - r.f64());
    [(d[0] / len + t()) * speed, (d[1] / len + t()) * speed, (d[2] / len + t()) * speed]
}

pub fn projectile(c: &mut Cx, at: [f64; 3], v: [f64; 3], damage: f32, kind: ProjectileKind, item: ItemStack) {
    let (id, dim) = (c.id, c.dim);
    c.rt.spawn_projectile_locked(c.g, id, dim, at[0], at[1], at[2], v[0], v[1], v[2], damage, kind);
    if let Some(a) = c.g.arrows.last_mut().filter(|a| a.shooter_id == id) {
        a.item = item;
    }
}

/// `Projectile.spawnProjectileUsingShoot`
#[allow(clippy::too_many_arguments)]
pub fn blow(c: &mut Cx, at: [f64; 3], d: [f64; 3], speed: f64, spread: f64, kind: ProjectileKind, item: ItemStack) {
    let v = aim(c, d, speed, spread);
    projectile(c, at, v, 0.0, kind, item);
}

fn potion(name: &str, item: &str) -> ItemStack {
    let id = atomic_data::item_id_by_name(item).unwrap_or(0) as i32;
    let mut s = ItemStack::new(id, 1);
    if let Some(p) = atomic_data::POTIONS.iter().position(|p| p.name == name) {
        s.set_potion(Some(p as u8));
    }
    s
}

/// An arrow with an effect of its own (`Arrow.addEffect`)
fn laced(effect: &str, ticks: i32) -> ItemStack {
    let mut s = ItemStack::new(atomic_data::item_id_by_name("arrow").unwrap_or(0) as i32, 1);
    s.set_component("potion_contents", &format!("{{custom_effects:[{{id:\"minecraft:{effect}\",duration:{ticks},show_icon:1b}}]}}"));
    s
}

/// What a crossbow sounds like while it is wound up (`CrossbowItem.onUseTick`, `releaseUsing`).
pub fn winds_up(c: &mut Cx) {
    let (s, v) = match c.ai().using {
        6 => ("start", 0.5),
        14 => ("middle", 0.5),
        26 => ("end", 1.0),
        _ => return,
    };
    let p = c.pos();
    let end = s == "end";
    let pitch = if end { 1.0 / (c.rng().f32() * 0.5 + 1.0) + 0.2 } else { 1.0 };
    c.g.play_sound(c.dim, (p[0], p[1], p[2]), &format!("item.crossbow.loading_{s}"), if end { 5 } else { 7 }, v, pitch, None, c.rt.compression());
}

/// `RangedAttackMob.performRangedAttack`
pub fn shoot(c: &mut Cx, t: &Ent, power: f32) {
    let p = c.pos();
    let (_, h, eye) = c.dims();
    let (dx, dz) = (t.x - p[0], t.z - p[2]);
    let flat = (dx * dx + dz * dz).sqrt();
    let dif = c.difficulty() as f64;
    let name = c.name();
    match name {
        "skeleton" | "stray" | "bogged" | "wither_skeleton" | "illusioner" | "pillager" | "piglin" => {
            let y = p[1] + eye - 0.1f32 as f64;
            let dy = t.y + t.h * (1.0 / 3.0) - y;
            let speed = if name == "pillager" || name == "piglin" { 1.6 } else { 1.6 };
            let v = aim(c, [dx, dy + flat * 0.2f32 as f64, dz], speed, 14.0 - dif * 4.0);
            // AbstractArrow.setBaseDamageFromMob
            let g = c.rng().gaussian();
            let damage = power as f64 * 2.0 + 0.11 * dif + 0.57425 * (c.rng().f64() - c.rng().f64()) + g * 0.0;
            let mut item = ItemStack::EMPTY;
            if name == "stray" {
                item = laced("slowness", 600);
            } else if name == "bogged" {
                item = laced("poison", 100);
            }
            let fire = name == "wither_skeleton";
            projectile(c, [p[0], y, p[2]], v, damage as f32, ProjectileKind::Arrow { punch: 0, flame: fire, pierce_left: 0 }, item);
            let (id, weapon) = (c.id, c.m().worn(0));
            if let Some(a) = c.g.arrows.last_mut().filter(|a| a.shooter_id == id && !weapon.is_empty()) {
                a.weapon = weapon;
            }
            let r = c.rng().f32();
            let sound = if matches!(name, "pillager" | "piglin") { "item.crossbow.shoot" } else { "entity.skeleton.shoot" };
            c.sound(sound, 1.0, 1.0 / (r * 0.4 + 0.8));
        }
        "witch" => {
            let me = c.ent(t.id);
            let weak = |e: u8, c: &Cx| {
                c.g.players.get(&t.id).is_some_and(|p| p.vitals.effects.has(e))
                    || super::index_of(c.g, t.id).is_some_and(|i| c.g.mobs[i].ext.as_ref().is_some_and(|x| x.effects.has(e)))
            };
            let hp = c.g.players.get(&t.id).map_or(20.0, |p| p.vitals.health);
            let raider = !t.player && Class::Raider.matches(t);
            let kind = if raider {
                c.set_target(None);
                if super::index_of(c.g, t.id).is_some_and(|i| c.g.mobs[i].health <= 4.0) { "healing" } else { "regeneration" }
            } else if flat >= 8.0 && !weak(effect_id::SLOWNESS, c) {
                "slowness"
            } else if hp >= 8.0 && !weak(effect_id::POISON, c) {
                "poison"
            } else if flat <= 3.0 && !weak(effect_id::WEAKNESS, c) && c.rng().f32() < 0.25 {
                "weakness"
            } else {
                "harming"
            };
            let _ = me;
            let dy = t.eye_y() - 1.1f32 as f64 - p[1];
            let v = aim(c, [dx, dy + flat * 0.2, dz], 0.75, 8.0);
            projectile(c, [p[0], p[1] + eye - 0.1, p[2]], v, 0.0, ProjectileKind::Potion { lingering: false }, potion(kind, "splash_potion"));
            let r = c.rng().f32();
            c.sound("entity.witch.throw", 1.0, 0.8 + r * 0.4);
        }
        "snow_golem" => {
            let y = p[1] + eye - 0.1;
            let dy = t.eye_y() - 1.1f32 as f64 + flat * 0.2f32 as f64 - y;
            let v = aim(c, [dx, dy, dz], 1.6, 12.0);
            projectile(c, [p[0], y, p[2]], v, 0.0, ProjectileKind::Snowball, ItemStack::EMPTY);
            let r = c.rng().f32();
            c.sound("entity.snow_golem.shoot", 1.0, 0.4 / (r * 0.4 + 0.8));
        }
        "drowned" => {
            let y = p[1] + eye - 0.1;
            let dy = t.y + t.h / 3.0 - y;
            let v = aim(c, [dx, dy + flat * 0.2f32 as f64, dz], 1.6, 14.0 - dif * 4.0);
            let item = ItemStack::new(atomic_data::item_id_by_name("trident").unwrap_or(0) as i32, 1);
            projectile(c, [p[0], y, p[2]], v, 8.0, ProjectileKind::Trident { loyalty: 0, channeling: false, item }, item);
            let r = c.rng().f32();
            c.sound("entity.drowned.shoot", 1.0, 1.0 / (r * 0.4 + 0.8));
        }
        "wither" => wither_shoot(c, 0, [t.x, t.y + t.eye * 0.5, t.z]),
        "llama" | "trader_llama" => {
            let y = p[1] + h * 0.8;
            let dy = t.y + t.h / 3.0 - y;
            let _ = (y, dy, h);
            let (w, body) = (c.dims().0, c.ai().body_yaw * RAD);
            let off = (w + 1.0) * 0.5;
            let from = [p[0] - off * sin(body) as f64, p[1] + eye - 0.1f32 as f64, p[2] + off * cos(body) as f64];
            let dy = t.y + t.h * (1.0 / 3.0) - from[1];
            let v = aim(c, [dx, dy + flat * 0.2f32 as f64, dz], 1.5, 10.0);
            projectile(c, from, v, 0.0, ProjectileKind::LlamaSpit, ItemStack::EMPTY);
            let pitch = 1.0 + (c.rng().f32() - c.rng().f32()) * 0.2;
            c.sound("entity.llama.spit", 1.0, pitch);
            if let Special::Llama { spat, .. } = &mut c.aim().special {
                *spat = true;
            }
        }
        _ => {}
    }
}

fn head_pos(c: &Cx, head: usize) -> [f64; 3] {
    let p = c.pos();
    if head == 0 {
        return [p[0], p[1] + 3.0, p[2]];
    }
    let yaw = (c.ai().body_yaw + 180.0 * (head as f32 - 1.0)) * RAD;
    [p[0] + cos(yaw) as f64 * 1.3, p[1] + 2.2, p[2] + sin(yaw) as f64 * 1.3]
}

fn wither_shoot(c: &mut Cx, head: usize, to: [f64; 3]) {
    let h = head_pos(c, head);
    let b = c.block();
    c.g.level_event(c.dim, 1024, b, 0, false, c.rt.compression());
    let d = [to[0] - h[0], to[1] - h[1], to[2] - h[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-5);
    let blue = head == 0 && c.rng().f32() < 0.001;
    projectile(c, h, d.map(|v| v / len * 0.1), 8.0, ProjectileKind::WitherSkull { blue }, ItemStack::EMPTY);
}

pub fn breed(c: &mut Cx, mate: i32) {
    let me = c.id;
    c.rt.spawn_child_from_breeding(c.g, me, mate);
    c.sync();
}

/// `Sheep.ate`
pub fn ate_grass(c: &mut Cx) {
    if let MobExtra::Sheep { sheared } = &mut c.mm().extra {
        *sheared = false;
    }
    c.rt.sync_sheep(c.g, c.i);
    if c.m().is_baby {
        c.mm().age = (c.m().age + 60 * 20).min(0);
    }
}

pub fn teleport_to_owner(c: &mut Cx, o: &Ent) {
    let b = o.block();
    for _ in 0..10 {
        let r = c.rng();
        let (x, z) = (r.int(7) - 3, r.int(7) - 3);
        if x.abs() < 2 && z.abs() < 2 {
            continue;
        }
        let q = BlockPos::new(b.x + x, b.y + c.rng().int(3) - 1, b.z + z);
        if super::path::static_type(c.w(), q) != super::path::PathType::Walkable
            || tagged(c.state(rel(q, Dir::Down)), "leaves") && c.name() != "parrot"
        {
            continue;
        }
        let p = c.pos();
        let to = bottom_center(q);
        let bb = c.bb().moved([to[0] - p[0], to[1] - p[1], to[2] - p[2]]);
        if block_collisions(c.w(), &bb).is_empty() {
            let m = c.mm();
            (m.x, m.y, m.z) = (to[0], to[1], to[2]);
            c.aim().nav.stop();
            return;
        }
    }
}

/// `IronGolem.doPush`: bumping into monsters makes them a target.
pub fn golem_bump(c: &mut Cx, e: &Ent) {
    let n = atomic_data::entity_def(e.kind).map_or("", |d| d.name);
    if is_enemy(e) && n != "creeper" && c.rng().int(20) == 0 {
        c.set_target(Some(e.id));
    }
}

/// `playerTouch`: slimes, magma cubes and pufferfish.
pub fn touch_player(c: &mut Cx, e: &Ent) {
    let MobExtra::Slime { size } = c.m().extra else {
        let size = super::habits::puffed(c.m());
        if c.name() == "pufferfish" && size > 0 && e.vulnerable_player() && c.hurt(e, 1.0 + size as f32, "mob_attack") {
            if c.m().ext.as_ref().is_none_or(|x| !x.silent) {
                // PUFFER_FISH_STING
                if let Some(p) = c.g.players.get(&e.id) {
                    let _ = p.tx.try_send(encode_game_event(9, 0.0, c.rt.compression()));
                }
            }
            c.rt.add_effect(c.g, e.id, effect_id::POISON, 0, 60 * size);
        }
        return;
    };
    let magma = c.name() == "magma_cube";
    if !magma && size <= 1 || !c.in_melee_range(e) || !c.sees(e) {
        return;
    }
    let dmg = size as f32 + if magma { 2.0 } else { 0.0 };
    if c.hurt(e, dmg, "mob_attack") {
        let pitch = (c.rng().f32() - c.rng().f32()) * 0.2 + 1.0;
        c.sound("entity.slime.attack", 1.0, pitch);
        c.post_attack(e.id);
    }
}

pub fn creeper_fell(c: &mut Cx, dist: f64) {
    if let Special::Creeper { swell, .. } = &mut c.aim().special {
        *swell = (*swell + (dist * 1.5) as i32).min(25);
    }
}

/// `Creeper.ignite`
pub fn light_creeper(m: &mut crate::mob_ai::WorldMob) {
    if let Some(Special::Creeper { ignited, .. }) = m.ai.as_mut().map(|a| &mut a.special) {
        *ignited = true;
    }
}

pub fn drowned_swims(c: &Cx) -> bool {
    matches!(c.ai().special, Special::Drowned { searching: true }) || c.target().is_some_and(|t| t.in_water)
}

pub fn rabbit_start_jump(c: &mut Cx) {
    let a = c.aim();
    a.jump = false;
    a.jumping = true;
    if let Special::Rabbit { ticks, duration, .. } = &mut a.special {
        *duration = 10;
        *ticks = 0;
    }
    c.sound("entity.rabbit.jump", 1.0, 0.8);
}

pub fn flock_can_use(c: &mut Cx, next: &mut i32) -> bool {
    let Special::Fish { leader, followers } = c.ai().special else { return false };
    if followers > 0 {
        return false;
    }
    if leader != 0 {
        return true;
    }
    if *next > 0 {
        *next -= 1;
        return false;
    }
    *next = half(200 + c.rng().int(200) % 20);
    let me = c.name();
    let near = c.around(Class::Is(me), 8.0, 8.0);
    let found = near.iter().find(|e| {
        super::index_of(c.g, e.id).and_then(|i| c.g.mobs[i].ai.as_ref()).is_some_and(|a| matches!(a.special, Special::Fish { leader: 0, followers } if followers < 7))
    });
    let Some(l) = found.map(|e| e.id) else { return false };
    if let Special::Fish { leader, .. } = &mut c.aim().special {
        *leader = l;
    }
    if let Some(i) = super::index_of(c.g, l) {
        if let Some(Special::Fish { followers, .. }) = c.g.mobs[i].ai.as_mut().map(|a| &mut a.special) {
            *followers += 1;
        }
    }
    true
}

pub fn flock_continues(c: &mut Cx) -> bool {
    let Special::Fish { leader, .. } = c.ai().special else { return false };
    let near = leader != 0 && c.ent(leader).is_some_and(|l| l.alive && c.dist2_to(&l) <= 121.0);
    if !near && leader != 0 {
        if let Special::Fish { leader, .. } = &mut c.aim().special {
            *leader = 0;
        }
        if let Some(i) = super::index_of(c.g, leader) {
            if let Some(Special::Fish { followers, .. }) = c.g.mobs[i].ai.as_mut().map(|a| &mut a.special) {
                *followers = followers.saturating_sub(1);
            }
        }
    }
    near
}

pub fn flock_tick(c: &mut Cx, recalc: &mut i32) {
    *recalc -= 1;
    if *recalc <= 0 {
        *recalc = half(10);
        if let Special::Fish { leader, .. } = c.ai().special {
            if let Some(l) = c.ent(leader) {
                c.go_to_ent(&l, 1.0);
            }
        }
    }
}

/// `EnderMan.isBeingStaredBy`
fn stared_by(c: &mut Cx, e: &Ent) -> bool {
    let pumpkin = c
        .g
        .players
        .get(&e.id)
        .is_some_and(|p| !p.inventory.slots[5].is_empty() && atomic_protocol::items::item_name(p.inventory.slots[5].item_id) == "carved_pumpkin");
    if pumpkin {
        return false;
    }
    let (yaw, pitch) = (-e.yaw * RAD, e.pitch * RAD);
    let look = [(sin(yaw) * cos(pitch)) as f64, -sin(pitch) as f64, (cos(yaw) * cos(pitch)) as f64];
    let m = c.m();
    let d = [m.x - e.x, c.eye_y() - e.eye_y(), m.z - e.z];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let dot = (look[0] * d[0] + look[1] * d[1] + look[2] * d[2]) / len.max(1.0e-5);
    dot > 1.0 - 0.025 / len && c.sees(e)
}

/// `EnderMan.teleport(x, y, z)` with `LivingEntity.randomTeleport`.
pub fn enderman_teleport(c: &mut Cx, to: [f64; 3]) -> bool {
    let mut b = BlockPos::new(to[0].floor() as i32, to[1].floor() as i32, to[2].floor() as i32);
    if !c.w().is_ready(atomic_world::ChunkPos::from_block(b.x, b.z)) {
        return false;
    }
    let min = c.dim.min_y();
    while b.y > min && !state_bits::blocks_motion(c.state(b)) {
        b.y -= 1;
    }
    let st = c.state(b);
    if !state_bits::blocks_motion(st) || state_bits::fluid_kind(st) == 1 {
        return false;
    }
    // randomTeleport: down to the first solid block
    let mut y = to[1];
    let mut q = BlockPos::new(b.x, to[1].floor() as i32, b.z);
    let mut ok = false;
    while !ok && q.y > min {
        if state_bits::blocks_motion(c.state(rel(q, Dir::Down))) {
            ok = true;
        } else {
            y -= 1.0;
            q.y -= 1;
        }
    }
    if !ok {
        return false;
    }
    let p = c.pos();
    let bb = c.bb().moved([to[0] - p[0], y - p[1], to[2] - p[2]]);
    if !block_collisions(c.w(), &bb).is_empty() || super::living::liquid_in(c, &bb) {
        return false;
    }
    let m = c.mm();
    (m.x, m.y, m.z) = (to[0], y, to[2]);
    c.aim().nav.stop();
    c.event(46);
    c.sound("entity.enderman.teleport", 1.0, 1.0);
    true
}

pub fn enderman_random_teleport(c: &mut Cx) -> bool {
    let p = c.pos();
    let r = c.rng();
    let to = [p[0] + (r.f64() - 0.5) * 64.0, p[1] + (r.int(64) - 32) as f64, p[2] + (r.f64() - 0.5) * 64.0];
    enderman_teleport(c, to)
}

fn enderman_towards(c: &mut Cx, t: &Ent) -> bool {
    let p = c.pos();
    let h = c.dims().1;
    let d = [p[0] - t.x, p[1] + h * 0.5 - t.eye_y(), p[2] - t.z];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-5);
    let r = c.rng();
    let to = [
        p[0] + (r.f64() - 0.5) * 8.0 - d[0] / len * 16.0,
        p[1] + (r.int(16) - 8) as f64 - d[1] / len * 16.0,
        p[2] + (r.f64() - 0.5) * 8.0 - d[2] / len * 16.0,
    ];
    enderman_teleport(c, to)
}

fn block_near(c: &Cx, h: i32, v: i32, ok: impl Fn(&Cx, BlockPos) -> bool) -> Option<BlockPos> {
    // MoveToBlockGoal.findNearestBlock: rings outwards, alternating up and down
    let b = c.block();
    let mut y = 0;
    while y <= v {
        for r in 0..h {
            let mut x = 0;
            while x <= r {
                let mut z = if x < r && x > -r { r } else { 0 };
                while z <= r {
                    let q = BlockPos::new(b.x + x, b.y + y - 1, b.z + z);
                    if c.w().is_ready(atomic_world::ChunkPos::from_block(q.x, q.z)) && c.within_home(q) && ok(c, q) {
                        return Some(q);
                    }
                    z = if z > 0 { -z } else { 1 - z };
                }
                x = if x > 0 { -x } else { 1 - x };
            }
        }
        y = if y > 0 { -y } else { 1 - y };
    }
    None
}

pub fn can_use(c: &mut Cx, g: &mut SpecialGoal, _every: bool) -> bool {
    use SpecialGoal::*;
    match g {
        Raiding(g) => super::illagers::can_use(c, g),
        Trading(g) => super::wanderers::can_use(c, g),
        Buzz(g) => super::bees::can_use(c, g),
        Shell(g) => super::shulkers::can_use(c, g),
        Golem(d) => super::golem::can_use(c, d),
        Fox(t) => super::foxes::can_use(c, t),
        Panda(t) => super::pandas::can_use(c, t),
        Habit(h) => super::habits::can_use(c, h),
        EndermanFreeze { target } => {
            let Some(t) = c.target().filter(|t| t.player) else { return false };
            *target = t.id;
            c.dist2_to(&t) <= 256.0 && stared_by(c, &t)
        }
        EndermanStare { pending, .. } => {
            let r = c.follow_range();
            let p = c.pos();
            let mut all: Vec<Ent> = c.players().collect();
            all.sort_by(|a, b| a.dist2(p).total_cmp(&b.dist2(p)));
            let found = all.into_iter().find(|e| c.test(COMBAT.range(r), e) && e.vulnerable_player() && (stared_by(c, e) || c.angry_at(e)));
            *pending = found.map_or(0, |e| e.id);
            *pending != 0
        }
        EndermanPlace => c.m().carried != 0 && c.mob_griefing() && c.rng().int(half(2000)) == 0,
        EndermanTake => c.m().carried == 0 && c.mob_griefing() && c.rng().int(half(20)) == 0,
        SlimeFloat => c.ai().in_water || c.ai().in_lava,
        SlimeAttack { .. } => c.target().is_some_and(|t| t.alive && t.vulnerable_player()),
        SlimeTurn { .. } => {
            let a = c.ai();
            a.target.is_none() && (a.on_ground || a.in_water || a.in_lava)
        }
        SlimeJump | GhastLook => true,
        GhastShoot { .. } => c.target().is_some(),
        GhastFloat { .. } => {
            let mv = c.ai().mv;
            if !mv.has_wanted() {
                return true;
            }
            let d = c.dist2([mv.x, mv.y, mv.z]);
            !(1.0..=3600.0).contains(&d)
        }
        BlazeAttack { .. } | GuardianAttack { .. } => c.target().is_some_and(|t| t.alive && t.vulnerable_player()),
        VexCharge => {
            let Some(t) = c.target().filter(|t| t.alive) else { return false };
            !c.ai().mv.has_wanted() && c.rng().int(half(7)) == 0 && c.dist2_to(&t) > 4.0
        }
        VexMove => !c.ai().mv.has_wanted() && c.rng().int(half(7)) == 0,
        PhantomTarget { next } => {
            if *next > 0 {
                *next -= 1;
                return false;
            }
            *next = half(60);
            let p = c.pos();
            let mut near: Vec<Ent> = c.players().filter(|e| (e.x - p[0]).abs() < 16.5 && (e.z - p[2]).abs() < 16.5 && (e.y - p[1]).abs() < 64.0).collect();
            near.sort_by(|a, b| b.y.total_cmp(&a.y));
            let t = near.into_iter().find(|e| e.vulnerable_player() && c.test(COMBAT.range(64.0), e));
            c.set_target(t.map(|t| t.id));
            t.is_some()
        }
        PhantomStrategy { .. } => c.target().is_some_and(|t| t.alive && t.vulnerable_player()),
        PhantomCircle { .. } => c.ai().target.is_none() || !matches!(c.ai().special, Special::Phantom { swoop: true, .. }),
        PhantomSweep => {
            matches!(c.ai().special, Special::Phantom { swoop: true, .. })
                && c.target().is_some_and(|t| t.alive && t.vulnerable_player())
                && (c.ai().tick_count % 20 != 0 || !hissed_at(c))
        }
        SilverfishFriends => matches!(c.ai().special, Special::Silverfish { friends } if friends > 0),
        SilverfishMerge { dir, merge, to } => {
            *merge = false;
            if c.ai().target.is_some() || !c.ai().nav.done() {
                return false;
            }
            if c.mob_griefing() && c.rng().int(half(10)) == 0 {
                *dir = c.rng().int(6) as u8;
                if infested(c, silverfish_block(c, *dir)).is_some() {
                    *merge = true;
                    return true;
                }
            }
            if c.m().no_action >= 100 || c.rng().int(half(10)) != 0 {
                return false;
            }
            c.random_pos(10, 7).is_some_and(|p| {
                *to = p;
                true
            })
        }
        SquidMove => true,
        Puff => super::habits::puffs(c),
        GhastTempt { player, calm } => {
            *player = super::ghasts::tempted(c, calm);
            *player != 0
        }
        SquidFlee { .. } => c.ai().in_water && c.m().last_hurt_by.is_some_and(|(id, _)| c.ent(id).is_some_and(|e| c.dist2_to(&e) < 100.0)),
        ToWater { at, tries, .. } => {
            let every = if c.name() == "turtle" { 24 } else { 40 };
            if c.ai().in_water || c.rng().int(half(every)) != 0 {
                return false;
            }
            if c.name() == "drowned" && !c.bright_outside() {
                return false;
            }
            *at = block_near(c, 24, 1, |c, q| state_bits::fluid_kind(c.state(q)) == 1);
            *tries = 0;
            at.is_some()
        }
        TurtleHome { stuck, .. } => {
            let Special::Turtle { home, eggs, .. } = c.ai().special else { return false };
            *stuck = false;
            if c.m().is_baby {
                return false;
            }
            let h = bottom_center(home);
            eggs || c.rng().int(half(700)) == 0 && c.dist2(h) > 64.0 * 64.0
        }
        ToLava { at, tries, .. } => {
            if c.ai().in_lava || c.rng().int(half(200)) != 0 {
                return false;
            }
            *at = block_near(c, 8, 2, |c, q| {
                state_bits::fluid_kind(c.state(q)) == 2 && atomic_data::collision_boxes(c.state(rel(q, Dir::Up))).is_empty()
            });
            *tries = 0;
            at.is_some()
        }
        Crazy { to } => {
            if c.m().tame() || c.m().rider.is_none() {
                return false;
            }
            let p = c.random_pos(5, 4);
            *to = p.unwrap_or(*to);
            p.is_some()
        }
        WitherIdle => super::hurt::note(c.m(), "Invul") > 0.0,
    }
}

pub fn continues(c: &mut Cx, g: &mut SpecialGoal, every: bool) -> bool {
    use SpecialGoal::*;
    match g {
        Raiding(g) => super::illagers::continues(c, g),
        Trading(g) => super::wanderers::continues(c, g),
        Buzz(g) => super::bees::continues(c, g),
        Shell(g) => super::shulkers::continues(c, g),
        Golem(d) => super::golem::continues(c, d),
        Fox(t) => super::foxes::continues(c, t),
        Panda(t) => super::pandas::continues(c, t),
        Habit(h) => super::habits::continues(c, h),
        EndermanStare { pending, .. } => {
            if *pending != 0 {
                let Some(e) = c.ent(*pending) else { return false };
                if !(stared_by(c, &e) || c.angry_at(&e)) {
                    return false;
                }
                c.face(&e, 10.0, 10.0);
                return true;
            }
            let r = c.follow_range();
            c.target().is_some_and(|t| c.test(COMBAT.blind().range(r), &t))
        }
        SlimeAttack { tired } => {
            *tired -= 1;
            *tired > 0 && can_use(c, g, every)
        }
        GhastFloat { .. } | VexMove => false,
        VexCharge => {
            c.ai().mv.has_wanted()
                && matches!(c.ai().special, Special::Vex { charging: true, .. })
                && c.target().is_some_and(|t| t.alive)
        }
        GuardianAttack { .. } => {
            c.target().is_some_and(|t| t.alive && t.vulnerable_player() && (c.name() == "elder_guardian" || c.dist2_to(&t) > 9.0))
        }
        PhantomTarget { .. } => c.target().is_some_and(|t| t.vulnerable_player() && c.test(COMBAT.range(64.0).blind(), &t)),
        SilverfishMerge { merge, .. } => !*merge && !c.ai().nav.done(),
        SquidFlee { .. } => can_use(c, g, every),
        ToWater { at, tries, .. } => !c.ai().in_water && *tries <= 1200 && at.is_some_and(|p| state_bits::fluid_kind(c.state(p)) == 1),
        ToLava { at, tries, .. } => !c.ai().in_lava && *tries <= 1200 && at.is_some_and(|p| state_bits::fluid_kind(c.state(p)) == 2),
        TurtleHome { stuck, .. } => {
            let Special::Turtle { home, .. } = c.ai().special else { return false };
            !*stuck && c.dist2(bottom_center(home)) > 49.0
        }
        Crazy { .. } => !c.m().tame() && !c.ai().nav.done() && c.m().rider.is_some(),
        _ => can_use(c, g, every),
    }
}

pub fn start(c: &mut Cx, g: &mut SpecialGoal, _every: bool) {
    use SpecialGoal::*;
    match g {
        Raiding(g) => super::illagers::start(c, g),
        Trading(g) => super::wanderers::start(c, g),
        Buzz(g) => super::bees::start(c, g),
        Shell(g) => super::shulkers::start(c, g),
        Golem(d) => super::golem::start(c, d),
        Fox(t) => super::foxes::start(c, t),
        Panda(t) => super::pandas::start(c, t),
        Habit(h) => super::habits::start(c, h),
        EndermanFreeze { .. } => c.aim().nav.stop(),
        EndermanStare { aggro, tp, .. } => {
            *aggro = half(5);
            *tp = 0;
            c.sound("entity.enderman.stare", 2.5, 1.0);
        }
        SlimeAttack { tired } => *tired = half(300),
        Puff => super::habits::swells(c, Some(1)),
        GhastShoot { charge } => *charge = 0,
        GhastFloat { near } => {
            let near = *near;
            let p = c.pos();
            let mut to = p;
            let mut good = false;
            for _ in 0..64 {
                let r = c.rng();
                let mut f = || (r.f32() * 2.0 - 1.0) as f64 * 16.0;
                to = [p[0] + f(), p[1] + f(), p[2] + f()];
                let b = BlockPos::new(to[0].floor() as i32, to[1].floor() as i32, to[2].floor() as i32);
                good = near <= 0 || c.within_home(b) && close_to_blocks(c, to, near);
                if good {
                    break;
                }
            }
            let (x, z) = (to[0].floor() as i32, to[2].floor() as i32);
            if !good && c.w().is_ready(atomic_world::ChunkPos::from_block(x, z)) {
                let h = c.w().height(HeightmapKind::MotionBlocking, x, z);
                if h < to[1].floor() as i32 && h > c.dim.min_y() {
                    to[1] = p[1] - (p[1] - to[1]).abs();
                }
            }
            c.aim().mv.to(to, 1.0);
        }
        BlazeAttack { step, .. } => *step = 0,
        GuardianAttack { time } => {
            *time = -10;
            c.aim().nav.stop();
            if let Some(t) = c.target() {
                c.look_at_ent(&t, 90.0, 90.0);
            }
        }
        VexCharge => {
            if let Some(t) = c.target() {
                c.aim().mv.to([t.x, t.eye_y(), t.z], 1.0);
            }
            if let Special::Vex { charging, .. } = &mut c.aim().special {
                *charging = true;
            }
            c.sound("entity.vex.charge", 1.0, 1.0);
        }
        PhantomStrategy { next } => {
            *next = half(10);
            if let Special::Phantom { swoop, .. } = &mut c.aim().special {
                *swoop = false;
            }
            phantom_anchor(c);
        }
        PhantomCircle { angle, distance, height, clockwise } => {
            let r = c.rng();
            *distance = 5.0 + r.f32() * 10.0;
            *height = -4.0 + r.f32() * 9.0;
            *clockwise = if r.bool() { 1.0 } else { -1.0 };
            phantom_next(c, angle, *distance, *height, *clockwise);
        }
        SilverfishMerge { dir, merge, to } => {
            if !*merge {
                let to = *to;
                c.go_to(to, 1.0);
                return;
            }
            let b = silverfish_block(c, *dir);
            if let Some(st) = infested(c, b).filter(|_| c.may_alter(b)) {
                c.set_block(b, st, 3);
                let id = c.id;
                if let Some(i) = super::index_of(c.g, id) {
                    c.g.mobs.remove(i);
                }
            }
        }
        SquidFlee { time } => *time = 0,
        ToWater { speed, at, .. } | ToLava { speed, at, .. } => {
            if let Some(p) = *at {
                let v = *speed;
                c.go_to([p.x as f64 + 0.5, p.y as f64 + 1.0, p.z as f64 + 0.5], v);
            }
        }
        TurtleHome { .. } => {
            if let Special::Turtle { going_home, .. } = &mut c.aim().special {
                *going_home = true;
            }
        }
        Crazy { to } => {
            let to = *to;
            c.go_to(to, 1.2);
        }
        _ => {}
    }
}

fn close_to_blocks(c: &Cx, p: [f64; 3], n: i32) -> bool {
    let b = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
    if !c.w().is_ready(atomic_world::ChunkPos::from_block(b.x, b.z)) || !blocks::is_air(c.state(b)) {
        return false;
    }
    Dir::ALL.iter().any(|d| {
        let mut q = b;
        (1..n).any(|_| {
            q = rel(q, *d);
            !blocks::is_air(c.state(q))
        })
    })
}

fn silverfish_block(c: &Cx, dir: u8) -> BlockPos {
    let p = c.pos();
    rel(BlockPos::new(p[0].floor() as i32, (p[1] + 0.5).floor() as i32, p[2].floor() as i32), Dir::ALL[dir as usize % 6])
}

fn infested(c: &Cx, p: BlockPos) -> Option<u16> {
    let n = atomic_data::block_def_for_state(c.state(p)).name;
    let ok = matches!(
        n,
        "stone" | "cobblestone" | "stone_bricks" | "mossy_stone_bricks" | "cracked_stone_bricks" | "chiseled_stone_bricks" | "deepslate"
    );
    ok.then(|| atomic_data::default_state_by_name(&format!("infested_{n}"))).flatten()
}

/// Cats around tell a phantom what they think of it.
fn hissed_at(c: &mut Cx) -> bool {
    let cats = c.around(Class::Is("cat"), 16.0, 16.0);
    for e in &cats {
        if let Some(m) = super::index_of(c.g, e.id).map(|i| &c.g.mobs[i]).filter(|m| m.ext.as_ref().is_none_or(|x| !x.silent)) {
            let pitch = super::sounds::pitch(m, &mut super::Rng(c.now ^ (e.id as u64) << 32));
            c.g.play_sound(c.dim, (e.x, e.y, e.z), "entity.cat.hiss", 6, 1.0, pitch, None, c.rt.compression());
        }
    }
    !cats.is_empty()
}

fn phantom_anchor(c: &mut Cx) {
    let Some(t) = c.target() else { return };
    let up = 20 + c.rng().int(20);
    let mut a = t.block();
    a.y += up;
    if a.y < 63 {
        a.y = 64;
    }
    if let Special::Phantom { anchor, .. } = &mut c.aim().special {
        *anchor = Some(a);
    }
}

fn phantom_next(c: &mut Cx, angle: &mut f32, distance: f32, height: f32, clockwise: f32) {
    let here = c.block();
    *angle += clockwise * 15.0 * RAD;
    let (co, s) = (cos(*angle), sin(*angle));
    if let Special::Phantom { anchor, to, .. } = &mut c.aim().special {
        let a = *anchor.get_or_insert(here);
        *to = [a.x as f64 + (distance * co) as f64, a.y as f64 + (-4.0 + height) as f64, a.z as f64 + (distance * s) as f64];
    }
}

pub fn stop(c: &mut Cx, g: &mut SpecialGoal) {
    use SpecialGoal::*;
    match g {
        Raiding(g) => super::illagers::stop(c, g),
        Trading(g) => super::wanderers::stop(c, g),
        Buzz(g) => super::bees::stop(c, g),
        Shell(g) => super::shulkers::stop(c, g),
        Golem(d) => super::golem::stop(c, d),
        Fox(t) => super::foxes::stop(c, t),
        Panda(t) => super::pandas::stop(c, t),
        Habit(h) => super::habits::stop(c, h),
        EndermanStare { pending, .. } => {
            *pending = 0;
            c.set_target(None);
        }
        SlimeAttack { tired } => {
            *tired = 0;
            c.set_target(None);
        }
        BlazeAttack { unseen, .. } => {
            *unseen = 0;
            blaze_charged(c, false);
        }
        GhastShoot { .. } => ghast_charging(c, false),
        Puff => super::habits::swells(c, None),
        GhastTempt { player, calm } => {
            (*player, *calm) = (0, super::ghasts::rest());
            c.aim().mv.wait();
        }
        GuardianAttack { .. } => {
            guardian_beam(c, 0);
            c.set_target(None);
        }
        VexCharge => {
            if let Special::Vex { charging, .. } = &mut c.aim().special {
                *charging = false;
            }
        }
        PhantomStrategy { .. } => {
            if let Special::Phantom { anchor: Some(a), .. } = c.ai().special {
                let h = c.w().height(HeightmapKind::MotionBlocking, a.x, a.z) + 10 + c.rng().int(20);
                if let Special::Phantom { anchor, .. } = &mut c.aim().special {
                    *anchor = Some(BlockPos::new(a.x, h, a.z));
                }
            }
        }
        PhantomSweep => {
            c.set_target(None);
            if let Special::Phantom { swoop, .. } = &mut c.aim().special {
                *swoop = false;
            }
        }
        PhantomTarget { .. } => c.set_target(None),
        TurtleHome { .. } => {
            if let Special::Turtle { going_home, .. } = &mut c.aim().special {
                *going_home = false;
            }
        }
        _ => {}
    }
}

fn byte_data(c: &mut Cx, index: u8, v: u8) {
    let p = encode_entity_byte_metadata(c.id, index, v, c.rt.compression());
    c.g.to_watchers(c.id, p);
}

fn blaze_charged(c: &mut Cx, v: bool) {
    byte_data(c, 16, v as u8);
}

fn bool_data(c: &mut Cx, index: u8, v: bool) {
    let id = c.id;
    let p = atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::SET_ENTITY_DATA, c.rt.compression(), |w| {
        w.write_varint(id);
        w.write_u8(index);
        w.write_varint(8);
        w.write_bool(v);
        w.write_u8(0xFF);
    });
    c.g.to_watchers(c.id, p);
}

fn int_data(c: &mut Cx, index: u8, v: i32) {
    let id = c.id;
    let p = atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::SET_ENTITY_DATA, c.rt.compression(), |w| {
        w.write_varint(id);
        w.write_u8(index);
        w.write_varint(1);
        w.write_varint(v);
        w.write_u8(0xFF);
    });
    c.g.to_watchers(c.id, p);
}

fn ghast_charging(c: &mut Cx, v: bool) {
    bool_data(c, 16, v);
}

fn guardian_beam(c: &mut Cx, target: i32) {
    int_data(c, 17, target);
}

pub fn tick(c: &mut Cx, g: &mut SpecialGoal, every: bool) {
    use SpecialGoal::*;
    let delay = |n: i32| if every { n } else { half(n) };
    match g {
        Raiding(g) => super::illagers::tick(c, g),
        Trading(g) => super::wanderers::tick(c, g),
        Buzz(g) => super::bees::tick(c, g),
        Shell(g) => super::shulkers::run(c, g),
        Golem(d) => super::golem::run(c, d),
        Fox(t) => super::foxes::run(c, t),
        Panda(t) => super::pandas::run(c, t),
        Habit(h) => super::habits::run(c, h),
        GhastTempt { player, .. } => super::ghasts::follows(c, *player),
        EndermanFreeze { target } => {
            if let Some(t) = c.ent(*target) {
                c.look_at_ent(&t, 10.0, 40.0);
            }
        }
        EndermanStare { pending, aggro, tp } => {
            if *pending != 0 {
                *aggro -= 1;
                if *aggro <= 0 {
                    let id = std::mem::take(pending);
                    c.set_target(Some(id));
                }
                return;
            }
            let Some(t) = c.target().filter(|t| t.player) else { return };
            if stared_by(c, &t) {
                if c.dist2_to(&t) < 16.0 {
                    enderman_random_teleport(c);
                }
                *tp = 0;
            } else if c.dist2_to(&t) > 256.0 {
                *tp += 1;
                if *tp > delay(30) && enderman_towards(c, &t) {
                    *tp = 0;
                }
            }
        }
        EndermanPlace => {
            let p = c.pos();
            let r = c.rng();
            let q = BlockPos::new(
                (p[0] - 1.0 + r.f64() * 2.0).floor() as i32,
                (p[1] + r.f64() * 2.0).floor() as i32,
                (p[2] - 1.0 + r.f64() * 2.0).floor() as i32,
            );
            let below = c.state(rel(q, Dir::Down));
            let st = c.m().carried;
            let full = atomic_data::collision_boxes(below) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
            let name = atomic_data::block_def_for_state(below).name;
            if blocks::is_air(c.state(q)) && full && name != "bedrock" && atomic_world::behavior::can_survive(c.w(), q, st) && c.may_alter(q) {
                c.set_block(q, st, 3);
                c.mm().carried = 0;
            }
        }
        EndermanTake => {
            let p = c.pos();
            let r = c.rng();
            let q = BlockPos::new(
                (p[0] - 2.0 + r.f64() * 4.0).floor() as i32,
                (p[1] + r.f64() * 3.0).floor() as i32,
                (p[2] - 2.0 + r.f64() * 4.0).floor() as i32,
            );
            let st = c.state(q);
            if !tagged(st, "enderman_holdable") {
                return;
            }
            let b = c.block();
            let y = q.y as f64 + 0.5;
            let from = [b.x as f64 + 0.5, y, b.z as f64 + 0.5];
            let to = [q.x as f64 + 0.5, y, q.z as f64 + 0.5];
            if clip_outline(c.w(), from, to, ClipFluid::None).is_none_or(|h| h.pos == q) && c.may_alter(q) {
                c.set_block(q, blocks::AIR, 3);
                c.mm().carried = atomic_data::default_state_by_name(atomic_data::block_def_for_state(st).name).unwrap_or(st);
            }
        }
        SlimeFloat => {
            if c.rng().f32() < 0.8 {
                c.aim().jump = true;
            }
            slime_move(c, 1.2);
        }
        SlimeAttack { .. } => {
            if let Some(t) = c.target() {
                c.face(&t, 10.0, 10.0);
            }
            let yaw = c.m().yaw;
            let deals = c.name() == "magma_cube" || matches!(c.m().extra, MobExtra::Slime { size } if size > 1);
            slime_turn(c, yaw, deals);
        }
        SlimeTurn { yaw, next } => {
            *next -= 1;
            if *next <= 0 {
                *next = half(40 + c.rng().int(60));
                *yaw = c.rng().int(360) as f32;
            }
            let y = *yaw;
            slime_turn(c, y, false);
        }
        SlimeJump => slime_move(c, 1.0),
        GhastLook => {
            let v = c.vel();
            let (dx, dz) = match c.target() {
                None => (v[0], v[2]),
                Some(t) if c.dist2_to(&t) < 4096.0 => (t.x - c.m().x, t.z - c.m().z),
                _ => return,
            };
            let yaw = -(crate::mob::atan2(dx, dz) as f32) * (180.0 / std::f32::consts::PI);
            c.mm().yaw = yaw;
            c.aim().body_yaw = yaw;
        }
        GhastShoot { charge } => {
            let Some(t) = c.target() else { return };
            let was = *charge > 10;
            if c.dist2_to(&t) < 4096.0 && c.sees(&t) {
                *charge += 1;
                let b = c.block();
                if *charge == 10 || *charge == 20 {
                    c.g.level_event(c.dim, if *charge == 10 { 1015 } else { 1016 }, b, 0, false, c.rt.compression());
                }
                if *charge == 20 {
                    let yaw = -c.m().yaw * RAD;
                    let pitch = c.ai().pitch * RAD;
                    let view = [(sin(yaw) * cos(pitch)) as f64, -sin(pitch) as f64, (cos(yaw) * cos(pitch)) as f64];
                    let p = c.pos();
                    let mid = p[1] + c.dims().1 * 0.5;
                    let d = [t.x - (p[0] + view[0] * 4.0), t.y + t.h * 0.5 - (0.5 + mid), t.z - (p[2] + view[2] * 4.0)];
                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-5);
                    let at = [p[0] + view[0] * 4.0, mid + 0.5, p[2] + view[2] * 4.0];
                    projectile(c, at, d.map(|v| v / len * 0.1), 6.0, ProjectileKind::Fireball { power: 1 }, ItemStack::EMPTY);
                    *charge = -40;
                }
            } else if *charge > 0 {
                *charge -= 1;
            }
            if (*charge > 10) != was {
                ghast_charging(c, *charge > 10);
            }
        }
        BlazeAttack { step, time, unseen } => {
            *time -= 1;
            let Some(t) = c.target() else { return };
            let see = c.sees(&t);
            *unseen = if see { 0 } else { *unseen + 1 };
            let d = c.dist2_to(&t);
            let r = c.follow_range();
            if d < 4.0 {
                if !see {
                    return;
                }
                if *time <= 0 {
                    *time = 20;
                    c.attack(&t);
                }
                c.aim().mv.to([t.x, t.y, t.z], 1.0);
            } else if d < r * r && see {
                let p = c.pos();
                let mid = p[1] + c.dims().1 * 0.5;
                if *time <= 0 {
                    *step += 1;
                    match *step {
                        1 => {
                            *time = 60;
                            blaze_charged(c, true);
                        }
                        2..=4 => *time = 6,
                        _ => {
                            *time = 100;
                            *step = 0;
                            blaze_charged(c, false);
                        }
                    }
                    if *step > 1 {
                        let k = 2.297 * d.sqrt().sqrt() * 0.5;
                        let b = c.block();
                        c.g.level_event(c.dim, 1018, b, 0, false, c.rt.compression());
                        let r = c.rng();
                        let dir = [t.x - p[0] + k * (r.f64() - r.f64()), t.y + t.h * 0.5 - mid, t.z - p[2] + k * (r.f64() - r.f64())];
                        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1.0e-5);
                        projectile(c, [p[0], mid + 0.5, p[2]], dir.map(|v| v / len * 0.1), 5.0, ProjectileKind::SmallFireball, ItemStack::EMPTY);
                    }
                }
                c.look_at_ent(&t, 10.0, 10.0);
            } else if *unseen < 5 {
                c.aim().mv.to([t.x, t.y, t.z], 1.0);
            }
        }
        GuardianAttack { time } => {
            let Some(t) = c.target() else { return };
            c.aim().nav.stop();
            c.look_at_ent(&t, 90.0, 90.0);
            if !c.sees(&t) {
                c.set_target(None);
                return;
            }
            *time += 1;
            let elder = c.name() == "elder_guardian";
            if *time == 0 {
                guardian_beam(c, t.id);
                c.event(21);
            } else if *time >= if elder { 60 } else { 80 } {
                let f = 1.0 + if c.difficulty() == 3 { 2.0 } else { 0.0 } + if elder { 2.0 } else { 0.0 };
                c.hurt(&t, f, "indirect_magic");
                if c.alive() {
                    c.attack(&t);
                    if c.alive() {
                        c.set_target(None);
                    }
                }
            }
        }
        VexCharge => {
            let Some(t) = c.target() else { return };
            if c.bb().intersects(&t.bb()) {
                c.attack(&t);
                if c.alive() {
                    if let Special::Vex { charging, .. } = &mut c.aim().special {
                        *charging = false;
                    }
                }
            } else if c.dist2_to(&t) < 9.0 {
                c.aim().mv.to([t.x, t.eye_y(), t.z], 1.0);
            }
        }
        VexMove => {
            let b = match c.ai().special {
                Special::Vex { home: Some(h), .. } => h,
                _ => c.block(),
            };
            for _ in 0..3 {
                let r = c.rng();
                let q = BlockPos::new(b.x + r.int(15) - 7, b.y + r.int(11) - 5, b.z + r.int(15) - 7);
                if blocks::is_air(c.state(q)) {
                    let p = [q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5];
                    c.aim().mv.to(p, 0.25);
                    if c.ai().target.is_none() {
                        c.look_at(p, 180.0, 20.0);
                    }
                    break;
                }
            }
        }
        PhantomStrategy { next } => {
            if let Special::Phantom { swoop: false, .. } = c.ai().special {
                *next -= 1;
                if *next <= 0 {
                    phantom_anchor(c);
                    *next = half((8 + c.rng().int(4)) * 20);
                    if let Special::Phantom { swoop, .. } = &mut c.aim().special {
                        *swoop = true;
                    }
                    let r = c.rng().f32();
                    c.sound("entity.phantom.swoop", 10.0, 0.95 + r * 0.1);
                }
            }
        }
        PhantomCircle { angle, distance, height, clockwise } => {
            let mut next = false;
            if c.rng().int(half(350)) == 0 {
                *height = -4.0 + c.rng().f32() * 9.0;
            }
            if c.rng().int(half(250)) == 0 {
                *distance += 1.0;
                if *distance > 15.0 {
                    *distance = 5.0;
                    *clockwise = -*clockwise;
                }
            }
            if c.rng().int(half(450)) == 0 {
                *angle = c.rng().f32() * std::f32::consts::TAU;
                next = true;
            }
            let Special::Phantom { to, .. } = c.ai().special else { return };
            let b = c.block();
            next |= c.dist2(to) < 4.0;
            if to[1] < c.m().y && !blocks::is_air(c.state(rel(b, Dir::Down))) {
                *height = height.max(1.0);
                next = true;
            }
            if to[1] > c.m().y && !blocks::is_air(c.state(rel(b, Dir::Up))) {
                *height = height.min(-1.0);
                next = true;
            }
            if next {
                phantom_next(c, angle, *distance, *height, *clockwise);
            }
        }
        PhantomSweep => {
            let Some(t) = c.target() else { return };
            if let Special::Phantom { to, .. } = &mut c.aim().special {
                *to = [t.x, t.y + t.h * 0.5, t.z];
            }
            let b = c.bb().inflate(0.2f32 as f64);
            let mut done = c.ai().h_collision || c.m().invulnerable_ticks > 10;
            if b.intersects(&t.bb()) {
                c.attack(&t);
                if !c.alive() {
                    return;
                }
                let p = c.block();
                c.g.level_event(c.dim, 1039, p, 0, false, c.rt.compression());
                done = true;
            }
            if done {
                if let Special::Phantom { swoop, .. } = &mut c.aim().special {
                    *swoop = false;
                }
            }
        }
        SilverfishFriends => {
            let Special::Silverfish { friends } = &mut c.aim().special else { return };
            *friends -= 1;
            if *friends > 0 {
                return;
            }
            let b = c.block();
            let step = |v: i32| if v <= 0 { 1 - v } else { -v };
            let mut y = 0;
            while (-5..=5).contains(&y) {
                let mut x = 0;
                while (-10..=10).contains(&x) {
                    let mut z = 0;
                    while (-10..=10).contains(&z) {
                        let q = BlockPos::new(b.x + x, b.y + y, b.z + z);
                        let n = atomic_data::block_def_for_state(c.state(q)).name;
                        if let Some(host) = n.strip_prefix("infested_").filter(|_| c.may_alter(q)) {
                            let to = if c.mob_griefing() { blocks::AIR } else { atomic_data::default_state_by_name(host).unwrap_or(0) };
                            c.set_block(q, to, 3);
                            let at = bottom_center(q);
                            c.rt.spawn_mob_at(c.g, "silverfish", c.dim, at, 0.0);
                            if c.rng().bool() {
                                return;
                            }
                        }
                        z = step(z);
                    }
                    x = step(x);
                }
                y = step(y);
            }
        }
        SquidMove => {
            if c.m().no_action > 100 {
                squid_vec(c, [0.0; 3]);
            } else if c.rng().int(half(50)) == 0 || !c.ai().in_water || matches!(c.ai().special, Special::Squid { v, .. } if v == [0.0; 3]) {
                let f = c.rng().f32() * std::f32::consts::TAU;
                let y = -0.1 + c.rng().f32() * 0.2;
                squid_vec(c, [cos(f) * 0.2, y, sin(f) * 0.2]);
            }
        }
        SquidFlee { time } => {
            *time += 1;
            let Some(e) = c.m().last_hurt_by.and_then(|(id, _)| c.ent(id)) else { return };
            let p = c.pos();
            let d = [p[0] - e.x, p[1] - e.y, p[2] - e.z];
            let q = BlockPos::new((p[0] + d[0]).floor() as i32, (p[1] + d[1]).floor() as i32, (p[2] + d[2]).floor() as i32);
            let st = c.state(q);
            if state_bits::fluid_kind(st) == 1 || blocks::is_air(st) {
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if len > 0.0 {
                    let k = if len > 5.0 { 3.0 - (len - 5.0) / 5.0 } else { 3.0 };
                    let mut v = d.map(|x| x / len);
                    if k > 0.0 {
                        v = v.map(|x| x * k);
                    }
                    if blocks::is_air(st) {
                        v[1] = 0.0;
                    }
                    squid_vec(c, v.map(|x| x as f32 / 20.0));
                }
            }
        }
        ToWater { speed, at, tries } | ToLava { speed, at, tries } => {
            let Some(p) = *at else { return };
            *tries += 1;
            let to = [p.x as f64 + 0.5, p.y as f64 + 1.0, p.z as f64 + 0.5];
            if c.dist2(to) > 1.0 && *tries % if c.name() == "turtle" { 160 } else { 40 } == 0 {
                let v = *speed;
                c.go_to(to, v);
            }
        }
        Crazy { .. } => {
            if !c.m().tame() && c.rng().int(delay(50)) == 0 {
                let id = c.id;
                c.rt.try_horse(c.g, id);
            }
        }
        TurtleHome { speed, stuck } => {
            let Special::Turtle { home, .. } = c.ai().special else { return };
            if c.ai().nav.done() {
                let to = bottom_center(home);
                let v = *speed;
                let p = c.random_pos_towards(16, 3, to, (std::f32::consts::PI / 10.0) as f64).or_else(|| c.random_pos_towards(8, 7, to, FRAC_PI_2));
                match p {
                    Some(p) => {
                        c.go_to(p, v);
                    }
                    None => *stuck = true,
                }
            }
        }
        _ => {}
    }
}

fn slime_turn(c: &mut Cx, to: f32, angry: bool) {
    if let MoveKind::Slime { yaw, aggressive, .. } = &mut c.aim().mv.kind {
        *yaw = to;
        *aggressive = angry;
    }
}

fn slime_move(c: &mut Cx, speed: f64) {
    let mv = &mut c.aim().mv;
    mv.speed = speed;
    mv.op = Op::MoveTo;
}

fn squid_vec(c: &mut Cx, to: [f32; 3]) {
    if let Special::Squid { v, .. } = &mut c.aim().special {
        *v = to;
    }
}

impl Cx<'_> {
    /// Move controls that only one mob has.
    pub(super) fn move_special(&mut self) {
        let mv = self.ai().mv;
        match mv.kind {
            MoveKind::Slime { yaw, delay, aggressive } => {
                let m = self.mm();
                m.yaw = rotate_towards(m.yaw, yaw, 90.0);
                let y = m.yaw;
                let a = self.aim();
                a.head_yaw = y;
                a.body_yaw = y;
                if mv.op != Op::MoveTo {
                    self.aim().zza = 0.0;
                    return;
                }
                self.aim().mv.op = Op::Wait;
                let size = if let MobExtra::Slime { size } = self.m().extra { size as f64 } else { 1.0 };
                let speed = (mv.speed * (0.2 + 0.1 * size)) as f32;
                self.set_speed(speed);
                if self.ai().on_ground {
                    if delay <= 0 {
                        let magma = self.name() == "magma_cube";
                        let mut d = (self.rng().int(20) + 10) * if magma { 4 } else { 1 };
                        if aggressive {
                            d /= 3;
                        }
                        if let MoveKind::Slime { delay, .. } = &mut self.aim().mv.kind {
                            *delay = d;
                        }
                        self.aim().jump = true;
                        self.sound(if size > 1.0 { "entity.slime.jump" } else { "entity.slime.jump_small" }, 0.4 * size as f32, 1.0);
                    } else {
                        if let MoveKind::Slime { delay, .. } = &mut self.aim().mv.kind {
                            *delay -= 1;
                        }
                        self.aim().xxa = 0.0;
                        self.set_speed(0.0);
                    }
                }
            }
            MoveKind::Ghast { duration, careful } => {
                if mv.op != Op::MoveTo {
                    return;
                }
                if duration > 0 {
                    if let MoveKind::Ghast { duration, .. } = &mut self.aim().mv.kind {
                        *duration -= 1;
                    }
                    return;
                }
                let n = self.rng().int(5) + 1;
                if let MoveKind::Ghast { duration, .. } = &mut self.aim().mv.kind {
                    *duration = n;
                }
                let p = self.pos();
                let d = [mv.x - p[0], mv.y - p[1], mv.z - p[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let bb = self.bb();
                let steps = len.ceil() as i32;
                let dir = d.map(|v| v / len.max(1.0e-5));
                let free = (1..steps).all(|i| {
                    let b = bb.moved(dir.map(|v| v * i as f64));
                    block_collisions(self.w(), &b).is_empty() && !(careful && super::living::liquid_in(self, &b))
                });
                if free {
                    let k = self.attr(attr::FLYING_SPEED) * 5.0 / 3.0;
                    let v = self.vel();
                    self.set_vel([v[0] + dir[0] * k, v[1] + dir[1] * k, v[2] + dir[2] * k]);
                } else {
                    self.aim().mv.op = Op::Wait;
                }
            }
            MoveKind::Vex => {
                if mv.op != Op::MoveTo {
                    return;
                }
                let p = self.pos();
                let d = [mv.x - p[0], mv.y - p[1], mv.z - p[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let v = self.vel();
                let (w, h, _) = self.dims();
                if len < (w + w + h) / 3.0 {
                    self.aim().mv.op = Op::Wait;
                    self.set_vel(v.map(|x| x * 0.5));
                    return;
                }
                let k = mv.speed * 0.05 / len;
                self.set_vel([v[0] + d[0] * k, v[1] + d[1] * k, v[2] + d[2] * k]);
                let (dx, dz) = match self.target() {
                    None => (self.m().vx, self.m().vz),
                    Some(t) => (t.x - p[0], t.z - p[2]),
                };
                let yaw = -(crate::mob::atan2(dx, dz) as f32) * (180.0 / std::f32::consts::PI);
                self.mm().yaw = yaw;
                self.aim().body_yaw = yaw;
            }
            MoveKind::Phantom { mut speed } => {
                let Special::Phantom { to, .. } = self.ai().special else { return };
                if self.ai().h_collision {
                    self.mm().yaw += 180.0;
                    speed = 0.1;
                }
                let p = self.pos();
                let (mut dx, dy, mut dz) = (to[0] - p[0], to[1] - p[1], to[2] - p[2]);
                let mut h = (dx * dx + dz * dz).sqrt();
                if h.abs() > 1.0e-5 {
                    let k = 1.0 - (dy * 0.7f32 as f64).abs() / h;
                    dx *= k;
                    dz *= k;
                    h = (dx * dx + dz * dz).sqrt();
                    let full = (h * h + dy * dy).sqrt();
                    let old = self.m().yaw;
                    let to = wrap_degrees((crate::mob::atan2(dz, dx) as f32) * (180.0 / std::f32::consts::PI));
                    let yaw = rotate_towards(wrap_degrees(old + 90.0), to, 4.0) - 90.0;
                    self.mm().yaw = yaw;
                    self.aim().body_yaw = yaw;
                    let toward = |v: f32, to: f32, by: f32| if v < to { (v + by).min(to) } else { (v - by).max(to) };
                    speed = if wrap_degrees(old - yaw).abs() < 3.0 {
                        toward(speed, 1.8, 0.005 * (1.8 / speed))
                    } else {
                        toward(speed, 0.2, 0.025)
                    };
                    let pitch = -(((-dy).atan2(h) * 180.0 / std::f32::consts::PI as f64) as f32);
                    self.aim().pitch = pitch;
                    let f = yaw + 90.0;
                    let want = [
                        (speed * cos(f * RAD)) as f64 * (dx / full).abs(),
                        (speed * sin(pitch * RAD)) as f64 * (dy / full).abs(),
                        (speed * sin(f * RAD)) as f64 * (dz / full).abs(),
                    ];
                    let v = self.vel();
                    self.set_vel([0, 1, 2].map(|i| v[i] + (want[i] - v[i]) * 0.2));
                }
                self.aim().mv.kind = MoveKind::Phantom { speed };
            }
            _ => {}
        }
    }
}

/// `customServerAiStep` and the parts of `aiStep` that come before travelling.
/// The part of `customServerAiStep` that is the brain.
pub fn think(c: &mut Cx) {
    if c.m().keep.as_ref().is_some_and(|k| k.brain.is_some()) && super::ghasts::thinks(c.m()) {
        super::brain::tick(c);
        if !c.sync() {
            return;
        }
        if super::minds::has_mind(c.name()) {
            super::minds::after(c);
            if !c.sync() {
                return;
            }
        }
        if let Some(v) = crate::vanilla::villager::villager_mut(c.mm()) {
            v.new_in_village = false;
        }
    }
}

pub fn server_step(c: &mut Cx) {
    think(c);
    if !c.sync() {
        return;
    }
    let name = c.name();
    match name {
        "bee" => super::angry::update(c, false),
        "zombified_piglin" => super::angry::piglin(c),
        _ => {}
    }
    match c.ai().special {
        Special::Blaze { offset, next } => {
            let mut offset = offset;
            let mut next = next - 1;
            if next <= 0 {
                next = 100;
                let r = c.rng();
                offset = (0.5 + 6.891 * (r.f64() - r.f64())) as f32;
            }
            c.aim().special = Special::Blaze { offset, next };
            if c.target().is_some_and(|t| t.eye_y() > c.eye_y() + offset as f64) {
                let m = c.mm();
                m.vy += (0.3f32 as f64 - m.vy) * 0.3f32 as f64;
            }
            let on_ground = c.ai().on_ground;
            let m = c.mm();
            if !on_ground && m.vy < 0.0 {
                m.vy *= 0.6;
            }
        }
        Special::Enderman { changed, stared, flee } => {
            if flee {
                c.aim().special = Special::Enderman { changed, stared, flee: false };
                if c.rng().int(10) != 0 {
                    enderman_random_teleport(c);
                }
            }
            let now = c.ai().tick_count;
            let has = c.ai().target.is_some();
            c.set_speed_modifier("minecraft:attacking", has.then_some(0.15f32 as f64));
            if !has {
                c.aim().special = Special::Enderman { changed: 0, stared: false, flee: false };
            } else if changed == 0 {
                c.aim().special = Special::Enderman { changed: now, stared: true, flee: false };
            }
            if c.bright_outside() && now >= changed + 600 {
                let f = brightness(c);
                let b = c.block();
                if f > 0.5 && c.rng().f32() * 30.0 < (f - 0.4) * 2.0 && c.sky(b) {
                    c.set_target(None);
                    enderman_random_teleport(c);
                }
            }
        }
        Special::Rabbit { .. } => rabbit_step(c),
        Special::Drowned { .. } => {
            // updateSwimming: swims towards prey in water, walks otherwise
            let swim = c.ai().eye_in_water && drowned_swims(c);
            let kind = if swim { super::nav::NavKind::Water } else { super::nav::NavKind::Ground };
            if c.ai().nav.kind != kind {
                let mut nav = super::nav::Nav::new(kind);
                nav.can_float = !swim;
                c.aim().nav = nav;
            }
        }
        Special::Bat { resting, to } => bat_step(c, resting, to),
        Special::Bee(_) => {
            if !super::bees::step(c) {
                return;
            }
        }
        Special::Silverfish { .. } => {
            let yaw = c.m().yaw;
            c.aim().body_yaw = yaw;
        }
        Special::Wither { .. } => wither_step(c),
        Special::Witch { drinking, potion: which } => {
            super::illagers::step(c);
            witch_step(c, drinking, which)
        }
        Special::Illager { .. } => super::illagers::step(c),
        Special::Cat { .. } => super::habits::cat_step(c),
        Special::Happy(_) => super::ghasts::step(c),
        _ if name == "ocelot" => super::habits::cat_step(c),
        Special::Vex { .. } => {
            c.aim().no_physics = true;
            c.set_no_gravity(true);
        }
        _ => {}
    }
    if name == "creeper" || !c.alive() {
        return;
    }
    if name == "chicken" {
        let on_ground = c.ai().on_ground;
        let m = c.mm();
        if !on_ground && m.vy < 0.0 {
            m.vy *= 0.6;
        }
    }
    if matches!(name, "guardian" | "elder_guardian") && !c.ai().in_water && c.ai().on_ground {
        let r = c.rng();
        let (x, z, yaw) = ((r.f32() * 2.0 - 1.0) * 0.4, (r.f32() * 2.0 - 1.0) * 0.4, r.f32() * 360.0);
        let m = c.mm();
        m.vx += x as f64;
        m.vy += 0.5;
        m.vz += z as f64;
        m.yaw = yaw;
        c.aim().on_ground = false;
        c.say(&format!("entity.{name}.flop"));
    }
    if matches!(name, "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole") && !c.ai().in_water && c.ai().on_ground {
        // AbstractFish.aiStep: flopping
        let r = c.rng();
        let (x, z) = ((r.f32() * 2.0 - 1.0) * 0.05, (r.f32() * 2.0 - 1.0) * 0.05);
        let m = c.mm();
        m.vx += x as f64;
        m.vy += 0.4f32 as f64;
        m.vz += z as f64;
        let a = c.aim();
        a.on_ground = false;
        let kind = if name == "pufferfish" { "puffer_fish" } else { name };
        c.say(&format!("entity.{kind}.flop"));
    }
}

impl Cx<'_> {
    /// Add or remove a transient movement speed modifier.
    pub fn set_speed_modifier(&mut self, id: &str, amount: Option<f64>) {
        use crate::vanilla::attributes::{get, get_mut, Modifier, Op as AttrOp};
        let m = self.mm();
        let has = m.ext.as_ref().and_then(|e| get(&e.attributes, attr::MOVEMENT_SPEED)).is_some_and(|a| a.modifiers.iter().any(|x| x.id == id));
        match amount {
            Some(v) if !has => {
                get_mut(&mut m.ext_mut().attributes, attr::MOVEMENT_SPEED).modifiers.push(Modifier { id: id.into(), amount: v, op: AttrOp::AddValue });
            }
            None if has => get_mut(&mut m.ext_mut().attributes, attr::MOVEMENT_SPEED).modifiers.retain(|x| x.id != id),
            _ => {}
        }
    }
}

fn rabbit_step(c: &mut Cx) {
    let Special::Rabbit { mut delay, on_ground: was, .. } = c.ai().special else { return };
    delay = delay.saturating_sub(1);
    let on_ground = c.ai().on_ground;
    let mut jump_to = None;
    if on_ground {
        if !was {
            c.aim().jumping = false;
            delay = if c.ai().mv.speed < 2.2 { 10 } else { 1 };
        }
        let prey = if super::habits::evil(c.m()) && delay == 0 { c.target().filter(|t| c.dist2_to(t) < 16.0) } else { None };
        if let Some(t) = prey {
            let p = c.pos();
            let speed = c.ai().mv.speed;
            c.mm().yaw = yaw_to(t.x - p[0], t.z - p[2]);
            c.aim().mv.to(t.pos(), speed);
            rabbit_start_jump(c);
        }
        let a = c.ai();
        if a.mv.has_wanted() && delay == 0 && !a.jumping {
            let w = c.dims().0 as f32;
            jump_to = Some(match a.nav.path.as_ref().filter(|p| !p.done()) {
                Some(p) => p.entity_pos(p.next, w),
                None => [a.mv.x, a.mv.y, a.mv.z],
            });
        }
    }
    if let Special::Rabbit { delay: d, on_ground: g, .. } = &mut c.aim().special {
        *d = delay;
        *g = on_ground;
    }
    if let Some(p) = jump_to {
        let m = c.mm();
        m.yaw = yaw_to(p[0] - m.x, p[2] - m.z);
        rabbit_start_jump(c);
    }
}

fn bat_step(c: &mut Cx, resting: bool, to: Option<BlockPos>) {
    let b = c.block();
    let above = rel(b, Dir::Up);
    if resting {
        let full = state_bits::solid_render(c.state(above));
        if full {
            let near = c.players().any(|p| !p.spectator() && c.dist2_to(&p) < 16.0);
            if c.rng().int(200) == 0 {
                let y = c.rng().int(360) as f32;
                c.aim().head_yaw = y;
            }
            if !near {
                c.set_vel([0.0; 3]);
                c.mm().y = b.y as f64 + 1.0 - c.dims().1;
                return;
            }
        }
        c.aim().special = Special::Bat { resting: false, to: None };
        c.g.level_event(c.dim, 1025, b, 0, false, c.rt.compression());
        return;
    }
    let mut to = to.filter(|t| blocks::is_air(c.state(*t)) && t.y > c.dim.min_y());
    let p = c.pos();
    let reached = to.is_some_and(|t| (t.x as f64 + 0.5 - p[0]).powi(2) + (t.y as f64 + 0.5 - p[1]).powi(2) + (t.z as f64 + 0.5 - p[2]).powi(2) < 4.0);
    if to.is_none() || c.rng().int(30) == 0 || reached {
        let r = c.rng();
        let d = [r.int(7) - r.int(7), r.int(6) - 2, r.int(7) - r.int(7)];
        to = Some(BlockPos::new(b.x + d[0], b.y + d[1], b.z + d[2]));
    }
    let t = to.unwrap();
    let d = [t.x as f64 + 0.5 - p[0], t.y as f64 + 0.1 - p[1], t.z as f64 + 0.5 - p[2]];
    let sign = |v: f64| if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 };
    let v = c.vel();
    let v = [
        v[0] + (sign(d[0]) * 0.5 - v[0]) * 0.1f32 as f64,
        v[1] + (sign(d[1]) * 0.7f32 as f64 - v[1]) * 0.1f32 as f64,
        v[2] + (sign(d[2]) * 0.5 - v[2]) * 0.1f32 as f64,
    ];
    c.set_vel(v);
    let f = yaw_to(v[0], v[2]);
    c.aim().zza = 0.5;
    let m = c.mm();
    m.yaw += wrap_degrees(f - m.yaw);
    let mut rest = false;
    if c.rng().int(100) == 0 && state_bits::solid_render(c.state(above)) {
        rest = true;
    }
    c.aim().special = Special::Bat { resting: rest, to };
}

fn witch_step(c: &mut Cx, drinking: u8, which: u8) {
    use effect_id as E;
    if drinking > 0 {
        let left = drinking - 1;
        c.aim().special = Special::Witch { drinking: left, potion: which };
        if left == 0 {
            c.set_speed_modifier("minecraft:drinking", None);
            let id = c.id;
            match which {
                1 => c.rt.add_effect(c.g, id, E::WATER_BREATHING, 0, 3600),
                2 => c.rt.add_effect(c.g, id, E::FIRE_RESISTANCE, 0, 3600),
                3 => {
                    let max = super::living::max_health(c.m());
                    let m = c.mm();
                    m.health = (m.health + 4.0).min(max);
                }
                _ => c.rt.add_effect(c.g, id, E::SPEED, 0, 3600),
            }
        }
        return;
    }
    let has = |c: &Cx, e: u8| c.m().ext.as_ref().is_some_and(|x| x.effects.has(e));
    let p = if c.rng().f32() < 0.15 && c.ai().eye_in_water && !has(c, E::WATER_BREATHING) {
        1
    } else if c.rng().f32() < 0.15 && c.m().fire_ticks > 0 && !has(c, E::FIRE_RESISTANCE) {
        2
    } else if c.rng().f32() < 0.05 && c.m().health < super::living::max_health(c.m()) {
        3
    } else if c.rng().f32() < 0.5 && !has(c, E::SPEED) && c.target().is_some_and(|t| c.dist2_to(&t) > 121.0) {
        4
    } else {
        return;
    };
    c.aim().special = Special::Witch { drinking: 32, potion: p };
    c.sound("entity.witch.drink", 1.0, 1.0);
    c.set_speed_modifier("minecraft:drinking", Some(-0.25));
}

fn wither_step(c: &mut Cx) {
    // aiStep: hover above the target
    let t = c.target();
    let v = c.vel();
    let mut v = [v[0], v[1] * 0.6f32 as f64, v[2]];
    let hurt_half = c.m().health <= super::living::max_health(c.m()) / 2.0;
    if let Some(t) = t {
        let y = c.m().y;
        if y < t.y || !hurt_half && y < t.y + 5.0 {
            v[1] = v[1].max(0.0);
            v[1] += 0.3 - v[1] * 0.6f32 as f64;
        }
        let p = c.pos();
        let (dx, dz) = (t.x - p[0], t.z - p[2]);
        let h2 = dx * dx + dz * dz;
        if h2 > 9.0 {
            let d = h2.sqrt();
            v[0] += dx / d * 0.3 - v[0] * 0.6;
            v[2] += dz / d * 0.3 - v[2] * 0.6;
        }
    }
    c.set_vel(v);
    if v[0] * v[0] + v[2] * v[2] > 0.05 {
        c.mm().yaw = yaw_to(v[0], v[2]);
    }
    let Special::Wither { mut next, mut idle, mut heads, breaks } = c.ai().special else { return };
    if super::hurt::note(c.m(), "Invul") > 0.0 {
        return;
    }
    let now = c.ai().tick_count;
    for i in 0..2 {
        if next[i] > 0 {
            next[i] -= 1;
            continue;
        }
        next[i] = 10 + c.rng().int(10) as u16;
        if c.difficulty() >= 2 {
            idle[i] += 1;
            if idle[i] > 15 {
                let p = c.pos();
                let r = c.rng();
                let to = [p[0] + (r.f64() * 2.0 - 1.0) * 10.0, p[1] + (r.f64() * 2.0 - 1.0) * 5.0, p[2] + (r.f64() * 2.0 - 1.0) * 10.0];
                wither_shoot(c, i + 1, to);
                idle[i] = 0;
            }
        }
        match c.ent(heads[i]).filter(|e| heads[i] != 0 && e.alive && e.vulnerable_player() && c.dist2_to(e) <= 900.0) {
            Some(e) if c.sees(&e) => {
                wither_shoot(c, i + 1, [e.x, e.y + e.eye * 0.5, e.z]);
                next[i] = 40 + c.rng().int(20) as u16;
                idle[i] = 0;
            }
            Some(_) => heads[i] = 0,
            None => {
                let all = c.around(Class::WitherTarget, 20.0, 8.0);
                let p = c.pos();
                heads[i] = c.nearest_of(all, COMBAT.range(20.0), p, Pred::NoCreative).map_or(0, |e| e.id);
            }
        }
    }
    c.aim().special = Special::Wither { next, idle, heads, breaks: breaks.saturating_sub(1) };
    if breaks == 1 && c.g.rules(c.dim).get_bool(rule::MOB_GRIEFING) {
        wither_breaks(c);
    }
    if now % 20 == 0 {
        let max = super::living::max_health(c.m());
        let m = c.mm();
        m.health = (m.health + 1.0).min(max);
    }
}

/// The blocks around a wither that was hurt.
fn wither_breaks(c: &mut Cx) {
    let (w, h, _) = super::dims(c.m());
    let r = (w / 2.0 + 1.0).floor() as i32;
    let at = c.block();
    let (dim, id) = (c.dim, c.id);
    let mut any = false;
    for z in -r..=r {
        for y in 0..=h.floor() as i32 {
            for x in -r..=r {
                let p = BlockPos::new(at.x + x, at.y + y, at.z + z);
                let st = c.w().get_block(p);
                if blocks::is_air(st) || tagged(st, "wither_immune") || !c.may_alter(p) {
                    continue;
                }
                any = true;
                c.rt.world_act(c.g, dim, c.interner, |w, cx| atomic_world::vredstone::destroy_block(w, cx, p, true, atomic_world::vredstone::UPDATE_LIMIT));
                c.g.block_event(dim, Event::BlockDestroy, p, id);
            }
        }
    }
    if any {
        c.g.level_event(dim, 1022, at, 0, false, c.rt.compression());
    }
}

/// `WitherBoss.customServerAiStep` while it charges up; false when the mob is gone.
fn wither_charges(c: &mut Cx) -> bool {
    let left = super::hurt::note(c.m(), "Invul") as i32 - 1;
    if left < 0 {
        return true;
    }
    if left == 0 {
        let (id, dim, p) = (c.id, c.dim, c.pos());
        let eye = super::dims(c.m()).2;
        let mut b = Blast::new(7.0, Interaction::Mob).by(Some(id));
        b.source = Some(id);
        c.rt.explode(c.g, dim, (p[0], p[1] + eye, p[2]), b, c.interner);
        if !c.sync() {
            return false;
        }
        if !c.m().ext.as_ref().is_some_and(|e| e.silent) {
            c.g.global_event(dim, 1023, p, c.rt.compression());
        }
    }
    super::raids::set_note(c.mm(), "Invul", Tag::Int(left));
    c.aim().bar = 1.0 - left as f32 / 220.0;
    if c.ai().tick_count % 10 == 0 {
        let max = super::living::max_health(c.m());
        let m = c.mm();
        m.health = (m.health + 10.0).min(max);
    }
    true
}

/// Everything after the AI step; false when the mob is gone.
pub fn after_tick(c: &mut Cx) -> bool {
    let name = c.name();
    match c.ai().special {
        Special::Creeper { swell, dir, ignited } => {
            let dir = if ignited { 1 } else { dir };
            if dir > 0 && swell == 0 {
                c.sound("entity.creeper.primed", 1.0, 0.5);
                let id = c.id;
                c.g.entity_event(Event::PrimeFuse, id, id);
            }
            let swell = (swell + dir).max(0);
            c.aim().special = Special::Creeper { swell, dir, ignited };
            let own = |k: &str, d: f64| if swell > 0 && c.m().keep.as_ref().is_some_and(|x| x.nbt.as_ref().is_some_and(|n| n.get(k).is_some())) { super::hurt::note(c.m(), k) } else { d };
            if swell > 0 && swell as f64 >= own("Fuse", 30.0) {
                let radius = own("ExplosionRadius", 3.0) as i8 as f32;
                let (id, dim, p, powered) = (c.id, c.dim, c.pos(), c.m().charged);
                let mut b = Blast::new(if powered { radius * 2.0 } else { radius }, Interaction::Mob).by(Some(id));
                b.source = Some(id);
                c.rt.explode(c.g, dim, (p[0], p[1], p[2]), b, c.interner);
                c.g.mobs.retain(|m| m.entity_id != id);
                return false;
            }
        }
        Special::Wither { .. } => return wither_charges(c),
        Special::Slime { on_ground } => {
            let now = c.ai().on_ground;
            if now && !on_ground {
                let small = matches!(c.m().extra, MobExtra::Slime { size } if size <= 1);
                c.sound(if small { "entity.slime.squish_small" } else { "entity.slime.squish" }, 0.4, 1.0);
            }
            c.aim().special = Special::Slime { on_ground: now };
        }
        Special::Rabbit { ticks, duration, .. } => {
            let (mut t, mut d) = (ticks, duration);
            if t != d {
                t += 1;
            } else if d != 0 {
                (t, d) = (0, 0);
                c.aim().jumping = false;
            }
            if let Special::Rabbit { ticks, duration, .. } = &mut c.aim().special {
                (*ticks, *duration) = (t, d);
            }
        }
        Special::Vex { charging, mut life, home } => {
            if life > 0 {
                life -= 1;
                if life == 0 {
                    life = 20;
                    if !c.hurt_me(1.0, "starve") {
                        return false;
                    }
                }
            }
            c.aim().special = Special::Vex { charging, life, home };
        }
        Special::Squid { v, mut movement, mut speed } => {
            // Squid.aiStep
            movement += speed;
            if movement > std::f32::consts::TAU {
                movement = 0.0;
                if c.rng().int(10) == 0 {
                    speed = 1.0 / (c.rng().f32() + 1.0) * 0.2;
                }
                c.event(19);
            }
            if c.ai().in_water {
                if movement < std::f32::consts::PI {
                    let f = movement / std::f32::consts::PI;
                    if f > 0.75 {
                        c.set_vel(v.map(|x| x as f64));
                    }
                } else {
                    let w = c.vel();
                    c.set_vel(w.map(|x| x * 0.9));
                }
                let w = c.vel();
                let yaw = -(crate::mob::atan2(w[0], w[2]) as f32) * (180.0 / std::f32::consts::PI);
                let a = c.aim();
                a.body_yaw += (yaw - a.body_yaw) * 0.1;
                let y = a.body_yaw;
                c.mm().yaw = y;
            } else {
                let m = c.mm();
                m.vx = 0.0;
                m.vy = (m.vy - 0.08) * 0.98f32 as f64;
                m.vz = 0.0;
            }
            c.aim().special = Special::Squid { v, movement, speed };
        }
        Special::Bat { resting, .. } if !resting => c.mm().vy *= 0.6,
        _ => {}
    }
    if name == "snow_golem" && c.mob_griefing() {
        let snow = atomic_data::default_state_by_name("snow").unwrap_or(0);
        let p = c.pos();
        for i in 0..4 {
            let q = BlockPos::new(
                (p[0] + (i % 2 * 2 - 1) as f64 * 0.25).floor() as i32,
                p[1].floor() as i32,
                (p[2] + (i / 2 % 2 * 2 - 1) as f64 * 0.25).floor() as i32,
            );
            if blocks::is_air(c.state(q)) && atomic_world::behavior::can_survive(c.w(), q, snow) && c.may_alter(q) {
                c.set_block(q, snow, 3);
            }
        }
    }
    if name == "chicken" && !c.m().is_baby {
        c.mm().egg_time -= 1;
        if c.m().egg_time <= 0 {
            let next = 6000 + c.rng().int(6000);
            c.mm().egg_time = next;
            let egg = ItemStack::new(atomic_data::item_id_by_name("egg").unwrap_or(0) as i32, 1);
            let p = c.pos();
            c.sound("entity.chicken.egg", 1.0, 1.0);
            c.rt.spawn_dropped_item_locked(c.g, c.dim, egg, p[0], p[1], p[2]);
        }
    }
    c.alive()
}

/// Mobs that react the moment they are hurt.
pub fn on_hurt(m: &mut WorldMob, by_someone: bool) {
    if let Some(a) = &mut m.ai {
        if let Special::Enderman { flee, .. } = &mut a.special {
            *flee |= !by_someone;
        }
        if let Special::Silverfish { friends } = &mut a.special {
            if *friends == 0 {
                *friends = half(20);
            }
        }
    }
}

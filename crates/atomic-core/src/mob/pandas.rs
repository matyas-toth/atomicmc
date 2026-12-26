//! Pandas, each after its genes: sitting down to eat, rolling, sneezing and lying about (`Panda`).

use super::goals::{half, JUMP, LOOK, MOVE};
use super::special::Special;
use super::{cos, sin, Cx, ItemStack, RAD};
use crate::mob_ai::WorldMob;
use crate::vanilla::nbt::Tag;
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::sculk::Event;

pub const SNEEZES: u8 = 2;
pub const ROLLS: u8 = 4;
pub const SITS: u8 = 8;
pub const LIES: u8 = 16;

#[derive(Debug, Clone, Copy, Default)]
pub struct Panda {
    pub flags: u8,
    /// `getUnhappyCounter`, `getSneezeCounter`, `getEatCounter`
    pub unhappy: i32,
    pub sneezes: i32,
    pub eats: i32,
    rolled: i32,
    roll: [f32; 2],
    pub got_bamboo: bool,
    pub bit: bool,
    /// `unhappyCooldown`
    sad_until: i32,
}

#[derive(Debug, Clone, Copy)]
pub enum Mood {
    Sit { cooldown: i32 },
    Lie { cooldown: i32 },
    Sneeze,
    Roll,
}

pub fn traits(t: &Mood) -> (u8, bool) {
    match t {
        Mood::Sit { .. } => (MOVE, false),
        Mood::Lie { .. } | Mood::Sneeze => (0, false),
        Mood::Roll => (MOVE | LOOK | JUMP, false),
    }
}

pub fn state(m: &WorldMob) -> Option<Panda> {
    match m.ai.as_ref().map(|a| a.special) {
        Some(Special::Panda(p)) => Some(p),
        _ => None,
    }
}

pub fn state_mut(m: &mut WorldMob) -> Option<&mut Panda> {
    match m.ai.as_mut().map(|a| &mut a.special) {
        Some(Special::Panda(p)) => Some(p),
        _ => None,
    }
}

fn st(c: &mut Cx) -> &mut Panda {
    if !matches!(c.ai().special, Special::Panda(_)) {
        c.aim().special = Special::Panda(Panda::default());
    }
    match &mut c.aim().special {
        Special::Panda(p) => p,
        _ => unreachable!(),
    }
}

fn is(c: &Cx, flag: u8) -> bool {
    matches!(c.ai().special, Special::Panda(p) if p.flags & flag != 0)
}

fn set(c: &mut Cx, flag: u8, on: bool) {
    let p = st(c);
    if on {
        p.flags |= flag;
    } else {
        p.flags &= !flag;
    }
}

/// `getVariantFromGenes`: recessive ones need to be there twice.
pub fn variant(m: &WorldMob) -> &'static str {
    const GENES: [&str; 7] = ["normal", "lazy", "worried", "playful", "brown", "weak", "aggressive"];
    let gene = |k: &str| {
        let n = m.keep.as_ref().and_then(|x| x.nbt.as_ref()).and_then(|n| n.get(k)).and_then(Tag::as_str).unwrap_or("normal");
        GENES.iter().find(|g| **g == n.trim_start_matches("minecraft:")).copied().unwrap_or("normal")
    };
    let (a, b) = (gene("MainGene"), gene("HiddenGene"));
    if matches!(a, "brown" | "weak") && a != b { "normal" } else { a }
}

fn like(c: &Cx, v: &str) -> bool {
    variant(c.m()) == v
}

/// `isScared`
pub fn scared(c: &Cx) -> bool {
    c.g.thundering && like(c, "worried")
}

/// `canPerformAction`
pub fn free(c: &Cx) -> bool {
    let Special::Panda(p) = c.ai().special else { return true };
    p.flags & (LIES | ROLLS | SITS) == 0 && p.eats == 0 && !scared(c)
}

fn mouth(c: &Cx) -> ItemStack {
    c.m().worn(0)
}

fn food(s: &ItemStack) -> bool {
    super::goals::Tempt::Tag("panda_eats_from_ground").is(s.item_id)
}

/// `tryToSit`
fn sits_down(c: &mut Cx) {
    if !c.ai().in_water {
        let a = c.aim();
        a.zza = 0.0;
        a.nav.stop();
        set(c, SITS, true);
    }
}

/// Fed by hand while it is not hungry for company.
pub fn takes_food(c: &mut Cx, s: ItemStack) {
    sits_down(c);
    st(c).eats = 1;
    c.mm().wear(0, s);
}

pub fn gets_up(m: &mut WorldMob) {
    if let Some(p) = state_mut(m) {
        p.flags &= !SITS;
    }
}

pub fn can_use(c: &mut Cx, t: &mut Mood) -> bool {
    let now = c.ai().tick_count as i32;
    match t {
        Mood::Sit { cooldown } => {
            *cooldown <= now
                && !c.m().is_baby
                && !c.ai().in_water
                && free(c)
                && st(c).unhappy <= 0
                && (!mouth(c).is_empty() || super::foxes::lies_near(c, 6.0, food).is_some())
        }
        Mood::Lie { cooldown } => *cooldown < now && like(c, "lazy") && free(c) && c.rng().int(half(400)) == 1,
        Mood::Sneeze => c.m().is_baby && free(c) && (like(c, "weak") && c.rng().int(half(500)) == 1 || c.rng().int(half(6000)) == 1),
        Mood::Roll => {
            let playful = like(c, "playful");
            if !(c.m().is_baby || playful) || !c.ai().on_ground || !free(c) {
                return false;
            }
            let yaw = c.m().yaw * RAD;
            let step = |v: f32| if v.abs() > 0.5 { v.signum() as i32 } else { 0 };
            let b = c.block();
            let q = BlockPos::new(b.x + step(-sin(yaw)), b.y - 1, b.z + step(cos(yaw)));
            blocks::is_air(c.state(q)) || playful && c.rng().int(half(60)) == 1 || c.rng().int(half(500)) == 1
        }
    }
}

pub fn continues(c: &mut Cx, t: &mut Mood) -> bool {
    match t {
        Mood::Sit { .. } | Mood::Lie { .. } => {
            let lazy = like(c, "lazy");
            !c.ai().in_water && (lazy || c.rng().int(half(600)) != 1) && c.rng().int(half(2000)) != 1
        }
        _ => false,
    }
}

pub fn start(c: &mut Cx, t: &mut Mood) {
    match t {
        Mood::Sit { cooldown } => {
            if !mouth(c).is_empty() {
                sits_down(c);
            } else if let Some(p) = super::foxes::lies_near(c, 8.0, food) {
                c.go_to(p, 1.2f32 as f64);
            }
            *cooldown = 0;
        }
        Mood::Lie { cooldown } => {
            set(c, LIES, true);
            *cooldown = 0;
        }
        Mood::Sneeze => sneeze(c, true),
        Mood::Roll => set(c, ROLLS, true),
    }
}

pub fn stop(c: &mut Cx, t: &mut Mood) {
    let now = c.ai().tick_count as i32;
    match t {
        Mood::Sit { cooldown } => {
            let s = mouth(c);
            if !s.is_empty() {
                let p = c.pos();
                c.rt.spawn_dropped_item_locked(c.g, c.dim, s, p[0], p[1], p[2]);
                c.mm().wear(0, ItemStack::EMPTY);
                let n = if like(c, "lazy") { c.rng().int(50) } else { c.rng().int(150) } + 10;
                *cooldown = now + n * 20;
            }
            set(c, SITS, false);
        }
        Mood::Lie { cooldown } => {
            set(c, LIES, false);
            *cooldown = now + 200;
        }
        _ => {}
    }
}

pub fn run(c: &mut Cx, t: &mut Mood) {
    if matches!(t, Mood::Sit { .. }) && !is(c, SITS) && !mouth(c).is_empty() {
        sits_down(c);
    }
}

fn sneeze(c: &mut Cx, on: bool) {
    set(c, SNEEZES, on);
    if !on {
        st(c).sneezes = 0;
    }
}

/// `PandaBreedGoal.canUse`: without bamboo around it is not in the mood, and shows it.
pub fn in_the_mood(c: &mut Cx) -> bool {
    if st(c).unhappy != 0 {
        return false;
    }
    let b = c.block();
    let bamboo = (0..3).any(|y| {
        (-7..=7).any(|x: i32| (-7..=7).any(|z: i32| atomic_data::block_def_for_state(c.state(BlockPos::new(b.x + x, b.y + y, b.z + z))).name == "bamboo"))
    });
    if bamboo {
        return true;
    }
    let now = c.ai().tick_count as i32;
    let p = st(c);
    if p.sad_until <= now {
        p.unhappy = 32;
        p.sad_until = now + 600;
    }
    false
}

/// `Panda.tick`
pub fn tick(c: &mut Cx) {
    let target = c.target();
    if like(c, "worried") {
        if c.g.thundering && !c.ai().in_water {
            set(c, SITS, true);
            st(c).eats = 0;
        } else if st(c).eats == 0 {
            set(c, SITS, false);
        }
    }
    if target.is_none() {
        let p = st(c);
        (p.got_bamboo, p.bit) = (false, false);
    }
    let sad = st(c).unhappy;
    if sad > 0 {
        if let Some(t) = &target {
            c.face(t, 90.0, 90.0);
        }
        if sad == 29 || sad == 14 {
            c.sound("entity.panda.cant_breed", 1.0, 1.0);
        }
        st(c).unhappy = sad - 1;
    }
    if is(c, SNEEZES) {
        let p = st(c);
        p.sneezes += 1;
        let n = p.sneezes;
        if n > 20 {
            sneeze(c, false);
            sneezed(c);
        } else if n == 1 {
            c.sound("entity.panda.pre_sneeze", 1.0, 1.0);
        }
    }
    if is(c, ROLLS) {
        rolls(c);
    } else {
        st(c).rolled = 0;
    }
    if is(c, SITS) {
        c.aim().pitch = 0.0;
    }
    eating(c);
}

fn rolls(c: &mut Cx) {
    let v = c.vel();
    let (yaw, baby, ground) = (c.m().yaw * RAD, c.m().is_baby, c.ai().on_ground);
    let p = st(c);
    p.rolled += 1;
    match p.rolled {
        33.. => set(c, ROLLS, false),
        1 => {
            let k = if baby { 0.1f32 } else { 0.2 };
            p.roll = [v[0] as f32 - sin(yaw) * k, v[2] as f32 + cos(yaw) * k];
            let r = p.roll;
            c.set_vel([r[0] as f64, 0.27, r[1] as f64]);
        }
        7 | 15 | 23 => c.set_vel([0.0, if ground { 0.27 } else { v[1] }, 0.0]),
        _ => {
            let r = p.roll;
            c.set_vel([r[0] as f64, v[1], r[1] as f64]);
        }
    }
}

/// `afterSneeze`: the others jump.
fn sneezed(c: &mut Cx) {
    c.sound("entity.panda.sneeze", 1.0, 1.0);
    let b = c.bb().inflate(10.0);
    let near: Vec<i32> = c.mobs_in(&b).filter(|e| atomic_data::entity_def(e.kind).is_some_and(|d| d.name == "panda")).map(|e| e.id).collect();
    for id in near {
        let Some(i) = super::index_of(c.g, id) else { continue };
        let mut o = Cx { rt: c.rt, g: &mut *c.g, interner: c.interner, id, i, dim: c.dim, now: c.now };
        if o.m().ai.is_some() && !o.m().is_baby && o.ai().on_ground && !o.ai().in_water && free(&o) {
            super::living::jump_from_ground(&mut o);
        }
    }
    if c.g.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_MOB_LOOT) {
        let p = c.pos();
        for i in super::beasts::gift(c, "gameplay/panda_sneeze") {
            c.rt.spawn_dropped_item_locked(c.g, c.dim, i, p[0], p[1], p[2]);
        }
    }
}

/// `handleEating`
fn eating(c: &mut Cx) {
    let s = mouth(c);
    let sits = is(c, SITS);
    if st(c).eats == 0 && sits && !scared(c) && !s.is_empty() && c.rng().int(80) == 1 {
        st(c).eats = 1;
    } else if s.is_empty() || !sits {
        st(c).eats = 0;
    }
    let n = st(c).eats;
    if n == 0 {
        return;
    }
    if n % 5 == 0 {
        let vol = 0.5 + 0.5 * c.rng().int(2) as f32;
        let pitch = (c.rng().f32() - c.rng().f32()) * 0.2 + 1.0;
        c.sound("entity.panda.eat", vol, pitch);
    }
    if n > 80 && c.rng().int(20) == 1 {
        if n > 100 && food(&s) {
            c.mm().wear(0, ItemStack::EMPTY);
            let id = c.id;
            c.g.entity_event(Event::Eat, id, id);
            set(c, SITS, false);
        }
        st(c).eats = 0;
        return;
    }
    st(c).eats = n + 1;
}

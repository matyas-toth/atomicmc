//! What mobs sound like: idle, when hurt, dying and walking (`getAmbientSound` and its siblings of
//! every entity class).

use atomic_world::sculk::Event;
use super::special::Special;
use super::{Cx, Rng};
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::vredstone::tagged;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Ambient,
    Hurt,
    Death,
}

/// Sounds are named after the entity, these ones after another.
fn voice(name: &'static str) -> &'static str {
    match name {
        "mooshroom" => "cow",
        "trader_llama" => "llama",
        "cave_spider" => "spider",
        "pufferfish" => "puffer_fish",
        "zombified_piglin" => "zombified_piglin",
        n => n,
    }
}

const WOLVES: [&str; 7] = ["wolf", "wolf_angry", "wolf_big", "wolf_cute", "wolf_grumpy", "wolf_puglin", "wolf_sad"];

fn water(m: &WorldMob) -> bool {
    m.ai.as_ref().is_some_and(|a| a.in_water)
}

/// The sound of a mob, `None` when it keeps quiet. `bright` is `Level.isBrightOutside`.
pub fn sound(m: &WorldMob, kind: Kind, r: &mut Rng, bright: bool, trading: bool) -> Option<String> {
    let name = m.def().name;
    let ai = m.ai.as_deref();
    let grounded = ai.is_none_or(|a| a.on_ground);
    let wet = water(m);
    let tame = matches!(m.extra, MobExtra::Tamed { .. });
    let angry = m.anger_ticks > 0 || ai.is_some_and(|a| a.target.is_some());
    let tiny = matches!(m.extra, MobExtra::Slime { size } if size <= 1);
    let what = match kind {
        Kind::Ambient => "ambient",
        Kind::Hurt => "hurt",
        Kind::Death => "death",
    };
    let s = |x: &str| Some(format!("entity.{}.{x}", voice(name)));
    match (name, kind) {
        ("wolf", _) => {
            let v = m.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("sound_variant")).and_then(|v| v.as_str()).unwrap_or("");
            let v = v.trim_start_matches("minecraft:");
            let w = WOLVES.iter().find(|w| w.strip_prefix("wolf_") == Some(v)).copied().unwrap_or("wolf");
            let x = match kind {
                Kind::Ambient if angry => "growl",
                Kind::Ambient if r.int(3) != 0 => "ambient",
                Kind::Ambient if tame && m.health < 20.0 => "whine",
                Kind::Ambient => "pant",
                _ => what,
            };
            Some(format!("entity.{w}.{x}"))
        }
        ("warden", Kind::Ambient) => match super::warden::active_anger(m) {
            _ if matches!(super::warden::pose(m), 11 | super::warden::EMERGING | super::warden::DIGGING) => None,
            80.. => s("angry"),
            40.. => s("agitated"),
            _ => s("ambient"),
        },
        ("bat", Kind::Ambient) if matches!(ai.map(|a| &a.special), Some(Special::Bat { resting: true, .. })) && r.int(4) != 0 => None,
        ("bee" | "tadpole" | "creeper" | "slime" | "magma_cube" | "iron_golem" | "pufferfish", Kind::Ambient) => None,
        ("cat", Kind::Ambient) => match tame {
            false => s("stray_ambient"),
            _ if m.love_ticks > 0 => s("purr"),
            _ if r.int(4) == 0 => s("purreow"),
            _ => s("ambient"),
        },
        ("dolphin", Kind::Ambient) if wet => s("ambient_water"),
        ("shulker", Kind::Hurt) if !m.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("Peek")).is_some_and(|v| v.as_f64() != Some(0.0)) => {
            s("hurt_closed")
        }
        ("drowned", _) if wet => s(&format!("{what}_water")),
        ("guardian" | "elder_guardian", _) if !wet => s(&format!("{what}_land")),
        ("fox", Kind::Ambient) if !bright && r.f32() < 0.1 => s("screech"),
        ("happy_ghast", _) => Some(format!("entity.{}.{what}", if m.is_baby { "ghastling" } else { "happy_ghast" })),
        ("polar_bear", Kind::Ambient) if m.is_baby => s("ambient_baby"),
        ("turtle", Kind::Ambient) => if !wet && grounded && !m.is_baby { s("ambient_land") } else { None },
        ("turtle", _) if m.is_baby => s(&format!("{what}_baby")),
        ("allay", Kind::Ambient) => {
            let holds = m.equipment.as_ref().is_some_and(|e| !e[0].is_empty());
            s(if holds { "ambient_with_item" } else { "ambient_without_item" })
        }
        ("axolotl", Kind::Ambient) => s(if wet { "idle_water" } else { "idle_air" }),
        ("skeleton_horse", Kind::Ambient) if ai.is_some_and(|a| a.eye_in_water) => s("ambient_water"),
        ("sniffer", Kind::Ambient) if super::beasts::state(m).is_some_and(|x| matches!(x.state, 4 | 5)) => None,
        ("sniffer", Kind::Ambient) => s("idle"),
        ("armadillo", Kind::Ambient) if super::beasts::scared(m) => None,
        ("armadillo", Kind::Hurt) if super::beasts::scared(m) => s("hurt_reduced"),
        ("goat", _) if super::beasts::screams(m) => s(&format!("screaming.{what}")),
        ("breeze", Kind::Ambient) => s(if grounded { "idle_ground" } else { "idle_air" }),
        ("enderman", Kind::Ambient) if matches!(ai.map(|a| &a.special), Some(Special::Enderman { stared: true, .. })) => s("scream"),
        ("slime" | "magma_cube", _) if tiny => s(&format!("{what}_small")),
        ("hoglin" | "piglin", Kind::Ambient) => Some(super::piglins::voice(m, false).to_string()),
        ("zoglin" | "zombified_piglin", Kind::Ambient) if angry => s("angry"),
        ("villager", Kind::Ambient) if m.sleeping().is_some() => None,
        ("villager" | "wandering_trader", Kind::Ambient) if trading => s("trade"),
        ("ender_dragon", Kind::Death) => None,
        ("armor_stand", Kind::Ambient) => None,
        ("armor_stand", Kind::Hurt) => s("hit"),
        ("armor_stand", Kind::Death) => s("break"),
        _ => s(what),
    }
}

/// `getAmbientSoundInterval`
pub fn interval(name: &str, category: atomic_data::MobCategory) -> i16 {
    use atomic_data::MobCategory::*;
    match name {
        "ocelot" => 900,
        "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" | "camel" => 400,
        "turtle" => 200,
        "guardian" | "elder_guardian" => 160,
        "iron_golem" | "snow_golem" | "shulker" | "hoglin" => 120,
        "villager" | "wandering_trader" | "bat" | "allay" => 80,
        _ => match category {
            Creature | WaterCreature | WaterAmbient | UndergroundWater | Axolotls => 120,
            _ => 80,
        },
    }
}

/// `getSoundVolume`
pub fn volume(m: &WorldMob) -> f32 {
    match m.def().name {
        "bat" => 0.1,
        "cow" | "mooshroom" | "bee" | "squid" | "glow_squid" | "allay" | "wolf" => 0.4,
        "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" | "camel" => 0.8,
        "ghast" | "ender_dragon" => 5.0,
        "warden" => 4.0,
        "slime" | "magma_cube" => match m.extra {
            MobExtra::Slime { size } => 0.4 * size as f32,
            _ => 0.4,
        },
        _ => 1.0,
    }
}

/// `getVoicePitch`
fn pitch(m: &WorldMob, r: &mut Rng) -> f32 {
    let spread = (r.f32() - r.f32()) * 0.2;
    match m.def().name {
        "happy_ghast" => 1.0,
        "bat" => (spread + 1.0) * 0.95,
        "parrot" => spread + 1.0,
        "zombie_villager" if m.is_baby => spread + 2.0,
        _ if m.is_baby => spread + 1.5,
        _ => spread + 1.0,
    }
}

pub fn voice_pitch(c: &mut Cx) -> f32 {
    let mut r = c.rng().clone();
    let p = pitch(c.m(), &mut r);
    *c.rng() = r;
    p
}

fn source(m: &WorldMob) -> i32 {
    // Rabbit.getSoundSource: the killer one is hostile
    if m.is_hostile() || m.def().name == "rabbit" && m.variant == 99 {
        5
    } else {
        6
    }
}

impl TenantRuntime {
    /// `Entity.makeSound` of a mob.
    pub(crate) fn mob_sound(&self, g: &TenantInner, m: &WorldMob, kind: Kind) {
        if m.ext.as_ref().is_some_and(|e| e.silent) {
            return;
        }
        let mut r = Rng(m.uuid.as_u128() as u64 ^ (g.meta.world_age as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ kind as u64);
        r.f32();
        let trading = g.players.values().any(|p| p.trading_with() == Some(m.entity_id));
        let bright = crate::tenant::sky_darken_and_angle(g).0 < 4;
        if let Some(s) = sound(m, kind, &mut r, bright, trading) {
            let (v, p) = (volume(m), pitch(m, &mut r));
            g.play_sound(m.dimension, (m.x, m.y, m.z), &s, source(m), v, p, None, self.compression());
        }
    }
}

/// `Mob.baseTick`: now and then a mob says something.
pub fn ambient(c: &mut Cx) {
    let quiet = c.ai().ambient_time;
    c.aim().ambient_time = quiet.saturating_add(1);
    if c.rng().int(1000) >= quiet as i32 {
        return;
    }
    let d = c.m().def();
    let n = -interval(d.name, d.category);
    c.aim().ambient_time = n;
    let name = c.name();
    let has_target = c.ai().target.is_some();
    if name == "breeze" && has_target && c.ai().on_ground || matches!(name, "piglin" | "piglin_brute") && c.br().active != super::brain::Activity::Idle {
        return;
    }
    let i = c.i;
    c.rt.mob_sound(c.g, &c.g.mobs[i], Kind::Ambient);
}

/// Sound, volume and pitch of a step; `None` for the sound of the block.
fn step(m: &WorldMob, st: u16, lava: bool) -> Option<(String, f32, f32)> {
    let name = m.def().name;
    let own = |v: f32| Some((format!("entity.{}.step", voice(name)), v, 1.0));
    match name {
        "cow" | "mooshroom" | "chicken" | "panda" | "parrot" | "pig" | "polar_bear" | "armadillo" | "frog" | "goat" | "llama" | "trader_llama"
        | "sheep" | "sniffer" | "wolf" | "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" | "skeleton" | "stray" | "bogged"
        | "wither_skeleton" | "spider" | "cave_spider" | "ravager" | "zoglin" | "creaking" | "hoglin" | "piglin" | "piglin_brute" => {
            if name == "zombified_piglin" {
                return Some(("entity.zombie.step".into(), 0.15, 1.0));
            }
            own(0.15)
        }
        "turtle" => Some((if m.is_baby { "entity.turtle.shamble_baby" } else { "entity.turtle.shamble" }.into(), 0.15, 1.0)),
        "iron_golem" => own(1.0),
        "warden" => own(10.0),
        "strider" => Some((if lava { "entity.strider.step_lava" } else { "entity.strider.step" }.into(), 1.0, 1.0)),
        "camel" => Some((if tagged(st, "camel_sand_step_sound_blocks") { "entity.camel.step_sand" } else { "entity.camel.step" }.into(), 1.0, 1.0)),
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" => {
            let s = atomic_data::sound_type(st);
            let wood = s.step.contains("wood") || s.step.contains("stem");
            Some((if wood { "entity.horse.step_wood" } else { "entity.horse.step" }.into(), s.volume * 0.15, s.pitch))
        }
        _ => None,
    }
}

/// `Entity.applyMovementEmissionAndPlaySound` after a move of `d`.
pub fn steps(c: &mut Cx, d: [f64; 3], legacy: BlockPos, below: BlockPos) {
    let name = c.name();
    if name == "shulker" {
        return;
    }
    // Only events, no sounds
    let mute = matches!(name, "bat" | "squid" | "glow_squid" | "breeze" | "endermite" | "guardian" | "elder_guardian" | "silverfish");
    let under = c.state(below);
    let climbs = tagged(under, "climbable") || atomic_data::block_def_for_state(under).name == "powder_snow";
    let k = 0.6f32 as f64;
    let flat = ((d[0] * d[0] + d[2] * d[2]).sqrt() * k) as f32;
    let full = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() * k) as f32;
    let a = c.aim();
    a.move_dist += if climbs { full } else { flat };
    if a.move_dist <= a.next_step || blocks::is_air(under) {
        return;
    }
    let (walks, wet) = (a.on_ground || climbs, a.in_water);
    let st = c.state(legacy);
    let steps = walks && (!blocks::is_air(st) || legacy != below);
    if !steps && !wet {
        return;
    }
    let a = c.aim();
    a.next_step = a.move_dist.trunc() + 1.0;
    let (dim, at, id) = (c.dim, c.pos(), c.id);
    c.g.game_event(dim, if steps { Event::Step } else { Event::Swim }, at, id, if steps { under } else { 0 });
    let quiet = c.m().ext.as_ref().is_some_and(|e| e.silent);
    if quiet || mute {
        return;
    }
    if !steps {
        let v = c.vel();
        let f = 0.2f32 as f64;
        let speed = (((v[0] * v[0] * f + v[1] * v[1] + v[2] * v[2] * f).sqrt() as f32) * 0.35).min(1.0);
        let s = match name {
            "dolphin" | "turtle" | "axolotl" | "drowned" => format!("entity.{name}.swim"),
            "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" => "entity.fish.swim".into(),
            _ if c.m().is_hostile() || name == "hoglin" => "entity.hostile.swim".into(),
            _ => "entity.generic.swim".into(),
        };
        let p = 1.0 + (c.rng().f32() - c.rng().f32()) * 0.4;
        c.sound(&s, speed, p);
        return;
    }
    // Fish, bees and the like have an empty playStepSound.
    let silent_feet = matches!(name, "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" | "bee" | "happy_ghast" | "allay" | "ghast" | "phantom" | "vex");
    if silent_feet || blocks::is_air(st) {
        return;
    }
    let lava = c.ai().in_lava;
    match step(c.m(), st, lava) {
        Some((s, v, p)) => c.sound(&s, v, p),
        None => {
            let s = atomic_data::sound_type(st);
            c.sound(s.step, s.volume * 0.15, s.pitch);
        }
    }
}

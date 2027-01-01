//! `finalizeSpawn`: what mobs are born with. Looks by biome, babies, sizes, equipment, attributes
//! and who rides whom.

use super::Rng;
use crate::mob_ai::{variants, MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::{attr, get_mut, Modifier, Op};
use crate::vanilla::nbt::Tag;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::loot;
use atomic_world::worldgen::biome::biome_name;
use atomic_world::worldgen::data::tag_entries;
use atomic_world::worldgen::random::LegacyRandom;
use atomic_world::Dimension;
use std::sync::OnceLock;
use uuid::Uuid;

/// `EntitySpawnReason`, as far as it matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reason {
    #[default]
    Natural,
    ChunkGeneration,
    Spawner,
    Structure,
    /// Commands, spawn eggs and dispensers.
    Command,
    Jockey,
    Patrol,
    Event,
}

/// The place and the way a mob comes into the world.
#[derive(Debug, Clone, Copy, Default)]
pub struct Birth {
    pub biome: u8,
    /// `DifficultyInstance.getSpecialMultiplier`
    pub special: f32,
    pub hard: bool,
    /// `DifficultyInstance.getEffectiveDifficulty`
    pub effective: f32,
    pub moon: f32,
    pub reason: Reason,
}

/// `SpawnGroupData`: what the mobs of a group have in common.
#[derive(Debug, Clone, Copy, Default)]
pub struct Group {
    /// How many there are, and the chance of babies among those after the first.
    size: i32,
    babies: Option<f32>,
    variant: Option<i32>,
    second: i32,
    zombie: Option<(bool, bool)>,
    effect: Option<Option<u8>>,
}

/// Somebody who comes along, riding or being ridden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Jockey {
    /// A baby zombie looks for a chicken nearby, or brings one.
    OnChicken { found: bool },
    /// A skeleton on a spider.
    Skeleton,
    /// What sits on a strider.
    Piglin { baby: bool },
    Strider,
}

/// `Level.getMoonBrightness`
pub fn moon_brightness(day_time: i64) -> f32 {
    [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75][(day_time.div_euclid(24000)).rem_euclid(8) as usize]
}

/// `DifficultyInstance.calculateDifficulty`
pub fn effective_difficulty(id: u8, day_time: i64, inhabited: i64, moon: f32) -> f32 {
    if id == 0 {
        return 0.0;
    }
    let time = ((day_time as f32 - 72000.0) / 1_440_000.0).clamp(0.0, 1.0) * 0.25;
    let mut f = (inhabited as f32 / 3_600_000.0).clamp(0.0, 1.0) * if id == 3 { 1.0 } else { 0.75 };
    f += (moon * 0.25).clamp(0.0, time);
    if id == 1 {
        f *= 0.5;
    }
    id as f32 * (0.75 + time + f)
}

/// `getSpecialMultiplier`
pub fn special(effective: f32) -> f32 {
    ((effective - 2.0) / 2.0).clamp(0.0, 1.0)
}

/// Whether a biome is in one of the tags that decide about looks.
pub(super) fn biome_in(biome: u8, tag: &'static str) -> bool {
    static T: OnceLock<Vec<(&'static str, Vec<&'static str>)>> = OnceLock::new();
    let all = T.get_or_init(|| {
        [
            "spawns_cold_variant_farm_animals",
            "spawns_warm_variant_farm_animals",
            "spawns_cold_variant_frogs",
            "spawns_warm_variant_frogs",
            "spawns_gold_rabbits",
            "spawns_white_rabbits",
            "spawns_snow_foxes",
            "is_jungle",
            "is_savanna",
            "is_badlands",
            "without_patrol_spawns",
            "without_zombie_sieges",
            "without_wandering_trader_spawns",
        ]
        .map(|t| (t, tag_entries("worldgen/biome", t)))
        .to_vec()
    });
    let name = biome_name(biome);
    all.iter().find(|t| t.0 == tag).is_some_and(|t| t.1.contains(&name))
}

/// `COMMON_VARIANTS` of tropical fish: shape, body and pattern colour.
const FISH: [(i32, i32, i32); 22] = [
    (257, 1, 7),
    (1, 7, 7),
    (1, 7, 11),
    (1281, 0, 7),
    (256, 11, 7),
    (0, 1, 0),
    (1280, 6, 3),
    (769, 10, 4),
    (1281, 0, 14),
    (1280, 0, 4),
    (513, 0, 7),
    (1281, 0, 1),
    (768, 9, 6),
    (1024, 5, 3),
    (1025, 14, 0),
    (512, 7, 14),
    (769, 14, 0),
    (1, 0, 4),
    (0, 14, 0),
    (256, 7, 0),
    (768, 9, 4),
    (1, 4, 4),
];

const GENES: [&str; 7] = ["normal", "lazy", "worried", "playful", "brown", "weak", "aggressive"];
const PROFESSIONS: u8 = 15;

fn stack(item: &str) -> ItemStack {
    ItemStack::new(atomic_data::item_id_by_name(item).unwrap_or(0) as i32, 1)
}

/// Month and day, for pumpkins.
fn halloween() -> bool {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as i64;
    // Days since 0000-03-01
    let z = days + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    (mp, doy - (153 * mp + 2) / 5 + 1) == (7, 31)
}

/// `Panda.Gene.getRandom`
pub fn any_gene(r: &mut Rng) -> &'static str {
    GENES[match r.int(16) {
        0 => 1,
        1 => 2,
        2 => 3,
        4 => 6,
        n if n < 9 => 5,
        n if n < 11 => 4,
        _ => 0,
    }]
}

/// `Rabbit.getRandomRabbitVariant`
pub fn rabbit_of(b: u8, r: &mut Rng) -> i32 {
    let i = r.int(100);
    index(
        "rabbit",
        if biome_in(b, "spawns_white_rabbits") {
            if i < 80 { "white" } else { "white_splotched" }
        } else if biome_in(b, "spawns_gold_rabbits") {
            "gold"
        } else if i < 50 {
            "brown"
        } else if i < 90 {
            "salt"
        } else {
            "black"
        },
    )
}

fn note(m: &mut WorldMob, k: &str, v: Tag) {
    m.keep_mut().nbt.get_or_insert_with(Default::default).put(k, v);
}

fn wear(m: &mut WorldMob, slot: usize, s: ItemStack) {
    m.equipment.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 8]))[slot] = s;
}

fn worn(m: &WorldMob, slot: usize) -> ItemStack {
    m.equipment.as_ref().map_or(ItemStack::EMPTY, |e| e[slot])
}

pub(super) fn chance(m: &mut WorldMob, slot: usize, v: f32) {
    m.always_drop(slot);
    if v != 2.0 {
        let n = m.keep_mut().nbt.get_or_insert_with(Default::default);
        if let Some(Tag::Compound(c)) = n.get_mut("drop_chances") {
            c.put(crate::vanilla::equipment::SLOT_NAMES[slot], Tag::Float(v));
        }
    }
}

fn bonus(m: &mut WorldMob, a: u8, id: &str, amount: f64, op: Op) {
    let l = get_mut(&mut m.ext_mut().attributes, a);
    let id = format!("minecraft:{id}");
    l.modifiers.retain(|x| x.id != id);
    l.modifiers.push(Modifier { id, amount, op });
}

/// `Mob.populateDefaultEquipmentSlots`
fn armor(m: &mut WorldMob, b: &Birth, r: &mut Rng) {
    if r.f32() >= 0.15 * b.special {
        return;
    }
    let mut tier = r.int(2);
    for _ in 0..3 {
        tier += (r.f32() < 0.095) as i32;
    }
    let stop = if b.hard { 0.1 } else { 0.25 };
    let made_of = ["leather", "golden", "chainmail", "iron", "diamond"][tier.min(4) as usize];
    for (k, (slot, part)) in [(5, "helmet"), (4, "chestplate"), (3, "leggings"), (2, "boots")].into_iter().enumerate() {
        if k > 0 && r.f32() < stop {
            break;
        }
        if worn(m, slot).is_empty() {
            wear(m, slot, stack(&format!("{made_of}_{part}")));
        }
    }
}

/// `populateDefaultEquipmentEnchantments`
fn enchant(m: &mut WorldMob, b: &Birth, r: &mut Rng) {
    static L: OnceLock<Vec<u8>> = OnceLock::new();
    let from = L.get_or_init(|| loot::enchantment_tag("on_mob_spawn_equipment"));
    for (slot, p) in [(0, 0.25), (2, 0.5), (3, 0.5), (4, 0.5), (5, 0.5)] {
        let mut s = worn(m, slot);
        if s.is_empty() || r.f32() >= p * b.special {
            continue;
        }
        let cost = 5 + r.int(1 + (b.special * 17.0) as i32);
        for (id, level) in loot::select_enchantments(&mut LegacyRandom::new(r.next() as i64), &s, cost, from) {
            s.set_enchant(id, level);
        }
        wear(m, slot, s);
    }
}

/// `VanillaEnchantmentProviders.MOB_SPAWN_EQUIPMENT` on what it wears, instead of what that had
fn enchant_anew(m: &mut WorldMob, slot: usize, b: &Birth, r: &mut Rng) {
    let had = worn(m, slot);
    let mut s = ItemStack::new(had.item_id, had.count);
    s.damage = had.damage;
    let cost = 5 + r.int(1 + (b.special * 17.0) as i32);
    for (id, level) in loot::select_enchantments(&mut LegacyRandom::new(r.next() as i64), &s, cost, loot::enchantment_tag("on_mob_spawn_equipment").as_slice()) {
        s.set_enchant(id, level);
    }
    wear(m, slot, s);
}

fn pumpkin(m: &mut WorldMob, r: &mut Rng) {
    if worn(m, 5).is_empty() && halloween() && r.f32() < 0.25 {
        wear(m, 5, stack(if r.f32() < 0.1 { "jack_o_lantern" } else { "carved_pumpkin" }));
        chance(m, 5, 0.0);
    }
}

fn is_zombie(n: &str) -> bool {
    matches!(n, "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin")
}

/// Animals and others that grow up (`AgeableMob`).
fn grows(n: &str) -> bool {
    matches!(
        n,
        "cow" | "mooshroom"
            | "pig"
            | "sheep"
            | "chicken"
            | "horse"
            | "donkey"
            | "mule"
            | "skeleton_horse"
            | "zombie_horse"
            | "llama"
            | "trader_llama"
            | "camel"
            | "wolf"
            | "cat"
            | "ocelot"
            | "fox"
            | "rabbit"
            | "panda"
            | "polar_bear"
            | "parrot"
            | "turtle"
            | "bee"
            | "goat"
            | "axolotl"
            | "frog"
            | "armadillo"
            | "sniffer"
            | "hoglin"
            | "strider"
            | "dolphin"
            | "squid"
            | "glow_squid"
            | "happy_ghast"
            | "villager"
            | "wandering_trader"
    )
}

fn make_baby(m: &mut WorldMob) {
    m.age = -24000;
    m.is_baby = true;
}

fn index(kind: &str, name: &str) -> i32 {
    variants(kind).iter().position(|v| *v == name).unwrap_or(0) as i32
}

/// `VariantUtils.selectVariantToSpawn`
fn look(n: &str, b: &Birth, r: &mut Rng) -> i32 {
    let pick = match n {
        "cat" => {
            let l = variants("cat");
            // All black ones come with a full moon.
            let l = if b.moon >= 0.9 { l } else { &l[1..] };
            l[r.int(l.len() as i32) as usize]
        }
        "wolf" => match biome_name(b.biome) {
            "snowy_taiga" => "ashen",
            "old_growth_pine_taiga" => "black",
            "old_growth_spruce_taiga" => "chestnut",
            "grove" => "snowy",
            "forest" => "woods",
            _ if biome_in(b.biome, "is_jungle") => "rusty",
            _ if biome_in(b.biome, "is_savanna") => "spotted",
            _ if biome_in(b.biome, "is_badlands") => "striped",
            _ => "pale",
        },
        "frog" if biome_in(b.biome, "spawns_cold_variant_frogs") => "cold",
        "frog" if biome_in(b.biome, "spawns_warm_variant_frogs") => "warm",
        "frog" => "temperate",
        _ if biome_in(b.biome, "spawns_cold_variant_farm_animals") => "cold",
        _ if biome_in(b.biome, "spawns_warm_variant_farm_animals") => "warm",
        _ => "temperate",
    };
    index(n, pick)
}

/// `SheepColorSpawnRules.getSheepColor`
pub fn sheep_color(biome: u8, r: &mut Rng) -> u8 {
    const WHITE: u8 = 0;
    const GRAY: u8 = 7;
    const LIGHT_GRAY: u8 = 8;
    const BROWN: u8 = 12;
    const BLACK: u8 = 15;
    let (rare, less, most) = if biome_in(biome, "spawns_warm_variant_farm_animals") {
        ([GRAY, LIGHT_GRAY, WHITE], BLACK, BROWN)
    } else if biome_in(biome, "spawns_cold_variant_farm_animals") {
        ([LIGHT_GRAY, GRAY, WHITE], BROWN, BLACK)
    } else {
        ([BLACK, GRAY, LIGHT_GRAY], BROWN, WHITE)
    };
    match r.int(100) {
        n @ 0..=14 => rare[n as usize / 5],
        15..=17 => less,
        _ if r.int(500) == 499 => 6,
        _ => most,
    }
}

/// `Zombie.handleAttributes`
pub(super) fn handle_attributes(m: &mut WorldMob, special: f32, r: &mut Rng) {
    let n = m.def().name;
    let base = if n == "zombified_piglin" { 0.0 } else { r.f64() * 0.1f32 as f64 };
    get_mut(&mut m.ext_mut().attributes, attr::SPAWN_REINFORCEMENTS).base = Some(base);
    bonus(m, attr::KNOCKBACK_RESISTANCE, "random_spawn_bonus", r.f64() * 0.05f32 as f64, Op::AddValue);
    let d = r.f64() * 1.5 * special as f64;
    if d > 1.0 {
        bonus(m, attr::FOLLOW_RANGE, "zombie_random_spawn_bonus", d, Op::AddMultipliedTotal);
    }
    if r.f32() < special * 0.05 {
        bonus(m, attr::SPAWN_REINFORCEMENTS, "leader_zombie_bonus", r.f64() * 0.25 + 0.5, Op::AddValue);
        bonus(m, attr::MAX_HEALTH, "leader_zombie_bonus", r.f64() * 3.0 + 1.0, Op::AddMultipliedTotal);
        if n != "drowned" {
            note(m, "CanBreakDoors", Tag::Byte(1));
        }
    }
}

/// `finalizeSpawn`; whoever comes along is for the caller to bring.
pub fn be_born(m: &mut WorldMob, b: &Birth, g: &mut Group, r: &mut Rng) -> Option<Jockey> {
    let n = m.def().name;
    let mut jockey = None;
    if matches!(n, "cave_spider" | "armor_stand" | "ender_dragon") {
        return None;
    }
    let born_baby = |m: &mut WorldMob, r: &mut Rng, p: f32| {
        if r.f32() < p {
            m.is_baby = true;
        }
    };
    match n {
        "cow" | "pig" | "chicken" | "cat" => m.variant = look(n, b, r),
        "frog" => {
            m.variant = look(n, b, r);
            super::beasts::born(m, r);
        }
        "wolf" => {
            m.variant = *g.variant.get_or_insert_with(|| look(n, b, r));
            g.babies.get_or_insert(0.0);
            const VOICES: [&str; 7] = ["angry", "big", "classic", "cute", "grumpy", "puglin", "sad"];
            note(m, "sound_variant", Tag::String(format!("minecraft:{}", VOICES[r.int(7) as usize])));
        }
        "sheep" => m.color = sheep_color(b.biome, r),
        "fox" => {
            m.variant = *g.variant.get_or_insert(biome_in(b.biome, "spawns_snow_foxes") as i32);
            g.babies.get_or_insert(0.0);
            if g.size >= 2 {
                make_baby(m);
            }
            if r.f32() < 0.2 {
                let f = r.f32();
                let hare = r.int(2) == 0;
                wear(
                    m,
                    0,
                    stack(match f {
                        f if f < 0.05 => "emerald",
                        f if f < 0.2 => "egg",
                        f if f < 0.4 && hare => "rabbit_foot",
                        f if f < 0.4 => "rabbit_hide",
                        f if f < 0.6 => "wheat",
                        f if f < 0.8 => "leather",
                        _ => "feather",
                    }),
                );
            }
        }
        "rabbit" => {
            let v = rabbit_of(b.biome, r);
            m.variant = *g.variant.get_or_insert(v);
            g.babies.get_or_insert(1.0);
        }
        "axolotl" => {
            let mut common = || r.int(4);
            let pair = (*g.variant.get_or_insert_with(&mut common), g.second);
            if g.babies.is_none() {
                g.second = common();
                g.babies = Some(0.0);
            }
            let pair = (pair.0, g.second);
            m.variant = if r.int(2) == 0 { pair.0 } else { pair.1 };
            if g.size >= 2 {
                make_baby(m);
            }
        }
        "salmon" => {
            m.variant = match r.int(95) {
                0..=29 => 0,
                30..=79 => 1,
                _ => 2,
            }
        }
        "tropical_fish" => {
            m.variant = match g.variant {
                Some(v) => v,
                None if r.f32() < 0.9 => {
                    let (shape, body, pattern) = FISH[r.int(FISH.len() as i32) as usize];
                    let v = shape & 0xFFFF | body << 16 | pattern << 24;
                    g.variant = Some(v);
                    v
                }
                None => {
                    let shapes = crate::vanilla::components::FISH;
                    shapes[r.int(12) as usize].1 & 0xFFFF | r.int(16) << 16 | r.int(16) << 24
                }
            };
        }
        "parrot" => {
            m.variant = r.int(5);
            g.babies.get_or_insert(0.0);
        }
        "panda" => {
            let (main, hidden) = (any_gene(r), any_gene(r));
            note(m, "MainGene", Tag::String(main.into()));
            note(m, "HiddenGene", Tag::String(hidden.into()));
            if main == "weak" && hidden == "weak" {
                get_mut(&mut m.ext_mut().attributes, attr::MAX_HEALTH).base = Some(10.0);
            }
            if main == "lazy" {
                get_mut(&mut m.ext_mut().attributes, attr::MOVEMENT_SPEED).base = Some(0.07f32 as f64);
            }
            g.babies.get_or_insert(0.2);
        }
        "warden" => super::warden::born(m),
        "goat" => {
            super::beasts::born(m, r);
            if r.f64() < 0.02 {
                note(m, "IsScreamingGoat", Tag::Byte(1));
            }
            if m.is_baby {
                super::beasts::came_of_age(m);
            }
            if !m.is_baby && r.f32() < 0.1 {
                note(m, if r.int(2) == 0 { "HasLeftHorn" } else { "HasRightHorn" }, Tag::Byte(0));
            }
        }
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" => {
            let mut sum = || r.f64() + r.f64() + r.f64();
            let (jump, speed) = (0.4f32 as f64 + sum() * 0.2, (0.45f32 as f64 + sum() * 0.3) * 0.25);
            let health = 15 + r.int(8) + r.int(9);
            let at = &mut m.ext_mut().attributes;
            // Donkeys and mules take after nobody.
            if n == "horse" {
                get_mut(at, attr::MAX_HEALTH).base = Some(health as f64);
                get_mut(at, attr::MOVEMENT_SPEED).base = Some(speed);
            }
            if !matches!(n, "donkey" | "mule") {
                get_mut(at, attr::JUMP_STRENGTH).base = Some(jump);
            }
            if n == "horse" {
                m.variant = *g.variant.get_or_insert_with(|| r.int(7)) | r.int(5) << 8;
                g.babies.get_or_insert(0.05);
            }
            g.babies.get_or_insert(0.2);
        }
        "llama" | "trader_llama" => {
            let most = if r.f32() < 0.04 { 5 } else { 3 };
            m.keep_mut().strength = r.int(most) as u8;
            m.variant = *g.variant.get_or_insert_with(|| r.int(4));
            g.babies.get_or_insert(if n == "llama" { 0.05 } else { 0.0 });
        }
        "ocelot" | "polar_bear" => {
            g.babies.get_or_insert(1.0);
        }
        "dolphin" => {
            g.babies.get_or_insert(0.1);
        }
        "squid" | "glow_squid" => {
            g.babies.get_or_insert(0.05);
        }
        "turtle" => {
            let at = vec![m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32];
            note(m, "home_pos", Tag::IntArray(at));
        }
        "hoglin" | "zoglin" => {
            if r.f32() < 0.2 {
                if n == "hoglin" {
                    make_baby(m);
                    get_mut(&mut m.ext_mut().attributes, attr::ATTACK_DAMAGE).base = Some(0.5);
                } else {
                    m.is_baby = true;
                    get_mut(&mut m.ext_mut().attributes, attr::ATTACK_DAMAGE).base = Some(0.5);
                }
            }
        }
        "strider" if !m.is_baby => {
            if r.int(30) == 0 {
                jockey = Some(Jockey::Piglin { baby: r.f32() < 0.05 });
                wear(m, 7, stack("saddle"));
                chance(m, 7, 2.0);
                g.babies = Some(0.0);
            } else if r.int(10) == 0 {
                jockey = Some(Jockey::Strider);
                g.babies = Some(0.0);
            } else {
                g.babies = Some(0.5);
                g.size = 0;
            }
        }
        "slime" | "magma_cube" => {
            let mut i = r.int(3);
            if i < 2 && r.f32() < 0.5 * b.special {
                i += 1;
            }
            m.set_slime_size(1 << i);
        }
        "phantom" => {
            let at = vec![m.x.floor() as i32, m.y.floor() as i32 + 5, m.z.floor() as i32];
            note(m, "anchor_pos", Tag::IntArray(at));
        }
        "villager" | "wandering_trader" => {
            g.babies.get_or_insert(0.0);
        }
        "piglin" => {
            super::piglins::born(m, r);
            if b.reason != Reason::Structure {
                born_baby(m, r, 0.2);
                if !m.is_baby {
                    wear(m, 0, stack(if r.f32() < 0.5 { "crossbow" } else { "golden_sword" }));
                }
            }
            if !m.is_baby {
                for (slot, part) in [(5, "helmet"), (4, "chestplate"), (3, "leggings"), (2, "boots")] {
                    if r.f32() < 0.1 {
                        wear(m, slot, stack(&format!("golden_{part}")));
                    }
                }
            }
            enchant(m, b, r);
        }
        "piglin_brute" => {
            super::piglins::born(m, r);
            wear(m, 0, stack("golden_axe"));
        }
        "illusioner" => wear(m, 0, stack("bow")),
        "vex" => {
            wear(m, 0, stack("iron_sword"));
            chance(m, 0, 0.0);
            enchant(m, b, r);
        }
        "pillager" => {
            wear(m, 0, stack("crossbow"));
            enchant(m, b, r);
            // enchantSpawnedWeapon of its own
            if r.int(300) == 0 && worn(m, 0).enchant_level_by_name("piercing") == 0 {
                let mut s = worn(m, 0);
                s.set_enchant(loot::enchant_id("piercing"), 1);
                wear(m, 0, s);
            }
        }
        _ => {}
    }
    if matches!(n, "pillager" | "vindicator" | "evoker" | "illusioner" | "ravager" | "witch") {
        note(m, "CanJoinRaid", Tag::Byte((n != "witch" || b.reason != Reason::Natural) as i8));
        let chosen = !matches!(b.reason, Reason::Patrol | Reason::Event | Reason::Structure) && r.f32() < 0.06;
        if chosen && matches!(n, "pillager" | "vindicator" | "illusioner" | "evoker") {
            note(m, "PatrolLeader", Tag::Byte(1));
            wear(m, 5, crate::vanilla::cmd_items::ominous_banner());
            chance(m, 5, 2.0);
        }
        if b.reason == Reason::Patrol {
            note(m, "Patrolling", Tag::Byte(1));
        }
    }
    // AgeableMob
    if grows(n) {
        let p = *g.babies.get_or_insert(0.05);
        if p > 0.0 && g.size > 0 && r.f32() <= p {
            make_baby(m);
        }
        g.size += 1;
    }
    // Mob
    bonus(m, attr::FOLLOW_RANGE, "random_spawn_bonus", 0.114_85 * (r.f64() - r.f64()), Op::AddMultipliedBase);
    if r.f32() < 0.05 {
        note(m, "LeftHanded", Tag::Byte(1));
    }
    match n {
        "vindicator" => {
            wear(m, 0, stack("iron_axe"));
            enchant(m, b, r);
        }
        "spider" => {
            if r.int(100) == 0 {
                jockey = Some(Jockey::Skeleton);
            }
            let effect = *g.effect.get_or_insert_with(|| {
                use crate::combat::effect_id as E;
                (b.hard && r.f32() < 0.1 * b.special).then(|| match r.int(5) {
                    0 | 1 => E::SPEED,
                    2 => E::STRENGTH,
                    3 => E::REGENERATION,
                    _ => E::INVISIBILITY,
                })
            });
            if let Some(e) = effect {
                m.ext_mut().effects.add(e, 0, -1);
            }
        }
        "skeleton" | "stray" | "bogged" | "wither_skeleton" => {
            if n == "wither_skeleton" {
                wear(m, 0, stack("stone_sword"));
            } else {
                armor(m, b, r);
                wear(m, 0, stack("bow"));
                enchant(m, b, r);
            }
            if r.f32() < 0.55 * b.special {
                m.let_pick_up();
            }
            pumpkin(m, r);
            if n == "wither_skeleton" {
                get_mut(&mut m.ext_mut().attributes, attr::ATTACK_DAMAGE).base = Some(4.0);
            }
        }
        _ if is_zombie(n) => {
            if n == "zombie_villager" {
                if let Some(v) = crate::vanilla::villager::villager_mut(m) {
                    v.kind = super::villagers::kind_of_biome(b.biome);
                    v.profession = r.int(PROFESSIONS as i32) as u8;
                }
            }
            if r.f32() < 0.55 * b.special {
                m.let_pick_up();
            }
            let (baby, jockeys) = *g.zombie.get_or_insert_with(|| (r.f32() < 0.05, true));
            if baby {
                m.is_baby = true;
                m.baby_speed();
                if jockeys {
                    if r.f32() < 0.05 {
                        jockey = Some(Jockey::OnChicken { found: true });
                    } else if r.f32() < 0.05 {
                        jockey = Some(Jockey::OnChicken { found: false });
                    }
                }
            }
            let breaks = r.f32() < b.special * 0.1;
            match n {
                "zombified_piglin" => wear(m, 0, stack("golden_sword")),
                "drowned" => {
                    if r.f32() as f64 > 0.9 {
                        wear(m, 0, stack(if r.int(16) < 10 { "trident" } else { "fishing_rod" }));
                    }
                }
                _ => {
                    armor(m, b, r);
                    if r.f32() < if b.hard { 0.05 } else { 0.01 } {
                        wear(m, 0, stack(if r.int(3) == 0 { "iron_sword" } else { "iron_shovel" }));
                    }
                }
            }
            enchant(m, b, r);
            pumpkin(m, r);
            handle_attributes(m, b.special, r);
            if breaks && n != "drowned" {
                note(m, "CanBreakDoors", Tag::Byte(1));
            }
            if n == "drowned" && worn(m, 1).is_empty() && r.f32() < 0.03 {
                wear(m, 1, stack("nautilus_shell"));
                chance(m, 1, 2.0);
            }
        }
        _ => {}
    }
    m.baby_speed();
    m.health = m.health.min(m.max_health());
    jockey
}

impl TenantInner {
    /// `Level.getCurrentDifficultyAt` and the rest of what a birth depends on.
    pub(crate) fn birth_at(&self, dim: Dimension, at: [f64; 3], reason: Reason) -> Birth {
        let p = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        let id = self.difficulty(dim);
        let moon = moon_brightness(self.meta.time_of_day);
        let inhabited = self.inhabited.get(&(dim, atomic_world::ChunkPos::from_block(p.x, p.z))).copied().unwrap_or(0) as i64;
        let effective = effective_difficulty(id, self.meta.time_of_day, inhabited, moon);
        Birth {
            biome: self.world_for(dim).map_or(0, |w| w.biome(p)),
            special: special(effective),
            effective,
            hard: id == 3,
            moon,
            reason,
        }
    }
}

impl TenantRuntime {
    /// `SkeletonTrapGoal.tick`: lightning, and four horsemen.
    pub(crate) fn spring_trap(&self, g: &mut TenantInner, i: usize) {
        let m = &mut g.mobs[i];
        note(m, "SkeletonTrap", Tag::Byte(0));
        m.extra = MobExtra::Tamed { owner_eid: -1 };
        (m.age, m.is_baby) = (0, false);
        let (id, dim, at) = (m.entity_id, m.dimension, [m.x, m.y, m.z]);
        self.strike(g, dim, at, true, None);
        let b = g.birth_at(dim, at, Reason::Jockey);
        let now = g.meta.world_age.max(0) as u64;
        let (Some(horse), Some(bones)) = (atomic_data::entity_id_by_name("skeleton_horse"), atomic_data::entity_id_by_name("skeleton")) else { return };
        for k in 0..4 {
            let mut r = Rng(now.wrapping_mul(0x9E37_79B9) ^ (id as u64) << 8 ^ k);
            r.next();
            let mount = if k == 0 {
                id
            } else {
                let mut h = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), horse, dim, at[0], at[1], at[2]);
                be_born(&mut h, &b, &mut Group::default(), &mut r);
                h.ext_mut().persistence_required = true;
                h.extra = MobExtra::Tamed { owner_eid: -1 };
                (h.age, h.is_baby, h.invulnerable_ticks) = (0, false, 60);
                let mut push = || 1.1485 * (r.f64() - r.f64());
                (h.vx, h.vz) = (push(), push());
                let new = h.entity_id;
                self.add_mob(g, h);
                new
            };
            let mut s = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), bones, dim, at[0], at[1], at[2]);
            be_born(&mut s, &b, &mut Group::default(), &mut r);
            s.ext_mut().persistence_required = true;
            s.invulnerable_ticks = 60;
            if worn(&s, 5).is_empty() {
                wear(&mut s, 5, stack("iron_helmet"));
            }
            enchant_anew(&mut s, 0, &b, &mut r);
            enchant_anew(&mut s, 5, &b, &mut r);
            let new = s.entity_id;
            self.add_mob(g, s);
            self.start_riding(g, new, mount, true);
        }
    }

    /// Brings those who come along with mob `id`, once it is in the world.
    pub(crate) fn bring(&self, g: &mut TenantInner, id: i32, j: Jockey, b: &Birth) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        let (dim, at, yaw) = (m.dimension, [m.x, m.y, m.z], m.yaw);
        if j == (Jockey::OnChicken { found: true }) {
            let near = |o: &&WorldMob| {
                let c = o.def().name == "chicken" && o.dimension == dim && o.rider.is_none();
                c && (o.x - at[0]).abs() < 5.5 && (o.y - at[1]).abs() < 4.0 && (o.z - at[2]).abs() < 5.5
            };
            let Some(c) = g.mobs.iter_mut().find(|o| near(&&**o)) else { return };
            note(c, "IsChickenJockey", Tag::Byte(1));
            let c = c.entity_id;
            self.start_riding(g, id, c, false);
            return;
        }
        let kind = match j {
            Jockey::OnChicken { .. } => "chicken",
            Jockey::Skeleton => "skeleton",
            Jockey::Piglin { .. } => "zombified_piglin",
            Jockey::Strider => "strider",
        };
        let Some(t) = atomic_data::entity_id_by_name(kind) else { return };
        let mut o = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), t, dim, at[0], at[1], at[2]);
        o.yaw = yaw;
        let mut r = Rng(o.uuid.as_u128() as u64);
        let mut group = Group::default();
        match j {
            Jockey::Piglin { baby } => group.zombie = Some((baby, false)),
            Jockey::Strider => make_baby(&mut o),
            _ => {}
        }
        be_born(&mut o, &Birth { reason: Reason::Jockey, ..*b }, &mut group, &mut r);
        match j {
            Jockey::OnChicken { .. } => note(&mut o, "IsChickenJockey", Tag::Byte(1)),
            Jockey::Piglin { .. } => wear(&mut o, 0, stack("warped_fungus_on_a_stick")),
            _ => {}
        }
        let new = o.entity_id;
        self.add_mob(g, o);
        if kind == "chicken" {
            self.start_riding(g, id, new, false);
        } else {
            self.start_riding(g, new, id, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_grows_with_time_and_company() {
        assert_eq!(effective_difficulty(2, 0, 0, 1.0), 1.5);
        assert_eq!(special(effective_difficulty(2, 0, 0, 1.0)), 0.0);
        assert_eq!(effective_difficulty(3, 0, 0, 1.0), 2.25);
        assert!((effective_difficulty(3, 72000 + 1_440_000, 3_600_000, 1.0) - 6.75).abs() < 1.0e-5);
        assert_eq!(moon_brightness(0), 1.0);
        assert_eq!(moon_brightness(4 * 24000), 0.0);
    }

    #[test]
    fn animals_look_like_the_place() {
        let mut r = Rng(1);
        let at = |n: &str| Birth { biome: atomic_world::worldgen::biome::biome_id(n), ..Birth::default() };
        assert_eq!(variants("cow")[look("cow", &at("snowy_plains"), &mut r) as usize], "cold");
        assert_eq!(variants("cow")[look("cow", &at("desert"), &mut r) as usize], "warm");
        assert_eq!(variants("cow")[look("cow", &at("plains"), &mut r) as usize], "temperate");
        assert_eq!(variants("wolf")[look("wolf", &at("forest"), &mut r) as usize], "woods");
        assert_eq!(variants("wolf")[look("wolf", &at("savanna"), &mut r) as usize], "spotted");
    }
}

//! What clients see of a mob: entity data, equipment, spawn packets and movement
//! (`ServerEntity`).

use super::special::Special;
use super::Cx;
use crate::combat::{effect_flag, effect_id, ActiveEffects};
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::TenantRuntime;
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, PacketWriter};
use crate::vanilla::entity_data::VANILLA_ENTITY_TYPES;
use crate::mob_ai::Keep;
use crate::vanilla::armor_stand;
use crate::vanilla::nbt::Tag;
use crate::vanilla::attributes::{self as at, AttrHolder};
use super::Sent;
use bytes::Bytes;

pub const BYTE: u8 = 0;
pub const INT: u8 = 1;
pub const FLOAT: u8 = 3;
const LONG: u8 = 2;
const OPT_COMPONENT: u8 = 6;
const ROTATIONS: u8 = 9;
const OPT_BLOCK_POS: u8 = 11;
const DIRECTION: u8 = 12;
const OPT_LIVING_REF: u8 = 13;
const VILLAGER_DATA: u8 = 19;
const POSE: u8 = 21;
const CAT_VARIANT: u8 = 22;
const COW_VARIANT: u8 = 23;
const WOLF_VARIANT: u8 = 24;
const WOLF_SOUND: u8 = 25;
const FROG_VARIANT: u8 = 26;
const PIG_VARIANT: u8 = 27;
const CHICKEN_VARIANT: u8 = 28;
const SNIFFER_STATE: u8 = 31;
const ARMADILLO_STATE: u8 = 32;
const PARTICLES: u8 = 18;
const BOOL: u8 = 8;
const OPT_STATE: u8 = 15;
const OPT_INT: u8 = 20;

/// `(index, serializer, value)`; the same type of mob always lists the same indices.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Meta {
    e: [(u8, u8, i32); 24],
    n: u8,
}

impl Meta {
    pub fn add(&mut self, index: u8, kind: u8, v: i32) {
        self.e[self.n as usize] = (index, kind, v);
        self.n += 1;
    }

    pub fn entries(&self) -> &[(u8, u8, i32)] {
        &self.e[..self.n as usize]
    }
}

/// `DATA_EFFECT_PARTICLES` and `DATA_EFFECT_AMBIENCE_ID`.
pub fn add_effects(o: &mut Meta, e: &ActiveEffects) {
    let mut h = 0i32;
    for x in e.list.iter().filter(|x| x.flags & effect_flag::VISIBLE != 0) {
        h = h.wrapping_mul(31).wrapping_add((x.effect_id as i32) << 1 | (x.flags & effect_flag::AMBIENT) as i32 | 0x100);
    }
    o.add(10, PARTICLES, h);
    o.add(11, BOOL, (!e.list.is_empty() && e.list.iter().all(|x| x.flags & (effect_flag::AMBIENT | effect_flag::VISIBLE) != effect_flag::VISIBLE)) as i32);
}

/// Has `DATA_BABY_ID` at index 16.
fn ageable(name: &str, m: &WorldMob) -> bool {
    use atomic_data::MobCategory::*;
    matches!(name, "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" | "zoglin")
        || matches!(name, "axolotl" | "squid" | "glow_squid" | "dolphin" | "villager" | "wandering_trader" | "hoglin")
        || matches!(m.def().category, Creature) && name != "tadpole"
}

pub fn meta(m: &WorldMob) -> Meta {
    let mut o = Meta::default();
    let name = m.def().name;
    let ext = m.ext.as_deref();
    let keep = m.keep.as_deref();
    let nbt = keep.and_then(|k| k.nbt.as_deref());
    // Values only NBT knows, `d` when it does not say.
    let x = |k: &str, d: i32| nbt.and_then(|n| n.get(k)).and_then(Tag::as_f64).map_or(d, |v| v as i32);
    let word = |k: &str, l: &[&str], d: i32| {
        let s = nbt.and_then(|n| n.get(k)).and_then(Tag::as_str).unwrap_or("").trim_start_matches("minecraft:");
        l.iter().position(|x| *x == s).map_or(d, |i| i as i32)
    };
    let has = |e: u8| ext.is_some_and(|x| x.effects.has(e));
    let glowing = ext.is_some_and(|e| e.glowing) || has(effect_id::GLOWING);
    let stand = armor_stand::stand(m);
    let hidden = has(effect_id::INVISIBILITY) && stand.is_none() || stand.is_some_and(|s| s.invisible);
    let shared = (m.fire_ticks > 0) as i32 | (hidden as i32) << 5 | (glowing as i32) << 6;
    let ai = m.ai.as_deref();
    let special = ai.map_or(&Special::None, |a| &a.special);
    let beast = super::beasts::state(m).copied().unwrap_or_default();
    o.add(0, BYTE, shared);
    let full = super::kinds::max_air(name) as i32;
    let air = ai.map_or(full, |a| a.air as i32);
    o.add(1, INT, air);
    let hash = |n: &String| n.bytes().fold(7i32, |h, b| h.wrapping_mul(31).wrapping_add(b as i32)) | 1;
    o.add(2, OPT_COMPONENT, ext.and_then(|e| e.custom_name.as_ref()).map_or(0, hash));
    o.add(3, BOOL, ext.is_some_and(|e| e.custom_name_visible) as i32);
    o.add(4, BOOL, ext.is_some_and(|e| e.silent) as i32);
    o.add(5, BOOL, ext.is_some_and(|e| e.no_gravity) as i32);
    // Camels sit since a negative time.
    let asleep = m.sleeping();
    o.add(6, POSE, if asleep.is_some() { 2 } else if name == "camel" && x("LastPoseTick", 0) < 0 { 10 } else { ai.map_or(0, |a| a.pose as i32) });
    o.add(7, INT, ai.map_or(0, |a| a.frozen_ticks));
    o.add(8, BYTE, ai.is_some_and(|a| a.using > 0) as i32);
    o.add(9, FLOAT, m.health.max(0.0).to_bits() as i32);
    match ext.filter(|_| stand.is_none()) {
        Some(x) => add_effects(&mut o, &x.effects),
        None => add_effects(&mut o, &ActiveEffects::default()),
    }
    if stand.is_none() {
        let s = ai.map(|a| a.darts).unwrap_or_default();
        o.add(12, INT, s.arrows as i32);
        o.add(13, INT, s.stings as i32);
    }
    if keep.is_some_and(|k| k.brain.is_some()) {
        o.add(14, OPT_BLOCK_POS, asleep.map_or(0, |p| p.x.wrapping_mul(31).wrapping_add(p.y).wrapping_mul(31).wrapping_add(p.z) | 1));
    }
    if let Some(s) = stand {
        o.add(15, BYTE, s.flags as i32);
        for i in 0..6 {
            let h = s.pose[i].iter().fold(1i32, |h, v| h.wrapping_mul(31).wrapping_add(v.to_bits() as i32));
            o.add(16 + i as u8, ROTATIONS, if s.pose_changed(i) { h | 1 } else { 0 });
        }
        return o;
    }
    o.add(15, BYTE, m.no_ai() as i32 | x("LeftHanded", 0) << 1 | (ai.is_some_and(|a| a.aggressive) as i32) << 2);
    if ageable(name, m) {
        o.add(16, BOOL, m.is_baby as i32);
    }
    let tame = m.tame();
    if name == "creaking" {
        let s = super::creaking::state(m).copied().unwrap_or_default();
        o.add(16, BOOL, !s.frozen as i32);
        o.add(17, BOOL, s.active as i32);
        o.add(18, BOOL, s.tearing as i32);
        o.add(19, OPT_BLOCK_POS, s.home.map_or(0, |p| p.x.wrapping_mul(31).wrapping_add(p.y).wrapping_mul(31).wrapping_add(p.z) | 1));
    }
    match name {
        "wolf" | "cat" | "parrot" => {
            let sits = ai.map_or(m.sitting, |a| a.sits);
            o.add(17, BYTE, sits as i32 | (tame as i32) << 2);
            o.add(18, OPT_LIVING_REF, m.owner_uuid.map_or(0, |u| u.as_u128() as i32 | 1));
        }
        "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" => {
            let mouth = keep.is_some_and(|k| k.mouth > 0) as i32;
            o.add(17, BYTE, (tame as i32) << 1 | x("Bred", 0) << 3 | x("EatingHaystack", 0) << 4 | (keep.is_some_and(|k| k.rears > 0) as i32) << 5 | mouth << 6);
        }
        _ => {}
    }
    let kept = |f: fn(&Keep) -> bool| keep.is_some_and(f) as i32;
    if super::raids::is_raider(name) {
        o.add(16, BOOL, ai.is_some_and(|a| a.celebrating) as i32);
    }
    match (name, &m.extra) {
        ("sheep", MobExtra::Sheep { sheared }) => o.add(17, BYTE, m.color as i32 & 15 | (*sheared as i32) << 4),
        ("wolf", _) => {
            o.add(20, INT, m.color as i32);
            o.add(21, INT, m.anger_ticks as i32);
            o.add(22, WOLF_VARIANT, m.variant);
            o.add(23, WOLF_SOUND, word("sound_variant", &["angry", "big", "classic", "cute", "grumpy", "puglin", "sad"], 2));
        }
        ("cat", _) => {
            o.add(19, CAT_VARIANT, m.variant);
            o.add(22, INT, m.color as i32);
        }
        ("parrot", _) => o.add(19, INT, m.variant),
        ("horse", _) => o.add(18, INT, m.variant),
        ("donkey" | "mule", _) => o.add(18, BOOL, kept(|k| k.chest)),
        ("llama" | "trader_llama", _) => {
            o.add(18, BOOL, kept(|k| k.chest));
            o.add(19, INT, m.strength() as i32);
            o.add(20, INT, m.variant);
        }
        ("warden", _) => o.add(16, INT, super::warden::state(m).map_or(0, |s| s.shown)),
        ("camel", _) => {
            o.add(18, BOOL, x("Dashing", 0));
            o.add(19, LONG, x("LastPoseTick", 0));
        }
        ("cow", _) => o.add(17, COW_VARIANT, m.variant),
        ("chicken", _) => o.add(17, CHICKEN_VARIANT, m.variant),
        ("frog", _) => {
            o.add(17, FROG_VARIANT, m.variant);
            o.add(18, OPT_INT, beast.tongue);
        }
        ("sniffer", _) => {
            o.add(17, SNIFFER_STATE, beast.state as i32);
            o.add(18, INT, beast.drop_at);
        }
        ("pig", _) => o.add(18, PIG_VARIANT, m.variant),
        ("mooshroom" | "rabbit" | "tropical_fish" | "salmon", _) => o.add(17, INT, m.variant),
        ("axolotl", _) => {
            o.add(17, INT, m.variant);
            o.add(18, BOOL, beast.dead as i32);
            o.add(19, BOOL, x("FromBucket", 0));
        }
        ("fox", _) => {
            o.add(17, INT, m.variant);
            o.add(18, BYTE, m.sitting as i32 | x("Crouching", 0) << 2 | x("Sleeping", 0) << 5);
            for i in 0..2 {
                o.add(19 + i, OPT_LIVING_REF, trusted(m, i as usize).map_or(0, |u| u as i32 | 1));
            }
        }
        ("pufferfish", _) => o.add(17, INT, x("PuffState", 0)),
        ("ocelot", _) => o.add(17, BOOL, kept(|k| k.trusting)),
        ("dolphin", _) => {
            o.add(17, BOOL, kept(|k| k.got_fish));
            o.add(18, INT, x("Moistness", 2400));
        }
        ("glow_squid", _) => o.add(17, INT, x("DarkTicksRemaining", 0)),
        ("goat", _) => {
            o.add(17, BOOL, x("IsScreamingGoat", 0));
            o.add(18, BOOL, x("HasLeftHorn", 1));
            o.add(19, BOOL, x("HasRightHorn", 1));
        }
        ("panda", _) => {
            const GENES: [&str; 7] = ["normal", "lazy", "worried", "playful", "brown", "weak", "aggressive"];
            o.add(20, BYTE, word("MainGene", &GENES, 0));
            o.add(21, BYTE, word("HiddenGene", &GENES, 0));
        }
        ("armadillo", _) => o.add(17, ARMADILLO_STATE, if ai.is_some() { beast.state as i32 } else { word("state", &super::beasts::STATES, 0) }),
        ("allay", _) => {
            o.add(16, BOOL, beast.dancing as i32);
            o.add(17, BOOL, (x("DuplicationCooldown", 0) <= 0) as i32);
        }
        ("villager" | "wandering_trader", _) => {
            o.add(17, INT, crate::vanilla::villager::villager(m).map_or(0, |v| v.unhappy));
            if name == "villager" {
                o.add(18, VILLAGER_DATA, villager_hash(m));
            }
        }
        ("zombie_villager", _) => {
            o.add(18, BOOL, (x("DrownedConversionTime", -1) >= 0) as i32);
            o.add(19, BOOL, kept(|k| k.converting > 0));
            o.add(20, VILLAGER_DATA, villager_hash(m));
        }
        ("zombie" | "husk" | "drowned" | "zombified_piglin", _) => o.add(18, BOOL, (x("DrownedConversionTime", -1) >= 0) as i32),
        ("hoglin", _) => o.add(17, BOOL, x("IsImmuneToZombification", 0)),
        ("piglin", _) => {
            o.add(16, BOOL, x("IsImmuneToZombification", 0));
            o.add(17, BOOL, m.is_baby as i32);
            o.add(18, BOOL, ai.is_some_and(|a| a.using > 0) as i32);
            o.add(19, BOOL, super::piglins::dances(m) as i32);
        }
        ("piglin_brute", _) => o.add(16, BOOL, x("IsImmuneToZombification", 0)),
        ("skeleton", _) => o.add(16, BOOL, (x("StrayConversionTime", -1) >= 0) as i32),
        ("bogged", _) => o.add(16, BOOL, kept(|k| k.sheared)),
        ("snow_golem", _) => o.add(16, BYTE, if kept(|k| k.sheared) == 1 { 0 } else { 16 }),
        ("shulker", _) => {
            o.add(16, DIRECTION, x("AttachFace", 0));
            o.add(17, BYTE, x("Peek", 0));
            o.add(18, BYTE, m.color as i32);
        }
        ("phantom", _) => o.add(16, INT, x("size", 0)),
        ("wither", _) => o.add(19, INT, x("Invul", 0)),
        ("slime" | "magma_cube", MobExtra::Slime { size }) => o.add(16, INT, *size as i32),
        ("creeper", _) => {
            let (dir, ignited) = if let Special::Creeper { dir, ignited, .. } = special { (*dir, *ignited) } else { (-1, false) };
            o.add(16, INT, if ignited { 1 } else { dir });
            o.add(17, BOOL, m.charged as i32);
            o.add(18, BOOL, ignited as i32);
        }
        ("enderman", _) => {
            o.add(16, OPT_STATE, m.carried as i32);
            o.add(17, BOOL, ai.is_some_and(|a| a.target.is_some()) as i32);
            o.add(18, BOOL, matches!(special, Special::Enderman { stared: true, .. }) as i32);
        }
        ("spider" | "cave_spider", _) => o.add(16, BYTE, ai.is_some_and(|a| a.h_collision) as i32),
        ("bat", _) => o.add(16, BYTE, matches!(special, Special::Bat { resting: true, .. }) as i32),
        ("vex", _) => o.add(16, BYTE, matches!(special, Special::Vex { charging: true, .. }) as i32),
        ("ender_dragon", _) => o.add(16, INT, super::dragon::state(m).map_or(10, |d| d.phase as i32)),
        ("iron_golem", _) => o.add(16, BYTE, m.player_created as i32),
        ("bee", _) => {
            let v = match special {
                Special::Bee(b) => (b.rolling as i32) << 1 | ((b.stung > 0) as i32) << 2 | (b.nectar as i32) << 3,
                _ => x("HasStung", 0) << 2 | x("HasNectar", 0) << 3,
            };
            o.add(17, BYTE, v);
            o.add(18, INT, m.anger_ticks as i32);
        }
        ("turtle", _) => {
            let (eggs, laying) = if let Special::Turtle { eggs, laying, .. } = special { (*eggs, *laying > 0) } else { (false, false) };
            o.add(17, BOOL, eggs as i32 | x("has_egg", 0));
            o.add(18, BOOL, laying as i32);
        }
        ("pillager", _) => o.add(17, BOOL, ai.is_some_and(|a| a.using > 0) as i32),
        ("evoker" | "illusioner", _) => o.add(17, BYTE, if let Special::Illager { spell, .. } = special { *spell as i32 } else { 0 }),
        ("witch", _) => o.add(17, BOOL, matches!(special, Special::Witch { drinking, .. } if *drinking > 0) as i32),
        _ => {}
    }
    o
}

/// `Fox.getTrustedEntities`
fn trusted(m: &WorldMob, i: usize) -> Option<u128> {
    let Some(Tag::List(l)) = m.keep.as_ref()?.nbt.as_ref()?.get("Trusted") else { return None };
    match l.get(i) {
        Some(Tag::IntArray(a)) if a.len() == 4 => Some(a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128)),
        _ => None,
    }
}

pub const VILLAGER_TYPES: [&str; 7] = ["desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga"];
pub const PROFESSIONS: [&str; 15] = [
    "none", "armorer", "butcher", "cartographer", "cleric", "farmer", "fisherman", "fletcher", "leatherworker", "librarian", "mason", "nitwit", "shepherd",
    "toolsmith", "weaponsmith",
];

/// Type, profession and level of a villager.
pub fn villager_data(m: &WorldMob) -> (i32, i32, i32) {
    crate::vanilla::villager::villager(m).map_or((2, 0, 1), |v| (v.kind as i32, v.profession as i32, v.level as i32))
}

fn villager_hash(m: &WorldMob) -> i32 {
    let (t, p, l) = villager_data(m);
    t | p << 8 | l << 16
}

/// Value the client assumes without being told.
fn default_of(e: &(u8, u8, i32), name: &str) -> i32 {
    match (e.0, name) {
        (1, _) => super::kinds::max_air(name) as i32,
        (9, "slime" | "magma_cube") => -1,
        (9, _) => 1f32.to_bits() as i32,
        (16, "creeper") => -1,
        (16, "ender_dragon") => 10,
        (16, "slime" | "magma_cube") => 1,
        // Always told, one way or the other
        (16, "bat") => -1,
        (16, "snow_golem") | (18, "shulker") => 16,
        (17, "cow" | "chicken" | "frog" | "salmon") | (18, "pig") | (19, "cat") | (22, "wolf") => crate::mob_ai::default_variant(name),
        (23, "wolf") => 2,
        (18, "dolphin") => 2400,
        (18 | 19, "goat") | (17, "allay") | (16, "creaking") => 1,
        (20, "wolf") | (22, "cat") => 14,
        _ if e.1 == VILLAGER_DATA => 2 | 1 << 16,
        _ => 0,
    }
}

/// Everything different from what clients assume.
pub fn data_now(m: &WorldMob) -> Vec<(u8, u8, i32)> {
    let name = m.def().name;
    meta(m).entries().iter().filter(|e| e.2 != default_of(e, name)).copied().collect()
}

/// What clients do not know yet, before a mob goes.
pub fn unsent(m: &WorldMob) -> Vec<(u8, u8, i32)> {
    let Some(old) = m.ai.as_ref().map(|a| a.sent.data) else { return Vec::new() };
    meta(m).entries().iter().enumerate().filter(|(k, e)| old.entries().get(*k) != Some(e)).map(|(_, e)| *e).collect()
}

pub fn data_packet(id: i32, l: &[(u8, u8, i32)], m: &WorldMob, comp: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
        w.write_varint(id);
        l.iter().for_each(|e| write_mob_entry(w, e, m));
        w.write_u8(0xFF);
    })
}

/// An entry of a mob; what does not fit into its number is looked up.
fn write_mob_entry(w: &mut PacketWriter, e: &(u8, u8, i32), m: &WorldMob) {
    if !matches!(e.1, ROTATIONS | OPT_COMPONENT | OPT_LIVING_REF | LONG | VILLAGER_DATA | OPT_BLOCK_POS) {
        return write_entry(w, e, m.ext.as_deref().map(|x| &x.effects));
    }
    w.write_u8(e.0);
    w.write_varint(e.1 as i32);
    match e.1 {
        ROTATIONS => {
            let r = armor_stand::stand(m).map_or([0.0; 3], |s| s.pose[(e.0 - 16) as usize]);
            r.iter().for_each(|v| w.write_f32(*v));
        }
        OPT_COMPONENT => {
            w.write_bool(m.custom_name().is_some());
            if let Some(n) = m.custom_name() {
                crate::vanilla::cmd_more::shown_name(n).write_nbt(w);
            }
        }
        OPT_LIVING_REF => {
            let u = if m.def().name == "fox" { trusted(m, (e.0 - 19) as usize) } else { m.owner_uuid.map(|u| u.as_u128()) };
            w.write_bool(u.is_some());
            if let Some(u) = u {
                w.write_uuid(uuid::Uuid::from_u128(u));
            }
        }
        LONG => w.write_varlong(e.2 as i64),
        OPT_BLOCK_POS => {
            let p = if e.0 == 14 { m.sleeping() } else { super::creaking::state(m).and_then(|s| s.home) };
            w.write_bool(p.is_some());
            if let Some(p) = p {
                w.write_position(p);
            }
        }
        _ => {
            let (t, p, l) = villager_data(m);
            [t, p, l].iter().for_each(|v| w.write_varint(*v));
        }
    }
}

pub fn write_entry(w: &mut PacketWriter, e: &(u8, u8, i32), effects: Option<&ActiveEffects>) {
    w.write_u8(e.0);
    w.write_varint(e.1 as i32);
    match e.1 {
        BYTE => w.write_u8(e.2 as u8),
        BOOL => w.write_bool(e.2 != 0),
        FLOAT => w.write_f32(f32::from_bits(e.2 as u32)),
        PARTICLES => match effects {
            Some(x) => crate::vanilla::player_sync::write_effect_particles(w, x),
            None => w.write_varint(0),
        },
        _ => w.write_varint(e.2),
    }
}

/// `ClientboundSetEquipmentPacket`; slots as in [`WorldMob::equipment`].
pub fn encode_equipment(id: i32, items: &[(u8, ItemStack)], comp: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_EQUIPMENT, comp, |w| {
        w.write_varint(id);
        for (k, (slot, item)) in items.iter().enumerate() {
            w.write_u8(slot | ((k + 1 < items.len()) as u8) << 7);
            write_slot(w, *item);
        }
    })
}

pub fn angle(v: f32) -> i8 {
    (v * 256.0 / 360.0).floor() as i32 as i8
}

impl TenantRuntime {
    /// Everything a client needs to show a mob (`ServerEntity.sendPairingData`).
    pub(crate) fn mob_spawn_packets(&self, m: &WorldMob) -> Vec<Bytes> {
        let comp = self.compression();
        let pitch = m.ai.as_ref().map_or(0.0, |a| a.pitch);
        // Relative moves build on the position sent last.
        let [x, y, z] = m.ai.as_ref().map_or([m.x, m.y, m.z], |a| a.sent.pos);
        let born = if super::warden::pose(m) == super::warden::EMERGING {
            encode_spawn_entity_with_data(m.entity_id, m.uuid, m.entity_type(), (x, y, z), m.yaw, pitch, 1, (0.0, 0.0, 0.0), comp)
        } else {
            encode_spawn_entity(m.entity_id, m.uuid, m.entity_type(), x, y, z, m.yaw, pitch, comp)
        };
        let mut out = vec![born];
        let data = meta(m);
        let name = m.def().name;
        let entries = || data.entries().iter().filter(|e| e.2 != default_of(e, name));
        if entries().next().is_some() {
            out.push(build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
                w.write_varint(m.entity_id);
                entries().for_each(|e| write_mob_entry(w, e, m));
                w.write_u8(0xFF);
            }));
        }
        let h = AttrHolder::Mob(m.entity_type_id);
        out.push(at::encode_attributes(m.entity_id, h, &synced_attributes(m), comp));
        if let Some(e) = &m.equipment {
            let items: Vec<(u8, ItemStack)> = e.iter().enumerate().filter(|(_, i)| !i.is_empty()).map(|(k, i)| (k as u8, *i)).collect();
            if !items.is_empty() {
                out.push(encode_equipment(m.entity_id, &items, comp));
            }
        }
        out
    }
}

/// Attributes clients are told about: everything the mob has an instance of.
pub fn synced_attributes(m: &WorldMob) -> Vec<at::AttrOverride> {
    let mut l = crate::vanilla::equipment::mob_attributes(m);
    crate::vanilla::entity_state::mob_instances(m).iter().for_each(|o| {
        at::get_mut(&mut l, o.attr);
    });
    if m.def().name != "ender_dragon" {
        at::get_mut(&mut l, at::attr::MOVEMENT_SPEED);
    }
    l.retain(|o| at::syncable(o.attr));
    l
}

/// Key of everything [`synced_attributes`] depends on, and the bits of the attributes in it.
pub fn attribute_state(m: &WorldMob) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    if m.ext.is_none() && m.equipment.is_none() {
        return (0, 0);
    }
    let mut h = rustc_hash::FxHasher::default();
    if let Some(e) = &m.ext {
        e.effects.list.iter().for_each(|e| (e.effect_id, e.amplifier).hash(&mut h));
        for o in &e.attributes {
            (o.attr, o.base.map(f64::to_bits)).hash(&mut h);
            o.modifiers.iter().for_each(|m| (&m.id, m.amount.to_bits(), m.op as u8).hash(&mut h));
        }
    }
    if let Some(e) = &m.equipment {
        e.iter().for_each(|i| (i.item_id, i.enchant_bits).hash(&mut h));
    }
    let mask = synced_attributes(m).iter().fold(0, |b, o| b | 1u64 << o.attr);
    (h.finish(), mask)
}

/// Where an entity is right now, as `ServerEntity` sees it.
pub struct Now {
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head: f32,
    pub on_ground: bool,
}

impl Sent {
    /// Take over the current state without telling anyone (nobody watches).
    pub fn rest_at(&mut self, now: &Now) {
        self.pos = now.pos;
        self.vel = now.vel;
        self.rot = (angle(now.yaw), angle(now.pitch));
        self.head = angle(now.head);
        self.on_ground = now.on_ground;
        self.since_teleport = 0;
    }
}

/// The movement part of `ServerEntity.sendChanges`: position, rotation and head.
pub fn move_packets(id: i32, s: &mut Sent, now: &Now, refresh: bool, riding: bool, comp: Option<usize>) -> Vec<Bytes> {
    let mut out = Vec::new();
    s.since_teleport += 1;
    let p = now.pos;
    let rot = (angle(now.yaw), angle(now.pitch));
    let turned = rot != s.rot;
    let d2 = (0..3).map(|i| (p[i] - s.pos[i]).powi(2)).sum::<f64>();
    let moved = !riding && (d2 >= 7.629_394_531_25e-6 || refresh);
    let enc = |v: f64| (v * 4096.0).round() as i64;
    let d = [0, 1, 2].map(|i| enc(p[i]) - enc(s.pos[i]));
    let far = d.iter().any(|d| !(-32768..=32767).contains(d));
    if !riding && (far || s.since_teleport > 400 || now.on_ground != s.on_ground) {
        s.on_ground = now.on_ground;
        s.since_teleport = 0;
        out.push(build_packet(play_cb::ENTITY_POSITION_SYNC, comp, |w| {
            w.write_varint(id);
            p.iter().chain(&now.vel).for_each(|v| w.write_f64(*v));
            w.write_f32(now.yaw);
            w.write_f32(now.pitch);
            w.write_bool(now.on_ground);
        }));
        (s.pos, s.rot) = (p, rot);
    } else if moved || turned {
        let kind = match (moved, turned) {
            (true, true) => play_cb::MOVE_ENTITY_POS_ROT,
            (true, false) => play_cb::MOVE_ENTITY_POS,
            _ => play_cb::MOVE_ENTITY_ROT,
        };
        out.push(build_packet(kind, comp, |w| {
            w.write_varint(id);
            if moved {
                d.iter().for_each(|d| w.write_i16(*d as i16));
            }
            if turned {
                w.write_i8(rot.0);
                w.write_i8(rot.1);
            }
            w.write_bool(now.on_ground);
        }));
        if moved {
            s.pos = p;
        }
        if turned {
            s.rot = rot;
        }
    }
    if riding {
        s.pos = p;
    }
    let h = angle(now.head);
    if h != s.head {
        out.push(encode_rotate_head(id, now.head, comp));
        s.head = h;
    }
    out
}

/// `ServerEntity.sendChanges`, every tick of an active mob.
pub fn send_changes(c: &mut Cx) {
    let comp = c.rt.compression();
    let m = c.m();
    let (id, p, v, yaw) = (m.entity_id, [m.x, m.y, m.z], [m.vx, m.vy, m.vz], m.yaw);
    let data = meta(m);
    let a = c.ai();
    let (pitch, head, on_ground, n) = (a.pitch, a.head_yaw, a.on_ground, a.tick_count - 1);
    let mut s = a.sent;
    let mut out: Vec<Bytes> = Vec::new();
    let dirty = data != s.data;
    let interval = VANILLA_ENTITY_TYPES[c.m().entity_type_id as usize].update_interval.max(1) as u32;
    // LivingEntity.detectEquipmentUpdates
    if c.m().equipment != c.ai().sent_gear {
        let slots = |e: &Option<Box<[ItemStack; 8]>>| e.as_deref().copied().unwrap_or([ItemStack::EMPTY; 8]);
        let (now, old) = (slots(&c.m().equipment), slots(&c.ai().sent_gear));
        let l: Vec<(u8, ItemStack)> = (0..8).filter(|k| now[*k] != old[*k]).map(|k| (k as u8, now[k])).collect();
        if !l.is_empty() {
            out.push(encode_equipment(id, &l, comp));
        }
        let gear = c.m().equipment.clone();
        let h = AttrHolder::Mob(c.m().entity_type_id);
        let mut touched = Vec::new();
        for k in (0..8).filter(|k| now[*k] != old[*k]) {
            for s in [&now, &old] {
                let mut one = [ItemStack::EMPTY; 8];
                one[k] = s[k];
                crate::vanilla::equipment::add_modifiers(&mut touched, &one);
            }
        }
        touched.retain(|o| at::has_attribute(h, o.attr));
        for o in &touched {
            at::get_mut(&mut c.mm().ext_mut().attributes, o.attr);
            c.aim().sent_attributes.retain(|x| x.attr != o.attr);
        }
        if !touched.is_empty() {
            s.attributes.0 ^= 1;
        }
        c.aim().sent_gear = gear;
    }
    let a = c.ai();
    if n % interval == 0 || dirty || a.impulse {
        let dv: f64 = (0..3).map(|i| (v[i] - s.vel[i]).powi(2)).sum();
        if dv > 1.0e-7 || dv > 0.0 && v == [0.0; 3] {
            out.push(encode_set_entity_motion(id, v[0], v[1], v[2], comp));
            s.vel = v;
        }
        let now = Now { pos: p, vel: v, yaw, pitch, head, on_ground };
        out.extend(move_packets(id, &mut s, &now, n % 60 == 0, c.m().vehicle.is_some(), comp));
        if n % interval == 0 {
            let m = c.m();
            let state = attribute_state(m);
            if state.0 != s.attributes.0 {
                // Only what is different now
                let now = synced_attributes(m);
                let old = &c.ai().sent_attributes;
                let mut l: Vec<at::AttrOverride> = now.iter().filter(|o| at::get(old, o.attr) != Some(o)).cloned().collect();
                l.extend(old.iter().filter(|o| at::get(&now, o.attr).is_none()).map(|o| at::AttrOverride { attr: o.attr, base: None, modifiers: Vec::new() }));
                if !l.is_empty() {
                    out.push(at::encode_attributes(id, AttrHolder::Mob(m.entity_type_id), &l, comp));
                }
                c.aim().sent_attributes = now;
                s.attributes = state;
            }
        }
        if dirty {
            let old = s.data;
            let m = c.m();
            out.push(build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
                w.write_varint(id);
                for (k, e) in data.entries().iter().enumerate() {
                    if old.entries().get(k) != Some(e) {
                        write_mob_entry(w, e, m);
                    }
                }
                w.write_u8(0xFF);
            }));
            s.data = data;
        }
    }
    c.aim().sent = s;
    c.aim().impulse = false;
    for b in out {
        c.g.to_watchers(id, b);
    }
}

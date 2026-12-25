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
use crate::vanilla::armor_stand;
use crate::vanilla::attributes::{self as at, AttrHolder};
use super::Sent;
use bytes::Bytes;

pub const BYTE: u8 = 0;
pub const INT: u8 = 1;
pub const FLOAT: u8 = 3;
const ROTATIONS: u8 = 9;
const PARTICLES: u8 = 18;
const BOOL: u8 = 8;
const OPT_STATE: u8 = 15;

/// `(index, serializer, value)`; the same type of mob always lists the same indices.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Meta {
    e: [(u8, u8, i32); 20],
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
        || matches!(m.def().category, Creature)
}

pub fn meta(m: &WorldMob) -> Meta {
    let mut o = Meta::default();
    let name = m.def().name;
    let ext = m.ext.as_deref();
    let has = |e: u8| ext.is_some_and(|x| x.effects.has(e));
    let glowing = ext.is_some_and(|e| e.glowing) || has(effect_id::GLOWING);
    let stand = armor_stand::stand(m);
    let hidden = has(effect_id::INVISIBILITY) || stand.is_some_and(|s| s.invisible);
    let shared = (m.fire_ticks > 0) as i32 | (hidden as i32) << 5 | (glowing as i32) << 6;
    let ai = m.ai.as_deref();
    let special = ai.map_or(&Special::None, |a| &a.special);
    o.add(0, BYTE, shared);
    o.add(1, INT, ai.map_or(300, |a| a.air as i32));
    o.add(3, BOOL, ext.is_some_and(|e| e.custom_name_visible) as i32);
    o.add(4, BOOL, ext.is_some_and(|e| e.silent) as i32);
    o.add(5, BOOL, ext.is_some_and(|e| e.no_gravity) as i32);
    o.add(7, INT, ai.map_or(0, |a| a.frozen_ticks));
    o.add(8, BYTE, ai.is_some_and(|a| a.using > 0) as i32);
    o.add(9, FLOAT, m.health.max(0.0).to_bits() as i32);
    match ext {
        Some(x) => add_effects(&mut o, &x.effects),
        None => add_effects(&mut o, &ActiveEffects::default()),
    }
    if let Some(s) = stand {
        o.add(15, BYTE, s.flags as i32);
        for i in 0..6 {
            let h = s.pose[i].iter().fold(1i32, |h, v| h.wrapping_mul(31).wrapping_add(v.to_bits() as i32));
            o.add(16 + i as u8, ROTATIONS, if s.pose_changed(i) { h | 1 } else { 0 });
        }
        return o;
    }
    o.add(15, BYTE, m.no_ai() as i32 | (ai.is_some_and(|a| a.aggressive) as i32) << 2);
    if ageable(name, m) {
        o.add(16, BOOL, m.is_baby as i32);
    }
    match (name, &m.extra) {
        ("sheep", MobExtra::Sheep { sheared }) => o.add(17, BYTE, m.color as i32 | (*sheared as i32) << 4),
        ("wolf" | "cat" | "parrot", e) => {
            let tame = matches!(e, MobExtra::Tamed { .. });
            o.add(17, BYTE, m.sitting as i32 | (tame as i32) << 2);
            if name == "wolf" {
                o.add(21, INT, m.anger_ticks as i32);
            }
        }
        ("slime" | "magma_cube", MobExtra::Slime { size }) => o.add(16, INT, *size as i32),
        ("creeper", _) => {
            let (dir, ignited) = if let Special::Creeper { dir, ignited, .. } = special { (*dir, *ignited) } else { (-1, false) };
            o.add(16, INT, dir);
            o.add(17, BOOL, m.charged as i32);
            o.add(18, BOOL, ignited as i32);
        }
        ("enderman", _) => {
            o.add(16, OPT_STATE, m.carried as i32);
            o.add(17, BOOL, ai.is_some_and(|a| a.target.is_some()) as i32);
            o.add(18, BOOL, matches!(special, Special::Enderman { stared: true, .. }) as i32);
        }
        ("spider" | "cave_spider", _) => o.add(16, BYTE, ai.is_some_and(|a| a.h_collision) as i32),
        ("blaze", _) => {}
        ("bat", _) => o.add(16, BYTE, matches!(special, Special::Bat { resting: true, .. }) as i32),
        ("vex", _) => o.add(16, BYTE, matches!(special, Special::Vex { charging: true, .. }) as i32),
        ("iron_golem", _) => o.add(16, BYTE, m.player_created as i32),
        ("bee", _) => {
            o.add(17, BYTE, (matches!(special, Special::Bee { stung, .. } if *stung > 0) as i32) << 2);
            o.add(18, INT, m.anger_ticks as i32);
        }
        ("turtle", _) => {
            let (eggs, laying) = if let Special::Turtle { eggs, laying, .. } = special { (*eggs, *laying > 0) } else { (false, false) };
            o.add(17, BOOL, eggs as i32);
            o.add(18, BOOL, laying as i32);
        }
        ("witch", _) => o.add(17, BOOL, matches!(special, Special::Witch { drinking, .. } if *drinking > 0) as i32),
        _ => {}
    }
    o
}

/// Value the client assumes without being told.
fn default_of(e: &(u8, u8, i32), name: &str) -> i32 {
    match e.0 {
        1 => 300,
        9 => 1f32.to_bits() as i32,
        _ if e.1 == ROTATIONS => 0,
        16 if e.1 == INT => {
            if name == "creeper" {
                -1
            } else {
                1
            }
        }
        _ => 0,
    }
}

/// An entry of a mob; what does not fit into its number is looked up.
fn write_mob_entry(w: &mut PacketWriter, e: &(u8, u8, i32), m: &WorldMob) {
    if e.1 == ROTATIONS {
        w.write_u8(e.0);
        w.write_varint(ROTATIONS as i32);
        let r = armor_stand::stand(m).map_or([0.0; 3], |s| s.pose[(e.0 - 16) as usize]);
        r.iter().for_each(|v| w.write_f32(*v));
    } else {
        write_entry(w, e, m.ext.as_deref().map(|x| &x.effects));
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
        let mut out = vec![encode_spawn_entity(m.entity_id, m.uuid, m.entity_type(), x, y, z, m.yaw, pitch, comp)];
        let data = meta(m);
        let name = m.def().name;
        let custom = m.custom_name();
        let entries = || data.entries().iter().filter(|e| e.2 != default_of(e, name));
        if custom.is_some() || entries().next().is_some() {
            out.push(build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
                w.write_varint(m.entity_id);
                if let Some(n) = custom {
                    w.write_u8(2);
                    w.write_varint(6);
                    w.write_bool(true);
                    w.write_nbt_text(n);
                }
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

/// Attributes clients are told about: health, speed and everything modified.
pub fn synced_attributes(m: &WorldMob) -> Vec<at::AttrOverride> {
    let mut l = crate::vanilla::equipment::mob_attributes(m);
    l.retain(|o| at::syncable(o.attr));
    for a in [at::attr::MOVEMENT_SPEED, at::attr::MAX_HEALTH] {
        at::get_mut(&mut l, a);
    }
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
                let mut l = synced_attributes(m);
                let gone = s.attributes.1 & !state.1;
                l.extend((0..64).filter(|a| gone >> a & 1 != 0).map(|a| at::AttrOverride { attr: a, base: None, modifiers: Vec::new() }));
                out.push(at::encode_attributes(id, AttrHolder::Mob(m.entity_type_id), &l, comp));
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

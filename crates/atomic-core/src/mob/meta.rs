//! What clients see of a mob: entity data, equipment, spawn packets and movement
//! (`ServerEntity`).

use super::special::Special;
use super::Cx;
use crate::combat::effect_id;
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::TenantRuntime;
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, PacketWriter};
use bytes::Bytes;

const BYTE: u8 = 0;
const INT: u8 = 1;
const FLOAT: u8 = 3;
const BOOL: u8 = 8;
const OPT_STATE: u8 = 15;

/// `(index, serializer, value)`; the same type of mob always lists the same indices.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Meta {
    e: [(u8, u8, i32); 14],
    n: u8,
}

impl Meta {
    fn add(&mut self, index: u8, kind: u8, v: i32) {
        self.e[self.n as usize] = (index, kind, v);
        self.n += 1;
    }

    pub fn entries(&self) -> &[(u8, u8, i32)] {
        &self.e[..self.n as usize]
    }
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
    let shared = (m.fire_ticks > 0) as i32 | (has(effect_id::INVISIBILITY) as i32) << 5 | (glowing as i32) << 6;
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

fn write_entry(w: &mut PacketWriter, e: &(u8, u8, i32)) {
    w.write_u8(e.0);
    w.write_varint(e.1 as i32);
    match e.1 {
        BYTE => w.write_u8(e.2 as u8),
        BOOL => w.write_bool(e.2 != 0),
        FLOAT => w.write_f32(f32::from_bits(e.2 as u32)),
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

fn angle(v: f32) -> i8 {
    (v * 256.0 / 360.0).floor() as i32 as i8
}

impl TenantRuntime {
    /// Everything a client needs to show a mob (`ServerEntity.sendPairingData`).
    pub(crate) fn mob_spawn_packets(&self, m: &WorldMob) -> Vec<Bytes> {
        let comp = self.compression();
        let pitch = m.ai.as_ref().map_or(0.0, |a| a.pitch);
        let mut out = vec![encode_spawn_entity(m.entity_id, m.uuid, m.entity_type(), m.x, m.y, m.z, m.yaw, pitch, comp)];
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
                entries().for_each(|e| write_entry(w, e));
                w.write_u8(0xFF);
            }));
        }
        if let Some(e) = &m.equipment {
            let items: Vec<(u8, ItemStack)> = e.iter().enumerate().filter(|(_, i)| !i.is_empty()).map(|(k, i)| (k as u8, *i)).collect();
            if !items.is_empty() {
                out.push(encode_equipment(m.entity_id, &items, comp));
            }
        }
        out
    }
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
    if n % 3 == 0 || dirty || a.impulse {
        s.since_teleport += 1;
        let rot = (angle(yaw), angle(pitch));
        let turned = rot != s.rot;
        let d2 = (0..3).map(|i| (p[i] - s.pos[i]).powi(2)).sum::<f64>();
        let moved = d2 >= 7.629_394_531_25e-6 || n % 60 == 0;
        let enc = |v: f64| (v * 4096.0).round() as i64;
        let d = [0, 1, 2].map(|i| enc(p[i]) - enc(s.pos[i]));
        let far = d.iter().any(|d| !(-32768..=32767).contains(d));
        let (mut sent_pos, mut sent_rot) = (false, false);
        let mut packet = None;
        if far || s.since_teleport > 400 || on_ground != s.on_ground {
            s.on_ground = on_ground;
            s.since_teleport = 0;
            packet = Some(build_packet(play_cb::ENTITY_POSITION_SYNC, comp, |w| {
                w.write_varint(id);
                p.iter().chain(&v).for_each(|v| w.write_f64(*v));
                w.write_f32(yaw);
                w.write_f32(pitch);
                w.write_bool(on_ground);
            }));
            (sent_pos, sent_rot) = (true, true);
        } else if moved || turned {
            (sent_pos, sent_rot) = (moved, turned);
            let kind = match (moved, turned) {
                (true, true) => play_cb::MOVE_ENTITY_POS_ROT,
                (true, false) => play_cb::MOVE_ENTITY_POS,
                _ => play_cb::MOVE_ENTITY_ROT,
            };
            packet = Some(build_packet(kind, comp, |w| {
                w.write_varint(id);
                if moved {
                    d.iter().for_each(|d| w.write_i16(*d as i16));
                }
                if turned {
                    w.write_i8(rot.0);
                    w.write_i8(rot.1);
                }
                w.write_bool(on_ground);
            }));
        }
        let dv: f64 = (0..3).map(|i| (v[i] - s.vel[i]).powi(2)).sum();
        if dv > 1.0e-7 || dv > 0.0 && v == [0.0; 3] {
            out.push(encode_set_entity_motion(id, v[0], v[1], v[2], comp));
            s.vel = v;
        }
        out.extend(packet);
        if dirty {
            let old = s.data;
            out.push(build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
                w.write_varint(id);
                for (k, e) in data.entries().iter().enumerate() {
                    if old.entries().get(k) != Some(e) {
                        write_entry(w, e);
                    }
                }
                w.write_u8(0xFF);
            }));
            s.data = data;
        }
        if sent_pos {
            s.pos = p;
        }
        if sent_rot {
            s.rot = rot;
        }
        let h = angle(head);
        if h != s.head {
            out.push(encode_rotate_head(id, head, comp));
            s.head = h;
        }
    }
    c.aim().sent = s;
    c.aim().impulse = false;
    let dim = c.dim;
    for b in out {
        c.g.broadcast_dim(dim, b);
    }
}

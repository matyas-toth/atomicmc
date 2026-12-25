//! `ChunkMap.TrackedEntity`: which entities every client knows about, and the packets of entities
//! that are neither mobs nor players.
//!
//! Everything a client learns about an entity goes through here: spawning and removing code only
//! changes the world, the difference is told to clients at the end of the tick.

use super::block_sync::has_chunk;
use super::entity_data::VANILLA_ENTITY_TYPES;
use super::player_sync::player_spawn_packets;
use crate::mob::meta::{move_packets, Now};
use crate::mob::Sent;
use crate::mob_ai::ProjectileKind;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, BlockPos, PacketWriter};
use atomic_world::{ChunkPos, Dimension};
use bytes::Bytes;
use std::sync::OnceLock;
use uuid::Uuid;

/// What clients know about an entity that has no state of its own for it.
#[derive(Debug, Default)]
pub struct Tracked {
    sent: Sent,
    ticks: u32,
    /// Entity data as last sent.
    data: Vec<u8>,
    alive: bool,
}

/// An entity as clients see it.
struct Seen {
    id: i32,
    uuid: Uuid,
    kind: u16,
    dim: Dimension,
    now: Now,
    /// `getAddEntityPacket` data: owner, block state.
    extra: i32,
    data: Vec<u8>,
}

struct Kinds {
    item: u16,
    orb: u16,
    tnt: u16,
    falling: u16,
    cloud: u16,
}

fn kinds() -> &'static Kinds {
    static K: OnceLock<Kinds> = OnceLock::new();
    let id = |n| atomic_data::entity_id_by_name(n).unwrap_or(0);
    K.get_or_init(|| Kinds {
        item: id("item"),
        orb: id("experience_orb"),
        tnt: id("tnt"),
        falling: id("falling_block"),
        cloud: id("area_effect_cloud"),
    })
}

/// `EntityType.trackDeltas`
fn tracks_deltas(kind: u16) -> bool {
    !matches!(
        VANILLA_ENTITY_TYPES[kind as usize].name,
        "player" | "llama_spit" | "wither" | "bat" | "item_frame" | "glow_item_frame" | "leash_knot" | "painting" | "end_crystal" | "evoker_fangs"
    )
}

fn angles(v: [f64; 3]) -> (f32, f32) {
    let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
    (v[0].atan2(v[2]).to_degrees() as f32, v[1].atan2(h).to_degrees() as f32)
}

/// Entity data of entities without a simulation of their own, from their NBT.
fn generic_data(name: &str, nbt: Option<&super::nbt::Compound>) -> Vec<u8> {
    use super::nbt::Tag;
    let mut w = PacketWriter::new();
    let Some(n) = nbt else { return Vec::new() };
    let flag = |k: &str| n.get(k).and_then(Tag::as_f64).is_some_and(|v| v != 0.0);
    let mut put = |i: u8, kind: i32, f: &mut dyn FnMut(&mut PacketWriter)| {
        w.write_u8(i);
        w.write_varint(kind);
        f(&mut w);
    };
    let shared = (flag("HasVisualFire") as u8) | (flag("Glowing") as u8) << 6;
    if shared != 0 {
        put(0, 0, &mut |w| w.write_u8(shared));
    }
    if let Some(c) = n.get("CustomName") {
        let t = super::server_state::component(c);
        put(2, 6, &mut |w| {
            w.write_bool(true);
            t.write_nbt(w);
        });
    }
    for (i, k) in [(3, "CustomNameVisible"), (4, "Silent"), (5, "NoGravity")] {
        if flag(k) {
            put(i, 8, &mut |w| w.write_bool(true));
        }
    }
    let item = |k: &str| n.get(k).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt);
    let f = |k: &str| n.get(k).and_then(Tag::as_f64);
    match name {
        "item_frame" | "glow_item_frame" => {
            if let Some(i) = item("Item") {
                put(9, 7, &mut |w| write_slot(w, i));
            }
            if let Some(r) = f("ItemRotation") {
                put(10, 1, &mut |w| w.write_varint(r as i32));
            }
        }
        "item_display" => {
            if let Some(i) = item("item") {
                put(23, 7, &mut |w| write_slot(w, i));
            }
        }
        "block_display" => {
            if let Some(st) = n.get("block_state").and_then(Tag::as_compound).and_then(super::entity_nbt::block_state_from_nbt) {
                put(23, 14, &mut |w| w.write_varint(st as i32));
            }
        }
        "text_display" => {
            if let Some(t) = n.get("text") {
                let t = super::server_state::component(t);
                put(23, 5, &mut |w| t.write_nbt(w));
            }
        }
        "interaction" => {
            for (i, k) in [(8, "width"), (9, "height")] {
                if let Some(v) = f(k) {
                    put(i, 3, &mut |w| w.write_f32(v as f32));
                }
            }
        }
        "armor_stand" => {
            let b = flag("Small") as u8 | (flag("ShowArms") as u8) << 2 | (flag("NoBasePlate") as u8) << 3 | (flag("Marker") as u8) << 4;
            if b != 0 {
                put(15, 0, &mut |w| w.write_u8(b));
            }
        }
        "end_crystal" => {
            if n.get("ShowBottom").is_some() && !flag("ShowBottom") {
                put(9, 8, &mut |w| w.write_bool(false));
            }
        }
        _ => {}
    }
    w.into_bytes()
}

/// Every entity that is not a mob or player, in dimensions somebody is in.
fn others(g: &TenantInner) -> Vec<Seen> {
    let k = kinds();
    let watched = |d: Dimension| g.players.values().any(|p| p.dimension == d);
    let mut out = Vec::new();
    let still = |pos: [f64; 3], vel: [f64; 3], on_ground: bool| Now { pos, vel, yaw: 0.0, pitch: 0.0, head: 0.0, on_ground };
    let data = |f: &mut dyn FnMut(&mut PacketWriter)| {
        let mut w = PacketWriter::new();
        f(&mut w);
        w.into_bytes()
    };
    for e in g.dropped_items.iter().filter(|e| watched(e.dimension)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.item,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: 0,
            data: data(&mut |w| {
                w.write_u8(8);
                w.write_varint(7);
                write_slot(w, e.item);
            }),
        });
    }
    for e in g.xp_orbs.iter().filter(|e| watched(e.dimension)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.orb,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: 0,
            data: data(&mut |w| {
                w.write_u8(8);
                w.write_varint(1);
                w.write_varint(e.value);
            }),
        });
    }
    for e in g.primed_tnts.iter().filter(|e| watched(e.dimension)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.tnt,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: 0,
            data: if e.fuse_ticks == 80 {
                Vec::new()
            } else {
                data(&mut |w| {
                    w.write_u8(8);
                    w.write_varint(1);
                    w.write_varint(e.fuse_ticks as i32);
                })
            },
        });
    }
    for e in g.falling_blocks.iter().filter(|e| watched(e.dimension)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.falling,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: e.state as i32,
            data: Vec::new(),
        });
    }
    for e in g.arrows.iter().filter(|e| watched(e.dimension)) {
        let (yaw, pitch) = angles([e.vx, e.vy, e.vz]);
        let kind = atomic_data::entity_id_by_name(e.kind.type_name()).unwrap_or(0);
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind,
            dim: e.dimension,
            now: Now { pos: [e.x, e.y, e.z], vel: [e.vx, e.vy, e.vz], yaw, pitch, head: yaw, on_ground: false },
            extra: e.shooter_id.max(0),
            data: data(&mut |w| {
                if e.kind.is_arrow_like() {
                    if e.crit || e.no_physics {
                        w.write_u8(8);
                        w.write_varint(0);
                        w.write_u8(e.crit as u8 | (e.no_physics as u8) << 1);
                    }
                    if e.in_ground {
                        w.write_u8(10);
                        w.write_varint(8);
                        w.write_bool(true);
                    }
                    if matches!(e.kind, ProjectileKind::Trident { .. }) && e.item.enchant_bits != 0 {
                        w.write_u8(12);
                        w.write_varint(8);
                        w.write_bool(true);
                    }
                } else if !e.item.is_empty() {
                    w.write_u8(8);
                    w.write_varint(7);
                    write_slot(w, e.item);
                }
            }),
        });
    }
    for e in g.area_clouds.iter().filter(|e| watched(e.dimension)) {
        let color = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == e.effect_id).map_or(0, |d| d.color);
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.cloud,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [0.0; 3], false),
            extra: 0,
            data: data(&mut |w| {
                w.write_u8(8);
                w.write_varint(3);
                w.write_f32(e.radius as f32);
                w.write_u8(10);
                w.write_varint(17);
                w.write_varint(super::cmd_admin::particle_id("entity_effect").unwrap_or(0));
                w.write_i32((0xFF00_0000 | color) as i32);
            }),
        });
    }
    for e in g.vehicles.iter().filter(|e| watched(e.dimension)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: e.entity_type_id,
            dim: e.dimension,
            now: Now { pos: [e.x, e.y, e.z], vel: [e.vx, e.vy, e.vz], yaw: e.yaw, pitch: e.pitch, head: 0.0, on_ground: e.phys.on_ground },
            extra: 0,
            data: Vec::new(),
        });
    }
    for e in g.generic_entities.iter().filter(|e| watched(e.dimension)) {
        let t = &VANILLA_ENTITY_TYPES[e.entity_type_id as usize];
        if t.tracking_range == 0 {
            continue;
        }
        let facing = e.nbt.as_ref().and_then(|n| n.get("Facing").or_else(|| n.get("facing"))).and_then(super::nbt::Tag::as_f64);
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: e.entity_type_id,
            dim: e.dimension,
            now: Now { pos: [e.x, e.y, e.z], vel: [0.0; 3], yaw: e.yaw, pitch: e.pitch, head: 0.0, on_ground: false },
            extra: facing.unwrap_or(0.0) as i32,
            data: generic_data(t.name, e.nbt.as_deref()),
        });
    }
    out
}

fn data_packet(id: i32, data: &[u8], comp: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
        w.write_varint(id);
        w.write_bytes(data);
        w.write_u8(0xFF);
    })
}

/// `TrackedEntity.updatePlayer`: whether an entity of this type at `pos` reaches a client.
fn reaches(p: &ConnectedPlayer, kind: u16, pos: [f64; 3]) -> bool {
    let range = (VANILLA_ENTITY_TYPES[kind as usize].tracking_range * 16).min(p.view_distance * 16) as f64;
    let (dx, dz) = (p.x - pos[0], p.z - pos[2]);
    dx * dx + dz * dz <= range * range && has_chunk(p, ChunkPos::from_block(pos[0].floor() as i32, pos[2].floor() as i32))
}

impl ConnectedPlayer {
    /// Whether this client knows the entity.
    pub fn tracks(&self, eid: i32) -> bool {
        self.tracked.binary_search(&eid).is_ok()
    }
}

impl TenantInner {
    /// `ChunkMap.TrackedEntity.broadcastAndSend`: everyone who sees an entity, and the entity itself
    /// when it is a player.
    pub fn to_watchers(&self, eid: i32, pkt: Bytes) {
        for p in self.players.values() {
            if p.entity_id == eid || p.tracks(eid) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }

    /// `PlayerList.broadcast`: clients within `range` of a position.
    pub fn broadcast_near(&self, dim: Dimension, at: BlockPos, range: f64, except: i32, pkt: Bytes) {
        for p in self.players.values().filter(|p| p.dimension == dim && p.entity_id != except) {
            let d = [p.x - at.x as f64, p.y - at.y as f64, p.z - at.z as f64];
            if d.iter().map(|v| v * v).sum::<f64>() < range * range {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }

    /// `Level.levelEvent`; global ones are heard everywhere.
    pub fn level_event(&self, dim: Dimension, id: i32, at: BlockPos, data: i32, global: bool, comp: Option<usize>) {
        let pkt = encode_level_event(id, at, data, global, comp);
        if global {
            for p in self.players.values() {
                let _ = p.tx.try_send(pkt.clone());
            }
        } else {
            self.broadcast_near(dim, at, 64.0, -1, pkt);
        }
    }
}

impl TenantRuntime {
    /// `ChunkMap.tick`: movement of the other entities, then who sees what.
    pub(crate) fn track_entities(&self, g: &mut TenantInner) {
        let comp = self.compression();
        let seen = others(g);
        if !seen.is_empty() || !g.tracked.is_empty() {
            let mut tracked = std::mem::take(&mut g.tracked);
            tracked.values_mut().for_each(|t| t.alive = false);
            for e in &seen {
                let t = tracked.entry(e.id).or_default();
                t.alive = true;
                let kind = &VANILLA_ENTITY_TYPES[e.kind as usize];
                if t.ticks == 0 {
                    t.sent.rest_at(&e.now);
                } else {
                    let dirty = t.data != e.data;
                    let impulse = std::mem::take(&mut t.sent.impulse);
                    if t.ticks % kind.update_interval.max(1) as u32 == 0 || dirty || impulse {
                        let mut pkts = Vec::new();
                        if impulse || tracks_deltas(e.kind) {
                            let d: f64 = (0..3).map(|i| (e.now.vel[i] - t.sent.vel[i]).powi(2)).sum();
                            if d > 1.0e-7 || d > 0.0 && e.now.vel == [0.0; 3] {
                                pkts.push(encode_set_entity_motion(e.id, e.now.vel[0], e.now.vel[1], e.now.vel[2], comp));
                                t.sent.vel = e.now.vel;
                            }
                        }
                        pkts.extend(move_packets(e.id, &mut t.sent, &e.now, t.ticks % 60 == 0, false, comp));
                        if dirty && !e.data.is_empty() {
                            pkts.push(data_packet(e.id, &e.data, comp));
                        }
                        pkts.into_iter().for_each(|b| g.to_watchers(e.id, b));
                    }
                }
                if t.data != e.data {
                    t.data.clone_from(&e.data);
                }
                t.ticks = t.ticks.wrapping_add(1).max(1);
            }
            tracked.retain(|_, t| t.alive);
            g.tracked = tracked;
        }
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            self.update_tracked(g, eid, &seen);
        }
    }

    fn update_tracked(&self, g: &mut TenantInner, eid: i32, seen: &[Seen]) {
        let comp = self.compression();
        let p = &g.players[&eid];
        let dim = p.dimension;
        let mut now: Vec<i32> = Vec::with_capacity(p.tracked.len() + 4);
        if p.vitals.death_time < 20 {
            now.extend(seen.iter().filter(|e| e.dim == dim && reaches(p, e.kind, e.now.pos)).map(|e| e.id));
            now.extend(g.mobs.iter().filter(|m| m.dimension == dim && reaches(p, m.entity_type_id, [m.x, m.y, m.z])).map(|m| m.entity_id));
            now.extend(g.dying.iter().filter(|d| d.dim == dim && p.tracks(d.id)).map(|d| d.id));
            let player = atomic_protocol::PLAYER_ENTITY_TYPE_ID as u16;
            let near = |o: &&ConnectedPlayer| o.entity_id != eid && o.dimension == dim && p.sees(o) && reaches(p, player, [o.x, o.y, o.z]);
            now.extend(g.players.values().filter(near).map(|o| o.entity_id));
        }
        now.sort_unstable();
        if now == p.tracked {
            return;
        }
        for id in p.tracked.iter().filter(|id| now.binary_search(id).is_err()) {
            let _ = p.tx.try_send(encode_remove_entities(&[*id], comp));
        }
        let send = |b: Bytes| {
            let _ = p.tx.try_send(b);
        };
        for id in now.iter().filter(|id| !p.tracks(**id)) {
            if let Some(e) = seen.iter().find(|e| e.id == *id) {
                let t = &g.tracked[id];
                let (a, v) = (t.sent.pos, t.sent.vel);
                send(encode_spawn_entity_with_data(
                    e.id, e.uuid, e.kind as i32, (a[0], a[1], a[2]), e.now.yaw, e.now.pitch, e.extra, (v[0], v[1], v[2]), comp,
                ));
                if !e.data.is_empty() {
                    send(data_packet(e.id, &e.data, comp));
                }
                if let Some(r) = g.vehicles.iter().find(|x| x.entity_id == *id).and_then(|x| x.passenger_eid) {
                    send(encode_set_passengers(*id, &[r], comp));
                }
            } else if let Some(m) = g.mobs.iter().find(|m| m.entity_id == *id) {
                self.mob_spawn_packets(m).into_iter().for_each(send);
            } else if let Some(o) = g.players.get(id) {
                player_spawn_packets(o, comp).into_iter().for_each(send);
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.tracked = now;
        }
    }

    /// The client has dropped every entity (new level, body gone).
    pub(crate) fn forget_entities(&self, g: &mut TenantInner, eid: i32, tell: bool) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let old = std::mem::take(&mut p.tracked);
        if tell {
            for id in old {
                let _ = p.tx.try_send(encode_remove_entities(&[id], self.compression()));
            }
        }
    }
}

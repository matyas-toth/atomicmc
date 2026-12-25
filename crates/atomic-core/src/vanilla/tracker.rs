//! `ChunkMap.TrackedEntity`: which entities every client knows about, and the packets of entities
//! that are neither mobs nor players.
//!
//! Everything a client learns about an entity goes through here: spawning and removing code only
//! changes the world, the difference is told to clients at the end of the tick.

use super::block_sync::has_chunk;
use super::entity_data::VANILLA_ENTITY_TYPES;
use super::player_sync::player_spawn_packets;
use super::things::thing_data;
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
    pub(super) data: Vec<(u8, Vec<u8>)>,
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
    data: Vec<(u8, Vec<u8>)>,
}

/// Entity data, one piece for each index.
#[derive(Default)]
pub struct Entries(pub Vec<(u8, Vec<u8>)>);

impl Entries {
    pub fn put(&mut self, i: u8, kind: i32, f: impl FnOnce(&mut PacketWriter)) {
        let mut w = PacketWriter::new();
        w.write_varint(kind);
        f(&mut w);
        self.0.push((i, w.into_bytes()));
    }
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

/// Every entity that is not a mob or player, in dimensions somebody is in.
fn others(g: &TenantInner, only: Option<i32>) -> Vec<Seen> {
    let k = kinds();
    let watched = |d: Dimension| g.players.values().any(|p| p.dimension == d);
    let want = |id: i32| only.is_none_or(|o| o == id);
    // Name, flags and whatever else its NBT says
    let rest = |kind: &str, id: i32, e: &mut Entries| e.0.extend(thing_data(kind, g.extras.get(&id).map(|b| &**b)));
    let mut out = Vec::new();
    let still = |pos: [f64; 3], vel: [f64; 3], on_ground: bool| Now { pos, vel, yaw: 0.0, pitch: 0.0, head: 0.0, on_ground };
    let data = |f: &mut dyn FnMut(&mut Entries)| {
        let mut w = Entries::default();
        f(&mut w);
        w.0
    };
    for e in g.dropped_items.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.item,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: 0,
            data: data(&mut |w| {
                rest("item", e.entity_id, w);
                w.put(8, 7, |w| write_slot(w, e.item));
            }),
        });
    }
    for e in g.xp_orbs.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.orb,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: 0,
            data: data(&mut |w| {
                if e.value != 0 {
                    w.put(8, 1, |w| w.write_varint(e.value));
                }
                rest("experience_orb", e.entity_id, w);
            }),
        });
    }
    for e in g.primed_tnts.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.tnt,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: 0,
            data: data(&mut |w| {
                if e.fuse_ticks != 80 {
                    w.put(8, 1, |w| w.write_varint(e.fuse_ticks as i32));
                }
                rest("tnt", e.entity_id, w);
            }),
        });
    }
    for e in g.falling_blocks.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.falling,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [e.vx, e.vy, e.vz], e.on_ground),
            extra: e.state as i32,
            data: data(&mut |w| rest("falling_block", e.entity_id, w)),
        });
    }
    for e in g.arrows.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        let (yaw, pitch) = angles([e.vx, e.vy, e.vz]);
        let kind = atomic_data::entity_id_by_name(e.type_name()).unwrap_or(0);
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind,
            dim: e.dimension,
            now: Now { pos: [e.x, e.y, e.z], vel: [e.vx, e.vy, e.vz], yaw, pitch, head: yaw, on_ground: false },
            extra: e.shooter_id.max(0),
            data: data(&mut |w| {
                rest("", e.entity_id, w);
                let mut put = |i: u8, kind: i32, f: &mut dyn FnMut(&mut PacketWriter)| w.put(i, kind, f);
                let burning = e.fire || matches!(e.kind, ProjectileKind::Fireball { .. } | ProjectileKind::SmallFireball) && e.age_ticks > 1;
                if burning {
                    put(0, 0, &mut |w| w.write_u8(1));
                }
                if e.kind.is_arrow_like() {
                    if e.crit || e.no_physics {
                        put(8, 0, &mut |w| w.write_u8(e.crit as u8 | (e.no_physics as u8) << 1));
                    }
                    if let ProjectileKind::Arrow { pierce_left, .. } = e.kind {
                        if pierce_left > 0 {
                            put(9, 0, &mut |w| w.write_u8(pierce_left));
                        }
                    }
                    if e.in_ground {
                        put(10, 8, &mut |w| w.write_bool(true));
                    }
                    if let ProjectileKind::Trident { loyalty, .. } = e.kind {
                        if loyalty > 0 {
                            put(11, 0, &mut |w| w.write_u8(loyalty));
                        }
                        if e.item.enchant_bits != 0 && loyalty == 0 {
                            put(12, 8, &mut |w| w.write_bool(true));
                        }
                    } else if let Some(c) = e.item.potion().and_then(super::things::potion_color) {
                        put(11, 1, &mut |w| w.write_varint(c));
                    }
                } else if let ProjectileKind::WitherSkull { blue } = e.kind {
                    if blue {
                        put(8, 8, &mut |w| w.write_bool(true));
                    }
                } else if !e.item.is_empty() {
                    put(8, 7, &mut |w| write_slot(w, e.item));
                }
            }),
        });
    }
    for e in g.area_clouds.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        let color = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == e.effect_id).map_or(0, |d| d.color);
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: k.cloud,
            dim: e.dimension,
            now: still([e.x, e.y, e.z], [0.0; 3], false),
            extra: 0,
            data: data(&mut |w| {
                w.put(8, 3, |w| w.write_f32(e.radius as f32));
                w.put(10, 17, |w| {
                    w.write_varint(super::cmd_admin::particle_id("entity_effect").unwrap_or(0));
                    w.write_i32((0xFF00_0000 | color) as i32);
                });
            }),
        });
    }
    for e in g.vehicles.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: e.entity_type_id,
            dim: e.dimension,
            now: Now { pos: [e.x, e.y, e.z], vel: [e.vx, e.vy, e.vz], yaw: e.yaw, pitch: e.pitch, head: 0.0, on_ground: e.phys.on_ground },
            extra: 0,
            data: data(&mut |w| {
                if e.phys.hurt_time > 0 {
                    w.put(8, 1, |w| w.write_varint(e.phys.hurt_time));
                }
                if e.phys.hurt_side {
                    w.put(9, 1, |w| w.write_varint(-1));
                }
                if e.phys.damage > 0.0 {
                    w.put(10, 3, |w| w.write_f32(e.phys.damage));
                }
                for (k, on) in e.phys.paddles.iter().enumerate().filter(|p| *p.1) {
                    w.put(11 + k as u8, 8, |w| w.write_bool(*on));
                }
                if e.phys.fuel > 0 {
                    w.put(13, 8, |w| w.write_bool(true));
                }
                rest(VANILLA_ENTITY_TYPES[e.entity_type_id as usize].name, e.entity_id, w)
            }),
        });
    }
    for e in g.generic_entities.iter().filter(|e| watched(e.dimension) && want(e.entity_id)) {
        let t = &VANILLA_ENTITY_TYPES[e.entity_type_id as usize];
        if t.tracking_range == 0 {
            continue;
        }
        // What hangs somewhere is told by its block.
        let hung = matches!(t.name, "item_frame" | "glow_item_frame" | "painting" | "leash_knot");
        let at = [e.x, e.y, e.z];
        if let Some(h) = g.hooks.iter().find(|h| h.id == e.entity_id) {
            out.push(Seen {
                id: e.entity_id,
                uuid: e.uuid,
                kind: e.entity_type_id,
                dim: e.dimension,
                now: Now { pos: at, vel: e.vel, yaw: e.yaw, pitch: e.pitch, head: 0.0, on_ground: false },
                extra: h.owner,
                data: data(&mut |w| {
                    if let Some(t) = h.hooked {
                        w.put(8, 1, |w| w.write_varint(t + 1));
                    }
                    if h.biting {
                        w.put(9, 8, |w| w.write_bool(true));
                    }
                }),
            });
            continue;
        }
        out.push(Seen {
            id: e.entity_id,
            uuid: e.uuid,
            kind: e.entity_type_id,
            dim: e.dimension,
            now: Now { pos: if hung { at.map(f64::floor) } else { at }, vel: e.vel, yaw: e.yaw, pitch: e.pitch, head: 0.0, on_ground: false },
            extra: super::things::hang_data(t.name, e.nbt.as_deref()),
            data: thing_data(t.name, e.nbt.as_deref()),
        });
    }
    out
}

/// Entries that are new or different, and those that are back to what clients assume.
fn changes(old: &[(u8, Vec<u8>)], new: &[(u8, Vec<u8>)]) -> Vec<(u8, Vec<u8>)> {
    let mut l: Vec<(u8, Vec<u8>)> = new.iter().filter(|e| !old.contains(e)).cloned().collect();
    for (i, v) in old.iter().filter(|o| !new.iter().any(|n| n.0 == o.0)) {
        // Numbers and flags go back to nothing; the rest stays as it is.
        if let Some(zero) = match v[0] {
            0 | 1 | 8 => Some(vec![v[0], 0]),
            3 => Some(vec![3, 0, 0, 0, 0]),
            7 => Some(vec![7, 0]),
            _ => None,
        } {
            // `hurtDir` starts at one.
            l.push((*i, if *i == 9 && v[0] == 1 { vec![1, 1] } else { zero }));
        }
    }
    l
}

fn data_packet(id: i32, data: &[(u8, Vec<u8>)], comp: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
        w.write_varint(id);
        for (i, v) in data {
            w.write_u8(*i);
            w.write_bytes(v);
        }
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
        self.tell_shoved(g);
        let comp = self.compression();
        let seen = others(g, None);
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
                        if dirty {
                            let l = changes(&t.data, &e.data);
                            if !l.is_empty() {
                                pkts.push(data_packet(e.id, &l, comp));
                            }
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
        let gone: Vec<Uuid> = p.bars.iter().filter(|b| now.binary_search(&b.0).is_err()).map(|b| b.1).collect();
        if !gone.is_empty() {
            for u in &gone {
                let _ = p.tx.try_send(encode_boss_event_remove(*u, comp));
            }
            if let Some(p) = g.players.get_mut(&eid) {
                p.bars.retain(|b| !gone.contains(&b.1));
            }
        }
        let p = &g.players[&eid];
        let new: Vec<i32> = now.iter().filter(|id| !p.tracks(**id)).copied().collect();
        for id in new {
            self.pair(g, eid, id, seen);
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.tracked = now;
        }
    }

    /// `ChunkMap.addEntity`: a new entity is shown at once.
    pub(crate) fn track_now(&self, g: &mut TenantInner, id: i32) {
        let seen = others(g, Some(id));
        if let Some(e) = seen.first() {
            let mut t = Tracked { ticks: 1, data: e.data.clone(), alive: true, ..Default::default() };
            t.sent.rest_at(&e.now);
            g.tracked.insert(id, t);
        }
        let mob = g.mobs.iter().find(|m| m.entity_id == id).map(|m| (m.dimension, m.entity_type_id, [m.x, m.y, m.z]));
        let Some((dim, kind, at)) = mob.or_else(|| seen.first().map(|e| (e.dim, e.kind, e.now.pos))) else { return };
        let who: Vec<i32> = g
            .players
            .values()
            .filter(|p| p.dimension == dim && p.vitals.death_time < 20 && !p.tracks(id) && reaches(p, kind, at))
            .map(|p| p.entity_id)
            .collect();
        for eid in who {
            if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id && m.equipment.is_some()) {
                let l: Vec<_> = m.equipment.iter().flat_map(|e| e.iter()).enumerate().filter(|(_, i)| !i.is_empty()).map(|(k, i)| (k as u8, *i)).collect();
                if let Some(p) = g.players.get(&eid) {
                    let _ = p.tx.try_send(crate::mob::meta::encode_equipment(id, &l, self.compression()));
                }
            }
            self.pair(g, eid, id, &seen);
            if let Some(p) = g.players.get_mut(&eid) {
                let k = p.tracked.partition_point(|x| *x < id);
                p.tracked.insert(k, id);
            }
        }
    }

    /// `WitherBoss.startSeenByPlayer`: its boss bar.
    fn show_bar(&self, g: &mut TenantInner, eid: i32, id: i32) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id && m.def().name == "wither") else { return };
        let (uuid, left) = (m.uuid, m.ai.as_ref().map_or(1.0, |a| a.bar));
        let Some(title) = g.entity_view(id).map(|v| v.display_name()) else { return };
        let pkt = build_packet(play_cb::BOSS_EVENT, self.compression(), |w| {
            w.write_uuid(uuid);
            w.write_varint(0);
            title.write_nbt(w);
            w.write_f32(left);
            // Purple, in one piece, with a darkened sky
            w.write_varint(5);
            w.write_varint(0);
            w.write_u8(1);
        });
        if let Some(p) = g.players.get_mut(&eid) {
            let _ = p.tx.try_send(pkt);
            p.bars.push((id, uuid));
        }
    }

    /// `ServerEntity.addPairing`: everything a client needs to show an entity.
    fn pair(&self, g: &mut TenantInner, eid: i32, id: i32, seen: &[Seen]) {
        self.show_bar(g, eid, id);
        let comp = self.compression();
        let Some(p) = g.players.get(&eid) else { return };
        let send = |b: Bytes| {
            let _ = p.tx.try_send(b);
        };
        if let Some(e) = seen.iter().find(|e| e.id == id) {
            let t = &g.tracked[&id];
            let (a, v) = (t.sent.pos, t.sent.vel);
            send(encode_spawn_entity_with_data(
                e.id, e.uuid, e.kind as i32, (a[0], a[1], a[2]), e.now.yaw, e.now.pitch, e.extra, (v[0], v[1], v[2]), comp,
            ));
            if !e.data.is_empty() {
                send(data_packet(e.id, &e.data, comp));
            }
        } else if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) {
            self.mob_spawn_packets(m).into_iter().for_each(send);
        } else if let Some(o) = g.players.get(&id) {
            player_spawn_packets(o, comp).into_iter().for_each(send);
        }
        if let Some(h) = g.holder_of(id) {
            send(self.link_packet(id, h));
        }
        // sendPairingData: who sits on it and what it sits on
        for v in [Some(id), g.vehicle_of(id)].into_iter().flatten() {
            let l = g.riding.passengers(v);
            if !l.is_empty() {
                send(encode_set_passengers(v, l, comp));
            }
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

//! `ChunkMap.TrackedEntity`: which entities every client knows about, and the packets of entities
//! that are neither mobs nor players.
//!
//! Everything a client learns about an entity goes through here: spawning and removing code only
//! changes the world, the difference is told to clients at the end of the tick.

use super::block_sync::has_chunk;
use super::entity_data::VANILLA_ENTITY_TYPES;
use super::gamerules::rule;
use super::player_sync::player_spawn_packets;
use super::things::thing_data;
use crate::mob::meta::{move_packets, Now};
use crate::mob::Sent;
use crate::mob_ai::ProjectileKind;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, BlockPos, PacketWriter};
use atomic_world::{ChunkPos, Dimension};
use bytes::Bytes;
use rustc_hash::FxHashMap;
use std::cell::OnceCell;
use std::sync::OnceLock;
use uuid::Uuid;

/// What clients know about an entity that has no state of its own for it.
#[derive(Debug, Default)]
pub struct Tracked {
    ticks: u32,
    /// What the entity data below was made from.
    look: Look,
    /// Away from the rest, which is read every tick.
    sent: Box<Sent>,
    /// Entity data as last sent.
    pub(super) data: Vec<(u8, Vec<u8>)>,
    alive: bool,
}

/// All that the entity data of the simplest entities is made from. Making it only to find that nothing is
/// different takes far longer than comparing this.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Look {
    /// The data has to be made to know.
    #[default]
    Unknown,
    Item(ItemStack),
    Orb(i32),
    Tnt(u16),
    Falling,
}

/// The list of the world an entity is in.
#[derive(Debug, Clone, Copy)]
enum List {
    Items,
    Orbs,
    Tnt,
    Falling,
    Arrows,
    Vehicles,
    Generic,
}

/// Where an entity is, and how to find it while the lists stay as they are.
struct Spot {
    id: i32,
    kind: u16,
    list: List,
    index: u32,
    dim: Dimension,
    pos: [f64; 3],
    look: Look,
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
}

fn kinds() -> &'static Kinds {
    static K: OnceLock<Kinds> = OnceLock::new();
    let id = |n| atomic_data::entity_id_by_name(n).unwrap_or(0);
    K.get_or_init(|| Kinds {
        item: id("item"),
        orb: id("experience_orb"),
        tnt: id("tnt"),
        falling: id("falling_block"),
    })
}

/// `EntityType.trackDeltas`
fn tracks_deltas(kind: u16) -> bool {
    !matches!(
        VANILLA_ENTITY_TYPES[kind as usize].name,
        "player" | "llama_spit" | "wither" | "bat" | "item_frame" | "glow_item_frame" | "leash_knot" | "painting" | "end_crystal" | "evoker_fangs"
    )
}

/// Every entity that is not a mob or player, in dimensions somebody is in.
fn spots(g: &TenantInner, only: Option<i32>) -> Vec<Spot> {
    let k = kinds();
    let watched = |d: Dimension| g.players.values().any(|p| p.dimension == d);
    let want = |id: i32, d: Dimension| only.is_none_or(|o| o == id) && watched(d);
    // What its NBT says is part of the data as well.
    let look = |id: i32, l: Look| if g.extras.contains_key(&id) { Look::Unknown } else { l };
    let mut out = Vec::with_capacity(if only.is_some() { 1 } else { g.dropped_items.len() + g.primed_tnts.len() });
    let mut add = |list: List, index: usize, id: i32, kind: u16, dim: Dimension, pos: [f64; 3], look: Look| {
        out.push(Spot { id, kind, list, index: index as u32, dim, pos, look });
    };
    for (i, e) in g.dropped_items.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        add(List::Items, i, e.entity_id, k.item, e.dimension, [e.x, e.y, e.z], look(e.entity_id, Look::Item(e.item)));
    }
    for (i, e) in g.xp_orbs.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        add(List::Orbs, i, e.entity_id, k.orb, e.dimension, [e.x, e.y, e.z], look(e.entity_id, Look::Orb(e.value)));
    }
    for (i, e) in g.primed_tnts.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        add(List::Tnt, i, e.entity_id, k.tnt, e.dimension, [e.x, e.y, e.z], look(e.entity_id, Look::Tnt(e.fuse_ticks)));
    }
    for (i, e) in g.falling_blocks.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        add(List::Falling, i, e.entity_id, k.falling, e.dimension, [e.x, e.y, e.z], look(e.entity_id, Look::Falling));
    }
    for (i, e) in g.arrows.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        let kind = atomic_data::entity_id_by_name(e.type_name()).unwrap_or(0);
        add(List::Arrows, i, e.entity_id, kind, e.dimension, [e.x, e.y, e.z], Look::Unknown);
    }
    for (i, e) in g.vehicles.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        add(List::Vehicles, i, e.entity_id, e.entity_type_id, e.dimension, [e.x, e.y, e.z], Look::Unknown);
    }
    for (i, e) in g.generic_entities.iter().enumerate().filter(|(_, e)| want(e.entity_id, e.dimension)) {
        let t = &VANILLA_ENTITY_TYPES[e.entity_type_id as usize];
        if t.tracking_range == 0 {
            continue;
        }
        // What hangs somewhere is told by its block.
        let hung = matches!(t.name, "item_frame" | "glow_item_frame" | "painting" | "leash_knot");
        let at = [e.x, e.y, e.z];
        add(List::Generic, i, e.entity_id, e.entity_type_id, e.dimension, if hung { at.map(f64::floor) } else { at }, Look::Unknown);
    }
    out
}

/// All that clients see of the entity at a spot.
fn seen_at(g: &TenantInner, spot: &Spot) -> Seen {
    let i = spot.index as usize;
    // Name, flags and whatever else its NBT says
    let rest = |kind: &str, id: i32, e: &mut Entries| e.0.extend(thing_data(kind, g.extras.get(&id).map(|b| &**b)));
    let data = |f: &mut dyn FnMut(&mut Entries)| {
        let mut w = Entries::default();
        f(&mut w);
        w.0
    };
    let simple = |uuid: Uuid, vel: [f64; 3], on_ground: bool, extra: i32, data: Vec<(u8, Vec<u8>)>| {
        let now = Now { pos: spot.pos, vel, yaw: 0.0, pitch: 0.0, head: 0.0, on_ground };
        Seen { id: spot.id, uuid, kind: spot.kind, dim: spot.dim, now, extra, data }
    };
    match spot.list {
        List::Items => {
            let e = &g.dropped_items[i];
            let data = data(&mut |w| {
                rest("item", e.entity_id, w);
                w.put(8, 7, |w| write_slot(w, e.item));
            });
            simple(e.uuid, [e.vx, e.vy, e.vz], e.on_ground, 0, data)
        }
        List::Orbs => {
            let e = &g.xp_orbs[i];
            let data = data(&mut |w| {
                if e.value != 0 {
                    w.put(8, 1, |w| w.write_varint(e.value));
                }
                rest("experience_orb", e.entity_id, w);
            });
            simple(e.uuid, [e.vx, e.vy, e.vz], e.on_ground, 0, data)
        }
        List::Tnt => {
            let e = &g.primed_tnts[i];
            let data = data(&mut |w| {
                if e.fuse_ticks != 80 {
                    w.put(8, 1, |w| w.write_varint(e.fuse_ticks as i32));
                }
                rest("tnt", e.entity_id, w);
            });
            simple(e.uuid, [e.vx, e.vy, e.vz], e.on_ground, 0, data)
        }
        List::Falling => {
            let e = &g.falling_blocks[i];
            simple(e.uuid, [e.vx, e.vy, e.vz], e.on_ground, e.state as i32, data(&mut |w| rest("falling_block", e.entity_id, w)))
        }
        List::Arrows => {
            let e = &g.arrows[i];
            Seen {
                id: e.entity_id,
                uuid: e.uuid,
                kind: spot.kind,
                dim: e.dimension,
                now: Now { pos: [e.x, e.y, e.z], vel: [e.vx, e.vy, e.vz], yaw: e.yaw, pitch: e.pitch, head: e.yaw, on_ground: false },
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
                        } else if let Some(c) = super::things::item_color(&e.item) {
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
            }
        }
        List::Vehicles => {
            let e = &g.vehicles[i];
            Seen {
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
            }
        }
        List::Generic => {
            let e = &g.generic_entities[i];
            let t = &VANILLA_ENTITY_TYPES[e.entity_type_id as usize];
            let at = [e.x, e.y, e.z];
            if let Some(h) = g.hooks.iter().find(|h| h.id == e.entity_id) {
                return Seen {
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
                };
            }
            Seen {
                id: e.entity_id,
                uuid: e.uuid,
                kind: e.entity_type_id,
                dim: e.dimension,
                now: Now { pos: spot.pos, vel: e.vel, yaw: e.yaw, pitch: e.pitch, head: 0.0, on_ground: false },
                extra: super::things::hang_data(t.name, e.nbt.as_deref()),
                data: thing_data(t.name, e.nbt.as_deref()),
            }
        }
    }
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
    in_range(p, kind, pos) && has_chunk(p, ChunkPos::from_block(pos[0].floor() as i32, pos[2].floor() as i32))
}

fn in_range(p: &ConnectedPlayer, kind: u16, pos: [f64; 3]) -> bool {
    let range = (VANILLA_ENTITY_TYPES[kind as usize].tracking_range * 16).min(p.view_distance * 16) as f64;
    let (dx, dz) = (p.x - pos[0], p.z - pos[2]);
    dx * dx + dz * dz <= range * range
}

/// [`reaches`] for many entities: they share few chunks, so each chunk is only looked up once.
struct Reach<'a> {
    p: &'a ConnectedPlayer,
    from: [i32; 2],
    side: i32,
    /// `None` where nobody looked yet
    chunks: Vec<Option<bool>>,
}

impl<'a> Reach<'a> {
    fn new(p: &'a ConnectedPlayer) -> Self {
        let r = p.view_distance as i32 + 1;
        let from = [p.x, p.z].map(|v| (v.floor() as i32 >> 4) - r);
        Reach { p, from, side: 2 * r + 1, chunks: vec![None; ((2 * r + 1) * (2 * r + 1)) as usize] }
    }

    fn has(&mut self, kind: u16, pos: [f64; 3]) -> bool {
        if !in_range(self.p, kind, pos) {
            return false;
        }
        let c = ChunkPos::from_block(pos[0].floor() as i32, pos[2].floor() as i32);
        let (x, z) = (c.x - self.from[0], c.z - self.from[1]);
        if !(0..self.side).contains(&x) || !(0..self.side).contains(&z) {
            return has_chunk(self.p, c);
        }
        *self.chunks[(x * self.side + z) as usize].get_or_insert_with(|| has_chunk(self.p, c))
    }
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

    /// `Level.levelEvent(player, ...)`: for everybody near but the player whose client did it by itself.
    pub fn level_event_except(&self, dim: Dimension, id: i32, at: BlockPos, data: i32, except: i32, comp: Option<usize>) {
        self.broadcast_near(dim, at, 64.0, except, encode_level_event(id, at, data, false, comp));
    }
}

impl TenantInner {
    /// A sound everybody hears from its side of the world, or without the game rule
    /// `globalSoundEvents` only who is near.
    pub fn global_event(&self, dim: Dimension, id: i32, p: [f64; 3], comp: Option<usize>) {
        let all = self.rules(dim).get_bool(rule::GLOBAL_SOUND_EVENTS);
        let far = self.view_distance(dim) as f64 * 16.0;
        for q in self.players.values() {
            let (dx, dz) = (p[0] - q.x, p[2] - q.z);
            let l = dx * dx + dz * dz;
            if !all && (q.dimension != dim || l > 4096.0) {
                continue;
            }
            let (x, z) = if l > far * far { (q.x + dx / l.sqrt() * far, q.z + dz / l.sqrt() * far) } else { (p[0], p[2]) };
            let _ = q.tx.try_send(encode_level_event(id, BlockPos::new(x as i32, p[1] as i32, z as i32), 0, true, comp));
        }
    }
}

impl TenantRuntime {
    /// `ChunkMap.tick`: movement of the other entities, then who sees what.
    pub(crate) fn track_entities(&self, g: &mut TenantInner) {
        let comp = self.compression();
        let spots = spots(g, None);
        if !spots.is_empty() || !g.tracked.is_empty() {
            let mut tracked = std::mem::take(&mut g.tracked);
            for spot in &spots {
                let t = tracked.entry(spot.id).or_default();
                t.alive = true;
                let kind = &VANILLA_ENTITY_TYPES[spot.kind as usize];
                let due = t.ticks % kind.update_interval.max(1) as u32 == 0;
                if !due && spot.look != Look::Unknown && spot.look == t.look {
                    t.ticks = t.ticks.wrapping_add(1).max(1);
                    continue;
                }
                let e = seen_at(g, spot);
                t.look = spot.look;
                if t.ticks == 0 {
                    t.sent.rest_at(&e.now);
                } else {
                    let dirty = t.data != e.data;
                    let impulse = std::mem::take(&mut t.sent.impulse);
                    if due || dirty || impulse {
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
                    t.data = e.data;
                }
                t.ticks = t.ticks.wrapping_add(1).max(1);
            }
            tracked.retain(|_, t| std::mem::take(&mut t.alive));
            g.tracked = tracked;
        }
        let mobs: Vec<_> = g.mobs.iter().map(|m| (m.entity_id, m.entity_type_id, m.dimension, [m.x, m.y, m.z])).collect();
        let ids: Vec<i32> = g.players.keys().copied().collect();
        // Whoever joins can see hundreds of thousands at once, so nothing is searched for each of them.
        let known = OnceCell::new();
        let find = |id: i32| known.get_or_init(|| spots.iter().map(|e| (e.id, e)).collect::<FxHashMap<i32, &Spot>>()).get(&id).copied();
        for eid in ids {
            self.update_tracked(g, eid, &spots, &mobs, &find);
        }
    }

    fn update_tracked<'a>(&self, g: &mut TenantInner, eid: i32, spots: &'a [Spot], mobs: &[(i32, u16, Dimension, [f64; 3])], find: &impl Fn(i32) -> Option<&'a Spot>) {
        let comp = self.compression();
        let p = &g.players[&eid];
        let dim = p.dimension;
        let mut now: Vec<i32> = Vec::with_capacity(p.tracked.len() + 4);
        if p.vitals.death_time < 20 {
            let mut reach = Reach::new(p);
            now.extend(spots.iter().filter(|e| e.dim == dim && reach.has(e.kind, e.pos)).map(|e| e.id));
            now.extend(mobs.iter().filter(|m| m.2 == dim && reach.has(m.1, m.3)).map(|m| m.0));
            now.extend(g.dying.iter().filter(|d| d.dim == dim && p.tracks(d.id)).map(|d| d.id));
            let player = atomic_protocol::PLAYER_ENTITY_TYPE_ID as u16;
            let near = |o: &&ConnectedPlayer| o.entity_id != eid && o.dimension == dim && p.sees(o) && reaches(p, player, [o.x, o.y, o.z]);
            if g.features().player_visibility {
                now.extend(g.players.values().filter(near).map(|o| o.entity_id));
            }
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
            let seen = find(id).map(|s| seen_at(g, s));
            self.pair(g, eid, id, seen.as_ref());
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.tracked = now;
        }
    }

    /// `ChunkMap.addEntity`: a new entity is shown at once.
    pub(crate) fn track_now(&self, g: &mut TenantInner, id: i32) {
        let seen = spots(g, Some(id)).first().map(|s| seen_at(g, s));
        if let Some(e) = &seen {
            let mut t = Tracked { ticks: 1, data: e.data.clone(), ..Default::default() };
            t.sent.rest_at(&e.now);
            g.tracked.insert(id, t);
        }
        let mob = g.mobs.iter().find(|m| m.entity_id == id).map(|m| (m.dimension, m.entity_type_id, [m.x, m.y, m.z]));
        let Some((dim, kind, at)) = mob.or_else(|| seen.as_ref().map(|e| (e.dim, e.kind, e.now.pos))) else { return };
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
            self.pair(g, eid, id, seen.as_ref());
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
    fn pair(&self, g: &mut TenantInner, eid: i32, id: i32, seen: Option<&Seen>) {
        // Only mobs have a bar or ride, and asking goes through all of them.
        let thing = seen.is_some();
        if !thing {
            self.show_bar(g, eid, id);
        }
        let comp = self.compression();
        let Some(p) = g.players.get(&eid) else { return };
        let send = |b: Bytes| {
            let _ = p.tx.try_send(b);
        };
        if let Some(e) = seen {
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
        for v in [Some(id), if thing { None } else { g.vehicle_of(id) }].into_iter().flatten() {
            let l = g.riding.passengers(v);
            if !l.is_empty() {
                send(encode_set_passengers(v, l, comp));
            }
        }
    }

    /// Whoever sees a player gets their body anew.
    pub(crate) fn pair_again(&self, g: &mut TenantInner, eid: i32) -> Vec<i32> {
        let watchers: Vec<i32> = g.players.values().filter(|p| p.tracks(eid)).map(|p| p.entity_id).collect();
        for who in &watchers {
            let _ = g.players[who].tx.try_send(encode_remove_entities(&[eid], self.compression()));
            self.pair(g, *who, eid, None);
        }
        watchers
    }

    /// The client has dropped every entity (new level, body gone).
    pub(crate) fn forget_entities(&self, g: &mut TenantInner, eid: i32, tell: bool) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let old = std::mem::take(&mut p.tracked);
        p.scene.gone = true;
        if tell {
            for id in old {
                let _ = p.tx.try_send(encode_remove_entities(&[id], self.compression()));
            }
        }
    }
}

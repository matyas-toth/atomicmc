//! What clients see of players (`ServerEntity` for `ServerPlayer`): movement, entity data, equipment
//! and attributes; plus the connection side of a player: client options, latency and arm swings.

use atomic_world::sculk::Event;
use super::attributes::{self as at, attr, AttrHolder, AttrOverride};
use super::equipment::{self, Equipment};
use crate::combat::{effect_flag, effect_id, ActiveEffects};
use crate::mob::meta::{self, encode_equipment, move_packets, Meta, Now};
use crate::mob::Sent;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_plugin_api::{EventKind, Phase};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, PacketWriter};
use atomic_world::worldgen::biome::obfuscate_seed;
use atomic_world::Dimension;
use bytes::Bytes;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

/// The parts of `ClientInformation` other players see.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClientInfo {
    /// Shown skin layers; 0x40 is the hat.
    pub skin: u8,
    pub left_handed: bool,
    /// Where the connection comes from.
    pub address: Option<std::net::IpAddr>,
    /// `ChatVisiblity`: everything, only messages of the system, nothing
    pub chat: u8,
}

impl ClientInfo {
    pub fn hat(&self) -> bool {
        self.skin & 0x40 != 0
    }
}

/// What has been sent about a player.
#[derive(Debug, Clone, Default)]
pub struct PlayerSent {
    moves: Sent,
    ticks: u32,
    equipment: Equipment,
    pub(crate) attributes: Vec<AttrOverride>,
    pub(crate) attr_key: u64,
}

impl ConnectedPlayer {
    /// `ServerPlayer.broadcastToPlayer`: spectators are only visible to each other.
    pub fn sees(&self, other: &ConnectedPlayer) -> bool {
        (self.gamemode == 3 || other.gamemode != 3) && !other.won && other.vitals.death_time < 20 && self.vitals.death_time < 20
    }
}

impl PlayerSent {
    /// Clients were told of frost before, so they need to know when it is gone.
    fn froze(&self) -> bool {
        self.moves.data.entries().iter().any(|e| e.0 == 7)
    }
}

/// Keep-alive and round trip time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ping {
    pub ms: i32,
    pending: Option<(i64, Instant)>,
}

/// Swings and block predictions waiting for the end of the tick.
#[derive(Debug, Clone, Copy)]
pub struct Pending {
    /// Highest block change sequence to acknowledge, -1 for none.
    pub ack: i32,
    /// Tick the current arm swing started.
    pub swing: i64,
    /// Tick the client last said what its click did. It swings the arm for that as well.
    pub acted: i64,
}

impl Default for Pending {
    fn default() -> Self {
        Pending { ack: -1, swing: i64::MIN / 2, acted: i64::MIN / 2 }
    }
}

const OPT_POS: u8 = 11;
const POSE: u8 = 21;
const COMPOUND: u8 = 16;

fn player_meta(p: &ConnectedPlayer) -> Meta {
    let mut o = Meta::default();
    let v = &p.vitals;
    let invisible = p.gamemode == 3 || v.effects.has(effect_id::INVISIBILITY);
    let flags = (v.fire_ticks > 0) as i32
        | (v.is_sneaking as i32) << 1
        | (v.is_sprinting as i32) << 3
        | (p.moves.swimming as i32) << 4
        | (invisible as i32) << 5
        | (v.effects.has(effect_id::GLOWING) as i32) << 6
        | (p.is_gliding as i32) << 7;
    o.add(0, meta::BYTE, flags);
    o.add(1, meta::INT, v.air_ticks as i32);
    o.add(6, POSE, if p.sleep.bed.is_some() { 2 } else { p.pose as i32 });
    if p.moves.frozen > 0 || p.sent.froze() {
        o.add(7, meta::INT, p.moves.frozen);
    }
    // The hand bit stays as it was when the item is put down.
    o.add(8, meta::BYTE, p.use_item_start_tick.is_some() as i32 | ((p.use_hand == 1) as i32) << 1 | (p.moves.spin.is_some() as i32) << 2);
    o.add(9, meta::FLOAT, v.health.max(0.0).to_bits() as i32);
    if p.gamemode != 3 {
        meta::add_effects(&mut o, &v.effects);
    } else {
        meta::add_effects(&mut o, &ActiveEffects::default());
    }
    o.add(12, meta::INT, p.moves.stuck.arrows as i32);
    o.add(13, meta::INT, p.moves.stuck.stings as i32);
    let bed = p.sleep.bed.map_or(0, |b| b.x.wrapping_mul(31).wrapping_add(b.z).wrapping_mul(31).wrapping_add(b.y) | 1);
    o.add(14, OPT_POS, bed);
    o.add(15, meta::FLOAT, v.absorption.to_bits() as i32);
    o.add(16, meta::INT, v.score);
    o.add(17, meta::BYTE, p.client.skin as i32);
    o.add(18, meta::BYTE, !p.client.left_handed as i32);
    o.add(19, COMPOUND, super::shoulders::key(p, 0));
    o.add(20, COMPOUND, super::shoulders::key(p, 1));
    o
}

fn default_of(index: u8) -> i32 {
    match index {
        1 => 300,
        9 => 1f32.to_bits() as i32,
        18 => 1,
        _ => 0,
    }
}

fn write_entry(w: &mut PacketWriter, e: &(u8, u8, i32), p: &ConnectedPlayer) {
    if e.1 == OPT_POS {
        w.write_u8(e.0);
        w.write_varint(OPT_POS as i32);
        w.write_bool(p.sleep.bed.is_some());
        if let Some(b) = p.sleep.bed {
            w.write_position(b);
        }
    } else if e.1 == COMPOUND {
        w.write_u8(e.0);
        w.write_varint(COMPOUND as i32);
        let mut out = vec![10];
        let on = p.shoulders.as_ref().and_then(|s| s.on[(e.0 - 19) as usize].clone()).unwrap_or_default();
        super::nbt::Tag::Compound(on).write_payload(&mut out);
        w.write_bytes(&out);
    } else {
        meta::write_entry(w, e, Some(&p.vitals.effects));
    }
}

fn data_packet<'a>(p: &ConnectedPlayer, entries: impl Iterator<Item = &'a (u8, u8, i32)>, comp: Option<usize>) -> Option<Bytes> {
    let mut entries = entries.peekable();
    entries.peek()?;
    Some(build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
        w.write_varint(p.entity_id);
        entries.for_each(|e| write_entry(w, e, p));
        w.write_u8(0xFF);
    }))
}

/// Attributes clients know about: the ones vanilla always has at hand and everything modified.
fn synced_attributes(p: &ConnectedPlayer) -> Vec<AttrOverride> {
    let mut l = super::living::player_attributes(p);
    l.retain(|o| at::syncable(o.attr));
    for a in [attr::ENTITY_INTERACTION_RANGE, attr::BLOCK_INTERACTION_RANGE, attr::MOVEMENT_SPEED] {
        at::get_mut(&mut l, a);
    }
    if p.rooted {
        // On the ground, where flying ends. In the air, gravity would pull for a moment.
        for a in [attr::MOVEMENT_SPEED, attr::JUMP_STRENGTH, attr::GRAVITY] {
            *at::get_mut(&mut l, a) = AttrOverride { attr: a, base: Some(0.0), modifiers: Vec::new() };
        }
    }
    l
}

/// Changes whenever [`synced_attributes`] may (equipment aside).
fn attribute_key(p: &ConnectedPlayer) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    (p.vitals.is_sprinting, p.gamemode == 1, p.rooted, p.moves.frozen.min(140)).hash(&mut h);
    p.vitals.effects.list.iter().for_each(|e| (e.effect_id, e.amplifier).hash(&mut h));
    for o in &p.attributes {
        (o.attr, o.base.map(f64::to_bits)).hash(&mut h);
        o.modifiers.iter().for_each(|m| (&m.id, m.amount.to_bits(), m.op as u8).hash(&mut h));
    }
    h.finish() | 1
}

fn now_of(p: &ConnectedPlayer) -> Now {
    Now { pos: [p.x, p.y, p.z], vel: [0.0; 3], yaw: p.yaw, pitch: p.pitch, head: p.yaw, on_ground: p.on_ground }
}

/// `ServerEntity.sendPairingData` for a player.
pub fn player_spawn_packets(p: &ConnectedPlayer, comp: Option<usize>) -> Vec<Bytes> {
    let at = if p.sent.ticks > 0 { p.sent.moves.pos } else { [p.x, p.y, p.z] };
    let mut out = vec![encode_spawn_player(p.entity_id, p.uuid, at[0], at[1], at[2], p.yaw, p.pitch, comp)];
    let m = player_meta(p);
    out.extend(data_packet(p, m.entries().iter().filter(|e| e.2 != default_of(e.0)), comp));
    out.push(at::encode_attributes(p.entity_id, AttrHolder::Player, &synced_attributes(p), comp));
    let worn: Vec<(u8, ItemStack)> =
        equipment::of_player(p).iter().enumerate().filter(|(_, i)| !i.is_empty()).map(|(k, i)| (k as u8, *i)).collect();
    if !worn.is_empty() {
        out.push(encode_equipment(p.entity_id, &worn, comp));
    }
    out
}

/// Entity data and attributes of a player for its own client (`refreshEntityData`).
pub fn own_data(p: &ConnectedPlayer, all: bool, comp: Option<usize>) -> Vec<Bytes> {
    let m = player_meta(p);
    let mut out = vec![at::encode_attributes(p.entity_id, AttrHolder::Player, &synced_attributes(p), comp)];
    if all {
        // SynchedEntityData.packAll
        out.push(build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
            w.write_varint(p.entity_id);
            m.entries().iter().for_each(|e| write_entry(w, e, p));
            for (i, kind) in [(2, 6), (3, 8), (4, 8), (5, 8), (7, 1), (12, 1), (13, 1)] {
                if m.entries().iter().all(|e| e.0 != i) {
                    w.write_bytes(&[i, kind, 0]);
                }
            }
            w.write_bytes(&[19, 16, 0x0A, 0, 20, 16, 0x0A, 0, 0xFF]);
        }));
    } else {
        out.extend(data_packet(p, m.entries().iter().filter(|e| e.2 != default_of(e.0)), comp));
    }
    out
}

/// The player's own client has just been told everything.
pub fn mark_sent(p: &mut ConnectedPlayer) {
    p.own.content_sent(&p.inventory);
    p.sent = PlayerSent {
        equipment: equipment::of_player(p),
        attributes: synced_attributes(p),
        attr_key: attribute_key(p),
        ..Default::default()
    };
}

/// The player list entries of `players`.
pub fn list_players<'a>(rt: &TenantRuntime, players: impl Iterator<Item = &'a ConnectedPlayer>, comp: Option<usize>) -> Bytes {
    let listed = |p: &'a ConnectedPlayer| ListedPlayer {
        uuid: p.uuid,
        name: &p.username,
        shown: rt.decorated_name(p),
        gamemode: p.gamemode,
        latency: p.ping.ms,
        properties: &p.properties,
        hat: p.client.hat(),
    };
    let l: Vec<ListedPlayer> = players.map(listed).collect();
    encode_player_info_add(&l, comp)
}

/// `ServerPlayer.createCommonSpawnInfo`
pub fn spawn_info<'a>(g: &TenantInner, dim: Dimension, gamemode: u8, prev: i8, death: Option<(Dimension, atomic_protocol::types::BlockPos)>, cooldown: u16) -> SpawnInfo<'a> {
    let flat = dim.is_overworld() && g.source_for(dim).is_flat_all_over();
    SpawnInfo {
        dim_type_id: dim.dimension_type_id(),
        dim_name: dim.registry_name(),
        hashed_seed: obfuscate_seed(g.source_for(dim).seed as i64),
        gamemode,
        prev_gamemode: prev,
        flat,
        last_death: death.map(|(d, p)| (d.registry_name(), p)),
        portal_cooldown: cooldown as i32,
        sea_level: if flat { -63 } else { dim.sea_level() },
    }
}

pub fn ability_flags(gamemode: u8, flying: bool) -> u8 {
    match gamemode {
        1 => 0x0D | (flying as u8) << 1,
        3 => 0x07,
        _ => 0,
    }
}

impl ConnectedPlayer {
    /// From the eyes to as far as `range` in the direction they look.
    pub(crate) fn sight(&self, range: f64) -> ([f64; 3], [f64; 3]) {
        let from = [self.x, self.y + super::player_move::dims(self).2, self.z];
        let (yaw, pitch) = (f64::from(self.yaw).to_radians(), f64::from(self.pitch).to_radians());
        let to = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
        (from, std::array::from_fn(|i| from[i] + to[i] * range))
    }

    /// What the client may do, and how fast it flies. Who is frozen hovers without getting anywhere. The walking speed
    /// only decides how wide the client sees, and 0 leaves that as it is.
    pub(crate) fn abilities(&self, comp: Option<usize>) -> Bytes {
        let flags = ability_flags(self.gamemode, self.flying);
        if self.rooted { encode_player_abilities(flags | 2, 0.0, 0.0, comp) } else { encode_player_abilities(flags, 0.05, 0.1, comp) }
    }
}

impl TenantInner {
    /// The client says what its click did, and is about to swing the arm for it.
    pub(crate) fn acts(&mut self, eid: i32) {
        let now = self.tick_rate.server_ticks as i64;
        if let Some(p) = self.players.get_mut(&eid) {
            p.pending.acted = now;
        }
    }
}

impl TenantRuntime {
    /// Keep a player where they are, or let them go.
    pub(crate) fn root(&self, g: &mut TenantInner, eid: i32, on: bool) {
        if g.players.get(&eid).is_none_or(|p| p.rooted == on) {
            return;
        }
        if on {
            self.stop_riding(g, eid);
        }
        let Some(p) = g.players.get_mut(&eid) else { return };
        p.rooted = on;
        p.vitals.fall_distance = 0.0;
        p.moves.settle();
        let _ = p.tx.try_send(p.abilities(self.compression()));
    }

    /// Names in the list of players, after ranks changed.
    pub(crate) fn refresh_names(&self, g: &TenantInner) {
        let names: Vec<_> = g.players.values().map(|p| (p.uuid, self.decorated_name(p))).collect();
        let packet = atomic_protocol::packets::encode_player_info_names(&names, self.compression);
        for p in g.players.values() {
            let _ = p.tx.try_send(packet.clone());
        }
    }

    /// `ServerEntity.sendChanges` of every player, once per tick.
    pub(crate) fn sync_players(&self, g: &mut TenantInner) {
        let comp = self.compression();
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let watched = g.players.values().any(|o| o.tracks(eid));
            let Some(p) = g.players.get_mut(&eid) else { continue };
            let mut sent = std::mem::take(&mut p.sent);
            let p = &g.players[&eid];
            let data = player_meta(p);
            // Everyone who sees the player, and everyone but the player.
            let (mut all, mut others): (Vec<Bytes>, Vec<Bytes>) = (Vec::new(), Vec::new());
            let mut lasting: Vec<u8> = Vec::new();
            let first = sent.ticks == 0;
            let now = now_of(p);
            if first || !watched {
                sent.moves.rest_at(&now);
            }
            if first {
                sent.moves.data = data;
            }
            let dirty = data != sent.moves.data;
            if watched && (sent.ticks % 2 == 0 || dirty) {
                others.extend(move_packets(eid, &mut sent.moves, &now, sent.ticks % 60 == 0, p.riding_vehicle.is_some(), comp));
            }
            if dirty {
                let old = sent.moves.data;
                all.extend(data_packet(p, data.entries().iter().enumerate().filter(|(k, e)| old.entries().get(*k) != Some(*e)).map(|(_, e)| e), comp));
                sent.moves.data = data;
            }
            let mut max_health_changed = false;
            let worn = equipment::of_player(p);
            let key = attribute_key(p);
            if key != sent.attr_key || worn != sent.equipment {
                let list = synced_attributes(p);
                let mut gone = Vec::new();
                let mut diff: Vec<AttrOverride> = list.iter().filter(|o| at::get(&sent.attributes, o.attr) != Some(o)).cloned().collect();
                for o in &sent.attributes {
                    if at::get(&list, o.attr).is_none() {
                        // Once there, an attribute stays, if only with its default.
                        gone.push(o.attr);
                        diff.push(AttrOverride { attr: o.attr, base: None, modifiers: Vec::new() });
                    }
                }
                if !diff.is_empty() {
                    all.push(at::encode_attributes(eid, AttrHolder::Player, &diff, comp));
                }
                max_health_changed = diff.iter().any(|o| o.attr == attr::MAX_HEALTH);
                sent.attributes = list;
                sent.attr_key = key;
                for a in gone {
                    at::get_mut(&mut sent.attributes, a);
                    lasting.push(a);
                }
            }
            let mut sounds: Vec<String> = Vec::new();
            let mut dressed: Vec<bool> = Vec::new();
            if worn != sent.equipment {
                let old = sent.equipment;
                let mut changed: Vec<usize> = (0..6).filter(|k| worn[*k] != old[*k]).collect();
                if !first && p.gamemode != 3 {
                    let new = |k: &&usize| (worn[**k].item_id, worn[**k].enchant_bits) != (old[**k].item_id, old[**k].enchant_bits);
                    let equips = |k: &usize| super::traits::has(&worn[*k], "equippable");
                    dressed.extend(changed.iter().filter(new).filter(|k| **k > 1).map(|k| !worn[*k].is_empty() && equips(k)));
                    sounds.extend(changed.iter().filter(new).filter_map(|k| equipment::equip_sound(&worn[*k], *k)));
                }
                if worn[0] != old[0] && worn[1] != old[1] && worn[0] == old[1] && worn[1] == old[0] {
                    // handleHandSwap
                    others.push(encode_entity_event(eid, 55, comp));
                    changed.retain(|k| *k > 1);
                }
                if watched && !changed.is_empty() {
                    let l: Vec<(u8, ItemStack)> = changed.iter().map(|k| (*k as u8, worn[*k])).collect();
                    others.push(encode_equipment(eid, &l, comp));
                }
                sent.equipment = worn;
            }
            sent.ticks = sent.ticks.wrapping_add(1).max(1);
            let (dim, at) = (p.dimension, (p.x, p.y, p.z));
            for o in g.players.values().filter(|o| o.entity_id == eid || o.tracks(eid)) {
                let mine = others.iter().filter(|_| o.entity_id != eid);
                for b in mine.chain(&all) {
                    let _ = o.tx.try_send(b.clone());
                }
            }
            if let Some(p) = g.players.get_mut(&eid) {
                p.sent = sent;
                for a in lasting {
                    at::get_mut(&mut p.attributes, a);
                }
                if max_health_changed {
                    p.vitals.sent_health.1 = -1;
                }
            }
            for s in sounds {
                g.play_sound(dim, at, &s, 7, 1.0, 1.0, None, comp);
            }
            for on in dressed {
                g.game_event(dim, if on { Event::Equip } else { Event::Unequip }, at.into(), eid, 0);
            }
        }
    }

    /// `ServerGamePacketListenerImpl.tick`: acknowledge block changes.
    pub(crate) fn send_acks(&self, g: &mut TenantInner) {
        for p in g.players.values_mut() {
            if p.pending.ack >= 0 {
                let _ = p.tx.try_send(encode_block_changed_ack(p.pending.ack, self.compression()));
                p.pending.ack = -1;
            }
        }
    }

    /// `ackBlockChangesUpTo(sequence)`.
    pub fn ack_block_changes(&self, eid: i32, sequence: i32) {
        if let Some(p) = self.inner.lock().players.get_mut(&eid) {
            p.pending.ack = p.pending.ack.max(sequence);
        }
    }

    /// `ServerPlayer.setGameMode`; false when it already has that mode.
    pub(crate) fn set_gamemode(&self, g: &mut TenantInner, eid: i32, mode: u8) -> bool {
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid).filter(|p| p.gamemode != mode) else { return false };
        p.prev_gamemode = p.gamemode as i8;
        p.gamemode = mode;
        p.flying = mode == 3 || p.flying && mode == 1;
        let abilities = p.abilities(comp);
        let _ = p.tx.try_send(abilities.clone());
        let info = encode_player_info_gamemode(p.uuid, mode, comp);
        for o in g.players.values() {
            let _ = o.tx.try_send(info.clone());
        }
        let _ = g.players[&eid].tx.try_send(encode_game_event(3, mode as f32, comp));
        if mode == 3 {
            self.stop_riding(g, eid);
        } else {
            self.set_camera(g, eid, None);
        }
        let _ = g.players[&eid].tx.try_send(abilities);
        true
    }

    /// Begin or stop to fly. `false` if their game mode does not let them.
    pub(crate) fn fly(&self, g: &mut TenantInner, eid: i32, on: bool) -> bool {
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid).filter(|p| p.gamemode == 1 || p.gamemode == 3 && on) else { return false };
        p.flying = on;
        let _ = p.tx.try_send(p.abilities(comp));
        true
    }

    /// `handleAnimate` / `LivingEntity.swing`
    pub fn handle_swing(&self, eid: i32, off_hand: bool) {
        let g = &mut *self.inner.lock();
        self.swing(g, eid, off_hand as u8, false);
        if !off_hand {
            self.clicks_at_nothing(g, eid);
        }
    }

    /// The client only swings the arm when the attack button hits nothing, so plugins hear of such a click from here.
    /// It swings for everything else, too: digging, hitting, throwing, and much of what the use button does.
    fn clicks_at_nothing(&self, g: &mut TenantInner, eid: i32) {
        if !crate::plugins::listens(g, EventKind::LeftClick, Phase::Before) {
            return;
        }
        let now = g.tick_rate.server_ticks as i64;
        let Some(p) = g.players.get(&eid) else { return };
        if p.gamemode == 3 || p.vitals.is_dead || now - p.pending.acted <= 1 || p.dig.destroying.is_some() {
            return;
        }
        let (dim, (from, to)) = (p.dimension, p.sight(super::living::player_attribute(p, "block_interaction_range")));
        let w = g.world_for_mut(dim);
        if atomic_world::physics::clip_outline(w, from, to, atomic_world::physics::ClipFluid::None).is_none() {
            self.may_click(g, eid, None);
        }
    }

    /// `LivingEntity.swing`; with `own` the player sees it too.
    pub(crate) fn swing(&self, g: &mut TenantInner, eid: i32, hand: u8, own: bool) {
        let now = g.tick_rate.server_ticks as i64;
        let age = g.meta.world_age.max(0) as u64;
        let Some(p) = g.players.get_mut(&eid) else { return };
        let fx = &p.vitals.effects;
        let haste = fx.level(effect_id::HASTE).max(fx.level(effect_id::CONDUIT_POWER)) as i64;
        let duration = match (haste, fx.level(effect_id::MINING_FATIGUE) as i64) {
            (0, 0) => 6,
            (0, f) => 6 + f * 2,
            (h, _) => 6 - h,
        };
        p.last_attack_tick = age;
        let time = now - p.pending.swing;
        if time < duration && time < duration / 2 {
            return;
        }
        p.pending.swing = now;
        let pkt = build_packet(play_cb::ANIMATE, self.compression(), |w| {
            w.write_varint(eid);
            w.write_u8(if hand == 1 { 3 } else { 0 });
        });
        for (id, o) in &g.players {
            if o.tracks(eid) || own && *id == eid {
                let _ = o.tx.try_send(pkt.clone());
            }
        }
    }

    /// `ServerboundPingRequestPacket`
    pub fn handle_ping_request(&self, eid: i32, time: i64) {
        if let Some(p) = self.inner.lock().players.get(&eid) {
            let _ = p.tx.try_send(build_packet(play_cb::PONG_RESPONSE, self.compression(), |w| w.write_i64(time)));
        }
    }

    /// The game mode switcher (`ServerboundChangeGameModePacket`).
    pub fn handle_change_gamemode(&self, eid: i32, mode: i32) {
        let g = &mut *self.inner.lock();
        if (0..4).contains(&mode) && g.allows(eid, crate::permissions::GAME_MASTER) {
            self.set_gamemode(g, eid, mode as u8);
        }
    }

    /// `ServerboundPlayerAbilitiesPacket`
    pub fn handle_abilities(&self, eid: i32, flying: bool) {
        if let Some(p) = self.inner.lock().players.get_mut(&eid) {
            p.flying = flying && matches!(p.gamemode, 1 | 3);
        }
    }

    /// `ServerPlayer.updateOptions`
    pub fn handle_client_info(&self, eid: i32, info: ClientInfo, view_distance: i32) {
        let g = &mut *self.inner.lock();
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid) else { return };
        let hat = p.client.hat();
        p.client = ClientInfo { address: p.client.address, ..info };
        let uuid = p.uuid;
        p.wanted_view = view_distance;
        self.fit_view(g, eid);
        if hat != info.hat() {
            let pkt = encode_player_info_hat(uuid, info.hat(), comp);
            for o in g.players.values() {
                let _ = o.tx.try_send(pkt.clone());
            }
        }
    }

    /// Show a player as much as the client asks for and the world allows.
    pub(crate) fn fit_view(&self, g: &mut TenantInner, eid: i32) {
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return };
        let max = g.view_distance(dim).max(2);
        let Some(p) = g.players.get_mut(&eid) else { return };
        let vd = p.wanted_view.clamp(2, max);
        if vd != p.view_distance {
            p.view_distance = vd;
            let _ = p.tx.try_send(encode_set_render_distance(vd, self.compression()));
            self.update_view(g, eid);
        }
    }

    /// `ServerCommonPacketListenerImpl.keepConnectionAlive`
    pub(crate) fn keep_alive(&self, g: &mut TenantInner, id: i64) {
        let comp = self.compression();
        let pkt = encode_keep_alive_cb(id, comp);
        for p in g.players.values_mut() {
            match p.ping.pending {
                Some((_, at)) if at.elapsed() > Duration::from_secs(30) => {
                    let _ = p.tx.try_send(encode_play_disconnect("Timed out", comp));
                    p.tx.close();
                }
                Some(_) => {}
                None => {
                    p.ping.pending = Some((id, Instant::now()));
                    let _ = p.tx.try_send(pkt.clone());
                }
            }
        }
    }

    /// Those who have done nothing for longer than `/setidletimeout` says have to go.
    pub(crate) fn kick_idle(&self, g: &mut TenantInner) {
        let most = Duration::from_secs(g.state.idle_timeout as u64 * 60);
        for p in g.players.values_mut().filter(|p| !p.won && p.last_action.elapsed() > most) {
            p.last_action = Instant::now();
            self.disconnect_player(p, &atomic_protocol::text::Text::tr("multiplayer.disconnect.idling", vec![]));
        }
    }

    /// `ServerPlayer.resetLastActionTime`
    pub fn did_something(&self, eid: i32) {
        if let Some(p) = self.inner.lock().players.get_mut(&eid) {
            p.last_action = Instant::now();
        }
    }

    pub fn handle_keep_alive(&self, eid: i32, id: i64) {
        if let Some(p) = self.inner.lock().players.get_mut(&eid) {
            if let Some((_, at)) = p.ping.pending.filter(|(i, _)| *i == id) {
                p.ping = Ping { ms: (p.ping.ms * 3 + at.elapsed().as_millis() as i32) / 4, pending: None };
            }
        }
    }

    /// `PlayerList.tick`: latencies for the player list.
    pub(crate) fn send_latencies(&self, g: &TenantInner) {
        let l: Vec<_> = g.players.values().map(|p| (p.uuid, p.ping.ms)).collect();
        let pkt = encode_player_info_latency(&l, self.compression());
        for p in g.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
    }
}

/// Particles of the visible effects (`MobEffect.createParticleOptions`).
pub fn write_effect_particles(w: &mut PacketWriter, e: &ActiveEffects) {
    let shown: Vec<_> = e.list.iter().filter(|e| e.flags & effect_flag::VISIBLE != 0).collect();
    w.write_varint(shown.len() as i32);
    for e in shown {
        let def = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == e.effect_id);
        let particle = match def.map_or("", |d| d.name) {
            "trial_omen" => "trial_omen",
            "raid_omen" => "raid_omen",
            "wind_charged" => "small_gust",
            "weaving" => "item_cobweb",
            "oozing" => "item_slime",
            "infested" => "infested",
            _ => "entity_effect",
        };
        w.write_varint(super::cmd_admin::particle_id(particle).unwrap_or(0));
        if particle == "entity_effect" {
            let alpha = if e.flags & effect_flag::AMBIENT != 0 { 38u32 } else { 255 };
            w.write_i32((alpha << 24 | def.map_or(0, |d| d.color & 0xFF_FFFF)) as i32);
        }
    }
}

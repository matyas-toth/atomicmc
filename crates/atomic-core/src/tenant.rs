//! Isolated per-tenant runtime state (only resident in RAM while tenant is HOT).
//!
//! When a tenant hibernates (0 players), this entire struct is flushed to `AtomicStore`
//! and dropped -> 0 bytes RAM, 0 CPU.

use crate::panel::{now_epoch, AccessLists, ConsoleLine, TenantSettings};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_protocol::PIG_ENTITY_TYPE_ID;
use atomic_storage::{PersistedPlayerState, PersistedTenantMeta};
use atomic_world::blocks;
use atomic_world::generator::{spawn_y, surface_height};
use atomic_world::overlay::{
    encode_chunk_from_snapshot, ChunkOverlaySnapshot, SharedChunkWireCache, TenantWorld,
};
use atomic_world::section::SectionInterner;
use atomic_world::ChunkPos;
use bytes::Bytes;
use parking_lot::Mutex;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

pub struct ConnectedPlayer {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub username: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub held_slot: u8,
    pub gamemode: u8,
    pub view_distance: i32,
    pub center_chunk: ChunkPos,
    pub loaded_chunks: FxHashSet<ChunkPos>,
    pub tx: mpsc::Sender<Bytes>,
}

/// Lightweight ambient entity simulated inside each active tenant (isolated entity ID space).
pub struct WorldMob {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub entity_type: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub vx: f64,
    pub vz: f64,
    pub move_timer: u16,
}

pub struct TenantInner {
    pub meta: PersistedTenantMeta,
    pub settings: TenantSettings,
    pub access: AccessLists,
    pub world: TenantWorld,
    pub players: FxHashMap<i32, ConnectedPlayer>,
    pub offline_players: FxHashMap<Uuid, PersistedPlayerState>,
    pub mobs: Vec<WorldMob>,
    pub console_logs: VecDeque<ConsoleLine>,
    pub empty_since_tick: Option<u64>,
    pub last_flush_tick: u64,
}

impl TenantInner {
    pub fn push_log(&mut self, level: &str, text: impl Into<String>) {
        if self.console_logs.len() >= 250 {
            self.console_logs.pop_front();
        }
        self.console_logs.push_back(ConsoleLine {
            ts: now_epoch(),
            level: level.to_string(),
            text: text.into(),
        });
    }
}

pub struct TenantRuntime {
    pub tenant_hash: u64,
    pub host: String,
    pub compression: Option<usize>,
    pub next_entity_id: AtomicI32,
    pub online_count: AtomicU32,
    pub last_active_tick: AtomicU64,
    /// Set true when explicitly woken via Control Plane API so an empty pre-warmed server
    /// stays Hot until explicitly hibernated or until players join and leave.
    pub pinned_hot: AtomicBool,
    pub inner: Mutex<TenantInner>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerSnapshot {
    pub entity_id: i32,
    pub uuid: String,
    pub username: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub gamemode: u8,
    pub held_slot: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantSummary {
    pub host: String,
    pub state: &'static str, // "hot" | "frozen"
    pub pinned_hot: bool,
    pub seed: String,
    pub gamemode: u8,
    pub max_players: u16,
    pub online_players: usize,
    pub world_age: i64,
    pub time_of_day: i64,
    pub motd: String,
    pub modified_chunks: usize,
    pub total_mutations: u64,
    pub est_ram_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantDetail {
    pub summary: TenantSummary,
    pub players: Vec<PlayerSnapshot>,
    pub offline_players_count: usize,
    pub mobs_count: usize,
    pub scheduled_ticks: usize,
}

/// Lock-free join plan returned by `add_player()` so chunk encoding NEVER blocks `tenant.inner.lock()`
/// or the 20 TPS tick loop!
pub struct PlayerJoinPlan {
    pub entity_id: i32,
    pub seed: u64,
    pub header_packets: Vec<Bytes>,
    pub spawn_sync_packet: Bytes,
    pub core_chunks: Vec<(ChunkPos, ChunkOverlaySnapshot)>,
    pub outer_chunks: Vec<(ChunkPos, ChunkOverlaySnapshot)>,
}

impl TenantRuntime {
    pub fn new(
        tenant_hash: u64,
        meta: PersistedTenantMeta,
        settings: TenantSettings,
        access: AccessLists,
        deltas: &[(BlockPos, u16)],
        offline_players: FxHashMap<Uuid, PersistedPlayerState>,
        compression: Option<usize>,
        current_tick: u64,
        spawn_ambient_mobs: bool,
    ) -> Arc<Self> {
        let mut world = TenantWorld::new(meta.seed);
        world.load_deltas(deltas);

        let mut mobs = Vec::new();
        if spawn_ambient_mobs && settings.ambient_mobs {
            // 2 lightweight wandering pigs near spawn so each active world has live ticked entities!
            for i in 0..2i32 {
                let mx = (i * 6 - 3) as f64 + 0.5;
                let mz = 4.5;
                let my = (surface_height(meta.seed, mx as i32, mz as i32) + 1) as f64;
                mobs.push(WorldMob {
                    entity_id: 1 + i,
                    uuid: Uuid::new_v3(&Uuid::NAMESPACE_OID, format!("{tenant_hash}:mob:{i}").as_bytes()),
                    entity_type: PIG_ENTITY_TYPE_ID,
                    x: mx,
                    y: my,
                    z: mz,
                    yaw: 0.0,
                    vx: 0.0,
                    vz: 0.0,
                    move_timer: (20 + i * 17) as u16,
                });
            }
        }

        let host = meta.host.clone();
        let mut console_logs = VecDeque::with_capacity(64);
        console_logs.push_back(ConsoleLine {
            ts: now_epoch(),
            level: "INFO".into(),
            text: format!(
                "World {} woke from storage ({} persisted block deltas, seed={})",
                host,
                deltas.len(),
                meta.seed
            ),
        });
        Arc::new(Self {
            tenant_hash,
            host,
            compression,
            next_entity_id: AtomicI32::new(10),
            online_count: AtomicU32::new(0),
            last_active_tick: AtomicU64::new(current_tick),
            pinned_hot: AtomicBool::new(false),
            inner: Mutex::new(TenantInner {
                meta,
                settings,
                access,
                world,
                players: FxHashMap::default(),
                offline_players,
                mobs,
                console_logs,
                empty_since_tick: None,
                last_flush_tick: current_tick,
            }),
        })
    }

    pub fn online_players(&self) -> usize {
        self.online_count.load(Ordering::Relaxed) as usize
    }

    /// Add a newly configured player into this isolated tenant (< 30us lock hold; ZERO chunk encoding under lock!).
    pub fn add_player(
        &self,
        uuid: Uuid,
        username: String,
        requested_vd: i32,
        max_vd: i32,
        tx: mpsc::Sender<Bytes>,
        game_event_start_chunks: Bytes,
    ) -> Result<PlayerJoinPlan, &'static str> {
        let mut guard = self.inner.lock();
        if guard.players.len() >= guard.meta.max_players as usize {
            return Err("Server is full");
        }
        // Enforce per-tenant Ban List & Whitelist!
        let uname_lower = username.to_ascii_lowercase();
        if guard
            .access
            .banned
            .iter()
            .any(|b| b.name.eq_ignore_ascii_case(&uname_lower))
        {
            return Err("You are banned from this server");
        }
        if guard.settings.whitelist_enabled {
            let allowed = guard
                .access
                .whitelist
                .iter()
                .any(|w| w.name.eq_ignore_ascii_case(&uname_lower))
                || guard
                    .access
                    .ops
                    .iter()
                    .any(|o| o.name.eq_ignore_ascii_case(&uname_lower));
            if !allowed {
                return Err("You are not whitelisted on this server");
            }
        }

        let entity_id = self.next_entity_id.fetch_add(1, Ordering::Relaxed);
        let eff_max_vd = max_vd.min(guard.settings.view_distance.max(2));
        let vd = requested_vd.clamp(2, eff_max_vd);
        let seed = guard.meta.seed;

        let (x, y, z, yaw, pitch, held_slot, gamemode) =
            if let Some(saved) = guard.offline_players.get(&uuid).copied() {
                (
                    saved.x,
                    saved.y,
                    saved.z,
                    saved.yaw,
                    saved.pitch,
                    saved.held_slot,
                    saved.gamemode,
                )
            } else {
                let sy = spawn_y(seed, 0, 0) as f64;
                (0.5, sy, 0.5, 0.0, 0.0, 0, guard.meta.gamemode)
            };

        let center = ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
        let comp = self.compression;

        let mut header_packets: Vec<Bytes> = Vec::with_capacity(16);
        header_packets.push(encode_login_play(
            entity_id,
            guard.meta.max_players as i32,
            vd,
            vd,
            seed as i64,
            gamemode,
            comp,
        ));
        let ab_flags = if gamemode == 1 { 0x0D } else { 0x00 };
        header_packets.push(encode_player_abilities(ab_flags, 0.05, 0.1, comp));
        header_packets.push(encode_set_held_slot(held_slot as i8, comp));
        header_packets.push(encode_default_spawn_position(
            BlockPos::new(0, spawn_y(seed, 0, 0), 0),
            0.0,
            comp,
        ));
        header_packets.push(encode_update_time(
            guard.meta.world_age,
            guard.meta.time_of_day,
            true,
            comp,
        ));
        header_packets.push(game_event_start_chunks);
        header_packets.push(encode_set_center_chunk(center.x, center.z, comp));
        header_packets.push(encode_set_render_distance(vd, comp));

        // Tab list: send existing players in THIS tenant + self
        let mut tab_entries: Vec<(Uuid, String, u8)> = guard
            .players
            .values()
            .map(|p| (p.uuid, p.username.clone(), p.gamemode))
            .collect();
        tab_entries.push((uuid, username.clone(), gamemode));
        let tab_refs: Vec<(Uuid, &str, u8)> = tab_entries
            .iter()
            .map(|(u, n, g)| (*u, n.as_str(), *g))
            .collect();
        header_packets.push(encode_player_info_add(&tab_refs, comp));

        // Spawn existing players in THIS tenant for the newcomer
        for other in guard.players.values() {
            header_packets.push(encode_spawn_player(
                other.entity_id,
                other.uuid,
                other.x,
                other.y,
                other.z,
                other.yaw,
                other.pitch,
                comp,
            ));
        }

        // Spawn tenant's ambient mobs
        for mob in &guard.mobs {
            header_packets.push(encode_spawn_entity(
                mob.entity_id,
                mob.uuid,
                mob.entity_type,
                mob.x,
                mob.y,
                mob.z,
                mob.yaw,
                0.0,
                comp,
            ));
        }

        // Partition chunks into Phase-1 Core (3x3 = 9 chunks for <5ms playable cold-start!)
        // and Phase-2 Outer Ring (streamed asynchronously in background).
        let mut chunk_coords = Vec::with_capacity(((2 * vd + 1) * (2 * vd + 1)) as usize);
        for dz in -vd..=vd {
            for dx in -vd..=vd {
                chunk_coords.push((
                    dx * dx + dz * dz,
                    dx.abs().max(dz.abs()),
                    ChunkPos::new(center.x + dx, center.z + dz),
                ));
            }
        }
        chunk_coords.sort_unstable_by_key(|(d2, _, _)| *d2);

        let mut core_chunks = Vec::with_capacity(9);
        let mut outer_chunks = Vec::with_capacity(chunk_coords.len().saturating_sub(9));
        let mut loaded_chunks = FxHashSet::default();
        loaded_chunks.reserve(chunk_coords.len());

        for (_, chebyshev, cpos) in chunk_coords {
            let snap = guard.world.snapshot_chunk_overlay(cpos);
            loaded_chunks.insert(cpos);
            if chebyshev <= 1 {
                core_chunks.push((cpos, snap));
            } else {
                outer_chunks.push((cpos, snap));
            }
        }

        let spawn_sync_packet = encode_sync_player_position(1, x, y, z, yaw, pitch, comp);

        // Broadcast join to OTHER players inside THIS tenant ONLY
        let join_info = encode_player_info_add(&[(uuid, username.as_str(), gamemode)], comp);
        let spawn_new = encode_spawn_player(entity_id, uuid, x, y, z, yaw, pitch, comp);
        let join_msg =
            encode_system_chat(&format!("{username} joined {}", guard.meta.host), false, comp);
        for other in guard.players.values() {
            let _ = other.tx.try_send(join_info.clone());
            let _ = other.tx.try_send(spawn_new.clone());
            let _ = other.tx.try_send(join_msg.clone());
        }

        guard.push_log("INFO", format!("{username} joined the game (entity #{entity_id})"));
        guard.players.insert(
            entity_id,
            ConnectedPlayer {
                entity_id,
                uuid,
                username,
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground: true,
                held_slot,
                gamemode,
                view_distance: vd,
                center_chunk: center,
                loaded_chunks,
                tx,
            },
        );
        guard.empty_since_tick = None;
        self.pinned_hot.store(false, Ordering::Relaxed);
        self.online_count
            .store(guard.players.len() as u32, Ordering::Relaxed);

        Ok(PlayerJoinPlan {
            entity_id,
            seed,
            header_packets,
            spawn_sync_packet,
            core_chunks,
            outer_chunks,
        })
    }

    /// Remove a player, returning their persisted state so the caller saves it to `AtomicStore`.
    pub fn remove_player(&self, entity_id: i32, current_tick: u64) -> Option<PersistedPlayerState> {
        let mut guard = self.inner.lock();
        let removed = guard.players.remove(&entity_id)?;
        let saved = PersistedPlayerState {
            uuid: removed.uuid,
            x: removed.x,
            y: removed.y,
            z: removed.z,
            yaw: removed.yaw,
            pitch: removed.pitch,
            held_slot: removed.held_slot,
            gamemode: removed.gamemode,
        };
        guard.offline_players.insert(removed.uuid, saved);

        let comp = self.compression;
        let rm_ent = encode_remove_entities(&[entity_id], comp);
        let rm_info = encode_player_info_remove(&[removed.uuid], comp);
        let leave_msg = encode_system_chat(&format!("{} left the game", removed.username), false, comp);
        for other in guard.players.values() {
            let _ = other.tx.try_send(rm_ent.clone());
            let _ = other.tx.try_send(rm_info.clone());
            let _ = other.tx.try_send(leave_msg.clone());
        }

        guard.push_log("INFO", format!("{} left the game", removed.username));
        let count = guard.players.len() as u32;
        self.online_count.store(count, Ordering::Relaxed);
        if count == 0 {
            guard.empty_since_tick = Some(current_tick);
        }
        Some(saved)
    }

    /// Handle player movement & dynamic chunk streaming across chunk borders.
    pub fn handle_move(
        &self,
        entity_id: i32,
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        yaw: Option<f32>,
        pitch: Option<f32>,
        on_ground: bool,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) {
        let mut guard = self.inner.lock();
        let comp = self.compression;

        let (nx, ny, nz, nyaw, npitch, moved_chunk, new_center, vd, tx_opt) = {
            let Some(p) = guard.players.get_mut(&entity_id) else {
                return;
            };
            if let Some(vx) = x {
                p.x = vx;
            }
            if let Some(vy) = y {
                p.y = vy;
            }
            if let Some(vz) = z {
                p.z = vz;
            }
            if let Some(vyaw) = yaw {
                p.yaw = vyaw;
            }
            if let Some(vpitch) = pitch {
                p.pitch = vpitch;
            }
            p.on_ground = on_ground;
            let nc = ChunkPos::from_block(p.x.floor() as i32, p.z.floor() as i32);
            let changed = nc != p.center_chunk;
            if changed {
                p.center_chunk = nc;
            }
            (p.x, p.y, p.z, p.yaw, p.pitch, changed, nc, p.view_distance, p.tx.clone())
        };

        // Broadcast movement to OTHER players in THIS tenant ONLY
        if guard.players.len() > 1 {
            let tp_pkt = encode_teleport_entity(entity_id, nx, ny, nz, nyaw, npitch, on_ground, comp);
            let head_pkt = encode_rotate_head(entity_id, nyaw, comp);
            for (&other_id, other) in &guard.players {
                if other_id != entity_id {
                    let _ = other.tx.try_send(tp_pkt.clone());
                    let _ = other.tx.try_send(head_pkt.clone());
                }
            }
        }

        // Dynamic demand-driven chunk streaming & unloading when crossing chunk borders (encoded OFF-LOCK!)
        let mut pending_stream: Option<(u64, mpsc::Sender<Bytes>, Vec<(ChunkPos, ChunkOverlaySnapshot)>)> = None;
        if moved_chunk {
            let _ = tx_opt.try_send(encode_set_center_chunk(new_center.x, new_center.z, comp));
            let mut desired = FxHashSet::default();
            for dz in -vd..=vd {
                for dx in -vd..=vd {
                    desired.insert(ChunkPos::new(new_center.x + dx, new_center.z + dz));
                }
            }
            let (to_load, to_unload) = {
                let Some(p) = guard.players.get_mut(&entity_id) else {
                    return;
                };
                let to_load: Vec<ChunkPos> = desired.difference(&p.loaded_chunks).copied().collect();
                let to_unload: Vec<ChunkPos> = p.loaded_chunks.difference(&desired).copied().collect();
                for c in &to_unload {
                    p.loaded_chunks.remove(c);
                }
                for c in &to_load {
                    p.loaded_chunks.insert(*c);
                }
                (to_load, to_unload)
            };

            for c in to_unload {
                let _ = tx_opt.try_send(encode_unload_chunk(c.x, c.z, comp));
            }
            if !to_load.is_empty() {
                let snaps = to_load
                    .into_iter()
                    .map(|c| (c, guard.world.snapshot_chunk_overlay(c)))
                    .collect();
                pending_stream = Some((guard.meta.seed, tx_opt, snaps));
            }
        }
        drop(guard);

        if let Some((seed, tx, snaps)) = pending_stream {
            let _ = tx.try_send(encode_chunk_batch_start(comp));
            let count = snaps.len() as i32;
            for (cpos, snap) in &snaps {
                let pkt = encode_chunk_from_snapshot(seed, *cpos, snap, comp, interner, wire_cache);
                let _ = tx.try_send(pkt);
            }
            let _ = tx.try_send(encode_chunk_batch_finished(count, comp));
        }
    }

    pub fn handle_dig(
        &self,
        entity_id: i32,
        action: &PlayerActionPacket,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let (gamemode, tx) = match guard.players.get(&entity_id) {
            Some(p) => (p.gamemode, p.tx.clone()),
            None => return,
        };

        // Creative breaks on status 0 (StartDig), Survival breaks on status 2 (FinishDig)
        let should_break = (action.status == 0 && gamemode == 1) || action.status == 2;
        if should_break {
            let cur = guard.world.get_block(action.location);
            if blocks::is_breakable(cur)
                && guard
                    .world
                    .set_block(action.location, blocks::AIR, current_tick, interner)
                    .is_some()
            {
                let upd = encode_block_update(action.location, blocks::AIR as i32, comp);
                for p in guard.players.values() {
                    let _ = p.tx.try_send(upd.clone());
                }
            }
        }
        let _ = tx.try_send(encode_block_changed_ack(action.sequence, comp));
    }

    pub fn handle_place_block(
        &self,
        entity_id: i32,
        pkt: &UseItemOnPacket,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let (held_slot, tx) = match guard.players.get(&entity_id) {
            Some(p) => (p.held_slot, p.tx.clone()),
            None => return,
        };

        let target = pkt.location.offset_face(pkt.face);
        let block_id = blocks::block_from_hotbar_slot(held_slot);
        if guard
            .world
            .set_block(target, block_id, current_tick, interner)
            .is_some()
        {
            let upd = encode_block_update(target, block_id as i32, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(upd.clone());
            }
        }
        let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
    }

    pub fn handle_set_held_slot(&self, entity_id: i32, slot: u8) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.held_slot = slot % 9;
        }
    }

    /// Tenant-isolated chat broadcast (NEVER leaks to other tenants!).
    pub fn handle_chat(&self, entity_id: i32, msg: &str) {
        let mut guard = self.inner.lock();
        let Some(username) = guard.players.get(&entity_id).map(|p| p.username.clone()) else {
            return;
        };
        let formatted = format!("<{username}> {msg}");
        guard.push_log("CHAT", formatted.clone());
        let pkt = encode_system_chat(&formatted, false, self.compression);
        for p in guard.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    /// Tenant-scoped server commands (`/tp`, `/gamemode`, `/time`, `/seed`, `/setblock`, `/getblock`, `/who`).
    pub fn handle_command(
        &self,
        entity_id: i32,
        cmd_line: &str,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let parts: Vec<&str> = cmd_line.trim().split_whitespace().collect();
        if parts.is_empty() {
            return;
        }
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some(tx) = guard.players.get(&entity_id).map(|p| p.tx.clone()) else {
            return;
        };

        match parts[0] {
            "seed" => {
                let txt = format!("Seed [{}]: {}", guard.meta.host, guard.meta.seed);
                let _ = tx.try_send(encode_system_chat(&txt, false, comp));
            }
            "who" => {
                let names: Vec<&str> = guard.players.values().map(|p| p.username.as_str()).collect();
                let txt = format!(
                    "Tenant {} ({}/{}): {}",
                    guard.meta.host,
                    names.len(),
                    guard.meta.max_players,
                    names.join(", ")
                );
                let _ = tx.try_send(encode_system_chat(&txt, false, comp));
            }
            "getblock" if parts.len() >= 4 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let st = guard.world.get_block(BlockPos::new(x, y, z));
                    let txt = format!("BLOCK {x} {y} {z} = {st}");
                    let _ = tx.try_send(encode_system_chat(&txt, false, comp));
                }
            }
            "setblock" if parts.len() >= 5 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let st = parts[4]
                        .parse::<u16>()
                        .ok()
                        .or_else(|| blocks::block_from_name(parts[4]));
                    if let Some(block_id) = st {
                        let pos = BlockPos::new(x, y, z);
                        guard.world.set_block(pos, block_id, current_tick, interner);
                        let upd = encode_block_update(pos, block_id as i32, comp);
                        for p in guard.players.values() {
                            let _ = p.tx.try_send(upd.clone());
                        }
                        let _ = tx.try_send(encode_system_chat(
                            &format!("SETBLOCK {x} {y} {z} = {block_id}"),
                            false,
                            comp,
                        ));
                    }
                }
            }
            "gamemode" if parts.len() >= 2 => {
                let gm: Option<u8> = match parts[1] {
                    "0" | "survival" => Some(0),
                    "1" | "creative" => Some(1),
                    "2" | "adventure" => Some(2),
                    "3" | "spectator" => Some(3),
                    _ => None,
                };
                if let Some(g) = gm {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.gamemode = g;
                    }
                    let _ = tx.try_send(encode_game_event(3, g as f32, comp));
                    let ab = if g == 1 { 0x0D } else { 0x00 };
                    let _ = tx.try_send(encode_player_abilities(ab, 0.05, 0.1, comp));
                }
            }
            "time" if parts.len() >= 2 => {
                let new_t = match parts[1] {
                    "day" => Some(1000i64),
                    "noon" => Some(6000),
                    "night" => Some(13000),
                    "midnight" => Some(18000),
                    "set" if parts.len() >= 3 => parts[2].parse::<i64>().ok(),
                    _ => None,
                };
                if let Some(t) = new_t {
                    guard.meta.time_of_day = t;
                    let pkt = encode_update_time(guard.meta.world_age, t, true, comp);
                    for p in guard.players.values() {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                }
            }
            "tp" if parts.len() >= 4 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<f64>(),
                    parts[2].parse::<f64>(),
                    parts[3].parse::<f64>(),
                ) {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.x = x;
                        p.y = y;
                        p.z = z;
                    }
                    let _ = tx.try_send(encode_sync_player_position(2, x, y, z, 0.0, 0.0, comp));
                }
            }
            _ => {
                let _ = tx.try_send(encode_system_chat(
                    "Commands: /seed, /who, /getblock x y z, /setblock x y z block, /gamemode, /time, /tp",
                    false,
                    comp,
                ));
            }
        }
    }

    /// Execute one 50ms simulation tick for this active tenant.
    /// Returns `(should_hibernate, dirty_deltas_to_flush, meta_snapshot_if_flushing)`.
    pub fn tick(
        &self,
        global_tick: u64,
        hibernate_grace_ticks: u64,
        interner: &SectionInterner,
    ) -> (bool, Vec<(BlockPos, u16)>, Option<PersistedTenantMeta>) {
        let mut guard = self.inner.lock();

        if guard.players.is_empty() {
            if self.pinned_hot.load(Ordering::Relaxed) {
                return (false, Vec::new(), None);
            }
            let since = *guard.empty_since_tick.get_or_insert(global_tick);
            if global_tick.saturating_sub(since) >= hibernate_grace_ticks {
                let deltas = guard.world.take_dirty_deltas();
                let meta = guard.meta.clone();
                return (true, deltas, Some(meta));
            }
            return (false, Vec::new(), None);
        }

        // Advance world time (20 TPS)
        guard.meta.world_age += 1;
        guard.meta.time_of_day = (guard.meta.time_of_day + 1) % 24_000;
        let comp = self.compression;

        // Broadcast time every 20 ticks (1/sec)
        if guard.meta.world_age % 20 == 0 {
            let tpkt = encode_update_time(guard.meta.world_age, guard.meta.time_of_day, true, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(tpkt.clone());
            }
        }

        // Broadcast KeepAlive every 200 ticks (10s)
        if global_tick % 200 == (self.tenant_hash % 200) {
            let ka = encode_keep_alive_cb(global_tick as i64, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(ka.clone());
            }
        }

        // Process scheduled block ticks (falling sand/gravel physics)
        if !guard.world.scheduled_ticks.is_empty() {
            let updates = guard.world.process_scheduled_ticks(global_tick, interner);
            for (pos, st) in updates {
                let pkt = encode_block_update(pos, st as i32, comp);
                for p in guard.players.values() {
                    let _ = p.tx.try_send(pkt.clone());
                }
            }
        }

        // Tick ambient mobs (gentle deterministic wandering on real terrain surface)
        if !guard.mobs.is_empty() && (global_tick % 4 == 0) {
            let seed = guard.meta.seed;
            let mut mob_pkts: Vec<Bytes> = Vec::new();
            for mob in &mut guard.mobs {
                if mob.move_timer == 0 {
                    // Pick new gentle heading around spawn
                    let h = (global_tick.wrapping_mul(6364136223846793005) ^ (mob.entity_id as u64))
                        .wrapping_add(seed);
                    let angle = ((h & 0xFF) as f64 / 256.0) * std::f64::consts::TAU;
                    mob.vx = angle.cos() * 0.12;
                    mob.vz = angle.sin() * 0.12;
                    mob.yaw = angle.to_degrees() as f32;
                    mob.move_timer = 15 + ((h >> 8) % 25) as u16;
                } else {
                    mob.move_timer -= 1;
                    let nx = (mob.x + mob.vx).clamp(-24.0, 24.0);
                    let nz = (mob.z + mob.vz).clamp(-24.0, 24.0);
                    let ny = (surface_height(seed, nx.floor() as i32, nz.floor() as i32) + 1) as f64;
                    mob.x = nx;
                    mob.y = ny;
                    mob.z = nz;
                    mob_pkts.push(encode_teleport_entity(
                        mob.entity_id,
                        mob.x,
                        mob.y,
                        mob.z,
                        mob.yaw,
                        0.0,
                        true,
                        comp,
                    ));
                }
            }
            if !mob_pkts.is_empty() {
                for p in guard.players.values() {
                    for pkt in &mob_pkts {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                }
            }
        }

        // Periodic durability flush every 200 ticks (10s) if dirty
        let mut deltas_out = Vec::new();
        let mut meta_out = None;
        if global_tick.saturating_sub(guard.last_flush_tick) >= 200 && !guard.world.dirty_deltas.is_empty() {
            deltas_out = guard.world.take_dirty_deltas();
            meta_out = Some(guard.meta.clone());
            guard.last_flush_tick = global_tick;
        }

        (false, deltas_out, meta_out)
    }

    pub fn estimated_ram_bytes(&self) -> usize {
        let guard = self.inner.lock();
        std::mem::size_of::<Self>()
            + guard.world.estimated_ram_bytes()
            + guard.players.len() * (std::mem::size_of::<ConnectedPlayer>() + 512)
            + guard.mobs.len() * std::mem::size_of::<WorldMob>()
            + guard.offline_players.len() * 72
    }

    pub fn summary(&self) -> TenantSummary {
        let guard = self.inner.lock();
        let est_ram = std::mem::size_of::<Self>()
            + guard.world.estimated_ram_bytes()
            + guard.players.len() * (std::mem::size_of::<ConnectedPlayer>() + 512)
            + guard.mobs.len() * std::mem::size_of::<WorldMob>()
            + guard.offline_players.len() * 72;
        TenantSummary {
            host: guard.meta.host.clone(),
            state: "hot",
            pinned_hot: self.pinned_hot.load(Ordering::Relaxed),
            seed: guard.meta.seed.to_string(),
            gamemode: guard.meta.gamemode,
            max_players: guard.meta.max_players,
            online_players: guard.players.len(),
            world_age: guard.meta.world_age,
            time_of_day: guard.meta.time_of_day,
            motd: guard.meta.motd.clone(),
            modified_chunks: guard.world.chunks.len(),
            total_mutations: guard.world.total_mutations,
            est_ram_bytes: est_ram,
        }
    }

    pub fn detail(&self) -> TenantDetail {
        let guard = self.inner.lock();
        let est_ram = std::mem::size_of::<Self>()
            + guard.world.estimated_ram_bytes()
            + guard.players.len() * (std::mem::size_of::<ConnectedPlayer>() + 512)
            + guard.mobs.len() * std::mem::size_of::<WorldMob>()
            + guard.offline_players.len() * 72;
        let players = guard
            .players
            .values()
            .map(|p| PlayerSnapshot {
                entity_id: p.entity_id,
                uuid: p.uuid.to_string(),
                username: p.username.clone(),
                x: (p.x * 100.0).round() / 100.0,
                y: (p.y * 100.0).round() / 100.0,
                z: (p.z * 100.0).round() / 100.0,
                gamemode: p.gamemode,
                held_slot: p.held_slot,
            })
            .collect();
        TenantDetail {
            summary: TenantSummary {
                host: guard.meta.host.clone(),
                state: "hot",
                pinned_hot: self.pinned_hot.load(Ordering::Relaxed),
                seed: guard.meta.seed.to_string(),
                gamemode: guard.meta.gamemode,
                max_players: guard.meta.max_players,
                online_players: guard.players.len(),
                world_age: guard.meta.world_age,
                time_of_day: guard.meta.time_of_day,
                motd: guard.meta.motd.clone(),
                modified_chunks: guard.world.chunks.len(),
                total_mutations: guard.world.total_mutations,
                est_ram_bytes: est_ram,
            },
            players,
            offline_players_count: guard.offline_players.len(),
            mobs_count: guard.mobs.len(),
            scheduled_ticks: guard.world.scheduled_ticks.len(),
        }
    }

    /// Execute an admin console command from the Control Plane API and return the output string.
    pub fn execute_admin_command(
        &self,
        cmd_line: &str,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> String {
        let trimmed = cmd_line.trim().trim_start_matches('/');
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.is_empty() {
            return "Empty command".into();
        }
        let mut guard = self.inner.lock();
        let comp = self.compression;
        guard.push_log("CMD", format!("/{trimmed}"));

        let output = match parts[0] {
            "say" if parts.len() >= 2 => {
                let msg = format!("[Server] {}", parts[1..].join(" "));
                let pkt = encode_system_chat(&msg, false, comp);
                let n = guard.players.len();
                for p in guard.players.values() {
                    let _ = p.tx.try_send(pkt.clone());
                }
                format!("Broadcast to {n} player(s): {msg}")
            }
            "seed" => format!("Seed: {}", guard.meta.seed),
            "who" | "list" => {
                let names: Vec<&str> = guard.players.values().map(|p| p.username.as_str()).collect();
                format!("{}/{} online: {}", names.len(), guard.meta.max_players, if names.is_empty() { "(none)".into() } else { names.join(", ") })
            }
            "time" if parts.len() >= 2 => {
                let new_t = match parts[1] {
                    "day" => Some(1000i64),
                    "noon" => Some(6000),
                    "sunset" => Some(12000),
                    "night" => Some(13000),
                    "midnight" => Some(18000),
                    "set" if parts.len() >= 3 => parts[2].parse::<i64>().ok(),
                    _ => parts[1].parse::<i64>().ok(),
                };
                if let Some(t) = new_t {
                    guard.meta.time_of_day = t;
                    let pkt = encode_update_time(guard.meta.world_age, t, true, comp);
                    for p in guard.players.values() {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                    format!("Time set to {t}")
                } else {
                    "Usage: time <day|noon|night|midnight|ticks>".into()
                }
            }
            "getblock" if parts.len() >= 4 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let st = guard.world.get_block(BlockPos::new(x, y, z));
                    format!("({x}, {y}, {z}) = state_id {st}")
                } else {
                    "Usage: getblock <x> <y> <z>".into()
                }
            }
            "setblock" if parts.len() >= 5 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let st = parts[4]
                        .parse::<u16>()
                        .ok()
                        .or_else(|| blocks::block_from_name(parts[4]));
                    if let Some(block_id) = st {
                        let pos = BlockPos::new(x, y, z);
                        guard.world.set_block(pos, block_id, current_tick, interner);
                        let upd = encode_block_update(pos, block_id as i32, comp);
                        for p in guard.players.values() {
                            let _ = p.tx.try_send(upd.clone());
                        }
                        format!("Set ({x}, {y}, {z}) = {} (state {block_id})", parts[4])
                    } else {
                        format!("Unknown block: {}", parts[4])
                    }
                } else {
                    "Usage: setblock <x> <y> <z> <block>".into()
                }
            }
            "gamemode" if parts.len() >= 2 => {
                let gm: Option<u8> = match parts[1] {
                    "0" | "survival" => Some(0),
                    "1" | "creative" => Some(1),
                    "2" | "adventure" => Some(2),
                    "3" | "spectator" => Some(3),
                    _ => None,
                };
                if let Some(g) = gm {
                    guard.meta.gamemode = g;
                    let ge = encode_game_event(3, g as f32, comp);
                    let ab = encode_player_abilities(if g == 1 { 0x0D } else { 0x00 }, 0.05, 0.1, comp);
                    for p in guard.players.values_mut() {
                        p.gamemode = g;
                        let _ = p.tx.try_send(ge.clone());
                        let _ = p.tx.try_send(ab.clone());
                    }
                    format!("Default gamemode set to {g}")
                } else {
                    "Usage: gamemode <survival|creative|adventure|spectator>".into()
                }
            }
            "kick" if parts.len() >= 2 => {
                let target = parts[1];
                let reason = if parts.len() > 2 {
                    parts[2..].join(" ")
                } else {
                    "Kicked by administrator".into()
                };
                let found_id = guard
                    .players
                    .values()
                    .find(|p| p.username.eq_ignore_ascii_case(target))
                    .map(|p| p.entity_id);
                if let Some(eid) = found_id {
                    if let Some(p) = guard.players.remove(&eid) {
                        let disc = encode_play_disconnect(&reason, comp);
                        let _ = p.tx.try_send(disc);
                        self.online_count.store(guard.players.len() as u32, Ordering::Relaxed);
                        format!("Kicked {} ({reason})", p.username)
                    } else {
                        format!("Player {target} not found")
                    }
                } else {
                    format!("Player {target} not online")
                }
            }
            "kickall" => {
                let disc = encode_play_disconnect("Server hibernating", comp);
                let n = guard.players.len();
                for p in guard.players.values() {
                    let _ = p.tx.try_send(disc.clone());
                }
                guard.players.clear();
                self.online_count.store(0, Ordering::Relaxed);
                format!("Disconnected {n} player(s)")
            }
            _ => "Commands: say, list, seed, time, getblock, setblock, gamemode, kick, kickall".into(),
        };
        guard.push_log("INFO", output.clone());
        output
    }

    pub fn console_logs_snapshot(&self) -> Vec<ConsoleLine> {
        self.inner.lock().console_logs.iter().cloned().collect()
    }
}

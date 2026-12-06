//! Isolated per-tenant runtime state (only resident in RAM while tenant is HOT).
//!
//! Full vanilla 1.21.8 survival gameplay:
//! - Multi-dimension CoW worlds (Overworld + lazily allocated Nether & End)
//! - 46-slot player inventories, 2x2 & 3x3 crafting, chests, ticking furnaces
//! - Dropped item entities (`entity_type=69`) + auto-pickup & survival tool-tier loot
//! - Combat (weapon damage, crits, knockback, vanilla armor math, 10-tick i-frames, death/respawn)
//! - Survival vitals (health, hunger, saturation, regen, starvation, fall damage, drowning, lava/fire, food, XP)
//! - Goal-driven Mob AI (passive wander/panic, hostile chase/melee, Creeper fuse/explosion, daylight undead burn)
//! - Real fluids, redstone, pistons, TNT fuses, crops & Nether portals
//! - Exact per-subsystem nanosecond profiling counters
//!
//! When a tenant hibernates (0 players), this entire struct is flushed and dropped -> 0 B RAM, 0 CPU.

use crate::combat::{attack_cooldown_multiplier, knockback_vector, PlayerVitals};
use crate::inventory::{
    handle_slot_click, match_crafting_recipe, BlockEntityState, ChestState, FurnaceState,
    OpenWindow, OpenWindowKind, PlayerInventory,
};
use crate::mob_ai::{
    resolve_mob_ground_y, AiGoal, ArrowProjectile, DroppedItemEntity, MobKind, PrimedTntEntity,
    WorldMob,
};
use crate::panel::{now_epoch, AccessLists, ConsoleLine, TenantSettings};
use crate::survival_persist::{
    build_player_survival_record, hydrate_block_entities, serialize_block_entities,
    SavedPlayerSurvival, TenantSurvivalSave,
};
use atomic_protocol::ids::{damage_type_id, menu_type};
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_protocol::{ARROW_ENTITY_TYPE_ID, ITEM_ENTITY_TYPE_ID, PRIMED_TNT_ENTITY_TYPE_ID};
use atomic_storage::{PersistedPlayerState, PersistedTenantMeta};
use atomic_world::blocks;
use atomic_world::generator::{spawn_y, spawn_y_dim, surface_height};
use atomic_world::overlay::{
    encode_chunk_from_snapshot_dim, ChunkOverlaySnapshot, ScheduledTickKind, SharedChunkWireCache,
    TenantWorld, WorldMutationEvents,
};
use atomic_world::redstone;
use atomic_world::section::SectionInterner;
use atomic_world::{ChunkPos, Dimension};
use bytes::Bytes;
use parking_lot::Mutex;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Debug, Default, Clone, Copy)]
pub struct SubsystemTimings {
    pub fluids_ns: u64,
    pub redstone_ns: u64,
    pub furnaces_ns: u64,
    pub vitals_ns: u64,
    pub mob_ai_ns: u64,
    pub items_ns: u64,
}

pub struct TenantTickResult {
    pub should_hibernate: bool,
    pub dirty_deltas: Vec<(BlockPos, u16)>,
    pub meta_snapshot: Option<PersistedTenantMeta>,
    pub survival_save: Option<TenantSurvivalSave>,
    pub timings: SubsystemTimings,
}

pub struct ConnectedPlayer {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub username: String,
    pub dimension: Dimension,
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
    pub inventory: PlayerInventory,
    pub vitals: PlayerVitals,
    pub open_window: Option<OpenWindow>,
    pub next_window_id: i32,
    pub portal_cooldown: u16,
    pub bed_spawn: Option<(i32, i32, i32)>,
    pub last_attack_tick: u64,
    pub tx: mpsc::Sender<Bytes>,
}

pub struct TenantInner {
    pub meta: PersistedTenantMeta,
    pub settings: TenantSettings,
    pub access: AccessLists,
    pub world: TenantWorld,
    pub nether_world: Option<Box<TenantWorld>>,
    pub end_world: Option<Box<TenantWorld>>,
    pub block_entities: FxHashMap<(Dimension, BlockPos), BlockEntityState>,
    pub players: FxHashMap<i32, ConnectedPlayer>,
    pub offline_players: FxHashMap<Uuid, PersistedPlayerState>,
    pub offline_survival: FxHashMap<Uuid, SavedPlayerSurvival>,
    pub mobs: Vec<WorldMob>,
    pub dropped_items: Vec<DroppedItemEntity>,
    pub primed_tnts: Vec<PrimedTntEntity>,
    pub arrows: Vec<ArrowProjectile>,
    pub console_logs: VecDeque<ConsoleLine>,
    pub empty_since_tick: Option<u64>,
    pub last_flush_tick: u64,
    pub survival_dirty: bool,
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

    pub fn world_for(&self, dim: Dimension) -> Option<&TenantWorld> {
        match dim {
            Dimension::Overworld => Some(&self.world),
            Dimension::TheNether => self.nether_world.as_deref(),
            Dimension::TheEnd => self.end_world.as_deref(),
        }
    }

    pub fn world_for_mut(&mut self, dim: Dimension) -> &mut TenantWorld {
        let seed = self.meta.seed;
        match dim {
            Dimension::Overworld => &mut self.world,
            Dimension::TheNether => self
                .nether_world
                .get_or_insert_with(|| Box::new(TenantWorld::new_in_dimension(Dimension::TheNether, seed))),
            Dimension::TheEnd => self
                .end_world
                .get_or_insert_with(|| Box::new(TenantWorld::new_in_dimension(Dimension::TheEnd, seed))),
        }
    }

    pub fn broadcast_dim(&self, dim: Dimension, pkt: Bytes) {
        for p in self.players.values() {
            if p.dimension == dim {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }

    pub fn build_survival_save(&self) -> TenantSurvivalSave {
        let mut players_map: FxHashMap<Uuid, SavedPlayerSurvival> = self.offline_survival.clone();
        for p in self.players.values() {
            players_map.insert(
                p.uuid,
                build_player_survival_record(p.uuid, p.dimension, &p.vitals, &p.inventory),
            );
        }
        let mut nether_deltas = Vec::new();
        if let Some(nw) = &self.nether_world {
            for (&cpos, ov) in &nw.chunks {
                let min_y = Dimension::TheNether.min_y();
                let map = match ov {
                    atomic_world::overlay::ChunkOverlay::Sparse(m) => m,
                    atomic_world::overlay::ChunkOverlay::Materialized { deltas, .. } => deltas,
                };
                for (&k, &st) in map {
                    let (lx, y, lz) = atomic_world::overlay::unpack_local_pos(k, min_y);
                    nether_deltas.push((cpos.x * 16 + lx as i32, y, cpos.z * 16 + lz as i32, st));
                }
            }
        }
        let mut end_deltas = Vec::new();
        if let Some(ew) = &self.end_world {
            for (&cpos, ov) in &ew.chunks {
                let min_y = Dimension::TheEnd.min_y();
                let map = match ov {
                    atomic_world::overlay::ChunkOverlay::Sparse(m) => m,
                    atomic_world::overlay::ChunkOverlay::Materialized { deltas, .. } => deltas,
                };
                for (&k, &st) in map {
                    let (lx, y, lz) = atomic_world::overlay::unpack_local_pos(k, min_y);
                    end_deltas.push((cpos.x * 16 + lx as i32, y, cpos.z * 16 + lz as i32, st));
                }
            }
        }
        TenantSurvivalSave {
            players: players_map.into_values().collect(),
            block_entities: serialize_block_entities(&self.block_entities),
            nether_deltas,
            end_deltas,
        }
    }
}

pub struct TenantRuntime {
    pub tenant_hash: u64,
    pub host: String,
    pub compression: Option<usize>,
    pub next_entity_id: AtomicI32,
    pub online_count: AtomicU32,
    pub last_active_tick: AtomicU64,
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
    pub state: &'static str,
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

pub struct PlayerJoinPlan {
    pub entity_id: i32,
    pub seed: u64,
    pub dimension: Dimension,
    pub header_packets: Vec<Bytes>,
    pub spawn_sync_packet: Bytes,
    pub core_chunks: Vec<(ChunkPos, ChunkOverlaySnapshot)>,
    pub outer_chunks: Vec<(ChunkPos, ChunkOverlaySnapshot)>,
}

impl TenantRuntime {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tenant_hash: u64,
        meta: PersistedTenantMeta,
        settings: TenantSettings,
        access: AccessLists,
        deltas: &[(BlockPos, u16)],
        offline_players: FxHashMap<Uuid, PersistedPlayerState>,
        survival_save: Option<TenantSurvivalSave>,
        compression: Option<usize>,
        current_tick: u64,
        spawn_ambient_mobs: bool,
    ) -> Arc<Self> {
        let mut world = TenantWorld::new(meta.seed);
        world.load_deltas(deltas);

        let mut nether_world = None;
        let mut end_world = None;
        let mut block_entities = FxHashMap::default();
        let mut offline_survival = FxHashMap::default();

        if let Some(sv) = survival_save {
            block_entities = hydrate_block_entities(&sv.block_entities);
            for p in sv.players {
                if let Ok(u) = Uuid::parse_str(&p.uuid) {
                    offline_survival.insert(u, p);
                }
            }
            if !sv.nether_deltas.is_empty() {
                let mut nw = TenantWorld::new_in_dimension(Dimension::TheNether, meta.seed);
                let ds: Vec<(BlockPos, u16)> = sv
                    .nether_deltas
                    .iter()
                    .map(|&(x, y, z, s)| (BlockPos::new(x, y, z), s))
                    .collect();
                nw.load_deltas(&ds);
                nether_world = Some(Box::new(nw));
            }
            if !sv.end_deltas.is_empty() {
                let mut ew = TenantWorld::new_in_dimension(Dimension::TheEnd, meta.seed);
                let ds: Vec<(BlockPos, u16)> = sv
                    .end_deltas
                    .iter()
                    .map(|&(x, y, z, s)| (BlockPos::new(x, y, z), s))
                    .collect();
                ew.load_deltas(&ds);
                end_world = Some(Box::new(ew));
            }
        }

        let mut mobs = Vec::new();
        if spawn_ambient_mobs && settings.ambient_mobs && settings.spawn_animals {
            let kinds = [MobKind::Pig, MobKind::Cow];
            for (i, &kind) in kinds.iter().enumerate() {
                let mx = (i as i32 * 6 - 3) as f64 + 0.5;
                let mz = 4.5;
                let my = (surface_height(meta.seed, mx as i32, mz as i32) + 1) as f64;
                let mut mob = WorldMob::new(
                    1 + i as i32,
                    Uuid::new_v3(&Uuid::NAMESPACE_OID, format!("{tenant_hash}:mob:{i}").as_bytes()),
                    kind,
                    Dimension::Overworld,
                    mx,
                    my,
                    mz,
                );
                mob.move_timer = (20 + i * 17) as u16;
                mobs.push(mob);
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
                nether_world,
                end_world,
                block_entities,
                players: FxHashMap::default(),
                offline_players,
                offline_survival,
                mobs,
                dropped_items: Vec::new(),
                primed_tnts: Vec::new(),
                arrows: Vec::new(),
                console_logs,
                empty_since_tick: None,
                last_flush_tick: current_tick,
                survival_dirty: false,
            }),
        })
    }

    pub fn online_players(&self) -> usize {
        self.online_count.load(Ordering::Relaxed) as usize
    }

    fn alloc_entity_id(&self) -> i32 {
        self.next_entity_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Add a newly configured player into this isolated tenant (< 40us lock hold; ZERO chunk encoding under lock!).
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

        let entity_id = self.alloc_entity_id();
        let eff_max_vd = max_vd.min(guard.settings.view_distance.max(2));
        let vd = requested_vd.clamp(2, eff_max_vd);
        let seed = guard.meta.seed;

        let mut dimension = Dimension::Overworld;
        let mut inventory = PlayerInventory::new_empty();
        let mut vitals = PlayerVitals::default();

        if let Some(sv) = guard.offline_survival.get(&uuid).cloned() {
            dimension = Dimension::from_u8(sv.dimension);
            inventory = PlayerInventory::from_sparse_vec(&sv.inventory);
            vitals.health = sv.health.clamp(1.0, 20.0);
            vitals.food = sv.food.clamp(0, 20);
            vitals.saturation = sv.saturation.clamp(0.0, 20.0);
            vitals.add_xp(sv.xp_total);
        }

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
                let sy = spawn_y_dim(dimension, seed, 0, 0) as f64;
                (0.5, sy, 0.5, 0.0, 0.0, 0, guard.meta.gamemode)
            };

        let center = ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
        let comp = self.compression;

        let mut header_packets: Vec<Bytes> = Vec::with_capacity(20);
        header_packets.push(encode_login_play_dim(
            entity_id,
            guard.settings.hardcore,
            dimension.dimension_type_id(),
            dimension.registry_name(),
            dimension.sea_level(),
            guard.meta.max_players as i32,
            vd,
            vd,
            seed as i64,
            gamemode,
            comp,
        ));
        header_packets.push(encode_change_difficulty(guard.settings.difficulty, false, comp));
        let ab_flags = if gamemode == 1 { 0x0D } else { 0x00 };
        header_packets.push(encode_player_abilities(ab_flags, 0.05, 0.1, comp));
        header_packets.push(encode_set_held_slot(held_slot as i8, comp));
        header_packets.push(encode_set_health(vitals.health, vitals.food, vitals.saturation, comp));
        header_packets.push(encode_set_experience(
            vitals.xp_progress,
            vitals.xp_level,
            vitals.xp_total,
            comp,
        ));
        header_packets.push(encode_container_set_content(
            0,
            inventory.next_state_id(),
            &inventory.slots,
            inventory.cursor,
            comp,
        ));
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

        for other in guard.players.values() {
            if other.dimension == dimension {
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
        }

        for mob in &guard.mobs {
            if mob.dimension == dimension {
                header_packets.push(encode_spawn_entity(
                    mob.entity_id,
                    mob.uuid,
                    mob.entity_type(),
                    mob.x,
                    mob.y,
                    mob.z,
                    mob.yaw,
                    0.0,
                    comp,
                ));
            }
        }

        for item_ent in &guard.dropped_items {
            if item_ent.dimension == dimension {
                header_packets.push(encode_spawn_entity(
                    item_ent.entity_id,
                    item_ent.uuid,
                    ITEM_ENTITY_TYPE_ID,
                    item_ent.x,
                    item_ent.y,
                    item_ent.z,
                    0.0,
                    0.0,
                    comp,
                ));
                header_packets.push(encode_item_entity_metadata(
                    item_ent.entity_id,
                    item_ent.item,
                    comp,
                ));
            }
        }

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

        let world_ref = guard.world_for_mut(dimension);
        for (_, chebyshev, cpos) in chunk_coords {
            let snap = world_ref.snapshot_chunk_overlay(cpos);
            loaded_chunks.insert(cpos);
            if chebyshev <= 1 {
                core_chunks.push((cpos, snap));
            } else {
                outer_chunks.push((cpos, snap));
            }
        }

        let spawn_sync_packet = encode_sync_player_position(1, x, y, z, yaw, pitch, comp);

        let join_info = encode_player_info_add(&[(uuid, username.as_str(), gamemode)], comp);
        let spawn_new = encode_spawn_player(entity_id, uuid, x, y, z, yaw, pitch, comp);
        let join_msg =
            encode_system_chat(&format!("{username} joined {}", guard.meta.host), false, comp);
        for other in guard.players.values() {
            let _ = other.tx.try_send(join_info.clone());
            if other.dimension == dimension {
                let _ = other.tx.try_send(spawn_new.clone());
            }
            let _ = other.tx.try_send(join_msg.clone());
        }

        guard.push_log(
            "INFO",
            format!("{username} joined {} (entity #{entity_id})", dimension.registry_name()),
        );
        guard.players.insert(
            entity_id,
            ConnectedPlayer {
                entity_id,
                uuid,
                username,
                dimension,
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
                inventory,
                vitals,
                open_window: None,
                next_window_id: 1,
                portal_cooldown: 40,
                bed_spawn: None,
                last_attack_tick: 0,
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
            dimension,
            header_packets,
            spawn_sync_packet,
            core_chunks,
            outer_chunks,
        })
    }

    pub fn remove_player(
        &self,
        entity_id: i32,
        current_tick: u64,
    ) -> Option<(PersistedPlayerState, Option<TenantSurvivalSave>)> {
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

        let has_survival = !removed.inventory.to_sparse_vec().is_empty()
            || removed.dimension != Dimension::Overworld
            || removed.vitals.health < 20.0
            || removed.vitals.food < 20
            || removed.vitals.xp_total > 0;
        if has_survival {
            guard.offline_survival.insert(
                removed.uuid,
                build_player_survival_record(
                    removed.uuid,
                    removed.dimension,
                    &removed.vitals,
                    &removed.inventory,
                ),
            );
            guard.survival_dirty = true;
        }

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
        let sv = if guard.survival_dirty {
            Some(guard.build_survival_save())
        } else {
            None
        };
        Some((saved, sv))
    }

    fn spawn_dropped_item_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        item: ItemStack,
        x: f64,
        y: f64,
        z: f64,
    ) {
        if item.is_empty() {
            return;
        }
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let comp = self.compression;
        let add_pkt = encode_spawn_entity(eid, uuid, ITEM_ENTITY_TYPE_ID, x, y, z, 0.0, 0.0, comp);
        let meta_pkt = encode_item_entity_metadata(eid, item, comp);
        guard.broadcast_dim(dim, add_pkt);
        guard.broadcast_dim(dim, meta_pkt);
        guard.dropped_items.push(DroppedItemEntity {
            entity_id: eid,
            uuid,
            dimension: dim,
            item,
            x,
            y,
            z,
            pickup_delay: 10,
            age_ticks: 0,
        });
    }

    fn spawn_primed_tnt_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let x = pos.x as f64 + 0.5;
        let y = pos.y as f64 + 0.05;
        let z = pos.z as f64 + 0.5;
        let pkt = encode_spawn_entity(
            eid,
            uuid,
            PRIMED_TNT_ENTITY_TYPE_ID,
            x,
            y,
            z,
            0.0,
            0.0,
            self.compression,
        );
        guard.broadcast_dim(dim, pkt);
        guard.primed_tnts.push(PrimedTntEntity {
            entity_id: eid,
            uuid,
            dimension: dim,
            x,
            y,
            z,
            fuse_ticks: 80,
        });
    }

    fn broadcast_world_events_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        ev: WorldMutationEvents,
    ) {
        let comp = self.compression;
        for (pos, st) in ev.block_updates {
            guard.broadcast_dim(dim, encode_block_update(pos, st as i32, comp));
        }
        for fizz_pos in ev.fizzes {
            guard.broadcast_dim(dim, encode_level_event(1501, fizz_pos, 0, false, comp));
        }
        for tnt_pos in ev.ignited_tnt {
            self.spawn_primed_tnt_locked(guard, dim, tnt_pos);
        }
    }

    /// Handle movement, fall damage tracking, sprinting exhaustion, portal travel, and chunk streaming.
    #[allow(clippy::too_many_arguments)]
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
        let mut trigger_portal_to: Option<Dimension> = None;

        let (nx, ny, nz, nyaw, npitch, dim, moved_chunk, new_center, vd, tx_opt, fall_dmg_opt) = {
            let Some(p) = guard.players.get_mut(&entity_id) else {
                return;
            };
            let prev_x = p.x;
            let prev_y = p.y;
            let prev_z = p.z;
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

            // Horizontal distance -> sprint exhaustion
            let hdist = ((p.x - prev_x).powi(2) + (p.z - prev_z).powi(2)).sqrt() as f32;
            if hdist > 0.01 && hdist < 10.0 && p.gamemode == 0 {
                if p.vitals.is_sprinting {
                    p.vitals.add_exhaustion(0.1 * hdist);
                } else {
                    p.vitals.add_exhaustion(0.01 * hdist);
                }
            }

            // Vanilla Fall Damage calculation
            let mut fall_dmg = None;
            let dy = p.y - prev_y;
            if !on_ground && dy < 0.0 {
                p.vitals.fall_distance += (-dy) as f32;
            } else if on_ground {
                if p.vitals.fall_distance > 3.0 && p.gamemode == 0 {
                    let dmg = (p.vitals.fall_distance - 3.0).floor();
                    if dmg >= 1.0 {
                        fall_dmg = Some(dmg);
                    }
                }
                p.vitals.fall_distance = 0.0;
            }
            p.on_ground = on_ground;

            let nc = ChunkPos::from_block(p.x.floor() as i32, p.z.floor() as i32);
            let changed = nc != p.center_chunk;
            if changed {
                p.center_chunk = nc;
            }
            (
                p.x,
                p.y,
                p.z,
                p.yaw,
                p.pitch,
                p.dimension,
                changed,
                nc,
                p.view_distance,
                p.tx.clone(),
                fall_dmg,
            )
        };

        // Check block at feet (water cancels fall damage; portal triggers dimension travel!)
        let foot_pos = BlockPos::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);
        let foot_block = guard
            .world_for(dim)
            .map(|w| w.get_block(foot_pos))
            .unwrap_or(blocks::AIR);
        if blocks::is_water(foot_block) {
            if let Some(p) = guard.players.get_mut(&entity_id) {
                p.vitals.fall_distance = 0.0;
            }
        } else if let Some(dmg) = fall_dmg_opt {
            self.damage_player_locked(&mut guard, entity_id, dmg, damage_type_id::FALL, None, None);
        }

        if blocks::is_portal(foot_block) && (foot_block == blocks::END_PORTAL || guard.settings.allow_nether) {
            let can_tp = guard
                .players
                .get(&entity_id)
                .map(|p| p.portal_cooldown == 0)
                .unwrap_or(false);
            if can_tp {
                trigger_portal_to = Some(if foot_block == blocks::END_PORTAL {
                    match dim {
                        Dimension::TheEnd => Dimension::Overworld,
                        _ => Dimension::TheEnd,
                    }
                } else {
                    match dim {
                        Dimension::Overworld => Dimension::TheNether,
                        Dimension::TheNether | Dimension::TheEnd => Dimension::Overworld,
                    }
                });
            }
        }

        if guard.players.len() > 1 {
            let tp_pkt = encode_teleport_entity(entity_id, nx, ny, nz, nyaw, npitch, on_ground, comp);
            let head_pkt = encode_rotate_head(entity_id, nyaw, comp);
            for (&other_id, other) in &guard.players {
                if other_id != entity_id && other.dimension == dim {
                    let _ = other.tx.try_send(tp_pkt.clone());
                    let _ = other.tx.try_send(head_pkt.clone());
                }
            }
        }

        let mut pending_stream: Option<(
            Dimension,
            u64,
            mpsc::Sender<Bytes>,
            Vec<(ChunkPos, ChunkOverlaySnapshot)>,
        )> = None;
        if moved_chunk && trigger_portal_to.is_none() {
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
                let world_ref = guard.world_for_mut(dim);
                let snaps = to_load
                    .into_iter()
                    .map(|c| (c, world_ref.snapshot_chunk_overlay(c)))
                    .collect();
                pending_stream = Some((dim, guard.meta.seed, tx_opt, snaps));
            }
        }
        drop(guard);

        if let Some(target_dim) = trigger_portal_to {
            self.switch_dimension(entity_id, target_dim, interner, wire_cache);
            return;
        }

        if let Some((d, seed, tx, snaps)) = pending_stream {
            let _ = tx.try_send(encode_chunk_batch_start(comp));
            let count = snaps.len() as i32;
            for (cpos, snap) in &snaps {
                let pkt = encode_chunk_from_snapshot_dim(d, seed, *cpos, snap, comp, interner, wire_cache);
                let _ = tx.try_send(pkt);
            }
            let _ = tx.try_send(encode_chunk_batch_finished(count, comp));
        }
    }

    /// Real Minecraft 1.21.8 dimension travel via `RESPAWN (0x4B)` with 8:1 Overworld <-> Nether scaling!
    pub fn switch_dimension(
        &self,
        entity_id: i32,
        target_dim: Dimension,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) {
        let comp = self.compression;
        let (seed, tx, snaps, new_center, vd) = {
            let mut guard = self.inner.lock();
            let Some((old_dim, old_x, old_z, gm, vd, tx)) = guard
                .players
                .get(&entity_id)
                .map(|p| (p.dimension, p.x, p.z, p.gamemode, p.view_distance, p.tx.clone()))
            else {
                return;
            };
            if old_dim == target_dim {
                return;
            }
            let seed = guard.meta.seed;
            let (nx, nz) = match (old_dim, target_dim) {
                (Dimension::Overworld, Dimension::TheNether) => ((old_x / 8.0).floor() + 0.5, (old_z / 8.0).floor() + 0.5),
                (Dimension::TheNether, Dimension::Overworld) => ((old_x * 8.0).floor() + 0.5, (old_z * 8.0).floor() + 0.5),
                (_, Dimension::TheEnd) => (0.5, 0.5),
                _ => (0.5, 0.5),
            };
            let ny = spawn_y_dim(target_dim, seed, nx.floor() as i32, nz.floor() as i32) as f64;

            // Ensure safe obsidian platform in Nether/End
            if target_dim != Dimension::Overworld {
                let w = guard.world_for_mut(target_dim);
                let bx = nx.floor() as i32;
                let by = ny.floor() as i32;
                let bz = nz.floor() as i32;
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        w.set_block_raw(BlockPos::new(bx + dx, by - 1, bz + dz), blocks::OBSIDIAN, interner);
                        w.set_block_raw(BlockPos::new(bx + dx, by, bz + dz), blocks::AIR, interner);
                        w.set_block_raw(BlockPos::new(bx + dx, by + 1, bz + dz), blocks::AIR, interner);
                    }
                }
            }

            // Despawn player from old dimension peers
            let rm_pkt = encode_remove_entities(&[entity_id], comp);
            for (&oid, other) in &guard.players {
                if oid != entity_id && other.dimension == old_dim {
                    let _ = other.tx.try_send(rm_pkt.clone());
                }
            }

            let nc = ChunkPos::from_block(nx.floor() as i32, nz.floor() as i32);
            let mut loaded = FxHashSet::default();
            let mut coords = Vec::new();
            for dz in -vd..=vd {
                for dx in -vd..=vd {
                    let c = ChunkPos::new(nc.x + dx, nc.z + dz);
                    loaded.insert(c);
                    coords.push(c);
                }
            }

            let w = guard.world_for_mut(target_dim);
            let snaps: Vec<(ChunkPos, ChunkOverlaySnapshot)> = coords
                .into_iter()
                .map(|c| (c, w.snapshot_chunk_overlay(c)))
                .collect();

            if let Some(p) = guard.players.get_mut(&entity_id) {
                p.dimension = target_dim;
                p.x = nx;
                p.y = ny;
                p.z = nz;
                p.center_chunk = nc;
                p.loaded_chunks = loaded;
                p.portal_cooldown = 80;
                p.vitals.fall_distance = 0.0;
            }
            guard.survival_dirty = true;

            let _ = tx.try_send(encode_respawn(
                target_dim.dimension_type_id(),
                target_dim.registry_name(),
                seed as i64,
                gm,
                gm as i8,
                target_dim.sea_level(),
                0x03, // KEEP_ALL
                comp,
            ));
            let _ = tx.try_send(encode_set_center_chunk(nc.x, nc.z, comp));
            let _ = tx.try_send(encode_set_render_distance(vd, comp));
            let _ = tx.try_send(encode_sync_player_position(3, nx, ny, nz, 0.0, 0.0, comp));

            (seed, tx, snaps, nc, vd)
        };
        let _ = (new_center, vd);

        let _ = tx.try_send(encode_chunk_batch_start(comp));
        let count = snaps.len() as i32;
        for (cpos, snap) in &snaps {
            let pkt = encode_chunk_from_snapshot_dim(target_dim, seed, *cpos, snap, comp, interner, wire_cache);
            let _ = tx.try_send(pkt);
        }
        let _ = tx.try_send(encode_chunk_batch_finished(count, comp));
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
        let Some((dim, gamemode, held_item, tx)) = guard.players.get(&entity_id).map(|p| {
            (
                p.dimension,
                p.gamemode,
                p.inventory.hotbar_slot(p.held_slot),
                p.tx.clone(),
            )
        }) else {
            return;
        };

        // Status 3/4: Drop held item stack/single via Q key!
        if action.status == 3 || action.status == 4 {
            let drop_all = action.status == 3;
            let dropped = if let Some(p) = guard.players.get_mut(&entity_id) {
                let slot_idx = 36 + (p.held_slot as usize % 9);
                let cur = p.inventory.slots[slot_idx];
                if !cur.is_empty() {
                    let drop_item = if drop_all || cur.count == 1 {
                        p.inventory.slots[slot_idx] = ItemStack::EMPTY;
                        cur
                    } else {
                        p.inventory.slots[slot_idx].count -= 1;
                        ItemStack::new(cur.item_id, 1)
                    };
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_slot(
                        0,
                        sid,
                        slot_idx as i16,
                        p.inventory.slots[slot_idx],
                        comp,
                    ));
                    Some((drop_item, p.x, p.y + 1.2, p.z))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((it, dx, dy, dz)) = dropped {
                self.spawn_dropped_item_locked(&mut guard, dim, it, dx, dy, dz);
                guard.survival_dirty = true;
            }
            return;
        }

        let should_break = (action.status == 0 && gamemode == 1) || action.status == 2;
        if should_break {
            let cur = guard.world_for_mut(dim).get_block(action.location);
            if blocks::is_breakable(cur) {
                if let Some((old, ev)) = guard.world_for_mut(dim).set_block_with_events(
                    action.location,
                    blocks::AIR,
                    current_tick,
                    interner,
                ) {
                    // Break particle + sound event (2001)
                    guard.broadcast_dim(
                        dim,
                        encode_level_event(2001, action.location, old as i32, false, comp),
                    );
                    self.broadcast_world_events_locked(&mut guard, dim, ev);

                    // Drop block entity contents if Chest/Furnace broken
                    if let Some(be) = guard.block_entities.remove(&(dim, action.location)) {
                        let cx = action.location.x as f64 + 0.5;
                        let cy = action.location.y as f64 + 0.5;
                        let cz = action.location.z as f64 + 0.5;
                        match be {
                            BlockEntityState::Chest(ch) => {
                                for it in ch.slots {
                                    if !it.is_empty() {
                                        self.spawn_dropped_item_locked(&mut guard, dim, it, cx, cy, cz);
                                    }
                                }
                            }
                            BlockEntityState::Furnace(f) => {
                                for it in [f.input, f.fuel, f.output] {
                                    if !it.is_empty() {
                                        self.spawn_dropped_item_locked(&mut guard, dim, it, cx, cy, cz);
                                    }
                                }
                            }
                        }
                        guard.survival_dirty = true;
                    }

                    // Survival loot drops + ore XP + mining exhaustion
                    if gamemode == 0 {
                        let ore_xp = blocks::block_xp_reward(old);
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            p.vitals.add_exhaustion(0.005);
                            if ore_xp > 0 {
                                p.vitals.add_xp(ore_xp);
                                let _ = tx.try_send(encode_set_experience(
                                    p.vitals.xp_progress,
                                    p.vitals.xp_level,
                                    p.vitals.xp_total,
                                    comp,
                                ));
                            }
                        }
                        let tier = items::pickaxe_tier(held_item.item_id);
                        if let Some((drop_id, drop_cnt)) = blocks::block_survival_drop(old, tier) {
                            self.spawn_dropped_item_locked(
                                &mut guard,
                                dim,
                                ItemStack::new(drop_id, drop_cnt),
                                action.location.x as f64 + 0.5,
                                action.location.y as f64 + 0.3,
                                action.location.z as f64 + 0.5,
                            );
                        }
                    }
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
        let Some((dim, held_slot, gamemode, sneaking, held_item, tx)) =
            guard.players.get(&entity_id).map(|p| {
                (
                    p.dimension,
                    p.held_slot,
                    p.gamemode,
                    p.vitals.is_sneaking,
                    p.inventory.hotbar_slot(p.held_slot),
                    p.tx.clone(),
                )
            })
        else {
            return;
        };

        let clicked = guard.world_for_mut(dim).get_block(pkt.location);

        // 1. Right-click interactive blocks (unless sneaking)
        if !sneaking {
            // Crafting Table -> open 3x3 screen
            if clicked == blocks::CRAFTING_TABLE {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::CraftingTable {
                            grid: [ItemStack::EMPTY; 9],
                            output: ItemStack::EMPTY,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::CRAFTING, "Crafting", comp));
                    let mut slots = vec![ItemStack::EMPTY; 46];
                    slots[10..46].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Furnace -> open Furnace screen + sync progress properties
            if blocks::is_furnace(clicked) {
                let f = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::Furnace(FurnaceState::default()))
                {
                    BlockEntityState::Furnace(f) => f.clone(),
                    _ => FurnaceState::default(),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Furnace { pos: pkt.location },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::FURNACE, "Furnace", comp));
                    let mut slots = vec![ItemStack::EMPTY; 39];
                    slots[0] = f.input;
                    slots[1] = f.fuel;
                    slots[2] = f.output;
                    slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                    let _ = tx.try_send(encode_container_set_data(wid, 0, f.lit_time_remaining as i16, comp));
                    let _ = tx.try_send(encode_container_set_data(wid, 1, f.lit_total_time as i16, comp));
                    let _ = tx.try_send(encode_container_set_data(wid, 2, f.cook_time_spent as i16, comp));
                    let _ = tx.try_send(encode_container_set_data(wid, 3, f.cook_total_time as i16, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Chest -> open 27-slot chest screen
            if blocks::is_chest(clicked) {
                let ch = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::Chest(ChestState::default()))
                {
                    BlockEntityState::Chest(c) => c.clone(),
                    _ => ChestState::default(),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Chest { pos: pkt.location },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::GENERIC_9X3, "Chest", comp));
                    let mut slots = vec![ItemStack::EMPTY; 63];
                    slots[0..27].copy_from_slice(&ch.slots);
                    slots[27..63].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Lever toggle
            if blocks::is_lever(clicked) {
                let next = blocks::toggle_lever(clicked);
                if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(
                    pkt.location,
                    next,
                    current_tick,
                    interner,
                ) {
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Stone Button press (20-tick pulse)
            if blocks::is_stone_button(clicked) && !blocks::button_powered(clicked) {
                let on = blocks::set_button_powered(clicked, true);
                if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(
                    pkt.location,
                    on,
                    current_tick,
                    interner,
                ) {
                    guard.world_for_mut(dim).schedule_tick(
                        pkt.location,
                        current_tick + 20,
                        ScheduledTickKind::ButtonOff,
                    );
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Repeater delay cycle (1 -> 2 -> 3 -> 4 -> 1)
            if let Some((delay, facing, locked, powered)) = blocks::repeater_decode(clicked) {
                let next_delay = (delay % 4) + 1;
                let next = blocks::repeater_encode(next_delay, facing, locked, powered);
                if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(
                    pkt.location,
                    next,
                    current_tick,
                    interner,
                ) {
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Oak Door manual toggle
            if blocks::is_oak_door(clicked) {
                let now_open = !blocks::oak_door_open(clicked);
                let next = blocks::set_oak_door_open(clicked, now_open, false);
                if guard.world_for_mut(dim).set_block_raw(pkt.location, next, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, next as i32, comp));
                    guard.broadcast_dim(
                        dim,
                        encode_level_event(if now_open { 1006 } else { 1012 }, pkt.location, 0, false, comp),
                    );
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }
            // Bed: set respawn point + skip night in Overworld
            if blocks::is_bed(clicked) && dim == Dimension::Overworld {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    p.bed_spawn = Some((pkt.location.x, pkt.location.y + 1, pkt.location.z));
                }
                let _ = tx.try_send(encode_system_chat("Respawn point set", false, comp));
                if guard.meta.time_of_day >= 12_542 && guard.meta.time_of_day <= 23_458 {
                    guard.meta.time_of_day = 1000;
                    let tpkt = encode_update_time(guard.meta.world_age, 1000, true, comp);
                    for pl in guard.players.values() {
                        let _ = pl.tx.try_send(tpkt.clone());
                    }
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }
        }

        let target = pkt.location.offset_face(pkt.face);

        // 1b. Hoe tilling (Grass/Dirt -> Farmland)
        if items::is_hoe(held_item.item_id)
            && (clicked == blocks::GRASS_BLOCK || clicked == blocks::DIRT)
        {
            if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(
                pkt.location,
                blocks::FARMLAND_DRY,
                current_tick,
                interner,
            ) {
                self.broadcast_world_events_locked(&mut guard, dim, ev);
            }
            let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
            return;
        }

        // 1c. Bone Meal (instant crop growth & Oak Sapling -> full Oak Tree!)
        if held_item.item_id == items::BONE_MEAL {
            let mut used_bm = false;
            if clicked >= blocks::WHEAT_BASE && clicked < blocks::WHEAT_MAX {
                let next = (clicked + 3).min(blocks::WHEAT_MAX);
                if guard.world_for_mut(dim).set_block_raw(pkt.location, next, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, next as i32, comp));
                    used_bm = true;
                }
            } else if clicked == blocks::OAK_SAPLING {
                let grown = guard.world_for_mut(dim).grow_oak_tree(pkt.location, interner);
                for (gp, gst) in grown {
                    guard.broadcast_dim(dim, encode_block_update(gp, gst as i32, comp));
                }
                used_bm = true;
            }
            if used_bm {
                if gamemode == 0 {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let slot_idx = 36 + (held_slot as usize % 9);
                        p.inventory.consume_held(held_slot, 1);
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_slot(
                            0,
                            sid,
                            slot_idx as i16,
                            p.inventory.slots[slot_idx],
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }
        }

        // 2. Flint and Steel: ignite TNT OR ignite Nether Portal frame!
        if held_item.item_id == items::FLINT_AND_STEEL {
            if clicked == blocks::TNT {
                if guard.world_for_mut(dim).set_block_raw(pkt.location, blocks::AIR, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, blocks::AIR as i32, comp));
                    self.spawn_primed_tnt_locked(&mut guard, dim, pkt.location);
                }
            } else {
                let lit = guard.world_for_mut(dim).try_ignite_nether_portal(target, interner);
                for (pp, st) in lit {
                    guard.broadcast_dim(dim, encode_block_update(pp, st as i32, comp));
                }
            }
            let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
            return;
        }

        // 3. Empty Bucket: scoop water/lava source!
        if held_item.item_id == items::BUCKET {
            let check = if blocks::is_fluid(clicked) { pkt.location } else { target };
            let st = guard.world_for_mut(dim).get_block(check);
            let filled = if blocks::water_level(st) == Some(0) {
                Some(items::WATER_BUCKET)
            } else if blocks::lava_level(st) == Some(0) {
                Some(items::LAVA_BUCKET)
            } else {
                None
            };
            if let Some(new_item_id) = filled {
                if let Some((_, ev)) =
                    guard.world_for_mut(dim).set_block_with_events(check, blocks::AIR, current_tick, interner)
                {
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
                if gamemode == 0 {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let slot_idx = 36 + (held_slot as usize % 9);
                        p.inventory.slots[slot_idx] = ItemStack::new(new_item_id, 1);
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_slot(
                            0,
                            sid,
                            slot_idx as i16,
                            p.inventory.slots[slot_idx],
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }
        }

        // 4. Block Placement (respects real inventory in Survival; falls back to hotbar preset in Creative!)
        let block_id_opt = if !held_item.is_empty() {
            blocks::item_to_placed_block(held_item.item_id)
        } else if gamemode == 1 {
            Some(blocks::block_from_hotbar_slot(held_slot))
        } else {
            None
        };

        if let Some(block_id) = block_id_opt {
            if let Some((_, ev)) =
                guard.world_for_mut(dim).set_block_with_events(target, block_id, current_tick, interner)
            {
                self.broadcast_world_events_locked(&mut guard, dim, ev);
                if gamemode == 0 && !held_item.is_empty() {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let slot_idx = 36 + (held_slot as usize % 9);
                        if held_item.item_id == items::WATER_BUCKET || held_item.item_id == items::LAVA_BUCKET {
                            p.inventory.slots[slot_idx] = ItemStack::new(items::BUCKET, 1);
                        } else {
                            p.inventory.consume_held(held_slot, 1);
                        }
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_slot(
                            0,
                            sid,
                            slot_idx as i16,
                            p.inventory.slots[slot_idx],
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                }
            }
        }
        let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
    }

    /// Handle `USE_ITEM (0x40)` — eating food, right-click armor equip, or firing a Bow & Arrow!
    pub fn handle_use_item(&self, entity_id: i32) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let mut arrow_spawn: Option<(Dimension, f64, f64, f64, f32, f32)> = None;

        if let Some(p) = guard.players.get_mut(&entity_id) {
            let slot_idx = 36 + (p.held_slot as usize % 9);
            let held = p.inventory.slots[slot_idx];
            if held.is_empty() {
                return;
            }
            // 1. Food consumption (including Golden Apple)
            if p.vitals.try_eat(held.item_id) {
                if p.gamemode == 0 {
                    p.inventory.consume_held(p.held_slot, 1);
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_slot(
                        0,
                        sid,
                        slot_idx as i16,
                        p.inventory.slots[slot_idx],
                        comp,
                    ));
                }
                let _ = p.tx.try_send(encode_entity_event(entity_id, 9, comp));
                let _ = p.tx.try_send(encode_set_health(
                    p.vitals.health,
                    p.vitals.food,
                    p.vitals.saturation,
                    comp,
                ));
                p.vitals.dirty_health = false;
                guard.survival_dirty = true;
                return;
            }
            // 2. Right-click quick armor equip (swaps held armor piece directly into armor slot 5..=8!)
            if let Some(armor_slot) = items::armor_slot_index(held.item_id) {
                p.inventory.slots.swap(slot_idx, armor_slot);
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_content(
                    0,
                    sid,
                    &p.inventory.slots,
                    p.inventory.cursor,
                    comp,
                ));
                guard.survival_dirty = true;
                return;
            }
            // 3. Bow & Arrow shooting!
            if held.item_id == items::BOW {
                let can_fire = p.gamemode == 1 || p.inventory.consume_item_anywhere(items::ARROW, 1);
                if can_fire {
                    if p.gamemode == 0 {
                        let sid = p.inventory.next_state_id();
                        let _ = p.tx.try_send(encode_container_set_content(
                            0,
                            sid,
                            &p.inventory.slots,
                            p.inventory.cursor,
                            comp,
                        ));
                    }
                    arrow_spawn = Some((p.dimension, p.x, p.y + 1.5, p.z, p.yaw, p.pitch));
                    guard.survival_dirty = true;
                }
            }
        }

        if let Some((dim, x, y, z, yaw, pitch)) = arrow_spawn {
            let yaw_rad = (yaw as f64).to_radians();
            let pitch_rad = (pitch as f64).to_radians();
            let speed = 2.4;
            let vx = -yaw_rad.sin() * pitch_rad.cos() * speed;
            let vy = -pitch_rad.sin() * speed;
            let vz = yaw_rad.cos() * pitch_rad.cos() * speed;
            self.spawn_arrow_locked(&mut guard, entity_id, dim, x, y, z, vx, vy, vz, 6.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_arrow_locked(
        &self,
        guard: &mut TenantInner,
        shooter_id: i32,
        dim: Dimension,
        x: f64,
        y: f64,
        z: f64,
        vx: f64,
        vy: f64,
        vz: f64,
        damage: f32,
    ) {
        if guard.arrows.len() >= 32 {
            return;
        }
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let comp = self.compression;
        guard.broadcast_dim(
            dim,
            encode_spawn_entity(eid, uuid, ARROW_ENTITY_TYPE_ID, x, y, z, 0.0, 0.0, comp),
        );
        guard.broadcast_dim(dim, encode_set_entity_motion(eid, vx, vy, vz, comp));
        guard.arrows.push(ArrowProjectile {
            entity_id: eid,
            uuid,
            shooter_id,
            dimension: dim,
            x,
            y,
            z,
            vx,
            vy,
            vz,
            damage,
            age_ticks: 0,
        });
    }

    pub fn handle_set_held_slot(&self, entity_id: i32, slot: u8) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.held_slot = slot % 9;
        }
    }

    pub fn handle_set_creative_slot(&self, entity_id: i32, slot: i16, item: ItemStack) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if p.gamemode == 1 && (0..46).contains(&slot) {
                p.inventory.slots[slot as usize] = item;
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_slot(0, sid, slot, item, comp));
                guard.survival_dirty = true;
            }
        }
    }

    pub fn handle_container_close(&self, entity_id: i32) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let mut return_items = Vec::new();
        let mut drop_pos = None;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if let Some(win) = p.open_window.take() {
                if let OpenWindowKind::CraftingTable { grid, .. } = win.kind {
                    for it in grid {
                        if !it.is_empty() {
                            let rem = p.inventory.add_item(it.item_id, it.count);
                            if rem > 0 {
                                return_items.push(ItemStack::new(it.item_id, rem));
                            }
                        }
                    }
                    drop_pos = Some((p.dimension, p.x, p.y + 1.0, p.z));
                }
            }
            if !p.inventory.cursor.is_empty() {
                let c = p.inventory.cursor;
                p.inventory.cursor = ItemStack::EMPTY;
                let rem = p.inventory.add_item(c.item_id, c.count);
                if rem > 0 {
                    return_items.push(ItemStack::new(c.item_id, rem));
                    drop_pos = Some((p.dimension, p.x, p.y + 1.0, p.z));
                }
            }
            let sid = p.inventory.next_state_id();
            let _ = p.tx.try_send(encode_container_set_content(
                0,
                sid,
                &p.inventory.slots,
                p.inventory.cursor,
                comp,
            ));
        }
        if let Some((dim, x, y, z)) = drop_pos {
            for it in return_items {
                self.spawn_dropped_item_locked(&mut guard, dim, it, x, y, z);
            }
        }
    }

    pub fn handle_container_click(&self, entity_id: i32, pkt: &ContainerClickPacket) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, px, py, pz, tx)) = guard
            .players
            .get(&entity_id)
            .map(|p| (p.dimension, p.x, p.y + 1.0, p.z, p.tx.clone()))
        else {
            return;
        };

        let mut dropped = Vec::new();
        if pkt.window_id == 0 {
            if let Some(p) = guard.players.get_mut(&entity_id) {
                let mut slots = p.inventory.slots;
                let mut cursor = p.inventory.cursor;
                dropped = handle_slot_click(
                    &mut slots,
                    &mut cursor,
                    &mut p.inventory.drag,
                    pkt.slot,
                    pkt.button,
                    pkt.mode,
                    36,
                    |i| i == 0,
                    &mut |s| {
                        for idx in 1..=4 {
                            if !s[idx].is_empty() {
                                s[idx].count -= 1;
                                if s[idx].count == 0 {
                                    s[idx] = ItemStack::EMPTY;
                                }
                            }
                        }
                        let g = [s[1], s[2], s[3], s[4]];
                        s[0] = match_crafting_recipe(2, 2, &g).unwrap_or(ItemStack::EMPTY);
                    },
                    &mut |s| {
                        let g = [s[1], s[2], s[3], s[4]];
                        s[0] = match_crafting_recipe(2, 2, &g).unwrap_or(ItemStack::EMPTY);
                    },
                );
                p.inventory.slots = slots;
                p.inventory.cursor = cursor;
                let sid = p.inventory.next_state_id();
                let _ = tx.try_send(encode_container_set_content(0, sid, &slots, cursor, comp));
            }
            guard.survival_dirty = true;
        } else {
            let open_kind = guard
                .players
                .get(&entity_id)
                .and_then(|p| p.open_window.as_ref())
                .filter(|w| w.window_id == pkt.window_id)
                .map(|w| w.kind.clone());

            match open_kind {
                Some(OpenWindowKind::CraftingTable { grid, output }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 46];
                        slots[0] = output;
                        slots[1..10].copy_from_slice(&grid);
                        slots[10..46].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            37,
                            |i| i == 0,
                            &mut |s| {
                                for idx in 1..=9 {
                                    if !s[idx].is_empty() {
                                        s[idx].count -= 1;
                                        if s[idx].count == 0 {
                                            s[idx] = ItemStack::EMPTY;
                                        }
                                    }
                                }
                                s[0] = match_crafting_recipe(3, 3, &s[1..10]).unwrap_or(ItemStack::EMPTY);
                            },
                            &mut |s| {
                                s[0] = match_crafting_recipe(3, 3, &s[1..10]).unwrap_or(ItemStack::EMPTY);
                            },
                        );
                        let mut new_grid = [ItemStack::EMPTY; 9];
                        new_grid.copy_from_slice(&slots[1..10]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[10..46]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::CraftingTable {
                                grid: new_grid,
                                output: slots[0],
                            },
                        });
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_content(
                            pkt.window_id,
                            sid,
                            &slots,
                            cursor,
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Furnace { pos }) => {
                    let mut f = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::Furnace(fs)) => fs.clone(),
                        _ => FurnaceState::default(),
                    };
                    let mut awarded_xp = 0i32;
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[0] = f.input;
                        slots[1] = f.fuel;
                        slots[2] = f.output;
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            30,
                            |i| i == 2,
                            &mut |s| {
                                s[2] = ItemStack::EMPTY;
                                awarded_xp = f.stored_xp.floor() as i32;
                                f.stored_xp -= awarded_xp as f32;
                            },
                            &mut |_| {},
                        );
                        f.input = slots[0];
                        f.fuel = slots[1];
                        f.output = slots[2];
                        p.inventory.slots[9..45].copy_from_slice(&slots[3..39]);
                        p.inventory.cursor = cursor;
                        if awarded_xp > 0 {
                            p.vitals.add_xp(awarded_xp);
                            let _ = tx.try_send(encode_set_experience(
                                p.vitals.xp_progress,
                                p.vitals.xp_level,
                                p.vitals.xp_total,
                                comp,
                            ));
                        }
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_content(
                            pkt.window_id,
                            sid,
                            &slots,
                            cursor,
                            comp,
                        ));
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::Furnace(f));
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Chest { pos }) => {
                    let mut ch = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::Chest(c)) => c.clone(),
                        _ => ChestState::default(),
                    };
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 63];
                        slots[0..27].copy_from_slice(&ch.slots);
                        slots[27..63].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            54,
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        ch.slots.copy_from_slice(&slots[0..27]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[27..63]);
                        p.inventory.cursor = cursor;
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_content(
                            pkt.window_id,
                            sid,
                            &slots,
                            cursor,
                            comp,
                        ));
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::Chest(ch));
                    guard.survival_dirty = true;
                }
                None => {}
            }
        }

        for it in dropped {
            self.spawn_dropped_item_locked(&mut guard, dim, it, px, py, pz);
        }
    }

    /// Damage a player with vanilla armor reduction, 10-tick i-frames, knockback, and death drops.
    fn damage_player_locked(
        &self,
        guard: &mut TenantInner,
        target_eid: i32,
        raw_damage: f32,
        damage_type: i32,
        attacker_eid: Option<i32>,
        knockback: Option<(f64, f64, f64)>,
    ) -> bool {
        let comp = self.compression;
        let Some((dim, armor, tough, is_creative, username)) = guard.players.get(&target_eid).map(|p| {
            let (a, t) = p.inventory.total_armor();
            (p.dimension, a, t, p.gamemode == 1, p.username.clone())
        }) else {
            return false;
        };

        let outcome = match guard.players.get_mut(&target_eid) {
            Some(p) => p.vitals.apply_damage(raw_damage, damage_type, armor, tough, is_creative),
            None => return false,
        };
        if !outcome.applied {
            return false;
        }

        if let Some(p) = guard.players.get_mut(&target_eid) {
            let _ = p.tx.try_send(encode_set_health(
                p.vitals.health,
                p.vitals.food,
                p.vitals.saturation,
                comp,
            ));
            p.vitals.dirty_health = false;
        }

        if outcome.full_hit {
            guard.broadcast_dim(
                dim,
                encode_damage_event(target_eid, damage_type, attacker_eid, attacker_eid, comp),
            );
            guard.broadcast_dim(dim, encode_hurt_animation(target_eid, 0.0, comp));
            if let Some((kx, ky, kz)) = knockback {
                if let Some(p) = guard.players.get(&target_eid) {
                    let _ = p.tx.try_send(encode_set_entity_motion(target_eid, kx, ky, kz, comp));
                }
            }
        }

        if outcome.died {
            let mut death_drops = Vec::new();
            let mut dpos = (0.0, 64.0, 0.0);
            if let Some(p) = guard.players.get_mut(&target_eid) {
                dpos = (p.x, p.y + 0.5, p.z);
                death_drops = p.inventory.clear_and_drain();
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_content(
                    0,
                    sid,
                    &p.inventory.slots,
                    ItemStack::EMPTY,
                    comp,
                ));
            }
            for it in death_drops {
                self.spawn_dropped_item_locked(guard, dim, it, dpos.0, dpos.1, dpos.2);
            }
            guard.broadcast_dim(dim, encode_entity_event(target_eid, 3, comp));
            let msg = format!("{username} died");
            guard.push_log("INFO", msg.clone());
            let pkt = encode_system_chat(&msg, false, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(pkt.clone());
            }
        }

        guard.survival_dirty = true;
        true
    }

    /// Handle melee combat (`INTERACT` action=1 Attack) on both Players (PvP) and Mobs (PvE).
    pub fn handle_interact(&self, attacker_eid: i32, pkt: &InteractPacket) {
        if pkt.action != 1 {
            return;
        }
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let now_tick = guard.meta.world_age.max(0) as u64;
        let Some((dim, ax, ay, az, held_item, sprinting, falling, is_dead, last_atk)) =
            guard.players.get(&attacker_eid).map(|p| {
                (
                    p.dimension,
                    p.x,
                    p.y,
                    p.z,
                    p.inventory.hotbar_slot(p.held_slot),
                    p.vitals.is_sprinting,
                    !p.on_ground && p.vitals.fall_distance > 0.1,
                    p.vitals.is_dead,
                    p.last_attack_tick,
                )
            })
        else {
            return;
        };
        if is_dead {
            return;
        }

        let elapsed_ticks = if last_atk == 0 { 100 } else { now_tick.saturating_sub(last_atk) };
        let cd_mult = attack_cooldown_multiplier(elapsed_ticks, held_item.item_id);
        let base_dmg = items::attack_damage(held_item.item_id) * cd_mult;
        let dmg = if falling && cd_mult > 0.9 { base_dmg * 1.5 } else { base_dmg };
        if let Some(p) = guard.players.get_mut(&attacker_eid) {
            p.last_attack_tick = now_tick;
            p.vitals.add_exhaustion(0.1);
        }

        // Case 1: Attacking another Player (PvP)
        if let Some((vx, vy, vz, vdim)) = guard
            .players
            .get(&pkt.entity_id)
            .map(|v| (v.x, v.y, v.z, v.dimension))
        {
            if pkt.entity_id == attacker_eid || vdim != dim || !guard.settings.pvp {
                return;
            }
            let dist_sq = (vx - ax).powi(2) + (vy - ay).powi(2) + (vz - az).powi(2);
            if dist_sq <= 36.0 {
                let kb = knockback_vector(ax, az, vx, vz, sprinting);
                self.damage_player_locked(
                    &mut guard,
                    pkt.entity_id,
                    dmg,
                    damage_type_id::PLAYER_ATTACK,
                    Some(attacker_eid),
                    Some(kb),
                );
            }
            return;
        }

        // Case 2: Attacking a Mob (PvE)
        let mob_idx = guard
            .mobs
            .iter()
            .position(|m| m.entity_id == pkt.entity_id && m.dimension == dim);
        if let Some(idx) = mob_idx {
            let (mx, my, mz, invuln) = {
                let m = &guard.mobs[idx];
                (m.x, m.y, m.z, m.invulnerable_ticks)
            };
            let dist_sq = (mx - ax).powi(2) + (my - ay).powi(2) + (mz - az).powi(2);
            if dist_sq > 36.0 || invuln > 10 {
                return;
            }
            let (kx, ky, kz) = knockback_vector(ax, az, mx, mz, sprinting);
            let died = {
                let m = &mut guard.mobs[idx];
                m.health -= dmg;
                m.invulnerable_ticks = 20;
                m.vx = kx * 0.5;
                m.vy = ky;
                m.vz = kz * 0.5;
                if !m.kind.is_hostile() {
                    m.goal = AiGoal::PanicFlee { ticks_left: 60 };
                } else {
                    m.goal = AiGoal::ChasePlayer {
                        target_eid: attacker_eid,
                    };
                }
                m.health <= 0.0
            };

            guard.broadcast_dim(
                dim,
                encode_damage_event(
                    pkt.entity_id,
                    damage_type_id::PLAYER_ATTACK,
                    Some(attacker_eid),
                    Some(attacker_eid),
                    comp,
                ),
            );
            guard.broadcast_dim(dim, encode_hurt_animation(pkt.entity_id, 0.0, comp));
            guard.broadcast_dim(dim, encode_set_entity_motion(pkt.entity_id, kx, ky, kz, comp));

            if died {
                let dead = guard.mobs.remove(idx);
                guard.broadcast_dim(dim, encode_entity_event(dead.entity_id, 3, comp));
                guard.broadcast_dim(dim, encode_remove_entities(&[dead.entity_id], comp));
                let (drops, xp) = dead.kind.death_drops();
                for drop_item in drops {
                    self.spawn_dropped_item_locked(&mut guard, dim, drop_item, dead.x, dead.y + 0.3, dead.z);
                }
                if let Some(p) = guard.players.get_mut(&attacker_eid) {
                    p.vitals.add_xp(xp);
                    let _ = p.tx.try_send(encode_set_experience(
                        p.vitals.xp_progress,
                        p.vitals.xp_level,
                        p.vitals.xp_total,
                        comp,
                    ));
                }
            }
        }
    }

    /// Handle `CLIENT_COMMAND (0x0B)`: action 0 = PerformRespawn!
    pub fn handle_client_command(&self, entity_id: i32, action: i32) {
        if action != 0 {
            return;
        }
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let seed = guard.meta.seed;
        let sy = spawn_y(seed, 0, 0) as f64;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if !p.vitals.is_dead {
                return;
            }
            p.vitals.reset_for_respawn();
            p.dimension = Dimension::Overworld;
            let (rx, ry, rz) = p
                .bed_spawn
                .map(|(bx, by, bz)| (bx as f64 + 0.5, by as f64, bz as f64 + 0.5))
                .unwrap_or((0.5, sy, 0.5));
            p.x = rx;
            p.y = ry;
            p.z = rz;
            let _ = p.tx.try_send(encode_respawn(
                Dimension::Overworld.dimension_type_id(),
                Dimension::Overworld.registry_name(),
                seed as i64,
                p.gamemode,
                p.gamemode as i8,
                63,
                0x00,
                comp,
            ));
            let _ = p.tx.try_send(encode_set_health(20.0, 20, 5.0, comp));
            let _ = p.tx.try_send(encode_sync_player_position(4, rx, ry, rz, 0.0, 0.0, comp));
            p.vitals.dirty_health = false;
        }
    }

    pub fn handle_player_command(&self, entity_id: i32, action: i32) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            match action {
                1 => p.vitals.is_sprinting = true,
                2 => p.vitals.is_sprinting = false,
                _ => {}
            }
        }
    }

    pub fn handle_player_input(&self, entity_id: i32, flags: u8) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.vitals.is_sneaking = (flags & 0x20) != 0;
            if (flags & 0x40) != 0 {
                p.vitals.is_sprinting = true;
            }
        }
    }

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

    /// Tenant-scoped survival & admin slash commands.
    pub fn handle_command(
        &self,
        entity_id: i32,
        cmd_line: &str,
        current_tick: u64,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) {
        let parts: Vec<&str> = cmd_line.trim().split_whitespace().collect();
        if parts.is_empty() {
            return;
        }

        // Vanilla `/execute in <dim> run tp ...` AND `/dim <overworld|nether|end>`
        if parts[0] == "dim" && parts.len() >= 2 {
            if let Some(target_dim) = Dimension::from_name(parts[1]) {
                self.switch_dimension(entity_id, target_dim, interner, wire_cache);
                return;
            }
        }
        if parts[0] == "execute" && parts.len() >= 3 && parts[1] == "in" {
            if let Some(target_dim) = Dimension::from_name(parts[2]) {
                self.switch_dimension(entity_id, target_dim, interner, wire_cache);
                return;
            }
        }

        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, px, py, pz, tx)) = guard
            .players
            .get(&entity_id)
            .map(|p| (p.dimension, p.x, p.y, p.z, p.tx.clone()))
        else {
            return;
        };

        match parts[0] {
            "seed" => {
                let txt = format!("Seed [{}]: {}", guard.meta.host, guard.meta.seed);
                let _ = tx.try_send(encode_system_chat(&txt, false, comp));
            }
            "who" | "list" => {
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
                    let st = guard.world_for_mut(dim).get_block(BlockPos::new(x, y, z));
                    let _ = tx.try_send(encode_system_chat(
                        &format!("BLOCK {x} {y} {z} = {st}"),
                        false,
                        comp,
                    ));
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
                        if let Some((_, ev)) =
                            guard.world_for_mut(dim).set_block_with_events(pos, block_id, current_tick, interner)
                        {
                            self.broadcast_world_events_locked(&mut guard, dim, ev);
                        }
                        let _ = tx.try_send(encode_system_chat(
                            &format!("SETBLOCK {x} {y} {z} = {block_id}"),
                            false,
                            comp,
                        ));
                    }
                }
            }
            "give" if parts.len() >= 2 => {
                // Support BOTH vanilla `/give @s <item> [count]` and shorthand `/give <item> [count]`
                let (item_arg, count_arg) = if parts[1].starts_with('@') || parts.len() >= 3 && items::item_from_name(parts[1]).is_none() && parts[1].parse::<i32>().is_err() {
                    (parts.get(2).copied().unwrap_or(""), parts.get(3).copied())
                } else {
                    (parts[1], parts.get(2).copied())
                };
                let item_id = item_arg
                    .parse::<i32>()
                    .ok()
                    .or_else(|| items::item_from_name(item_arg));
                let count = count_arg
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1)
                    .clamp(1, 64);
                if let Some(id) = item_id {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.inventory.add_item(id, count);
                        let sid = p.inventory.next_state_id();
                        let _ = tx.try_send(encode_container_set_content(
                            0,
                            sid,
                            &p.inventory.slots,
                            p.inventory.cursor,
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                    let _ = tx.try_send(encode_system_chat(
                        &format!("Gave {} x{}", items::item_name(id), count),
                        false,
                        comp,
                    ));
                }
            }
            "summon" if parts.len() >= 2 => {
                let raw_name = parts[1].to_ascii_lowercase();
                let clean = raw_name.strip_prefix("minecraft:").unwrap_or(&raw_name);
                let kind = match clean {
                    "pig" => Some(MobKind::Pig),
                    "cow" => Some(MobKind::Cow),
                    "sheep" => Some(MobKind::Sheep),
                    "chicken" => Some(MobKind::Chicken),
                    "zombie" => Some(MobKind::Zombie),
                    "skeleton" => Some(MobKind::Skeleton),
                    "creeper" => Some(MobKind::Creeper),
                    "spider" => Some(MobKind::Spider),
                    _ => None,
                };
                if let Some(k) = kind {
                    let eid = self.alloc_entity_id();
                    let uuid = Uuid::new_v4();
                    let (mx, my, mz) = if parts.len() >= 5 {
                        (
                            parts[2].parse::<f64>().unwrap_or(px + 2.0),
                            parts[3].parse::<f64>().unwrap_or(py),
                            parts[4].parse::<f64>().unwrap_or(pz),
                        )
                    } else {
                        (px + 2.0, py, pz)
                    };
                    let mob = WorldMob::new(eid, uuid, k, dim, mx, my, mz);
                    guard.broadcast_dim(
                        dim,
                        encode_spawn_entity(eid, uuid, mob.entity_type(), mx, my, mz, 0.0, 0.0, comp),
                    );
                    guard.mobs.push(mob);
                    let _ = tx.try_send(encode_system_chat(
                        &format!("Summoned {:?} (entity #{eid})", k),
                        false,
                        comp,
                    ));
                }
            }
            "damage" if parts.len() >= 2 => {
                if let Ok(amt) = parts[1].parse::<f32>() {
                    self.damage_player_locked(&mut guard, entity_id, amt, damage_type_id::GENERIC, None, None);
                }
            }
            "heal" => {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    p.vitals.health = 20.0;
                    p.vitals.food = 20;
                    p.vitals.saturation = 5.0;
                    let _ = tx.try_send(encode_set_health(20.0, 20, 5.0, comp));
                }
            }
            "kill" => {
                self.damage_player_locked(
                    &mut guard,
                    entity_id,
                    1000.0,
                    damage_type_id::OUT_OF_WORLD,
                    None,
                    None,
                );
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
                let off = if parts.len() >= 5 && (parts[1].starts_with('@') || parts[1].parse::<f64>().is_err()) {
                    2
                } else {
                    1
                };
                if parts.len() >= off + 3 {
                    if let (Ok(x), Ok(y), Ok(z)) = (
                        parts[off].parse::<f64>(),
                        parts[off + 1].parse::<f64>(),
                        parts[off + 2].parse::<f64>(),
                    ) {
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            p.x = x;
                            p.y = y;
                            p.z = z;
                        }
                        let _ = tx.try_send(encode_sync_player_position(2, x, y, z, 0.0, 0.0, comp));
                    }
                }
            }
            "clear" => {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let _ = p.inventory.clear_and_drain();
                    let sid = p.inventory.next_state_id();
                    let _ = tx.try_send(encode_container_set_content(
                        0,
                        sid,
                        &p.inventory.slots,
                        ItemStack::EMPTY,
                        comp,
                    ));
                }
                guard.survival_dirty = true;
            }
            "xp" if parts.len() >= 2 => {
                let idx = if parts[1] == "add" && parts.len() >= 3 {
                    if parts[2].starts_with('@') && parts.len() >= 4 { 3 } else { 2 }
                } else {
                    1
                };
                if let Ok(amt) = parts[idx].parse::<i32>() {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.vitals.add_xp(amt);
                        let _ = tx.try_send(encode_set_experience(
                            p.vitals.xp_progress,
                            p.vitals.xp_level,
                            p.vitals.xp_total,
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                }
            }
            "weather" if parts.len() >= 2 => {
                let ev = match parts[1] {
                    "clear" => Some((1u8, 0.0f32)), // end rain
                    "rain" => Some((2u8, 0.0f32)),  // begin rain
                    "thunder" => Some((2u8, 0.0f32)),
                    _ => None,
                };
                if let Some((e, v)) = ev {
                    let pkt = encode_game_event(e, v, comp);
                    for p in guard.players.values() {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                }
            }
            "spawnpoint" => {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    p.bed_spawn = Some((p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32));
                }
                let _ = tx.try_send(encode_system_chat("Set spawn point", false, comp));
            }
            "hunger" if parts.len() >= 2 => {
                if let Ok(f) = parts[1].parse::<i32>() {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.vitals.food = f.clamp(0, 20);
                        p.vitals.saturation = 0.0;
                        let _ = tx.try_send(encode_set_health(p.vitals.health, p.vitals.food, 0.0, comp));
                    }
                }
            }
            _ => {
                let _ = tx.try_send(encode_system_chat(
                    "Commands: /seed, /who, /list, /getblock, /setblock, /give, /clear, /xp, /weather, /spawnpoint, /summon, /dim, /damage, /heal, /kill, /gamemode, /time, /tp",
                    false,
                    comp,
                ));
            }
        }
    }

    /// Execute ONE 50ms survival simulation tick for this active tenant with exact per-subsystem timing!
    pub fn tick(
        &self,
        global_tick: u64,
        hibernate_grace_ticks: u64,
        interner: &SectionInterner,
    ) -> TenantTickResult {
        let mut guard = self.inner.lock();
        self.last_active_tick.store(global_tick, Ordering::Relaxed);
        let mut timings = SubsystemTimings::default();

        if guard.players.is_empty() {
            if self.pinned_hot.load(Ordering::Relaxed) {
                return TenantTickResult {
                    should_hibernate: false,
                    dirty_deltas: Vec::new(),
                    meta_snapshot: None,
                    survival_save: None,
                    timings,
                };
            }
            let since = *guard.empty_since_tick.get_or_insert(global_tick);
            if global_tick.saturating_sub(since) >= hibernate_grace_ticks {
                let deltas = guard.world.take_dirty_deltas();
                let meta = guard.meta.clone();
                let sv = if guard.survival_dirty {
                    guard.survival_dirty = false;
                    Some(guard.build_survival_save())
                } else {
                    None
                };
                return TenantTickResult {
                    should_hibernate: true,
                    dirty_deltas: deltas,
                    meta_snapshot: Some(meta),
                    survival_save: sv,
                    timings,
                };
            }
            return TenantTickResult {
                should_hibernate: false,
                dirty_deltas: Vec::new(),
                meta_snapshot: None,
                survival_save: None,
                timings,
            };
        }

        guard.meta.world_age += 1;
        guard.meta.time_of_day = (guard.meta.time_of_day + 1) % 24_000;
        let comp = self.compression;

        if guard.meta.world_age % 20 == 0 {
            let tpkt = encode_update_time(guard.meta.world_age, guard.meta.time_of_day, true, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(tpkt.clone());
            }
        }

        if global_tick % 200 == (self.tenant_hash % 200) {
            let ka = encode_keep_alive_cb(global_tick as i64, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(ka.clone());
            }
        }

        // 1. Scheduled block ticks across active dimensions (gravity, fluids, redstone, buttons, crops)
        for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
            let has_ticks = guard
                .world_for(dim)
                .map(|w| w.scheduled_tick_count() > 0)
                .unwrap_or(false);
            if has_ticks {
                let ev = guard
                    .world_for_mut(dim)
                    .process_scheduled_ticks_full(global_tick, interner);
                timings.fluids_ns += ev.fluids_ns;
                timings.redstone_ns += ev.redstone_ns;
                self.broadcast_world_events_locked(&mut guard, dim, ev);
            }
        }

        // 2. Tick active Furnaces (200-tick smelting + lit block state + live CONTAINER_SET_DATA sync!)
        if !guard.block_entities.is_empty() {
            let t0 = Instant::now();
            let mut lit_flips: Vec<(Dimension, BlockPos, bool)> = Vec::new();
            let mut dirty_furnaces: Vec<(Dimension, BlockPos, u16, u16, u16, u16, ItemStack, ItemStack, ItemStack)> = Vec::new();
            for (&(dim, pos), be) in &mut guard.block_entities {
                if let BlockEntityState::Furnace(f) = be {
                    if f.is_lit() || !f.input.is_empty() {
                        let (flipped, now_lit, dirty) = f.tick();
                        if flipped {
                            lit_flips.push((dim, pos, now_lit));
                        }
                        if dirty {
                            dirty_furnaces.push((
                                dim,
                                pos,
                                f.lit_time_remaining,
                                f.lit_total_time,
                                f.cook_time_spent,
                                f.cook_total_time,
                                f.input,
                                f.fuel,
                                f.output,
                            ));
                        }
                    }
                }
            }
            for (dim, pos, now_lit) in lit_flips {
                let st = if now_lit {
                    blocks::FURNACE_LIT
                } else {
                    blocks::FURNACE_UNLIT
                };
                if guard.world_for_mut(dim).set_block_raw(pos, st, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pos, st as i32, comp));
                }
            }
            if !dirty_furnaces.is_empty() {
                guard.survival_dirty = true;
                for p in guard.players.values_mut() {
                    if let Some(OpenWindow {
                        window_id,
                        kind: OpenWindowKind::Furnace { pos: fpos },
                    }) = &p.open_window
                    {
                        for &(dim, pos, lit_r, lit_t, cook_s, cook_t, inp, fuel, out) in &dirty_furnaces {
                            if p.dimension == dim && *fpos == pos {
                                let wid = *window_id;
                                if global_tick % 5 == 0 || cook_s == 0 {
                                    let _ = p.tx.try_send(encode_container_set_data(wid, 0, lit_r as i16, comp));
                                    let _ = p.tx.try_send(encode_container_set_data(wid, 1, lit_t as i16, comp));
                                    let _ = p.tx.try_send(encode_container_set_data(wid, 2, cook_s as i16, comp));
                                    let _ = p.tx.try_send(encode_container_set_data(wid, 3, cook_t as i16, comp));
                                }
                                if cook_s == 0 {
                                    let sid = p.inventory.next_state_id();
                                    let _ = p.tx.try_send(encode_container_set_slot(wid, sid, 0, inp, comp));
                                    let _ = p.tx.try_send(encode_container_set_slot(wid, sid, 1, fuel, comp));
                                    let _ = p.tx.try_send(encode_container_set_slot(wid, sid, 2, out, comp));
                                }
                            }
                        }
                    }
                }
            }
            timings.furnaces_ns += t0.elapsed().as_nanos() as u64;
        }

        // 3. Survival Player Vitals (i-frames, hunger/regen, drowning, lava/fire, portal cooldown)
        {
            let t0 = Instant::now();
            let diff = guard.settings.difficulty;
            let player_ids: Vec<i32> = guard.players.keys().copied().collect();
            let mut env_hits: Vec<(i32, f32, i32)> = Vec::new();
            for eid in player_ids {
                let Some((dim, x, y, z, gm)) = guard
                    .players
                    .get(&eid)
                    .map(|p| (p.dimension, p.x, p.y, p.z, p.gamemode))
                else {
                    continue;
                };
                let foot_b = guard
                    .world_for(dim)
                    .map(|w| w.get_block(BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32)))
                    .unwrap_or(blocks::AIR);
                let head_b = guard
                    .world_for(dim)
                    .map(|w| w.get_block(BlockPos::new(x.floor() as i32, (y + 1.5).floor() as i32, z.floor() as i32)))
                    .unwrap_or(blocks::AIR);
                let in_water = blocks::is_water(head_b);
                let in_lava = blocks::is_lava(foot_b) || blocks::is_lava(head_b);
                let void_y = guard.world_for(dim).map(|w| w.dimension.min_y() - 32).unwrap_or(-96) as f64;

                if let Some(p) = guard.players.get_mut(&eid) {
                    if p.portal_cooldown > 0 {
                        p.portal_cooldown -= 1;
                    }
                    if y < void_y {
                        env_hits.push((eid, 4.0, damage_type_id::OUT_OF_WORLD));
                    } else if let Some((dmg, dtype)) = p.vitals.tick(diff, in_water, in_lava, gm == 1) {
                        env_hits.push((eid, dmg, dtype));
                    }
                    if p.vitals.dirty_health {
                        let _ = p.tx.try_send(encode_set_health(
                            p.vitals.health,
                            p.vitals.food,
                            p.vitals.saturation,
                            comp,
                        ));
                        p.vitals.dirty_health = false;
                    }
                }
            }
            for (eid, dmg, dtype) in env_hits {
                self.damage_player_locked(&mut guard, eid, dmg, dtype, None, None);
            }
            timings.vitals_ns += t0.elapsed().as_nanos() as u64;
        }

        // 4. Primed TNT Fuses & Explosions
        if !guard.primed_tnts.is_empty() {
            let mut exploded = Vec::new();
            for i in (0..guard.primed_tnts.len()).rev() {
                if guard.primed_tnts[i].fuse_ticks <= 1 {
                    exploded.push(guard.primed_tnts.remove(i));
                } else {
                    guard.primed_tnts[i].fuse_ticks -= 1;
                }
            }
            for tnt in exploded {
                guard.broadcast_dim(tnt.dimension, encode_remove_entities(&[tnt.entity_id], comp));
                self.detonate_explosion_locked(
                    &mut guard,
                    tnt.dimension,
                    BlockPos::new(tnt.x.floor() as i32, tnt.y.floor() as i32, tnt.z.floor() as i32),
                    4.0,
                    global_tick,
                    interner,
                );
            }
        }

        // 5. Goal-Driven Mob AI (passive wander/panic, hostile chase/melee, Creeper fuse, daylight burn, night spawns)
        {
            let t0 = Instant::now();
            let diff = guard.settings.difficulty;
            let is_night = guard.meta.time_of_day >= 13_000 && guard.meta.time_of_day <= 23_000;

            // Nighttime hostile spawning near survival players (capped at 6 mobs/tenant for density!)
            if is_night
                && diff > 0
                && guard.settings.spawn_monsters
                && guard.mobs.len() < 6
                && global_tick % 200 == 0
            {
                if let Some((dim, px, pz)) = guard
                    .players
                    .values()
                    .find(|p| p.gamemode == 0 && p.dimension == Dimension::Overworld)
                    .map(|p| (p.dimension, p.x, p.z))
                {
                    let h = global_tick.wrapping_mul(6364136223846793005) ^ self.tenant_hash;
                    let kind = match h % 4 {
                        0 => MobKind::Zombie,
                        1 => MobKind::Skeleton,
                        2 => MobKind::Creeper,
                        _ => MobKind::Spider,
                    };
                    let angle = ((h >> 8) & 0xFF) as f64 / 256.0 * std::f64::consts::TAU;
                    let mx = px + angle.cos() * 14.0;
                    let mz = pz + angle.sin() * 14.0;
                    let my = (surface_height(guard.meta.seed, mx.floor() as i32, mz.floor() as i32) + 1) as f64;
                    let eid = self.alloc_entity_id();
                    let uuid = Uuid::new_v4();
                    let mob = WorldMob::new(eid, uuid, kind, dim, mx, my, mz);
                    guard.broadcast_dim(
                        dim,
                        encode_spawn_entity(eid, uuid, mob.entity_type(), mx, my, mz, 0.0, 0.0, comp),
                    );
                    guard.mobs.push(mob);
                }
            }

            if !guard.mobs.is_empty() && (global_tick % 2 == 0) {
                let player_targets: Vec<(i32, Dimension, f64, f64, f64, bool)> = guard
                    .players
                    .values()
                    .map(|p| (p.entity_id, p.dimension, p.x, p.y, p.z, p.gamemode == 0 && !p.vitals.is_dead))
                    .collect();

                let mut mob_pkts: Vec<(Dimension, Bytes)> = Vec::new();
                let mut mob_attacks: Vec<(i32, i32, f32, (f64, f64, f64))> = Vec::new();
                let mut skel_shots: Vec<(i32, Dimension, f64, f64, f64, f64, f64, f64)> = Vec::new();
                let mut creeper_blasts: Vec<(usize, Dimension, BlockPos)> = Vec::new();
                let mut burned_dead: Vec<usize> = Vec::new();
                let seed = guard.meta.seed;

                for idx in 0..guard.mobs.len() {
                    let mob = &mut guard.mobs[idx];
                    if mob.invulnerable_ticks > 0 {
                        mob.invulnerable_ticks = mob.invulnerable_ticks.saturating_sub(2);
                    }
                    if mob.attack_cooldown > 0 {
                        mob.attack_cooldown = mob.attack_cooldown.saturating_sub(2);
                    }

                    // Daylight undead burning (Zombies & Skeletons)
                    if !is_night && mob.dimension == Dimension::Overworld && mob.kind.burns_in_daylight() && global_tick % 20 == 0 {
                        mob.health -= 2.0;
                        mob_pkts.push((mob.dimension, encode_hurt_animation(mob.entity_id, 0.0, comp)));
                        if mob.health <= 0.0 {
                            burned_dead.push(idx);
                            continue;
                        }
                    }

                    // Target selection for hostile mobs (within 16 blocks of a survival player)
                    if mob.kind.is_hostile() && diff > 0 {
                        let mut best_target: Option<(i32, f64, f64, f64, f64)> = None;
                        for &(pid, pdim, px, py, pz, valid) in &player_targets {
                            if !valid || pdim != mob.dimension {
                                continue;
                            }
                            let d2 = (px - mob.x).powi(2) + (py - mob.y).powi(2) + (pz - mob.z).powi(2);
                            if d2 <= 256.0 && best_target.map(|b| d2 < b.4).unwrap_or(true) {
                                best_target = Some((pid, px, py, pz, d2));
                            }
                        }

                        if let Some((pid, px, _py, pz, d2)) = best_target {
                            mob.goal = AiGoal::ChasePlayer { target_eid: pid };
                            let dx = px - mob.x;
                            let dz = pz - mob.z;
                            let dist = (dx * dx + dz * dz).sqrt().max(1e-4);
                            mob.yaw = (-dx).atan2(dz).to_degrees() as f32;

                            // Creeper 30-tick fuse within 3.2 blocks; Skeleton ranged arrows (4..15 blocks); Melee <= 2 blocks!
                            if mob.kind == MobKind::Creeper {
                                if d2 <= 10.24 {
                                    mob.creeper_fuse += 2;
                                    if mob.creeper_fuse >= 30 {
                                        creeper_blasts.push((
                                            idx,
                                            mob.dimension,
                                            BlockPos::new(mob.x.floor() as i32, mob.y.floor() as i32, mob.z.floor() as i32),
                                        ));
                                        continue;
                                    }
                                } else {
                                    mob.creeper_fuse = mob.creeper_fuse.saturating_sub(2);
                                }
                            } else if mob.kind == MobKind::Skeleton && d2 <= 225.0 && mob.attack_cooldown == 0 {
                                mob.attack_cooldown = 40;
                                let spd = 1.6;
                                let vx = (dx / dist) * spd;
                                let vz = (dz / dist) * spd;
                                let vy = ((_py + 1.0 - (mob.y + 1.5)) / dist) * spd + 0.12;
                                skel_shots.push((mob.entity_id, mob.dimension, mob.x, mob.y + 1.5, mob.z, vx, vy, vz));
                            } else if d2 <= 4.0 && mob.attack_cooldown == 0 {
                                let dmg = mob.kind.melee_damage(diff);
                                if dmg > 0.0 {
                                    mob.attack_cooldown = 20;
                                    let kb = knockback_vector(mob.x, mob.z, px, pz, false);
                                    mob_attacks.push((mob.entity_id, pid, dmg, kb));
                                }
                            }

                            if d2 > 2.25 {
                                let spd = mob.kind.move_speed();
                                mob.vx = (dx / dist) * spd;
                                mob.vz = (dz / dist) * spd;
                            } else {
                                mob.vx = 0.0;
                                mob.vz = 0.0;
                            }
                        } else {
                            mob.creeper_fuse = 0;
                            mob.goal = AiGoal::Wander;
                        }
                    }

                    // Passive Wander / Panic Flee
                    match mob.goal {
                        AiGoal::PanicFlee { ticks_left } => {
                            // Damp knockback into normal vanilla panic flee speed
                            let cur_spd = (mob.vx * mob.vx + mob.vz * mob.vz).sqrt();
                            let flee_spd = mob.kind.move_speed() * 1.35;
                            if cur_spd > flee_spd {
                                let scale = flee_spd / cur_spd;
                                mob.vx *= scale;
                                mob.vz *= scale;
                            }
                            if ticks_left <= 2 {
                                mob.goal = AiGoal::Wander;
                            } else {
                                mob.goal = AiGoal::PanicFlee {
                                    ticks_left: ticks_left - 2,
                                };
                            }
                        }
                        AiGoal::Idle | AiGoal::Wander => {
                            if mob.move_timer == 0 {
                                let h = (global_tick.wrapping_mul(6364136223846793005)
                                    ^ (mob.entity_id as u64))
                                    .wrapping_add(seed);
                                let angle = ((h & 0xFF) as f64 / 256.0) * std::f64::consts::TAU;
                                let spd = mob.kind.move_speed();
                                mob.vx = angle.cos() * spd;
                                mob.vz = angle.sin() * spd;
                                mob.yaw = angle.to_degrees() as f32;
                                mob.move_timer = 15 + ((h >> 8) % 25) as u16;
                            } else {
                                mob.move_timer = mob.move_timer.saturating_sub(1);
                            }
                        }
                        AiGoal::ChasePlayer { .. } => {}
                    }

                    if mob.vx.abs() > 1e-4 || mob.vz.abs() > 1e-4 {
                        let nx = mob.x + mob.vx;
                        let nz = mob.z + mob.vz;
                        let dim = mob.dimension;
                        let cur_y = mob.y;
                        let new_y = guard
                            .world_for(dim)
                            .and_then(|w| resolve_mob_ground_y(w, nx, cur_y, nz))
                            .unwrap_or_else(|| (surface_height(seed, nx.floor() as i32, nz.floor() as i32) + 1) as f64);
                        let mob = &mut guard.mobs[idx];
                        mob.x = nx;
                        mob.y = new_y;
                        mob.z = nz;
                        mob_pkts.push((
                            dim,
                            encode_teleport_entity(mob.entity_id, mob.x, mob.y, mob.z, mob.yaw, 0.0, true, comp),
                        ));
                    }
                }

                for (dim, pkt) in mob_pkts {
                    guard.broadcast_dim(dim, pkt);
                }
                for (mob_eid, pid, dmg, kb) in mob_attacks {
                    self.damage_player_locked(
                        &mut guard,
                        pid,
                        dmg,
                        damage_type_id::MOB_ATTACK,
                        Some(mob_eid),
                        Some(kb),
                    );
                }
                for (sid, dim, sx, sy, sz, vx, vy, vz) in skel_shots {
                    self.spawn_arrow_locked(&mut guard, sid, dim, sx, sy, sz, vx, vy, vz, 3.0);
                }

                // Remove creepers & burned undead in reverse index order
                let mut to_remove: Vec<usize> = burned_dead;
                for &(idx, _, _) in &creeper_blasts {
                    to_remove.push(idx);
                }
                to_remove.sort_unstable();
                to_remove.dedup();
                for idx in to_remove.into_iter().rev() {
                    if idx < guard.mobs.len() {
                        let dead = guard.mobs.remove(idx);
                        guard.broadcast_dim(dead.dimension, encode_remove_entities(&[dead.entity_id], comp));
                    }
                }
                for (_, dim, pos) in creeper_blasts {
                    self.detonate_explosion_locked(&mut guard, dim, pos, 3.0, global_tick, interner);
                }
            }
            timings.mob_ai_ns += t0.elapsed().as_nanos() as u64;
        }

        // 5b. Arrow Projectiles (Bow & Skeleton arrows): gravity, drag, entity & solid block impact!
        if !guard.arrows.is_empty() {
            let mut remove_arrows: Vec<usize> = Vec::new();
            let mut player_hits: Vec<(i32, i32, f32, (f64, f64, f64))> = Vec::new();
            let mut mob_hits: Vec<(usize, i32, f32, (f64, f64, f64))> = Vec::new();

            for i in 0..guard.arrows.len() {
                let (dim, shooter, dmg, nx, ny, nz, vx, vz, eid) = {
                    let a = &mut guard.arrows[i];
                    a.age_ticks += 1;
                    a.x += a.vx;
                    a.y += a.vy;
                    a.z += a.vz;
                    a.vx *= 0.99;
                    a.vz *= 0.99;
                    a.vy = a.vy * 0.99 - 0.05;
                    (a.dimension, a.shooter_id, a.damage, a.x, a.y, a.z, a.vx, a.vz, a.entity_id)
                };
                if guard.arrows[i].age_ticks > 160 {
                    remove_arrows.push(i);
                    continue;
                }
                let hit_block = guard
                    .world_for(dim)
                    .map(|w| blocks::is_solid_collision(w.get_block(BlockPos::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32))))
                    .unwrap_or(false);
                if hit_block {
                    remove_arrows.push(i);
                    continue;
                }

                // Check Player hit
                let mut hit = false;
                for p in guard.players.values() {
                    if p.entity_id == shooter || p.dimension != dim || p.vitals.is_dead {
                        continue;
                    }
                    let d2 = (p.x - nx).powi(2) + (p.y + 0.9 - ny).powi(2) + (p.z - nz).powi(2);
                    if d2 <= 1.2 {
                        player_hits.push((p.entity_id, shooter, dmg, (vx * 0.25, 0.28, vz * 0.25)));
                        remove_arrows.push(i);
                        hit = true;
                        break;
                    }
                }
                if hit {
                    continue;
                }
                // Check Mob hit
                for (mi, m) in guard.mobs.iter().enumerate() {
                    if m.entity_id == shooter || m.dimension != dim {
                        continue;
                    }
                    let d2 = (m.x - nx).powi(2) + (m.y + 0.9 - ny).powi(2) + (m.z - nz).powi(2);
                    if d2 <= 1.4 {
                        mob_hits.push((mi, shooter, dmg, (vx * 0.25, 0.28, vz * 0.25)));
                        remove_arrows.push(i);
                        hit = true;
                        break;
                    }
                }
                if !hit {
                    guard.broadcast_dim(dim, encode_teleport_entity(eid, nx, ny, nz, 0.0, 0.0, false, comp));
                }
            }

            for idx in remove_arrows.into_iter().rev() {
                let a = guard.arrows.remove(idx);
                guard.broadcast_dim(a.dimension, encode_remove_entities(&[a.entity_id], comp));
            }
            for (pid, shooter, dmg, kb) in player_hits {
                self.damage_player_locked(&mut guard, pid, dmg, damage_type_id::ARROW, Some(shooter), Some(kb));
            }
            let mut dead_mobs: Vec<(usize, i32)> = Vec::new();
            for (mi, shooter, dmg, (kx, ky, kz)) in mob_hits {
                if let Some(m) = guard.mobs.get_mut(mi) {
                    if m.invulnerable_ticks <= 10 {
                        m.health -= dmg;
                        m.invulnerable_ticks = 20;
                        let eid = m.entity_id;
                        let dim = m.dimension;
                        let died = m.health <= 0.0;
                        guard.broadcast_dim(dim, encode_damage_event(eid, damage_type_id::ARROW, Some(shooter), Some(shooter), comp));
                        guard.broadcast_dim(dim, encode_hurt_animation(eid, 0.0, comp));
                        guard.broadcast_dim(dim, encode_set_entity_motion(eid, kx, ky, kz, comp));
                        if died {
                            dead_mobs.push((mi, shooter));
                        }
                    }
                }
            }
            dead_mobs.sort_by_key(|&(i, _)| i);
            dead_mobs.dedup_by_key(|x| x.0);
            for (mi, shooter) in dead_mobs.into_iter().rev() {
                if mi < guard.mobs.len() {
                    let dead = guard.mobs.remove(mi);
                    guard.broadcast_dim(dead.dimension, encode_entity_event(dead.entity_id, 3, comp));
                    guard.broadcast_dim(dead.dimension, encode_remove_entities(&[dead.entity_id], comp));
                    let (drops, xp) = dead.kind.death_drops();
                    for it in drops {
                        self.spawn_dropped_item_locked(&mut guard, dead.dimension, it, dead.x, dead.y + 0.3, dead.z);
                    }
                    if let Some(p) = guard.players.get_mut(&shooter) {
                        p.vitals.add_xp(xp);
                        let _ = p.tx.try_send(encode_set_experience(
                            p.vitals.xp_progress,
                            p.vitals.xp_level,
                            p.vitals.xp_total,
                            comp,
                        ));
                    }
                }
            }
        }

        // 6. Dropped Item Entities: auto-pickup by nearby players + 5-min despawn
        if !guard.dropped_items.is_empty() {
            let t0 = Instant::now();
            let mut picked_up: Vec<(usize, i32, i32, Dimension, ItemStack)> = Vec::new();
            let mut despawned: Vec<(usize, i32, Dimension)> = Vec::new();
            for i in 0..guard.dropped_items.len() {
                let (it_eid, it_dim, it_x, it_y, it_z, it_item) = {
                    let it = &mut guard.dropped_items[i];
                    it.age_ticks = it.age_ticks.saturating_add(1);
                    if it.age_ticks >= 6000 {
                        despawned.push((i, it.entity_id, it.dimension));
                        continue;
                    }
                    if it.pickup_delay > 0 {
                        it.pickup_delay -= 1;
                        continue;
                    }
                    (it.entity_id, it.dimension, it.x, it.y, it.z, it.item)
                };
                for p in guard.players.values() {
                    if p.dimension != it_dim || p.vitals.is_dead {
                        continue;
                    }
                    let d2 = (p.x - it_x).powi(2) + (p.y + 0.5 - it_y).powi(2) + (p.z - it_z).powi(2);
                    if d2 <= 2.5 {
                        picked_up.push((i, it_eid, p.entity_id, it_dim, it_item));
                        break;
                    }
                }
            }
            let mut rm_indices: Vec<usize> = Vec::new();
            for (idx, item_eid, player_eid, dim, stack) in picked_up {
                let rem = guard
                    .players
                    .get_mut(&player_eid)
                    .map(|p| {
                        let r = p.inventory.add_item(stack.item_id, stack.count);
                        if r < stack.count {
                            let sid = p.inventory.next_state_id();
                            let _ = p.tx.try_send(encode_container_set_content(
                                0,
                                sid,
                                &p.inventory.slots,
                                p.inventory.cursor,
                                comp,
                            ));
                        }
                        r
                    })
                    .unwrap_or(stack.count);
                if rem < stack.count {
                    let collected = stack.count - rem;
                    guard.broadcast_dim(
                        dim,
                        encode_take_item_entity(item_eid, player_eid, collected as i32, comp),
                    );
                    if rem == 0 {
                        guard.broadcast_dim(dim, encode_remove_entities(&[item_eid], comp));
                        rm_indices.push(idx);
                    } else {
                        guard.dropped_items[idx].item.count = rem;
                    }
                    guard.survival_dirty = true;
                }
            }
            for (idx, eid, dim) in despawned {
                guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp));
                rm_indices.push(idx);
            }
            rm_indices.sort_unstable();
            rm_indices.dedup();
            for idx in rm_indices.into_iter().rev() {
                if idx < guard.dropped_items.len() {
                    guard.dropped_items.remove(idx);
                }
            }
            timings.items_ns += t0.elapsed().as_nanos() as u64;
        }

        // Periodic durability flush every 200 ticks (10s)
        let mut deltas_out = Vec::new();
        let mut meta_out = None;
        let mut sv_out = None;
        if global_tick.saturating_sub(guard.last_flush_tick) >= 200
            && (!guard.world.dirty_deltas.is_empty() || guard.survival_dirty)
        {
            deltas_out = guard.world.take_dirty_deltas();
            meta_out = Some(guard.meta.clone());
            if guard.survival_dirty {
                sv_out = Some(guard.build_survival_save());
                guard.survival_dirty = false;
            }
            guard.last_flush_tick = global_tick;
        }

        TenantTickResult {
            should_hibernate: false,
            dirty_deltas: deltas_out,
            meta_snapshot: meta_out,
            survival_save: sv_out,
            timings,
        }
    }

    fn detonate_explosion_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        center: BlockPos,
        radius: f32,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let comp = self.compression;
        let destroyed = guard
            .world_for_mut(dim)
            .apply_explosion(center, radius, current_tick, interner);
        for (pos, _old) in destroyed {
            guard.broadcast_dim(dim, encode_block_update(pos, blocks::AIR as i32, comp));
        }
        // Blast damage & knockback to players within 2 * radius
        let cx = center.x as f64 + 0.5;
        let cy = center.y as f64 + 0.5;
        let cz = center.z as f64 + 0.5;
        let max_r = (radius * 2.0) as f64;
        let hits: Vec<(i32, f32, (f64, f64, f64))> = guard
            .players
            .values()
            .filter(|p| p.dimension == dim)
            .filter_map(|p| {
                let dist = ((p.x - cx).powi(2) + (p.y - cy).powi(2) + (p.z - cz).powi(2)).sqrt();
                if dist < max_r {
                    let impact = (1.0 - dist / max_r) as f32;
                    let dmg = ((impact * impact + impact) * 7.0 * radius + 1.0).min(40.0);
                    let kb = knockback_vector(cx, cz, p.x, p.z, true);
                    Some((p.entity_id, dmg, kb))
                } else {
                    None
                }
            })
            .collect();
        for (pid, dmg, kb) in hits {
            self.damage_player_locked(guard, pid, dmg, damage_type_id::EXPLOSION, None, Some(kb));
        }
    }

    pub fn estimated_ram_bytes(&self) -> usize {
        let guard = self.inner.lock();
        let extra_dims = guard
            .nether_world
            .as_ref()
            .map(|w| w.estimated_ram_bytes())
            .unwrap_or(0)
            + guard
                .end_world
                .as_ref()
                .map(|w| w.estimated_ram_bytes())
                .unwrap_or(0);
        std::mem::size_of::<Self>()
            + guard.world.estimated_ram_bytes()
            + extra_dims
            + guard.players.len() * (std::mem::size_of::<ConnectedPlayer>() + 512)
            + guard.mobs.len() * std::mem::size_of::<WorldMob>()
            + guard.dropped_items.len() * std::mem::size_of::<DroppedItemEntity>()
            + guard.block_entities.len() * 256
            + guard.offline_players.len() * 72
    }

    pub fn summary(&self) -> TenantSummary {
        let est_ram = self.estimated_ram_bytes();
        let guard = self.inner.lock();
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
        let est_ram = self.estimated_ram_bytes();
        let guard = self.inner.lock();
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
            scheduled_ticks: guard.world.scheduled_tick_count(),
        }
    }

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
                format!(
                    "{}/{} online: {}",
                    names.len(),
                    guard.meta.max_players,
                    if names.is_empty() {
                        "(none)".into()
                    } else {
                        names.join(", ")
                    }
                )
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
                        if let Some((_, ev)) =
                            guard
                                .world
                                .set_block_with_events(pos, block_id, current_tick, interner)
                        {
                            self.broadcast_world_events_locked(&mut guard, Dimension::Overworld, ev);
                        }
                        format!("Set ({x}, {y}, {z}) = {} (state {block_id})", parts[4])
                    } else {
                        format!("Unknown block: {}", parts[4])
                    }
                } else {
                    "Usage: setblock <x> <y> <z> <block>".into()
                }
            }
            "give" if parts.len() >= 2 => {
                // Support BOTH vanilla `/give @s <item> [count]` and shorthand `/give <item> [count]`
                let (item_arg, count_arg) = if parts[1].starts_with('@') || parts.len() >= 3 && items::item_from_name(parts[1]).is_none() && parts[1].parse::<i32>().is_err() {
                    (parts.get(2).copied().unwrap_or(""), parts.get(3).copied())
                } else {
                    (parts[1], parts.get(2).copied())
                };
                let item_id = item_arg
                    .parse::<i32>()
                    .ok()
                    .or_else(|| items::item_from_name(item_arg));
                let count = count_arg
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1)
                    .clamp(1, 64);
                if let Some(id) = item_id {
                    let n = guard.players.len();
                    for p in guard.players.values_mut() {
                        p.inventory.add_item(id, count);
                        let sid = p.inventory.next_state_id();
                        let _ = p.tx.try_send(encode_container_set_content(
                            0,
                            sid,
                            &p.inventory.slots,
                            p.inventory.cursor,
                            comp,
                        ));
                    }
                    guard.survival_dirty = true;
                    format!("Gave {} x{count} to {n} player(s)", items::item_name(id))
                } else {
                    format!("Unknown item: {}", parts[1])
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
                        self.online_count
                            .store(guard.players.len() as u32, Ordering::Relaxed);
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
            "stats" => {
                format!(
                    "Active mobs={}, dropped_items={}, block_entities={}, scheduled_ticks={}, nether_loaded={}, end_loaded={}",
                    guard.mobs.len(),
                    guard.dropped_items.len(),
                    guard.block_entities.len(),
                    guard.world.scheduled_tick_count(),
                    guard.nether_world.is_some(),
                    guard.end_world.is_some()
                )
            }
            _ => {
                "Commands: say, list, seed, time, getblock, setblock, give, gamemode, kick, kickall, stats"
                    .into()
            }
        };
        guard.push_log("INFO", output.clone());
        output
    }

    pub fn console_logs_snapshot(&self) -> Vec<ConsoleLine> {
        self.inner.lock().console_logs.iter().cloned().collect()
    }
}

/// Helper exposed for redstone/tests.
pub fn debug_received_power(world: &TenantWorld, pos: BlockPos) -> u8 {
    redstone::received_power(world, pos)
}

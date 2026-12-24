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

use crate::combat::{
    armor_enchant_mitigation, attack_cooldown_multiplier, knockback_vector, weapon_enchant_bonuses,
    EffectSyncEvent, PlayerVitals,
};
use crate::inventory::{
    compute_anvil_result_with_rename, compute_grindstone_result, consume_craft_slot,
    default_villager_offers, handle_slot_click, match_crafting_recipe,
    BeaconState, BlockEntityState, BrewingStandState, ChestState, DispenserState, EnchantingState,
    FurnaceState, HopperState, MerchantSession, OpenWindow, OpenWindowKind, PlayerInventory,
};
use crate::mob_ai::{
    resolve_mob_ground_y, step_mob_compositional, ActiveRaid, AiGoal, AiPlayerTarget,
    AreaEffectCloud, ArrowProjectile, DroppedItemEntity, MobExtra, MobStepEvent, PrimedTntEntity,
    ProjectileKind, VehicleEntity, VehicleKind, WorldMob,
};
use crate::pathfinding;
use crate::panel::{now_epoch, AccessLists, ConsoleLine, TenantSettings};
use crate::survival_persist::{
    build_player_survival_record, hydrate_block_entities, serialize_block_entities,
    SavedPlayerSurvival, TenantSurvivalSave,
};
use atomic_data::{entity_flags, item_flags};
use atomic_protocol::ids::{damage_type_id, menu_type};
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_protocol::{ARROW_ENTITY_TYPE_ID, ITEM_ENTITY_TYPE_ID, PRIMED_TNT_ENTITY_TYPE_ID};
use atomic_storage::{PersistedPlayerState, PersistedTenantMeta};
use atomic_world::blocks;
use atomic_world::generator::{spawn_y, spawn_y_dim, surface_height};
use atomic_world::overlay::{
    encode_chunk_from_snapshot_dim, ChunkOverlaySnapshot, SharedChunkWireCache,
    TenantWorld, WorldMutationEvents,
};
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
    /// `ServerPlayerGameMode` digging state (Paper lag-compensated ticks).
    pub dig: DigState,
    pub riding_vehicle: Option<i32>,
    pub is_gliding: bool,
    pub use_item_start_tick: Option<u64>,
    /// Hand of the item being used (0 main, 1 off).
    pub use_hand: u8,
    /// `ItemCooldowns`: (item id, game time the cooldown ends).
    pub item_cooldowns: Vec<(i32, u64)>,
    pub pose: u8,
    pub enchant_seed: i32,
    /// Sparse vanilla attribute overrides (base/modifiers); empty = type defaults.
    pub attributes: Vec<crate::vanilla::attributes::AttrOverride>,
    /// Client-side view of the open block-entity menu (vanilla remote slots/data).
    pub menu_remote: crate::vanilla::menu::MenuRemote,
    /// Vanilla `PlayerChunkSender` pacing for chunks streamed after join.
    pub chunk_sender: ChunkSender,
    pub tx: crate::net::PacketTx,
}

/// `ServerPlayerGameMode` block-breaking state. Paper measures dig time in lag-compensated
/// ticks (`(nanoTime - serverInit) / 50ms`), so a stopped dig keeps progressing in real time.
#[derive(Debug, Default, Clone, Copy)]
pub struct DigState {
    /// `isDestroyingBlock` at `destroyPos` since `destroyProgressStart`.
    pub destroying: Option<(BlockPos, i64)>,
    /// `hasDelayedDestroy` at `delayedDestroyPos` since `delayedTickStart`.
    pub delayed: Option<(BlockPos, i64)>,
    pub last_sent: i32,
}

/// Paper `Level.getLagCompensationTick()`: wall-clock ticks since server start.
pub fn lag_compensation_tick() -> i64 {
    static INIT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let init = INIT.get_or_init(std::time::Instant::now);
    (init.elapsed().as_nanos() / 50_000_000) as i64
}

/// Vanilla `PlayerChunkSender`: chunks wait in `pending` and go out nearest-first in batches
/// sized by the client's acknowledged rate, so gameplay packets are never stuck behind a
/// whole view-distance ring of chunk data.
pub struct ChunkSender {
    pub pending: Vec<ChunkPos>,
    pub desired_per_tick: f32,
    pub quota: f32,
    pub unacked: i32,
    pub max_unacked: i32,
}

impl Default for ChunkSender {
    fn default() -> Self {
        ChunkSender { pending: Vec::new(), desired_per_tick: 9.0, quota: 0.0, unacked: 0, max_unacked: 1 }
    }
}

impl ChunkSender {
    /// `sendNextChunks`: the chunks to send this tick (nearest first), if any.
    pub fn next_batch(&mut self, center: ChunkPos) -> Option<Vec<ChunkPos>> {
        if self.unacked >= self.max_unacked {
            return None;
        }
        let max = self.desired_per_tick.max(1.0);
        self.quota = (self.quota + self.desired_per_tick).min(max);
        if self.quota < 1.0 || self.pending.is_empty() {
            return None;
        }
        let n = (self.quota.floor() as usize).min(self.pending.len());
        let d2 = |c: &ChunkPos| {
            let (dx, dz) = ((c.x - center.x) as i64, (c.z - center.z) as i64);
            dx * dx + dz * dz
        };
        if n < self.pending.len() {
            self.pending.select_nth_unstable_by_key(n, d2);
        }
        let mut batch: Vec<ChunkPos> = self.pending.drain(..n).collect();
        batch.sort_by_key(d2);
        self.unacked += 1;
        self.quota -= batch.len() as f32;
        Some(batch)
    }

    /// `onChunkBatchReceivedByClient`
    pub fn on_batch_received(&mut self, desired: f32) {
        self.unacked = (self.unacked - 1).max(0);
        self.desired_per_tick = if desired.is_nan() { 0.01 } else { desired.clamp(0.01, 64.0) };
        if self.unacked == 0 {
            self.quota = 1.0;
        }
        self.max_unacked = 10;
    }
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
    pub vehicles: Vec<VehicleEntity>,
    pub dropped_items: Vec<DroppedItemEntity>,
    pub primed_tnts: Vec<PrimedTntEntity>,
    pub xp_orbs: Vec<crate::mob_ai::ExperienceOrbEntity>,
    pub falling_blocks: Vec<crate::mob_ai::FallingBlockEntity>,
    /// Weather (`rainLevel`/`thunderLevel` targets set by `/weather`).
    pub raining: bool,
    pub thundering: bool,
    /// Delayed destroys completed during the tick, broken once the lock is released.
    pub pending_player_breaks: Vec<(i32, BlockPos)>,
    pub arrows: Vec<ArrowProjectile>,
    pub area_clouds: Vec<AreaEffectCloud>,
    pub active_raid: Option<ActiveRaid>,
    pub console_logs: VecDeque<ConsoleLine>,
    pub empty_since_tick: Option<u64>,
    pub last_flush_tick: u64,
    pub survival_dirty: bool,
    /// Tenant-scoped vanilla tick rate / freeze / step / sprint state (`/tick`).
    pub tick_rate: crate::vanilla::tick_rate::TickRateState,
    /// Tenant-scoped vanilla game rules (`/gamerule`).
    pub gamerules: crate::vanilla::gamerules::GameRules,
    /// `/execute` source override for the command currently executing (vanilla `CommandSourceStack`).
    pub exec_source: Option<crate::vanilla::args::Source>,
    /// Cross-dimension player teleports requested by commands; applied after the lock is released.
    pub pending_dim_teleports: Vec<(i32, Dimension, (f64, f64, f64), (f32, f32))>,
    /// Vanilla scoreboard (empty = no heap).
    pub scoreboard: crate::vanilla::cmd_misc::Scoreboard,
    /// Vanilla block-entity NBT AtomicMC has no dedicated field for (custom names, locks).
    pub block_entity_extra: FxHashMap<(Dimension, BlockPos), crate::vanilla::nbt::Compound>,
    /// Entities of types without a dedicated simulation (see [`crate::mob_ai::GenericEntity`]).
    pub generic_entities: Vec<crate::mob_ai::GenericEntity>,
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

    /// Split borrow: dropped items (mutable) + a world (shared) for physics.
    pub fn dropped_items_and_world(&mut self, dim: Dimension) -> (&mut Vec<DroppedItemEntity>, &TenantWorld) {
        let w: &TenantWorld = match dim {
            Dimension::Overworld => &self.world,
            Dimension::TheNether => self.nether_world.as_deref().unwrap_or(&self.world),
            Dimension::TheEnd => self.end_world.as_deref().unwrap_or(&self.world),
        };
        (&mut self.dropped_items, w)
    }

    /// `Level.playSound(except, x, y, z, sound, source, volume, pitch)`: heard within
    /// `volume > 1 ? 16 * volume : 16` blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn play_sound(
        &self,
        dim: Dimension,
        at: (f64, f64, f64),
        name: &str,
        source: i32,
        volume: f32,
        pitch: f32,
        except: Option<i32>,
        comp: Option<usize>,
    ) {
        let Some(id) = atomic_data::sound_event_id(name) else { return };
        let range = if volume > 1.0 { 16.0 * volume as f64 } else { 16.0 };
        let mut pkt: Option<Bytes> = None;
        for p in self.players.values() {
            let d2 = (p.x - at.0).powi(2) + (p.y - at.1).powi(2) + (p.z - at.2).powi(2);
            if p.dimension != dim || Some(p.entity_id) == except || d2 >= range * range {
                continue;
            }
            let seed = self.meta.world_age;
            let b = pkt.get_or_insert_with(|| encode_sound(id, source, at, volume, pitch, seed, comp));
            let _ = p.tx.try_send(b.clone());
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
                build_player_survival_record(p.uuid, p.dimension, &p.vitals, &p.inventory, &p.attributes),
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
            entities: crate::vanilla::persist::snapshot_entities(self),
            block_entity_extra: self
                .block_entity_extra
                .iter()
                .map(|(&(d, p), c)| {
                    (
                        d as u8,
                        p.x,
                        p.y,
                        p.z,
                        crate::vanilla::nbt::to_snbt(&crate::vanilla::nbt::Tag::Compound(c.clone())),
                    )
                })
                .collect(),
            gamerules: self.gamerules.non_default(),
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
    /// Lock-free mirror of the tenant's vanilla game time (`meta.world_age`), the clock used to
    /// schedule block ticks from packet/command handlers.
    pub game_time: AtomicU64,
    /// Process-wide shared section interner (immutable chunk section storage).
    pub interner: Arc<SectionInterner>,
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
        interner: Arc<SectionInterner>,
    ) -> Arc<Self> {
        let mut world = TenantWorld::new(meta.seed);
        world.load_deltas(deltas);
        let (saved_entities, saved_be_extra, saved_rules) = survival_save
            .as_ref()
            .map(|sv| (sv.entities.clone(), sv.block_entity_extra.clone(), sv.gamerules.clone()))
            .unwrap_or_default();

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
        if spawn_ambient_mobs && settings.ambient_mobs && settings.spawn_animals && saved_entities.is_empty() {
            let pig_id = atomic_data::entity_id_by_name("pig").unwrap_or(95);
            let cow_id = atomic_data::entity_id_by_name("cow").unwrap_or(28);
            let kinds = [pig_id, cow_id];
            for (i, &etype) in kinds.iter().enumerate() {
                let mx = (i as i32 * 6 - 3) as f64 + 0.5;
                let mz = 4.5;
                let my = (surface_height(meta.seed, mx as i32, mz as i32) + 1) as f64;
                let mut mob = WorldMob::new(
                    1 + i as i32,
                    Uuid::new_v3(&Uuid::NAMESPACE_OID, format!("{tenant_hash}:mob:{i}").as_bytes()),
                    etype,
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

        let rt = Arc::new(Self {
            tenant_hash,
            host,
            compression,
            next_entity_id: AtomicI32::new(10),
            online_count: AtomicU32::new(0),
            last_active_tick: AtomicU64::new(current_tick),
            pinned_hot: AtomicBool::new(false),
            game_time: AtomicU64::new(meta.world_age.max(0) as u64),
            interner,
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
                vehicles: Vec::new(),
                dropped_items: Vec::new(),
                primed_tnts: Vec::new(),
                xp_orbs: Vec::new(),
                falling_blocks: Vec::new(),
                raining: false,
                thundering: false,
                pending_player_breaks: Vec::new(),
                arrows: Vec::new(),
                area_clouds: Vec::new(),
                active_raid: None,
                console_logs,
                empty_since_tick: None,
                last_flush_tick: current_tick,
                survival_dirty: false,
                tick_rate: Default::default(),
                gamerules: Default::default(),
                exec_source: None,
                pending_dim_teleports: Vec::new(),
                scoreboard: Default::default(),
                block_entity_extra: FxHashMap::default(),
                generic_entities: Vec::new(),
            }),
        });
        if !saved_entities.is_empty() || !saved_be_extra.is_empty() || !saved_rules.is_empty() {
            let mut g = rt.inner.lock();
            crate::vanilla::persist::restore_entities(&mut g, &saved_entities, || rt.alloc_entity_id());
            crate::vanilla::persist::restore_world_extras(&mut g, &saved_be_extra, &saved_rules);
        }
        rt
    }

    pub fn online_players(&self) -> usize {
        self.online_count.load(Ordering::Relaxed) as usize
    }

    pub(crate) fn alloc_entity_id(&self) -> i32 {
        self.next_entity_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Add a newly configured player into this isolated tenant (< 40us lock hold; ZERO chunk encoding under lock!).
    pub fn add_player(
        &self,
        uuid: Uuid,
        username: String,
        requested_vd: i32,
        max_vd: i32,
        tx: crate::net::PacketTx,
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
        let mut restored_attributes = Vec::new();

        if let Some(sv) = guard.offline_survival.get(&uuid).cloned() {
            dimension = Dimension::from_u8(sv.dimension);
            inventory = PlayerInventory::from_sparse_vec(&sv.inventory);
            for (idx, it) in &sv.ender_chest {
                if (*idx as usize) < 27 {
                    inventory.ender_chest[*idx as usize] = it.clone().into();
                }
            }
            vitals.health = sv.health.clamp(1.0, 1024.0);
            vitals.food = sv.food.clamp(0, 20);
            vitals.saturation = sv.saturation.clamp(0.0, 20.0);
            match (sv.xp_level, sv.xp_progress) {
                (Some(l), Some(p)) => {
                    vitals.xp_level = l;
                    vitals.xp_progress = p;
                    vitals.xp_total = sv.xp_total;
                }
                _ => vitals.add_xp(sv.xp_total),
            }
            vitals.exhaustion = sv.exhaustion;
            for &(id, amp, dur) in &sv.effects {
                vitals.effects.add(id, amp, dur);
            }
            restored_attributes = sv.attributes.clone();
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
            guard.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_DAYLIGHT_CYCLE),
            comp,
        ));
        // Vanilla `ServerTickRateManager.updateJoiningPlayer`
        header_packets.push(encode_ticking_state(guard.tick_rate.tickrate, guard.tick_rate.frozen, comp));
        header_packets.push(encode_ticking_step(guard.tick_rate.frozen_ticks_to_run, comp));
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
        // Outer ring streams through the paced vanilla chunk sender (snapshotted at send time).
        let mut outer_pending = Vec::with_capacity(chunk_coords.len().saturating_sub(9));
        let mut loaded_chunks = FxHashSet::default();
        loaded_chunks.reserve(chunk_coords.len());

        let world_ref = guard.world_for_mut(dimension);
        for (_, chebyshev, cpos) in chunk_coords {
            loaded_chunks.insert(cpos);
            if chebyshev <= 1 {
                core_chunks.push((cpos, world_ref.snapshot_chunk_overlay(cpos)));
            } else {
                outer_pending.push(cpos);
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
                dig: DigState::default(),
                riding_vehicle: None,
                is_gliding: false,
                use_item_start_tick: None,
                use_hand: 0,
                item_cooldowns: Vec::new(),
                pose: 0,
                enchant_seed: (self.tenant_hash ^ (entity_id as u64)).wrapping_mul(2654435761) as i32,
                attributes: restored_attributes,
                menu_remote: Default::default(),
                // The phase-1 core batch is the first unacknowledged batch.
                chunk_sender: ChunkSender { pending: outer_pending, unacked: 1, ..Default::default() },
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

        // Vanilla saves every player's full state (no "default state" shortcut).
        guard.offline_survival.insert(
            removed.uuid,
            build_player_survival_record(
                removed.uuid,
                removed.dimension,
                &removed.vitals,
                &removed.inventory,
                &removed.attributes,
            ),
        );
        guard.survival_dirty = true;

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

    pub(crate) fn spawn_dropped_item_locked(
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
            // ItemEntity(level, x, y, z, stack): random(-0.1..0.1), 0.2, random(-0.1..0.1)
            vx: rnd_unit(eid as u64 ^ 0xA1) * 0.2 - 0.1,
            vy: 0.2,
            vz: rnd_unit(eid as u64 ^ 0xB7) * 0.2 - 0.1,
            on_ground: false,
            tick_count: 0,
            in_water: false,
            water_h: 0.0,
            lava_h: 0.0,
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
        // PrimedTnt(level, x, y, z, owner): random horizontal kick + 0.2 up
        let ang = rnd_unit(eid as u64 ^ 0x7A7) * std::f64::consts::TAU;
        let (vx, vy, vz) = (-ang.sin() * 0.02, 0.2, -ang.cos() * 0.02);
        guard.broadcast_dim(dim, encode_set_entity_motion(eid, vx, vy, vz, self.compression));
        guard.primed_tnts.push(PrimedTntEntity {
            entity_id: eid,
            uuid,
            dimension: dim,
            x,
            y,
            z,
            fuse_ticks: 80,
            vx,
            vy,
            vz,
            on_ground: false,
        });
    }

    pub(crate) fn broadcast_world_events_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        ev: WorldMutationEvents,
    ) {
        let comp = self.compression;
        let mut light_dirty_chunk: Option<ChunkPos> = None;
        for (pos, st) in ev.block_updates {
            if !blocks::is_fluid(st) && atomic_data::state_luminance(st) > 0 {
                light_dirty_chunk = Some(ChunkPos::from_block(pos.x, pos.z));
            }
            guard.broadcast_dim(dim, encode_block_update(pos, st as i32, comp));
        }
        if let Some(cpos) = light_dirty_chunk {
            // Recompute & broadcast real MC 1.21.8 LIGHT_UPDATE (0x2A) for light-emitting block changes!
            let interner = SectionInterner::new();
            let seed = guard.meta.seed;
            let snap = guard.world_for(dim).map(|w| w.snapshot_chunk_overlay(cpos));
            if let Some(snap) = snap {
                let mut cg = atomic_world::generator::generate_chunk_dim(dim, seed, cpos, &interner);
                match snap {
                    ChunkOverlaySnapshot::Sparse(deltas) => {
                        let min_y = dim.min_y();
                        for (k, st) in deltas {
                            let (lx, y, lz) = atomic_world::overlay::unpack_local_pos(k, min_y);
                            let sec_idx = ((y - min_y) / 16) as usize;
                            let ly = ((y - min_y) % 16) as usize;
                            if let Some(sec_arc) = cg.sections.get_mut(sec_idx) {
                                let mut s = (**sec_arc).clone();
                                s.set(lx, ly, lz, st);
                                *sec_arc = Arc::new(s);
                            }
                        }
                    }
                    ChunkOverlaySnapshot::Materialized(secs) => {
                        cg.sections = secs;
                    }
                    ChunkOverlaySnapshot::Unmodified => {}
                }
                let light = guard
                    .world_for(dim)
                    .map(|w| atomic_world::lighting::compute_chunk_light_for_world(w, cpos, &cg.sections))
                    .unwrap_or_else(|| atomic_world::lighting::compute_chunk_light(dim, &cg.sections));
                guard.broadcast_dim(
                    dim,
                    atomic_world::generator::encode_light_update_packet(cpos, &light, comp),
                );
            }
        }
        for tnt_pos in ev.ignited_tnt {
            self.spawn_primed_tnt_locked(guard, dim, tnt_pos);
        }
        // Blocks broken by block updates (Level.destroyBlock): break particles + drops
        for (pos, old) in ev.destroyed {
            guard.broadcast_dim(dim, encode_level_event(2001, pos, old as i32, false, comp));
            let seed = guard.meta.world_age as u64 ^ ((pos.x as u64) << 20) ^ (pos.z as u64);
            for it in blocks::roll_block_survival_drops(old, ItemStack::EMPTY, seed) {
                self.spawn_dropped_item_locked(guard, dim, it, pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
            }
        }
        // Block.dropResources without break particles (fluid wash-out, leaf decay, rails)
        for (pos, old) in ev.drops {
            let seed = guard.meta.world_age as u64 ^ ((pos.x as u64) << 20) ^ (pos.z as u64) ^ 0x5bd1;
            for it in blocks::roll_block_survival_drops(old, ItemStack::EMPTY, seed) {
                self.spawn_dropped_item_locked(guard, dim, it, pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
            }
        }
        for (id, pos, data) in ev.level_events {
            guard.broadcast_dim(dim, encode_level_event(id, pos, data, false, comp));
        }
        for (name, pos, volume, pitch) in ev.sounds {
            let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
            guard.play_sound(dim, at, name, SOUND_BLOCKS, volume, pitch, None, comp);
        }
        for pos in ev.entity_checks {
            self.block_entity_check_locked(guard, dim, pos);
        }
        for (pos, id, param, block) in ev.block_events {
            guard.broadcast_dim(dim, encode_block_event(pos, id, param, block as i32, comp));
        }
        for (pos, state) in ev.falling_blocks {
            let (x, y, z) = (pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5);
            self.spawn_falling_block_locked(guard, dim, (x, y, z), (0.0, 0.0, 0.0), state, true, None);
        }
        // DispenserBlock.dispenseFrom for dispensers/droppers whose scheduled tick fired
        for dpos in ev.triggered_dispensers {
            self.dispense_from_locked(guard, dim, dpos);
        }
    }

    /// Copy game rules, weather and time of day into the per-dimension block engine state.
    fn refresh_level_env_locked(&self, guard: &mut TenantInner) {
        use crate::vanilla::gamerules::rule;
        let (darken, celestial) = sky_darken_and_angle(guard);
        let day = guard.meta.time_of_day.rem_euclid(24_000);
        let r = &guard.gamerules;
        let env = atomic_world::overlay::LevelEnv {
            water_source_conversion: r.get_bool(rule::WATER_SOURCE_CONVERSION),
            lava_source_conversion: r.get_bool(rule::LAVA_SOURCE_CONVERSION),
            do_fire_tick: r.get_bool(rule::DO_FIRE_TICK),
            do_vines_spread: r.get_bool(rule::DO_VINES_SPREAD),
            do_mob_spawning: r.get_bool(rule::DO_MOB_SPAWNING),
            raining: guard.raining,
            thundering: guard.thundering,
            difficulty: guard.settings.difficulty,
            sky_darken: darken.clamp(0, 15) as u8,
            natural_night: (12_600..=23_400).contains(&day),
            turtle_egg_window: celestial > 0.65 && celestial < 0.69,
        };
        for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
            if guard.world_for(dim).is_some_and(|w| w.env != env) {
                guard.world_for_mut(dim).env = env;
            }
        }
    }

    /// Re-check entities on a tripwire or detector rail (`checkPressed`).
    fn block_entity_check_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = guard.world_for(dim).map(|w| w.get_block(pos)).unwrap_or(blocks::AIR);
        let name = atomic_data::block_def_for_state(st).name;
        let bb = |x: f64, y: f64, z: f64, w: f64, h: f64, b: [f64; 6]| {
            let hw = w / 2.0;
            x - hw < b[3] && x + hw > b[0] && y < b[4] && y + h > b[1] && z - hw < b[5] && z + hw > b[2]
        };
        let (px, py, pz) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let ev = match name {
            "tripwire" => {
                let attached = atomic_data::block_state::get_property(st, "attached") == Some("true");
                let (y0, y1) = if attached { (1.0 / 16.0, 2.5 / 16.0) } else { (0.0, 0.5) };
                let b = [px, py + y0, pz, px + 1.0, py + y1, pz + 1.0];
                let pressed = guard.players.values().any(|p| p.dimension == dim && p.gamemode != 3 && bb(p.x, p.y, p.z, 0.6, 1.8, b))
                    || guard.mobs.iter().any(|m| {
                        m.dimension == dim && {
                            let (w, h) = atomic_data::entity_def(m.entity_type_id).map(|d| (d.width as f64, d.height as f64)).unwrap_or((0.6, 1.8));
                            bb(m.x, m.y, m.z, w, h, b)
                        }
                    })
                    || guard.dropped_items.iter().any(|i| i.dimension == dim && bb(i.x, i.y, i.z, 0.25, 0.25, b));
                let now = guard.meta.world_age.max(0) as u64;
                guard.world_for_mut(dim).redstone_action(now, &self.interner, |w, cx| {
                    atomic_world::behavior::tripwire_check(w, cx, pos, pressed)
                })
            }
            "detector_rail" => {
                let b = [px + 0.2, py, pz + 0.2, px + 0.8, py + 0.8, pz + 0.8];
                let occupied = guard.vehicles.iter().any(|v| {
                    v.dimension == dim && !matches!(v.kind, VehicleKind::Boat) && bb(v.x, v.y, v.z, 0.98, 0.7, b)
                });
                let now = guard.meta.world_age.max(0) as u64;
                guard.world_for_mut(dim).redstone_action(now, &self.interner, |w, cx| {
                    atomic_world::rails::detector_check(w, cx, pos, occupied)
                })
            }
            _ => return,
        };
        self.broadcast_world_events_locked(guard, dim, ev);
    }

    /// Vanilla `DispenserBlock.dispenseFrom` / `DropperBlock.dispenseFrom`.
    fn dispense_from_locked(&self, guard: &mut TenantInner, dim: Dimension, dpos: BlockPos) {
        let comp = self.compression;
        let st = guard.world_for(dim).map(|w| w.get_block(dpos)).unwrap_or(blocks::AIR);
        let name = atomic_data::block_def_for_state(st).name;
        if name != "dispenser" && name != "dropper" {
            return;
        }
        let is_dropper = name == "dropper";
        let facing = atomic_data::block_state::get_property(st, "facing").unwrap_or("north");
        let (dx, dy, dz) = match facing {
            "north" => (0, 0, -1),
            "south" => (0, 0, 1),
            "west" => (-1, 0, 0),
            "east" => (1, 0, 0),
            "up" => (0, 1, 0),
            _ => (0, -1, 0),
        };
        // DispenserBlockEntity.getRandomSlot: reservoir sampling over non-empty slots
        let seed = guard.meta.world_age as u64 ^ (dpos.x as u64).wrapping_mul(31) ^ ((dpos.z as u64) << 12) ^ (dpos.y as u64);
        let slot = match guard.block_entities.get(&(dim, dpos)) {
            Some(BlockEntityState::Dispenser(ds)) => {
                let mut pick = None;
                let mut n = 1u64;
                for (i, it) in ds.slots.iter().enumerate() {
                    if !it.is_empty() {
                        if (rnd_unit(seed ^ (n << 32)) * n as f64) as u64 == 0 {
                            pick = Some(i);
                        }
                        n += 1;
                    }
                }
                pick
            }
            _ => None,
        };
        let Some(slot) = slot else {
            guard.broadcast_dim(dim, encode_level_event(1001, dpos, 0, false, comp));
            return;
        };
        let item = match guard.block_entities.get(&(dim, dpos)) {
            Some(BlockEntityState::Dispenser(ds)) => ds.slots[slot],
            _ => return,
        };
        let front = BlockPos::new(dpos.x + dx, dpos.y + dy, dpos.z + dz);
        let item_name = items::item_name(item.item_id);
        let set_slot = |g: &mut TenantInner, v: ItemStack| {
            if let Some(BlockEntityState::Dispenser(ds)) = g.block_entities.get_mut(&(dim, dpos)) {
                ds.slots[slot] = v;
            }
        };
        let mut shrunk = item;
        shrunk.count -= 1;
        if shrunk.count == 0 {
            shrunk = ItemStack::EMPTY;
        }
        let face = match facing {
            "north" => "south",
            "south" => "north",
            "west" => "east",
            "east" => "west",
            "up" => "down",
            _ => "up",
        };

        // Droppers insert into a facing container (HopperBlockEntity.addItem)
        if is_dropper {
            if let Some(mut dst) = guard.block_entities.get(&(dim, front)).cloned() {
                let mut one = item;
                one.count = 1;
                if container_add_one(&mut dst, one, face) {
                    guard.block_entities.insert((dim, front), dst);
                    set_slot(guard, shrunk);
                    guard.survival_dirty = true;
                    return;
                }
                // a full container: vanilla dispenses nothing
                return;
            }
        }

        let front_state = guard.world_for(dim).map(|w| w.get_block(front)).unwrap_or(blocks::AIR);
        let now = guard.meta.world_age.max(0) as u64;
        let mut result: Option<ItemStack> = None;
        if !is_dropper {
            match item_name {
                // BucketItem.emptyContents at the front block
                "water_bucket" | "lava_bucket" | "powder_snow_bucket" | "cod_bucket" | "salmon_bucket" | "pufferfish_bucket"
                | "tropical_fish_bucket" | "axolotl_bucket" | "tadpole_bucket" => {
                    let fluid = match item_name {
                        "lava_bucket" => Some(blocks::LAVA),
                        "powder_snow_bucket" => atomic_data::default_state_by_name("powder_snow"),
                        _ => Some(blocks::WATER),
                    };
                    if let Some(f) = fluid {
                        let placed = if blocks::is_air(front_state) || blocks::is_replaceable_by_fluid(front_state) || blocks::is_fluid(front_state) {
                            Some(f)
                        } else if f == blocks::WATER && atomic_data::is_waterloggable(front_state) && !atomic_data::is_waterlogged(front_state) {
                            Some(atomic_data::set_waterlogged(front_state, true))
                        } else {
                            None
                        };
                        if let Some(ns) = placed {
                            if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(front, ns, now, &self.interner) {
                                self.broadcast_world_events_locked(guard, dim, ev);
                            }
                            if let Some(b) = atomic_data::item_id_by_name("bucket") {
                                result = Some(ItemStack::new(b as i32, 1));
                            }
                        }
                    }
                }
                // Empty bucket picks up a source block (BucketPickup)
                "bucket" => {
                    let filled = if front_state == blocks::WATER {
                        Some(("water_bucket", blocks::AIR))
                    } else if front_state == blocks::LAVA {
                        Some(("lava_bucket", blocks::AIR))
                    } else {
                        None
                    };
                    if let Some((fill, rest)) = filled {
                        if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(front, rest, now, &self.interner) {
                            self.broadcast_world_events_locked(guard, dim, ev);
                        }
                        if let Some(fid) = atomic_data::item_id_by_name(fill) {
                            let filled_stack = ItemStack::new(fid as i32, 1);
                            if item.count == 1 {
                                result = Some(filled_stack);
                            } else {
                                set_slot(guard, shrunk);
                                let inserted = match guard.block_entities.get_mut(&(dim, dpos)) {
                                    Some(BlockEntityState::Dispenser(ds)) => ds.insert_one(filled_stack),
                                    _ => false,
                                };
                                if !inserted {
                                    self.spawn_dispensed_item_locked(guard, dim, dpos, (dx, dy, dz), filled_stack);
                                }
                                guard.broadcast_dim(dim, encode_level_event(1000, dpos, 0, false, comp));
                                return;
                            }
                        }
                    }
                }
                "arrow" | "spectral_arrow" | "tipped_arrow" => {
                    let (px, py, pz) = (dpos.x as f64 + 0.5 + dx as f64 * 0.7, dpos.y as f64 + 0.5 + dy as f64 * 0.7, dpos.z as f64 + 0.5 + dz as f64 * 0.7);
                    self.spawn_arrow_locked(guard, -1, dim, px, py, pz, dx as f64 * 1.1, dy as f64 * 1.1 + 0.1, dz as f64 * 1.1, 2.0);
                    result = Some(shrunk);
                }
                "tnt" => {
                    self.spawn_primed_tnt_locked(guard, dim, front);
                    result = Some(shrunk);
                }
                "flint_and_steel" => {
                    if blocks::is_air(front_state) {
                        if let Some(fire) = atomic_data::default_state_by_name("fire") {
                            if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(front, fire, now, &self.interner) {
                                self.broadcast_world_events_locked(guard, dim, ev);
                            }
                        }
                        let mut fs = item;
                        fs.apply_durability_damage(1, seed);
                        result = Some(fs);
                    }
                }
                _ => {}
            }
        }
        let out = match result {
            Some(r) => r,
            None => {
                // DefaultDispenseItemBehavior: shoot one item out of the front face
                let mut one = item;
                one.count = 1;
                self.spawn_dispensed_item_locked(guard, dim, dpos, (dx, dy, dz), one);
                shrunk
            }
        };
        set_slot(guard, out);
        guard.survival_dirty = true;
        // playSound (1000) + playAnimation (2000, direction 3D data value)
        guard.broadcast_dim(dim, encode_level_event(1000, dpos, 0, false, comp));
        let dir_data = match facing {
            "down" => 0,
            "up" => 1,
            "north" => 2,
            "south" => 3,
            "west" => 4,
            _ => 5,
        };
        guard.broadcast_dim(dim, encode_level_event(2000, dpos, dir_data, false, comp));
    }

    /// `DefaultDispenseItemBehavior.spawnItem` (speed 6) from the dispenser's front face.
    fn spawn_dispensed_item_locked(&self, guard: &mut TenantInner, dim: Dimension, dpos: BlockPos, d: (i32, i32, i32), item: ItemStack) {
        let (dx, dy, dz) = (d.0 as f64, d.1 as f64, d.2 as f64);
        let x = dpos.x as f64 + 0.5 + dx * 0.7;
        let mut y = dpos.y as f64 + 0.5 + dy * 0.7;
        let z = dpos.z as f64 + 0.5 + dz * 0.7;
        y -= if d.1 != 0 { 0.125 } else { 0.15625 };
        let seed = guard.meta.world_age as u64 ^ ((dpos.x as u64) << 7) ^ (dpos.z as u64);
        let r = |k: u64| rnd_unit(seed ^ (k << 24));
        let tri = |c: f64, k: u64| c + 0.0172275 * 6.0 * (r(k) - r(k + 100));
        let speed = r(1) * 0.1 + 0.2;
        let v = (tri(dx * speed, 2), tri(0.2, 3), tri(dz * speed, 4));
        self.spawn_dropped_item_locked(guard, dim, item, x, y, z);
        if let Some(it) = guard.dropped_items.last_mut() {
            it.vx = v.0;
            it.vy = v.1;
            it.vz = v.2;
            let eid = it.entity_id;
            guard.broadcast_dim(dim, encode_set_entity_motion(eid, v.0, v.1, v.2, self.compression));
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
        // Block.fallOn target: the block at getOnPosLegacy() (0.2 below the feet) after the move.
        let land_state = guard.players.get(&entity_id).and_then(|p| {
            let (lx, ly, lz) = (x.unwrap_or(p.x), y.unwrap_or(p.y), z.unwrap_or(p.z));
            guard
                .world_for(p.dimension)
                .map(|w| w.get_block(BlockPos::new(lx.floor() as i32, (ly - 0.2).floor() as i32, lz.floor() as i32)))
        });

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

            // Vanilla Fall Damage calculation (with Elytra glide damping)
            let mut fall_dmg = None;
            let dy = p.y - prev_y;
            if p.is_gliding {
                if on_ground {
                    p.is_gliding = false;
                    // Gentle gliding landing cancels fall damage; steep dive (> 0.5 b/t) keeps reduced fall
                    if dy > -0.5 {
                        p.vitals.fall_distance = 0.0;
                    }
                } else if dy > -0.5 {
                    p.vitals.fall_distance = 0.0;
                }
            }
            // Entity.checkFallDamage: accumulate the descent (including the landing move),
            // then Block.fallOn -> LivingEntity.causeFallDamage on ground.
            if dy < 0.0 && (!p.is_gliding || dy <= -0.5) {
                p.vitals.fall_distance += (-dy) as f32;
            }
            if on_ground {
                if p.vitals.fall_distance > 0.0 && (p.gamemode == 0 || p.gamemode == 2) {
                    let dmg = crate::vanilla::living::player_fall_damage(p, p.vitals.fall_distance as f64, land_state.unwrap_or(blocks::AIR));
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

        // Pressure Plate activation on player step (20-tick wooden/stone, 10-tick weighted)
        if matches!(atomic_world::vredstone::kind(foot_block), atomic_world::vredstone::Kind::Plate { .. }) {
            let now_t = guard.meta.world_age.max(0) as u64;
            let ev = guard.world_for_mut(dim).redstone_action(now_t, interner, |w, cx| {
                atomic_world::vredstone::press_plate(w, cx, foot_pos, 1)
            });
            self.broadcast_world_events_locked(&mut guard, dim, ev);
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
        self.sync_player_pose_locked(&mut guard, entity_id);

        if moved_chunk && trigger_portal_to.is_none() {
            let _ = tx_opt.try_send(encode_set_center_chunk(new_center.x, new_center.z, comp));
            let mut desired = FxHashSet::default();
            for dz in -vd..=vd {
                for dx in -vd..=vd {
                    desired.insert(ChunkPos::new(new_center.x + dx, new_center.z + dz));
                }
            }
            let Some(p) = guard.players.get_mut(&entity_id) else {
                return;
            };
            let to_load: Vec<ChunkPos> = desired.difference(&p.loaded_chunks).copied().collect();
            let to_unload: Vec<ChunkPos> = p.loaded_chunks.difference(&desired).copied().collect();
            for c in &to_unload {
                p.loaded_chunks.remove(c);
                // PlayerChunkSender.dropChunk: a chunk never sent needs no forget packet
                if let Some(i) = p.chunk_sender.pending.iter().position(|x| x == c) {
                    p.chunk_sender.pending.swap_remove(i);
                } else {
                    let _ = tx_opt.try_send(encode_unload_chunk(c.x, c.z, comp));
                }
            }
            for c in to_load {
                p.loaded_chunks.insert(c);
                p.chunk_sender.pending.push(c);
            }
        }
        drop(guard);

        if let Some(target_dim) = trigger_portal_to {
            self.switch_dimension(entity_id, target_dim, interner, wire_cache);
            return;
        }
        let _ = interner;
    }

    /// Real Minecraft 1.21.8 dimension travel via `RESPAWN (0x4B)` with 8:1 Overworld <-> Nether scaling!
    pub fn switch_dimension(
        &self,
        entity_id: i32,
        target_dim: Dimension,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) {
        self.switch_dimension_to(entity_id, target_dim, None, interner, wire_cache);
    }

    /// Move a player to another dimension. `explicit = Some((pos, rot))` is a command teleport
    /// (exact destination, no portal scaling or platform); `None` uses portal travel rules.
    pub fn switch_dimension_to(
        &self,
        entity_id: i32,
        target_dim: Dimension,
        explicit: Option<((f64, f64, f64), (f32, f32))>,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) {
        let comp = self.compression;
        let tx = {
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
            let (nx, ny, nz, rot) = match explicit {
                Some(((x, y, z), r)) => (x, y, z, r),
                None => (nx, ny, nz, (0.0, 0.0)),
            };

            // Ensure safe obsidian platform in Nether/End (portal travel only)
            if target_dim != Dimension::Overworld && explicit.is_none() {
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

            if let Some(p) = guard.players.get_mut(&entity_id) {
                // The new dimension's chunks stream through the paced sender.
                p.chunk_sender.pending = coords;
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
            if let Some(p) = guard.players.get_mut(&entity_id) {
                p.yaw = rot.0;
                p.pitch = rot.1;
            }
            let _ = tx.try_send(encode_sync_player_position(3, nx, ny, nz, rot.0, rot.1, comp));

            let _ = (seed, nc, vd);
            tx
        };
        let _ = (interner, wire_cache, tx);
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

        // Status 5: RELEASE_USE_ITEM (Bow pull-charge curve, Trident release/Riptide, Shield lower!)
        if action.status == 5 {
            let mut proj_spawns: Vec<(Dimension, f64, f64, f64, f64, f64, f64, f32, ProjectileKind)> = Vec::new();
            if let Some(p) = guard.players.get_mut(&entity_id) {
                p.vitals.is_blocking = false;
                let held_ticks = p
                    .use_item_start_tick
                    .take()
                    .map(|st| current_tick.saturating_sub(st))
                    .unwrap_or(20);
                let slot_idx = 36 + (p.held_slot as usize % 9);
                let held = p.inventory.slots[slot_idx];
                let hname = items::item_name(held.item_id);
                if held.item_id == items::BOW {
                    // Exact Mojang BowItem.getPowerForTime curve: f = t/20, p = min(1, (f^2 + 2f)/3)
                    let f = (held_ticks as f32) / 20.0;
                    let power = ((f * f + f * 2.0) / 3.0).min(1.0);
                    if power >= 0.1 {
                        let has_infinity = held.enchant_level_by_name("infinity") > 0;
                        let power_lvl = held.enchant_level_by_name("power");
                        let punch_lvl = held.enchant_level_by_name("punch");
                        let has_flame = held.enchant_level_by_name("flame") > 0;
                        let can_fire = p.gamemode == 1
                            || (has_infinity && p.inventory.slots.iter().any(|s| s.item_id == items::ARROW))
                            || p.inventory.consume_item_anywhere(items::ARROW, 1);
                        if can_fire {
                            if p.gamemode == 0 && !has_infinity {
                                let sid = p.inventory.next_state_id();
                                let _ = p.tx.try_send(encode_container_set_content(
                                    0,
                                    sid,
                                    &p.inventory.slots,
                                    p.inventory.cursor,
                                    comp,
                                ));
                            }
                            let base_dmg = if power_lvl > 0 {
                                6.0 * (1.0 + 0.25 * (power_lvl as f32 + 1.0))
                            } else {
                                6.0
                            };
                            let dmg = base_dmg * power * if power >= 1.0 { 1.25 } else { 1.0 };
                            let yaw_rad = (p.yaw as f64).to_radians();
                            let pitch_rad = (p.pitch as f64).to_radians();
                            let speed = (power as f64) * 3.0;
                            proj_spawns.push((
                                p.dimension,
                                p.x,
                                p.y + 1.5,
                                p.z,
                                -yaw_rad.sin() * pitch_rad.cos() * speed,
                                -pitch_rad.sin() * speed,
                                yaw_rad.cos() * pitch_rad.cos() * speed,
                                dmg,
                                ProjectileKind::Arrow {
                                    punch: punch_lvl,
                                    flame: has_flame,
                                    pierce_left: 0,
                                },
                            ));
                            guard.survival_dirty = true;
                        }
                    }
                } else if hname == "trident" && held_ticks >= 10 {
                    let riptide = held.enchant_level_by_name("riptide");
                    let loyalty = held.enchant_level_by_name("loyalty");
                    let channeling = held.enchant_level_by_name("channeling") > 0;
                    let yaw_rad = (p.yaw as f64).to_radians();
                    let pitch_rad = (p.pitch as f64).to_radians();
                    if riptide > 0 {
                        let boost = 1.2 + 0.5 * (riptide as f64);
                        let vx = -yaw_rad.sin() * pitch_rad.cos() * boost;
                        let vy = -pitch_rad.sin() * boost + 0.25;
                        let vz = yaw_rad.cos() * pitch_rad.cos() * boost;
                        let _ = p.tx.try_send(encode_set_entity_motion(entity_id, vx, vy, vz, comp));
                    } else {
                        let spd = 2.5;
                        let thrown_item = held;
                        proj_spawns.push((
                            p.dimension,
                            p.x,
                            p.y + 1.5,
                            p.z,
                            -yaw_rad.sin() * pitch_rad.cos() * spd,
                            -pitch_rad.sin() * spd,
                            yaw_rad.cos() * pitch_rad.cos() * spd,
                            8.0,
                            ProjectileKind::Trident { loyalty, channeling, item: thrown_item },
                        ));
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
                        guard.survival_dirty = true;
                    }
                }
            }
            for (pdim, x, y, z, vx, vy, vz, dmg, kind) in proj_spawns {
                self.spawn_projectile_locked(&mut guard, entity_id, pdim, x, y, z, vx, vy, vz, dmg, kind);
            }
            return;
        }

        // ServerPlayerGameMode.handleBlockBreakAction (survival/adventure); status 255 is the
        // server's own completion of a delayed destroy.
        let mut confirmed = action.status == 255;
        if !confirmed && (gamemode == 0 || gamemode == 2) && matches!(action.status, 0 | 1 | 2) {
            let lag = lag_compensation_tick();
            let loc = action.location;
            let cur = guard.world_for(dim).map(|w| w.get_block(loc)).unwrap_or(blocks::AIR);
            let progress = guard.players.get(&entity_id).map(|p| player_destroy_progress(&guard, p, cur)).unwrap_or(0.0);
            match action.status {
                0 => {
                    if !blocks::is_air(cur) && progress >= 1.0 {
                        confirmed = true; // insta mine
                    } else {
                        let stage = (progress * 10.0) as i32;
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            p.dig.destroying = Some((loc, lag));
                            p.dig.last_sent = stage;
                        }
                        guard.broadcast_dim(dim, encode_block_destruction(entity_id, loc, stage.clamp(0, 255) as u8, comp));
                        let _ = tx.try_send(encode_block_changed_ack(action.sequence, comp));
                        return;
                    }
                }
                2 => {
                    let started = guard.players.get(&entity_id).and_then(|p| p.dig.destroying).filter(|d| d.0 == loc);
                    if let Some((_, start)) = started {
                        if !blocks::is_air(cur) {
                            let f1 = progress * (lag - start + 1) as f32;
                            if f1 >= 0.7 {
                                if let Some(p) = guard.players.get_mut(&entity_id) {
                                    p.dig.destroying = None;
                                }
                                confirmed = true;
                            } else if let Some(p) = guard.players.get_mut(&entity_id) {
                                if p.dig.delayed.is_none() {
                                    p.dig.destroying = None;
                                    p.dig.delayed = Some((loc, start));
                                }
                            }
                        }
                    }
                    if !confirmed {
                        let _ = tx.try_send(encode_block_changed_ack(action.sequence, comp));
                        return;
                    }
                }
                _ => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.dig.destroying = None;
                    }
                    guard.broadcast_dim(dim, encode_block_destruction(entity_id, loc, 255, comp));
                    let _ = tx.try_send(encode_block_changed_ack(action.sequence, comp));
                    return;
                }
            }
        }
        let should_break = confirmed || (action.status == 0 && gamemode == 1);
        if should_break {
            guard.broadcast_dim(dim, encode_block_destruction(entity_id, action.location, 255, comp));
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

                    // Drop block entity contents if Chest/Furnace/BrewingStand/Hopper/Dispenser broken;
                    // Shulker Box preserves ALL its contents inside its dropped ItemStack's sparse `container_items`!
                    let mut dropped_shulker_item = false;
                    guard.block_entity_extra.remove(&(dim, action.location));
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
                            BlockEntityState::ShulkerBox(ch) => {
                                let bdef = atomic_data::block_def_for_state(old);
                                if bdef.item_id > 0 {
                                    let mut shulk = ItemStack::new(bdef.item_id as i32, 1);
                                    let packed: Vec<(u8, i32, u8, u16, u8, u64)> = ch
                                        .slots
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, s)| !s.is_empty())
                                        .map(|(i, s)| (i as u8, s.item_id, s.count, s.damage, s.potion_id, s.enchant_bits))
                                        .collect();
                                    if !packed.is_empty() {
                                        shulk.modify_extra(|ex| ex.container_items = packed);
                                    }
                                    self.spawn_dropped_item_locked(&mut guard, dim, shulk, cx, cy, cz);
                                    dropped_shulker_item = true;
                                }
                            }
                            BlockEntityState::Furnace(f) => {
                                for it in [f.input, f.fuel, f.output] {
                                    if !it.is_empty() {
                                        self.spawn_dropped_item_locked(&mut guard, dim, it, cx, cy, cz);
                                    }
                                }
                            }
                            BlockEntityState::BrewingStand(bs) => {
                                for it in bs.slots {
                                    if !it.is_empty() {
                                        self.spawn_dropped_item_locked(&mut guard, dim, it, cx, cy, cz);
                                    }
                                }
                            }
                            BlockEntityState::Hopper(h) => {
                                for it in h.slots {
                                    if !it.is_empty() {
                                        self.spawn_dropped_item_locked(&mut guard, dim, it, cx, cy, cz);
                                    }
                                }
                            }
                            BlockEntityState::Dispenser(d) => {
                                for it in d.slots {
                                    if !it.is_empty() {
                                        self.spawn_dropped_item_locked(&mut guard, dim, it, cx, cy, cz);
                                    }
                                }
                            }
                            BlockEntityState::Beacon(_) | BlockEntityState::Generic => {}
                        }
                        let cev = guard.world_for_mut(dim).update_container_signal(
                            action.location,
                            0,
                            current_tick,
                            interner,
                        );
                        self.broadcast_world_events_locked(&mut guard, dim, cev);
                        guard.survival_dirty = true;
                    }

                    // Survival data-driven loot drops (Silk Touch + Fortune + Tool Tier) + ore XP + tool durability wear!
                    if gamemode == 0 && !dropped_shulker_item {
                        let silk_touch = held_item.enchant_level_by_name("silk_touch") > 0;
                        let ore_xp = if silk_touch { 0 } else { blocks::block_xp_reward(old) };
                        // Block.popExperience: orbs at the block center
                        if ore_xp > 0 {
                            let c = (action.location.x as f64 + 0.5, action.location.y as f64 + 0.5, action.location.z as f64 + 0.5);
                            self.award_xp_locked(&mut guard, dim, c, ore_xp);
                        }
                        let dmg_seed = current_tick
                            .wrapping_mul(6364136223846793005)
                            ^ (action.location.x as u64)
                            ^ ((action.location.z as u64) << 16);
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            p.vitals.add_exhaustion(0.005);
                            // Apply real vanilla tool durability wear & sync held slot!
                            let slot_idx = 36 + (p.held_slot as usize % 9);
                            if p.inventory.slots[slot_idx].max_damage() > 0 {
                                let wear = atomic_data::item_def(p.inventory.slots[slot_idx].item_id.max(0) as u16)
                                    .tool_damage_per_block
                                    .max(1) as u16;
                                p.inventory.slots[slot_idx].apply_durability_damage(wear, dmg_seed);
                                let sid = p.inventory.next_state_id();
                                let _ = tx.try_send(encode_container_set_slot(
                                    0,
                                    sid,
                                    slot_idx as i16,
                                    p.inventory.slots[slot_idx],
                                    comp,
                                ));
                                guard.survival_dirty = true;
                            }
                        }
                        let drops = blocks::roll_block_survival_drops(old, held_item, dmg_seed);
                        for drop_item in drops {
                            self.spawn_dropped_item_locked(
                                &mut guard,
                                dim,
                                drop_item,
                                action.location.x as f64 + 0.5,
                                action.location.y as f64 + 0.3,
                                action.location.z as f64 + 0.5,
                            );
                        }
                    }
                }
            }
        }
        if action.sequence >= 0 {
            let _ = tx.try_send(encode_block_changed_ack(action.sequence, comp));
        }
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
        let Some((dim, held_slot, gamemode, sneaking, player_yaw, player_pitch, held_item, tx)) =
            guard.players.get(&entity_id).map(|p| {
                (
                    p.dimension,
                    p.held_slot,
                    p.gamemode,
                    p.vitals.is_sneaking,
                    p.yaw,
                    p.pitch,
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

            // Furnace / Blast Furnace / Smoker -> open matching cooking screen + sync progress properties
            if blocks::is_furnace(clicked) || blocks::is_blast_furnace(clicked) || blocks::is_smoker(clicked) {
                let (station, mtype, title) = if blocks::is_blast_furnace(clicked) {
                    (1u8, menu_type::BLAST_FURNACE, "Blast Furnace")
                } else if blocks::is_smoker(clicked) {
                    (2u8, menu_type::SMOKER, "Smoker")
                } else {
                    (0u8, menu_type::FURNACE, "Furnace")
                };
                let f = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::Furnace(FurnaceState::new_station(station)))
                {
                    BlockEntityState::Furnace(f) => f.clone(),
                    _ => FurnaceState::new_station(station),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Furnace {
                            pos: pkt.location,
                            station,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, mtype, title, comp));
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

            // Chest / Barrel -> open 27-slot screen
            if blocks::is_chest(clicked) || atomic_data::block_def_for_state(clicked).name == "barrel" {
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

            // Ender Chest -> per-player 27-slot cloud storage
            if blocks::is_ender_chest(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::EnderChest,
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::GENERIC_9X3, "Ender Chest", comp));
                    let mut slots = vec![ItemStack::EMPTY; 63];
                    slots[0..27].copy_from_slice(&p.inventory.ender_chest);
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

            // Brewing Stand -> 5-slot screen + brew_time & fuel properties
            if blocks::is_brewing_stand(clicked) {
                let bs = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::BrewingStand(BrewingStandState::default()))
                {
                    BlockEntityState::BrewingStand(b) => b.clone(),
                    _ => BrewingStandState::default(),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::BrewingStand { pos: pkt.location },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::BREWING_STAND, "Brewing Stand", comp));
                    let mut slots = vec![ItemStack::EMPTY; 41];
                    slots[0..5].copy_from_slice(&bs.slots);
                    slots[5..41].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                    let _ = tx.try_send(encode_container_set_data(wid, 0, bs.brew_time as i16, comp));
                    let _ = tx.try_send(encode_container_set_data(wid, 1, bs.fuel_charges as i16, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Hopper -> 5-slot screen
            if blocks::is_hopper(clicked) {
                let hp = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::Hopper(HopperState::default()))
                {
                    BlockEntityState::Hopper(h) => h.clone(),
                    _ => HopperState::default(),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Hopper { pos: pkt.location },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::HOPPER, "Item Hopper", comp));
                    let mut slots = vec![ItemStack::EMPTY; 41];
                    slots[0..5].copy_from_slice(&hp.slots);
                    slots[5..41].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Stonecutter -> 2-slot screen (all 254 stonecutting recipes)
            if blocks::is_stonecutter(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Stonecutter {
                            input: ItemStack::EMPTY,
                            selected: 0,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::STONECUTTER, "Stonecutter", comp));
                    let mut slots = vec![ItemStack::EMPTY; 38];
                    slots[2..38].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Smithing Table -> 4-slot screen (Netherite gear upgrades!)
            if blocks::is_smithing_table(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Smithing {
                            template: ItemStack::EMPTY,
                            base: ItemStack::EMPTY,
                            addition: ItemStack::EMPTY,
                            output: ItemStack::EMPTY,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::SMITHING, "Upgrade Gear", comp));
                    let mut slots = vec![ItemStack::EMPTY; 40];
                    slots[4..40].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Enchanting Table -> scan 32 vanilla bookshelf positions (capped at 15) & open menu_type::ENCHANTMENT!
            if blocks::is_enchanting_table(clicked) {
                let mut bookshelves = 0u8;
                let bp = pkt.location;
                let bs_block = atomic_data::block_id_by_name("bookshelf").unwrap_or(u16::MAX);
                if let Some(w) = guard.world_for(dim) {
                    for dy in 0..=1 {
                        for dx in -2..=2i32 {
                            for dz in -2..=2i32 {
                                if dx.abs() != 2 && dz.abs() != 2 {
                                    continue;
                                }
                                let check = BlockPos::new(bp.x + dx, bp.y + dy, bp.z + dz);
                                let mid = BlockPos::new(bp.x + dx / 2, bp.y + dy, bp.z + dz / 2);
                                let st = w.get_block(check);
                                let mid_st = w.get_block(mid);
                                if atomic_data::state_to_block_id(st) == bs_block
                                    && !blocks::is_solid_collision(mid_st)
                                {
                                    bookshelves = bookshelves.saturating_add(1).min(15);
                                }
                            }
                        }
                    }
                }
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    let es = EnchantingState::new(bp, bookshelves);
                    let eseed = p.enchant_seed;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Enchanting(es),
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::ENCHANTMENT, "Enchant", comp));
                    let mut slots = vec![ItemStack::EMPTY; 38];
                    slots[2..38].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                    for prop in 0..3 {
                        let _ = tx.try_send(encode_container_set_data(wid, prop, 0, comp));
                        let _ = tx.try_send(encode_container_set_data(wid, 4 + prop, -1, comp));
                        let _ = tx.try_send(encode_container_set_data(wid, 7 + prop, -1, comp));
                    }
                    let _ = tx.try_send(encode_container_set_data(wid, 3, (eseed & 0xFFFF) as i16, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Anvil -> 3-slot repair, combine & live rename screen
            if blocks::is_anvil(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Anvil {
                            left: ItemStack::EMPTY,
                            right: ItemStack::EMPTY,
                            output: ItemStack::EMPTY,
                            rename_text: String::new(),
                            repair_cost: 0,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::ANVIL, "Repair & Name", comp));
                    let mut slots = vec![ItemStack::EMPTY; 39];
                    slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                    let _ = tx.try_send(encode_container_set_data(wid, 0, 0, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Dispenser / Dropper -> 9-slot 3x3 container screen (`menu_type::GENERIC_3X3 = 6`)
            if blocks::is_dispenser(clicked) || blocks::is_dropper(clicked) {
                let is_drop = blocks::is_dropper(clicked);
                let ds = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::Dispenser(DispenserState::default()))
                {
                    BlockEntityState::Dispenser(d) => d.clone(),
                    _ => DispenserState::default(),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Dispenser { pos: pkt.location },
                    });
                    let title = if is_drop { "Dropper" } else { "Dispenser" };
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::GENERIC_3X3, title, comp));
                    let mut slots = vec![ItemStack::EMPTY; 45];
                    slots[0..9].copy_from_slice(&ds.slots);
                    slots[9..45].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Grindstone -> 3-slot disenchant & durability repair screen (`menu_type::GRINDSTONE = 15`)
            if blocks::is_grindstone(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Grindstone {
                            top: ItemStack::EMPTY,
                            bottom: ItemStack::EMPTY,
                            output: ItemStack::EMPTY,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::GRINDSTONE, "Repair & Disenchant", comp));
                    let mut slots = vec![ItemStack::EMPTY; 39];
                    slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Shulker Box -> 27-slot portable container screen (`menu_type::SHULKER_BOX = 20`)
            if blocks::is_shulker_box(clicked) {
                let shulk = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::ShulkerBox(ChestState::default()))
                {
                    BlockEntityState::ShulkerBox(c) => c.clone(),
                    _ => ChestState::default(),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::ShulkerBox { pos: pkt.location },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::SHULKER_BOX, "Shulker Box", comp));
                    let mut slots = vec![ItemStack::EMPTY; 63];
                    slots[0..27].copy_from_slice(&shulk.slots);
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

            // Beacon -> scan mineral pyramid (tier 0..=4) & open `menu_type::BEACON = 9`!
            if blocks::is_beacon(clicked) {
                let level = guard
                    .world_for(dim)
                    .map(|w| BeaconState::scan_pyramid(w, pkt.location))
                    .unwrap_or(0);
                let (prim, sec) = match guard
                    .block_entities
                    .entry((dim, pkt.location))
                    .or_insert_with(|| BlockEntityState::Beacon(BeaconState {
                        level,
                        primary_effect: -1,
                        secondary_effect: -1,
                    })) {
                    BlockEntityState::Beacon(b) => {
                        b.level = level;
                        (b.primary_effect, b.secondary_effect)
                    }
                    _ => (-1, -1),
                };
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Beacon {
                            pos: pkt.location,
                            payment: ItemStack::EMPTY,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::BEACON, "Beacon", comp));
                    let mut slots = vec![ItemStack::EMPTY; 37];
                    slots[1..37].copy_from_slice(&p.inventory.slots[9..45]);
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &slots,
                        p.inventory.cursor,
                        comp,
                    ));
                    let _ = tx.try_send(encode_container_set_data(wid, 0, level as i16, comp));
                    let _ = tx.try_send(encode_container_set_data(wid, 1, prim as i16, comp));
                    let _ = tx.try_send(encode_container_set_data(wid, 2, sec as i16, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Loom -> 4-slot banner pattern screen (`menu_type::LOOM = 18`)
            if blocks::is_loom(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Loom {
                            banner: ItemStack::EMPTY,
                            dye: ItemStack::EMPTY,
                            pattern: ItemStack::EMPTY,
                            output: ItemStack::EMPTY,
                            selected: 0,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::LOOM, "Loom", comp));
                    let mut slots = vec![ItemStack::EMPTY; 40];
                    slots[4..40].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Cartography Table -> 3-slot map clone/expand/lock screen (`menu_type::CARTOGRAPHY_TABLE = 23`)
            if blocks::is_cartography_table(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::CartographyTable {
                            map_slot: ItemStack::EMPTY,
                            add_slot: ItemStack::EMPTY,
                            output: ItemStack::EMPTY,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::CARTOGRAPHY_TABLE, "Cartography Table", comp));
                    let mut slots = vec![ItemStack::EMPTY; 39];
                    slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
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

            // Lectern -> 1-slot book reading screen (`menu_type::LECTERN = 17`)
            if blocks::is_lectern(clicked) {
                if let Some(p) = guard.players.get_mut(&entity_id) {
                    let wid = p.next_window_id;
                    p.next_window_id = (p.next_window_id % 100) + 1;
                    p.open_window = Some(OpenWindow {
                        window_id: wid,
                        kind: OpenWindowKind::Lectern {
                            pos: pkt.location,
                            page: 0,
                            book: ItemStack::EMPTY,
                        },
                    });
                    let _ = tx.try_send(encode_open_screen(wid, menu_type::LECTERN, "Lectern", comp));
                    let _ = tx.try_send(encode_container_set_content(
                        wid,
                        p.inventory.next_state_id(),
                        &[ItemStack::EMPTY],
                        p.inventory.cursor,
                        comp,
                    ));
                    let _ = tx.try_send(encode_container_set_data(wid, 0, 0, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Oak Trapdoor manual toggle (Iron Trapdoor is redstone-only!)
            if blocks::is_oak_trapdoor(clicked) {
                let now_open = !blocks::trapdoor_open(clicked);
                let next = blocks::set_trapdoor_open(clicked, now_open, false);
                if guard.world_for_mut(dim).set_block_raw(pkt.location, next, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, next as i32, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Oak Fence Gate manual toggle
            if blocks::is_fence_gate(clicked) {
                let now_open = !blocks::fence_gate_open(clicked);
                let next = blocks::set_fence_gate_open(clicked, now_open, false);
                if guard.world_for_mut(dim).set_block_raw(pkt.location, next, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, next as i32, comp));
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Daylight Detector invert toggle (day <-> night sensor!)
            if let Some((inv, pow)) = blocks::daylight_detector_decode(clicked) {
                let next = blocks::daylight_detector_encode(!inv, 15u8.saturating_sub(pow));
                if let Some((_, ev)) =
                    guard.world_for_mut(dim).set_block_with_events(pkt.location, next, current_tick, interner)
                {
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
                let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                return;
            }

            // Lever (LeverBlock.pull) and buttons (ButtonBlock.press) through the redstone engine
            match atomic_world::vredstone::kind(clicked) {
                atomic_world::vredstone::Kind::Lever => {
                    let loc = pkt.location;
                    let ev = guard.world_for_mut(dim).redstone_action(current_tick, interner, |w, cx| {
                        atomic_world::vredstone::pull_lever(w, cx, loc)
                    });
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                    let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                    return;
                }
                atomic_world::vredstone::Kind::Button { .. } => {
                    let loc = pkt.location;
                    let ev = guard.world_for_mut(dim).redstone_action(current_tick, interner, |w, cx| {
                        atomic_world::vredstone::press_button(w, cx, loc)
                    });
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                    let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                    return;
                }
                _ => {}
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
                let tod = guard.meta.time_of_day.rem_euclid(24_000);
                if (12_542..=23_458).contains(&tod) {
                    // Vanilla wakeUpAllPlayers: advance to the start of the next day.
                    let next = guard.meta.time_of_day + 24_000;
                    guard.meta.time_of_day = next - next.rem_euclid(24_000);
                    let daylight = guard.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_DAYLIGHT_CYCLE);
                    let tpkt = encode_update_time(guard.meta.world_age, guard.meta.time_of_day, daylight, comp);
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

        // 1c. Bone Meal (data-driven crop growth across ALL ageable crops & Oak Sapling -> full Oak Tree!)
        if held_item.item_id == items::BONE_MEAL {
            let mut used_bm = false;
            if let Some(first_next) = atomic_data::next_age_state(clicked) {
                let mut cur_st = first_next;
                for _ in 0..2 {
                    if let Some(n) = atomic_data::next_age_state(cur_st) {
                        cur_st = n;
                    }
                }
                if guard.world_for_mut(dim).set_block_raw(pkt.location, cur_st, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, cur_st as i32, comp));
                    used_bm = true;
                }
            } else if clicked == blocks::OAK_SAPLING {
                let loc = pkt.location;
                let ev = guard.world_for_mut(dim).redstone_action(current_tick, interner, |w, cx| {
                    let st = w.get_block(loc);
                    atomic_world::random_tick::advance_tree(w, cx, loc, st);
                });
                self.broadcast_world_events_locked(&mut guard, dim, ev);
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

        // 1d. Copper Waxing (Honeycomb) & Axe Unwaxing/Scraping across ALL 56+ MC 1.21.8 Copper blocks!
        {
            let hname = items::item_name(held_item.item_id);
            if hname == "honeycomb" {
                if let Some(waxed_st) = atomic_data::wax_copper_state(clicked) {
                    if let Some((_, ev)) =
                        guard.world_for_mut(dim).set_block_with_events(pkt.location, waxed_st, current_tick, interner)
                    {
                        self.broadcast_world_events_locked(&mut guard, dim, ev);
                    }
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
            } else if hname.ends_with("_axe") {
                if let Some(next_cu) = atomic_data::unwax_copper_state(clicked)
                    .or_else(|| atomic_data::scrape_copper_state(clicked))
                {
                    if let Some((_, ev)) =
                        guard.world_for_mut(dim).set_block_with_events(pkt.location, next_cu, current_tick, interner)
                    {
                        self.broadcast_world_events_locked(&mut guard, dim, ev);
                    }
                    if gamemode == 0 {
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            let slot_idx = 36 + (held_slot as usize % 9);
                            p.inventory.slots[slot_idx].apply_durability_damage(1, current_tick ^ (entity_id as u64));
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
        }

        // 2. Flint and Steel: ignite TNT OR ignite Nether Portal frame!
        if held_item.item_id == items::FLINT_AND_STEEL {
            if clicked == blocks::TNT {
                if guard.world_for_mut(dim).set_block_raw(pkt.location, blocks::AIR, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pkt.location, blocks::AIR as i32, comp));
                    self.spawn_primed_tnt_locked(&mut guard, dim, pkt.location);
                }
            } else {
                let ev = {
                    let w = guard.world_for_mut(dim);
                    let fire = atomic_world::behavior::fire_state(w, target);
                    if blocks::is_air(w.get_block(target)) {
                        w.set_block_with_events(target, fire, current_tick, interner)
                    } else {
                        None
                    }
                };
                if let Some((_, ev)) = ev {
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
            }
            let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
            return;
        }

        // 3. Empty Bucket: scoop water/lava source OR drain a waterlogged block!
        if held_item.item_id == items::BUCKET {
            let (check, replacement, filled) = if atomic_data::is_waterlogged(clicked) {
                (
                    pkt.location,
                    atomic_data::toggle_waterlogged(clicked).unwrap_or(clicked),
                    Some(items::WATER_BUCKET),
                )
            } else {
                let c = if blocks::is_fluid(clicked) { pkt.location } else { target };
                let st = guard.world_for_mut(dim).get_block(c);
                if blocks::water_level(st) == Some(0) || blocks::is_bubble_column(st) {
                    (c, blocks::AIR, Some(items::WATER_BUCKET))
                } else if blocks::lava_level(st) == Some(0) {
                    (c, blocks::AIR, Some(items::LAVA_BUCKET))
                } else if atomic_data::is_waterlogged(st) {
                    (
                        c,
                        atomic_data::toggle_waterlogged(st).unwrap_or(st),
                        Some(items::WATER_BUCKET),
                    )
                } else {
                    (c, blocks::AIR, None)
                }
            };
            if let Some(new_item_id) = filled {
                if let Some((_, ev)) =
                    guard.world_for_mut(dim).set_block_with_events(check, replacement, current_tick, interner)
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

        // 3a. Water Bucket into a waterloggable block -> set `waterlogged=true`!
        if held_item.item_id == items::WATER_BUCKET
            && atomic_data::is_waterloggable(clicked)
            && !atomic_data::is_waterlogged(clicked)
        {
            if let Some(wl_state) = atomic_data::toggle_waterlogged(clicked) {
                if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(
                    pkt.location,
                    wl_state,
                    current_tick,
                    interner,
                ) {
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
                if gamemode == 0 {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let slot_idx = 36 + (held_slot as usize % 9);
                        p.inventory.slots[slot_idx] = ItemStack::new(items::BUCKET, 1);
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

        // 3b. Boat / Minecart / ChestMinecart / HopperMinecart / End Crystal placement!
        if !held_item.is_empty() {
            let iname = items::item_name(held_item.item_id);
            if iname == "end_crystal" && (clicked == blocks::OBSIDIAN || clicked == blocks::BEDROCK) {
                if let Some(ec_id) = atomic_data::entity_id_by_name("end_crystal") {
                    let eid = self.alloc_entity_id();
                    let uuid = Uuid::new_v4();
                    let (ex, ey, ez) = (pkt.location.x as f64 + 0.5, pkt.location.y as f64 + 1.0, pkt.location.z as f64 + 0.5);
                    let ec = WorldMob::new(eid, uuid, ec_id, dim, ex, ey, ez);
                    guard.broadcast_dim(dim, encode_spawn_entity(eid, uuid, ec.entity_type(), ex, ey, ez, 0.0, 0.0, comp));
                    guard.mobs.push(ec);
                    if gamemode == 0 {
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            let slot_idx = 36 + (held_slot as usize % 9);
                            p.inventory.consume_held(held_slot, 1);
                            let sid = p.inventory.next_state_id();
                            let _ = tx.try_send(encode_container_set_slot(0, sid, slot_idx as i16, p.inventory.slots[slot_idx], comp));
                        }
                    }
                    let _ = tx.try_send(encode_block_changed_ack(pkt.sequence, comp));
                    return;
                }
            }
            let vehicle_spec = if iname.ends_with("_boat") || iname.ends_with("_raft") {
                atomic_data::entity_id_by_name(iname).map(|eid| (eid, VehicleKind::Boat))
            } else if iname == "minecart" {
                atomic_data::entity_id_by_name("minecart").map(|eid| (eid, VehicleKind::Minecart))
            } else if iname == "chest_minecart" {
                atomic_data::entity_id_by_name("chest_minecart").map(|eid| (eid, VehicleKind::ChestMinecart))
            } else if iname == "hopper_minecart" {
                atomic_data::entity_id_by_name("hopper_minecart").map(|eid| (eid, VehicleKind::HopperMinecart))
            } else {
                None
            };
            if let Some((etype_id, vkind)) = vehicle_spec {
                let vid = self.alloc_entity_id();
                let vuuid = Uuid::new_v4();
                let vx = target.x as f64 + 0.5;
                let vy = target.y as f64 + 0.1;
                let vz = target.z as f64 + 0.5;
                let container = match vkind {
                    VehicleKind::ChestMinecart | VehicleKind::HopperMinecart => {
                        Some(Box::new([ItemStack::EMPTY; 27]))
                    }
                    _ => None,
                };
                let veh = VehicleEntity {
                    entity_id: vid,
                    uuid: vuuid,
                    entity_type_id: etype_id,
                    kind: vkind,
                    dimension: dim,
                    x: vx,
                    y: vy,
                    z: vz,
                    yaw: 0.0,
                    pitch: 0.0,
                    vx: 0.0,
                    vy: 0.0,
                    vz: 0.0,
                    passenger_eid: None,
                    container,
                };
                guard.broadcast_dim(
                    dim,
                    encode_spawn_entity(vid, vuuid, etype_id as i32, vx, vy, vz, 0.0, 0.0, comp),
                );
                guard.vehicles.push(veh);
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

        // 4. Data-driven Block Placement (exact axis/facing/half/slab/wall-torch/waterlogged states across ALL 1,105 blocks!)
        let raw_state_opt = if !held_item.is_empty() {
            blocks::item_to_placed_block(held_item.item_id)
        } else if gamemode == 1 {
            Some(blocks::block_from_hotbar_slot(held_slot))
        } else {
            None
        };

        if let Some(raw_state) = raw_state_opt {
            let placing_bid = atomic_data::state_to_block_id(raw_state);
            let (place_pos, final_state) = if let Some(double_st) =
                atomic_data::try_merge_double_slab(clicked, placing_bid)
            {
                // Clicking an existing slab with the same slab merges into `type=double`!
                (pkt.location, double_st)
            } else if held_item.item_id == items::WATER_BUCKET || held_item.item_id == items::LAVA_BUCKET {
                (target, raw_state)
            } else {
                let target_existing = guard.world_for_mut(dim).get_block(target);
                let target_is_water = blocks::water_level(target_existing) == Some(0)
                    || blocks::is_bubble_column(target_existing);
                let resolved = atomic_data::resolve_placement_state(
                    placing_bid,
                    pkt.face,
                    pkt.cursor_y,
                    player_yaw,
                    player_pitch,
                    target_is_water,
                );
                // getStateForPlacement parts that read the neighbourhood (stairs corners, wire
                // connections, repeater lock)
                let resolved = atomic_world::vredstone::placement_shape(guard.world_for_mut(dim), target, resolved);
                (target, resolved)
            };

            if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(
                place_pos,
                final_state,
                current_tick,
                interner,
            ) {
                self.broadcast_world_events_locked(&mut guard, dim, ev);
                // If placing a Shulker Box, hydrate its in-world 27-slot BlockEntityState from sparse `container_items`!
                if blocks::is_shulker_box(final_state) {
                    let mut ch = ChestState::default();
                    if let Some(ex) = held_item.extra() {
                        for &(sl, iid, cnt, dmg, pid, ebits) in &ex.container_items {
                            if (sl as usize) < 27 && iid > 0 && cnt > 0 {
                                ch.slots[sl as usize] = ItemStack {
                                    item_id: iid,
                                    count: cnt,
                                    damage: dmg,
                                    potion_id: pid,
                                    enchant_bits: ebits,
                                };
                            }
                        }
                    }
                    let sig = blocks::comparator_container_signal(&ch.slots);
                    guard.block_entities.insert((dim, place_pos), BlockEntityState::ShulkerBox(ch));
                    if sig > 0 {
                        let cev = guard.world_for_mut(dim).update_container_signal(
                            place_pos,
                            sig,
                            current_tick,
                            interner,
                        );
                        self.broadcast_world_events_locked(&mut guard, dim, cev);
                    }
                    guard.survival_dirty = true;
                } else if blocks::is_beacon(final_state) {
                    let level = guard
                        .world_for(dim)
                        .map(|w| BeaconState::scan_pyramid(w, place_pos))
                        .unwrap_or(0);
                    guard.block_entities.insert(
                        (dim, place_pos),
                        BlockEntityState::Beacon(BeaconState {
                            level,
                            primary_effect: -1,
                            secondary_effect: -1,
                        }),
                    );
                    guard.survival_dirty = true;
                }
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

    /// Handle `USE_ITEM (0x40)` — food, potions, lingering potions, Ender Pearls, Wind Charges,
    /// Bow (`Power`/`Punch`/`Flame`/`Infinity`), Crossbow (`Multishot`/`Piercing`), Trident (`Loyalty`/`Riptide`/`Channeling`),
    /// Shield raising, Elytra Firework Rocket boost, and right-click armor equip!
    pub fn handle_use_item(&self, entity_id: i32, hand: i32, rot: Option<(f32, f32)>, current_tick: u64) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let mut proj_spawns: Vec<(Dimension, f64, f64, f64, f64, f64, f64, f32, ProjectileKind)> = Vec::new();
        let mut cloud_spawn: Option<(Dimension, f64, f64, f64, u8)> = None;

        let seed_now = guard.meta.world_age as u64 ^ (entity_id as u64);
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if let Some((yaw, pitch)) = rot {
                p.yaw = yaw;
                p.pitch = pitch;
            }
            let slot_idx = 36 + (p.held_slot as usize % 9);
            let hand_slot = if hand == 1 { 45 } else { slot_idx };
            // Shield (`blocks_attacks`) in the used hand: Player.startUsingItem
            let used = p.inventory.slots[hand_slot];
            if !used.is_empty()
                && (atomic_data::item_def(used.item_id.max(0) as u16).flags & item_flags::BLOCKS_ATTACKS) != 0
            {
                p.item_cooldowns.retain(|&(_, until)| until > current_tick);
                if !p.item_cooldowns.iter().any(|&(i, _)| i == used.item_id) {
                    p.use_item_start_tick = Some(current_tick);
                    p.use_hand = hand as u8;
                }
                return;
            }
            if hand == 1 {
                return;
            }
            let held = p.inventory.slots[slot_idx];
            if held.is_empty() {
                return;
            }
            let held_name = items::item_name(held.item_id);
            // 1. Food consumption (ALL vanilla foods + compiled CONSUME_EFFECTS!)
            if p.vitals.try_eat_with_rng(held.item_id, seed_now) {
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
                for ev in p.vitals.effects.take_sync_events() {
                    match ev {
                        EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } => {
                            let _ = p.tx.try_send(encode_update_mob_effect(
                                entity_id,
                                effect_id,
                                amplifier,
                                duration_ticks,
                                0x06,
                                comp,
                            ));
                        }
                        EffectSyncEvent::Remove { effect_id } => {
                            let _ = p.tx.try_send(encode_remove_mob_effect(entity_id, effect_id, comp));
                        }
                    }
                }
                p.vitals.dirty_health = false;
                guard.survival_dirty = true;
                return;
            }
            // 1b. Potion drinking -> apply compiled potion effects & return Glass Bottle!
            if held.item_id == items::POTION && p.vitals.drink_potion(held.potion().unwrap_or(0)) {
                if p.gamemode == 0 {
                    p.inventory.slots[slot_idx] = ItemStack::new(items::GLASS_BOTTLE, 1);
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
                for ev in p.vitals.effects.take_sync_events() {
                    if let EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } = ev {
                        let _ = p.tx.try_send(encode_update_mob_effect(
                            entity_id,
                            effect_id,
                            amplifier,
                            duration_ticks,
                            0x06,
                            comp,
                        ));
                    }
                }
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
            // 2b. Firework Rocket boost while Elytra gliding!
            if p.is_gliding && items::item_name(held.item_id) == "firework_rocket" {
                let yaw_rad = (p.yaw as f64).to_radians();
                let pitch_rad = (p.pitch as f64).to_radians();
                let boost = 1.5;
                let vx = -yaw_rad.sin() * pitch_rad.cos() * boost;
                let vy = -pitch_rad.sin() * boost + 0.1;
                let vz = yaw_rad.cos() * pitch_rad.cos() * boost;
                let _ = p.tx.try_send(encode_set_entity_motion(entity_id, vx, vy, vz, comp));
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
                guard.survival_dirty = true;
                return;
            }
            // 2c. Splash Potion throw -> apply compiled potion status effects in 4-block AoE!
            if items::item_name(held.item_id) == "splash_potion" {
                let pot_id = held.potion().unwrap_or(0);
                let (px, py, pz, pdim) = (p.x, p.y, p.z, p.dimension);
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
                if let Some(pdef) = atomic_data::POTIONS.get(pot_id as usize) {
                    let effs = &atomic_data::POTION_EFFECTS
                        [pdef.effect_start as usize..(pdef.effect_start as usize + pdef.effect_len as usize)];
                    // Apply to thrower and nearby players within 4 blocks
                    for other in guard.players.values_mut() {
                        if other.dimension == pdim
                            && (other.x - px).powi(2) + (other.y - py).powi(2) + (other.z - pz).powi(2) <= 16.0
                        {
                            for ef in effs {
                                other.vitals.apply_status_effect(
                                    ef.effect_id,
                                    ef.amplifier,
                                    (ef.duration_ticks as i32 * 3) / 4,
                                );
                            }
                            for ev in other.vitals.effects.take_sync_events() {
                                if let EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } = ev {
                                    let _ = other.tx.try_send(encode_update_mob_effect(
                                        other.entity_id,
                                        effect_id,
                                        amplifier,
                                        duration_ticks,
                                        0x06,
                                        comp,
                                    ));
                                }
                            }
                            if other.vitals.dirty_health {
                                let _ = other.tx.try_send(encode_set_health(
                                    other.vitals.health,
                                    other.vitals.food,
                                    other.vitals.saturation,
                                    comp,
                                ));
                                other.vitals.dirty_health = false;
                            }
                        }
                    }
                }
                guard.broadcast_dim(pdim, encode_level_event(2002, BlockPos::new(px.floor() as i32, py.floor() as i32, pz.floor() as i32), 0x385DC6, false, comp));
                guard.survival_dirty = true;
                return;
            }
            // 2d. Lingering Potion -> spawn persistent AreaEffectCloud (600 ticks, shrinking radius 3.0 -> 0.5)!
            if held_name == "lingering_potion" {
                cloud_spawn = Some((p.dimension, p.x, p.y, p.z, held.potion().unwrap_or(0)));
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
                guard.survival_dirty = true;
            }
            // 2e. Ender Pearl throw -> teleports thrower + deals exact vanilla 5.0 fall damage on landing!
            else if matches!(held_name, "ender_pearl" | "snowball" | "egg") {
                // ThrowableItemProjectile at eye height - 0.1, shootFromRotation(xRot, yRot, 0, 1.5, 1.0)
                let seed = current_tick ^ ((entity_id as u64) << 20) ^ 0x5EED;
                let v = shoot_from_rotation(p.yaw, p.pitch, 1.5, 1.0, seed);
                let kind = match held_name {
                    "ender_pearl" => ProjectileKind::EnderPearl,
                    "snowball" => ProjectileKind::Snowball,
                    _ => ProjectileKind::Egg,
                };
                let eye = if p.pose == 5 { 1.27 } else { 1.62 };
                proj_spawns.push((p.dimension, p.x, p.y + eye - 0.1, p.z, v[0], v[1], v[2], 0.0, kind));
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
                guard.survival_dirty = true;
            }
            // 2f. Breeze Wind Charge -> AoE knockback burst + flips nearby doors/trapdoors/levers/fence gates!
            else if held_name == "wind_charge" {
                let yaw_rad = (p.yaw as f64).to_radians();
                let pitch_rad = (p.pitch as f64).to_radians();
                let spd = 1.6;
                proj_spawns.push((
                    p.dimension,
                    p.x,
                    p.y + 1.5,
                    p.z,
                    -yaw_rad.sin() * pitch_rad.cos() * spd,
                    -pitch_rad.sin() * spd,
                    yaw_rad.cos() * pitch_rad.cos() * spd,
                    1.0,
                    ProjectileKind::WindCharge,
                ));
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
                guard.survival_dirty = true;
            }
            // 2g. Trident / Bow: start pull-charge timer (released on PLAYER_ACTION status 5 = RELEASE_USE_ITEM!)
            else if held_name == "trident" || held.item_id == items::BOW {
                p.use_item_start_tick = Some(current_tick);
            }
            // 2h. Crossbow (`Multishot` 3-bolt spread + `Piercing` multi-target pass-through!)
            else if held_name == "crossbow" {
                let multishot = held.enchant_level_by_name("multishot") > 0;
                let pierce = held.enchant_level_by_name("piercing");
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
                    let angles: &[f64] = if multishot { &[-10.0, 0.0, 10.0] } else { &[0.0] };
                    let spd = 3.15;
                    let pitch_rad = (p.pitch as f64).to_radians();
                    for &deg in angles {
                        let yaw_rad = ((p.yaw as f64) + deg).to_radians();
                        proj_spawns.push((
                            p.dimension,
                            p.x,
                            p.y + 1.5,
                            p.z,
                            -yaw_rad.sin() * pitch_rad.cos() * spd,
                            -pitch_rad.sin() * spd,
                            yaw_rad.cos() * pitch_rad.cos() * spd,
                            9.0,
                            ProjectileKind::Arrow { punch: 0, flame: false, pierce_left: pierce },
                        ));
                    }
                    guard.survival_dirty = true;
                }
            }
        }

        if let Some((dim, x, y, z, pot_id)) = cloud_spawn {
            if let Some(pdef) = atomic_data::POTIONS.get(pot_id as usize) {
                let effs = &atomic_data::POTION_EFFECTS
                    [pdef.effect_start as usize..(pdef.effect_start as usize + pdef.effect_len as usize)];
                if let Some(ef) = effs.first() {
                    self.spawn_area_cloud_locked(
                        &mut guard,
                        dim,
                        x,
                        y,
                        z,
                        3.0,
                        ef.effect_id,
                        ef.amplifier,
                        (ef.duration_ticks as i32 / 4).max(20),
                        600,
                    );
                }
            }
        }

        for (dim, x, y, z, vx, vy, vz, dmg, kind) in proj_spawns {
            self.spawn_projectile_locked(&mut guard, entity_id, dim, x, y, z, vx, vy, vz, dmg, kind);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_area_cloud_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        x: f64,
        y: f64,
        z: f64,
        radius: f64,
        effect_id: u8,
        amplifier: u8,
        effect_duration: i32,
        ticks_left: u16,
    ) {
        if guard.area_clouds.len() >= 16 {
            return;
        }
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let comp = self.compression;
        let etype = atomic_data::entity_id_by_name("area_effect_cloud").unwrap_or(2) as i32;
        guard.broadcast_dim(dim, encode_spawn_entity(eid, uuid, etype, x, y, z, 0.0, 0.0, comp));
        guard.area_clouds.push(AreaEffectCloud {
            entity_id: eid,
            uuid,
            dimension: dim,
            x,
            y,
            z,
            radius,
            effect_id,
            amplifier,
            effect_duration,
            ticks_left,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_projectile_locked(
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
        kind: ProjectileKind,
    ) {
        if guard.arrows.len() >= 48 {
            return;
        }
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let comp = self.compression;
        let etype = atomic_data::entity_id_by_name(kind.type_name()).map_or(ARROW_ENTITY_TYPE_ID, |t| t as i32);
        guard.broadcast_dim(dim, encode_spawn_entity(eid, uuid, etype, x, y, z, 0.0, 0.0, comp));
        guard.broadcast_dim(dim, encode_set_entity_motion(eid, vx, vy, vz, comp));
        guard.arrows.push(ArrowProjectile {
            entity_id: eid,
            uuid,
            shooter_id,
            dimension: dim,
            kind,
            x,
            y,
            z,
            vx,
            vy,
            vz,
            damage,
            age_ticks: 0,
            in_ground: false,
            life: 0,
            last_state: 0,
        });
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
        self.spawn_projectile_locked(
            guard,
            shooter_id,
            dim,
            x,
            y,
            z,
            vx,
            vy,
            vz,
            damage,
            ProjectileKind::Arrow { punch: 0, flame: false, pierce_left: 0 },
        );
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
                let mut transient: Vec<ItemStack> = Vec::new();
                match win.kind {
                    OpenWindowKind::CraftingTable { grid, .. } => transient.extend_from_slice(&grid),
                    OpenWindowKind::Stonecutter { input, .. } => transient.push(input),
                    OpenWindowKind::Smithing { template, base, addition, .. } => {
                        transient.extend_from_slice(&[template, base, addition]);
                    }
                    OpenWindowKind::Anvil { left, right, .. } => {
                        transient.extend_from_slice(&[left, right]);
                    }
                    OpenWindowKind::Enchanting(es) => {
                        transient.extend_from_slice(&[es.item, es.lapis]);
                    }
                    OpenWindowKind::Merchant(ms) => {
                        transient.extend_from_slice(&[ms.input_a, ms.input_b]);
                    }
                    OpenWindowKind::Grindstone { top, bottom, .. } => {
                        transient.extend_from_slice(&[top, bottom]);
                    }
                    OpenWindowKind::Beacon { payment, .. } => {
                        transient.push(payment);
                    }
                    OpenWindowKind::Loom { banner, dye, pattern, .. } => {
                        transient.extend_from_slice(&[banner, dye, pattern]);
                    }
                    OpenWindowKind::CartographyTable { map_slot, add_slot, .. } => {
                        transient.extend_from_slice(&[map_slot, add_slot]);
                    }
                    _ => {}
                }
                // AbstractContainerMenu.removed: carried item first, then the menu's transient slots
                // (`clearContainer`), each via `placeItemBackInInventory` + per-slot packets.
                let mut order: Vec<ItemStack> = Vec::new();
                if !p.inventory.cursor.is_empty() {
                    order.push(p.inventory.cursor);
                    p.inventory.cursor = ItemStack::EMPTY;
                }
                order.extend(transient.into_iter().filter(|it| !it.is_empty()));
                let held = p.held_slot;
                let mut touched_all: Vec<usize> = Vec::new();
                for it in order {
                    let (touched, left) = crate::vanilla::menu::place_item_back_in_inventory(&mut p.inventory, held, it);
                    touched_all.extend(touched);
                    if let Some(l) = left {
                        return_items.push(l);
                    }
                }
                for slot in touched_all {
                    let c = match slot {
                        0..=8 => 36 + slot,
                        40 => 45,
                        _ => slot,
                    };
                    let _ = p.tx.try_send(encode_set_player_inventory(slot as i32, p.inventory.slots[c], comp));
                }
                if !return_items.is_empty() {
                    drop_pos = Some((p.dimension, p.x, p.y + 1.0, p.z));
                }
            } else if !p.inventory.cursor.is_empty() {
                // Closing the player inventory screen: carried item goes back as well.
                let c = p.inventory.cursor;
                p.inventory.cursor = ItemStack::EMPTY;
                let held = p.held_slot;
                let (touched, left) = crate::vanilla::menu::place_item_back_in_inventory(&mut p.inventory, held, c);
                for slot in touched {
                    let ci = match slot {
                        0..=8 => 36 + slot,
                        40 => 45,
                        _ => slot,
                    };
                    let _ = p.tx.try_send(encode_set_player_inventory(slot as i32, p.inventory.slots[ci], comp));
                }
                if let Some(l) = left {
                    return_items.push(l);
                    drop_pos = Some((p.dimension, p.x, p.y + 1.0, p.z));
                }
            }
        }
        if let Some((dim, x, y, z)) = drop_pos {
            for it in return_items {
                self.spawn_dropped_item_locked(&mut guard, dim, it, x, y, z);
            }
        }
    }

    pub fn handle_container_click(
        &self,
        entity_id: i32,
        pkt: &ContainerClickPacket,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, px, py, pz, tx)) = guard
            .players
            .get(&entity_id)
            .map(|p| (p.dimension, p.x, p.y + 1.0, p.z, p.tx.clone()))
        else {
            return;
        };
        // Experience orbs to award after the click: (source position or villager eid, amount)
        let mut xp_awards: Vec<(Result<(f64, f64, f64), i32>, i32)> = Vec::new();
        let feet = (px, py - 1.0, pz);

        let mut dropped = Vec::new();
        let mut comparator_dirty_pos: Option<BlockPos> = None;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.inventory.drag.creative = p.gamemode == 1;
            p.inventory.drag.result_locked = false;
        }
        if pkt.window_id == 0 {
            if let Some(p) = guard.players.get_mut(&entity_id) {
                let mut slots = p.inventory.slots;
                let mut cursor = p.inventory.cursor;
                let __before = slots.clone();
                let __before_cursor = cursor;
                dropped = handle_slot_click(
                    &mut slots,
                    &mut cursor,
                    &mut p.inventory.drag,
                    pkt.slot,
                    pkt.button,
                    pkt.mode,
                    crate::vanilla::menu::MenuType::PlayerInventory,
                    |i| i == 0,
                    &mut |s| {
                        for idx in 1..=4 {
                            consume_craft_slot(&mut s[idx]);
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
                for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                    let _ = tx.try_send(__pkt);
                }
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
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Crafting,
                            |i| i == 0,
                            &mut |s| {
                                for idx in 1..=9 {
                                    consume_craft_slot(&mut s[idx]);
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
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Furnace { pos, station }) => {
                    let mut f = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::Furnace(fs)) => fs.clone(),
                        _ => FurnaceState::new_station(station),
                    };
                    let mut awarded_xp = 0i32;
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[0] = f.input;
                        slots[1] = f.fuel;
                        slots[2] = f.output;
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Furnace,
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
                        // AbstractFurnaceBlockEntity.createExperience at the player
                        if awarded_xp > 0 {
                            xp_awards.push((Ok(feet), awarded_xp));
                        }
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::Furnace(f));
                    comparator_dirty_pos = Some(pos);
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
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Container { size: 27, shulker: false, dispenser: false },
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        ch.slots.copy_from_slice(&slots[0..27]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[27..63]);
                        p.inventory.cursor = cursor;
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::Chest(ch));
                    comparator_dirty_pos = Some(pos);
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::VehicleChest { vehicle_eid }) => {
                    let mut vslots = guard
                        .vehicles
                        .iter()
                        .find(|v| v.entity_id == vehicle_eid)
                        .and_then(|v| v.container.as_deref().copied())
                        .unwrap_or([ItemStack::EMPTY; 27]);
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 63];
                        slots[0..27].copy_from_slice(&vslots);
                        slots[27..63].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Container { size: 27, shulker: false, dispenser: false },
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        vslots.copy_from_slice(&slots[0..27]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[27..63]);
                        p.inventory.cursor = cursor;
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    if let Some(v) = guard.vehicles.iter_mut().find(|v| v.entity_id == vehicle_eid) {
                        if let Some(c) = v.container.as_deref_mut() {
                            *c = vslots;
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::ShulkerBox { pos }) => {
                    let mut ch = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::ShulkerBox(c)) => c.clone(),
                        _ => ChestState::default(),
                    };
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        // Prevent placing a Shulker Box inside another Shulker Box (vanilla rule!)
                        let cursor_is_shulker = !p.inventory.cursor.is_empty()
                            && items::item_name(p.inventory.cursor.item_id).ends_with("shulker_box");
                        let placing_in_shulker = (0..27).contains(&pkt.slot);
                        if !(cursor_is_shulker && placing_in_shulker) {
                            let mut slots = vec![ItemStack::EMPTY; 63];
                            slots[0..27].copy_from_slice(&ch.slots);
                            slots[27..63].copy_from_slice(&p.inventory.slots[9..45]);
                            let mut cursor = p.inventory.cursor;
                            let __before = slots.clone();
                            let __before_cursor = cursor;
                            dropped = handle_slot_click(
                                &mut slots,
                                &mut cursor,
                                &mut p.inventory.drag,
                                pkt.slot,
                                pkt.button,
                                pkt.mode,
                                crate::vanilla::menu::MenuType::Container { size: 27, shulker: true, dispenser: false },
                                |_| false,
                                &mut |_| {},
                                &mut |_| {},
                            );
                            ch.slots.copy_from_slice(&slots[0..27]);
                            p.inventory.slots[9..45].copy_from_slice(&slots[27..63]);
                            p.inventory.cursor = cursor;
                            for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                                let _ = tx.try_send(__pkt);
                            }
                        }
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::ShulkerBox(ch));
                    comparator_dirty_pos = Some(pos);
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::EnderChest) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 63];
                        slots[0..27].copy_from_slice(&p.inventory.ender_chest);
                        slots[27..63].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Container { size: 27, shulker: false, dispenser: false },
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        p.inventory.ender_chest.copy_from_slice(&slots[0..27]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[27..63]);
                        p.inventory.cursor = cursor;
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::BrewingStand { pos }) => {
                    let mut bs = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::BrewingStand(b)) => b.clone(),
                        _ => BrewingStandState::default(),
                    };
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 41];
                        slots[0..5].copy_from_slice(&bs.slots);
                        slots[5..41].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Brewing,
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        bs.slots.copy_from_slice(&slots[0..5]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[5..41]);
                        p.inventory.cursor = cursor;
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::BrewingStand(bs));
                    comparator_dirty_pos = Some(pos);
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Hopper { pos }) => {
                    let mut hp = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::Hopper(h)) => h.clone(),
                        _ => HopperState::default(),
                    };
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 41];
                        slots[0..5].copy_from_slice(&hp.slots);
                        slots[5..41].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Container { size: 5, shulker: false, dispenser: false },
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        hp.slots.copy_from_slice(&slots[0..5]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[5..41]);
                        p.inventory.cursor = cursor;
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::Hopper(hp));
                    comparator_dirty_pos = Some(pos);
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Dispenser { pos }) => {
                    let mut ds = match guard.block_entities.get(&(dim, pos)) {
                        Some(BlockEntityState::Dispenser(d)) => d.clone(),
                        _ => DispenserState::default(),
                    };
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 45];
                        slots[0..9].copy_from_slice(&ds.slots);
                        slots[9..45].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Container { size: 9, shulker: false, dispenser: true },
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        ds.slots.copy_from_slice(&slots[0..9]);
                        p.inventory.slots[9..45].copy_from_slice(&slots[9..45]);
                        p.inventory.cursor = cursor;
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.block_entities.insert((dim, pos), BlockEntityState::Dispenser(ds));
                    comparator_dirty_pos = Some(pos);
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Grindstone { top, bottom, output }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[0] = top;
                        slots[1] = bottom;
                        slots[2] = output;
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        let mut xp_refund = 0i32;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Grindstone,
                            |i| i == 2,
                            &mut |s| {
                                let (_, xp) = compute_grindstone_result(s[0], s[1]);
                                xp_refund += xp;
                                s[0] = ItemStack::EMPTY;
                                s[1] = ItemStack::EMPTY;
                                s[2] = ItemStack::EMPTY;
                            },
                            &mut |s| {
                                s[2] = compute_grindstone_result(s[0], s[1]).0;
                            },
                        );
                        if xp_refund > 0 {
                            xp_awards.push((Ok(feet), xp_refund));
                        }
                        p.inventory.slots[9..45].copy_from_slice(&slots[3..39]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Grindstone {
                                top: slots[0],
                                bottom: slots[1],
                                output: slots[2],
                            },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Stonecutter { input, selected }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 38];
                        slots[0] = input;
                        let compute_sc = |inp: ItemStack, sel: usize| -> ItemStack {
                            if inp.is_empty() || inp.item_id <= 0 {
                                return ItemStack::EMPTY;
                            }
                            let recs = atomic_data::stonecutting_for_item(inp.item_id as u16);
                            recs.get(sel)
                                .or_else(|| recs.first())
                                .and_then(|&ri| atomic_data::STONECUTTING_RECIPES.get(ri as usize))
                                .map(|r| ItemStack::new(r.output_id as i32, r.output_count))
                                .unwrap_or(ItemStack::EMPTY)
                        };
                        slots[1] = compute_sc(input, selected);
                        slots[2..38].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Stonecutter,
                            |i| i == 1,
                            &mut |s| {
                                consume_craft_slot(&mut s[0]);
                                s[1] = compute_sc(s[0], selected);
                            },
                            &mut |s| {
                                s[1] = compute_sc(s[0], selected);
                            },
                        );
                        p.inventory.slots[9..45].copy_from_slice(&slots[2..38]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Stonecutter {
                                input: slots[0],
                                selected,
                            },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Smithing { template, base, addition, output }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 40];
                        slots[0] = template;
                        slots[1] = base;
                        slots[2] = addition;
                        slots[3] = output;
                        slots[4..40].copy_from_slice(&p.inventory.slots[9..45]);
                        let compute_sm = |s: &[ItemStack]| -> ItemStack {
                            if s[0].is_empty() || s[1].is_empty() || s[2].is_empty() {
                                return ItemStack::EMPTY;
                            }
                            if let Some(out_id) = atomic_data::match_smithing(
                                s[0].item_id as u16,
                                s[1].item_id as u16,
                                s[2].item_id as u16,
                            ) {
                                let mut out = s[1];
                                out.item_id = out_id as i32;
                                out.count = 1;
                                out
                            } else {
                                ItemStack::EMPTY
                            }
                        };
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Combiner { inputs: 3 },
                            |i| i == 3,
                            &mut |s| {
                                consume_craft_slot(&mut s[0]);
                                consume_craft_slot(&mut s[1]);
                                consume_craft_slot(&mut s[2]);
                                s[3] = compute_sm(s);
                            },
                            &mut |s| {
                                s[3] = compute_sm(s);
                            },
                        );
                        p.inventory.slots[9..45].copy_from_slice(&slots[4..40]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Smithing {
                                template: slots[0],
                                base: slots[1],
                                addition: slots[2],
                                output: slots[3],
                            },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Anvil { left, right, output, rename_text, repair_cost }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[0] = left;
                        slots[1] = right;
                        slots[2] = output;
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        let rname = rename_text.clone();
                        let mut took_output = false;
                        // AnvilMenu.mayPickup: (infinite materials || level >= cost) && cost > 0
                        p.inventory.drag.result_locked =
                            !((p.gamemode == 1 || p.vitals.xp_level >= repair_cost as i32) && repair_cost > 0);
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Combiner { inputs: 2 },
                            |i| i == 2,
                            &mut |s| {
                                s[0] = ItemStack::EMPTY;
                                if !s[1].is_empty() {
                                    s[1].count -= 1;
                                    if s[1].count == 0 {
                                        s[1] = ItemStack::EMPTY;
                                    }
                                }
                                s[2] = ItemStack::EMPTY;
                                took_output = true;
                            },
                            &mut |s| {
                                let (out, _) = compute_anvil_result_with_rename(s[0], s[1], &rname);
                                s[2] = out;
                            },
                        );
                        let new_cost = if took_output {
                            if p.gamemode == 0 && repair_cost > 0 {
                                p.vitals.xp_level = (p.vitals.xp_level - repair_cost as i32).max(0);
                                let _ = p.tx.try_send(encode_set_experience(
                                    p.vitals.xp_progress,
                                    p.vitals.xp_level,
                                    p.vitals.xp_total,
                                    comp,
                                ));
                            }
                            0
                        } else {
                            compute_anvil_result_with_rename(slots[0], slots[1], &rname).1
                        };
                        p.inventory.slots[9..45].copy_from_slice(&slots[3..39]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Anvil {
                                left: slots[0],
                                right: slots[1],
                                output: slots[2],
                                rename_text,
                                repair_cost: new_cost,
                            },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                        let _ = tx.try_send(encode_container_set_data(pkt.window_id, 0, new_cost as i16, comp));
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Enchanting(mut es)) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 38];
                        slots[0] = es.item;
                        slots[1] = es.lapis;
                        slots[2..38].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Enchanting,
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        es.item = slots[0];
                        es.lapis = slots[1];
                        let eseed = p.enchant_seed;
                        es.recompute(eseed);
                        p.inventory.slots[9..45].copy_from_slice(&slots[2..38]);
                        p.inventory.cursor = cursor;
                        let wid = pkt.window_id;
                        for prop in 0..3 {
                            let _ = tx.try_send(encode_container_set_data(wid, prop as i16, es.level_reqs[prop], comp));
                            let _ = tx.try_send(encode_container_set_data(wid, (4 + prop) as i16, es.clue_ids[prop], comp));
                            let _ = tx.try_send(encode_container_set_data(wid, (7 + prop) as i16, es.clue_lvls[prop], comp));
                        }
                        let _ = tx.try_send(encode_container_set_data(wid, 3, (eseed & 0xFFFF) as i16, comp));
                        p.open_window = Some(OpenWindow {
                            window_id: wid,
                            kind: OpenWindowKind::Enchanting(es),
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Merchant(mut ms)) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[0] = ms.input_a;
                        slots[1] = ms.input_b;
                        slots[2] = ms.output;
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        let offers = ms.offers.clone();
                        let sel = ms.selected;
                        let compute_trade_out = |s: &[ItemStack]| -> ItemStack {
                            let Some(off) = offers.get(sel) else {
                                return ItemStack::EMPTY;
                            };
                            if off.uses >= off.max_uses {
                                return ItemStack::EMPTY;
                            }
                            let a_ok = s[0].item_id == off.cost_a_id && (s[0].count as i32) >= off.cost_a_count;
                            let b_ok = match off.cost_b {
                                Some((bid, bcnt)) => s[1].item_id == bid && (s[1].count as i32) >= bcnt,
                                None => true,
                            };
                            if a_ok && b_ok { off.result } else { ItemStack::EMPTY }
                        };
                        let mut trade_done = false;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::InputsResult { inputs: 2 },
                            |i| i == 2,
                            &mut |s| {
                                if let Some(off) = offers.get(sel) {
                                    s[0].count = s[0].count.saturating_sub(off.cost_a_count as u8);
                                    if s[0].count == 0 {
                                        s[0] = ItemStack::EMPTY;
                                    }
                                    if let Some((_, bcnt)) = off.cost_b {
                                        s[1].count = s[1].count.saturating_sub(bcnt as u8);
                                        if s[1].count == 0 {
                                            s[1] = ItemStack::EMPTY;
                                        }
                                    }
                                    trade_done = true;
                                }
                                s[2] = compute_trade_out(s);
                            },
                            &mut |s| {
                                s[2] = compute_trade_out(s);
                            },
                        );
                        if trade_done {
                            if let Some(off) = ms.offers.get_mut(sel) {
                                off.uses += 1;
                                // Villager.rewardTradeXp: an orb of 3..=6 at the villager
                                let r = (rnd_unit(current_tick ^ ((entity_id as u64) << 24) ^ off.uses as u64) * 4.0) as i32;
                                xp_awards.push((Err(ms.villager_eid), 3 + r));
                            }
                        }
                        ms.input_a = slots[0];
                        ms.input_b = slots[1];
                        ms.output = slots[2];
                        p.inventory.slots[9..45].copy_from_slice(&slots[3..39]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Merchant(ms),
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Beacon { pos, payment }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 37];
                        slots[0] = payment;
                        slots[1..37].copy_from_slice(&p.inventory.slots[9..45]);
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::Beacon,
                            |_| false,
                            &mut |_| {},
                            &mut |_| {},
                        );
                        p.inventory.slots[9..45].copy_from_slice(&slots[1..37]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Beacon { pos, payment: slots[0] },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Loom { banner, dye, pattern, output, selected }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 40];
                        slots[0] = banner;
                        slots[1] = dye;
                        slots[2] = pattern;
                        slots[3] = output;
                        slots[4..40].copy_from_slice(&p.inventory.slots[9..45]);
                        let compute_loom = |s: &[ItemStack]| -> ItemStack {
                            if !s[0].is_empty() && !s[1].is_empty()
                                && items::item_name(s[0].item_id).ends_with("_banner")
                                && items::item_name(s[1].item_id).ends_with("_dye")
                            {
                                let mut out = s[0];
                                out.count = 1;
                                out
                            } else {
                                ItemStack::EMPTY
                            }
                        };
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::InputsResult { inputs: 3 },
                            |i| i == 3,
                            &mut |s| {
                                consume_craft_slot(&mut s[0]);
                                consume_craft_slot(&mut s[1]);
                                s[3] = compute_loom(s);
                            },
                            &mut |s| {
                                s[3] = compute_loom(s);
                            },
                        );
                        p.inventory.slots[9..45].copy_from_slice(&slots[4..40]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Loom {
                                banner: slots[0],
                                dye: slots[1],
                                pattern: slots[2],
                                output: slots[3],
                                selected,
                            },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::CartographyTable { map_slot, add_slot, output }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[0] = map_slot;
                        slots[1] = add_slot;
                        slots[2] = output;
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let compute_carto = |s: &[ItemStack]| -> ItemStack {
                            if s[0].is_empty() || s[1].is_empty() {
                                return ItemStack::EMPTY;
                            }
                            let n0 = items::item_name(s[0].item_id);
                            let n1 = items::item_name(s[1].item_id);
                            if n0 == "filled_map" && n1 == "map" {
                                let mut out = s[0];
                                out.count = 2;
                                out
                            } else if n0 == "filled_map" && (n1 == "paper" || n1 == "glass_pane") {
                                let mut out = s[0];
                                out.count = 1;
                                out
                            } else {
                                ItemStack::EMPTY
                            }
                        };
                        let mut cursor = p.inventory.cursor;
                        let __before = slots.clone();
                        let __before_cursor = cursor;
                        dropped = handle_slot_click(
                            &mut slots,
                            &mut cursor,
                            &mut p.inventory.drag,
                            pkt.slot,
                            pkt.button,
                            pkt.mode,
                            crate::vanilla::menu::MenuType::InputsResult { inputs: 2 },
                            |i| i == 2,
                            &mut |s| {
                                consume_craft_slot(&mut s[0]);
                                consume_craft_slot(&mut s[1]);
                                s[2] = compute_carto(s);
                            },
                            &mut |s| {
                                s[2] = compute_carto(s);
                            },
                        );
                        p.inventory.slots[9..45].copy_from_slice(&slots[3..39]);
                        p.inventory.cursor = cursor;
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::CartographyTable {
                                map_slot: slots[0],
                                add_slot: slots[1],
                                output: slots[2],
                            },
                        });
                        for __pkt in crate::vanilla::menu::sync_after_click(pkt, &mut p.inventory.state_id, &__before, &slots[..], __before_cursor, cursor, comp) {
                            let _ = tx.try_send(__pkt);
                        }
                    }
                    guard.survival_dirty = true;
                }
                Some(OpenWindowKind::Lectern { pos, page, book }) => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.open_window = Some(OpenWindow {
                            window_id: pkt.window_id,
                            kind: OpenWindowKind::Lectern { pos, page, book },
                        });
                    }
                }
                None => {}
            }
        }

        // Sync live Comparator container fullness signal (0..=15) whenever a container changed!
        // The click response synchronised the client's view of the menu.
        crate::vanilla::menu::adopt_remote(&mut guard, entity_id);
        if let Some(cpos) = comparator_dirty_pos {
            let sig = guard
                .block_entities
                .get(&(dim, cpos))
                .map(|be| be.comparator_signal())
                .unwrap_or(0);
            let cev = guard
                .world_for_mut(dim)
                .update_container_signal(cpos, sig, current_tick, interner);
            self.broadcast_world_events_locked(&mut guard, dim, cev);
        }

        for it in dropped {
            self.spawn_dropped_item_locked(&mut guard, dim, it, px, py, pz);
        }
        for (src, amount) in xp_awards {
            let pos = match src {
                Ok(p) => Some(p),
                Err(veid) => guard.mobs.iter().find(|m| m.entity_id == veid).map(|m| (m.x, m.y + 0.5, m.z)),
            };
            if let Some(pos) = pos {
                self.award_xp_locked(&mut guard, dim, pos, amount);
            }
        }
    }

    /// Damage a player with data-driven damage flags, Shield blocking, armor+EPF reduction,
    /// durability wear, 10-tick i-frames, knockback, Totem of Undying, and death drops.
    pub(crate) fn damage_player_locked(
        &self,
        guard: &mut TenantInner,
        target_eid: i32,
        raw_damage: f32,
        damage_type: i32,
        attacker_eid: Option<i32>,
        knockback: Option<(f64, f64, f64)>,
    ) -> bool {
        let comp = self.compression;
        let dflags = atomic_data::damage_type_def(damage_type)
            .map(|d| d.tag_mask)
            .unwrap_or(0);
        // Source position of the attack (`DamageSource.getSourcePosition`).
        let source_pos = attacker_eid.and_then(|a| {
            guard
                .players
                .get(&a)
                .map(|p| (p.x, p.z))
                .or_else(|| guard.mobs.iter().find(|m| m.entity_id == a).map(|m| (m.x, m.z)))
        });
        let now = guard.meta.world_age.max(0) as u64;
        let Some((dim, armor, tough, ench_mult, has_shield, is_creative, username)) =
            guard.players.get(&target_eid).map(|p| {
                let (a, t) = p.inventory.total_armor();
                let armor_slots = p.inventory.armor_slots();
                let (em, _thorns) = armor_enchant_mitigation(&armor_slots, dflags);
                // LivingEntity.getItemBlockingWith: using a `blocks_attacks` item for >= its
                // block delay (shield: 0.25 s), then BlocksAttacks.resolveBlockedDamage (90 deg).
                let used = p.inventory.slots[if p.use_hand == 1 { 45 } else { 36 + (p.held_slot as usize % 9) }];
                let blocking_item = p.use_item_start_tick.is_some_and(|t| now.saturating_sub(t) >= 5)
                    && (atomic_data::item_def(used.item_id.max(0) as u16).flags & item_flags::BLOCKS_ATTACKS) != 0;
                let facing = source_pos.is_some_and(|(sx, sz)| {
                    let (dx, dz) = (sx - p.x, sz - p.z);
                    let len = (dx * dx + dz * dz).sqrt();
                    if len < 1.0e-4 {
                        return false;
                    }
                    let yaw = (p.yaw as f64).to_radians();
                    let dot = (dx / len) * -yaw.sin() + (dz / len) * yaw.cos();
                    dot.clamp(-1.0, 1.0).acos() <= std::f64::consts::FRAC_PI_2
                });
                (p.dimension, a, t, em, blocking_item && facing, p.gamemode == 1, p.username.clone())
            })
        else {
            return false;
        };

        let difficulty = guard.settings.difficulty;
        let by_living_non_player = attacker_eid.is_some_and(|a| !guard.players.contains_key(&a))
            && attacker_eid.is_some_and(|a| guard.mobs.iter().any(|m| m.entity_id == a));
        let outcome = match guard.players.get_mut(&target_eid) {
            Some(p) => {
                let v = &mut p.vitals;
                let tags = crate::vanilla::living::damage_tags(damage_type);
                let bypass_shield = tags & crate::vanilla::damage_data::tag::BYPASSES_SHIELD != 0;
                if has_shield && raw_damage > 0.0 && !bypass_shield && !v.is_dead {
                    crate::combat::DamageOutcome {
                        applied: false,
                        full_hit: false,
                        final_damage: 0.0,
                        blocked_by_shield: true,
                        died: false,
                    }
                } else {
                    let r = crate::vanilla::living::hurt_player(
                        v,
                        raw_damage,
                        damage_type,
                        &crate::vanilla::living::HurtCtx {
                            armor,
                            toughness: tough,
                            enchant_protection: ((1.0 - ench_mult) * 25.0).clamp(0.0, 20.0),
                            creative: is_creative,
                            difficulty,
                            by_living_non_player,
                            has_attacker: attacker_eid.is_some(),
                        },
                    );
                    crate::combat::DamageOutcome {
                        applied: r.hurt,
                        full_hit: r.full_hit,
                        final_damage: r.health_lost,
                        blocked_by_shield: false,
                        died: r.died,
                    }
                }
            }
            None => return false,
        };
        if outcome.blocked_by_shield {
            // Damage shield durability by 1 + play shield block event (29)
            let seed_now = guard.meta.world_age as u64 ^ (target_eid as u64);
            // LivingEntity.blockUsingItem: an axe-wielding attacker disables the shield
            let disable_secs = attacker_eid
                .and_then(|a| guard.players.get(&a))
                .map(|a| a.inventory.hotbar_slot(a.held_slot))
                .filter(|w| items::item_name(w.item_id).ends_with("_axe"))
                .map_or(0.0, |_| 5.0);
            let mut disabled = false;
            if let Some(p) = guard.players.get_mut(&target_eid) {
                let idx = if p.use_hand == 1 { 45 } else { 36 + (p.held_slot as usize % 9) };
                p.inventory.slots[idx].apply_durability_damage(1, seed_now);
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_slot(0, sid, idx as i16, p.inventory.slots[idx], comp));
                if disable_secs > 0.0 {
                    let ticks = (disable_secs * 20.0) as i32;
                    let item = p.inventory.slots[idx].item_id;
                    p.item_cooldowns.retain(|&(i, _)| i != item);
                    p.item_cooldowns.push((item, now + ticks as u64));
                    p.use_item_start_tick = None;
                    let group = format!("minecraft:{}", items::item_name(item));
                    let _ = p.tx.try_send(encode_cooldown(&group, ticks, comp));
                    disabled = true;
                }
            }
            // Entity events: 29 shield block, 30 shield disabled
            guard.broadcast_dim(dim, encode_entity_event(target_eid, if disabled { 30 } else { 29 }, comp));
            return false;
        }
        if !outcome.applied {
            return false;
        }

        // Totem of Undying check (`item_flags::DEATH_PROTECTION`) on fatal non-void damage!
        let mut saved_by_totem = false;
        if outcome.died && damage_type != damage_type_id::OUT_OF_WORLD {
            if let Some(p) = guard.players.get_mut(&target_eid) {
                let main_idx = 36 + (p.held_slot as usize % 9);
                let totem_slot = if (atomic_data::item_def(p.inventory.slots[45].item_id.max(0) as u16).flags
                    & item_flags::DEATH_PROTECTION)
                    != 0
                {
                    Some(45usize)
                } else if (atomic_data::item_def(p.inventory.slots[main_idx].item_id.max(0) as u16).flags
                    & item_flags::DEATH_PROTECTION)
                    != 0
                {
                    Some(main_idx)
                } else {
                    None
                };
                if let Some(ts) = totem_slot {
                    p.inventory.slots[ts] = ItemStack::EMPTY;
                    p.vitals.trigger_totem_of_undying();
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_slot(0, sid, ts as i16, ItemStack::EMPTY, comp));
                    for ev in p.vitals.effects.take_sync_events() {
                        match ev {
                            EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } => {
                                let _ = p.tx.try_send(encode_update_mob_effect(
                                    target_eid,
                                    effect_id,
                                    amplifier,
                                    duration_ticks,
                                    0x06,
                                    comp,
                                ));
                            }
                            EffectSyncEvent::Remove { effect_id } => {
                                let _ = p.tx.try_send(encode_remove_mob_effect(target_eid, effect_id, comp));
                            }
                        }
                    }
                    saved_by_totem = true;
                }
            }
            if saved_by_totem {
                guard.broadcast_dim(dim, encode_entity_event(target_eid, 35, comp));
            }
        }

        // Armor durability wear on full non-armor-bypassing hits
        if outcome.full_hit && !saved_by_totem && (dflags & atomic_data::damage_flags::BYPASSES_ARMOR) == 0 {
            let seed_now = guard.meta.world_age as u64 ^ (target_eid as u64);
            if let Some(p) = guard.players.get_mut(&target_eid) {
                let mut wore = false;
                for idx in 5..=8 {
                    if p.inventory.slots[idx].max_damage() > 0 {
                        p.inventory.slots[idx].apply_durability_damage(1, seed_now.wrapping_add(idx as u64));
                        wore = true;
                    }
                }
                if wore {
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_content(
                        0,
                        sid,
                        &p.inventory.slots,
                        p.inventory.cursor,
                        comp,
                    ));
                }
            }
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

        if outcome.died && !saved_by_totem {
            let keep_inventory = guard.gamerules.get_bool(crate::vanilla::gamerules::rule::KEEP_INVENTORY);
            let mut death_drops = Vec::new();
            let mut dpos = (0.0, 64.0, 0.0);
            let mut feet = (0.0, 64.0, 0.0);
            let mut xp_drop = 0;
            if let Some(p) = guard.players.get_mut(&target_eid) {
                dpos = (p.x, p.y + 0.5, p.z);
                feet = (p.x, p.y, p.z);
                if !keep_inventory {
                    death_drops = p.inventory.clear_and_drain();
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_content(
                        0,
                        sid,
                        &p.inventory.slots,
                        ItemStack::EMPTY,
                        comp,
                    ));
                    // Player.getBaseExperienceReward
                    if p.gamemode != 3 {
                        xp_drop = (p.vitals.xp_level * 7).min(100);
                    }
                }
            }
            for it in death_drops {
                self.spawn_dropped_item_locked(guard, dim, it, dpos.0, dpos.1, dpos.2);
            }
            if xp_drop > 0 {
                self.award_xp_locked(guard, dim, feet, xp_drop);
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

    /// Handle melee combat (`INTERACT` action=1 Attack) AND mob interaction (action=0 feeding/breeding/shearing).
    pub fn handle_interact(&self, attacker_eid: i32, pkt: &InteractPacket, interner: &SectionInterner) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let now_tick = guard.meta.world_age.max(0) as u64;
        let Some((dim, ax, ay, az, held_item, held_slot, gamemode, sprinting, falling, is_dead, last_atk, melee_eff)) =
            guard.players.get(&attacker_eid).map(|p| {
                (
                    p.dimension,
                    p.x,
                    p.y,
                    p.z,
                    p.inventory.hotbar_slot(p.held_slot),
                    p.held_slot,
                    p.gamemode,
                    p.vitals.is_sprinting,
                    !p.on_ground && p.vitals.fall_distance > 0.1,
                    p.vitals.is_dead,
                    p.last_attack_tick,
                    p.vitals.melee_effect_modifier(),
                )
            })
        else {
            return;
        };
        if is_dead {
            return;
        }

        // Action 0 / 2: Right-click Vehicle (mount), Villager (trading), or Mob (feeding/breeding/shearing)
        if pkt.action == 0 || pkt.action == 2 {
            // 0a. Mount VehicleEntity (Boat / Minecart) or Open Mobile Container (ChestMinecart / HopperMinecart)!
            if let Some(vidx) = guard
                .vehicles
                .iter()
                .position(|v| v.entity_id == pkt.entity_id && v.dimension == dim)
            {
                let vkind = guard.vehicles[vidx].kind;
                if matches!(vkind, VehicleKind::ChestMinecart | VehicleKind::HopperMinecart) {
                    let vid = guard.vehicles[vidx].entity_id;
                    let vslots = guard.vehicles[vidx]
                        .container
                        .as_deref()
                        .copied()
                        .unwrap_or([ItemStack::EMPTY; 27]);
                    let title = if vkind == VehicleKind::HopperMinecart {
                        "Minecart with Hopper"
                    } else {
                        "Minecart with Chest"
                    };
                    if let Some(p) = guard.players.get_mut(&attacker_eid) {
                        let wid = p.next_window_id;
                        p.next_window_id = (p.next_window_id % 100) + 1;
                        p.open_window = Some(OpenWindow {
                            window_id: wid,
                            kind: OpenWindowKind::VehicleChest { vehicle_eid: vid },
                        });
                        let _ = p.tx.try_send(encode_open_screen(wid, menu_type::GENERIC_9X3, title, comp));
                        let mut slots = vec![ItemStack::EMPTY; 63];
                        slots[0..27].copy_from_slice(&vslots);
                        slots[27..63].copy_from_slice(&p.inventory.slots[9..45]);
                        let sid = p.inventory.next_state_id();
                        let _ = p.tx.try_send(encode_container_set_content(wid, sid, &slots, p.inventory.cursor, comp));
                    }
                    return;
                }
                let can_board = guard.vehicles[vidx].passenger_eid.is_none()
                    || guard.vehicles[vidx].passenger_eid == Some(attacker_eid);
                if can_board {
                    let (vid, vx, vy, vz) = {
                        let v = &mut guard.vehicles[vidx];
                        v.passenger_eid = Some(attacker_eid);
                        (v.entity_id, v.x, v.y, v.z)
                    };
                    if let Some(p) = guard.players.get_mut(&attacker_eid) {
                        p.riding_vehicle = Some(vid);
                        p.x = vx;
                        p.y = vy + 0.35;
                        p.z = vz;
                        p.vitals.fall_distance = 0.0;
                    }
                    guard.broadcast_dim(dim, encode_set_passengers(vid, &[attacker_eid], comp));
                }
                return;
            }

            if let Some(idx) = guard
                .mobs
                .iter()
                .position(|m| m.entity_id == pkt.entity_id && m.dimension == dim)
            {
                // 0b. Villager / Wandering Trader -> open Merchant trading UI + send MERCHANT_OFFERS (0x2D)!
                let mname = guard.mobs[idx].def().name;
                if mname == "villager" || mname == "wandering_trader" {
                    let meid = guard.mobs[idx].entity_id;
                    let title = if mname == "wandering_trader" {
                        "Wandering Trader"
                    } else {
                        // Scan 5x3x5 around Villager to claim nearby vanilla job workstation!
                        let vbp = BlockPos::new(
                            guard.mobs[idx].x.floor() as i32,
                            guard.mobs[idx].y.floor() as i32,
                            guard.mobs[idx].z.floor() as i32,
                        );
                        let mut claimed_prof: Option<(u8, &'static str)> = None;
                        if let Some(w) = guard.world_for(dim) {
                            'ws_scan: for dx in -4..=4 {
                                for dy in -1..=2 {
                                    for dz in -4..=4 {
                                        let bn = atomic_data::block_def_for_state(
                                            w.get_block(BlockPos::new(vbp.x + dx, vbp.y + dy, vbp.z + dz)),
                                        )
                                        .name;
                                        let p = match bn {
                                            "composter" => Some((1, "Farmer")),
                                            "lectern" => Some((2, "Librarian")),
                                            "brewing_stand" => Some((3, "Cleric")),
                                            "blast_furnace" => Some((4, "Armorer")),
                                            "grindstone" => Some((5, "Weaponsmith")),
                                            "smithing_table" => Some((6, "Toolsmith")),
                                            "stonecutter" => Some((7, "Mason")),
                                            "loom" => Some((8, "Shepherd")),
                                            "cartography_table" => Some((9, "Cartographer")),
                                            _ => None,
                                        };
                                        if p.is_some() {
                                            claimed_prof = p;
                                            break 'ws_scan;
                                        }
                                    }
                                }
                            }
                        }
                        if let Some((pid, pname)) = claimed_prof {
                            if let MobExtra::Villager { profession, .. } = &mut guard.mobs[idx].extra {
                                *profession = pid;
                            }
                            pname
                        } else {
                            "Villager"
                        }
                    };
                    if let Some(p) = guard.players.get_mut(&attacker_eid) {
                        let wid = p.next_window_id;
                        p.next_window_id = (p.next_window_id % 100) + 1;
                        let offers = default_villager_offers();
                        let wire_offers: Vec<MerchantOfferWire> = offers
                            .iter()
                            .map(|o| MerchantOfferWire {
                                cost_a_id: o.cost_a_id,
                                cost_a_count: o.cost_a_count,
                                result: o.result,
                                cost_b: o.cost_b,
                                uses: o.uses,
                                max_uses: o.max_uses,
                                xp: o.xp,
                                special_price: 0,
                                price_multiplier: 0.05,
                                demand: 0,
                            })
                            .collect();
                        let ms = MerchantSession {
                            villager_eid: meid,
                            input_a: ItemStack::EMPTY,
                            input_b: ItemStack::EMPTY,
                            output: ItemStack::EMPTY,
                            selected: 0,
                            offers,
                        };
                        p.open_window = Some(OpenWindow {
                            window_id: wid,
                            kind: OpenWindowKind::Merchant(ms),
                        });
                        let _ = p.tx.try_send(encode_open_screen(wid, menu_type::MERCHANT, title, comp));
                        let mut slots = vec![ItemStack::EMPTY; 39];
                        slots[3..39].copy_from_slice(&p.inventory.slots[9..45]);
                        let sid = p.inventory.next_state_id();
                        let _ = p.tx.try_send(encode_container_set_content(
                            wid,
                            sid,
                            &slots,
                            p.inventory.cursor,
                            comp,
                        ));
                        let _ = p.tx.try_send(encode_merchant_offers(
                            wid,
                            &wire_offers,
                            1,
                            0,
                            true,
                            true,
                            comp,
                        ));
                    }
                    return;
                }

                // 0c. Horse / Donkey / Mule / Pig / Strider Saddle Equip & Riding!
                let held_name = items::item_name(held_item.item_id);
                let is_mountable = matches!(mname, "horse" | "donkey" | "mule" | "pig" | "strider");
                if is_mountable && held_name == "saddle" && !matches!(guard.mobs[idx].extra, MobExtra::Saddled { .. }) {
                    guard.mobs[idx].extra = MobExtra::Saddled {
                        owner_eid: Some(attacker_eid),
                        rider_eid: None,
                    };
                    if gamemode == 0 {
                        if let Some(p) = guard.players.get_mut(&attacker_eid) {
                            let slot_idx = 36 + (held_slot as usize % 9);
                            p.inventory.consume_held(held_slot, 1);
                            let sid = p.inventory.next_state_id();
                            let _ = p.tx.try_send(encode_container_set_slot(
                                0,
                                sid,
                                slot_idx as i16,
                                p.inventory.slots[slot_idx],
                                comp,
                            ));
                        }
                    }
                    guard.broadcast_dim(dim, encode_entity_event(guard.mobs[idx].entity_id, 7, comp));
                    return;
                }
                if is_mountable {
                    let is_equine = matches!(mname, "horse" | "donkey" | "mule");
                    let can_mount = matches!(guard.mobs[idx].extra, MobExtra::Saddled { rider_eid: None, .. })
                        || (is_equine && held_item.is_empty());
                    if can_mount {
                        let prev_owner = match guard.mobs[idx].extra {
                            MobExtra::Saddled { owner_eid, .. } => owner_eid,
                            MobExtra::Tamed { owner_eid } => Some(owner_eid),
                            _ => None,
                        };
                        guard.mobs[idx].extra = MobExtra::Saddled {
                            owner_eid: prev_owner,
                            rider_eid: Some(attacker_eid),
                        };
                        let meid = guard.mobs[idx].entity_id;
                        let (mx, my, mz) = (guard.mobs[idx].x, guard.mobs[idx].y, guard.mobs[idx].z);
                        if let Some(p) = guard.players.get_mut(&attacker_eid) {
                            p.riding_vehicle = Some(meid);
                            p.x = mx;
                            p.y = my + 0.6;
                            p.z = mz;
                        }
                        guard.broadcast_dim(dim, encode_set_passengers(meid, &[attacker_eid], comp));
                        return;
                    }
                }

                // 0c2. Armadillo Brushing -> drop armadillo_scute!
                if mname == "armadillo" && held_name == "brush" {
                    let (mx, my, mz) = (guard.mobs[idx].x, guard.mobs[idx].y, guard.mobs[idx].z);
                    if let Some(scute_id) = atomic_data::item_id_by_name("armadillo_scute") {
                        self.spawn_dropped_item_locked(&mut guard, dim, ItemStack::new(scute_id as i32, 1), mx, my + 0.4, mz);
                    }
                    return;
                }

                // 0d. Wolf / Cat / Horse Taming (Bone -> Wolf, Cod/Salmon -> Cat, Apple/Wheat -> Horse)!
                let is_tame_item = (mname == "wolf" && held_name == "bone")
                    || (mname == "cat" && matches!(held_name, "cod" | "salmon"))
                    || (mname == "horse" && matches!(held_name, "apple" | "golden_apple" | "wheat"));
                if is_tame_item && !matches!(guard.mobs[idx].extra, MobExtra::Tamed { .. }) {
                    guard.mobs[idx].extra = MobExtra::Tamed { owner_eid: attacker_eid };
                    let meid = guard.mobs[idx].entity_id;
                    if gamemode == 0 {
                        if let Some(p) = guard.players.get_mut(&attacker_eid) {
                            let slot_idx = 36 + (held_slot as usize % 9);
                            p.inventory.consume_held(held_slot, 1);
                            let sid = p.inventory.next_state_id();
                            let _ = p.tx.try_send(encode_container_set_slot(
                                0,
                                sid,
                                slot_idx as i16,
                                p.inventory.slots[slot_idx],
                                comp,
                            ));
                        }
                    }
                    guard.broadcast_dim(dim, encode_entity_event(meid, 7, comp)); // taming hearts!
                    return;
                }

                let (etype, mx, my, mz, can_feed, is_sheep_shear) = {
                    let m = &guard.mobs[idx];
                    let shear = held_item.item_id == items::SHEARS
                        && matches!(m.extra, MobExtra::Sheep { sheared: false });
                    (
                        m.entity_type_id,
                        m.x,
                        m.y,
                        m.z,
                        m.is_tempted_by(held_item.item_id) && m.love_ticks == 0,
                        shear,
                    )
                };
                if is_sheep_shear {
                    guard.mobs[idx].extra = MobExtra::Sheep { sheared: true };
                    self.spawn_dropped_item_locked(
                        &mut guard,
                        dim,
                        ItemStack::new(items::WHITE_WOOL, 2),
                        mx,
                        my + 0.5,
                        mz,
                    );
                    return;
                }
                if can_feed {
                    guard.mobs[idx].love_ticks = 600;
                    if gamemode == 0 {
                        if let Some(p) = guard.players.get_mut(&attacker_eid) {
                            let slot_idx = 36 + (held_slot as usize % 9);
                            p.inventory.consume_held(held_slot, 1);
                            let sid = p.inventory.next_state_id();
                            let _ = p.tx.try_send(encode_container_set_slot(
                                0,
                                sid,
                                slot_idx as i16,
                                p.inventory.slots[slot_idx],
                                comp,
                            ));
                        }
                    }
                    // Look for a nearby partner of the same entity_type_id in love -> spawn baby!
                    let partner_idx = guard.mobs.iter().enumerate().position(|(i, other)| {
                        i != idx
                            && other.dimension == dim
                            && other.entity_type_id == etype
                            && other.love_ticks > 0
                            && (other.x - mx).powi(2) + (other.z - mz).powi(2) <= 64.0
                    });
                    if let Some(pidx) = partner_idx {
                        guard.mobs[idx].love_ticks = 0;
                        guard.mobs[pidx].love_ticks = 0;
                        let eid = self.alloc_entity_id();
                        let uuid = Uuid::new_v4();
                        let mut baby = WorldMob::new(eid, uuid, etype, dim, mx, my, mz);
                        baby.is_baby = true;
                        guard.broadcast_dim(
                            dim,
                            encode_spawn_entity(eid, uuid, baby.entity_type(), mx, my, mz, 0.0, 0.0, comp),
                        );
                        guard.mobs.push(baby);
                    }
                }
            }
            return;
        }

        if pkt.action != 1 {
            return;
        }

        let elapsed_ticks = if last_atk == 0 { 100 } else { now_tick.saturating_sub(last_atk) };
        let cd_mult = attack_cooldown_multiplier(elapsed_ticks, held_item.item_id);
        let raw_base = (items::attack_damage(held_item.item_id) + melee_eff).max(0.5);
        let base_dmg = raw_base * cd_mult;
        let dmg_core = if falling && cd_mult > 0.9 { base_dmg * 1.5 } else { base_dmg };
        let dmg_seed = now_tick.wrapping_mul(6364136223846793005) ^ (pkt.entity_id as u64);

        if let Some(p) = guard.players.get_mut(&attacker_eid) {
            p.last_attack_tick = now_tick;
            p.vitals.add_exhaustion(0.1);
            if gamemode == 0 {
                let slot_idx = 36 + (held_slot as usize % 9);
                if p.inventory.slots[slot_idx].max_damage() > 0 {
                    p.inventory.slots[slot_idx].apply_durability_damage(1, dmg_seed);
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_slot(
                        0,
                        sid,
                        slot_idx as i16,
                        p.inventory.slots[slot_idx],
                        comp,
                    ));
                }
            }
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
                let (ench_dmg, kb_lvl, fire_t, _) = weapon_enchant_bonuses(held_item, false, false);
                let total_dmg = dmg_core + ench_dmg * cd_mult;
                let (mut kx, ky, mut kz) = knockback_vector(ax, az, vx, vz, sprinting);
                if kb_lvl > 0 {
                    let scale = 1.0 + 0.5 * (kb_lvl as f64);
                    kx *= scale;
                    kz *= scale;
                }
                if fire_t > 0 {
                    if let Some(vp) = guard.players.get_mut(&pkt.entity_id) {
                        vp.vitals.fire_ticks = vp.vitals.fire_ticks.max(fire_t);
                    }
                }
                self.damage_player_locked(
                    &mut guard,
                    pkt.entity_id,
                    total_dmg,
                    damage_type_id::PLAYER_ATTACK,
                    Some(attacker_eid),
                    Some((kx, ky, kz)),
                );
            }
            return;
        }

        // Case 1b: Attacking a VehicleEntity (Boat / Minecart) -> destroy & drop item!
        if let Some(vidx) = guard
            .vehicles
            .iter()
            .position(|v| v.entity_id == pkt.entity_id && v.dimension == dim)
        {
            let v = guard.vehicles.remove(vidx);
            if let Some(peid) = v.passenger_eid {
                if let Some(p) = guard.players.get_mut(&peid) {
                    if p.riding_vehicle == Some(v.entity_id) {
                        p.riding_vehicle = None;
                    }
                }
                guard.broadcast_dim(dim, encode_set_passengers(v.entity_id, &[], comp));
            }
            guard.broadcast_dim(dim, encode_remove_entities(&[v.entity_id], comp));
            let drop_name = atomic_data::entity_def(v.entity_type_id)
                .map(|d| d.name)
                .unwrap_or("oak_boat");
            if let Some(iid) = items::item_from_name(drop_name) {
                self.spawn_dropped_item_locked(
                    &mut guard,
                    dim,
                    ItemStack::new(iid, 1),
                    v.x,
                    v.y + 0.2,
                    v.z,
                );
            }
            return;
        }

        // Case 2: Attacking ANY of the 151 Mob / Entity types (PvE + End Crystal detonation!)
        let mob_idx = guard
            .mobs
            .iter()
            .position(|m| m.entity_id == pkt.entity_id && m.dimension == dim);
        if let Some(idx) = mob_idx {
            if guard.mobs[idx].def().name == "end_crystal" {
                let ec = guard.mobs.remove(idx);
                guard.broadcast_dim(dim, encode_remove_entities(&[ec.entity_id], comp));
                let pos = BlockPos::new(ec.x.floor() as i32, ec.y.floor() as i32, ec.z.floor() as i32);
                self.detonate_explosion_locked(&mut guard, dim, pos, 6.0, now_tick, interner);
                return;
            }
            self.player_attack_mob_locked(&mut guard, attacker_eid, idx, held_item, raw_base, elapsed_ticks, dmg_seed, interner);
        }
    }

    /// Vanilla `Player.attack` against a mob: cooldown-scaled damage, enchantment bonus,
    /// critical hits, sprint/enchantment knockback along the attacker's yaw, and sweeping.
    #[allow(clippy::too_many_arguments)]
    fn player_attack_mob_locked(
        &self,
        guard: &mut TenantInner,
        attacker_eid: i32,
        idx: usize,
        held_item: ItemStack,
        attack_damage: f32,
        elapsed_ticks: u64,
        dmg_seed: u64,
        interner: &SectionInterner,
    ) {
        let Some(p) = guard.players.get(&attacker_eid) else { return };
        let (ax, ay, az, yaw, on_ground, sprinting, dim) = (p.x, p.y, p.z, p.yaw, p.on_ground, p.vitals.is_sprinting, p.dimension);
        let in_water = guard
            .world_for(dim)
            .is_some_and(|w| blocks::is_water_or_waterlogged(w.get_block(BlockPos::new(ax.floor() as i32, ay.floor() as i32, az.floor() as i32))));
        let can_crit = p.vitals.fall_distance > 0.0
            && !on_ground
            && !in_water
            && p.riding_vehicle.is_none()
            && !p.vitals.effects.has(crate::combat::effect_id::BLINDNESS);
        let (mx, my, mz) = {
            let m = &guard.mobs[idx];
            (m.x, m.y, m.z)
        };
        if (mx - ax).powi(2) + (my - ay).powi(2) + (mz - az).powi(2) > 36.0 {
            return;
        }
        let enchant_bonus = |m: &WorldMob| weapon_enchant_bonuses(held_item, m.is_undead(), m.is_arthropod()).0;
        let (_, kb_lvl, fire_t, looting_lvl) = {
            let m = &guard.mobs[idx];
            weapon_enchant_bonuses(held_item, m.is_undead(), m.is_arthropod())
        };
        // getAttackStrengthScale(0.5)
        let delay = items::attack_cooldown_ticks(held_item.item_id).max(1.0);
        let scale = ((elapsed_ticks as f32 + 0.5) / delay).clamp(0.0, 1.0);
        let mut f = attack_damage * (0.2 + scale * scale * 0.8);
        let f1 = enchant_bonus(&guard.mobs[idx]) * scale;
        if f <= 0.0 && f1 <= 0.0 {
            return;
        }
        let strong = scale > 0.9;
        let sprint_kb = sprinting && strong;
        let crit = strong && can_crit && !sprinting;
        if crit {
            f *= 1.5;
        }
        let is_sword = items::item_name(held_item.item_id).ends_with("_sword");
        let sweep = strong && !crit && !sprint_kb && on_ground && is_sword;
        let target_eid = guard.mobs[idx].entity_id;
        let r = self.hurt_mob_at(guard, idx, f + f1, damage_type_id::PLAYER_ATTACK, Some((attacker_eid, ax, az)));
        if !r.hurt {
            return;
        }
        let (sin, cos) = ((yaw as f64).to_radians().sin(), (yaw as f64).to_radians().cos());
        let f4 = kb_lvl as f64 + if sprint_kb { 1.0 } else { 0.0 };
        if f4 > 0.0 {
            let og = crate::vanilla::cmd_misc::mob_on_ground(guard, idx);
            crate::vanilla::cmd_misc::mob_knockback(&mut guard.mobs[idx], og, f4 * 0.5, sin, -cos);
            if let Some(p) = guard.players.get_mut(&attacker_eid) {
                p.vitals.is_sprinting = false;
            }
        }
        if fire_t > 0 && (guard.mobs[idx].def().flags & entity_flags::FIRE_IMMUNE) == 0 {
            let m = &mut guard.mobs[idx];
            m.fire_ticks = m.fire_ticks.max(fire_t);
        }
        self.sync_mob_motion(guard, idx);
        let mut died: Vec<i32> = Vec::new();
        if r.died {
            died.push(target_eid);
        }
        if sweep {
            // f5 = 1 + sweeping_damage_ratio * f over living entities near the target
            let lvl = held_item.enchant_level_by_name("sweeping_edge") as f32;
            let ratio = if lvl > 0.0 { lvl / (lvl + 1.0) } else { 0.0 };
            let f5 = 1.0 + ratio * f;
            let tb = {
                let m = &guard.mobs[idx];
                let s = if m.is_baby { 0.5 } else { 1.0 };
                let bb = atomic_world::physics::Aabb::of_entity(m.x, m.y, m.z, m.def().width as f64 * s, m.def().height as f64 * s);
                atomic_world::physics::Aabb { min: [bb.min[0] - 1.0, bb.min[1] - 0.25, bb.min[2] - 1.0], max: [bb.max[0] + 1.0, bb.max[1] + 0.25, bb.max[2] + 1.0] }
            };
            let victims: Vec<i32> = guard
                .mobs
                .iter()
                .filter(|m| {
                    let s = if m.is_baby { 0.5 } else { 1.0 };
                    m.entity_id != target_eid
                        && m.dimension == dim
                        && m.health > 0.0
                        && atomic_world::physics::Aabb::of_entity(m.x, m.y, m.z, m.def().width as f64 * s, m.def().height as f64 * s).intersects(&tb)
                        && (m.x - ax).powi(2) + (m.y - ay).powi(2) + (m.z - az).powi(2) < 9.0
                })
                .map(|m| m.entity_id)
                .collect();
            for veid in victims {
                let Some(vi) = guard.mobs.iter().position(|m| m.entity_id == veid) else { continue };
                let f6 = (f5 + enchant_bonus(&guard.mobs[vi])) * scale;
                let vr = self.hurt_mob_at(guard, vi, f6, damage_type_id::PLAYER_ATTACK, Some((attacker_eid, ax, az)));
                if vr.hurt {
                    let og = crate::vanilla::cmd_misc::mob_on_ground(guard, vi);
                    crate::vanilla::cmd_misc::mob_knockback(&mut guard.mobs[vi], og, 0.4, sin, -cos);
                    self.sync_mob_motion(guard, vi);
                    if vr.died {
                        died.push(veid);
                    }
                }
            }
        }
        for deid in died {
            if let Some(di) = guard.mobs.iter().position(|m| m.entity_id == deid) {
                let boss = guard.mobs[di].def().name;
                if matches!(boss, "ender_dragon" | "wither") {
                    let u = guard.mobs[di].uuid;
                    guard.broadcast_dim(dim, encode_boss_event_remove(u, self.compression));
                }
                let lv = if deid == target_eid { looting_lvl } else { 0 };
                self.kill_mob_locked(guard, di, Some(attacker_eid), lv, dmg_seed, interner);
            }
        }
        if let Some(m) = guard.mobs.iter().find(|m| m.entity_id == target_eid && matches!(m.def().name, "ender_dragon" | "wither")) {
            let (u, frac) = (m.uuid, (m.health / m.max_health().max(1.0)).clamp(0.0, 1.0));
            guard.broadcast_dim(dim, encode_boss_event_health(u, frac, self.compression));
        }
    }

    /// Vanilla mob death: death event, loot (gated by `doMobLoot`), XP to the killing player,
    /// slime splitting and boss specials. `attacker` is `None` for `/kill` and environmental deaths.
    pub(crate) fn kill_mob_locked(
        &self,
        guard: &mut TenantInner,
        idx: usize,
        attacker: Option<i32>,
        looting_lvl: u8,
        dmg_seed: u64,
        interner: &SectionInterner,
    ) {
        let comp = self.compression;
        let do_mob_loot = guard.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_MOB_LOOT);
        let dead = guard.mobs.remove(idx);
        let dim = dead.dimension;
            guard.broadcast_dim(dim, encode_entity_event(dead.entity_id, 3, comp));
            guard.broadcast_dim(dim, encode_remove_entities(&[dead.entity_id], comp));
            // Ender Dragon death: place Dragon Egg on End Fountain + activate End Exit Portal + 12,000 XP!
            if dead.def().name == "ender_dragon" {
                if let Some(egg_st) = atomic_data::default_state_by_name("dragon_egg") {
                    let egg_pos = BlockPos::new(0, 68, 0);
                    let _ = guard.world_for_mut(dim).set_block_raw(egg_pos, egg_st, interner);
                    guard.broadcast_dim(dim, encode_block_update(egg_pos, egg_st as i32, comp));
                }
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        if dx == 0 && dz == 0 {
                            continue;
                        }
                        let ep = BlockPos::new(dx, 64, dz);
                        let _ = guard.world_for_mut(dim).set_block_raw(ep, blocks::END_PORTAL, interner);
                        guard.broadcast_dim(dim, encode_block_update(ep, blocks::END_PORTAL as i32, comp));
                    }
                }
                if let Some(p) = attacker.and_then(|a| guard.players.get_mut(&a)) {
                    p.vitals.add_xp(12_000);
                    let _ = p.tx.try_send(encode_set_experience(
                        p.vitals.xp_progress,
                        p.vitals.xp_level,
                        p.vitals.xp_total,
                        comp,
                    ));
                }
            } else if dead.def().name == "wither" {
                if let Some(ns_id) = atomic_data::item_id_by_name("nether_star") {
                    self.spawn_dropped_item_locked(
                        guard,
                        dim,
                        ItemStack::new(ns_id as i32, 1),
                        dead.x,
                        dead.y + 0.5,
                        dead.z,
                    );
                }
            }
            // Slime / Magma Cube death splitting!
            if let MobExtra::Slime { size } = dead.extra {
                if size > 1 {
                    let child_size = size / 2;
                    for off in [-0.5f64, 0.5f64] {
                        let ceid = self.alloc_entity_id();
                        let cuuid = Uuid::new_v4();
                        let child = WorldMob::new_slime_child(
                            ceid,
                            cuuid,
                            dead.entity_type_id,
                            dim,
                            dead.x + off,
                            dead.y + 0.2,
                            dead.z - off,
                            child_size,
                        );
                        guard.broadcast_dim(
                            dim,
                            encode_spawn_entity(
                                ceid,
                                cuuid,
                                child.entity_type(),
                                child.x,
                                child.y,
                                child.z,
                                0.0,
                                0.0,
                                comp,
                            ),
                        );
                        guard.mobs.push(child);
                    }
                }
            }
            let (drops, xp) = dead.roll_death_drops(attacker.is_some(), looting_lvl, dmg_seed);
            let drops = if do_mob_loot { drops } else { Vec::new() };
            for drop_item in drops {
                self.spawn_dropped_item_locked(guard, dim, drop_item, dead.x, dead.y + 0.3, dead.z);
            }
            // LivingEntity.dropExperience: orbs at the mob (killed by a player, doMobLoot)
            if attacker.is_some_and(|a| guard.players.contains_key(&a)) && do_mob_loot && xp > 0 {
                self.award_xp_locked(guard, dim, (dead.x, dead.y, dead.z), xp);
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
        let keep_inventory = guard.gamerules.get_bool(crate::vanilla::gamerules::rule::KEEP_INVENTORY);
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if !p.vitals.is_dead {
                return;
            }
            p.vitals.reset_for_respawn();
            // ServerPlayer.restoreFrom: experience survives death only with keepInventory
            if !keep_inventory {
                p.vitals.xp_level = 0;
                p.vitals.xp_progress = 0.0;
                p.vitals.xp_total = 0;
                p.vitals.dirty_xp = true;
            }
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

    pub fn handle_container_button_click(&self, entity_id: i32, window_id: i32, button_id: i32) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some(p) = guard.players.get_mut(&entity_id) else {
            return;
        };
        let Some(win) = p.open_window.as_mut().filter(|w| w.window_id == window_id) else {
            return;
        };
        match &mut win.kind {
            OpenWindowKind::Enchanting(es) => {
                let slot = button_id as usize;
                if slot >= 3 || es.item.is_empty() || es.offers[slot].is_empty() {
                    return;
                }
                let req_lvl = es.level_reqs[slot] as i32;
                let cost_lvls = (slot as i32) + 1;
                let is_creative = p.gamemode == 1;
                if !is_creative {
                    if p.vitals.xp_level < req_lvl
                        || es.lapis.item_id != items::LAPIS_LAZULI
                        || (es.lapis.count as i32) < cost_lvls
                    {
                        return;
                    }
                    // Vanilla Enchanting deducts (slot + 1) XP levels & (slot + 1) lapis!
                    p.vitals.xp_level = (p.vitals.xp_level - cost_lvls).max(0);
                    es.lapis.count -= cost_lvls as u8;
                    if es.lapis.count == 0 {
                        es.lapis = ItemStack::EMPTY;
                    }
                    let _ = p.tx.try_send(encode_set_experience(
                        p.vitals.xp_progress,
                        p.vitals.xp_level,
                        p.vitals.xp_total,
                        comp,
                    ));
                }
                if es.item.item_id == items::BOOK {
                    let mut book = ItemStack::new(items::ENCHANTED_BOOK, 1);
                    for &(eid, lvl) in &es.offers[slot] {
                        book.set_stored_enchant(eid, lvl);
                    }
                    es.item = book;
                } else {
                    for &(eid, lvl) in &es.offers[slot] {
                        es.item.set_enchant(eid, lvl);
                    }
                }
                p.enchant_seed = p.enchant_seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let eseed = p.enchant_seed;
                es.recompute(eseed);
                let mut slots = vec![ItemStack::EMPTY; 38];
                slots[0] = es.item;
                slots[1] = es.lapis;
                slots[2..38].copy_from_slice(&p.inventory.slots[9..45]);
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_content(window_id, sid, &slots, p.inventory.cursor, comp));
                for prop in 0..3 {
                    let _ = p.tx.try_send(encode_container_set_data(window_id, prop as i16, es.level_reqs[prop], comp));
                    let _ = p.tx.try_send(encode_container_set_data(window_id, (4 + prop) as i16, es.clue_ids[prop], comp));
                    let _ = p.tx.try_send(encode_container_set_data(window_id, (7 + prop) as i16, es.clue_lvls[prop], comp));
                }
                let _ = p.tx.try_send(encode_container_set_data(window_id, 3, (eseed & 0xFFFF) as i16, comp));
                guard.survival_dirty = true;
            }
            OpenWindowKind::Stonecutter { input, selected } => {
                *selected = button_id.max(0) as usize;
                let out = if !input.is_empty() && input.item_id > 0 {
                    let recs = atomic_data::stonecutting_for_item(input.item_id as u16);
                    recs.get(*selected)
                        .and_then(|&ri| atomic_data::STONECUTTING_RECIPES.get(ri as usize))
                        .map(|r| ItemStack::new(r.output_id as i32, r.output_count))
                        .unwrap_or(ItemStack::EMPTY)
                } else {
                    ItemStack::EMPTY
                };
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_slot(window_id, sid, 1, out, comp));
            }
            OpenWindowKind::Loom { banner, dye, output, selected, .. } => {
                *selected = button_id;
                if !banner.is_empty() && !dye.is_empty() {
                    let mut out = *banner;
                    out.count = 1;
                    *output = out;
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_slot(window_id, sid, 3, out, comp));
                }
            }
            OpenWindowKind::Lectern { page, .. } => {
                match button_id {
                    1 => *page = (*page - 1).max(0),
                    2 => *page = (*page + 1).min(99),
                    _ => {}
                }
                let _ = p.tx.try_send(encode_container_set_data(window_id, 0, *page, comp));
            }
            _ => {}
        }
    }

    /// Handle `SET_BEACON (0x33)` — validate mineral payment, consume 1 ingot/gem, and configure Beacon aura!
    pub fn handle_set_beacon(&self, entity_id: i32, primary: Option<i32>, secondary: Option<i32>) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, pos, pay_ok, wid)) = guard.players.get_mut(&entity_id).and_then(|p| {
            let win = p.open_window.as_mut()?;
            if let OpenWindowKind::Beacon { pos, payment } = &mut win.kind {
                let valid = !payment.is_empty()
                    && matches!(
                        items::item_name(payment.item_id),
                        "iron_ingot" | "gold_ingot" | "diamond" | "emerald" | "netherite_ingot"
                    );
                if valid {
                    payment.count -= 1;
                    if payment.count == 0 {
                        *payment = ItemStack::EMPTY;
                    }
                }
                Some((p.dimension, *pos, valid, win.window_id))
            } else {
                None
            }
        }) else {
            return;
        };
        if !pay_ok {
            return;
        }
        let level = guard
            .world_for(dim)
            .map(|w| BeaconState::scan_pyramid(w, pos))
            .unwrap_or(0);
        if level == 0 {
            return;
        }
        let prim_id = primary.unwrap_or(-1);
        let sec_id = if level >= 4 { secondary.unwrap_or(-1) } else { -1 };
        guard.block_entities.insert(
            (dim, pos),
            BlockEntityState::Beacon(BeaconState {
                level,
                primary_effect: prim_id,
                secondary_effect: sec_id,
            }),
        );
        if let Some(p) = guard.players.get_mut(&entity_id) {
            let _ = p.tx.try_send(encode_container_set_data(wid, 0, level as i16, comp));
            let _ = p.tx.try_send(encode_container_set_data(wid, 1, prim_id as i16, comp));
            let _ = p.tx.try_send(encode_container_set_data(wid, 2, sec_id as i16, comp));
        }
        guard.survival_dirty = true;
    }

    /// Handle `EDIT_BOOK (0x17)` — store written pages (and sign to `written_book`) via sparse `ItemExtra::book_pages`!
    pub fn handle_edit_book(&self, entity_id: i32, slot: i32, pages: Vec<String>, title: Option<String>) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            let inv_idx = if slot == 40 {
                45usize
            } else if (0..9).contains(&slot) {
                36 + slot as usize
            } else {
                return;
            };
            let mut it = p.inventory.slots[inv_idx];
            if it.is_empty() || items::item_name(it.item_id) != "writable_book" {
                return;
            }
            if let Some(book_title) = title {
                if let Some(wb_id) = atomic_data::item_id_by_name("written_book") {
                    it.item_id = wb_id as i32;
                }
                it.set_custom_name(Some(book_title));
            }
            it.modify_extra(|ex| {
                ex.book_pages = pages.into_iter().take(100).collect();
            });
            p.inventory.slots[inv_idx] = it;
            let sid = p.inventory.next_state_id();
            let _ = p.tx.try_send(encode_container_set_slot(0, sid, inv_idx as i16, it, comp));
            guard.survival_dirty = true;
        }
    }

    pub fn handle_rename_item(&self, entity_id: i32, name: &str) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if let Some(OpenWindow {
                window_id,
                kind: OpenWindowKind::Anvil { left, right, output, rename_text, repair_cost },
            }) = p.open_window.as_mut()
            {
                *rename_text = name.to_string();
                let (out, cost) = compute_anvil_result_with_rename(*left, *right, rename_text);
                *output = out;
                *repair_cost = cost;
                let wid = *window_id;
                let sid = p.inventory.next_state_id();
                let _ = p.tx.try_send(encode_container_set_slot(wid, sid, 2, out, comp));
                let _ = p.tx.try_send(encode_container_set_data(wid, 0, cost as i16, comp));
            }
        }
    }

    pub fn handle_select_trade(&self, entity_id: i32, slot: i32) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            if let Some(OpenWindow {
                window_id,
                kind: OpenWindowKind::Merchant(ms),
            }) = p.open_window.as_mut()
            {
                let idx = slot.max(0) as usize;
                if idx < ms.offers.len() {
                    ms.selected = idx;
                    let off = &ms.offers[idx];
                    let a_ok = ms.input_a.item_id == off.cost_a_id && (ms.input_a.count as i32) >= off.cost_a_count;
                    let b_ok = match off.cost_b {
                        Some((bid, bcnt)) => ms.input_b.item_id == bid && (ms.input_b.count as i32) >= bcnt,
                        None => true,
                    };
                    ms.output = if a_ok && b_ok && off.uses < off.max_uses {
                        off.result
                    } else {
                        ItemStack::EMPTY
                    };
                    let wid = *window_id;
                    let out = ms.output;
                    let sid = p.inventory.next_state_id();
                    let _ = p.tx.try_send(encode_container_set_slot(wid, sid, 2, out, comp));
                }
            }
        }
    }

    /// `ExperienceOrb.awardWithDirection(level, pos, ZERO, amount)`: split into vanilla orb
    /// denominations, merging into a nearby same-value orb when the id lottery allows.
    pub(crate) fn award_xp_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: (f64, f64, f64), mut amount: i32) {
        let comp = self.compression;
        let mut salt = 0u64;
        while amount > 0 {
            let value = crate::vanilla::entity_tick::xp_orb_value(amount);
            amount -= value;
            salt += 1;
            let seed = (guard.meta.world_age as u64).wrapping_mul(0x9E37) ^ salt ^ ((pos.0.to_bits() ^ pos.2.to_bits()) << 3);
            let lottery = (rnd_unit(seed) * 40.0) as i32;
            let query = atomic_world::physics::Aabb { min: [pos.0 - 0.5, pos.1 - 0.5, pos.2 - 0.5], max: [pos.0 + 0.5, pos.1 + 0.5, pos.2 + 0.5] };
            if let Some(o) = guard.xp_orbs.iter_mut().find(|o| {
                o.dimension == dim
                    && o.value == value
                    && (o.entity_id - lottery) % 40 == 0
                    && atomic_world::physics::Aabb::of_entity(o.x, o.y, o.z, 0.5, 0.5).intersects(&query)
            }) {
                o.count += 1;
                o.age = 0;
                continue;
            }
            let eid = self.alloc_entity_id();
            let uuid = Uuid::new_v4();
            let r = |k: u64| rnd_unit(seed ^ (k << 40) ^ eid as u64);
            let v = ((r(1) * 0.2 - 0.1) * 2.0, r(2) * 0.2 * 2.0, (r(3) * 0.2 - 0.1) * 2.0);
            let etype = atomic_data::entity_id_by_name("experience_orb").unwrap_or(0) as i32;
            guard.broadcast_dim(dim, encode_spawn_entity_with_data(eid, uuid, etype, pos, 0.0, 0.0, 0, v, comp));
            guard.broadcast_dim(dim, encode_xp_orb_metadata(eid, value, comp));
            guard.xp_orbs.push(crate::mob_ai::ExperienceOrbEntity {
                entity_id: eid,
                uuid,
                dimension: dim,
                x: pos.0,
                y: pos.1,
                z: pos.2,
                vx: v.0,
                vy: v.1,
                vz: v.2,
                value,
                count: 1,
                age: 0,
                health: 5,
                tick_count: 0,
                on_ground: false,
                following: None,
            });
        }
    }

    /// Vanilla `HopperBlockEntity.tryMoveItems` (cooldown already elapsed): eject one item
    /// into the container it faces, then suck one item from the container above or from item
    /// entities in its collection area; a successful move sets an 8-tick cooldown.
    fn hopper_try_move_items_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let state = guard.world_for(dim).map(|w| w.get_block(pos)).unwrap_or(blocks::AIR);
        let prop = |k: &str| atomic_data::block_state::get_property(state, k);
        if prop("enabled") == Some("false") {
            return;
        }
        let facing = prop("facing").unwrap_or("down");
        let (fx, fy, fz) = match facing {
            "north" => (0, 0, -1),
            "south" => (0, 0, 1),
            "west" => (-1, 0, 0),
            "east" => (1, 0, 0),
            _ => (0, -1, 0),
        };
        let Some(BlockEntityState::Hopper(h)) = guard.block_entities.get(&(dim, pos)).cloned() else { return };
        let mut hopper = h;
        let mut changed: Vec<BlockPos> = Vec::new();
        let mut moved = false;

        // ejectItems: one item from the first non-empty slot that the target accepts
        if hopper.slots.iter().any(|s| !s.is_empty()) {
            let target = BlockPos::new(pos.x + fx, pos.y + fy, pos.z + fz);
            // the face of the target that touches the hopper (`facing.getOpposite()`)
            let face = match facing {
                "north" => "south",
                "south" => "north",
                "west" => "east",
                "east" => "west",
                _ => "up",
            };
            if let Some(mut dst) = guard.block_entities.get(&(dim, target)).cloned() {
                if container_slots_mut(&mut dst).is_some() && !container_full(&dst, face) {
                    for i in 0..5 {
                        if hopper.slots[i].is_empty() {
                            continue;
                        }
                        let mut one = hopper.slots[i];
                        one.count = 1;
                        if container_add_one(&mut dst, one, face) {
                            hopper.slots[i].count -= 1;
                            if hopper.slots[i].count == 0 {
                                hopper.slots[i] = ItemStack::EMPTY;
                            }
                            // An empty receiving hopper waits 8 ticks (7 if it already ticked).
                            if let BlockEntityState::Hopper(dh) = &mut dst {
                                if dh.slots.iter().filter(|s| !s.is_empty()).count() == 1 && dh.slots.iter().any(|s| s.count == 1 && s.can_stack_with(&one)) {
                                    dh.cooldown = 8;
                                }
                            }
                            guard.block_entities.insert((dim, target), dst);
                            changed.push(target);
                            moved = true;
                            break;
                        }
                    }
                }
            }
        }

        // suckInItems (only while the hopper has room)
        let full = hopper.slots.iter().all(|s| !s.is_empty() && s.count >= s.max_stack_size());
        if !full {
            let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
            let mut sucked = false;
            if let Some(mut src) = guard.block_entities.get(&(dim, above)).cloned() {
                if let Some(order) = extract_slots_down(&src) {
                    for slot in order {
                        let Some(slots) = container_slots_mut(&mut src) else { break };
                        let item = slots[slot];
                        if item.is_empty() || !can_take_down(&src, slot, item) {
                            continue;
                        }
                        let mut one = item;
                        one.count = 1;
                        if hopper_add_one(&mut hopper.slots, one) {
                            let slots = container_slots_mut(&mut src).expect("container");
                            slots[slot].count -= 1;
                            if slots[slot].count == 0 {
                                slots[slot] = ItemStack::EMPTY;
                            }
                            guard.block_entities.insert((dim, above), src);
                            changed.push(above);
                            sucked = true;
                            break;
                        }
                    }
                }
            } else {
                let above_state = guard.world_for(dim).map(|w| w.get_block(above)).unwrap_or(blocks::AIR);
                let blocks_suck = atomic_data::collision_boxes(above_state).iter().any(|b| b[0] <= 0.0 && b[1] <= 0.0 && b[2] <= 0.0 && b[3] >= 1.0 && b[4] >= 1.0 && b[5] >= 1.0);
                if !blocks_suck {
                    // getItemsAtAndAbove: item entities intersecting the suck shape (y 11/16..2)
                    let area = atomic_world::physics::Aabb {
                        min: [pos.x as f64, pos.y as f64 + 0.6875, pos.z as f64],
                        max: [pos.x as f64 + 1.0, pos.y as f64 + 2.0, pos.z as f64 + 1.0],
                    };
                    let idx = guard.dropped_items.iter().position(|d| {
                        d.dimension == dim && atomic_world::physics::Aabb::of_entity(d.x, d.y, d.z, 0.25, 0.25).intersects(&area)
                    });
                    if let Some(di) = idx {
                        let it = guard.dropped_items[di].item;
                        let mut remaining = it;
                        for s in hopper.slots.iter_mut() {
                            if remaining.is_empty() {
                                break;
                            }
                            if s.is_empty() {
                                *s = remaining;
                                remaining = ItemStack::EMPTY;
                            } else if s.can_stack_with(&remaining) && s.count < s.max_stack_size() {
                                let take = (s.max_stack_size() - s.count).min(remaining.count);
                                s.count += take;
                                remaining.count -= take;
                                if remaining.count == 0 {
                                    remaining = ItemStack::EMPTY;
                                }
                            }
                        }
                        if remaining.count != it.count || remaining.is_empty() {
                            sucked = true;
                            if remaining.is_empty() {
                                let rem = guard.dropped_items.remove(di);
                                guard.broadcast_dim(dim, encode_remove_entities(&[rem.entity_id], self.compression));
                            } else {
                                guard.dropped_items[di].item = remaining;
                                let (eid, stack) = (guard.dropped_items[di].entity_id, remaining);
                                guard.broadcast_dim(dim, encode_item_entity_metadata(eid, stack, self.compression));
                            }
                        }
                    }
                }
            }
            moved |= sucked;
        }

        if moved {
            hopper.cooldown = 8;
            changed.push(pos);
        }
        guard.block_entities.insert((dim, pos), BlockEntityState::Hopper(hopper));
        if moved {
            guard.survival_dirty = true;
        }
        for c in changed {
            self.block_entity_changed_locked(guard, dim, c, interner);
        }
    }

    /// `BlockEntity.setChanged`: refresh the container's comparator output signal and notify
    /// comparators reading it (`updateNeighbourForOutputSignal`).
    pub(crate) fn block_entity_changed_locked(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let sig = g.block_entities.get(&(dim, pos)).map(|be| be.comparator_signal()).unwrap_or(0);
        let tick = g.meta.world_age.max(0) as u64;
        let ev = g.world_for_mut(dim).update_container_signal(pos, sig, tick, interner);
        self.broadcast_world_events_locked(g, dim, ev);
    }

    /// Add a `FallingBlockEntity` (data field = block state id).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_falling_block_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        pos: (f64, f64, f64),
        vel: (f64, f64, f64),
        state: u16,
        drop_item: bool,
        fixed: Option<(i32, Uuid)>,
    ) -> i32 {
        let (eid, uuid) = fixed.unwrap_or_else(|| (self.alloc_entity_id(), Uuid::new_v4()));
        let etype = atomic_data::entity_id_by_name("falling_block").unwrap_or(0) as i32;
        let pkt = encode_spawn_entity_with_data(eid, uuid, etype, pos, 0.0, 0.0, state as i32, vel, self.compression);
        guard.broadcast_dim(dim, pkt);
        guard.falling_blocks.push(crate::mob_ai::FallingBlockEntity {
            entity_id: eid,
            uuid,
            dimension: dim,
            x: pos.0,
            y: pos.1,
            z: pos.2,
            vx: vel.0,
            vy: vel.1,
            vz: vel.2,
            state,
            time: 0,
            on_ground: false,
            drop_item,
        });
        eid
    }

    fn tick_falling_blocks_locked(&self, guard: &mut TenantInner, now_tick: u64, interner: &SectionInterner) {
        use crate::vanilla::entity_tick::{tick_falling_block, FallOutcome};
        let comp = self.compression;
        let mut outcomes = Vec::new();
        {
            let TenantInner { falling_blocks, world, nether_world, end_world, .. } = &mut *guard;
            let mut i = 0;
            while i < falling_blocks.len() {
                let w = match falling_blocks[i].dimension {
                    Dimension::Overworld => Some(&*world),
                    Dimension::TheNether => nether_world.as_deref(),
                    Dimension::TheEnd => end_world.as_deref(),
                };
                let Some(w) = w else {
                    i += 1;
                    continue;
                };
                let fb = &mut falling_blocks[i];
                let before = (fb.x, fb.y, fb.z);
                let out = tick_falling_block(w, fb);
                let moved = (fb.x, fb.y, fb.z) != before;
                let info = (fb.dimension, fb.entity_id, fb.x, fb.y, fb.z, fb.on_ground, fb.state, fb.drop_item);
                match out {
                    FallOutcome::Falling => {
                        if moved {
                            outcomes.push((info, FallOutcome::Falling));
                        }
                        i += 1;
                    }
                    other => {
                        falling_blocks.swap_remove(i);
                        outcomes.push((info, other));
                    }
                }
            }
        }
        let drops = guard.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_ENTITY_DROPS);
        for ((dim, eid, x, y, z, og, state, drop_item), out) in outcomes {
            match out {
                FallOutcome::Falling => guard.broadcast_dim(dim, encode_teleport_entity(eid, x, y, z, 0.0, 0.0, og, comp)),
                FallOutcome::Land(pos) => {
                    guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp));
                    if let Some(ev) = guard.world_for_mut(dim).set_block_with_events(pos, state, now_tick, interner).map(|(_, ev)| ev) {
                        self.broadcast_world_events_locked(guard, dim, ev);
                    }
                    guard.broadcast_dim(dim, encode_block_update(pos, state as i32, comp));
                }
                FallOutcome::Drop => {
                    guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp));
                    if drop_item && drops {
                        let item = atomic_data::block_def_for_state(state).name;
                        if let Some(id) = atomic_data::item_id_by_name(item) {
                            self.spawn_dropped_item_locked(guard, dim, ItemStack::new(id as i32, 1), x, y, z);
                        }
                    }
                }
                FallOutcome::Discard => guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp)),
            }
        }
    }

    fn tick_xp_orbs_locked(&self, guard: &mut TenantInner, runs_normally: bool) {
        use crate::vanilla::entity_tick::{tick_xp_orb, OrbPlayer};
        let comp = self.compression;
        let players: Vec<OrbPlayer> = guard
            .players
            .values()
            .map(|p| OrbPlayer {
                eid: p.entity_id,
                dim: p.dimension,
                pos: [p.x, p.y, p.z],
                eye: if p.pose == 5 { 1.27 } else { 1.62 },
                active: !p.vitals.is_dead && p.gamemode != 3,
            })
            .collect();
        let mut moved = Vec::new();
        if runs_normally {
            let TenantInner { xp_orbs, world, nether_world, end_world, .. } = &mut *guard;
            let mut i = 0;
            while i < xp_orbs.len() {
                let w = match xp_orbs[i].dimension {
                    Dimension::Overworld => Some(&*world),
                    Dimension::TheNether => nether_world.as_deref(),
                    Dimension::TheEnd => end_world.as_deref(),
                };
                let Some(w) = w else {
                    i += 1;
                    continue;
                };
                let o = &mut xp_orbs[i];
                let before = (o.x, o.y, o.z);
                if tick_xp_orb(w, o, &players) {
                    moved.push((o.dimension, o.entity_id, None));
                    xp_orbs.swap_remove(i);
                    continue;
                }
                if (o.x, o.y, o.z) != before {
                    moved.push((o.dimension, o.entity_id, Some((o.x, o.y, o.z, o.on_ground))));
                }
                i += 1;
            }
        }
        for (dim, eid, pos) in moved {
            match pos {
                Some((x, y, z, og)) => guard.broadcast_dim(dim, encode_teleport_entity(eid, x, y, z, 0.0, 0.0, og, comp)),
                None => guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp)),
            }
        }
        // Player.aiStep -> touch(entity) -> ExperienceOrb.playerTouch
        for pl in &players {
            if !pl.active {
                continue;
            }
            let reach = atomic_world::physics::Aabb::of_entity(pl.pos[0], pl.pos[1], pl.pos[2], 0.6, 1.8);
            let reach = atomic_world::physics::Aabb {
                min: [reach.min[0] - 1.0, reach.min[1] - 0.5, reach.min[2] - 1.0],
                max: [reach.max[0] + 1.0, reach.max[1] + 0.5, reach.max[2] + 1.0],
            };
            let mut i = 0;
            while i < guard.xp_orbs.len() {
                let o = &guard.xp_orbs[i];
                let obb = atomic_world::physics::Aabb::of_entity(o.x, o.y, o.z, 0.5, 0.5);
                if o.dimension != pl.dim || !reach.intersects(&obb) {
                    i += 1;
                    continue;
                }
                let (oeid, odim, value) = (o.entity_id, o.dimension, o.value);
                let Some(p) = guard.players.get_mut(&pl.eid) else { break };
                if p.vitals.take_xp_delay != 0 {
                    break;
                }
                p.vitals.take_xp_delay = 2;
                if value > 0 {
                    p.vitals.give_experience_points(value);
                }
                guard.survival_dirty = true;
                guard.broadcast_dim(odim, encode_take_item_entity(oeid, pl.eid, 1, comp));
                let o = &mut guard.xp_orbs[i];
                o.count -= 1;
                if o.count <= 0 {
                    guard.xp_orbs.swap_remove(i);
                    guard.broadcast_dim(odim, encode_remove_entities(&[oeid], comp));
                } else {
                    i += 1;
                }
            }
        }
    }

    /// `Entity.baseTick` fire handling for mobs: water extinguishes, fire-immune mobs shed 4
    /// ticks per tick, others take 1.0 `on_fire` damage every 20 ticks of fire.
    fn mob_fire_tick_locked(&self, guard: &mut TenantInner, tick: u64, interner: &SectionInterner) {
        let burning: Vec<i32> = guard.mobs.iter().filter(|m| m.fire_ticks > 0).map(|m| m.entity_id).collect();
        for eid in burning {
            let Some(i) = guard.mobs.iter().position(|m| m.entity_id == eid) else { continue };
            let (x, y, z, dim, immune) = {
                let m = &guard.mobs[i];
                (m.x, m.y, m.z, m.dimension, m.def().flags & entity_flags::FIRE_IMMUNE != 0)
            };
            let feet = guard
                .world_for(dim)
                .map(|w| w.get_block(BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32)))
                .unwrap_or(blocks::AIR);
            if blocks::is_water_or_waterlogged(feet) {
                guard.mobs[i].fire_ticks = 0;
                continue;
            }
            if immune {
                let m = &mut guard.mobs[i];
                m.fire_ticks = m.fire_ticks.saturating_sub(4);
                continue;
            }
            let ft = guard.mobs[i].fire_ticks;
            if ft % 20 == 0 && !blocks::is_lava(feet) {
                let r = self.hurt_mob_at(guard, i, 1.0, damage_type_id::ON_FIRE, None);
                if r.died {
                    self.kill_mob_locked(guard, i, None, 0, tick ^ eid as u64, interner);
                    continue;
                }
            }
            guard.mobs[i].fire_ticks = ft - 1;
        }
    }

    /// Per-tick mob checks that vanilla runs for every mob regardless of `NoAI`:
    /// `Mob.checkDespawn` (non-persistent mobs > 128 blocks from every player) and the
    /// daylight ignition of sun-sensitive undead (`Mob.isSunBurnTick` -> `igniteForSeconds(8)`).
    fn despawn_and_sunburn_locked(&self, guard: &mut TenantInner, tick: u64) {
        if guard.mobs.is_empty() {
            return;
        }
        let comp = self.compression;
        let players: Vec<(Dimension, f64, f64, f64)> = guard
            .players
            .values()
            .filter(|p| p.gamemode != 3)
            .map(|p| (p.dimension, p.x, p.y, p.z))
            .collect();
        let mut despawned: Vec<(Dimension, i32)> = Vec::new();
        guard.mobs.retain(|m| {
            let persistent = m.ext.as_ref().is_some_and(|x| x.persistence_required);
            if persistent {
                return true;
            }
            let nearest = players
                .iter()
                .filter(|p| p.0 == m.dimension)
                .map(|p| (p.1 - m.x).powi(2) + (p.2 - m.y).powi(2) + (p.3 - m.z).powi(2))
                .fold(f64::INFINITY, f64::min);
            if nearest.is_finite() && nearest > 128.0 * 128.0 && remove_when_far_away(m) {
                despawned.push((m.dimension, m.entity_id));
                return false;
            }
            true
        });
        for (dim, eid) in despawned {
            guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp));
        }

        // Level.isBrightOutside: skyDarken < 4 (Level.updateSkyBrightness)
        let (sky_darken, _) = sky_darken_and_angle(guard);
        let rain = if guard.raining { 1.0 } else { 0.0 };
        if sky_darken >= 4 {
            return;
        }
        let TenantInner { mobs, world, .. } = &mut *guard;
        for m in mobs.iter_mut() {
            if m.dimension != Dimension::Overworld
                || m.def().flags & entity_flags::BURNS_IN_DAYLIGHT == 0
                || m.health <= 0.0
            {
                continue;
            }
            // getLightLevelDependentMagicValue at the eye with an open sky column
            let raw = (15 - sky_darken).max(0) as f32 / 15.0;
            let f = raw / (4.0 - 3.0 * raw);
            let roll = rnd_unit(tick ^ ((m.entity_id as u64) << 21) ^ 0x50_4E) as f32;
            if !(f > 0.5 && roll * 30.0 < (f - 0.4) * 2.0) {
                continue;
            }
            let eye_y = m.y + m.def().eye_height as f64 * if m.is_baby { 0.5 } else { 1.0 };
            let eye = BlockPos::new(m.x.floor() as i32, eye_y.floor() as i32, m.z.floor() as i32);
            let here = world.get_block(eye);
            if blocks::is_water_or_waterlogged(here) {
                continue;
            }
            // LevelReader.canSeeSky: sky light 15 at the eye (fully transparent column above)
            let top = Dimension::Overworld.max_y();
            let open = ((eye.y + 1)..=top).all(|y| atomic_world::lighting::light_opacity(world.get_block(BlockPos::new(eye.x, y, eye.z))) == 0);
            if !open || guard_raining_at(rain) {
                continue;
            }
            // A helmet takes the damage instead (not tracked on AtomicMC mobs yet).
            m.fire_ticks = m.fire_ticks.max(160);
        }
    }

    /// `ServerboundChunkBatchReceivedPacket`
    pub fn handle_chunk_batch_received(&self, entity_id: i32, desired: f32) {
        if let Some(p) = self.inner.lock().players.get_mut(&entity_id) {
            p.chunk_sender.on_batch_received(desired);
        }
    }

    pub fn handle_move_vehicle(&self, entity_id: i32, x: f64, y: f64, z: f64, yaw: f32, pitch: f32) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((vid, dim)) = guard
            .players
            .get(&entity_id)
            .and_then(|p| p.riding_vehicle.map(|v| (v, p.dimension)))
        else {
            return;
        };
        if let Some(v) = guard.vehicles.iter_mut().find(|v| v.entity_id == vid && v.dimension == dim) {
            v.x = x;
            v.y = y;
            v.z = z;
            v.yaw = yaw;
            v.pitch = pitch;
        } else if let Some(m) = guard.mobs.iter_mut().find(|m| m.entity_id == vid && m.dimension == dim) {
            m.x = x;
            m.y = y;
            m.z = z;
            m.yaw = yaw;
        }
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.x = x;
            p.y = y + 0.35;
            p.z = z;
            p.yaw = yaw;
            p.pitch = pitch;
            p.vitals.fall_distance = 0.0;
        }
        let tp = encode_teleport_entity(vid, x, y, z, yaw, pitch, true, comp);
        for other in guard.players.values() {
            if other.entity_id != entity_id && other.dimension == dim {
                let _ = other.tx.try_send(tp.clone());
            }
        }
    }

    pub fn handle_player_command(&self, entity_id: i32, action: i32, jump_boost: i32) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let mut horse_jump: Option<(i32, Dimension, f64)> = None;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            match action {
                1 => p.vitals.is_sprinting = true,
                2 => p.vitals.is_sprinting = false,
                5 => {
                    // START_RIDING_JUMP (Horse jump-charge bar 0..=100 -> upward jump impulse!)
                    if let Some(mid) = p.riding_vehicle {
                        let power = (jump_boost.clamp(0, 100) as f64) / 100.0;
                        horse_jump = Some((mid, p.dimension, 0.4 + 0.6 * power));
                    }
                }
                8 => {
                    // START_FALL_FLYING (Elytra glide when wearing elytra in chest slot 6!)
                    if !p.on_ground && (atomic_data::item_def(p.inventory.slots[6].item_id.max(0) as u16).flags & item_flags::GLIDER) != 0 {
                        p.is_gliding = true;
                        p.vitals.fall_distance = 0.0;
                    }
                }
                _ => {}
            }
        }
        if let Some((mid, dim, vy)) = horse_jump {
            let mot = if let Some(m) = guard.mobs.iter_mut().find(|m| m.entity_id == mid && m.dimension == dim) {
                m.vy = vy;
                Some((m.vx, m.vz))
            } else {
                None
            };
            if let Some((mvx, mvz)) = mot {
                guard.broadcast_dim(dim, encode_set_entity_motion(mid, mvx, vy, mvz, comp));
            }
        }
        self.sync_player_pose_locked(&mut guard, entity_id);
    }

    /// Compute and broadcast exact MC 1.21.8 player EntityPose & shared metadata flags
    /// (`STANDING=0`, `FALL_FLYING=1`, `SWIMMING=3` including 1-block crawl under solid ceiling, `CROUCHING=5`).
    fn sync_player_pose_locked(&self, guard: &mut TenantInner, entity_id: i32) {
        let comp = self.compression;
        let Some((dim, px, py, pz, gliding, sneaking, sprinting, prev_pose)) = guard
            .players
            .get(&entity_id)
            .map(|p| (p.dimension, p.x, p.y, p.z, p.is_gliding, p.vitals.is_sneaking, p.vitals.is_sprinting, p.pose))
        else {
            return;
        };
        let foot = BlockPos::new(px.floor() as i32, py.floor() as i32, pz.floor() as i32);
        let head = BlockPos::new(foot.x, foot.y + 1, foot.z);
        let (in_water, head_blocked) = guard
            .world_for(dim)
            .map(|w| {
                let fb = w.get_block(foot);
                let hb = w.get_block(head);
                (
                    blocks::is_water(fb) || blocks::is_bubble_column(fb),
                    !blocks::is_solid_collision(fb) && blocks::is_solid_collision(hb),
                )
            })
            .unwrap_or((false, false));

        let desired_pose: u8 = if gliding {
            1 // FALL_FLYING
        } else if (in_water && sprinting) || head_blocked {
            3 // SWIMMING / 1-block crawling!
        } else if sneaking {
            5 // CROUCHING
        } else {
            0 // STANDING
        };

        if desired_pose != prev_pose {
            if let Some(p) = guard.players.get_mut(&entity_id) {
                p.pose = desired_pose;
            }
            let mut flags: u8 = 0;
            if sneaking {
                flags |= 0x02;
            }
            if sprinting {
                flags |= 0x08;
            }
            if desired_pose == 3 {
                flags |= 0x10;
            }
            if desired_pose == 1 {
                flags |= 0x80;
            }
            guard.broadcast_dim(dim, encode_entity_pose_flags(entity_id, flags, desired_pose as i32, comp));
        }
    }

    pub fn handle_player_input(&self, entity_id: i32, flags: u8) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let mut dismount: Option<(i32, Dimension)> = None;
        if let Some(p) = guard.players.get_mut(&entity_id) {
            let sneak = (flags & 0x20) != 0;
            p.vitals.is_sneaking = sneak;
            if (flags & 0x40) != 0 {
                p.vitals.is_sprinting = true;
            }
            if sneak {
                if let Some(vid) = p.riding_vehicle.take() {
                    dismount = Some((vid, p.dimension));
                }
            }
        }
        if let Some((vid, dim)) = dismount {
            if let Some(v) = guard.vehicles.iter_mut().find(|v| v.entity_id == vid) {
                v.passenger_eid = None;
            } else if let Some(m) = guard.mobs.iter_mut().find(|m| m.entity_id == vid) {
                if let MobExtra::Saddled { owner_eid, .. } = m.extra {
                    m.extra = MobExtra::Saddled { owner_eid, rider_eid: None };
                }
            }
            guard.broadcast_dim(dim, encode_set_passengers(vid, &[], comp));
        }
        self.sync_player_pose_locked(&mut guard, entity_id);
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

        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, px, py, pz, tx)) = guard
            .players
            .get(&entity_id)
            .map(|p| (p.dimension, p.x, p.y, p.z, p.tx.clone()))
        else {
            return;
        };

        if self.vanilla_command(&mut guard, entity_id, cmd_line, interner) {
            guard.exec_source = None;
            let pending = std::mem::take(&mut guard.pending_dim_teleports);
            drop(guard);
            for (eid, dim, pos, rot) in pending {
                self.switch_dimension_to(eid, dim, Some((pos, rot)), interner, wire_cache);
            }
            return;
        }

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
                if let Some(etype_id) = atomic_data::entity_id_by_name(clean) {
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
                    if clean.ends_with("_boat")
                        || clean.ends_with("_raft")
                        || matches!(clean, "minecart" | "chest_minecart" | "hopper_minecart")
                    {
                        let vkind = match clean {
                            "minecart" => VehicleKind::Minecart,
                            "chest_minecart" => VehicleKind::ChestMinecart,
                            "hopper_minecart" => VehicleKind::HopperMinecart,
                            _ => VehicleKind::Boat,
                        };
                        let container = match vkind {
                            VehicleKind::ChestMinecart | VehicleKind::HopperMinecart => {
                                Some(Box::new([ItemStack::EMPTY; 27]))
                            }
                            _ => None,
                        };
                        let veh = VehicleEntity {
                            entity_id: eid,
                            uuid,
                            entity_type_id: etype_id,
                            kind: vkind,
                            dimension: dim,
                            x: mx,
                            y: my,
                            z: mz,
                            yaw: 0.0,
                            pitch: 0.0,
                            vx: 0.0,
                            vy: 0.0,
                            vz: 0.0,
                            passenger_eid: None,
                            container,
                        };
                        guard.broadcast_dim(
                            dim,
                            encode_spawn_entity(eid, uuid, etype_id as i32, mx, my, mz, 0.0, 0.0, comp),
                        );
                        guard.vehicles.push(veh);
                    } else {
                        let mob = WorldMob::new(eid, uuid, etype_id, dim, mx, my, mz);
                        guard.broadcast_dim(
                            dim,
                            encode_spawn_entity(eid, uuid, mob.entity_type(), mx, my, mz, 0.0, 0.0, comp),
                        );
                        if clean == "ender_dragon" {
                            guard.broadcast_dim(
                                dim,
                                encode_boss_event_add(uuid, "Ender Dragon", 1.0, 0, 0, 0x04, comp),
                            );
                        } else if clean == "wither" {
                            guard.broadcast_dim(
                                dim,
                                encode_boss_event_add(uuid, "Wither", 1.0, 5, 0, 0x05, comp),
                            );
                        }
                        guard.mobs.push(mob);
                    }
                    let _ = tx.try_send(encode_system_chat(
                        &format!("Summoned minecraft:{clean} (entity #{eid})"),
                        false,
                        comp,
                    ));
                }
            }
            "enchant" if parts.len() >= 2 => {
                // /enchant [@s] <enchantment> [level]
                let off = if parts.len() >= 3 && (parts[1].starts_with('@') || atomic_data::enchantment_by_name(parts[1]).is_none()) {
                    2
                } else {
                    1
                };
                if parts.len() > off {
                    let ename = parts[off].to_ascii_lowercase();
                    let lvl = parts.get(off + 1).and_then(|s| s.parse::<u8>().ok()).unwrap_or(1).max(1);
                    if let Some(edef) = atomic_data::enchantment_by_name(&ename) {
                        let clamped = lvl.min(edef.max_level.max(1));
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            let slot_idx = 36 + (p.held_slot as usize % 9);
                            if !p.inventory.slots[slot_idx].is_empty() {
                                p.inventory.slots[slot_idx].set_enchant(edef.id, clamped);
                                let sid = p.inventory.next_state_id();
                                let _ = tx.try_send(encode_container_set_slot(
                                    0,
                                    sid,
                                    slot_idx as i16,
                                    p.inventory.slots[slot_idx],
                                    comp,
                                ));
                                let _ = tx.try_send(encode_system_chat(
                                    &format!("Applied enchantment {} {} to held item", edef.name, clamped),
                                    false,
                                    comp,
                                ));
                                guard.survival_dirty = true;
                            }
                        }
                    }
                }
            }
            "effect" if parts.len() >= 2 => {
                // /effect give [@s] <effect> [seconds] [amplifier]  OR  /effect clear [@s] [effect]
                match parts[1] {
                    "clear" => {
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            p.vitals.effects.clear();
                            for ev in p.vitals.effects.take_sync_events() {
                                if let EffectSyncEvent::Remove { effect_id } = ev {
                                    let _ = tx.try_send(encode_remove_mob_effect(entity_id, effect_id, comp));
                                }
                            }
                        }
                        let _ = tx.try_send(encode_system_chat("Cleared effects", false, comp));
                    }
                    "give" if parts.len() >= 3 => {
                        let off = if parts.len() >= 4 && (parts[2].starts_with('@') || atomic_data::status_effect_by_name(parts[2]).is_none()) {
                            3
                        } else {
                            2
                        };
                        if parts.len() > off {
                            let ef_name = parts[off].to_ascii_lowercase();
                            let secs = parts.get(off + 1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(30).clamp(1, 10000);
                            let amp = parts.get(off + 2).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
                            if let Some(sdef) = atomic_data::status_effect_by_name(&ef_name) {
                                if let Some(p) = guard.players.get_mut(&entity_id) {
                                    p.vitals.apply_status_effect(sdef.id, amp, secs * 20);
                                    for ev in p.vitals.effects.take_sync_events() {
                                        if let EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } = ev {
                                            let _ = tx.try_send(encode_update_mob_effect(
                                                entity_id,
                                                effect_id,
                                                amplifier,
                                                duration_ticks,
                                                0x06,
                                                comp,
                                            ));
                                        }
                                    }
                                    if p.vitals.dirty_health {
                                        let _ = tx.try_send(encode_set_health(
                                            p.vitals.health,
                                            p.vitals.food,
                                            p.vitals.saturation,
                                            comp,
                                        ));
                                        p.vitals.dirty_health = false;
                                    }
                                }
                                let _ = tx.try_send(encode_system_chat(
                                    &format!("Applied effect {} to player", sdef.name),
                                    false,
                                    comp,
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
            "fill" if parts.len() >= 8 => {
                let parse_coord = |tok: &str, base: f64| -> Option<i32> {
                    if let Some(rest) = tok.strip_prefix('~') {
                        let delta = if rest.is_empty() { 0 } else { rest.parse::<i32>().ok()? };
                        Some(base.floor() as i32 + delta)
                    } else {
                        tok.parse::<i32>().ok()
                    }
                };
                if let (Some(x1), Some(y1), Some(z1), Some(x2), Some(y2), Some(z2)) = (
                    parse_coord(parts[1], px),
                    parse_coord(parts[2], py),
                    parse_coord(parts[3], pz),
                    parse_coord(parts[4], px),
                    parse_coord(parts[5], py),
                    parse_coord(parts[6], pz),
                ) {
                    if let Some(state) = blocks::block_from_name(parts[7]) {
                        let (lx, hx) = (x1.min(x2), x1.max(x2));
                        let (ly, hy) = (y1.min(y2), y1.max(y2));
                        let (lz, hz) = (z1.min(z2), z1.max(z2));
                        let vol = ((hx - lx + 1) as i64) * ((hy - ly + 1) as i64) * ((hz - lz + 1) as i64);
                        if vol > 0 && vol <= 4096 {
                            let mut filled = 0u32;
                            for bx in lx..=hx {
                                for by in ly..=hy {
                                    for bz in lz..=hz {
                                        let bp = BlockPos::new(bx, by, bz);
                                        if let Some((_, ev)) = guard
                                            .world_for_mut(dim)
                                            .set_block_with_events(bp, state, current_tick, interner)
                                        {
                                            self.broadcast_world_events_locked(&mut guard, dim, ev);
                                            filled += 1;
                                        }
                                    }
                                }
                            }
                            let _ = tx.try_send(encode_system_chat(
                                &format!("Successfully filled {filled} blocks"),
                                false,
                                comp,
                            ));
                        }
                    }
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
                // Vanilla `CommandSyntaxException` for an unknown root literal.
                // Brigadier leaves the cursor at 0 when no root literal matched.
                let cursor = 0;
                let msg = crate::vanilla::commands::syntax_error(
                    atomic_protocol::text::Text::tr("command.unknown.command", vec![]),
                    cmd_line.trim(),
                    cursor,
                );
                self.cmd_failure(&mut guard, entity_id, msg);
            }
        }
    }

    /// Execute ONE 50ms survival simulation tick for this active tenant with exact per-subsystem timing!
    pub fn tick(
        &self,
        global_tick: u64,
        hibernate_grace_ticks: u64,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) -> TenantTickResult {
        let mut guard = self.inner.lock();
        let mut chunk_jobs: Vec<(crate::net::PacketTx, Dimension, Vec<(ChunkPos, ChunkOverlaySnapshot)>)> = Vec::new();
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

        let comp = self.compression;

        if global_tick % 200 == (self.tenant_hash % 200) {
            let ka = encode_keep_alive_cb(global_tick as i64, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(ka.clone());
            }
        }

        // Tenant-scoped vanilla tick rate: run `rate/20` simulation ticks per 50 ms global tick
        // (exactly 1 at the default rate). Players always tick; world elements only when
        // `runsNormally()` (not frozen, or stepping), mirroring vanilla `TickRateManager`.
        let outer_global_tick = global_tick;
        let n_runs = guard.tick_rate.runs_for_global_tick();
        for _run in 0..n_runs {
        let runs_normally = guard.tick_rate.begin_run();
        let server_tick = guard.tick_rate.server_ticks;
        // ServerGamePacketListenerImpl.tick -> PlayerChunkSender.sendNextChunks (every server tick)
        {
            let TenantInner { players, world, nether_world, end_world, .. } = &mut *guard;
            for p in players.values_mut() {
                if p.chunk_sender.pending.is_empty() {
                    continue;
                }
                let Some(batch) = p.chunk_sender.next_batch(p.center_chunk) else { continue };
                let w: &mut TenantWorld = match p.dimension {
                    Dimension::Overworld => world,
                    Dimension::TheNether => match nether_world.as_deref_mut() {
                        Some(w) => w,
                        None => continue,
                    },
                    Dimension::TheEnd => match end_world.as_deref_mut() {
                        Some(w) => w,
                        None => continue,
                    },
                };
                let snaps = batch.into_iter().map(|c| (c, w.snapshot_chunk_overlay(c))).collect();
                chunk_jobs.push((p.tx.clone(), p.dimension, snaps));
            }
        }
        let daylight = guard
            .gamerules
            .get_bool(crate::vanilla::gamerules::rule::DO_DAYLIGHT_CYCLE);
        if runs_normally {
            guard.meta.world_age += 1;
            if daylight {
                guard.meta.time_of_day += 1; // vanilla dayTime is unbounded
            }
            self.game_time.store(guard.meta.world_age.max(0) as u64, Ordering::Relaxed);
        }
        if server_tick % 20 == 0 {
            let tpkt = encode_update_time(guard.meta.world_age, guard.meta.time_of_day, daylight, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(tpkt.clone());
            }
        }
        // World clock for everything below: vanilla game time (frozen while the world is frozen).
        let global_tick: u64 = guard.meta.world_age.max(0) as u64;

        if runs_normally {
        // 1. Scheduled block and fluid ticks across active dimensions
        self.refresh_level_env_locked(&mut guard);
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

        // 1b. Random ticks (ServerLevel.tickChunk) in modified sections near players
        let tick_speed = guard.gamerules.get_int(crate::vanilla::gamerules::rule::RANDOM_TICK_SPEED).max(0) as u32;
        if tick_speed > 0 {
            for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
                let anchors: Vec<BlockPos> = guard
                    .players
                    .values()
                    .filter(|p| p.dimension == dim)
                    .map(|p| BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32))
                    .collect();
                if !anchors.is_empty() {
                    let sim = guard.settings.view_distance.clamp(2, 10);
                    let ev = guard.world_for_mut(dim).process_random_ticks(global_tick, &anchors, sim, tick_speed, interner);
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
            }
        }

        // 2. Tick active Furnaces / Blast Furnaces / Smokers, Brewing Stands & Hoppers!
        if !guard.block_entities.is_empty() {
            let t0 = Instant::now();
            let mut lit_flips: Vec<(Dimension, BlockPos, u8, bool)> = Vec::new();
            let mut dirty_furnaces: Vec<(Dimension, BlockPos, u16, u16, u16, u16, ItemStack, ItemStack, ItemStack)> = Vec::new();
            let mut dirty_brews: Vec<(Dimension, BlockPos, u16, u8, [ItemStack; 5])> = Vec::new();
            let mut hopper_positions: Vec<(Dimension, BlockPos)> = Vec::new();

            for (&(dim, pos), be) in &mut guard.block_entities {
                match be {
                    BlockEntityState::Furnace(f) => {
                        if f.is_lit() || !f.input.is_empty() {
                            let (flipped, now_lit, dirty) = f.tick();
                            if flipped {
                                lit_flips.push((dim, pos, f.station, now_lit));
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
                    BlockEntityState::BrewingStand(bs) => {
                        if bs.tick() {
                            dirty_brews.push((dim, pos, bs.brew_time, bs.fuel_charges, bs.slots));
                        }
                    }
                    BlockEntityState::Hopper(h) => {
                        // HopperBlockEntity.pushItemsTick: cooldownTime-- then act when <= 0
                        h.cooldown = h.cooldown.saturating_sub(1);
                        if h.cooldown == 0 {
                            hopper_positions.push((dim, pos));
                        }
                    }
                    BlockEntityState::Chest(_)
                    | BlockEntityState::ShulkerBox(_)
                    | BlockEntityState::Dispenser(_)
                    | BlockEntityState::Beacon(_)
                    | BlockEntityState::Generic => {}
                }
            }

            // Beacon status-effect aura pulse every 80 ticks (4s, exact vanilla interval!)
            if global_tick % 80 == 0 {
                let beacons: Vec<(Dimension, BlockPos, i32, i32)> = guard
                    .block_entities
                    .iter()
                    .filter_map(|(&(bdim, bpos), be)| match be {
                        BlockEntityState::Beacon(b) if b.primary_effect >= 0 || b.secondary_effect >= 0 => {
                            Some((bdim, bpos, b.primary_effect, b.secondary_effect))
                        }
                        _ => None,
                    })
                    .collect();
                for (bdim, bpos, prim, sec) in beacons {
                    let level = guard
                        .world_for(bdim)
                        .map(|w| BeaconState::scan_pyramid(w, bpos))
                        .unwrap_or(0);
                    if let Some(BlockEntityState::Beacon(b)) = guard.block_entities.get_mut(&(bdim, bpos)) {
                        b.level = level;
                    }
                    if level == 0 {
                        continue;
                    }
                    let range = (10 + 10 * (level as i32)) as f64;
                    let dur_ticks = (9 + 2 * (level as i32)) * 20;
                    let same_boost = level >= 4 && prim >= 0 && sec == prim;
                    let amp = if same_boost { 1u8 } else { 0u8 };
                    for p in guard.players.values_mut() {
                        if p.dimension == bdim
                            && (p.x - bpos.x as f64).abs() <= range
                            && (p.z - bpos.z as f64).abs() <= range
                        {
                            if prim >= 0 {
                                p.vitals.effects.add(prim as u8, amp, dur_ticks);
                            }
                            if level >= 4 && sec >= 0 && sec != prim {
                                p.vitals.effects.add(sec as u8, 0, dur_ticks);
                            }
                        }
                    }
                }
            }

            // HopperBlockEntity.tryMoveItems for every hopper off cooldown
            for (hdim, hpos) in hopper_positions {
                self.hopper_try_move_items_locked(&mut guard, hdim, hpos, interner);
            }

            for (dim, pos, station, now_lit) in lit_flips {
                let st = if station == 0 {
                    if now_lit { blocks::FURNACE_LIT } else { blocks::FURNACE_UNLIT }
                } else {
                    // Preserve Blast Furnace / Smoker block state cleanly
                    guard.world_for_mut(dim).get_block(pos)
                };
                if station == 0 && guard.world_for_mut(dim).set_block_raw(pos, st, interner).is_some() {
                    guard.broadcast_dim(dim, encode_block_update(pos, st as i32, comp));
                }
            }
            // Viewers are synchronised by `broadcastChanges` (vanilla::menu) every player tick.
            if !dirty_furnaces.is_empty() || !dirty_brews.is_empty() {
                guard.survival_dirty = true;
            }
            timings.furnaces_ns += t0.elapsed().as_nanos() as u64;
        }

        } // end runs_normally (sections 1-2)

        // 3. Survival Player Vitals + Status Effects Sync + Mining Crack Stage Progress
        // Players are never tick-frozen in vanilla, so this runs on every simulation run.
        {
            let t0 = Instant::now();
            let diff = guard.settings.difficulty;
            let natural_regen = guard
                .gamerules
                .get_bool(crate::vanilla::gamerules::rule::NATURAL_REGENERATION);
            let player_ids: Vec<i32> = guard.players.keys().copied().collect();
            let mut env_hits: Vec<(i32, f32, i32)> = Vec::new();
            let mut dig_checks: Vec<i32> = Vec::new();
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
                let below_b = guard
                    .world_for(dim)
                    .map(|w| w.get_block(BlockPos::new(x.floor() as i32, (y - 0.1).floor() as i32, z.floor() as i32)))
                    .unwrap_or(blocks::AIR);
                let head_b = guard
                    .world_for(dim)
                    .map(|w| w.get_block(BlockPos::new(x.floor() as i32, (y + 1.5).floor() as i32, z.floor() as i32)))
                    .unwrap_or(blocks::AIR);
                let in_bubble_up = foot_b == blocks::BUBBLE_COLUMN_UP || head_b == blocks::BUBBLE_COLUMN_UP;
                let in_bubble_down = foot_b == blocks::BUBBLE_COLUMN_DOWN || head_b == blocks::BUBBLE_COLUMN_DOWN;
                let in_water = (blocks::is_water(head_b) || atomic_data::is_waterlogged(head_b))
                    && !in_bubble_up
                    && !in_bubble_down;
                let in_lava = blocks::is_lava(foot_b) || blocks::is_lava(head_b);
                let on_magma = below_b == blocks::MAGMA_BLOCK;
                let void_y = guard.world_for(dim).map(|w| w.dimension.min_y() - 32).unwrap_or(-96) as f64;

                if let Some(p) = guard.players.get_mut(&eid) {
                    if p.portal_cooldown > 0 {
                        p.portal_cooldown -= 1;
                    }
                    if in_bubble_up || in_bubble_down {
                        // Bubble columns refill air supply & push player vertically!
                        p.vitals.air_ticks = 300;
                        if server_tick % 4 == 0 {
                            let vy = if in_bubble_up { 0.65 } else { -0.35 };
                            let _ = p.tx.try_send(encode_set_entity_motion(eid, 0.0, vy, 0.0, comp));
                        }
                    }
                    if y < void_y {
                        env_hits.push((eid, 4.0, damage_type_id::OUT_OF_WORLD));
                    } else if on_magma && gm != 1 && !p.vitals.is_sneaking && server_tick % 10 == 0 {
                        env_hits.push((eid, 1.0, damage_type_id::IN_FIRE));
                    }
                    // Vanilla player tick (ServerPlayer.tick / baseTick / tickEffects / FoodData).
                    let max_health = crate::vanilla::living::player_max_health(p);
                    let env = crate::vanilla::living::TickEnv {
                        difficulty: diff,
                        natural_regen,
                        max_health,
                        eye_in_water: in_water,
                        in_lava,
                        invulnerable: gm == 1 || gm == 3,
                    };
                    for (dmg, dtype) in crate::vanilla::living::tick_player(&mut p.vitals, &env) {
                        env_hits.push((eid, dmg, dtype));
                    }
                    if in_lava && gm != 1 && gm != 3 {
                        // LavaBlock.entityInside -> lavaHurt (after movement): ignite 15s + 4.0 lava.
                        if !p.vitals.effects.has(crate::combat::effect_id::FIRE_RESISTANCE) {
                            p.vitals.fire_ticks = p.vitals.fire_ticks.max(300);
                        }
                        env_hits.push((eid, 4.0, damage_type_id::LAVA));
                    }
                    // ServerPlayerGameMode.tick: dig progress / delayed destroy (lag-compensated)
                    if p.dig.delayed.is_some() || p.dig.destroying.is_some() {
                        dig_checks.push(eid);
                    }
                    // Flush status effect sync packets (UPDATE_MOB_EFFECT / REMOVE_MOB_EFFECT)
                    for ev in p.vitals.effects.take_sync_events() {
                        match ev {
                            EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } => {
                                let _ = p.tx.try_send(encode_update_mob_effect(
                                    eid,
                                    effect_id,
                                    amplifier,
                                    duration_ticks,
                                    0x06,
                                    comp,
                                ));
                            }
                            EffectSyncEvent::Remove { effect_id } => {
                                let _ = p.tx.try_send(encode_remove_mob_effect(eid, effect_id, comp));
                            }
                        }
                    }
                    // ServerPlayer.doTick: resend experience when it changed
                    if p.vitals.dirty_xp {
                        p.vitals.dirty_xp = false;
                        let _ = p.tx.try_send(encode_set_experience(p.vitals.xp_progress, p.vitals.xp_level, p.vitals.xp_total, comp));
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
            // ServerPlayerGameMode.tick: crack stage updates and delayed-destroy completion
            let lag = lag_compensation_tick();
            for eid in dig_checks {
                let Some((dim, dig)) = guard.players.get(&eid).map(|p| (p.dimension, p.dig)) else { continue };
                let (pos, start, delayed) = match (dig.delayed, dig.destroying) {
                    (Some((p, t)), _) => (p, t, true),
                    (None, Some((p, t))) => (p, t, false),
                    _ => continue,
                };
                let st = guard.world_for(dim).map(|w| w.get_block(pos)).unwrap_or(blocks::AIR);
                if blocks::is_air(st) {
                    if let Some(p) = guard.players.get_mut(&eid) {
                        if delayed {
                            p.dig.delayed = None;
                        } else {
                            p.dig.destroying = None;
                            p.dig.last_sent = -1;
                        }
                    }
                    if !delayed {
                        guard.broadcast_dim(dim, encode_block_destruction(eid, pos, 255, comp));
                    }
                    continue;
                }
                let progress = guard.players.get(&eid).map(|p| player_destroy_progress(&guard, p, st)).unwrap_or(0.0);
                let f = progress * (lag - start + 1) as f32;
                let stage = (f * 10.0) as i32;
                let changed = guard.players.get_mut(&eid).map(|p| {
                    let c = p.dig.last_sent != stage;
                    p.dig.last_sent = stage;
                    c
                });
                if changed == Some(true) {
                    guard.broadcast_dim(dim, encode_block_destruction(eid, pos, stage.clamp(0, 255) as u8, comp));
                }
                if delayed && f >= 1.0 {
                    if let Some(p) = guard.players.get_mut(&eid) {
                        p.dig.delayed = None;
                    }
                    guard.pending_player_breaks.push((eid, pos));
                }
            }
            for (eid, dmg, dtype) in env_hits {
                self.damage_player_locked(&mut guard, eid, dmg, dtype, None, None);
            }
            // ServerPlayer.tick: containerMenu.broadcastChanges()
            let viewer_ids: Vec<i32> = guard.players.iter().filter(|(_, p)| p.open_window.is_some()).map(|(e, _)| *e).collect();
            for veid in viewer_ids {
                crate::vanilla::menu::broadcast_changes(&mut guard, veid, comp);
            }
            timings.vitals_ns += t0.elapsed().as_nanos() as u64;
        }

        // DaylightDetectorBlockEntity.tick: every 20 game ticks
        if runs_normally && guard.meta.world_age.rem_euclid(20) == 0 {
            let (darken, celestial) = sky_darken_and_angle(&guard);
            let angle = (celestial * std::f64::consts::TAU) as f32;
            for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
                let has = guard.world_for(dim).is_some_and(|w| !w.daylight_detectors.is_empty());
                if has {
                    let now = guard.meta.world_age.max(0) as u64;
                    let ev = guard.world_for_mut(dim).redstone_action(now, interner, |w, cx| {
                        atomic_world::vredstone::update_daylight_detectors(w, cx, darken, angle)
                    });
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
            }
        }

        // 3b. Falling blocks
        if runs_normally && !guard.falling_blocks.is_empty() {
            self.tick_falling_blocks_locked(&mut guard, global_tick, interner);
        }

        // 3c. Experience orbs: movement (world tick) and player absorption (player tick)
        if !guard.xp_orbs.is_empty() {
            self.tick_xp_orbs_locked(&mut guard, runs_normally);
        }

        if runs_normally {
        // 4. Primed TNT (PrimedTnt.tick: gravity, move, drag, fuse) & explosions
        if !guard.primed_tnts.is_empty() {
            let mut exploded = Vec::new();
            let mut moved = Vec::new();
            {
                let TenantInner { primed_tnts, world, nether_world, end_world, .. } = &mut *guard;
                let mut i = 0;
                while i < primed_tnts.len() {
                    let w = match primed_tnts[i].dimension {
                        Dimension::Overworld => Some(&*world),
                        Dimension::TheNether => nether_world.as_deref(),
                        Dimension::TheEnd => end_world.as_deref(),
                    };
                    let Some(w) = w else {
                        i += 1;
                        continue;
                    };
                    let t = &mut primed_tnts[i];
                    let before = (t.x, t.y, t.z);
                    if crate::vanilla::entity_tick::tick_tnt(w, t) {
                        exploded.push(primed_tnts.remove(i));
                        continue;
                    }
                    if (t.x, t.y, t.z) != before {
                        moved.push((t.dimension, t.entity_id, t.x, t.y, t.z, t.on_ground));
                    }
                    i += 1;
                }
            }
            for (dim, eid, x, y, z, og) in moved {
                guard.broadcast_dim(dim, encode_teleport_entity(eid, x, y, z, 0.0, 0.0, og, comp));
            }
            for tnt in exploded {
                guard.broadcast_dim(tnt.dimension, encode_remove_entities(&[tnt.entity_id], comp));
                // PrimedTnt.explode(): center at getY(0.0625)
                let cy = tnt.y + 0.0625 * 0.98;
                self.detonate_explosion_at_locked(&mut guard, tnt.dimension, (tnt.x, cy, tnt.z), 4.0, global_tick, interner);
            }
        }

        // LivingEntity.baseTick: invulnerableTime counts down every tick for every mob (NoAI too).
        for m in guard.mobs.iter_mut() {
            if m.invulnerable_ticks > 0 {
                m.invulnerable_ticks -= 1;
            }
        }
        // Entity.baseTick fire, Mob.checkDespawn (hard range 128) and Mob.isSunBurnTick.
        self.mob_fire_tick_locked(&mut guard, global_tick, interner);
        self.despawn_and_sunburn_locked(&mut guard, global_tick);
        // Entity.checkBelowWorld: living entities below minY - 64 take 4.0 out_of_world damage
        // per tick; everything else is discarded.
        {
            let below = |dim: Dimension, y: f64| y < (dim.min_y() - 64) as f64;
            let void_mobs: Vec<i32> = guard.mobs.iter().filter(|m| below(m.dimension, m.y)).map(|m| m.entity_id).collect();
            for eid in void_mobs {
                if let Some(i) = guard.mobs.iter().position(|m| m.entity_id == eid) {
                    let r = self.hurt_mob_at(&mut guard, i, 4.0, damage_type_id::OUT_OF_WORLD, None);
                    if r.died {
                        self.kill_mob_locked(&mut guard, i, None, 0, global_tick ^ eid as u64, interner);
                    }
                }
            }
            let mut gone: Vec<(Dimension, i32)> = Vec::new();
            guard.dropped_items.retain(|e| !below(e.dimension, e.y) || { gone.push((e.dimension, e.entity_id)); false });
            guard.xp_orbs.retain(|e| !below(e.dimension, e.y) || { gone.push((e.dimension, e.entity_id)); false });
            guard.falling_blocks.retain(|e| !below(e.dimension, e.y) || { gone.push((e.dimension, e.entity_id)); false });
            guard.primed_tnts.retain(|e| !below(e.dimension, e.y) || { gone.push((e.dimension, e.entity_id)); false });
            guard.vehicles.retain(|e| !below(e.dimension, e.y) || { gone.push((e.dimension, e.entity_id)); false });
            guard.generic_entities.retain(|e| !below(e.dimension, e.y) || { gone.push((e.dimension, e.entity_id)); false });
            for (dim, eid) in gone {
                guard.broadcast_dim(dim, encode_remove_entities(&[eid], comp));
            }
        }

        // 5. Compositional Data-Driven Mob AI (ALL 151 MC 1.21.8 entity types via EntityTypeDef flags + goals!)
        {
            let t0 = Instant::now();
            let diff = guard.settings.difficulty;
            let tod = guard.meta.time_of_day.rem_euclid(24_000);
            let is_night = (13_000..=23_000).contains(&tod);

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
                    let pool = ["zombie", "skeleton", "creeper", "spider", "enderman", "witch"];
                    let chosen_name = pool[(h as usize) % pool.len()];
                    if let Some(etype_id) = atomic_data::entity_id_by_name(chosen_name) {
                        let angle = ((h >> 8) & 0xFF) as f64 / 256.0 * std::f64::consts::TAU;
                        let mx = px + angle.cos() * 14.0;
                        let mz = pz + angle.sin() * 14.0;
                        let my = (surface_height(guard.meta.seed, mx.floor() as i32, mz.floor() as i32) + 1) as f64;
                        let spawn_bp = BlockPos::new(mx.floor() as i32, my.floor() as i32, mz.floor() as i32);
                        let blk_light = guard
                            .world_for(dim)
                            .map(|w| atomic_world::lighting::sample_light_at(w, spawn_bp).1)
                            .unwrap_or(0);
                        if blk_light == 0 {
                            let eid = self.alloc_entity_id();
                            let uuid = Uuid::new_v4();
                            let mob = WorldMob::new(eid, uuid, etype_id, dim, mx, my, mz);
                            guard.broadcast_dim(
                                dim,
                                encode_spawn_entity(eid, uuid, mob.entity_type(), mx, my, mz, 0.0, 0.0, comp),
                            );
                            guard.mobs.push(mob);
                        }
                    }
                }
            }

            if !guard.mobs.is_empty() && (global_tick % 2 == 0) {
                let player_targets: Vec<AiPlayerTarget> = guard
                    .players
                    .values()
                    .map(|p| AiPlayerTarget {
                        entity_id: p.entity_id,
                        dimension: p.dimension,
                        x: p.x,
                        y: p.y,
                        z: p.z,
                        held_item_id: p.inventory.hotbar_slot(p.held_slot).item_id,
                        valid_survival: p.gamemode == 0 && !p.vitals.is_dead,
                    })
                    .collect();

                let mut mob_pkts: Vec<(Dimension, Bytes)> = Vec::new();
                let mut ai_events: Vec<MobStepEvent> = Vec::new();
                let seed = guard.meta.seed;

                for idx in 0..guard.mobs.len() {
                    // Vanilla `NoAI`: no goals/navigation (physics are handled separately).
                    if guard.mobs[idx].no_ai() {
                        continue;
                    }
                    let (dim, mx, my, mz, is_flying, is_aquatic) = {
                        let m = &guard.mobs[idx];
                        let fl = m.def().flags;
                        (
                            m.dimension,
                            m.x,
                            m.y,
                            m.z,
                            (fl & entity_flags::FLYING) != 0,
                            (fl & entity_flags::AQUATIC) != 0,
                        )
                    };
                    let foot_bp = BlockPos::new(mx.floor() as i32, my.floor() as i32, mz.floor() as i32);
                    let foot_blk = guard
                        .world_for(dim)
                        .map(|w| w.get_block(foot_bp))
                        .unwrap_or(blocks::AIR);
                    let in_water = blocks::is_water(foot_blk);
                    let sky_exposed = if !is_night
                        && global_tick % 20 == 0
                        && (guard.mobs[idx].def().flags & entity_flags::BURNS_IN_DAYLIGHT) != 0
                    {
                        guard
                            .world_for(dim)
                            .map(|w| atomic_world::lighting::sample_light_at(w, foot_bp).0 >= 15)
                            .unwrap_or(true)
                    } else {
                        false
                    };

                    let alive = step_mob_compositional(
                        idx,
                        &mut guard.mobs[idx],
                        &player_targets,
                        diff,
                        is_night,
                        global_tick,
                        seed,
                        in_water,
                        sky_exposed,
                        &mut ai_events,
                    );
                    if !alive {
                        continue;
                    }

                    let (vx, vy, vz, goal_target) = {
                        let m = &guard.mobs[idx];
                        let tgt = match m.goal {
                            AiGoal::ChasePlayer { target_eid } => player_targets
                                .iter()
                                .find(|pt| pt.entity_id == target_eid && pt.dimension == dim)
                                .map(|pt| (pt.x, pt.y, pt.z)),
                            _ => None,
                        };
                        (m.vx, m.vy, m.vz, tgt)
                    };
                    if vx.abs() > 1e-4 || vz.abs() > 1e-4 || (is_flying && vy.abs() > 1e-4) {
                        // Ground mobs chasing a player use bounded A* pathfinding around walls/lava
                        // + swept axis-separated AABB collision resolution!
                        let (step_vx, step_vz) = if !is_flying && !is_aquatic {
                            let mut svx = vx;
                            let mut svz = vz;
                            if let Some((tx, ty, tz)) = goal_target {
                                let cur_bp = BlockPos::new(mx.floor() as i32, my.floor() as i32, mz.floor() as i32);
                                let tgt_bp = BlockPos::new(tx.floor() as i32, ty.floor() as i32, tz.floor() as i32);
                                let direct_blocked = guard
                                    .world_for(dim)
                                    .map(|w| {
                                        let probe = BlockPos::new(
                                            (mx + vx * 2.5).floor() as i32,
                                            my.floor() as i32,
                                            (mz + vz * 2.5).floor() as i32,
                                        );
                                        let st = w.get_block(probe);
                                        blocks::is_solid_collision(st) || blocks::is_lava(st)
                                    })
                                    .unwrap_or(false);
                                if guard.mobs[idx].path_cooldown > 0 {
                                    guard.mobs[idx].path_cooldown -= 1;
                                }
                                if (direct_blocked || !guard.mobs[idx].path.is_empty())
                                    && guard.mobs[idx].path_cooldown == 0
                                    && cur_bp != tgt_bp
                                {
                                    let clearance = (guard.mobs[idx].def().height.ceil() as i32).clamp(1, 3);
                                    let fire_imm = (guard.mobs[idx].def().flags & entity_flags::FIRE_IMMUNE) != 0;
                                    guard.mobs[idx].path_cooldown = 20;
                                    if let Some(w) = guard.world_for(dim) {
                                        let nodes = pathfinding::find_walk_path(w, cur_bp, tgt_bp, clearance, fire_imm, 64);
                                        if !nodes.is_empty() {
                                            guard.mobs[idx].path = nodes;
                                        }
                                    }
                                }
                                // Pop waypoints already reached
                                while let Some(&wp) = guard.mobs[idx].path.first() {
                                    let dx = wp.x as f64 + 0.5 - mx;
                                    let dz = wp.z as f64 + 0.5 - mz;
                                    if dx * dx + dz * dz < 0.35 {
                                        guard.mobs[idx].path.remove(0);
                                    } else {
                                        break;
                                    }
                                }
                                if let Some(&wp) = guard.mobs[idx].path.first() {
                                    let speed = (vx * vx + vz * vz).sqrt().max(0.12);
                                    let dx = wp.x as f64 + 0.5 - mx;
                                    let dz = wp.z as f64 + 0.5 - mz;
                                    let d = (dx * dx + dz * dz).sqrt().max(1e-4);
                                    svx = (dx / d) * speed;
                                    svz = (dz / d) * speed;
                                    guard.mobs[idx].yaw = (-dx).atan2(dz).to_degrees() as f32;
                                }
                            } else if !guard.mobs[idx].path.is_empty() {
                                guard.mobs[idx].path.clear();
                            }
                            (svx, svz)
                        } else {
                            (vx, vz)
                        };

                        let (nx, new_y, nz) = if is_flying {
                            (mx + step_vx, (my + vy).clamp(dim.min_y() as f64 + 2.0, 220.0), mz + step_vz)
                        } else if is_aquatic && in_water {
                            (mx + step_vx, my, mz + step_vz)
                        } else if let Some(w) = guard.world_for(dim) {
                            let cand_x = mx + step_vx;
                            let cand_z = mz + step_vz;
                            let cbx = cand_x.floor() as i32;
                            let cby = my.floor() as i32;
                            let cbz = cand_z.floor() as i32;
                            // Fast-path open-ground check (2 block lookups); only invoke full 3D swept AABB when adjacent to solid obstacle!
                            let open_ahead = !blocks::is_solid_collision(w.get_block(BlockPos::new(cbx, cby, cbz)))
                                && !blocks::is_solid_collision(w.get_block(BlockPos::new(cbx, cby + 1, cbz)));
                            if open_ahead {
                                let gy = resolve_mob_ground_y(w, cand_x, my, cand_z).unwrap_or(my);
                                (cand_x, gy, cand_z)
                            } else {
                                let width = (guard.mobs[idx].def().width as f64).clamp(0.4, 1.8);
                                let h = (guard.mobs[idx].def().height as f64).clamp(0.5, 2.9);
                                let res = pathfinding::step_aabb_physics(
                                    w,
                                    mx,
                                    my,
                                    mz,
                                    step_vx,
                                    vy,
                                    step_vz,
                                    width,
                                    h,
                                    0.08,
                                    0.91,
                                );
                                let gy = resolve_mob_ground_y(w, res.x, res.y, res.z).unwrap_or(res.y);
                                (res.x, gy, res.z)
                            }
                        } else {
                            let rx = mx + step_vx;
                            let rz = mz + step_vz;
                            let gy = (surface_height(seed, rx.floor() as i32, rz.floor() as i32) + 1) as f64;
                            (rx, gy, rz)
                        };
                        let mob = &mut guard.mobs[idx];
                        mob.x = nx;
                        mob.y = new_y;
                        mob.z = nz;
                        mob_pkts.push((
                            dim,
                            encode_teleport_entity(mob.entity_id, mob.x, mob.y, mob.z, mob.yaw, 0.0, !is_flying, comp),
                        ));
                    }
                }

                for (dim, pkt) in mob_pkts {
                    guard.broadcast_dim(dim, pkt);
                }

                let mut to_remove: Vec<usize> = Vec::new();
                let mut creeper_blasts: Vec<(Dimension, BlockPos)> = Vec::new();

                for ev in ai_events {
                    match ev {
                        MobStepEvent::HurtAnim { entity_id, dim } => {
                            guard.broadcast_dim(dim, encode_hurt_animation(entity_id, 0.0, comp));
                        }
                        MobStepEvent::MeleePlayer { mob_eid, player_eid, damage, kb } => {
                            self.damage_player_locked(
                                &mut guard,
                                player_eid,
                                damage,
                                damage_type_id::MOB_ATTACK,
                                Some(mob_eid),
                                Some(kb),
                            );
                        }
                        MobStepEvent::WardenSonicBoom { mob_eid, player_eid, damage } => {
                            self.damage_player_locked(
                                &mut guard,
                                player_eid,
                                damage,
                                damage_type_id::SONIC_BOOM,
                                Some(mob_eid),
                                None,
                            );
                        }
                        MobStepEvent::RangedShot { mob_eid, dim, x, y, z, vx, vy, vz, damage } => {
                            self.spawn_arrow_locked(&mut guard, mob_eid, dim, x, y, z, vx, vy, vz, damage);
                        }
                        MobStepEvent::WitherSkullShot { mob_eid, dim, x, y, z, vx, vy, vz, blue } => {
                            self.spawn_projectile_locked(
                                &mut guard,
                                mob_eid,
                                dim,
                                x,
                                y,
                                z,
                                vx,
                                vy,
                                vz,
                                8.0,
                                ProjectileKind::WitherSkull { blue },
                            );
                        }
                        MobStepEvent::WindChargeShot { mob_eid, dim, x, y, z, vx, vy, vz } => {
                            self.spawn_projectile_locked(
                                &mut guard,
                                mob_eid,
                                dim,
                                x,
                                y,
                                z,
                                vx,
                                vy,
                                vz,
                                1.0,
                                ProjectileKind::WindCharge,
                            );
                        }
                        MobStepEvent::DragonBreath { dim, x, y, z } => {
                            let harm_id = atomic_data::STATUS_EFFECTS
                                .iter()
                                .find(|e| e.name == "instant_damage")
                                .map(|e| e.id)
                                .unwrap_or(6);
                            self.spawn_area_cloud_locked(&mut guard, dim, x, y, z, 3.0, harm_id, 0, 1, 160);
                        }
                        MobStepEvent::CreeperExplode { mob_idx, dim, pos } => {
                            to_remove.push(mob_idx);
                            creeper_blasts.push((dim, pos));
                        }
                        MobStepEvent::DiedNatural { mob_idx } => {
                            to_remove.push(mob_idx);
                        }
                    }
                }

                to_remove.sort_unstable();
                to_remove.dedup();
                for idx in to_remove.into_iter().rev() {
                    if idx < guard.mobs.len() {
                        let dead = guard.mobs.remove(idx);
                        if matches!(dead.def().name, "ender_dragon" | "wither") {
                            guard.broadcast_dim(dead.dimension, encode_boss_event_remove(dead.uuid, comp));
                        }
                        guard.broadcast_dim(dead.dimension, encode_remove_entities(&[dead.entity_id], comp));
                    }
                }
                for (dim, pos) in creeper_blasts {
                    self.detonate_explosion_locked(&mut guard, dim, pos, 3.0, global_tick, interner);
                }
            }

            // 5a. Tick Vehicles (Boats: water buoyancy/gravity; Minecarts: rail friction, powered-rail boost, detector/activator rails)
            if !guard.vehicles.is_empty() {
                let mut veh_pkts: Vec<(Dimension, Bytes)> = Vec::new();
                let mut veh_ejects: Vec<(Dimension, i32, i32)> = Vec::new();
                let mut veh_detectors: Vec<(Dimension, BlockPos)> = Vec::new();
                for vi in 0..guard.vehicles.len() {
                    let (vdim, vkind, vx, vy, vz, rider) = {
                        let v = &guard.vehicles[vi];
                        (v.dimension, v.kind, v.x, v.y, v.z, v.passenger_eid)
                    };
                    let bp = BlockPos::new(vx.floor() as i32, vy.floor() as i32, vz.floor() as i32);
                    let blk_here = guard.world_for(vdim).map(|w| w.get_block(bp)).unwrap_or(blocks::AIR);
                    if let Some(peid) = rider {
                        // Driver drives position via MOVE_VEHICLE (0x21), but minecart still triggers activator/detector rails!
                        if vkind == VehicleKind::Minecart {
                            let bname = atomic_data::block_def_for_state(blk_here).name;
                            if bname == "activator_rail" {
                                guard.vehicles[vi].passenger_eid = None;
                                veh_ejects.push((vdim, guard.vehicles[vi].entity_id, peid));
                            } else if bname == "detector_rail" {
                                veh_detectors.push((vdim, bp));
                            }
                        }
                        continue;
                    }
                    let blk_below = guard
                        .world_for(vdim)
                        .map(|w| w.get_block(BlockPos::new(bp.x, bp.y - 1, bp.z)))
                        .unwrap_or(blocks::AIR);
                    let v = &mut guard.vehicles[vi];
                    let old_x = v.x;
                    let old_y = v.y;
                    let old_z = v.z;
                    match vkind {
                        VehicleKind::Boat => {
                            if blocks::is_water(blk_here) {
                                v.vy = (v.vy + 0.04).min(0.15);
                                v.vx *= 0.9;
                                v.vz *= 0.9;
                            } else if blocks::is_solid_collision(blk_below) {
                                v.vy = 0.0;
                                v.vx *= 0.5;
                                v.vz *= 0.5;
                            } else {
                                v.vy = (v.vy - 0.04).max(-0.8);
                            }
                            v.x += v.vx;
                            v.y += v.vy;
                            v.z += v.vz;
                            if blocks::is_solid_collision(blk_below) && v.y < bp.y as f64 {
                                v.y = bp.y as f64;
                                v.vy = 0.0;
                            }
                        }
                        VehicleKind::Minecart | VehicleKind::ChestMinecart | VehicleKind::HopperMinecart => {
                            let bname = atomic_data::block_def_for_state(blk_here).name;
                            if bname == "powered_rail" {
                                // Powered rail accelerates minecart along current velocity
                                let spd = (v.vx * v.vx + v.vz * v.vz).sqrt();
                                if spd > 0.01 {
                                    v.vx = (v.vx / spd) * (spd + 0.06).min(0.4);
                                    v.vz = (v.vz / spd) * (spd + 0.06).min(0.4);
                                }
                                v.vy = 0.0;
                            } else if bname == "activator_rail" {
                                // Activator rail ejects passenger if powered
                                if let Some(peid) = v.passenger_eid.take() {
                                    veh_ejects.push((vdim, v.entity_id, peid));
                                }
                                v.vx *= 0.96;
                                v.vz *= 0.96;
                                v.vy = 0.0;
                            } else if bname == "detector_rail" {
                                // Detector rail emits redstone signal while cart is on it
                                veh_detectors.push((vdim, bp));
                                v.vx *= 0.96;
                                v.vz *= 0.96;
                                v.vy = 0.0;
                            } else if bname.ends_with("rail") {
                                v.vx *= 0.96;
                                v.vz *= 0.96;
                                v.vy = 0.0;
                            } else if blocks::is_solid_collision(blk_below) {
                                v.vx *= 0.5;
                                v.vz *= 0.5;
                                v.vy = 0.0;
                            } else {
                                v.vy = (v.vy - 0.04).max(-0.8);
                            }
                            v.x += v.vx;
                            v.y += v.vy;
                            v.z += v.vz;
                        }
                    }
                    if (v.x - old_x).abs() > 1e-3 || (v.y - old_y).abs() > 1e-3 || (v.z - old_z).abs() > 1e-3 {
                        veh_pkts.push((
                            vdim,
                            encode_teleport_entity(v.entity_id, v.x, v.y, v.z, v.yaw, v.pitch, true, comp),
                        ));
                    }
                }
                for (dim, vid, peid) in veh_ejects {
                    if let Some(p) = guard.players.get_mut(&peid) {
                        if p.riding_vehicle == Some(vid) {
                            p.riding_vehicle = None;
                        }
                    }
                    guard.broadcast_dim(dim, encode_set_passengers(vid, &[], comp));
                }
                for (dim, dp) in veh_detectors {
                    // Propagate redstone pulse from detector rail via adjacent update
                    let cur = guard.world_for(dim).map(|w| w.get_block(dp)).unwrap_or(0);
                    if let Some((_, ev)) = guard.world_for_mut(dim).set_block_with_events(dp, cur, global_tick, interner) {
                        self.broadcast_world_events_locked(&mut guard, dim, ev);
                    }
                }
                for (dim, pkt) in veh_pkts {
                    guard.broadcast_dim(dim, pkt);
                }
                // HopperMinecart item vacuum: pull dropped items within 1.5 blocks into its 27-slot container!
                if !guard.dropped_items.is_empty() {
                    let mut sucked: Vec<(usize, usize)> = Vec::new();
                    for (vi, v) in guard.vehicles.iter().enumerate() {
                        if v.kind != VehicleKind::HopperMinecart || v.container.is_none() {
                            continue;
                        }
                        for (di, it) in guard.dropped_items.iter().enumerate() {
                            if it.dimension == v.dimension
                                && (it.x - v.x).powi(2) + (it.y - v.y).powi(2) + (it.z - v.z).powi(2) <= 2.25
                            {
                                sucked.push((vi, di));
                            }
                        }
                    }
                    let mut rm_di: Vec<usize> = Vec::new();
                    for (vi, di) in sucked {
                        if rm_di.contains(&di) {
                            continue;
                        }
                        let st = guard.dropped_items[di].item;
                        if let Some(c) = guard.vehicles[vi].container.as_deref_mut() {
                            if let Some(slot) = c.iter_mut().find(|s| s.is_empty()) {
                                *slot = st;
                                rm_di.push(di);
                            }
                        }
                    }
                    rm_di.sort_unstable();
                    for di in rm_di.into_iter().rev() {
                        let it = guard.dropped_items.remove(di);
                        guard.broadcast_dim(it.dimension, encode_remove_entities(&[it.entity_id], comp));
                    }
                }
            }
            timings.mob_ai_ns += t0.elapsed().as_nanos() as u64;
        }

        // 5d. End Crystal Dragon Healing + Sniffer Seed-Digging + Allay Item Delivery (every 20 ticks, O(1) skip when absent!)
        if global_tick % 20 == 0 && !guard.mobs.is_empty() {
            let mut crystal_heals: Vec<(usize, Dimension, Uuid, f32)> = Vec::new();
            let mut sniffer_drops: Vec<(Dimension, ItemStack, f64, f64, f64)> = Vec::new();
            let mut allay_delivers: Vec<(usize, i32)> = Vec::new();

            let crystal_positions: Vec<(Dimension, f64, f64, f64)> = guard
                .mobs
                .iter()
                .filter(|m| m.def().name == "end_crystal")
                .map(|m| (m.dimension, m.x, m.y, m.z))
                .collect();

            for (mi, m) in guard.mobs.iter().enumerate() {
                let mname = m.def().name;
                if mname == "ender_dragon" && !crystal_positions.is_empty() {
                    if crystal_positions.iter().any(|&(cdim, cx, cy, cz)| {
                        cdim == m.dimension && (cx - m.x).powi(2) + (cy - m.y).powi(2) + (cz - m.z).powi(2) <= 1024.0
                    }) {
                        let max_hp = m.max_health();
                        if m.health < max_hp {
                            let new_hp = (m.health + 10.0).min(max_hp);
                            crystal_heals.push((mi, m.dimension, m.uuid, new_hp));
                        }
                    }
                } else if mname == "sniffer" && ((global_tick ^ (m.entity_id as u64)) % 200 == 0) {
                    let seed_name = if (global_tick / 200) % 2 == 0 {
                        "torchflower_seeds"
                    } else {
                        "pitcher_pod"
                    };
                    if let Some(iid) = atomic_data::item_id_by_name(seed_name) {
                        sniffer_drops.push((m.dimension, ItemStack::new(iid as i32, 1), m.x, m.y + 0.3, m.z));
                    }
                } else if mname == "allay" && !guard.dropped_items.is_empty() {
                    if let Some(di) = guard.dropped_items.iter().position(|it| {
                        it.dimension == m.dimension && (it.x - m.x).powi(2) + (it.z - m.z).powi(2) <= 64.0
                    }) {
                        if let Some(p) = guard.players.values().find(|p| p.dimension == m.dimension && !p.vitals.is_dead) {
                            allay_delivers.push((di, p.entity_id));
                        }
                    }
                }
            }
            for (mi, dim, uuid, new_hp) in crystal_heals {
                if let Some(m) = guard.mobs.get_mut(mi) {
                    m.health = new_hp;
                    let frac = (new_hp / m.max_health().max(1.0)).clamp(0.0, 1.0);
                    guard.broadcast_dim(dim, encode_boss_event_health(uuid, frac, comp));
                }
            }
            for (dim, st, x, y, z) in sniffer_drops {
                self.spawn_dropped_item_locked(&mut guard, dim, st, x, y, z);
            }
            allay_delivers.sort_by_key(|&(di, _)| di);
            allay_delivers.dedup_by_key(|x| x.0);
            for (di, peid) in allay_delivers.into_iter().rev() {
                if di < guard.dropped_items.len() {
                    let it = guard.dropped_items[di].item;
                    let delivered = if let Some(p) = guard.players.get_mut(&peid) {
                        if p.inventory.add_item(it.item_id, it.count) == 0 {
                            let sid = p.inventory.next_state_id();
                            let _ = p.tx.try_send(encode_container_set_content(0, sid, &p.inventory.slots, p.inventory.cursor, comp));
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if delivered {
                        let rem = guard.dropped_items.remove(di);
                        guard.broadcast_dim(rem.dimension, encode_remove_entities(&[rem.entity_id], comp));
                    }
                }
            }
        }

        // 5b. Projectiles (Arrow w/ Punch/Flame/Piercing, Trident w/ Loyalty/Channeling, EnderPearl, WindCharge, WitherSkull)
        if !guard.arrows.is_empty() {
            let mut remove_arrows: Vec<usize> = Vec::new();
            let mut player_hits: Vec<(i32, i32, f32, (f64, f64, f64), ProjectileKind)> = Vec::new();
            let mut mob_hits: Vec<(usize, i32, f32, (f64, f64, f64), ProjectileKind)> = Vec::new();
            let mut pearl_tps: Vec<(i32, Dimension, f64, f64, f64)> = Vec::new();
            let mut wind_bursts: Vec<(Dimension, f64, f64, f64)> = Vec::new();
            let mut skull_blasts: Vec<(Dimension, BlockPos)> = Vec::new();
            let mut loyalty_returns: Vec<(i32, Dimension, ItemStack, f64, f64, f64)> = Vec::new();

            for i in 0..guard.arrows.len() {
                use crate::vanilla::entity_tick::{tick_projectile, HitBox, HitTarget};
                use atomic_world::physics::Aabb;
                let dim = guard.arrows[i].dimension;
                let shooter = guard.arrows[i].shooter_id;
                let mut targets: Vec<HitBox> = Vec::new();
                for p in guard.players.values() {
                    if p.entity_id == shooter || p.dimension != dim || p.vitals.is_dead || p.gamemode == 3 {
                        continue;
                    }
                    let h = match p.pose {
                        5 => 1.5,
                        1 | 3 | 4 => 0.6,
                        2 => 0.2,
                        _ => 1.8,
                    };
                    targets.push(HitBox { target: HitTarget::Player(p.entity_id), bb: Aabb::of_entity(p.x, p.y, p.z, 0.6, h) });
                }
                for (mi, m) in guard.mobs.iter().enumerate() {
                    if m.entity_id == shooter || m.dimension != dim || m.health <= 0.0 {
                        continue;
                    }
                    let s = if m.is_baby { 0.5 } else { 1.0 };
                    let (w, h) = (m.def().width as f64 * s, m.def().height as f64 * s);
                    targets.push(HitBox { target: HitTarget::Mob(mi), bb: Aabb::of_entity(m.x, m.y, m.z, w, h) });
                }
                let step = {
                    let TenantInner { arrows, world, nether_world, end_world, .. } = &mut *guard;
                    let w = match dim {
                        Dimension::Overworld => Some(&*world),
                        Dimension::TheNether => nether_world.as_deref(),
                        Dimension::TheEnd => end_world.as_deref(),
                    };
                    match w {
                        Some(w) => tick_projectile(w, &mut arrows[i], &targets),
                        None => continue,
                    }
                };
                let (kind, dmg, eid) = (guard.arrows[i].kind, guard.arrows[i].damage, guard.arrows[i].entity_id);
                let a = &guard.arrows[i];
                let (nx, ny, nz, vx, vz) = (a.x, a.y, a.z, a.vx, a.vz);
                if step.despawn {
                    remove_arrows.push(i);
                    continue;
                }
                let kb_mul = match kind {
                    ProjectileKind::Arrow { punch, .. } => 0.25 + 0.18 * (punch as f64),
                    _ => 0.25,
                };
                let hit_pos = BlockPos::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);
                let mut remove = false;
                for t in &step.entity_hits {
                    let kb = (vx * kb_mul, 0.28, vz * kb_mul);
                    match kind {
                        ProjectileKind::EnderPearl => {
                            let o = step.old_pos;
                            pearl_tps.push((shooter, dim, o[0], o[1], o[2]));
                        }
                        ProjectileKind::WindCharge => wind_bursts.push((dim, nx, ny, nz)),
                        ProjectileKind::Snowball | ProjectileKind::Egg => {
                            // Snowballs only hurt blazes (3.0); eggs deal 0 damage.
                            if let (ProjectileKind::Snowball, HitTarget::Mob(mi)) = (kind, *t) {
                                if guard.mobs.get(mi).is_some_and(|m| m.def().name == "blaze") {
                                    mob_hits.push((mi, shooter, 3.0, kb, kind));
                                }
                            }
                        }
                        _ => {
                            if matches!(kind, ProjectileKind::WitherSkull { .. }) {
                                skull_blasts.push((dim, hit_pos));
                            }
                            let bonus = match kind {
                                ProjectileKind::Trident { channeling: true, .. } => 5.0,
                                _ => 0.0,
                            };
                            match *t {
                                HitTarget::Player(pid) => player_hits.push((pid, shooter, dmg + bonus, kb, kind)),
                                HitTarget::Mob(mi) => mob_hits.push((mi, shooter, dmg + bonus, kb, kind)),
                            }
                            if let ProjectileKind::Trident { loyalty, item, .. } = kind {
                                if loyalty > 0 {
                                    loyalty_returns.push((shooter, dim, item, nx, ny, nz));
                                }
                            }
                        }
                    }
                    if let ProjectileKind::Arrow { pierce_left, .. } = &mut guard.arrows[i].kind {
                        if *pierce_left > 0 {
                            *pierce_left -= 1;
                            continue;
                        }
                    }
                    remove = true;
                }
                if !remove {
                    if let Some(b) = step.block_hit {
                        match kind {
                            ProjectileKind::EnderPearl => {
                                let o = step.old_pos;
                                pearl_tps.push((shooter, dim, o[0], o[1], o[2]));
                                remove = true;
                            }
                            ProjectileKind::WindCharge => {
                                wind_bursts.push((dim, nx, ny, nz));
                                remove = true;
                            }
                            ProjectileKind::WitherSkull { .. } => {
                                skull_blasts.push((dim, b.pos));
                                remove = true;
                            }
                            ProjectileKind::Snowball | ProjectileKind::Egg => remove = true,
                            ProjectileKind::Trident { loyalty, item, .. } if loyalty > 0 => {
                                loyalty_returns.push((shooter, dim, item, nx, ny, nz));
                                remove = true;
                            }
                            // Arrows and tridents stick in the block.
                            _ => {}
                        }
                    }
                }
                if remove {
                    remove_arrows.push(i);
                } else if step.moved {
                    guard.broadcast_dim(dim, encode_teleport_entity(eid, nx, ny, nz, 0.0, 0.0, false, comp));
                }
            }

            for idx in remove_arrows.into_iter().rev() {
                let a = guard.arrows.remove(idx);
                guard.broadcast_dim(a.dimension, encode_remove_entities(&[a.entity_id], comp));
            }
            // Ender Pearl teleport + exact vanilla 5.0 fall damage!
            for (shooter, dim, px, py, pz) in pearl_tps {
                let tp_ok = if let Some(p) = guard.players.get_mut(&shooter) {
                    if p.dimension == dim && !p.vitals.is_dead {
                        p.x = px;
                        p.y = py;
                        p.z = pz;
                        p.vitals.fall_distance = 0.0;
                        let _ = p.tx.try_send(encode_sync_player_position(9, px, py, pz, p.yaw, p.pitch, comp));
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if tp_ok {
                    self.damage_player_locked(&mut guard, shooter, 5.0, damage_type_id::ENDER_PEARL, None, None);
                }
            }
            // Wind Charge AoE impulse + toggle levers & oak doors within 2 blocks!
            for (dim, wx, wy, wz) in wind_bursts {
                for p in guard.players.values() {
                    if p.dimension != dim || p.vitals.is_dead {
                        continue;
                    }
                    let dx = p.x - wx;
                    let dy = (p.y + 0.9) - wy;
                    let dz = p.z - wz;
                    let d = (dx * dx + dy * dy + dz * dz).sqrt();
                    if d < 4.0 {
                        let s = (1.0 - d / 4.0) * 0.9;
                        let inv = if d > 0.05 { 1.0 / d } else { 0.0 };
                        let _ = p.tx.try_send(encode_set_entity_motion(
                            p.entity_id,
                            dx * inv * s,
                            0.65 * (1.0 - d / 5.0).max(0.25),
                            dz * inv * s,
                            comp,
                        ));
                    }
                }
                for m in &mut guard.mobs {
                    if m.dimension != dim {
                        continue;
                    }
                    let dx = m.x - wx;
                    let dz = m.z - wz;
                    let d = (dx * dx + dz * dz).sqrt();
                    if d < 4.0 {
                        let inv = if d > 0.05 { 1.0 / d } else { 0.0 };
                        m.vx += dx * inv * 0.6;
                        m.vy = 0.55;
                        m.vz += dz * inv * 0.6;
                    }
                }
                let cx = wx.floor() as i32;
                let cy = wy.floor() as i32;
                let cz = wz.floor() as i32;
                for dx in -2..=2 {
                    for dy in -2..=2 {
                        for dz in -2..=2 {
                            let bp = BlockPos::new(cx + dx, cy + dy, cz + dz);
                            let st = guard.world_for(dim).map(|w| w.get_block(bp)).unwrap_or(0);
                            if blocks::is_lever(st) {
                                let ev = guard.world_for_mut(dim).redstone_action(global_tick, interner, |w, cx| {
                                    atomic_world::vredstone::pull_lever(w, cx, bp)
                                });
                                self.broadcast_world_events_locked(&mut guard, dim, ev);
                            } else if blocks::is_oak_door(st) {
                                let next = blocks::set_oak_door_open(st, !blocks::oak_door_open(st), false);
                                if guard.world_for_mut(dim).set_block_raw(bp, next, interner).is_some() {
                                    guard.broadcast_dim(dim, encode_block_update(bp, next as i32, comp));
                                }
                            }
                        }
                    }
                }
            }
            // Wither Skull explosions
            for (dim, bpos) in skull_blasts {
                self.detonate_explosion_locked(&mut guard, dim, bpos, 1.5, global_tick, interner);
            }
            // Loyalty Trident return to shooter
            for (shooter, dim, item, rx, ry, rz) in loyalty_returns {
                let returned = if let Some(p) = guard.players.get_mut(&shooter) {
                    if p.inventory.add_item(item.item_id, 1) == 0 {
                        let sid = p.inventory.next_state_id();
                        let _ = p.tx.try_send(encode_container_set_content(0, sid, &p.inventory.slots, p.inventory.cursor, comp));
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !returned {
                    self.spawn_dropped_item_locked(&mut guard, dim, item, rx, ry, rz);
                }
            }
            for (pid, shooter, dmg, kb, kind) in player_hits {
                let dtype = match kind {
                    ProjectileKind::Trident { .. } => damage_type_id::TRIDENT,
                    ProjectileKind::Snowball | ProjectileKind::Egg | ProjectileKind::EnderPearl => damage_type_id::THROWN,
                    _ => damage_type_id::ARROW,
                };
                let shooter = (shooter >= 0).then_some(shooter);
                self.damage_player_locked(&mut guard, pid, dmg, dtype, shooter, Some(kb));
                if let Some(p) = guard.players.get_mut(&pid) {
                    if matches!(kind, ProjectileKind::Arrow { flame: true, .. }) {
                        p.vitals.fire_ticks = p.vitals.fire_ticks.max(100);
                    }
                    if matches!(kind, ProjectileKind::WitherSkull { .. }) {
                        p.vitals.effects.add(crate::combat::effect_id::WITHER, 1, 200);
                        let _ = p.tx.try_send(encode_update_mob_effect(pid, crate::combat::effect_id::WITHER, 1, 200, 0x06, comp));
                    }
                }
            }
            let mut dead_mobs: Vec<(usize, i32)> = Vec::new();
            for (mi, shooter, dmg, (kx, ky, kz), kind) in mob_hits {
                if let Some(m) = guard.mobs.get_mut(mi) {
                    if m.invulnerable_ticks <= 10 {
                        let mitigated_dmg = crate::combat::apply_armor_reduction(dmg, m.def().armor, 0.0);
                        m.health -= mitigated_dmg;
                        m.invulnerable_ticks = 20;
                        if matches!(kind, ProjectileKind::Arrow { flame: true, .. }) {
                            m.fire_ticks = m.fire_ticks.max(100);
                        }
                        m.on_damaged(Some(shooter), global_tick ^ (m.entity_id as u64));
                        let eid = m.entity_id;
                        let dim = m.dimension;
                        let died = m.health <= 0.0;
                        let boss_bar = if matches!(m.def().name, "ender_dragon" | "wither") {
                            Some((m.uuid, (m.health / m.max_health().max(1.0)).clamp(0.0, 1.0)))
                        } else {
                            None
                        };
                        guard.broadcast_dim(dim, encode_damage_event(eid, damage_type_id::ARROW, Some(shooter), Some(shooter), comp));
                        guard.broadcast_dim(dim, encode_hurt_animation(eid, 0.0, comp));
                        guard.broadcast_dim(dim, encode_set_entity_motion(eid, kx, ky, kz, comp));
                        if let Some((buuid, bfrac)) = boss_bar {
                            if died {
                                guard.broadcast_dim(dim, encode_boss_event_remove(buuid, comp));
                            } else {
                                guard.broadcast_dim(dim, encode_boss_event_health(buuid, bfrac, comp));
                            }
                        }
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
                    let dead_name = dead.def().name;
                    guard.broadcast_dim(dead.dimension, encode_entity_event(dead.entity_id, 3, comp));
                    guard.broadcast_dim(dead.dimension, encode_remove_entities(&[dead.entity_id], comp));
                    let (drops, mut xp) = dead.roll_death_drops(true, 0, global_tick ^ (dead.entity_id as u64));
                    for it in drops {
                        self.spawn_dropped_item_locked(&mut guard, dead.dimension, it, dead.x, dead.y + 0.3, dead.z);
                    }
                    if dead_name == "ender_dragon" {
                        xp = 12_000;
                        let egg_state = atomic_data::default_state_by_name("dragon_egg").unwrap_or(0);
                        let ep_state = atomic_data::default_state_by_name("end_portal").unwrap_or(0);
                        let egg_pos = BlockPos::new(0, 68, 0);
                        if egg_state != 0 && guard.world_for_mut(dead.dimension).set_block_raw(egg_pos, egg_state, interner).is_some() {
                            guard.broadcast_dim(dead.dimension, encode_block_update(egg_pos, egg_state as i32, comp));
                        }
                        if ep_state != 0 {
                            for dx in -1..=1 {
                                for dz in -1..=1 {
                                    let pp = BlockPos::new(dx, 64, dz);
                                    if guard.world_for_mut(dead.dimension).set_block_raw(pp, ep_state, interner).is_some() {
                                        guard.broadcast_dim(dead.dimension, encode_block_update(pp, ep_state as i32, comp));
                                    }
                                }
                            }
                        }
                    } else if dead_name == "wither" {
                        if let Some(ns) = atomic_data::item_id_by_name("nether_star") {
                            self.spawn_dropped_item_locked(&mut guard, dead.dimension, ItemStack::new(ns as i32, 1), dead.x, dead.y + 0.3, dead.z);
                        }
                    }
                    let do_mob_loot = guard.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_MOB_LOOT);
                    if guard.players.contains_key(&shooter) && do_mob_loot && xp > 0 && dead_name != "ender_dragon" {
                        self.award_xp_locked(&mut guard, dead.dimension, (dead.x, dead.y, dead.z), xp);
                    }
                }
            }
        }

        // 5c. AreaEffectClouds (Lingering Potions & Ender Dragon Breath) + Multi-Wave Pillager Raids!
        if !guard.area_clouds.is_empty() {
            let mut expired_clouds: Vec<usize> = Vec::new();
            let mut cloud_hits: Vec<(i32, u8, u8, i32)> = Vec::new();
            for i in 0..guard.area_clouds.len() {
                let (cdim, cx, cy, cz, radius, effect_id, amplifier, effect_duration, expired) = {
                    let c = &mut guard.area_clouds[i];
                    c.ticks_left = c.ticks_left.saturating_sub(1);
                    c.radius = (c.radius - 0.005).max(0.2);
                    (
                        c.dimension,
                        c.x,
                        c.y,
                        c.z,
                        c.radius,
                        c.effect_id,
                        c.amplifier,
                        c.effect_duration,
                        c.ticks_left == 0,
                    )
                };
                if expired {
                    expired_clouds.push(i);
                    continue;
                }
                if global_tick % 5 == 0 {
                    let r2 = radius * radius;
                    for p in guard.players.values() {
                        if p.dimension != cdim || p.vitals.is_dead {
                            continue;
                        }
                        let d2 = (p.x - cx).powi(2) + (p.z - cz).powi(2);
                        if d2 <= r2 && (p.y - cy).abs() <= 2.5 {
                            cloud_hits.push((p.entity_id, effect_id, amplifier, effect_duration));
                        }
                    }
                }
            }
            for idx in expired_clouds.into_iter().rev() {
                let c = guard.area_clouds.remove(idx);
                guard.broadcast_dim(c.dimension, encode_remove_entities(&[c.entity_id], comp));
            }
            for (pid, eff, amp, dur) in cloud_hits {
                if eff == crate::combat::effect_id::INSTANT_DAMAGE {
                    self.damage_player_locked(&mut guard, pid, 3.0 * (amp as f32 + 1.0), damage_type_id::MAGIC, None, None);
                } else if eff == crate::combat::effect_id::INSTANT_HEALTH {
                    if let Some(p) = guard.players.get_mut(&pid) {
                        p.vitals.health = (p.vitals.health + 4.0 * (amp as f32 + 1.0)).min(20.0);
                        let _ = p.tx.try_send(encode_set_health(p.vitals.health, p.vitals.food, p.vitals.saturation, comp));
                    }
                } else if let Some(p) = guard.players.get_mut(&pid) {
                    p.vitals.effects.add(eff, amp, dur);
                    let _ = p.tx.try_send(encode_update_mob_effect(pid, eff, amp, dur, 0x06, comp));
                }
            }
        }

        // Pillager Raid trigger (Bad Omen near a Villager) & Wave Controller (every 20 ticks)
        if global_tick % 20 == 0 {
            let bad_omen_id = atomic_data::STATUS_EFFECTS
                .iter()
                .position(|e| e.name == "bad_omen")
                .map(|i| i as u8)
                .unwrap_or(30);
            let hero_id = atomic_data::STATUS_EFFECTS
                .iter()
                .position(|e| e.name == "hero_of_the_village")
                .map(|i| i as u8)
                .unwrap_or(31);
            if guard.active_raid.is_none() {
                let mut trigger: Option<(i32, Dimension, BlockPos)> = None;
                for p in guard.players.values() {
                    if p.vitals.effects.has(bad_omen_id) {
                        if let Some(v) = guard.mobs.iter().find(|m| {
                            m.dimension == p.dimension
                                && m.def().name == "villager"
                                && (m.x - p.x).powi(2) + (m.z - p.z).powi(2) <= 256.0
                        }) {
                            trigger = Some((p.entity_id, p.dimension, BlockPos::new(v.x.floor() as i32, v.y.floor() as i32, v.z.floor() as i32)));
                            break;
                        }
                    }
                }
                if let Some((pid, rdim, center)) = trigger {
                    if let Some(p) = guard.players.get_mut(&pid) {
                        p.vitals.effects.remove(bad_omen_id);
                        let _ = p.tx.try_send(encode_remove_mob_effect(pid, bad_omen_id, comp));
                    }
                    let ruuid = Uuid::new_v4();
                    guard.broadcast_dim(rdim, encode_boss_event_add(ruuid, "Raid", 1.0, 2, 0, 0x00, comp));
                    guard.active_raid = Some(ActiveRaid {
                        uuid: ruuid,
                        dimension: rdim,
                        center,
                        wave: 0,
                        max_waves: 3,
                        raider_eids: Vec::new(),
                    });
                }
            }
            if let Some(mut raid) = guard.active_raid.take() {
                raid.raider_eids.retain(|eid| guard.mobs.iter().any(|m| m.entity_id == *eid));
                if raid.raider_eids.is_empty() {
                    if raid.wave < raid.max_waves {
                        raid.wave += 1;
                        let count = (raid.wave as usize) + 1;
                        let pillager_id = atomic_data::entity_id_by_name("pillager").unwrap_or(0);
                        let vindicator_id = atomic_data::entity_id_by_name("vindicator").unwrap_or(pillager_id);
                        for k in 0..count {
                            let etype = if k % 2 == 1 { vindicator_id } else { pillager_id };
                            if etype == 0 {
                                continue;
                            }
                            let eid = self.alloc_entity_id();
                            let uuid = Uuid::new_v4();
                            let sx = raid.center.x as f64 + 12.0 + (k as f64) * 1.5;
                            let sz = raid.center.z as f64 + 12.0;
                            let sy = raid.center.y as f64;
                            let mob = WorldMob::new(eid, uuid, etype, raid.dimension, sx, sy, sz);
                            guard.broadcast_dim(raid.dimension, encode_spawn_entity(eid, uuid, mob.entity_type(), sx, sy, sz, 0.0, 0.0, comp));
                            guard.mobs.push(mob);
                            raid.raider_eids.push(eid);
                        }
                        guard.broadcast_dim(raid.dimension, encode_boss_event_health(raid.uuid, 1.0, comp));
                        guard.active_raid = Some(raid);
                    } else {
                        // Raid Victory -> remove boss bar & award Hero of the Village!
                        guard.broadcast_dim(raid.dimension, encode_boss_event_remove(raid.uuid, comp));
                        for p in guard.players.values_mut() {
                            if p.dimension == raid.dimension {
                                p.vitals.effects.add(hero_id, 0, 24000);
                                let _ = p.tx.try_send(encode_update_mob_effect(p.entity_id, hero_id, 0, 24000, 0x06, comp));
                            }
                        }
                    }
                } else {
                    let frac = (raid.raider_eids.len() as f32 / ((raid.wave as f32) + 1.0)).clamp(0.05, 1.0);
                    guard.broadcast_dim(raid.dimension, encode_boss_event_health(raid.uuid, frac, comp));
                    guard.active_raid = Some(raid);
                }
            }
        }

        // 6. Dropped Item Entities: flowing-water current push, auto-pickup by nearby players & 5-min despawn
        if !guard.dropped_items.is_empty() {
            let t0 = Instant::now();
            let mut picked_up: Vec<(usize, i32, i32, Dimension, ItemStack)> = Vec::new();
            let mut despawned: Vec<(usize, i32, Dimension)> = Vec::new();
            let mut item_moves: Vec<(Dimension, Bytes)> = Vec::new();
            for i in 0..guard.dropped_items.len() {
                // Vanilla ItemEntity.tick physics (gravity, drag, collisions, fluid push, bubble columns).
                let cur_dim = guard.dropped_items[i].dimension;
                let moved = {
                    let (dropped, w) = guard.dropped_items_and_world(cur_dim);
                    crate::vanilla::entity_tick::tick_item(w, &mut dropped[i], false)
                };
                if moved {
                    let it = &guard.dropped_items[i];
                    item_moves.push((
                        cur_dim,
                        encode_teleport_entity(it.entity_id, it.x, it.y, it.z, 0.0, 0.0, it.on_ground, comp),
                    ));
                }
                let (it_eid, it_dim, it_x, it_y, it_z, it_item) = {
                    let it = &mut guard.dropped_items[i];
                    it.age_ticks = it.age_ticks.saturating_add(1);
                    if it.age_ticks >= 6000 {
                        despawned.push((i, it.entity_id, it.dimension));
                        continue;
                    }
                    if it.pickup_delay > 0 {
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
            for (dim, pkt) in item_moves {
                guard.broadcast_dim(dim, pkt);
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

        } // end runs_normally (sections 4-6)

        if let Some(done) = guard.tick_rate.sprint_after_run() {
            let _ = done;
            let pkt = encode_ticking_state(guard.tick_rate.tickrate, guard.tick_rate.frozen, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        } // end simulation runs
        let global_tick = outer_global_tick;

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
        let seed = guard.meta.seed;
        let player_breaks = std::mem::take(&mut guard.pending_player_breaks);
        drop(guard);
        for (eid, pos) in player_breaks {
            let act = PlayerActionPacket { status: 255, location: pos, face: 1, sequence: -1 };
            self.handle_dig(eid, &act, self.game_time.load(Ordering::Relaxed), interner);
        }
        // Chunk encoding happens off the tenant lock.
        for (tx, dim, snaps) in chunk_jobs {
            let _ = tx.try_send(encode_chunk_batch_start(comp));
            let count = snaps.len() as i32;
            for (cpos, snap) in &snaps {
                let _ = tx.try_send(encode_chunk_from_snapshot_dim(dim, seed, *cpos, snap, comp, interner, wire_cache));
            }
            let _ = tx.try_send(encode_chunk_batch_finished(count, comp));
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
        let c = (center.x as f64 + 0.5, center.y as f64 + 0.5, center.z as f64 + 0.5);
        self.detonate_explosion_at_locked(guard, dim, c, radius, current_tick, interner);
    }

    /// Explosion at an exact point: block destruction, entity damage and the
    /// `ClientboundExplodePacket` every player in range receives (`ServerLevel.explode`).
    fn detonate_explosion_at_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        c: (f64, f64, f64),
        radius: f32,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let center = BlockPos::new(c.0.floor() as i32, c.1.floor() as i32, c.2.floor() as i32);
        let comp = self.compression;
        let destroyed = guard
            .world_for_mut(dim)
            .apply_explosion(center, radius, current_tick, interner);
        let (_destroyed, ev) = destroyed;
        self.broadcast_world_events_locked(guard, dim, ev);
        // ServerExplosion.isSmall(): radius < 2 -> small particle, else emitter
        let particle = if radius < 2.0 { 22 } else { 21 };
        const GENERIC_EXPLODE_SOUND: i32 = 615;
        let pkt = encode_explode(c, None, particle, GENERIC_EXPLODE_SOUND, comp);
        for p in guard.players.values() {
            if p.dimension == dim && (p.x - c.0).powi(2) + (p.y - c.1).powi(2) + (p.z - c.2).powi(2) < 4096.0 {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        // Blast damage & knockback to players within 2 * radius
        let (cx, cy, cz) = c;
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

/// `SoundSource` ordinals.
pub(crate) const SOUND_BLOCKS: i32 = 4;

/// `Projectile.shootFromRotation(shooter, xRot, yRot, 0, velocity, inaccuracy)` motion (without
/// the shooter's known movement), with the vanilla triangular spread.
pub(crate) fn shoot_from_rotation(yaw: f32, pitch: f32, velocity: f32, inaccuracy: f32, seed: u64) -> [f64; 3] {
    let r = std::f32::consts::PI / 180.0;
    let x = (-(yaw * r).sin() * (pitch * r).cos()) as f64;
    let y = (-(pitch * r).sin()) as f64;
    let z = ((yaw * r).cos() * (pitch * r).cos()) as f64;
    let len = (x * x + y * y + z * z).sqrt();
    let spread = 0.0172275 * inaccuracy as f64;
    let tri = |k: u64| spread * (rnd_unit(seed ^ k) - rnd_unit(seed ^ (k << 8)));
    let v = velocity as f64;
    [(x / len + tri(1)) * v, (y / len + tri(2)) * v, (z / len + tri(3)) * v]
}

/// Deterministic uniform [0, 1) from a seed (splitmix64).
pub(crate) fn rnd_unit(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// Rain at an open-sky position makes the entity wet (`isInWaterOrRain`).
fn guard_raining_at(rain: f64) -> bool {
    rain > 0.0
}

/// `BlockState.getDestroyProgress(player)`: `Player.getDestroySpeed / hardness / (30 | 100)`.
pub(crate) fn player_destroy_progress(g: &TenantInner, p: &ConnectedPlayer, state: u16) -> f32 {
    let hardness = atomic_data::block_def_for_state(state).hardness;
    if hardness < 0.0 {
        return 0.0;
    }
    if hardness == 0.0 {
        return 1.0;
    }
    let held = p.inventory.hotbar_slot(p.held_slot);
    let (mut f, _right, harvest) = atomic_data::tool_destroy_speed(state, held.item_id.max(0) as u16);
    if f > 1.0 {
        let e = held.enchant_level_by_name("efficiency") as f32;
        if e > 0.0 {
            f += e * e + 1.0;
        }
    }
    let haste = p.vitals.haste_level();
    if haste > 0 {
        f *= 1.0 + haste as f32 * 0.2;
    }
    let fatigue = p.vitals.effects.level(crate::combat::effect_id::MINING_FATIGUE);
    if fatigue > 0 {
        f *= match fatigue - 1 {
            0 => 0.3,
            1 => 0.09,
            2 => 0.0027,
            _ => 8.1e-4,
        };
    }
    let eye = BlockPos::new(p.x.floor() as i32, (p.y + 1.62).floor() as i32, p.z.floor() as i32);
    if g.world_for(p.dimension).is_some_and(|w| blocks::is_water_or_waterlogged(w.get_block(eye))) {
        f *= 0.2;
    }
    if !p.on_ground {
        f *= 0.2;
    }
    f / hardness / if harvest { 30.0 } else { 100.0 }
}

/// Effective `Mob.removeWhenFarAway` per entity class (state the server does not track yet,
/// such as bucket origin, taming or jockeys, takes the freshly-summoned default).
fn remove_when_far_away(m: &WorldMob) -> bool {
    let named = m.ext.as_ref().is_some_and(|x| x.custom_name.is_some());
    match m.def().name {
        // Animal subclasses
        "armadillo" | "bee" | "camel" | "cow" | "donkey" | "fox" | "frog" | "happy_ghast" | "goat" | "horse"
        | "llama" | "mooshroom" | "mule" | "panda" | "parrot" | "pig" | "polar_bear" | "rabbit" | "sheep"
        | "skeleton_horse" | "sniffer" | "strider" | "trader_llama" | "turtle" | "wolf" | "zombie_horse" => false,
        // AbstractGolem, Allay, Villager, WanderingTrader, Warden
        "iron_golem" | "shulker" | "snow_golem" | "allay" | "villager" | "wandering_trader" | "warden" => false,
        // AbstractFish / Axolotl: !fromBucket && !hasCustomName
        "cod" | "pufferfish" | "salmon" | "tadpole" | "tropical_fish" | "axolotl" => !named,
        // Cat / Ocelot: untamed and tickCount > 2400 (age not tracked: treated as young)
        "cat" | "ocelot" => false,
        // Chicken: only chicken jockeys
        "chicken" => false,
        _ => true,
    }
}

/// Mutable item slots of a container block entity (None for non-containers).
fn container_slots_mut(be: &mut BlockEntityState) -> Option<&mut [ItemStack]> {
    match be {
        BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c) => Some(&mut c.slots[..]),
        BlockEntityState::Hopper(h) => Some(&mut h.slots[..]),
        BlockEntityState::Dispenser(d) => Some(&mut d.slots[..]),
        BlockEntityState::BrewingStand(b) => Some(&mut b.slots[..]),
        _ => None,
    }
}

/// `HopperBlockEntity.isFullContainer` for the slots reachable through `face`.
fn container_full(be: &BlockEntityState, face: &str) -> bool {
    let mut c = be.clone();
    match &mut c {
        BlockEntityState::Furnace(f) => {
            let s = if face == "up" { f.input } else { f.fuel };
            !s.is_empty() && s.count >= s.max_stack_size()
        }
        other => container_slots_mut(other).is_none_or(|sl| sl.iter().all(|s| !s.is_empty() && s.count >= s.max_stack_size())),
    }
}

/// `HopperBlockEntity.addItem` of a single item into a container through `face`.
fn container_add_one(be: &mut BlockEntityState, one: ItemStack, face: &str) -> bool {
    match be {
        BlockEntityState::Furnace(f) => {
            // AbstractFurnaceBlockEntity.getSlotsForFace: UP -> input, sides -> fuel
            let is_fuel = atomic_data::item_def(one.item_id.max(0) as u16).fuel_ticks > 0 || one.item_id == items::BUCKET;
            let slot = if face == "up" {
                &mut f.input
            } else if is_fuel {
                &mut f.fuel
            } else {
                return false;
            };
            if slot.is_empty() {
                *slot = one;
                true
            } else if slot.can_stack_with(&one) && slot.count < slot.max_stack_size() {
                slot.count += 1;
                true
            } else {
                false
            }
        }
        BlockEntityState::ShulkerBox(_) if items::item_name(one.item_id).ends_with("shulker_box") => false,
        other => match container_slots_mut(other) {
            Some(sl) => hopper_add_one(sl, one),
            None => false,
        },
    }
}

/// `tryMoveInItem` over slots in order: first slot that is empty or can merge.
fn hopper_add_one(slots: &mut [ItemStack], one: ItemStack) -> bool {
    for s in slots.iter_mut() {
        if s.is_empty() {
            *s = one;
            return true;
        }
        if s.can_stack_with(&one) && s.count < s.max_stack_size() {
            s.count += 1;
            return true;
        }
    }
    false
}

/// Slots a hopper below may extract from (`getSlots(container, DOWN)`).
fn extract_slots_down(be: &BlockEntityState) -> Option<Vec<usize>> {
    Some(match be {
        BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c) => (0..c.slots.len()).collect(),
        BlockEntityState::Hopper(h) => (0..h.slots.len()).collect(),
        BlockEntityState::Dispenser(d) => (0..d.slots.len()).collect(),
        BlockEntityState::BrewingStand(_) => vec![0, 1, 2, 3],
        _ => return None,
    })
}

/// `canTakeItemThroughFace(slot, stack, DOWN)` rules of worldly containers.
fn can_take_down(be: &BlockEntityState, slot: usize, item: ItemStack) -> bool {
    match be {
        BlockEntityState::BrewingStand(_) => slot != 3 || items::item_name(item.item_id) == "glass_bottle",
        _ => true,
    }
}

/// `Level.updateSkyBrightness` skyDarken and `getTimeOfDay(1.0)` (celestial angle, 0..1).
pub(crate) fn sky_darken_and_angle(g: &TenantInner) -> (i32, f64) {
    let day = g.meta.time_of_day.rem_euclid(24_000) as f64;
    let d = (day / 24000.0 - 0.25).rem_euclid(1.0);
    let celestial = (d * 2.0 + (0.5 - (d * std::f64::consts::PI).cos() / 2.0)) / 3.0;
    let rain = if g.raining { 1.0 } else { 0.0 };
    let thunder = if g.thundering { 1.0 } else { 0.0 };
    let d2 = 0.5 + 2.0 * ((celestial * std::f64::consts::TAU).cos()).clamp(-0.25, 0.25);
    let sky_darken = ((1.0 - d2 * (1.0 - rain * 5.0 / 16.0) * (1.0 - thunder * 5.0 / 16.0)) * 11.0) as i32;
    (sky_darken, celestial)
}

//! Multi-Tenant Serverless Hypervisor:
//! - Single TCP listener with Minecraft Handshake `server_address` SNI routing
//! - Shared immutable runtime & pre-encoded protocol assets
//! - Frozen <-> Hot lifecycle with sub-millisecond Wake-on-Join & instant zero-idle hibernation
//! - Unified 20 TPS Epoch Tick Wheel across fixed OS thread pool

use crate::files;
use crate::panel::{
    self, AccessLists, AuditEvent, BackupSummary, ConsoleLine, ScheduleTask, TenantSettings,
};
use crate::survival_persist;
use crate::tenant::{SubsystemTimings, TenantDetail, TenantRuntime, TenantSummary};
use atomic_protocol::crypto::ServerKeypair;
use atomic_protocol::packets::encode_play_disconnect;
use atomic_protocol::shared::SharedProtocolAssets;
use atomic_protocol::types::BlockPos;
use atomic_storage::{AtomicStore, PersistedPlayerState, PersistedTenantMeta};
use atomic_world::overlay::SharedChunkWireCache;
use atomic_world::section::SectionInterner;
use dashmap::DashMap;
use rayon::prelude::*;
use rustc_hash::FxBuildHasher;
use serde::Serialize;
use std::path::PathBuf;
use atomic_world::source::LevelType;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct HypervisorConfig {
    pub bind_addr: String,
    pub data_dir: PathBuf,
    pub storage_shards: usize,
    pub max_view_distance: i32,
    pub default_gamemode: u8,
    pub default_max_players: u16,
    pub compression_threshold: Option<usize>,
    pub hibernate_grace_ticks: u64,
    pub wire_cache_entries: usize,
    pub tick_threads: usize,
    pub chunk_threads: usize,
    pub spawn_ambient_mobs: bool,
    /// Enable Mojang online-mode RSA-1024 + AES-128-CFB8 authentication globally.
    pub online_mode: bool,
    /// Session server base URL (defaults to official Mojang sessionserver; overridable for differential tests).
    pub session_server_url: String,
    /// Optional template seed mode: if `Some(seed)`, newly auto-created tenants share a base seed
    /// (demonstrating maximal cross-tenant template CoW deduplication); if `None`, each tenant gets
    /// a unique deterministic seed derived from its hostname!
    pub shared_template_seed: Option<u64>,
    /// `level-type` of newly created tenants.
    pub level_type: LevelType,
}

impl Default for HypervisorConfig {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:25565".into(),
            data_dir: PathBuf::from("./atomic_data"),
            storage_shards: 16,
            max_view_distance: 6,
            default_gamemode: 0,
            default_max_players: 20,
            compression_threshold: Some(256),
            hibernate_grace_ticks: 20, // 1 second grace after last player leaves
            wire_cache_entries: 4096,
            tick_threads: 2,
            chunk_threads: 2,
            spawn_ambient_mobs: true,
            online_mode: false,
            session_server_url: "https://sessionserver.mojang.com".into(),
            shared_template_seed: None,
            level_type: LevelType::Normal,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HypervisorMetrics {
    pub active_tenants: usize,
    pub total_known_tenants: usize,
    pub online_players: usize,
    pub global_tick: u64,
    pub avg_mspt: f64,
    pub max_mspt: f64,
    pub effective_tps: f64,
    pub total_wakes: u64,
    pub avg_wake_latency_us: f64,
    pub total_hibernations: u64,
    pub section_intern_hits: u64,
    pub section_intern_misses: u64,
    pub section_resident_unique: usize,
    pub section_bytes_deduped: u64,
    pub wire_cache_hits: u64,
    pub wire_cache_misses: u64,
    pub wire_cache_entries: usize,
    pub storage_disk_bytes: u64,
    pub shared_protocol_bytes: usize,
    pub est_active_tenant_ram_bytes: usize,
    pub uptime_secs: u64,
    pub mc_version: &'static str,
    pub protocol_version: i32,
    pub bind_addr: String,
    pub online_mode: bool,
    // Per-subsystem average CPU cost per tick (microseconds)
    pub sub_fluids_us: f64,
    pub sub_redstone_us: f64,
    pub sub_furnaces_us: f64,
    pub sub_vitals_us: f64,
    pub sub_mob_ai_us: f64,
    pub sub_items_us: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantListPage {
    pub total_known: usize,
    pub active_total: usize,
    pub frozen_total: usize,
    pub items: Vec<TenantSummary>,
}

pub struct Hypervisor {
    pub config: HypervisorConfig,
    pub started_at: Instant,
    pub store: Arc<AtomicStore>,
    pub protocol_assets: Arc<SharedProtocolAssets>,
    pub interner: Arc<SectionInterner>,
    pub wire_cache: Arc<SharedChunkWireCache>,
    pub active_tenants: DashMap<u64, Arc<TenantRuntime>, FxBuildHasher>,
    /// Custom SNI domain alias router: alias_host -> primary_tenant_host
    pub aliases: DashMap<String, String, FxBuildHasher>,
    /// Dedicated high-priority pool strictly for 20 TPS simulation ticks (NEVER blocked by chunk gen!).
    pub tick_pool: rayon::ThreadPool,
    /// Separate pool strictly for chunk generation & Zlib compression.
    pub chunk_pool: rayon::ThreadPool,
    /// Backpressure semaphore limiting in-flight background outer-ring batches so Phase-1 core joins stay <5ms!
    pub outer_ring_sem: Arc<tokio::sync::Semaphore>,
    /// Number of connections currently in Phase-1 (wake + 3x3 core chunk streaming).
    /// While > 0, Phase-2 background outer-ring tasks yield so `chunk_pool` gives 100% priority to joining players!
    pub phase1_inflight: std::sync::atomic::AtomicUsize,
    /// Globally shared 1024-bit RSA keypair for online-mode authentication (lazy -> 0 ms boot in offline mode).
    pub rsa_keypair: OnceLock<Arc<ServerKeypair>>,
    /// Shared HTTP client for Mojang sessionserver verification.
    pub http_client: reqwest::Client,

    // Telemetry
    pub global_tick: AtomicU64,
    pub total_wakes: AtomicU64,
    pub total_wake_ns: AtomicU64,
    pub total_hibernations: AtomicU64,
    pub recent_tick_ns_sum: AtomicU64,
    pub recent_tick_count: AtomicU64,
    pub max_tick_ns: AtomicU64,
    // Per-subsystem nanosecond accumulators (rolling 200-tick window)
    pub sub_fluids_ns: AtomicU64,
    pub sub_redstone_ns: AtomicU64,
    pub sub_furnaces_ns: AtomicU64,
    pub sub_vitals_ns: AtomicU64,
    pub sub_mob_ai_ns: AtomicU64,
    pub sub_items_ns: AtomicU64,
}

/// See [`Hypervisor::wake_for_join`].
pub struct JoinGuard(Arc<TenantRuntime>);

impl Drop for JoinGuard {
    fn drop(&mut self) {
        self.0.joining.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Hypervisor {
    pub fn new(config: HypervisorConfig) -> Result<Arc<Self>, atomic_storage::StorageError> {
        let store = Arc::new(AtomicStore::open(&config.data_dir, config.storage_shards)?);
        crate::vanilla::components::install();
        let protocol_assets = Arc::new(SharedProtocolAssets::build(config.compression_threshold));
        let interner = Arc::new(SectionInterner::new());
        let wire_cache = Arc::new(SharedChunkWireCache::new(config.wire_cache_entries));
        let tick_pool = rayon::ThreadPoolBuilder::new()
            .num_threads(config.tick_threads.max(1))
            .thread_name(|i| format!("atomic-tick-{i}"))
            .build()
            .expect("failed to build rayon tick pool");
        let chunk_pool = rayon::ThreadPoolBuilder::new()
            .num_threads(config.chunk_threads.max(1))
            .thread_name(|i| format!("atomic-chunk-{i}"))
            .build()
            .expect("failed to build rayon chunk pool");
        let outer_ring_sem = Arc::new(tokio::sync::Semaphore::new(
            (config.chunk_threads / 2).max(1),
        ));
        let aliases = DashMap::with_capacity_and_hasher(64, FxBuildHasher);
        for (alias, target) in panel::load_aliases(&config.data_dir).entries {
            aliases.insert(alias, target);
        }

        let rsa_keypair = OnceLock::new();
        if config.online_mode {
            if let Ok(kp) = ServerKeypair::generate() {
                let _ = rsa_keypair.set(Arc::new(kp));
            }
        }
        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .expect("failed to build reqwest client");

        Ok(Arc::new(Self {
            config,
            started_at: Instant::now(),
            store,
            protocol_assets,
            interner,
            wire_cache,
            active_tenants: DashMap::with_capacity_and_hasher(1024, FxBuildHasher),
            aliases,
            tick_pool,
            chunk_pool,
            outer_ring_sem,
            phase1_inflight: std::sync::atomic::AtomicUsize::new(0),
            rsa_keypair,
            http_client,
            global_tick: AtomicU64::new(0),
            total_wakes: AtomicU64::new(0),
            total_wake_ns: AtomicU64::new(0),
            total_hibernations: AtomicU64::new(0),
            recent_tick_ns_sum: AtomicU64::new(0),
            recent_tick_count: AtomicU64::new(0),
            max_tick_ns: AtomicU64::new(0),
            sub_fluids_ns: AtomicU64::new(0),
            sub_redstone_ns: AtomicU64::new(0),
            sub_furnaces_ns: AtomicU64::new(0),
            sub_vitals_ns: AtomicU64::new(0),
            sub_mob_ai_ns: AtomicU64::new(0),
            sub_items_ns: AtomicU64::new(0),
        }))
    }

    pub fn shared_keypair(&self) -> Arc<ServerKeypair> {
        Arc::clone(
            self.rsa_keypair
                .get_or_init(|| Arc::new(ServerKeypair::generate().expect("rsa keygen"))),
        )
    }

    pub fn is_online_mode_for_host(&self, raw_host: &str) -> bool {
        if self.config.online_mode {
            return true;
        }
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        if let Some(active) = self.active_tenants.get(&h) {
            return active.inner.lock().settings.online_mode;
        }
        panel::load_settings(&self.config.data_dir, &host).online_mode
    }

    pub fn normalize_host(raw: &str) -> String {
        let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
        if trimmed.is_empty() {
            "default.atomic.local".into()
        } else {
            trimmed
        }
    }

    /// Resolve a raw SNI hostname through custom domain aliases to its canonical tenant host.
    pub fn resolve_host(&self, raw: &str) -> String {
        let norm = Self::normalize_host(raw);
        if let Some(mapped) = self.aliases.get(&norm) {
            return mapped.value().clone();
        }
        norm
    }

    /// Answer Minecraft Server List Ping (`Status`) WITHOUT waking a frozen tenant!
    pub fn status_for_host(&self, raw_host: &str) -> (String, usize, usize) {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);

        if let Some(active) = self.active_tenants.get(&h) {
            let guard = active.inner.lock();
            return (
                guard.meta.motd.clone(),
                guard.players.len(),
                guard.meta.max_players as usize,
            );
        }

        // Frozen tenant: read ONLY metadata record from WAL without loading chunks or activating!
        if let Ok(Some(meta)) = self.store.load_tenant_meta_only(h) {
            return (meta.motd, 0, meta.max_players as usize);
        }

        // Unprovisioned virtual host (will auto-provision on first join!)
        (
            format!("AtomicMC Serverless World [{host}] (Sleeping - instant wake on join)"),
            0,
            self.config.default_max_players as usize,
        )
    }

    /// Wake a frozen tenant (or auto-provision a new isolated world) in sub-millisecond latency!
    pub fn wake_or_get_tenant(&self, raw_host: &str) -> Arc<TenantRuntime> {
        self.wake(raw_host, 0)
    }

    /// Wake a world for somebody who is about to join: until the guard is gone it stays awake,
    /// however long its terrain takes.
    pub fn wake_for_join(&self, raw_host: &str) -> (Arc<TenantRuntime>, JoinGuard) {
        let t = self.wake(raw_host, 1);
        (t.clone(), JoinGuard(t))
    }

    fn wake(&self, raw_host: &str, joins: usize) -> Arc<TenantRuntime> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);

        if let Some(existing) = self.active_tenants.get(&h) {
            existing.joining.fetch_add(joins, Ordering::Relaxed);
            return Arc::clone(existing.value());
        }

        let t0 = Instant::now();
        let snap = self.store.load_tenant(h).unwrap_or_default();
        let (meta, is_new) = match snap.meta {
            Some(m) => (m, false),
            None => {
                let seed = self.config.shared_template_seed.unwrap_or(h);
                let m = PersistedTenantMeta {
                    host: host.clone(),
                    seed,
                    gamemode: self.config.default_gamemode,
                    max_players: self.config.default_max_players,
                    world_age: 0,
                    time_of_day: 1000,
                    motd: format!("AtomicMC Tenant [{host}]"),
                    level_type: self.config.level_type as u8,
                };
                (m, true)
            }
        };

        if is_new {
            let _ = self.store.save_tenant_meta(h, &meta);
        }

        let cur_tick = self.global_tick.load(Ordering::Relaxed);
        let (settings, access, survival_save) = if is_new {
            // Lists somebody put there beforehand count from the start.
            (TenantSettings::default(), panel::load_access_lists(&self.config.data_dir, &host), None)
        } else {
            (
                panel::load_settings(&self.config.data_dir, &host),
                panel::load_access_lists(&self.config.data_dir, &host),
                survival_persist::load_survival_state(&self.config.data_dir, &host),
            )
        };
        let runtime = TenantRuntime::new(
            h,
            meta,
            settings,
            access,
            &snap.block_deltas,
            snap.players,
            survival_save,
            self.config.compression_threshold,
            cur_tick,
            self.config.spawn_ambient_mobs,
            Arc::clone(&self.interner),
            Arc::clone(&self.protocol_assets),
        );

        // Race-safe insertion: if another player simultaneously woke the same tenant, reuse winner
        let chosen = {
            let e = self.active_tenants.entry(h).or_insert_with(|| Arc::clone(&runtime));
            // Counted while the entry is locked: nobody can put it to sleep in between.
            e.joining.fetch_add(joins, Ordering::Relaxed);
            e.value().clone()
        };

        let elapsed_ns = t0.elapsed().as_nanos() as u64;
        self.total_wakes.fetch_add(1, Ordering::Relaxed);
        self.total_wake_ns.fetch_add(elapsed_ns, Ordering::Relaxed);

        chosen
    }

    /// Bulk-provision `count` independent persistent Minecraft worlds directly into Frozen storage!
    pub fn provision_dormant_tenants(&self, prefix: &str, count: usize) -> Result<usize, atomic_storage::StorageError> {
        let mut batch = Vec::with_capacity(count.min(10_000));
        let mut total = 0;
        for i in 0..count {
            let host = format!("{prefix}{i:06}.atomic.local");
            let h = AtomicStore::tenant_hash(&host);
            let seed = self.config.shared_template_seed.unwrap_or(h);
            let meta = PersistedTenantMeta {
                host: host.clone(),
                seed,
                gamemode: self.config.default_gamemode,
                max_players: self.config.default_max_players,
                world_age: 0,
                time_of_day: 1000,
                motd: format!("AtomicMC #{i}"),
                level_type: self.config.level_type as u8,
            };
            batch.push((h, meta));
            if batch.len() >= 10_000 {
                self.store.bulk_provision_tenants(&batch)?;
                total += batch.len();
                batch.clear();
            }
        }
        if !batch.is_empty() {
            self.store.bulk_provision_tenants(&batch)?;
            total += batch.len();
        }
        Ok(total)
    }

    /// Execute ONE global 20 TPS tick across ONLY currently active (Hot) tenants!
    /// Frozen tenants cost literally 0 CPU cycles.
    pub fn tick_all_active(&self) {
        let tick = self.global_tick.fetch_add(1, Ordering::Relaxed) + 1;

        if tick % 40 == 0 {
            atomic_world::source::trim_idle();
        }
        if self.active_tenants.is_empty() {
            // ZERO CPU WHEN NO TENANTS ARE ACTIVE!
            return;
        }

        let t0 = Instant::now();
        let active_list: Vec<Arc<TenantRuntime>> = self
            .active_tenants
            .iter()
            .map(|e| Arc::clone(e.value()))
            .collect();

        let grace = self.config.hibernate_grace_ticks;
        let interner = &self.interner;

        let results: Vec<(u64, String, crate::tenant::TenantTickResult)> =
            if active_list.len() >= 32 {
                self.tick_pool.install(|| {
                    active_list
                        .par_iter()
                        .map(|t| (t.tenant_hash, t.host.clone(), t.tick(tick, grace, interner, &self.wire_cache)))
                        .collect()
                })
            } else {
                active_list
                    .iter()
                    .map(|t| (t.tenant_hash, t.host.clone(), t.tick(tick, grace, interner, &self.wire_cache)))
                    .collect()
            };

        let mut tick_sub = SubsystemTimings::default();
        for (h, host, res) in results {
            tick_sub.fluids_ns += res.timings.fluids_ns;
            tick_sub.redstone_ns += res.timings.redstone_ns;
            tick_sub.furnaces_ns += res.timings.furnaces_ns;
            tick_sub.vitals_ns += res.timings.vitals_ns;
            tick_sub.mob_ai_ns += res.timings.mob_ai_ns;
            tick_sub.items_ns += res.timings.items_ns;

            if !res.dirty_deltas.is_empty() {
                let _ = self.store.append_block_deltas(h, &res.dirty_deltas);
            }
            if let Some(m) = res.meta_snapshot {
                let _ = self.store.save_tenant_meta(h, &m);
            }
            if let Some((settings, lists)) = res.access {
                let _ = crate::panel::save_settings(&self.config.data_dir, &host, &settings);
                let _ = crate::panel::save_access_lists(&self.config.data_dir, &host, &lists);
            }
            if let Some(sv) = res.survival_save {
                let _ = survival_persist::save_survival_state(&self.config.data_dir, &host, &sv);
            }
            if res.should_hibernate {
                let removed = self
                    .active_tenants
                    .remove_if(&h, |_, t| t.online_players() == 0 && t.joining.load(Ordering::Relaxed) == 0);
                if removed.is_some() {
                    self.total_hibernations.fetch_add(1, Ordering::Relaxed);
                }
            }
        }

        let dt_ns = t0.elapsed().as_nanos() as u64;
        self.recent_tick_ns_sum.fetch_add(dt_ns, Ordering::Relaxed);
        self.sub_fluids_ns.fetch_add(tick_sub.fluids_ns, Ordering::Relaxed);
        self.sub_redstone_ns.fetch_add(tick_sub.redstone_ns, Ordering::Relaxed);
        self.sub_furnaces_ns.fetch_add(tick_sub.furnaces_ns, Ordering::Relaxed);
        self.sub_vitals_ns.fetch_add(tick_sub.vitals_ns, Ordering::Relaxed);
        self.sub_mob_ai_ns.fetch_add(tick_sub.mob_ai_ns, Ordering::Relaxed);
        self.sub_items_ns.fetch_add(tick_sub.items_ns, Ordering::Relaxed);

        let cnt = self.recent_tick_count.fetch_add(1, Ordering::Relaxed) + 1;
        let prev_max = self.max_tick_ns.load(Ordering::Relaxed);
        if dt_ns > prev_max {
            self.max_tick_ns.store(dt_ns, Ordering::Relaxed);
        }
        if cnt >= 200 {
            self.recent_tick_ns_sum.store(dt_ns, Ordering::Relaxed);
            self.sub_fluids_ns.store(tick_sub.fluids_ns, Ordering::Relaxed);
            self.sub_redstone_ns.store(tick_sub.redstone_ns, Ordering::Relaxed);
            self.sub_furnaces_ns.store(tick_sub.furnaces_ns, Ordering::Relaxed);
            self.sub_vitals_ns.store(tick_sub.vitals_ns, Ordering::Relaxed);
            self.sub_mob_ai_ns.store(tick_sub.mob_ai_ns, Ordering::Relaxed);
            self.sub_items_ns.store(tick_sub.items_ns, Ordering::Relaxed);
            self.recent_tick_count.store(1, Ordering::Relaxed);
            self.max_tick_ns.store(dt_ns, Ordering::Relaxed);
        }
    }

    /// Flush all active tenants to disk cleanly (used on shutdown).
    pub fn flush_all_active(&self) {
        for entry in self.active_tenants.iter() {
            let t = entry.value();
            let mut guard = t.inner.lock();
            let deltas = guard.world.take_dirty_deltas();
            if !deltas.is_empty() {
                let _ = self.store.append_block_deltas(t.tenant_hash, &deltas);
            }
            let _ = self.store.save_tenant_meta(t.tenant_hash, &guard.meta);
            for p in guard.players.values() {
                let _ = self.store.save_player_state(
                    t.tenant_hash,
                    &atomic_storage::PersistedPlayerState {
                        uuid: p.uuid,
                        x: p.x,
                        y: p.y,
                        z: p.z,
                        yaw: p.yaw,
                        pitch: p.pitch,
                        held_slot: p.held_slot,
                        gamemode: p.gamemode,
                    },
                );
            }
            // Survival state (inventories, vitals, block entities, nether/end deltas) too.
            let sv = guard.build_survival_save();
            guard.survival_dirty = false;
            let _ = survival_persist::save_survival_state(&self.config.data_dir, &t.host, &sv);
        }
        let _ = self.store.flush_all();
    }

    /// Vanilla `save-all`: flush every active tenant and export it as an Anvil server directory
    /// under `<data-dir>/tenants/<host>/` (`world/`, `world_nether/DIM-1/`, `world_the_end/DIM1/`).
    pub fn save_all_vanilla(&self) -> usize {
        self.flush_all_active();
        let mut files = 0;
        for entry in self.active_tenants.iter() {
            let t = entry.value();
            let root = std::path::Path::new(&self.config.data_dir).join("tenants").join(&t.host);
            match t.export_anvil(&root) {
                Ok(n) => files += n,
                Err(e) => tracing::warn!("anvil export failed for {}: {e}", t.host),
            }
        }
        files
    }

    pub fn metrics(&self) -> HypervisorMetrics {
        let mut online_players = 0usize;
        let mut est_ram = 0usize;
        for e in self.active_tenants.iter() {
            let t = e.value();
            online_players += t.online_players();
            est_ram += t.estimated_ram_bytes();
        }
        let cnt = self.recent_tick_count.load(Ordering::Relaxed).max(1);
        let avg_mspt = (self.recent_tick_ns_sum.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000_000.0;
        let max_mspt = self.max_tick_ns.load(Ordering::Relaxed) as f64 / 1_000_000.0;
        let effective_tps = if avg_mspt <= 50.0 {
            20.0
        } else {
            (1000.0 / avg_mspt).min(20.0)
        };
        let wakes = self.total_wakes.load(Ordering::Relaxed);
        let avg_wake_us = if wakes > 0 {
            (self.total_wake_ns.load(Ordering::Relaxed) as f64 / wakes as f64) / 1_000.0
        } else {
            0.0
        };

        HypervisorMetrics {
            active_tenants: self.active_tenants.len(),
            total_known_tenants: self.store.known_tenant_count(),
            online_players,
            global_tick: self.global_tick.load(Ordering::Relaxed),
            avg_mspt: (avg_mspt * 1000.0).round() / 1000.0,
            max_mspt: (max_mspt * 1000.0).round() / 1000.0,
            effective_tps: (effective_tps * 100.0).round() / 100.0,
            total_wakes: wakes,
            avg_wake_latency_us: (avg_wake_us * 100.0).round() / 100.0,
            total_hibernations: self.total_hibernations.load(Ordering::Relaxed),
            section_intern_hits: self.interner.hits.load(Ordering::Relaxed),
            section_intern_misses: self.interner.misses.load(Ordering::Relaxed),
            section_resident_unique: self.interner.resident_unique_sections(),
            section_bytes_deduped: self.interner.bytes_deduped.load(Ordering::Relaxed),
            wire_cache_hits: self.wire_cache.hits.load(Ordering::Relaxed),
            wire_cache_misses: self.wire_cache.misses.load(Ordering::Relaxed),
            wire_cache_entries: self.wire_cache.len(),
            storage_disk_bytes: self.store.total_disk_bytes(),
            shared_protocol_bytes: self.protocol_assets.total_shared_bytes(),
            est_active_tenant_ram_bytes: est_ram,
            uptime_secs: self.started_at.elapsed().as_secs(),
            mc_version: atomic_protocol::MC_VERSION,
            protocol_version: atomic_protocol::PROTOCOL_VERSION,
            bind_addr: self.config.bind_addr.clone(),
            online_mode: self.config.online_mode,
            sub_fluids_us: ((self.sub_fluids_ns.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000.0 * 100.0).round() / 100.0,
            sub_redstone_us: ((self.sub_redstone_ns.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000.0 * 100.0).round() / 100.0,
            sub_furnaces_us: ((self.sub_furnaces_ns.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000.0 * 100.0).round() / 100.0,
            sub_vitals_us: ((self.sub_vitals_ns.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000.0 * 100.0).round() / 100.0,
            sub_mob_ai_us: ((self.sub_mob_ai_ns.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000.0 * 100.0).round() / 100.0,
            sub_items_us: ((self.sub_items_ns.load(Ordering::Relaxed) as f64 / cnt as f64) / 1_000.0 * 100.0).round() / 100.0,
        }
    }

    // ======================== CONTROL PLANE API ========================

    /// Create or upsert a persistent tenant, optionally waking it immediately.
    pub fn create_tenant(
        &self,
        raw_host: &str,
        seed: Option<u64>,
        gamemode: Option<u8>,
        max_players: Option<u16>,
        motd: Option<String>,
        wake_now: bool,
    ) -> Result<TenantSummary, atomic_storage::StorageError> {
        let host = Self::normalize_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let chosen_seed = seed
            .or(self.config.shared_template_seed)
            .unwrap_or(h);
        let meta = PersistedTenantMeta {
            host: host.clone(),
            seed: chosen_seed,
            gamemode: gamemode.unwrap_or(self.config.default_gamemode),
            max_players: max_players.unwrap_or(self.config.default_max_players),
            world_age: 0,
            time_of_day: 1000,
            motd: motd.unwrap_or_else(|| format!("AtomicMC [{host}]")),
            level_type: self.config.level_type as u8,
        };
        self.store.save_tenant_meta(h, &meta)?;
        self.store.flush_all()?;

        if wake_now {
            let rt = self.wake_or_get_tenant(&host);
            rt.pinned_hot.store(true, Ordering::Relaxed);
            Ok(rt.summary())
        } else {
            Ok(TenantSummary {
                host: meta.host,
                state: "frozen",
                pinned_hot: false,
                seed: meta.seed.to_string(),
                gamemode: meta.gamemode,
                max_players: meta.max_players,
                online_players: 0,
                world_age: meta.world_age,
                time_of_day: meta.time_of_day,
                motd: meta.motd,
                modified_chunks: 0,
                total_mutations: 0,
                est_ram_bytes: 0,
            })
        }
    }

    /// Wake a tenant from Frozen -> Hot and pin it hot until players leave or admin hibernates.
    pub fn wake_tenant_pinned(&self, raw_host: &str) -> TenantDetail {
        let rt = self.wake_or_get_tenant(raw_host);
        rt.pinned_hot.store(true, Ordering::Relaxed);
        rt.detail()
    }

    /// Immediately hibernate a tenant (flushes deltas/meta, optionally disconnects players, drops RAM to 0).
    pub fn hibernate_tenant(&self, raw_host: &str, force_kick: bool) -> Result<bool, &'static str> {
        let host = Self::normalize_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let Some(entry) = self.active_tenants.get(&h) else {
            return Ok(false);
        };
        let rt = Arc::clone(entry.value());
        drop(entry);

        {
            let mut guard = rt.inner.lock();
            if !guard.players.is_empty() {
                if !force_kick {
                    return Err("Players are online; pass force=true to disconnect and hibernate");
                }
                let disc = encode_play_disconnect("Server hibernated by administrator", rt.compression);
                for p in guard.players.values() {
                    let _ = p.tx.try_send(disc.clone());
                    let _ = self.store.save_player_state(
                        h,
                        &atomic_storage::PersistedPlayerState {
                            uuid: p.uuid,
                            x: p.x,
                            y: p.y,
                            z: p.z,
                            yaw: p.yaw,
                            pitch: p.pitch,
                            held_slot: p.held_slot,
                            gamemode: p.gamemode,
                        },
                    );
                }
                guard.players.clear();
                rt.online_count.store(0, Ordering::Relaxed);
            }
            let deltas = guard.world.take_dirty_deltas();
            if !deltas.is_empty() {
                let _ = self.store.append_block_deltas(h, &deltas);
            }
            let _ = self.store.save_tenant_meta(h, &guard.meta);
            rt.pinned_hot.store(false, Ordering::Relaxed);
        }

        if self.active_tenants.remove(&h).is_some() {
            self.total_hibernations.fetch_add(1, Ordering::Relaxed);
            let _ = self.store.flush_all();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Spin down all active tenants immediately.
    pub fn hibernate_all(&self, force_kick: bool) -> usize {
        let hosts: Vec<String> = self
            .active_tenants
            .iter()
            .map(|e| e.value().host.clone())
            .collect();
        let mut count = 0;
        for host in hosts {
            if matches!(self.hibernate_tenant(&host, force_kick), Ok(true)) {
                count += 1;
            }
        }
        count
    }

    /// Update tenant configuration (works for both Hot and Frozen worlds!).
    pub fn update_tenant(
        &self,
        raw_host: &str,
        motd: Option<String>,
        max_players: Option<u16>,
        gamemode: Option<u8>,
    ) -> Option<TenantSummary> {
        let host = Self::normalize_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);

        if let Some(entry) = self.active_tenants.get(&h) {
            let rt = entry.value();
            {
                let mut guard = rt.inner.lock();
                if let Some(m) = motd {
                    guard.meta.motd = m;
                }
                if let Some(mp) = max_players {
                    guard.meta.max_players = mp;
                }
                if let Some(gm) = gamemode {
                    guard.meta.gamemode = gm;
                }
                let _ = self.store.save_tenant_meta(h, &guard.meta);
            }
            return Some(rt.summary());
        }

        let mut meta = self.store.load_tenant_meta_only(h).ok().flatten()?;
        if let Some(m) = motd {
            meta.motd = m;
        }
        if let Some(mp) = max_players {
            meta.max_players = mp;
        }
        if let Some(gm) = gamemode {
            meta.gamemode = gm;
        }
        let _ = self.store.save_tenant_meta(h, &meta);
        Some(TenantSummary {
            host: meta.host,
            state: "frozen",
            pinned_hot: false,
            seed: meta.seed.to_string(),
            gamemode: meta.gamemode,
            max_players: meta.max_players,
            online_players: 0,
            world_age: meta.world_age,
            time_of_day: meta.time_of_day,
            motd: meta.motd,
            modified_chunks: 0,
            total_mutations: 0,
            est_ram_bytes: 0,
        })
    }

    /// Delete a tenant (hibernates if hot, tombstones in WAL).
    pub fn delete_tenant(&self, raw_host: &str) -> Result<bool, atomic_storage::StorageError> {
        let host = Self::normalize_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let _ = self.hibernate_tenant(&host, true);
        self.store.delete_tenant(h)
    }

    /// Execute an admin console command on a tenant (wakes if needed).
    pub fn execute_console_command(&self, raw_host: &str, cmd: &str) -> String {
        let rt = self.wake_or_get_tenant(raw_host);
        let tick = rt.game_time.load(Ordering::Relaxed);
        rt.execute_admin_command(cmd, tick, &self.interner)
    }

    /// Get detailed snapshot of one tenant (Hot or Frozen).
    pub fn get_tenant_detail(&self, raw_host: &str) -> Option<TenantDetail> {
        let host = Self::normalize_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);

        if let Some(entry) = self.active_tenants.get(&h) {
            return Some(entry.value().detail());
        }

        let snap = self.store.load_tenant(h).ok()?;
        let meta = snap.meta?;
        Some(TenantDetail {
            summary: TenantSummary {
                host: meta.host,
                state: "frozen",
                pinned_hot: false,
                seed: meta.seed.to_string(),
                gamemode: meta.gamemode,
                max_players: meta.max_players,
                online_players: 0,
                world_age: meta.world_age,
                time_of_day: meta.time_of_day,
                motd: meta.motd,
                modified_chunks: 0,
                total_mutations: snap.block_deltas.len() as u64,
                est_ram_bytes: 0,
            },
            players: Vec::new(),
            offline_players_count: snap.players.len(),
            mobs_count: 0,
            scheduled_ticks: 0,
        })
    }

    /// Paginated tenant listing with filter ("all" | "hot" | "frozen") and search.
    pub fn list_tenants(
        &self,
        state_filter: &str,
        search: &str,
        offset: usize,
        limit: usize,
    ) -> TenantListPage {
        let limit = limit.clamp(1, 200);
        let q = search.trim().to_ascii_lowercase();
        let total_known = self.store.known_tenant_count();
        let active_total = self.active_tenants.len();
        let frozen_total = total_known.saturating_sub(active_total);

        let mut items: Vec<TenantSummary> = Vec::with_capacity(limit);

        if state_filter == "hot" {
            let mut active: Vec<TenantSummary> = self
                .active_tenants
                .iter()
                .map(|e| e.value().summary())
                .filter(|s| {
                    q.is_empty()
                        || s.host.to_ascii_lowercase().contains(&q)
                        || s.motd.to_ascii_lowercase().contains(&q)
                })
                .collect();
            active.sort_by(|a, b| b.online_players.cmp(&a.online_players).then(a.host.cmp(&b.host)));
            items = active.into_iter().skip(offset).take(limit).collect();
        } else if state_filter == "frozen" {
            let raw = self.store.list_tenant_metas(&q, offset, limit + active_total.min(64));
            for (h, meta) in raw {
                if self.active_tenants.contains_key(&h) {
                    continue;
                }
                items.push(TenantSummary {
                    host: meta.host,
                    state: "frozen",
                    pinned_hot: false,
                    seed: meta.seed.to_string(),
                    gamemode: meta.gamemode,
                    max_players: meta.max_players,
                    online_players: 0,
                    world_age: meta.world_age,
                    time_of_day: meta.time_of_day,
                    motd: meta.motd,
                    modified_chunks: 0,
                    total_mutations: 0,
                    est_ram_bytes: 0,
                });
                if items.len() >= limit {
                    break;
                }
            }
        } else {
            // "all": show Hot servers first, then Frozen servers from catalog!
            let mut active: Vec<TenantSummary> = self
                .active_tenants
                .iter()
                .map(|e| e.value().summary())
                .filter(|s| {
                    q.is_empty()
                        || s.host.to_ascii_lowercase().contains(&q)
                        || s.motd.to_ascii_lowercase().contains(&q)
                })
                .collect();
            active.sort_by(|a, b| b.online_players.cmp(&a.online_players).then(a.host.cmp(&b.host)));

            let active_count = active.len();
            if offset < active_count {
                for s in active.into_iter().skip(offset).take(limit) {
                    items.push(s);
                }
            }
            if items.len() < limit {
                let frozen_offset = offset.saturating_sub(active_count);
                let need = limit - items.len();
                let raw = self.store.list_tenant_metas(&q, frozen_offset, need + active_total.min(32));
                for (h, meta) in raw {
                    if self.active_tenants.contains_key(&h) {
                        continue;
                    }
                    items.push(TenantSummary {
                        host: meta.host,
                        state: "frozen",
                        pinned_hot: false,
                        seed: meta.seed.to_string(),
                        gamemode: meta.gamemode,
                        max_players: meta.max_players,
                        online_players: 0,
                        world_age: meta.world_age,
                        time_of_day: meta.time_of_day,
                        motd: meta.motd,
                        modified_chunks: 0,
                        total_mutations: 0,
                        est_ram_bytes: 0,
                    });
                    if items.len() >= limit {
                        break;
                    }
                }
            }
        }

        TenantListPage {
            total_known: total_known.max(active_total),
            active_total,
            frozen_total,
            items,
        }
    }

    /// Provision with custom prefix, count, optional seed, gamemode, max_players.
    pub fn provision_fleet(
        &self,
        prefix: &str,
        count: usize,
        shared_seed: Option<u64>,
        gamemode: Option<u8>,
        max_players: Option<u16>,
    ) -> Result<usize, atomic_storage::StorageError> {
        let count = count.clamp(1, 250_000);
        let gm = gamemode.unwrap_or(self.config.default_gamemode);
        let mp = max_players.unwrap_or(self.config.default_max_players);
        let mut batch = Vec::with_capacity(count.min(10_000));
        let mut total = 0;
        let base_idx = self.store.known_tenant_count();
        for i in 0..count {
            let n = base_idx + i;
            let host = format!("{prefix}{n:06}.atomic.local");
            let h = AtomicStore::tenant_hash(&host);
            let seed = shared_seed.or(self.config.shared_template_seed).unwrap_or(h);
            let meta = PersistedTenantMeta {
                host: host.clone(),
                seed,
                gamemode: gm,
                max_players: mp,
                world_age: 0,
                time_of_day: 1000,
                motd: format!("AtomicMC #{n}"),
                level_type: self.config.level_type as u8,
            };
            batch.push((h, meta));
            if batch.len() >= 10_000 {
                self.store.bulk_provision_tenants(&batch)?;
                total += batch.len();
                batch.clear();
            }
        }
        if !batch.is_empty() {
            self.store.bulk_provision_tenants(&batch)?;
            total += batch.len();
        }
        Ok(total)
    }

    // ======================== PTERODACTYL-GRADE PANEL FEATURES ========================

    pub fn get_console_logs(&self, raw_host: &str) -> Vec<ConsoleLine> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        if let Some(entry) = self.active_tenants.get(&h) {
            return entry.value().console_logs_snapshot();
        }
        // Frozen server: return latest audit/file log notice
        vec![ConsoleLine {
            ts: panel::now_epoch(),
            level: "INFO".into(),
            text: format!("Server {host} is Frozen (0 B RAM). Click Start/Wake or run a command to activate."),
        }]
    }

    pub fn restart_tenant(&self, raw_host: &str) -> TenantDetail {
        let host = self.resolve_host(raw_host);
        let _ = self.hibernate_tenant(&host, true);
        panel::append_audit(&self.config.data_dir, &host, "power.restart", "Restarted server");
        self.wake_tenant_pinned(&host)
    }

    pub fn get_tenant_settings(&self, raw_host: &str) -> (Option<PersistedTenantMeta>, TenantSettings) {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let settings = panel::load_settings(&self.config.data_dir, &host);
        if let Some(entry) = self.active_tenants.get(&h) {
            let meta = entry.value().inner.lock().meta.clone();
            return (Some(meta), settings);
        }
        let meta = self.store.load_tenant_meta_only(h).ok().flatten();
        (meta, settings)
    }

    pub fn update_tenant_settings(
        &self,
        raw_host: &str,
        motd: Option<String>,
        max_players: Option<u16>,
        gamemode: Option<u8>,
        settings: TenantSettings,
    ) -> Option<(PersistedTenantMeta, TenantSettings)> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let _ = panel::save_settings(&self.config.data_dir, &host, &settings);

        let updated_meta = if let Some(entry) = self.active_tenants.get(&h) {
            let rt = entry.value();
            let mut guard = rt.inner.lock();
            if let Some(m) = motd {
                guard.meta.motd = m;
            }
            if let Some(mp) = max_players {
                guard.meta.max_players = mp;
            }
            if let Some(gm) = gamemode {
                guard.meta.gamemode = gm;
            }
            guard.settings = settings.clone();
            guard.push_log("INFO", "Settings & server.properties updated");
            let _ = self.store.save_tenant_meta(h, &guard.meta);
            guard.meta.clone()
        } else {
            let mut meta = self.store.load_tenant_meta_only(h).ok().flatten()?;
            if let Some(m) = motd {
                meta.motd = m;
            }
            if let Some(mp) = max_players {
                meta.max_players = mp;
            }
            if let Some(gm) = gamemode {
                meta.gamemode = gm;
            }
            let _ = self.store.save_tenant_meta(h, &meta);
            meta
        };

        let _ = files::write_synced_properties(&self.config.data_dir, &updated_meta, &settings);
        panel::append_audit(
            &self.config.data_dir,
            &host,
            "config.update",
            &format!("motd='{}' max_players={} diff={} pvp={} wl={}", updated_meta.motd, updated_meta.max_players, settings.difficulty, settings.pvp, settings.whitelist_enabled),
        );
        Some((updated_meta, settings))
    }

    pub fn get_access_lists(&self, raw_host: &str) -> (bool, AccessLists) {
        let host = self.resolve_host(raw_host);
        let settings = panel::load_settings(&self.config.data_dir, &host);
        let lists = panel::load_access_lists(&self.config.data_dir, &host);
        (settings.whitelist_enabled, lists)
    }

    pub fn update_access_lists(
        &self,
        raw_host: &str,
        whitelist_enabled: Option<bool>,
        lists: AccessLists,
    ) -> Result<(bool, AccessLists), String> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        panel::save_access_lists(&self.config.data_dir, &host, &lists).map_err(|e| e.to_string())?;

        let mut settings = panel::load_settings(&self.config.data_dir, &host);
        if let Some(wl) = whitelist_enabled {
            settings.whitelist_enabled = wl;
            let _ = panel::save_settings(&self.config.data_dir, &host, &settings);
        }

        if let Some(entry) = self.active_tenants.get(&h) {
            let mut guard = entry.value().inner.lock();
            guard.access = lists.clone();
            guard.settings.whitelist_enabled = settings.whitelist_enabled;
            let meta = guard.meta.clone();
            let _ = files::write_synced_properties(&self.config.data_dir, &meta, &settings);
        } else if let Ok(Some(meta)) = self.store.load_tenant_meta_only(h) {
            let _ = files::write_synced_properties(&self.config.data_dir, &meta, &settings);
        }

        panel::append_audit(
            &self.config.data_dir,
            &host,
            "access.update",
            &format!(
                "whitelist={} ({} users), {} ops, {} banned",
                settings.whitelist_enabled,
                lists.whitelist.len(),
                lists.ops.len(),
                lists.banned.len()
            ),
        );
        Ok((settings.whitelist_enabled, lists))
    }

    /// Lazily seed and return sandboxed file root for a tenant.
    pub fn ensure_tenant_files_root(&self, raw_host: &str) -> Result<PathBuf, String> {
        let host = self.resolve_host(raw_host);
        let (meta_opt, settings) = self.get_tenant_settings(&host);
        let meta = meta_opt.ok_or_else(|| "tenant not found".to_string())?;
        files::ensure_tenant_files_seeded(&self.config.data_dir, &meta, &settings)
            .map_err(|e| e.to_string())
    }

    /// Sync edits made directly in the File Editor (`server.properties`, `whitelist.json`, `ops.json`, `banned-players.json`)
    /// back into live hypervisor state!
    pub fn on_tenant_file_edited(&self, raw_host: &str, rel_path: &str, content: &str) {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        panel::append_audit(&self.config.data_dir, &host, "file.write", rel_path);

        if rel_path.eq_ignore_ascii_case("server.properties") {
            let (meta_opt, mut settings) = self.get_tenant_settings(&host);
            if let Some(mut meta) = meta_opt {
                files::apply_server_properties_text(content, &mut meta, &mut settings);
                let _ = panel::save_settings(&self.config.data_dir, &host, &settings);
                let _ = self.store.save_tenant_meta(h, &meta);
                if let Some(entry) = self.active_tenants.get(&h) {
                    let mut guard = entry.value().inner.lock();
                    guard.meta = meta;
                    guard.settings = settings;
                    guard.push_log("INFO", "Reloaded server.properties from file editor");
                }
            }
        } else if rel_path.eq_ignore_ascii_case("whitelist.json")
            || rel_path.eq_ignore_ascii_case("ops.json")
            || rel_path.eq_ignore_ascii_case("banned-players.json")
        {
            let lists = panel::load_access_lists(&self.config.data_dir, &host);
            if let Some(entry) = self.active_tenants.get(&h) {
                let mut guard = entry.value().inner.lock();
                guard.access = lists;
                guard.push_log("INFO", format!("Reloaded {rel_path} from file editor"));
            }
        }
    }

    // ======================== CoW BACKUPS ========================

    pub fn create_backup(&self, raw_host: &str, name: String) -> Result<BackupSummary, String> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);

        // Flush live dirty deltas first if hot
        if let Some(entry) = self.active_tenants.get(&h) {
            let mut guard = entry.value().inner.lock();
            let dirty = guard.world.take_dirty_deltas();
            if !dirty.is_empty() {
                let _ = self.store.append_block_deltas(h, &dirty);
            }
            let _ = self.store.save_tenant_meta(h, &guard.meta);
            let _ = self.store.flush_all();
        }

        let snap = self.store.load_tenant(h).map_err(|e| e.to_string())?;
        let meta = snap.meta.ok_or_else(|| "tenant not found".to_string())?;
        let settings = panel::load_settings(&self.config.data_dir, &host);
        let players: Vec<PersistedPlayerState> = snap.players.values().copied().collect();

        let summary = panel::create_cow_backup(
            &self.config.data_dir,
            &host,
            name,
            &meta,
            &settings,
            &snap.block_deltas,
            &players,
        )
        .map_err(|e| e.to_string())?;

        panel::append_audit(
            &self.config.data_dir,
            &host,
            "backup.create",
            &format!("{} ({} deltas, {} B)", summary.id, summary.block_deltas_count, summary.size_bytes),
        );
        Ok(summary)
    }

    pub fn list_backups(&self, raw_host: &str) -> Vec<BackupSummary> {
        let host = self.resolve_host(raw_host);
        panel::list_cow_backups(&self.config.data_dir, &host)
    }

    pub fn restore_backup(&self, raw_host: &str, backup_id: &str) -> Result<TenantSummary, String> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let bp = panel::load_cow_backup(&self.config.data_dir, &host, backup_id)
            .ok_or_else(|| "backup not found".to_string())?;

        let was_hot = self.active_tenants.contains_key(&h);
        let _ = self.hibernate_tenant(&host, true);
        let _ = self.store.delete_tenant(h);

        let meta = PersistedTenantMeta {
            host: host.clone(),
            seed: bp.seed,
            gamemode: bp.gamemode,
            max_players: bp.max_players,
            world_age: bp.world_age,
            time_of_day: bp.time_of_day,
            motd: bp.motd,
            level_type: bp.level_type,
        };
        self.store.save_tenant_meta(h, &meta).map_err(|e| e.to_string())?;
        let deltas: Vec<(BlockPos, u16)> = bp
            .block_deltas
            .iter()
            .map(|&(x, y, z, st)| (BlockPos::new(x, y, z), st))
            .collect();
        if !deltas.is_empty() {
            self.store
                .append_block_deltas(h, &deltas)
                .map_err(|e| e.to_string())?;
        }
        for p in &bp.players {
            if let Ok(uuid) = uuid::Uuid::parse_str(&p.uuid) {
                let _ = self.store.save_player_state(
                    h,
                    &PersistedPlayerState {
                        uuid,
                        x: p.x,
                        y: p.y,
                        z: p.z,
                        yaw: p.yaw,
                        pitch: p.pitch,
                        held_slot: p.held_slot,
                        gamemode: p.gamemode,
                    },
                );
            }
        }
        let _ = self.store.flush_all();
        let _ = panel::save_settings(&self.config.data_dir, &host, &bp.settings);
        let _ = files::write_synced_properties(&self.config.data_dir, &meta, &bp.settings);
        panel::append_audit(&self.config.data_dir, &host, "backup.restore", backup_id);

        if was_hot {
            Ok(self.wake_tenant_pinned(&host).summary)
        } else {
            Ok(TenantSummary {
                host: meta.host,
                state: "frozen",
                pinned_hot: false,
                seed: meta.seed.to_string(),
                gamemode: meta.gamemode,
                max_players: meta.max_players,
                online_players: 0,
                world_age: meta.world_age,
                time_of_day: meta.time_of_day,
                motd: meta.motd,
                modified_chunks: 0,
                total_mutations: deltas.len() as u64,
                est_ram_bytes: 0,
            })
        }
    }

    pub fn delete_backup(&self, raw_host: &str, backup_id: &str) -> Result<bool, String> {
        let host = self.resolve_host(raw_host);
        let deleted = panel::delete_cow_backup(&self.config.data_dir, &host, backup_id)
            .map_err(|e| e.to_string())?;
        if deleted {
            panel::append_audit(&self.config.data_dir, &host, "backup.delete", backup_id);
        }
        Ok(deleted)
    }

    // ======================== SCHEDULES ========================

    pub fn list_schedules(&self, raw_host: &str) -> Vec<ScheduleTask> {
        let host = self.resolve_host(raw_host);
        panel::load_schedules(&self.config.data_dir, &host)
    }

    pub fn upsert_schedule(&self, raw_host: &str, mut task: ScheduleTask) -> Result<ScheduleTask, String> {
        let host = self.resolve_host(raw_host);
        if task.id.trim().is_empty() {
            task.id = format!("sch-{:08x}", (uuid::Uuid::new_v4().as_u128() & 0xFFFF_FFFF) as u32);
        }
        task.interval_secs = task.interval_secs.clamp(10, 86_400 * 7);
        let mut list = panel::load_schedules(&self.config.data_dir, &host);
        if let Some(pos) = list.iter().position(|t| t.id == task.id) {
            list[pos] = task.clone();
        } else {
            list.push(task.clone());
        }
        panel::save_schedules(&self.config.data_dir, &host, &list).map_err(|e| e.to_string())?;
        panel::append_audit(&self.config.data_dir, &host, "schedule.save", &task.name);
        Ok(task)
    }

    pub fn delete_schedule(&self, raw_host: &str, id: &str) -> Result<bool, String> {
        let host = self.resolve_host(raw_host);
        let mut list = panel::load_schedules(&self.config.data_dir, &host);
        let before = list.len();
        list.retain(|t| t.id != id);
        let removed = list.len() < before;
        if removed {
            panel::save_schedules(&self.config.data_dir, &host, &list).map_err(|e| e.to_string())?;
            panel::append_audit(&self.config.data_dir, &host, "schedule.delete", id);
        }
        Ok(removed)
    }

    pub fn run_schedule_now(&self, raw_host: &str, id: &str) -> Result<ScheduleTask, String> {
        let host = self.resolve_host(raw_host);
        let mut list = panel::load_schedules(&self.config.data_dir, &host);
        let Some(pos) = list.iter().position(|t| t.id == id) else {
            return Err("schedule not found".into());
        };
        let action = list[pos].action.clone();
        let payload = list[pos].payload.clone();
        let name = list[pos].name.clone();

        let output = match action.as_str() {
            "command" => self.execute_console_command(&host, &payload),
            "backup" => match self.create_backup(&host, format!("Auto: {name}")) {
                Ok(b) => format!("Created {} ({} B)", b.id, b.size_bytes),
                Err(e) => format!("Backup error: {e}"),
            },
            "hibernate" => match self.hibernate_tenant(&host, false) {
                Ok(true) => "Hibernated empty world".into(),
                Ok(false) => "Already frozen".into(),
                Err(e) => format!("Skipped: {e}"),
            },
            "restart" => {
                let _ = self.restart_tenant(&host);
                "Restarted".into()
            }
            _ => format!("Unknown action: {action}"),
        };

        list[pos].last_run_epoch = Some(panel::now_epoch());
        list[pos].last_output = Some(output.clone());
        let updated = list[pos].clone();
        let _ = panel::save_schedules(&self.config.data_dir, &host, &list);
        panel::append_audit(&self.config.data_dir, &host, "schedule.run", &format!("{name}: {output}"));
        Ok(updated)
    }

    /// Background 5-second sweep running due schedules on active tenants (zero cost for dormant worlds).
    pub fn sweep_due_schedules(&self) {
        let now = panel::now_epoch();
        let hosts: Vec<String> = self
            .active_tenants
            .iter()
            .map(|e| e.value().host.clone())
            .collect();
        for host in hosts {
            let list = panel::load_schedules(&self.config.data_dir, &host);
            for task in list {
                if !task.enabled {
                    continue;
                }
                let last = task.last_run_epoch.unwrap_or(0);
                if now.saturating_sub(last) >= task.interval_secs {
                    let _ = self.run_schedule_now(&host, &task.id);
                }
            }
        }
    }

    // ======================== CUSTOM SNI DOMAIN ALIASES ========================

    pub fn list_aliases_for(&self, raw_host: &str) -> Vec<String> {
        let host = self.resolve_host(raw_host);
        let mut out: Vec<String> = self
            .aliases
            .iter()
            .filter(|e| e.value() == &host)
            .map(|e| e.key().clone())
            .collect();
        out.sort();
        out
    }

    pub fn add_alias(&self, raw_host: &str, raw_alias: &str) -> Result<String, String> {
        let host = self.resolve_host(raw_host);
        let alias = Self::normalize_host(raw_alias);
        if alias == host {
            return Err("alias cannot match primary host".into());
        }
        self.aliases.insert(alias.clone(), host.clone());
        let entries: Vec<(String, String)> = self
            .aliases
            .iter()
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect();
        panel::save_aliases(&self.config.data_dir, &entries).map_err(|e| e.to_string())?;
        panel::append_audit(&self.config.data_dir, &host, "domain.add", &alias);
        Ok(alias)
    }

    pub fn remove_alias(&self, raw_host: &str, raw_alias: &str) -> Result<bool, String> {
        let host = self.resolve_host(raw_host);
        let alias = Self::normalize_host(raw_alias);
        let removed = self.aliases.remove(&alias).is_some();
        if removed {
            let entries: Vec<(String, String)> = self
                .aliases
                .iter()
                .map(|e| (e.key().clone(), e.value().clone()))
                .collect();
            panel::save_aliases(&self.config.data_dir, &entries).map_err(|e| e.to_string())?;
            panel::append_audit(&self.config.data_dir, &host, "domain.remove", &alias);
        }
        Ok(removed)
    }

    // ======================== AUDIT & WORLD RESET ========================

    pub fn get_audit_log(&self, raw_host: &str, limit: usize) -> Vec<AuditEvent> {
        let host = self.resolve_host(raw_host);
        panel::read_audit(&self.config.data_dir, &host, limit)
    }

    pub fn reset_world(&self, raw_host: &str, new_seed: Option<u64>) -> Result<TenantSummary, String> {
        let host = self.resolve_host(raw_host);
        let h = AtomicStore::tenant_hash(&host);
        let (meta_opt, settings) = self.get_tenant_settings(&host);
        let mut meta = meta_opt.ok_or_else(|| "tenant not found".to_string())?;

        let was_hot = self.active_tenants.contains_key(&h);
        let _ = self.hibernate_tenant(&host, true);
        let _ = self.store.delete_tenant(h);

        if let Some(s) = new_seed {
            meta.seed = s;
        }
        meta.world_age = 0;
        meta.time_of_day = 1000;
        self.store.save_tenant_meta(h, &meta).map_err(|e| e.to_string())?;
        let _ = self.store.flush_all();
        let _ = files::write_synced_properties(&self.config.data_dir, &meta, &settings);
        panel::append_audit(&self.config.data_dir, &host, "world.reset", &format!("seed={}", meta.seed));

        if was_hot {
            Ok(self.wake_tenant_pinned(&host).summary)
        } else {
            Ok(TenantSummary {
                host: meta.host,
                state: "frozen",
                pinned_hot: false,
                seed: meta.seed.to_string(),
                gamemode: meta.gamemode,
                max_players: meta.max_players,
                online_players: 0,
                world_age: 0,
                time_of_day: 1000,
                motd: meta.motd,
                modified_chunks: 0,
                total_mutations: 0,
                est_ram_bytes: 0,
            })
        }
    }
}

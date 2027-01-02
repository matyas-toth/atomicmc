//! Pterodactyl-grade per-tenant panel state:
//! - Extended Minecraft settings (`server.properties` parity)
//! - Access control lists (`ops.json`, `whitelist.json`, `banned-players.json`)
//! - Copy-on-Write delta backups & instant restore
//! - Automated recurring cron/interval schedules
//! - Per-tenant audit trail & live console ring buffer
//! - Custom SNI domain alias registry
//!
//! All per-tenant metadata is lazily created on disk ONLY when modified/used,
//! preserving AtomicMC's 43 B RAM / 88 B disk baseline for untouched dormant worlds.

use atomic_protocol::types::BlockPos;
use atomic_storage::{PersistedPlayerState, PersistedTenantMeta};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Sanitize a virtual host into a safe directory name (strictly alphanumeric, `-`, `_`, `.`).
pub fn sanitize_host_dir(host: &str) -> String {
    let mut out = String::with_capacity(host.len());
    for ch in host.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let clean = out.trim_matches('.').to_string();
    if clean.is_empty() || clean == ".." {
        "default".into()
    } else {
        clean
    }
}

pub fn tenant_root_dir(data_dir: &Path, host: &str) -> PathBuf {
    data_dir.join("tenants").join(sanitize_host_dir(host))
}

fn atomic_meta_dir(data_dir: &Path, host: &str) -> PathBuf {
    tenant_root_dir(data_dir, host).join(".atomic")
}

// ======================== EXTENDED SETTINGS ========================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantSettings {
    pub difficulty: u8, // 0=Peaceful, 1=Easy, 2=Normal, 3=Hard
    pub pvp: bool,
    /// Whether the food bar goes down. Files from before there was this setting do not have it.
    #[serde(default = "yes")]
    pub hunger: bool,
    pub hardcore: bool,
    pub allow_flight: bool,
    pub whitelist_enabled: bool,
    pub spawn_protection: u16,
    pub view_distance: i32,
    pub hibernate_after_secs: u64,
    pub ambient_mobs: bool,
    pub online_mode: bool,
    pub enable_command_block: bool,
    pub spawn_monsters: bool,
    pub spawn_animals: bool,
    pub allow_nether: bool,
    /// `/setspawn`, which has its place in the configuration of the Instance.
    #[serde(skip)]
    pub spawn: Option<crate::worlds::places::SpawnPlace>,
    /// From the same place.
    #[serde(skip)]
    pub features: crate::features::Features,
}

fn yes() -> bool {
    true
}

impl Default for TenantSettings {
    fn default() -> Self {
        Self {
            difficulty: 2,
            pvp: true,
            hunger: true,
            hardcore: false,
            allow_flight: false,
            whitelist_enabled: false,
            spawn_protection: 0,
            view_distance: 4,
            hibernate_after_secs: 2,
            ambient_mobs: true,
            online_mode: false,
            enable_command_block: true,
            spawn_monsters: true,
            spawn_animals: true,
            allow_nether: true,
            spawn: None,
            features: Default::default(),
        }
    }
}

pub fn load_settings(data_dir: &Path, host: &str, default_view_distance: i32) -> TenantSettings {
    let p = atomic_meta_dir(data_dir, host).join("settings.json");
    fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| TenantSettings { view_distance: default_view_distance, ..TenantSettings::default() })
}

pub fn save_settings(data_dir: &Path, host: &str, settings: &TenantSettings) -> std::io::Result<()> {
    let dir = atomic_meta_dir(data_dir, host);
    fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(settings).unwrap_or_else(|_| "{}".into());
    fs::write(dir.join("settings.json"), json)
}

// ======================== ACCESS LISTS (WHITELIST / OPS / BANS) ========================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhitelistEntry {
    pub name: String,
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpEntry {
    pub name: String,
    pub level: u8,
    /// Not in the files of other servers, which are read all the same.
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BanEntry {
    pub name: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccessLists {
    pub whitelist: Vec<WhitelistEntry>,
    pub ops: Vec<OpEntry>,
    pub banned: Vec<BanEntry>,
    /// Addresses, with the address as the name.
    #[serde(default)]
    pub banned_ips: Vec<BanEntry>,
}

/// Without a file, nobody is on the list.
pub fn read_whitelist(data_dir: &Path, host: &str) -> std::io::Result<Vec<WhitelistEntry>> {
    match fs::read_to_string(tenant_root_dir(data_dir, host).join("whitelist.json")) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn save_whitelist(data_dir: &Path, host: &str, whitelist: &[WhitelistEntry]) -> std::io::Result<()> {
    let root = tenant_root_dir(data_dir, host);
    fs::create_dir_all(&root)?;
    fs::write(root.join("whitelist.json"), serde_json::to_string_pretty(whitelist)?)
}

pub fn load_access_lists(data_dir: &Path, host: &str) -> AccessLists {
    let root = tenant_root_dir(data_dir, host);
    let whitelist = read_whitelist(data_dir, host).unwrap_or_default();
    let ops: Vec<OpEntry> = fs::read_to_string(root.join("ops.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let banned: Vec<BanEntry> = fs::read_to_string(root.join("banned-players.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let banned_ips = fs::read_to_string(root.join("banned-ips.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    AccessLists { whitelist, ops, banned, banned_ips }
}

pub fn save_access_lists(data_dir: &Path, host: &str, lists: &AccessLists) -> std::io::Result<()> {
    save_whitelist(data_dir, host, &lists.whitelist)?;
    save_ops_and_bans(data_dir, host, lists)
}

/// All but the whitelist, which is saved when it changes: somebody may be editing it for `/whitelist reload`.
pub fn save_ops_and_bans(data_dir: &Path, host: &str, lists: &AccessLists) -> std::io::Result<()> {
    let root = tenant_root_dir(data_dir, host);
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("ops.json"),
        serde_json::to_string_pretty(&lists.ops).unwrap_or_else(|_| "[]".into()),
    )?;
    fs::write(
        root.join("banned-players.json"),
        serde_json::to_string_pretty(&lists.banned).unwrap_or_else(|_| "[]".into()),
    )?;
    if !lists.banned_ips.is_empty() || root.join("banned-ips.json").exists() {
        fs::write(root.join("banned-ips.json"), serde_json::to_string_pretty(&lists.banned_ips).unwrap_or_else(|_| "[]".into()))?;
    }
    Ok(())
}

// ======================== COPY-ON-WRITE BACKUPS ========================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupSummary {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub size_bytes: u64,
    pub block_deltas_count: usize,
    pub players_count: usize,
    pub seed: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupPayload {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub host: String,
    pub seed: u64,
    pub gamemode: u8,
    pub max_players: u16,
    pub world_age: i64,
    pub time_of_day: i64,
    pub motd: String,
    #[serde(default)]
    pub level_type: u8,
    pub settings: TenantSettings,
    pub block_deltas: Vec<(i32, i32, i32, u16)>,
    /// Whole sections in Base64, with the number of `block_deltas` that are older.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_sections: Vec<(usize, String)>,
    pub players: Vec<BackupPlayerRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupPlayerRecord {
    pub uuid: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub held_slot: u8,
    pub gamemode: u8,
}

fn backups_dir(data_dir: &Path, host: &str) -> PathBuf {
    atomic_meta_dir(data_dir, host).join("backups")
}

pub fn create_cow_backup(
    data_dir: &Path,
    host: &str,
    name: String,
    meta: &PersistedTenantMeta,
    settings: &TenantSettings,
    deltas: &[(BlockPos, u16)],
    sections: &[(usize, Vec<u8>)],
    players: &[PersistedPlayerState],
) -> std::io::Result<BackupSummary> {
    let dir = backups_dir(data_dir, host);
    fs::create_dir_all(&dir)?;
    let ts = now_epoch();
    let id = format!("snap-{ts}-{:04x}", (uuid::Uuid::new_v4().as_u128() & 0xFFFF) as u16);

    let payload = BackupPayload {
        id: id.clone(),
        name: if name.trim().is_empty() {
            format!("Snapshot {ts}")
        } else {
            name.trim().to_string()
        },
        created_at: ts,
        host: meta.host.clone(),
        seed: meta.seed,
        gamemode: meta.gamemode,
        max_players: meta.max_players,
        world_age: meta.world_age,
        time_of_day: meta.time_of_day,
        motd: meta.motd.clone(),
        level_type: meta.level_type,
        settings: settings.clone(),
        block_deltas: deltas.iter().map(|(p, s)| (p.x, p.y, p.z, *s)).collect(),
        block_sections: sections.iter().map(|(n, b)| (*n, crate::files::encode_base64(b))).collect(),
        players: players
            .iter()
            .map(|p| BackupPlayerRecord {
                uuid: p.uuid.to_string(),
                x: p.x,
                y: p.y,
                z: p.z,
                yaw: p.yaw,
                pitch: p.pitch,
                held_slot: p.held_slot,
                gamemode: p.gamemode,
            })
            .collect(),
    };

    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    let path = dir.join(format!("{id}.asnap.json"));
    fs::write(&path, &bytes)?;

    Ok(BackupSummary {
        id,
        name: payload.name,
        created_at: ts,
        size_bytes: bytes.len() as u64,
        block_deltas_count: payload.block_deltas.len(),
        players_count: payload.players.len(),
        seed: payload.seed.to_string(),
    })
}

pub fn list_cow_backups(data_dir: &Path, host: &str) -> Vec<BackupSummary> {
    let dir = backups_dir(data_dir, host);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(bp) = serde_json::from_str::<BackupPayload>(&raw) {
                out.push(BackupSummary {
                    id: bp.id,
                    name: bp.name,
                    created_at: bp.created_at,
                    size_bytes: size,
                    block_deltas_count: bp.block_deltas.len(),
                    players_count: bp.players.len(),
                    seed: bp.seed.to_string(),
                });
            }
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out
}

pub fn load_cow_backup(data_dir: &Path, host: &str, id: &str) -> Option<BackupPayload> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let path = backups_dir(data_dir, host).join(format!("{id}.asnap.json"));
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn delete_cow_backup(data_dir: &Path, host: &str, id: &str) -> std::io::Result<bool> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Ok(false);
    }
    let path = backups_dir(data_dir, host).join(format!("{id}.asnap.json"));
    if path.exists() {
        fs::remove_file(path)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

// ======================== AUTOMATED SCHEDULES ========================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleTask {
    pub id: String,
    pub name: String,
    pub interval_secs: u64,
    /// "command" | "backup" | "hibernate" | "restart"
    pub action: String,
    pub payload: String,
    pub enabled: bool,
    pub last_run_epoch: Option<u64>,
    pub last_output: Option<String>,
}

pub fn load_schedules(data_dir: &Path, host: &str) -> Vec<ScheduleTask> {
    let path = atomic_meta_dir(data_dir, host).join("schedules.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_schedules(data_dir: &Path, host: &str, tasks: &[ScheduleTask]) -> std::io::Result<()> {
    let dir = atomic_meta_dir(data_dir, host);
    fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(tasks).unwrap_or_else(|_| "[]".into());
    fs::write(dir.join("schedules.json"), json)
}

// ======================== AUDIT LOG & CONSOLE LINE ========================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEvent {
    pub ts: u64,
    pub event: String,
    pub detail: String,
}

pub fn append_audit(data_dir: &Path, host: &str, event: &str, detail: &str) {
    let dir = atomic_meta_dir(data_dir, host);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let rec = AuditEvent {
        ts: now_epoch(),
        event: event.to_string(),
        detail: detail.to_string(),
    };
    if let Ok(line) = serde_json::to_string(&rec) {
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("audit.jsonl"))
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

pub fn read_audit(data_dir: &Path, host: &str, limit: usize) -> Vec<AuditEvent> {
    let path = atomic_meta_dir(data_dir, host).join("audit.jsonl");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut events: Vec<AuditEvent> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<AuditEvent>(l).ok())
        .collect();
    events.reverse();
    events.truncate(limit.clamp(1, 200));
    events
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsoleLine {
    pub ts: u64,
    pub level: String, // "INFO" | "CMD" | "CHAT" | "WARN"
    pub text: String,
}

// ======================== CUSTOM SNI DOMAIN ALIASES ========================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AliasTable {
    /// alias_host -> primary_tenant_host
    pub entries: Vec<(String, String)>,
}

pub fn load_aliases(data_dir: &Path) -> AliasTable {
    let path = data_dir.join("aliases.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_aliases(data_dir: &Path, entries: &[(String, String)]) -> std::io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let table = AliasTable {
        entries: entries.to_vec(),
    };
    let json = serde_json::to_string_pretty(&table).unwrap_or_else(|_| "{}".into());
    fs::write(data_dir.join("aliases.json"), json)
}

//! Sharded Copy-on-Write Delta Persistence Store (`AtomicStore`).
//!
//! Round-2 Optimized Architecture:
//! - Fixed number of shard WAL files (default: 16) regardless of tenant count (1 to 1,000,000+).
//! - Split index: `meta_offsets: FxHashMap<u64, u64>` (16 B/dormant world!) +
//!   `history: FxHashMap<u64, TenantHistory>` (0 B for unmodified dormant worlds!).
//! - Buffered 256 KiB sequential WAL recovery + buffered bulk provisioning.
//! - Every record is CRC32-checksummed for crash safety.

use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;
use xxhash_rust::xxh3::xxh3_64;

pub const DEFAULT_SHARDS: usize = 16;
const RECORD_MAGIC: [u8; 4] = *b"ATMC";

const KIND_TENANT_META: u8 = 1;
const KIND_BLOCK_DELTAS: u8 = 2;
const KIND_PLAYER_STATE: u8 = 3;
const KIND_TENANT_DELETE: u8 = 4;
/// Whole sections of blocks, in the form the world gives them.
const KIND_BLOCK_SECTIONS: u8 = 5;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt record at offset {0}")]
    Corrupt(u64),
}

pub type StorageResult<T> = Result<T, StorageError>;

#[derive(Debug, Clone)]
pub struct PersistedTenantMeta {
    pub host: String,
    pub seed: u64,
    pub gamemode: u8,
    pub max_players: u16,
    pub world_age: i64,
    pub time_of_day: i64,
    pub motd: String,
    /// `level-type` (0 normal, 1 flat).
    pub level_type: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct PersistedPlayerState {
    pub uuid: Uuid,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub held_slot: u8,
    pub gamemode: u8,
}

#[derive(Debug, Default)]
pub struct LoadedTenantSnapshot {
    pub meta: Option<PersistedTenantMeta>,
    pub block_deltas: Vec<(BlockPos, u16)>,
    /// Whole sections, with the number of `block_deltas` that are older.
    pub block_sections: Vec<(usize, Vec<u8>)>,
    pub players: FxHashMap<Uuid, PersistedPlayerState>,
}

/// Allocated ONLY for tenants that have actual block mutations or persisted player states!
#[derive(Debug, Default, Clone)]
struct TenantHistory {
    delta_offsets: Vec<u64>,
    player_offsets: Vec<u64>,
}

struct Shard {
    file: File,
    write_pos: u64,
    /// Ultra-compact dormant index: 16 bytes per tenant (u64 hash -> u64 WAL offset).
    meta_offsets: FxHashMap<u64, u64>,
    /// Populated ONLY for mutated/visited tenants (0 bytes for untouched dormant worlds!).
    history: FxHashMap<u64, TenantHistory>,
}

impl Shard {
    fn open(path: &Path) -> StorageResult<Self> {
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(path)?;
        let file_len = file.metadata()?.len();
        let mut meta_offsets: FxHashMap<u64, u64> = FxHashMap::default();
        let mut history: FxHashMap<u64, TenantHistory> = FxHashMap::default();
        let mut pos = 0u64;

        if file_len > 0 {
            let est_records = (file_len / 96) as usize;
            meta_offsets.reserve(est_records.min(250_000));
            let mut reader = BufReader::with_capacity(256 * 1024, &file);
            reader.seek(SeekFrom::Start(0))?;

            let mut hdr = [0u8; 21];
            let mut payload = Vec::with_capacity(256);
            while pos + 21 <= file_len {
                if reader.read_exact(&mut hdr).is_err() {
                    break;
                }
                if hdr[0..4] != RECORD_MAGIC {
                    break;
                }
                let kind = hdr[4];
                let tenant_hash = u64::from_le_bytes(hdr[5..13].try_into().unwrap());
                let payload_len = u32::from_le_bytes(hdr[13..17].try_into().unwrap()) as u64;
                let expected_crc = u32::from_le_bytes(hdr[17..21].try_into().unwrap());
                if pos + 21 + payload_len > file_len {
                    break;
                }
                payload.resize(payload_len as usize, 0);
                if reader.read_exact(&mut payload).is_err() {
                    break;
                }
                let mut hasher = crc32fast::Hasher::new();
                hasher.update(&hdr[4..17]);
                hasher.update(&payload);
                if hasher.finalize() != expected_crc {
                    break;
                }

                match kind {
                    KIND_TENANT_META => {
                        meta_offsets.insert(tenant_hash, pos);
                    }
                    KIND_BLOCK_DELTAS | KIND_BLOCK_SECTIONS => {
                        history.entry(tenant_hash).or_default().delta_offsets.push(pos);
                    }
                    KIND_PLAYER_STATE => {
                        history
                            .entry(tenant_hash)
                            .or_default()
                            .player_offsets
                            .push(pos);
                    }
                    KIND_TENANT_DELETE => {
                        meta_offsets.remove(&tenant_hash);
                        history.remove(&tenant_hash);
                    }
                    _ => {}
                }
                pos += 21 + payload_len;
            }
        }

        if pos < file_len {
            file.set_len(pos)?;
        }
        file.seek(SeekFrom::Start(pos))?;

        Ok(Self {
            file,
            write_pos: pos,
            meta_offsets,
            history,
        })
    }

    fn build_header(kind: u8, tenant_hash: u64, payload: &[u8]) -> [u8; 21] {
        let mut hdr = [0u8; 21];
        hdr[0..4].copy_from_slice(&RECORD_MAGIC);
        hdr[4] = kind;
        hdr[5..13].copy_from_slice(&tenant_hash.to_le_bytes());
        hdr[13..17].copy_from_slice(&(payload.len() as u32).to_le_bytes());

        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&hdr[4..17]);
        hasher.update(payload);
        let crc = hasher.finalize();
        hdr[17..21].copy_from_slice(&crc.to_le_bytes());
        hdr
    }

    fn append_record(&mut self, kind: u8, tenant_hash: u64, payload: &[u8]) -> StorageResult<u64> {
        let offset = self.write_pos;
        let hdr = Self::build_header(kind, tenant_hash, payload);

        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(&hdr)?;
        self.file.write_all(payload)?;
        self.write_pos += 21 + payload.len() as u64;

        match kind {
            KIND_TENANT_META => {
                self.meta_offsets.insert(tenant_hash, offset);
            }
            KIND_BLOCK_DELTAS | KIND_BLOCK_SECTIONS => {
                self.history.entry(tenant_hash).or_default().delta_offsets.push(offset);
            }
            KIND_PLAYER_STATE => {
                self.history
                    .entry(tenant_hash)
                    .or_default()
                    .player_offsets
                    .push(offset);
            }
            KIND_TENANT_DELETE => {
                self.meta_offsets.remove(&tenant_hash);
                self.history.remove(&tenant_hash);
            }
            _ => {}
        }
        Ok(offset)
    }

    fn read_payload_at(&mut self, offset: u64) -> StorageResult<Vec<u8>> {
        self.read_record_at(offset).map(|r| r.1)
    }

    fn read_record_at(&mut self, offset: u64) -> StorageResult<(u8, Vec<u8>)> {
        self.file.seek(SeekFrom::Start(offset))?;
        let mut hdr = [0u8; 21];
        self.file.read_exact(&mut hdr)?;
        if hdr[0..4] != RECORD_MAGIC {
            return Err(StorageError::Corrupt(offset));
        }
        let payload_len = u32::from_le_bytes(hdr[13..17].try_into().unwrap()) as usize;
        let mut payload = vec![0u8; payload_len];
        self.file.read_exact(&mut payload)?;
        Ok((hdr[4], payload))
    }
}

pub struct AtomicStore {
    root: PathBuf,
    shards: Vec<Mutex<Shard>>,
}

impl AtomicStore {
    pub fn open(root: impl AsRef<Path>, num_shards: usize) -> StorageResult<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let count = num_shards.max(1);
        let mut shards = Vec::with_capacity(count);
        for i in 0..count {
            let path = root.join(format!("shard_{i:02}.awal"));
            shards.push(Mutex::new(Shard::open(&path)?));
        }
        Ok(Self { root, shards })
    }

    #[inline]
    pub fn tenant_hash(host: &str) -> u64 {
        xxh3_64(host.to_ascii_lowercase().as_bytes())
    }

    #[inline]
    fn shard_for(&self, tenant_hash: u64) -> &Mutex<Shard> {
        &self.shards[(tenant_hash as usize) % self.shards.len()]
    }

    pub fn save_tenant_meta(&self, tenant_hash: u64, meta: &PersistedTenantMeta) -> StorageResult<()> {
        let mut buf = Vec::with_capacity(64 + meta.host.len() + meta.motd.len());
        encode_meta(&mut buf, meta);
        let mut shard = self.shard_for(tenant_hash).lock();
        shard.append_record(KIND_TENANT_META, tenant_hash, &buf)?;
        Ok(())
    }

    /// High-throughput buffered bulk provisioning for 100k–1M+ dormant persistent worlds!
    pub fn bulk_provision_tenants(&self, tenants: &[(u64, PersistedTenantMeta)]) -> StorageResult<()> {
        let mut per_shard: Vec<Vec<(u64, Vec<u8>)>> =
            (0..self.shards.len()).map(|_| Vec::new()).collect();
        for (h, meta) in tenants {
            let mut buf = Vec::with_capacity(48 + meta.host.len() + meta.motd.len());
            encode_meta(&mut buf, meta);
            per_shard[(*h as usize) % self.shards.len()].push((*h, buf));
        }
        for (idx, batch) in per_shard.into_iter().enumerate() {
            if batch.is_empty() {
                continue;
            }
            let mut shard = self.shards[idx].lock();
            let Shard {
                ref mut file,
                ref mut write_pos,
                ref mut meta_offsets,
                ..
            } = *shard;
            meta_offsets.reserve(batch.len());
            let mut offset = *write_pos;
            file.seek(SeekFrom::Start(offset))?;
            {
                let mut writer = BufWriter::with_capacity(256 * 1024, file);
                for (h, payload) in &batch {
                    let hdr = Shard::build_header(KIND_TENANT_META, *h, payload);
                    writer.write_all(&hdr)?;
                    writer.write_all(payload)?;
                    meta_offsets.insert(*h, offset);
                    offset += 21 + payload.len() as u64;
                }
                writer.flush()?;
            }
            *write_pos = offset;
        }
        Ok(())
    }

    pub fn append_block_deltas(
        &self,
        tenant_hash: u64,
        deltas: &[(BlockPos, u16)],
    ) -> StorageResult<()> {
        if deltas.is_empty() {
            return Ok(());
        }
        let mut buf = Vec::with_capacity(4 + deltas.len() * 12);
        buf.extend_from_slice(&(deltas.len() as u32).to_le_bytes());
        for &(pos, state) in deltas {
            buf.extend_from_slice(&pos.x.to_le_bytes());
            buf.extend_from_slice(&(pos.y as i16).to_le_bytes());
            buf.extend_from_slice(&pos.z.to_le_bytes());
            buf.extend_from_slice(&state.to_le_bytes());
        }
        let mut shard = self.shard_for(tenant_hash).lock();
        shard.append_record(KIND_BLOCK_DELTAS, tenant_hash, &buf)?;
        Ok(())
    }

    /// Keep whole sections of blocks. What is in `payload` is up to the world.
    pub fn append_block_sections(&self, tenant_hash: u64, payload: &[u8]) -> StorageResult<()> {
        if !payload.is_empty() {
            self.shard_for(tenant_hash).lock().append_record(KIND_BLOCK_SECTIONS, tenant_hash, payload)?;
        }
        Ok(())
    }

    pub fn save_player_state(&self, tenant_hash: u64, state: &PersistedPlayerState) -> StorageResult<()> {
        let mut buf = Vec::with_capacity(50);
        buf.extend_from_slice(state.uuid.as_bytes());
        buf.extend_from_slice(&state.x.to_le_bytes());
        buf.extend_from_slice(&state.y.to_le_bytes());
        buf.extend_from_slice(&state.z.to_le_bytes());
        buf.extend_from_slice(&state.yaw.to_le_bytes());
        buf.extend_from_slice(&state.pitch.to_le_bytes());
        buf.push(state.held_slot);
        buf.push(state.gamemode);
        let mut shard = self.shard_for(tenant_hash).lock();
        shard.append_record(KIND_PLAYER_STATE, tenant_hash, &buf)?;
        Ok(())
    }

    pub fn flush_all(&self) -> StorageResult<()> {
        for s in &self.shards {
            let mut shard = s.lock();
            shard.file.flush()?;
        }
        Ok(())
    }

    /// Wake a tenant directly from disk via O(1) offset seeks (no full-file scan!).
    pub fn load_tenant(&self, tenant_hash: u64) -> StorageResult<LoadedTenantSnapshot> {
        let mut shard = self.shard_for(tenant_hash).lock();
        let meta_off = shard.meta_offsets.get(&tenant_hash).copied();
        let hist = shard.history.get(&tenant_hash).cloned();
        if meta_off.is_none() && hist.is_none() {
            return Ok(LoadedTenantSnapshot::default());
        }

        let mut snap = LoadedTenantSnapshot::default();
        if let Some(off) = meta_off {
            let payload = shard.read_payload_at(off)?;
            snap.meta = decode_meta(&payload);
        }

        if let Some(h) = hist {
            for off in h.delta_offsets {
                match shard.read_record_at(off)? {
                    (KIND_BLOCK_SECTIONS, payload) => snap.block_sections.push((snap.block_deltas.len(), payload)),
                    (_, payload) => decode_deltas(&payload, &mut snap.block_deltas),
                }
            }
            for off in h.player_offsets {
                let payload = shard.read_payload_at(off)?;
                if let Some(ps) = decode_player(&payload) {
                    snap.players.insert(ps.uuid, ps);
                }
            }
        }

        Ok(snap)
    }

    /// Read ONLY tenant metadata (used for Server List Ping WITHOUT waking the world!).
    pub fn load_tenant_meta_only(&self, tenant_hash: u64) -> StorageResult<Option<PersistedTenantMeta>> {
        let mut shard = self.shard_for(tenant_hash).lock();
        let Some(off) = shard.meta_offsets.get(&tenant_hash).copied() else {
            return Ok(None);
        };
        let payload = shard.read_payload_at(off)?;
        Ok(decode_meta(&payload))
    }

    pub fn known_tenant_count(&self) -> usize {
        self.shards.iter().map(|s| s.lock().meta_offsets.len()).sum()
    }

    pub fn tenant_exists(&self, tenant_hash: u64) -> bool {
        self.shard_for(tenant_hash)
            .lock()
            .meta_offsets
            .contains_key(&tenant_hash)
    }

    /// Whether anything is kept of a tenant, even if its metadata is missing.
    pub fn has_records(&self, tenant_hash: u64) -> bool {
        let shard = self.shard_for(tenant_hash).lock();
        shard.meta_offsets.contains_key(&tenant_hash) || shard.history.contains_key(&tenant_hash)
    }

    pub fn delete_tenant(&self, tenant_hash: u64) -> StorageResult<bool> {
        let mut shard = self.shard_for(tenant_hash).lock();
        let existed = shard.meta_offsets.contains_key(&tenant_hash)
            || shard.history.contains_key(&tenant_hash);
        if existed {
            shard.append_record(KIND_TENANT_DELETE, tenant_hash, &[])?;
            shard.file.flush()?;
        }
        Ok(existed)
    }

    /// Paginated listing of persisted tenant metadata.
    /// Fast even at 1,000,000 worlds: O(limit) when `search` is empty; O(1) exact-host fast path
    /// plus bounded scan when searching.
    pub fn list_tenant_metas(
        &self,
        search: &str,
        offset: usize,
        limit: usize,
    ) -> Vec<(u64, PersistedTenantMeta)> {
        let limit = limit.clamp(1, 200);
        let q = search.trim().to_ascii_lowercase();
        let mut out = Vec::with_capacity(limit);

        // Exact host fast path
        if !q.is_empty() {
            let exact_h = Self::tenant_hash(&q);
            if let Ok(Some(meta)) = self.load_tenant_meta_only(exact_h) {
                if offset == 0 {
                    out.push((exact_h, meta));
                }
                if out.len() >= limit {
                    return out;
                }
            }
        }

        let mut skipped = 0usize;
        let max_scan_when_searching = 10_000usize;
        let mut scanned = 0usize;

        for s in &self.shards {
            let mut shard = s.lock();
            if q.is_empty() {
                let len = shard.meta_offsets.len();
                if skipped + len <= offset {
                    skipped += len;
                    continue;
                }
                let need_skip = offset.saturating_sub(skipped);
                let entries: Vec<(u64, u64)> = shard
                    .meta_offsets
                    .iter()
                    .skip(need_skip)
                    .take(limit - out.len())
                    .map(|(&h, &off)| (h, off))
                    .collect();
                skipped += need_skip;
                for (h, off) in entries {
                    if let Ok(payload) = shard.read_payload_at(off) {
                        if let Some(meta) = decode_meta(&payload) {
                            out.push((h, meta));
                        }
                    }
                }
                if out.len() >= limit {
                    break;
                }
            } else {
                let entries: Vec<(u64, u64)> = shard
                    .meta_offsets
                    .iter()
                    .take(max_scan_when_searching.saturating_sub(scanned))
                    .map(|(&h, &off)| (h, off))
                    .collect();
                for (h, off) in entries {
                    scanned += 1;
                    if out.iter().any(|(eh, _)| *eh == h) {
                        continue;
                    }
                    if let Ok(payload) = shard.read_payload_at(off) {
                        if let Some(meta) = decode_meta(&payload) {
                            if meta.host.to_ascii_lowercase().contains(&q)
                                || meta.motd.to_ascii_lowercase().contains(&q)
                            {
                                if skipped < offset {
                                    skipped += 1;
                                } else {
                                    out.push((h, meta));
                                    if out.len() >= limit {
                                        return out;
                                    }
                                }
                            }
                        }
                    }
                    if scanned >= max_scan_when_searching {
                        return out;
                    }
                }
            }
        }

        out
    }

    pub fn total_disk_bytes(&self) -> u64 {
        self.shards.iter().map(|s| s.lock().write_pos).sum()
    }

    pub fn root_path(&self) -> &Path {
        &self.root
    }
}

fn encode_meta(buf: &mut Vec<u8>, meta: &PersistedTenantMeta) {
    write_str(buf, &meta.host);
    buf.extend_from_slice(&meta.seed.to_le_bytes());
    buf.push(meta.gamemode);
    buf.extend_from_slice(&meta.max_players.to_le_bytes());
    buf.extend_from_slice(&meta.world_age.to_le_bytes());
    buf.extend_from_slice(&meta.time_of_day.to_le_bytes());
    write_str(buf, &meta.motd);
    buf.push(meta.level_type);
}

fn write_str(buf: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    let len = b.len().min(u16::MAX as usize) as u16;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&b[..len as usize]);
}

fn read_str(data: &[u8], pos: &mut usize) -> Option<String> {
    if *pos + 2 > data.len() {
        return None;
    }
    let len = u16::from_le_bytes([data[*pos], data[*pos + 1]]) as usize;
    *pos += 2;
    if *pos + len > data.len() {
        return None;
    }
    let s = std::str::from_utf8(&data[*pos..*pos + len]).ok()?.to_string();
    *pos += len;
    Some(s)
}

fn decode_meta(data: &[u8]) -> Option<PersistedTenantMeta> {
    let mut pos = 0;
    let host = read_str(data, &mut pos)?;
    if pos + 27 > data.len() {
        return None;
    }
    let seed = u64::from_le_bytes(data[pos..pos + 8].try_into().ok()?);
    pos += 8;
    let gamemode = data[pos];
    pos += 1;
    let max_players = u16::from_le_bytes(data[pos..pos + 2].try_into().ok()?);
    pos += 2;
    let world_age = i64::from_le_bytes(data[pos..pos + 8].try_into().ok()?);
    pos += 8;
    let time_of_day = i64::from_le_bytes(data[pos..pos + 8].try_into().ok()?);
    pos += 8;
    let motd = read_str(data, &mut pos)?;
    Some(PersistedTenantMeta {
        host,
        seed,
        gamemode,
        max_players,
        world_age,
        time_of_day,
        motd,
        // Records written before the field existed end here.
        level_type: data.get(pos).copied().unwrap_or(0),
    })
}

fn decode_deltas(data: &[u8], out: &mut Vec<(BlockPos, u16)>) {
    if data.len() < 4 {
        return;
    }
    let count = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
    let mut pos = 4;
    out.reserve(count);
    for _ in 0..count {
        if pos + 12 > data.len() {
            break;
        }
        let x = i32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
        let y = i16::from_le_bytes(data[pos + 4..pos + 6].try_into().unwrap()) as i32;
        let z = i32::from_le_bytes(data[pos + 6..pos + 10].try_into().unwrap());
        let st = u16::from_le_bytes(data[pos + 10..pos + 12].try_into().unwrap());
        out.push((BlockPos::new(x, y, z), st));
        pos += 12;
    }
}

fn decode_player(data: &[u8]) -> Option<PersistedPlayerState> {
    if data.len() < 50 {
        return None;
    }
    let uuid = Uuid::from_bytes(data[0..16].try_into().ok()?);
    let x = f64::from_le_bytes(data[16..24].try_into().ok()?);
    let y = f64::from_le_bytes(data[24..32].try_into().ok()?);
    let z = f64::from_le_bytes(data[32..40].try_into().ok()?);
    let yaw = f32::from_le_bytes(data[40..44].try_into().ok()?);
    let pitch = f32::from_le_bytes(data[44..48].try_into().ok()?);
    let held_slot = data[48];
    let gamemode = data[49];
    Some(PersistedPlayerState {
        uuid,
        x,
        y,
        z,
        yaw,
        pitch,
        held_slot,
        gamemode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_restart_recovery() {
        let dir = std::env::temp_dir().join(format!("atomic_store_test_{}", Uuid::new_v4()));
        let h = AtomicStore::tenant_hash("alice.atomic.mc");
        {
            let store = AtomicStore::open(&dir, 4).unwrap();
            store
                .save_tenant_meta(
                    h,
                    &PersistedTenantMeta {
                        host: "alice.atomic.mc".into(),
                        seed: 999,
                        gamemode: 1,
                        max_players: 20,
                        world_age: 1200,
                        time_of_day: 6000,
                        motd: "Alice's World".into(),
                        level_type: 0,
                    },
                )
                .unwrap();
            store
                .append_block_deltas(h, &[(BlockPos::new(10, 70, -5), 4340)])
                .unwrap();
            store
                .save_player_state(
                    h,
                    &PersistedPlayerState {
                        uuid: Uuid::new_v4(),
                        x: 10.5,
                        y: 71.0,
                        z: -5.5,
                        yaw: 90.0,
                        pitch: 0.0,
                        held_slot: 8,
                        gamemode: 1,
                    },
                )
                .unwrap();
            store.flush_all().unwrap();
        }
        let store2 = AtomicStore::open(&dir, 4).unwrap();
        assert_eq!(store2.known_tenant_count(), 1);
        let snap = store2.load_tenant(h).unwrap();
        assert_eq!(snap.meta.unwrap().seed, 999);
        assert_eq!(snap.block_deltas, vec![(BlockPos::new(10, 70, -5), 4340)]);
        assert_eq!(snap.players.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

//! Two-tier Sparse-to-CoW Chunk Overlay + Global Bounded Wire Chunk Cache.
//!
//! Tier 0 (Unmodified chunk): 0 bytes per tenant!
//! Tier 1 (Sparse, 1..=128 block mutations): compact FxHashMap<u32, u16>.
//! Tier 2 (Materialized, >128 block mutations): CoW [Arc<ChunkSection>; 24] with SectionInterner.

use crate::blocks;
use crate::generator::{
    encode_procedural_chunk_direct, finish_chunk_packet, generate_chunk, procedural_block_at,
    GeneratedChunk,
};
use crate::section::{ChunkSection, SectionInterner};
use crate::{ChunkPos, NUM_SECTIONS, WORLD_MAX_Y, WORLD_MIN_Y};
use atomic_protocol::types::{BlockPos, PacketWriter};
use bytes::Bytes;
use dashmap::DashMap;
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Promotion threshold from Sparse delta map to Materialized CoW chunk sections.
pub const SPARSE_PROMOTION_THRESHOLD: usize = 128;

#[inline]
pub const fn pack_local_pos(lx: u8, y: i32, lz: u8) -> u32 {
    let y_off = (y - WORLD_MIN_Y) as u32;
    (y_off << 8) | ((lz as u32) << 4) | (lx as u32)
}

#[inline]
pub const fn unpack_local_pos(packed: u32) -> (usize, i32, usize) {
    let lx = (packed & 0xF) as usize;
    let lz = ((packed >> 4) & 0xF) as usize;
    let y = ((packed >> 8) as i32) + WORLD_MIN_Y;
    (lx, y, lz)
}

#[derive(Clone)]
pub enum ChunkOverlay {
    /// Compact sparse delta map for chunks with <= 128 block edits.
    Sparse(FxHashMap<u32, u16>),
    /// Full Copy-on-Write interned section array for heavily edited chunks.
    Materialized {
        sections: Box<[Arc<ChunkSection>; NUM_SECTIONS]>,
        /// Keep delta map too for O(edits) persistence & fast delta sync!
        deltas: FxHashMap<u32, u16>,
    },
}

impl ChunkOverlay {
    pub fn delta_count(&self) -> usize {
        match self {
            ChunkOverlay::Sparse(m) => m.len(),
            ChunkOverlay::Materialized { deltas, .. } => deltas.len(),
        }
    }

    pub fn estimated_bytes(&self) -> usize {
        match self {
            ChunkOverlay::Sparse(m) => 32 + m.capacity() * 8,
            ChunkOverlay::Materialized { sections, deltas } => {
                // Only count unique/non-shared section heap bytes approximately
                let sec_bytes: usize = sections
                    .iter()
                    .map(|s| {
                        let rc = Arc::strong_count(s).max(1);
                        (std::mem::size_of::<ChunkSection>() + s.heap_bytes()) / rc
                    })
                    .sum();
                192 + sec_bytes + deltas.capacity() * 8
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ScheduledBlockTick {
    pub pos: BlockPos,
    pub due_tick: u64,
}

/// Per-tenant world overlay containing ONLY player-modified chunks + scheduled block ticks.
/// An unmodified tenant world has `chunks.is_empty()` -> literally ~48 bytes in RAM!
pub struct TenantWorld {
    pub seed: u64,
    pub chunks: FxHashMap<ChunkPos, ChunkOverlay>,
    pub scheduled_ticks: VecDeque<ScheduledBlockTick>,
    pub dirty_deltas: Vec<(BlockPos, u16)>,
    pub total_mutations: u64,
}

impl TenantWorld {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            chunks: FxHashMap::default(),
            scheduled_ticks: VecDeque::new(),
            dirty_deltas: Vec::new(),
            total_mutations: 0,
        }
    }

    /// Rehydrate from persisted CoW deltas on wake-on-join.
    pub fn load_deltas(&mut self, deltas: &[(BlockPos, u16)]) {
        for &(pos, state) in deltas {
            if !(WORLD_MIN_Y..=WORLD_MAX_Y).contains(&pos.y) {
                continue;
            }
            let cpos = ChunkPos::from_block(pos.x, pos.z);
            let lx = pos.x.rem_euclid(16) as u8;
            let lz = pos.z.rem_euclid(16) as u8;
            let key = pack_local_pos(lx, pos.y, lz);
            let overlay = self
                .chunks
                .entry(cpos)
                .or_insert_with(|| ChunkOverlay::Sparse(FxHashMap::default()));
            match overlay {
                ChunkOverlay::Sparse(map) => {
                    map.insert(key, state);
                }
                ChunkOverlay::Materialized { deltas, .. } => {
                    deltas.insert(key, state);
                }
            }
            self.total_mutations += 1;
        }
    }

    /// Query any block in the world (checks sparse/materialized overlay first, falls back to O(1) procedural terrain).
    #[inline]
    pub fn get_block(&self, pos: BlockPos) -> u16 {
        if !(WORLD_MIN_Y..=WORLD_MAX_Y).contains(&pos.y) {
            return blocks::AIR;
        }
        let cpos = ChunkPos::from_block(pos.x, pos.z);
        if let Some(overlay) = self.chunks.get(&cpos) {
            let lx = pos.x.rem_euclid(16);
            let lz = pos.z.rem_euclid(16);
            match overlay {
                ChunkOverlay::Sparse(map) => {
                    let key = pack_local_pos(lx as u8, pos.y, lz as u8);
                    if let Some(&state) = map.get(&key) {
                        return state;
                    }
                }
                ChunkOverlay::Materialized { sections, .. } => {
                    let sec_idx = ((pos.y - WORLD_MIN_Y) / 16) as usize;
                    let ly = ((pos.y - WORLD_MIN_Y) % 16) as usize;
                    return sections[sec_idx].get(lx as usize, ly, lz as usize);
                }
            }
        }
        procedural_block_at(self.seed, pos.x, pos.y, pos.z)
    }

    /// Apply a block mutation, promote to CoW Materialized if heavily edited, record dirty delta,
    /// and schedule gravity tick if Sand/Gravel!
    pub fn set_block(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> Option<u16> {
        if !(WORLD_MIN_Y..=WORLD_MAX_Y).contains(&pos.y) {
            return None;
        }
        let old = self.get_block(pos);
        if old == new_state {
            return None;
        }

        let cpos = ChunkPos::from_block(pos.x, pos.z);
        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
        let key = pack_local_pos(lx as u8, pos.y, lz as u8);

        let needs_promote = match self.chunks.get_mut(&cpos) {
            None => {
                let mut map = FxHashMap::default();
                map.insert(key, new_state);
                self.chunks.insert(cpos, ChunkOverlay::Sparse(map));
                false
            }
            Some(ChunkOverlay::Sparse(map)) => {
                map.insert(key, new_state);
                map.len() > SPARSE_PROMOTION_THRESHOLD
            }
            Some(ChunkOverlay::Materialized { sections, deltas }) => {
                deltas.insert(key, new_state);
                let sec_idx = ((pos.y - WORLD_MIN_Y) / 16) as usize;
                let ly = ((pos.y - WORLD_MIN_Y) % 16) as usize;
                // Copy-on-Write: clones ONLY this single 16x16x16 section if shared!
                let mut mutated = (*sections[sec_idx]).clone();
                mutated.set(lx, ly, lz, new_state);
                sections[sec_idx] = interner.intern(mutated);
                false
            }
        };

        if needs_promote {
            if let Some(ChunkOverlay::Sparse(deltas)) = self.chunks.remove(&cpos) {
                let mut chunk_gen = generate_chunk(self.seed, cpos, interner);
                for (&k, &st) in &deltas {
                    let (dlx, dy, dlz) = unpack_local_pos(k);
                    let sec_idx = ((dy - WORLD_MIN_Y) / 16) as usize;
                    let ly = ((dy - WORLD_MIN_Y) % 16) as usize;
                    let mut sec = (*chunk_gen.sections[sec_idx]).clone();
                    sec.set(dlx, ly, dlz, st);
                    chunk_gen.sections[sec_idx] = interner.intern(sec);
                }
                self.chunks.insert(
                    cpos,
                    ChunkOverlay::Materialized {
                        sections: Box::new(chunk_gen.sections),
                        deltas,
                    },
                );
            }
        }

        self.dirty_deltas.push((pos, new_state));
        self.total_mutations += 1;

        // Genuine gravity block scheduling: if Sand/Gravel placed above air, or block broken beneath Sand/Gravel
        if blocks::is_gravity_block(new_state) && pos.y > WORLD_MIN_Y + 1 {
            self.scheduled_ticks.push_back(ScheduledBlockTick {
                pos,
                due_tick: current_tick + 2,
            });
        }
        if blocks::is_air(new_state) && pos.y < WORLD_MAX_Y {
            let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
            if blocks::is_gravity_block(self.get_block(above)) {
                self.scheduled_ticks.push_back(ScheduledBlockTick {
                    pos: above,
                    due_tick: current_tick + 2,
                });
            }
        }

        Some(old)
    }

    /// Process due scheduled block ticks (falling sand/gravel physics). Returns resulting block updates.
    pub fn process_scheduled_ticks(
        &mut self,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> Vec<(BlockPos, u16)> {
        let mut updates = Vec::new();
        let mut remaining = self.scheduled_ticks.len();
        while remaining > 0 {
            remaining -= 1;
            let Some(tick) = self.scheduled_ticks.pop_front() else {
                break;
            };
            if tick.due_tick > current_tick {
                self.scheduled_ticks.push_back(tick);
                continue;
            }
            let st = self.get_block(tick.pos);
            if blocks::is_gravity_block(st) && tick.pos.y > WORLD_MIN_Y + 1 {
                let below = BlockPos::new(tick.pos.x, tick.pos.y - 1, tick.pos.z);
                if blocks::is_air(self.get_block(below)) {
                    self.set_block(tick.pos, blocks::AIR, current_tick, interner);
                    self.set_block(below, st, current_tick, interner);
                    updates.push((tick.pos, blocks::AIR));
                    updates.push((below, st));
                }
            }
        }
        updates
    }

    pub fn take_dirty_deltas(&mut self) -> Vec<(BlockPos, u16)> {
        std::mem::take(&mut self.dirty_deltas)
    }

    pub fn estimated_ram_bytes(&self) -> usize {
        let chunk_bytes: usize = self.chunks.values().map(|c| c.estimated_bytes()).sum();
        std::mem::size_of::<Self>()
            + self.chunks.capacity() * 48
            + chunk_bytes
            + self.dirty_deltas.capacity() * 16
            + self.scheduled_ticks.capacity() * 24
    }

    /// Encode chunk `(cx, cz)` for Minecraft 1.21.8 `LevelChunkWithLight` wire format.
    /// Uses global shared wire cache for unmodified chunks (zero CPU + zero copy!).
    pub fn encode_chunk_packet(
        &self,
        pos: ChunkPos,
        compression: Option<usize>,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) -> Bytes {
        match self.chunks.get(&pos) {
            None => wire_cache.get_or_encode_unmodified(self.seed, pos, compression, interner),
            Some(ChunkOverlay::Sparse(deltas)) => {
                let mut chunk_gen = generate_chunk(self.seed, pos, interner);
                // Apply sparse deltas to affected sections only
                for (&k, &st) in deltas {
                    let (dlx, dy, dlz) = unpack_local_pos(k);
                    let sec_idx = ((dy - WORLD_MIN_Y) / 16) as usize;
                    let ly = ((dy - WORLD_MIN_Y) % 16) as usize;
                    let mut sec = (*chunk_gen.sections[sec_idx]).clone();
                    sec.set(dlx, ly, dlz, st);
                    chunk_gen.sections[sec_idx] = Arc::new(sec);
                    let h_idx = (dlz << 4) | dlx;
                    if !blocks::is_air(st) && (dy as i16) > chunk_gen.surface_heights[h_idx] {
                        chunk_gen.surface_heights[h_idx] = dy as i16;
                    }
                }
                encode_generated_chunk_packet(pos, &chunk_gen, compression)
            }
            Some(ChunkOverlay::Materialized { sections, .. }) => {
                // Compute compact heightmap (default 80 fast approximation or exact)
                let chunk_gen = GeneratedChunk {
                    sections: (**sections).clone(),
                    surface_heights: [72; 256],
                };
                encode_generated_chunk_packet(pos, &chunk_gen, compression)
            }
        }
    }
}

/// Encode `LevelChunkWithLight` (MC 1.21.8 / proto 772) packet from materialized/sparse sections.
pub fn encode_generated_chunk_packet(
    pos: ChunkPos,
    chunk: &GeneratedChunk,
    compression: Option<usize>,
) -> Bytes {
    let mut sec_writer = PacketWriter::with_capacity(10_000);
    for sec in &chunk.sections {
        sec.encode_wire(&mut sec_writer);
    }
    finish_chunk_packet(pos, &chunk.surface_heights, &sec_writer.buf, compression)
}

/// Snapshot of a single chunk's overlay so chunk wire encoding can run completely lock-free!
pub enum ChunkOverlaySnapshot {
    Unmodified,
    Sparse(Vec<(u32, u16)>),
    Materialized(Box<[Arc<ChunkSection>; NUM_SECTIONS]>),
}

impl TenantWorld {
    /// Cheap lock-free snapshot of chunk overlay (returns `Unmodified` with 0 allocs for 99%+ of chunks!).
    pub fn snapshot_chunk_overlay(&self, pos: ChunkPos) -> ChunkOverlaySnapshot {
        match self.chunks.get(&pos) {
            None => ChunkOverlaySnapshot::Unmodified,
            Some(ChunkOverlay::Sparse(m)) => {
                ChunkOverlaySnapshot::Sparse(m.iter().map(|(&k, &v)| (k, v)).collect())
            }
            Some(ChunkOverlay::Materialized { sections, .. }) => {
                ChunkOverlaySnapshot::Materialized(sections.clone())
            }
        }
    }
}

/// Encode a chunk completely lock-free from a `ChunkOverlaySnapshot` (safe to run on Rayon pool!).
pub fn encode_chunk_from_snapshot(
    seed: u64,
    pos: ChunkPos,
    snap: &ChunkOverlaySnapshot,
    compression: Option<usize>,
    interner: &SectionInterner,
    wire_cache: &SharedChunkWireCache,
) -> Bytes {
    match snap {
        ChunkOverlaySnapshot::Unmodified => {
            wire_cache.get_or_encode_unmodified(seed, pos, compression, interner)
        }
        ChunkOverlaySnapshot::Sparse(deltas) => {
            let mut chunk_gen = generate_chunk(seed, pos, interner);
            for &(k, st) in deltas {
                let (dlx, dy, dlz) = unpack_local_pos(k);
                let sec_idx = ((dy - WORLD_MIN_Y) / 16) as usize;
                let ly = ((dy - WORLD_MIN_Y) % 16) as usize;
                let mut sec = (*chunk_gen.sections[sec_idx]).clone();
                sec.set(dlx, ly, dlz, st);
                chunk_gen.sections[sec_idx] = Arc::new(sec);
                let h_idx = (dlz << 4) | dlx;
                if !blocks::is_air(st) && (dy as i16) > chunk_gen.surface_heights[h_idx] {
                    chunk_gen.surface_heights[h_idx] = dy as i16;
                }
            }
            encode_generated_chunk_packet(pos, &chunk_gen, compression)
        }
        ChunkOverlaySnapshot::Materialized(sections) => {
            let chunk_gen = GeneratedChunk {
                sections: (**sections).clone(),
                surface_heights: [72; 256],
            };
            encode_generated_chunk_packet(pos, &chunk_gen, compression)
        }
    }
}

/// Bounded global cache of pre-encoded unmodified chunk wire packets keyed by `(seed, cx, cz)`.
/// Enables zero-CPU, zero-copy chunk streaming across tenants sharing template seeds or rejoining players!
pub struct SharedChunkWireCache {
    max_entries: usize,
    map: DashMap<(u64, i32, i32), Bytes, FxBuildHasher>,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
}

impl SharedChunkWireCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries,
            map: DashMap::with_capacity_and_hasher(max_entries.min(8192), FxBuildHasher),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    pub fn get_or_encode_unmodified(
        &self,
        seed: u64,
        pos: ChunkPos,
        compression: Option<usize>,
        _interner: &SectionInterner,
    ) -> Bytes {
        let key = (seed, pos.x, pos.z);
        if let Some(hit) = self.map.get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return hit.value().clone();
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let pkt = encode_procedural_chunk_direct(seed, pos, compression);
        if self.max_entries > 0 {
            if self.map.len() >= self.max_entries {
                // Fast bounded eviction: clear half of one shard rather than scanning globally
                let mut to_remove = Vec::with_capacity(64);
                for entry in self.map.iter().take(64) {
                    to_remove.push(*entry.key());
                }
                for k in to_remove {
                    self.map.remove(&k);
                }
            }
            self.map.insert(key, pkt.clone());
        }
        pkt
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_to_materialized_cow_and_gravity() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::new(12345);
        let p = BlockPos::new(5, 100, 5);
        assert_eq!(world.get_block(p), blocks::AIR);

        // Place sand at y=100 over air -> schedules gravity tick!
        world.set_block(p, blocks::SAND, 10, &interner);
        assert_eq!(world.get_block(p), blocks::SAND);
        assert_eq!(world.scheduled_ticks.len(), 1);

        let updates = world.process_scheduled_ticks(12, &interner);
        assert_eq!(updates.len(), 2);
        assert_eq!(world.get_block(p), blocks::AIR);
        assert_eq!(world.get_block(BlockPos::new(5, 99, 5)), blocks::SAND);

        // Promote chunk to Materialized CoW (> 128 edits)
        for i in 0..140 {
            world.set_block(
                BlockPos::new(i % 16, 110 + (i / 16), 0),
                blocks::DIAMOND_BLOCK,
                20,
                &interner,
            );
        }
        let cpos = ChunkPos::new(0, 0);
        assert!(matches!(
            world.chunks.get(&cpos),
            Some(ChunkOverlay::Materialized { .. })
        ));
        assert_eq!(world.get_block(BlockPos::new(0, 110, 0)), blocks::DIAMOND_BLOCK);
    }
}

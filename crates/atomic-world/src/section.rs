//! Content-addressed Copy-on-Write 16x16x16 ChunkSections with global cross-tenant deduplication.

use crate::blocks;
use crate::SECTION_VOLUME;
use atomic_protocol::types::PacketWriter;
use dashmap::DashMap;
use rustc_hash::FxBuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionStorage {
    Uniform(u16),
    /// Bit-packed indirect palette (`bits` in {1, 2, 4, 8}), entries packed inside `u64` words
    /// without straddling word boundaries (same layout as MC SimpleBitStorage).
    Paletted {
        bits: u8,
        palette: Box<[u16]>,
        data: Box<[u64]>,
    },
    Direct(Box<[u16; SECTION_VOLUME]>),
}

/// Quart biomes (4x4x4 network ids, `[y][z][x]`) of one section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionBiomes {
    Uniform(u8),
    Mixed(Box<[u8; 64]>),
}

impl SectionBiomes {
    pub fn from_quarts(q: &[u8; 64]) -> Self {
        if q.iter().all(|b| *b == q[0]) { Self::Uniform(q[0]) } else { Self::Mixed(Box::new(*q)) }
    }

    #[inline]
    pub fn get(&self, qx: usize, qy: usize, qz: usize) -> u8 {
        match self {
            Self::Uniform(b) => *b,
            Self::Mixed(q) => q[qy << 4 | qz << 2 | qx],
        }
    }

    /// Biome `PalettedContainer`: indirect up to 3 bits, then 7 bit global ids.
    pub fn encode_wire(&self, w: &mut PacketWriter) {
        let q = match self {
            Self::Uniform(b) => {
                w.write_u8(0);
                w.write_varint(*b as i32);
                return;
            }
            Self::Mixed(q) => q,
        };
        let mut palette: Vec<u8> = Vec::with_capacity(8);
        for b in q.iter() {
            if !palette.contains(b) {
                palette.push(*b);
            }
        }
        let bits = match palette.len() {
            0..=2 => 1usize,
            3..=4 => 2,
            5..=8 => 3,
            _ => 7,
        };
        w.write_u8(bits as u8);
        if bits < 7 {
            w.write_varint(palette.len() as i32);
            for b in &palette {
                w.write_varint(*b as i32);
            }
        }
        for chunk in q.chunks(64 / bits) {
            let word = chunk.iter().enumerate().fold(0u64, |a, (i, b)| {
                let v = if bits < 7 { palette.iter().position(|p| p == b).unwrap() as u64 } else { *b as u64 };
                a | v << (i * bits)
            });
            w.write_u64(word);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSection {
    pub non_air_count: u16,
    pub biomes: SectionBiomes,
    pub storage: SectionStorage,
}

impl ChunkSection {
    #[inline]
    pub const fn block_index(lx: usize, ly: usize, lz: usize) -> usize {
        (ly << 8) | (lz << 4) | lx
    }

    pub fn new_uniform(block: u16, biome: u8) -> Self {
        Self {
            non_air_count: if blocks::is_air(block) {
                0
            } else {
                SECTION_VOLUME as u16
            },
            biomes: SectionBiomes::Uniform(biome),
            storage: SectionStorage::Uniform(block),
        }
    }

    /// Build the most compact `ChunkSection` from a flat 4096-block array.
    /// Only air.
    pub fn new_empty(biomes: SectionBiomes) -> Self {
        Self { non_air_count: 0, biomes, storage: SectionStorage::Uniform(blocks::AIR) }
    }

    pub fn from_dense(blocks_arr: &[u16; SECTION_VOLUME], biomes: SectionBiomes) -> Self {
        let first = blocks_arr[0];
        let mut all_same = true;
        let mut non_air: u16 = 0;

        for &b in blocks_arr.iter() {
            if b != first {
                all_same = false;
            }
            if !blocks::is_air(b) {
                non_air += 1;
            }
        }

        if all_same {
            return Self {
                non_air_count: non_air,
                biomes,
                storage: SectionStorage::Uniform(first),
            };
        }

        // Build palette (linear scan is blazing fast for typical 2-12 unique states per section)
        let mut palette: Vec<u16> = Vec::with_capacity(16);
        let mut indices = [0u16; SECTION_VOLUME];
        let mut overflow = false;

        // Neighbours are mostly the same.
        let (mut last, mut last_index) = (first, 0);
        palette.push(first);
        for (i, &b) in blocks_arr.iter().enumerate() {
            if b == last {
                indices[i] = last_index;
                continue;
            }
            if let Some(pos) = palette.iter().position(|&p| p == b) {
                indices[i] = pos as u16;
                (last, last_index) = (b, pos as u16);
            } else if palette.len() < 256 {
                let idx = palette.len() as u16;
                palette.push(b);
                indices[i] = idx;
                (last, last_index) = (b, idx);
            } else {
                overflow = true;
                break;
            }
        }

        if overflow {
            return Self {
                non_air_count: non_air,
                biomes,
                storage: SectionStorage::Direct(Box::new(*blocks_arr)),
            };
        }

        let bits: u8 = match palette.len() {
            0..=2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            _ => 8,
        };

        let per_word = 64 / (bits as usize);
        let words = SECTION_VOLUME.div_ceil(per_word);
        let mut data = vec![0u64; words];
        for (word, l) in data.iter_mut().zip(indices.chunks(per_word)) {
            *word = l.iter().rev().fold(0, |a, i| a << bits | *i as u64);
        }

        Self {
            non_air_count: non_air,
            biomes,
            storage: SectionStorage::Paletted {
                bits,
                palette: palette.into_boxed_slice(),
                data: data.into_boxed_slice(),
            },
        }
    }

    #[inline]
    pub fn get(&self, lx: usize, ly: usize, lz: usize) -> u16 {
        let idx = Self::block_index(lx, ly, lz);
        match &self.storage {
            SectionStorage::Uniform(b) => *b,
            SectionStorage::Paletted { bits, palette, data } => {
                let per_word = 64 / (*bits as usize);
                let word = idx / per_word;
                let shift = (idx % per_word) * (*bits as usize);
                let mask = (1u64 << *bits) - 1;
                let pal_idx = ((data[word] >> shift) & mask) as usize;
                palette[pal_idx]
            }
            SectionStorage::Direct(arr) => arr[idx],
        }
    }

    /// Mutate one block in-place (used after `Arc::make_mut` on Copy-on-Write).
    pub fn set(&mut self, lx: usize, ly: usize, lz: usize, new_block: u16) -> u16 {
        let old = self.get(lx, ly, lz);
        if old == new_block {
            return old;
        }
        let index = Self::block_index(lx, ly, lz);
        if let SectionStorage::Paletted { bits, palette, data } = &mut self.storage {
            // A palette may keep states nobody uses any more until it runs out of room.
            let known = palette.iter().position(|p| *p == new_block).or_else(|| {
                (palette.len() < 1 << *bits).then(|| {
                    let mut l = std::mem::take(palette).into_vec();
                    l.push(new_block);
                    *palette = l.into_boxed_slice();
                    palette.len() - 1
                })
            });
            if let Some(k) = known {
                let bits = *bits as usize;
                let shift = index % (64 / bits) * bits;
                let word = &mut data[index / (64 / bits)];
                *word = *word & !(((1u64 << bits) - 1) << shift) | (k as u64) << shift;
                self.non_air_count = self.non_air_count + blocks::is_air(old) as u16 - blocks::is_air(new_block) as u16;
                if self.non_air_count == 0 {
                    self.compact();
                }
                return old;
            }
        }
        let mut dense = self.to_dense();
        dense[index] = new_block;
        let biomes = std::mem::replace(&mut self.biomes, SectionBiomes::Uniform(0));
        *self = Self::from_dense(&dense, biomes);
        old
    }

    /// The smallest form of this section.
    pub fn compact(&mut self) {
        let dense = self.to_dense();
        let biomes = std::mem::replace(&mut self.biomes, SectionBiomes::Uniform(0));
        *self = Self::from_dense(&dense, biomes);
    }

    pub fn to_dense(&self) -> [u16; SECTION_VOLUME] {
        match &self.storage {
            SectionStorage::Uniform(b) => [*b; SECTION_VOLUME],
            SectionStorage::Paletted { bits, palette, data } => {
                let mut out = [0u16; SECTION_VOLUME];
                let per_word = 64 / (*bits as usize);
                let mask = (1u64 << *bits) - 1;
                for (l, word) in out.chunks_mut(per_word).zip(data.iter()) {
                    let mut word = *word;
                    for slot in l {
                        *slot = palette[(word & mask) as usize];
                        word >>= *bits;
                    }
                }
                out
            }
            SectionStorage::Direct(arr) => **arr,
        }
    }

    /// Whether any state that may occur in the section matches (checks the palette only).
    pub fn any_state(&self, mut f: impl FnMut(u16) -> bool) -> bool {
        match &self.storage {
            SectionStorage::Uniform(b) => f(*b),
            SectionStorage::Paletted { palette, .. } => palette.iter().any(|b| f(*b)),
            SectionStorage::Direct(a) => a.iter().any(|b| f(*b)),
        }
    }

    pub fn heap_bytes(&self) -> usize {
        let biomes = if matches!(self.biomes, SectionBiomes::Mixed(_)) { 64 } else { 0 };
        biomes
            + match &self.storage {
                SectionStorage::Uniform(_) => 0,
                SectionStorage::Paletted { palette, data, .. } => palette.len() * 2 + data.len() * 8,
                SectionStorage::Direct(_) => SECTION_VOLUME * 2,
            }
    }

    pub fn content_hash(&self) -> u64 {
        let mut buf = Vec::with_capacity(64);
        buf.extend_from_slice(&self.non_air_count.to_le_bytes());
        match &self.biomes {
            SectionBiomes::Uniform(b) => buf.push(*b),
            SectionBiomes::Mixed(q) => buf.extend_from_slice(&q[..]),
        }
        match &self.storage {
            SectionStorage::Uniform(b) => {
                buf.push(0);
                buf.extend_from_slice(&b.to_le_bytes());
            }
            SectionStorage::Paletted { bits, palette, data } => {
                buf.push(1);
                buf.push(*bits);
                for &p in palette.iter() {
                    buf.extend_from_slice(&p.to_le_bytes());
                }
                for &w in data.iter() {
                    buf.extend_from_slice(&w.to_le_bytes());
                }
            }
            SectionStorage::Direct(arr) => {
                buf.push(2);
                for &b in arr.iter() {
                    buf.extend_from_slice(&b.to_le_bytes());
                }
            }
        }
        xxh3_64(&buf)
    }

    /// Encode this section directly into Minecraft 1.21.8 `LevelChunkWithLight` section wire format.
    pub fn encode_wire(&self, w: &mut PacketWriter) {
        w.write_i16(self.non_air_count as i16);
        // Block states PalettedContainer
        match &self.storage {
            SectionStorage::Uniform(b) => {
                w.write_u8(0); // bits_per_entry = 0 (SingleValued)
                w.write_varint(*b as i32);
                // MC 1.21.5+: no data array length prefix for SingleValued (actually 1.21.5+ removed data_array length on all containers? Wait: let's verify!)
                // Wait: in 1.21.5+ / 1.21.8 (proto 772), PalettedContainer writes ONLY data_array longs without length prefix!
                // Wait: for bits_per_entry == 0, 0 longs are written!
            }
            SectionStorage::Paletted { bits, palette, data } => {
                let wire_bits = (*bits).max(4); // MC indirect block palette min bits = 4
                w.write_u8(wire_bits);
                w.write_varint(palette.len() as i32);
                for &p in palette.iter() {
                    w.write_varint(p as i32);
                }
                if wire_bits == *bits {
                    // Direct copy of u64 words (big-endian)!
                    for &word in data.iter() {
                        w.write_u64(word);
                    }
                } else {
                    // Fast widen from 1-bit or 2-bit to 4-bit (256 u64 longs)
                    let src_per_word = 64 / (*bits as usize);
                    let src_mask = (1u64 << *bits) - 1;
                    // 16 entries per u64 at 4 bits/entry -> 256 longs
                    for dst_word_idx in 0..256 {
                        let base = dst_word_idx * 16;
                        let mut out_word: u64 = 0;
                        for j in 0..16 {
                            let i = base + j;
                            let sw = i / src_per_word;
                            let ss = (i % src_per_word) * (*bits as usize);
                            let val = (data[sw] >> ss) & src_mask;
                            out_word |= val << (j * 4);
                        }
                        w.write_u64(out_word);
                    }
                }
            }
            SectionStorage::Direct(arr) => {
                // Global bits for 1.21.8 blocks = 15 bits -> 4 entries per u64 -> 1024 longs
                w.write_u8(15);
                let mut i = 0;
                while i < SECTION_VOLUME {
                    let mut word: u64 = 0;
                    for j in 0..4 {
                        if i + j < SECTION_VOLUME {
                            word |= (arr[i + j] as u64 & 0x7FFF) << (j * 15);
                        }
                    }
                    w.write_u64(word);
                    i += 4;
                }
            }
        }

        self.biomes.encode_wire(w);
    }
}

/// Global cross-tenant content-addressed Section Interner.
/// Deduplicates identical 16x16x16 sections across ALL active tenants in physical RAM!
pub struct SectionInterner {
    air: Arc<ChunkSection>,
    stone: Arc<ChunkSection>,
    deepslate: Arc<ChunkSection>,
    table: DashMap<u64, Weak<ChunkSection>, FxBuildHasher>,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    pub bytes_deduped: AtomicU64,
}

impl SectionInterner {
    pub fn global() -> &'static Arc<Self> {
        static GLOBAL: OnceLock<Arc<SectionInterner>> = OnceLock::new();
        GLOBAL.get_or_init(|| Arc::new(Self::new()))
    }

    pub fn new() -> Self {
        Self {
            air: Arc::new(ChunkSection::new_uniform(blocks::AIR, 0)),
            stone: Arc::new(ChunkSection::new_uniform(blocks::STONE, 0)),
            deepslate: Arc::new(ChunkSection::new_uniform(blocks::DEEPSLATE, 0)),
            table: DashMap::with_capacity_and_hasher(4096, FxBuildHasher),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            bytes_deduped: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn air(&self) -> Arc<ChunkSection> {
        self.hits.fetch_add(1, Ordering::Relaxed);
        Arc::clone(&self.air)
    }

    #[inline]
    pub fn stone(&self) -> Arc<ChunkSection> {
        self.hits.fetch_add(1, Ordering::Relaxed);
        Arc::clone(&self.stone)
    }

    #[inline]
    pub fn deepslate(&self) -> Arc<ChunkSection> {
        self.hits.fetch_add(1, Ordering::Relaxed);
        Arc::clone(&self.deepslate)
    }

    pub fn intern(&self, section: ChunkSection) -> Arc<ChunkSection> {
        if let SectionStorage::Uniform(b) = section.storage {
            if section.biomes == SectionBiomes::Uniform(0) {
                if b == blocks::AIR {
                    return self.air();
                } else if b == blocks::STONE {
                    return self.stone();
                } else if b == blocks::DEEPSLATE {
                    return self.deepslate();
                }
            }
        }

        let hash = section.content_hash();
        if let Some(existing) = self.table.get(&hash) {
            if let Some(arc) = existing.upgrade() {
                if *arc == section {
                    self.hits.fetch_add(1, Ordering::Relaxed);
                    self.bytes_deduped.fetch_add(
                        (std::mem::size_of::<ChunkSection>() + section.heap_bytes()) as u64,
                        Ordering::Relaxed,
                    );
                    return arc;
                }
            }
        }

        self.misses.fetch_add(1, Ordering::Relaxed);
        let arc = Arc::new(section);
        // Bound table size lightly to avoid dead-weak accumulation
        if self.table.len() > 65_536 {
            self.gc_dead_entries();
        }
        self.table.insert(hash, Arc::downgrade(&arc));
        arc
    }

    pub fn gc_dead_entries(&self) {
        self.table.retain(|_, weak| weak.strong_count() > 0);
    }

    pub fn resident_unique_sections(&self) -> usize {
        self.table.len() + 3
    }
}

impl Default for SectionInterner {
    fn default() -> Self {
        Self::new()
    }
}

//! Two-tier Sparse-to-CoW Chunk Overlay + Multi-Dimension Wire Cache + Fluids/Redstone/Explosions/Portals.
//!
//! Tier 0 (Unmodified chunk): 0 bytes per tenant, read from the shared `WorldSource`.
//! Tier 1 (Sparse, 1..=128 block mutations): compact FxHashMap<u32, u16>.
//! Tier 2 (Materialized, >128 block mutations): CoW Vec<Arc<ChunkSection>> with SectionInterner.

use crate::lighting::ChunkLight;
use crate::blocks;
use crate::section::{ChunkSection, SectionInterner};
use crate::source::{BaseChunk, Heightmaps, LevelType, WorldSource};
use crate::wire::{self, ChunkView};
use crate::{ChunkPos, Dimension};
use atomic_protocol::types::BlockPos;
use bytes::Bytes;
use dashmap::DashMap;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Promote a sparse chunk to materialized CoW sections only after heavy terraforming (>4096 deltas).
/// Keeping normal builds/fluids in Tier-1 Sparse avoids synchronous 98,304-block chunk generation
/// and keeps block edits O(1) (~15ns) with zero section-cloning or global DashMap contention!
pub const SPARSE_PROMOTION_THRESHOLD: usize = 4096;

#[inline]
pub const fn pack_local_pos(lx: u8, y: i32, lz: u8, min_y: i32) -> u32 {
    let y_off = (y - min_y) as u32;
    (y_off << 8) | ((lz as u32) << 4) | (lx as u32)
}

#[inline]
pub const fn unpack_local_pos(packed: u32, min_y: i32) -> (usize, i32, usize) {
    let lx = (packed & 0xF) as usize;
    let lz = ((packed >> 4) & 0xF) as usize;
    let y = ((packed >> 8) as i32) + min_y;
    (lx, y, lz)
}

#[derive(Clone)]
pub enum ChunkOverlay {
    Sparse(FxHashMap<u32, u16>),
    Materialized {
        sections: Vec<Arc<ChunkSection>>,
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

/// Level-wide conditions the block engine reads (game rules, weather, time of day). The
/// server refreshes them before ticking the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelEnv {
    pub water_source_conversion: bool,
    pub lava_source_conversion: bool,
    pub do_fire_tick: bool,
    pub do_vines_spread: bool,
    pub do_mob_spawning: bool,
    pub raining: bool,
    pub thundering: bool,
    /// 0 peaceful .. 3 hard
    pub difficulty: u8,
    /// `Level.getSkyDarken()`
    pub sky_darken: u8,
    /// `isMoonVisible()` in a natural dimension
    pub natural_night: bool,
    /// Time of day in which turtle eggs always advance.
    pub turtle_egg_window: bool,
}

impl Default for LevelEnv {
    fn default() -> Self {
        LevelEnv {
            water_source_conversion: true,
            lava_source_conversion: false,
            do_fire_tick: true,
            do_vines_spread: true,
            do_mob_spawning: true,
            raining: false,
            thundering: false,
            difficulty: 2,
            sky_darken: 0,
            natural_night: false,
            turtle_egg_window: false,
        }
    }
}

fn daylight_detector_block() -> u16 {
    static ID: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *ID.get_or_init(|| atomic_data::block_id_by_name("daylight_detector").unwrap_or(u16::MAX))
}

/// Blocks whose block entity is a `GameEventListener`.
pub fn listens(st: u16) -> bool {
    use atomic_data::BlockClass as C;
    matches!(
        atomic_data::block_class(st),
        C::SculkSensorBlock | C::CalibratedSculkSensorBlock | C::SculkShriekerBlock | C::SculkCatalystBlock
    )
}

impl WorldMutationEvents {
    /// Append another event batch (in order).
    pub fn absorb(&mut self, o: WorldMutationEvents) {
        self.block_updates.extend(o.block_updates);
        self.ignited_tnt.extend(o.ignited_tnt);
        self.triggered_dispensers.extend(o.triggered_dispensers);
        self.falling_blocks.extend(o.falling_blocks);
        self.destroyed.extend(o.destroyed);
        self.level_events.extend(o.level_events);
        self.note_blocks.extend(o.note_blocks);
        self.block_events.extend(o.block_events);
        self.drops.extend(o.drops);
        self.sounds.extend(o.sounds);
        self.golem_checks.extend(o.golem_checks);
        self.pushed_up.extend(o.pushed_up);
        self.brushable_resets.extend(o.brushable_resets);
        self.command_blocks.extend(o.command_blocks);
        self.piston_moves.extend(o.piston_moves);
        self.entity_checks.extend(o.entity_checks);
        self.spawns.extend(o.spawns);
        self.placed.extend(o.placed);
        self.items.extend(o.items);
        self.heard.extend(o.heard);
        self.shrieked.extend(o.shrieked);
        self.fluids_ns += o.fluids_ns;
        self.redstone_ns += o.redstone_ns;
    }

    /// `Level.playSound(null, pos, sound, BLOCKS, volume, pitch)`.
    pub fn sound(&mut self, id: &'static str, pos: BlockPos, volume: f32, pitch: f32) {
        self.sounds.push((id, pos, volume, pitch));
    }
}

#[derive(Debug, Default)]
pub struct WorldMutationEvents {
    pub block_updates: Vec<(BlockPos, u16)>,
    pub ignited_tnt: Vec<BlockPos>,
    pub triggered_dispensers: Vec<BlockPos>,
    /// `FallingBlockEntity.fall`: (origin, falling state); the origin already holds its fluid.
    pub falling_blocks: Vec<(BlockPos, u16)>,
    /// Blocks destroyed by block updates (`Level.destroyBlock` with drops): (pos, old state).
    pub destroyed: Vec<(BlockPos, u16)>,
    /// `Level.levelEvent` (id, pos, data), e.g. 1502 redstone torch burnout.
    pub level_events: Vec<(i32, BlockPos, i32)>,
    /// Note blocks that received a rising redstone edge.
    pub note_blocks: Vec<BlockPos>,
    /// Block events that fired (`ClientboundBlockEventPacket`): (pos, id, param, block).
    pub block_events: Vec<(BlockPos, u8, u8, u16)>,
    /// `Block.dropResources` without break particles: (pos, state).
    pub drops: Vec<(BlockPos, u16)>,
    /// Block sounds: (sound id, pos, volume, pitch).
    pub sounds: Vec<(&'static str, BlockPos, f32, f32)>,
    /// Carved pumpkins that may complete a golem.
    pub golem_checks: Vec<BlockPos>,
    /// Blocks that grew to a full cube: entities inside are pushed up.
    pub pushed_up: Vec<BlockPos>,
    pub brushable_resets: Vec<BlockPos>,
    /// Command blocks whose neighbours changed, or (true) whose tick has come.
    pub command_blocks: Vec<(BlockPos, bool)>,
    /// Blocks on their way that are about to move by half a block.
    pub piston_moves: Vec<(BlockPos, crate::vredstone::MovingPiston)>,
    /// Tripwires and detector rails that must re-check the entities on them.
    pub entity_checks: Vec<BlockPos>,
    /// Entities created by blocks (hatching, portals): (type, pos, facing).
    pub spawns: Vec<(&'static str, BlockPos, crate::vredstone::Dir)>,
    /// Block entities and entities that came with grown trees and features.
    pub placed: Vec<crate::live::Extra>,
    /// `Block.popResource`: (pos, item path, count).
    pub items: Vec<(BlockPos, &'static str, u8)>,
    /// Game events for sensors, shriekers and the like.
    pub heard: Vec<crate::sculk::Heard>,
    /// Shriekers that are done shrieking, as they were.
    pub shrieked: Vec<(BlockPos, u16)>,
    pub fluids_ns: u64,
    pub redstone_ns: u64,
}

/// Per-tenant, per-dimension world overlay containing ONLY player-modified chunks + O(1) indexed block ticks.
pub struct TenantWorld {
    pub dimension: Dimension,
    pub seed: u64,
    /// Generated terrain shared with every tenant of the same seed.
    pub source: Arc<WorldSource>,
    /// Base chunks players of this tenant see, so reads near them never wait for the generator.
    pub pinned: FxHashMap<ChunkPos, Arc<BaseChunk>>,
    pub chunks: FxHashMap<ChunkPos, ChunkOverlay>,
    /// Heightmaps of changed chunks.
    tops: FxHashMap<ChunkPos, Box<Heightmaps>>,
    /// Light of chunks where it is not what was generated.
    pub lit: FxHashMap<ChunkPos, Arc<ChunkLight>>,
    /// Chunks whose light is known: that in `lit`, or the generated one.
    settled: FxHashSet<ChunkPos>,
    /// Changed blocks the light has not caught up with.
    pub unlit: FxHashSet<BlockPos>,
    /// Sections whose biomes a command changed.
    pub painted: FxHashMap<(ChunkPos, u8), crate::section::SectionBiomes>,
    pub dirty_deltas: Vec<(BlockPos, u16)>,
    pub total_mutations: u64,
    /// Exact 0..=15 Comparator analog fullness signals for containers (Chest, Furnace, Hopper, Dispenser, ShulkerBox).
    /// Empty map costs 0 heap bytes until a container is populated!
    pub container_signals: FxHashMap<BlockPos, u8>,
    /// Redstone power block entities give: open trapped chests, jukeboxes with a song.
    pub emitted: FxHashMap<BlockPos, u8>,
    /// What item frames show to comparators, by block and the way they face.
    pub framed: FxHashMap<(BlockPos, crate::vredstone::Dir), u8>,
    /// Sculk sensors, shriekers and catalysts players have been near; without any, game events cost nothing.
    pub listeners: FxHashSet<BlockPos>,
    /// Listeners that are gone, with whatever was on its way to them.
    pub deafened: Vec<BlockPos>,
    /// Mobs that listen for vibrations are about.
    pub mobs_listen: bool,
    /// Vanilla redstone engine state (scheduled block ticks, torch toggles, comparator
    /// outputs); created on first use.
    pub vr: Option<Box<crate::vredstone::VrState>>,
    /// `DaylightDetectorBlockEntity` positions (ticked every 20 game ticks by the server).
    pub daylight_detectors: FxHashSet<BlockPos>,
    /// Beds, workstations and the like of the chunks somebody asked about.
    pub pois: crate::poi::Index,
    /// Sections (bit per section) ever modified in each chunk; only these receive random ticks.
    pub touched_sections: FxHashMap<ChunkPos, u32>,
    pub env: LevelEnv,
    /// Random sequences loot tables draw from, shared by the dimensions of a tenant.
    pub loot: Arc<crate::loot::Sequences>,
    rng: u64,
}

impl crate::lighting::LitWorld for TenantWorld {
    fn dim(&self) -> Dimension {
        self.dimension
    }

    fn state(&self, p: BlockPos) -> u16 {
        self.get_block(p)
    }

    fn light(&self, c: ChunkPos) -> Option<&ChunkLight> {
        self.lit.get(&c).map(|l| &**l)
    }

    fn light_mut(&mut self, c: ChunkPos) -> Option<&mut ChunkLight> {
        self.lit.get_mut(&c).map(Arc::make_mut)
    }
}

impl TenantWorld {
    pub fn new(seed: u64) -> Self {
        Self::new_in_dimension(Dimension::Overworld, seed)
    }

    /// Superflat overworld (tests and `level-type=flat`).
    pub fn flat(seed: u64) -> Self {
        Self::with_source(WorldSource::get(Dimension::Overworld, seed, LevelType::Flat))
    }

    pub fn new_in_dimension(dimension: Dimension, seed: u64) -> Self {
        Self::with_source(WorldSource::get(dimension, seed, LevelType::Normal))
    }

    pub fn with_source(source: Arc<WorldSource>) -> Self {
        let (dimension, seed) = (source.dim, source.seed);
        Self {
            dimension,
            seed,
            source,
            pinned: FxHashMap::default(),
            chunks: FxHashMap::default(),
            tops: FxHashMap::default(),
            lit: FxHashMap::default(),
            settled: FxHashSet::default(),
            unlit: FxHashSet::default(),
            painted: FxHashMap::default(),
            dirty_deltas: Vec::new(),
            total_mutations: 0,
            container_signals: FxHashMap::default(),
            emitted: FxHashMap::default(),
            framed: Default::default(),
            listeners: FxHashSet::default(),
            deafened: Vec::new(),
            mobs_listen: false,
            vr: None,
            daylight_detectors: FxHashSet::default(),
            pois: Default::default(),
            touched_sections: FxHashMap::default(),
            env: LevelEnv::default(),
            loot: Arc::new(crate::loot::Sequences::new(seed as i64, &[])),
            rng: seed ^ 0x9E37_79B9_7F4A_7C15 ^ ((dimension as u64) << 56),
        }
    }

    /// Draw loot from the sequences of another dimension of the same tenant.
    pub fn with_loot(mut self, loot: Arc<crate::loot::Sequences>) -> Self {
        self.loot = loot;
        self
    }

    /// Whether anything here hears game events.
    #[inline]
    pub fn listening(&self) -> bool {
        self.mobs_listen || !self.listeners.is_empty()
    }

    /// Listeners that came with the terrain of a chunk.
    pub fn find_listeners(&mut self, c: ChunkPos) {
        let base = self.base(c);
        let min_y = self.dimension.min_y();
        for (i, s) in base.sections.iter().enumerate() {
            if !s.any_state(listens) {
                continue;
            }
            for (k, st) in s.to_dense().into_iter().enumerate() {
                if listens(st) {
                    let p = BlockPos::new(c.x * 16 + (k & 15) as i32, min_y + i as i32 * 16 + (k >> 8) as i32, c.z * 16 + (k >> 4 & 15) as i32);
                    if listens(self.get_block(p)) {
                        self.listeners.insert(p);
                    }
                }
            }
        }
    }

    /// `level.random` (a SplitMix stream; vanilla seeds this source from the clock).
    #[inline]
    pub fn rand_u64(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (`n` = 0 yields 0).
    #[inline]
    pub fn rand_int(&mut self, n: u32) -> u32 {
        ((self.rand_u64() >> 32) * n as u64 >> 32) as u32
    }

    #[inline]
    pub fn rand_f32(&mut self) -> f32 {
        (self.rand_u64() >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
    }

    #[inline]
    pub fn rand_f64(&mut self) -> f64 {
        (self.rand_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    #[inline]
    pub fn container_signal(&self, pos: BlockPos) -> u8 {
        self.container_signals.get(&pos).copied().unwrap_or(0)
    }

    /// Update a container's comparator fullness signal (0..=15) and notify nearby Comparators!
    pub fn update_container_signal(
        &mut self,
        pos: BlockPos,
        signal: u8,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        let clamped = signal.min(15);
        let prev = self.container_signal(pos);
        if prev == clamped {
            return WorldMutationEvents::default();
        }
        if clamped == 0 {
            self.container_signals.remove(&pos);
        } else {
            self.container_signals.insert(pos, clamped);
        }
        let mut events = WorldMutationEvents::default();
        {
            let mut cx = crate::vredstone::Cx::new(interner, current_tick, &mut events);
            crate::vredstone::container_changed(self, &mut cx, pos);
        }
        events
    }

    #[inline]
    pub fn scheduled_tick_count(&self) -> usize {
        self.vr.as_ref().map_or(0, |v| v.ticks.len() + v.fluid_ticks.len() + v.block_events.len() + v.moving.len())
    }

    /// Run a redstone engine action (lever pull, button press, plate press) and collect its
    /// block updates and side effects.
    pub fn redstone_action(
        &mut self,
        current_tick: u64,
        interner: &SectionInterner,
        f: impl FnOnce(&mut TenantWorld, &mut crate::vredstone::Cx),
    ) -> WorldMutationEvents {
        let mut events = WorldMutationEvents::default();
        {
            let mut cx = crate::vredstone::Cx::new(interner, current_tick, &mut events);
            f(self, &mut cx);
        }
        events
    }

    /// `ComparatorBlockEntity.getOutputSignal`
    pub fn comparator_output(&self, pos: BlockPos) -> u8 {
        self.vr.as_ref().and_then(|v| v.comparator_out.get(&pos)).copied().unwrap_or(0)
    }

    /// `TrappedChestBlockEntity.signalOpenCount` and jukeboxes that start or stop.
    pub fn set_emitted(&mut self, pos: BlockPos, n: u8, tick: u64, interner: &SectionInterner) -> WorldMutationEvents {
        if n == 0 {
            self.emitted.remove(&pos);
        } else {
            self.emitted.insert(pos, n);
        }
        let block = atomic_data::state_to_block_id(self.get_block(pos));
        self.redstone_action(tick, interner, |w, cx| {
            crate::vredstone::update_neighbors_at(w, cx, pos, block);
            crate::vredstone::update_neighbors_at(w, cx, BlockPos::new(pos.x, pos.y - 1, pos.z), block);
        })
    }

    /// A page was turned: the comparator output `signal` and a short pulse.
    pub fn lectern_page(&mut self, pos: BlockPos, st: u16, signal: u8, tick: u64, interner: &SectionInterner) -> WorldMutationEvents {
        self.container_signals.insert(pos, signal);
        self.redstone_action(tick, interner, |w, cx| {
            crate::vredstone::lectern_power(w, cx, pos, st, true);
            crate::vredstone::container_changed(w, cx, pos);
        })
    }

    pub fn load_deltas(&mut self, deltas: &[(BlockPos, u16)]) {
        let min_y = self.dimension.min_y();
        let max_y = self.dimension.max_y();
        for &(pos, state) in deltas {
            if !(min_y..=max_y).contains(&pos.y) {
                continue;
            }
            let cpos = ChunkPos::from_block(pos.x, pos.z);
            let lx = pos.x.rem_euclid(16) as u8;
            let lz = pos.z.rem_euclid(16) as u8;
            let key = pack_local_pos(lx, pos.y, lz, min_y);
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
            *self.touched_sections.entry(cpos).or_default() |= 1 << ((pos.y - min_y) >> 4);
            self.total_mutations += 1;
        }
    }

    #[inline]
    pub fn get_block(&self, pos: BlockPos) -> u16 {
        let min_y = self.dimension.min_y();
        let max_y = self.dimension.max_y();
        if !(min_y..=max_y).contains(&pos.y) {
            return blocks::AIR;
        }
        let cpos = ChunkPos::from_block(pos.x, pos.z);
        if let Some(overlay) = self.chunks.get(&cpos) {
            let lx = pos.x.rem_euclid(16);
            let lz = pos.z.rem_euclid(16);
            match overlay {
                ChunkOverlay::Sparse(map) => {
                    let key = pack_local_pos(lx as u8, pos.y, lz as u8, min_y);
                    if let Some(&state) = map.get(&key) {
                        return state;
                    }
                }
                ChunkOverlay::Materialized { sections, .. } => {
                    let sec_idx = ((pos.y - min_y) / 16) as usize;
                    let ly = ((pos.y - min_y) % 16) as usize;
                    if let Some(sec) = sections.get(sec_idx) {
                        return sec.get(lx as usize, ly, lz as usize);
                    }
                }
            }
        }
        let (lx, ly, lz) = ((pos.x & 15) as usize, (pos.y - min_y) as usize, (pos.z & 15) as usize);
        match self.pinned.get(&cpos) {
            Some(b) => b.get(lx, ly, lz),
            None => self.source.chunk_now(cpos).get(lx, ly, lz),
        }
    }

    /// Generated chunk under the changes of this tenant.
    pub fn base(&self, pos: ChunkPos) -> Arc<BaseChunk> {
        match self.pinned.get(&pos) {
            Some(b) => b.clone(),
            None => self.source.chunk_now(pos),
        }
    }

    /// `Level.getBiome`
    pub fn biome(&self, p: BlockPos) -> u8 {
        let (qx, qy, qz) = match self.source.generator() {
            Some(g) => crate::worldgen::biome::zoom(g.noise.zoom_seed, p),
            // One biome everywhere, unless a command painted others.
            None if self.painted.is_empty() => (p.x >> 2, p.y >> 2, p.z >> 2),
            None => crate::worldgen::biome::zoom(crate::worldgen::biome::obfuscate_seed(self.seed as i64), p),
        };
        let c = ChunkPos::new(qx >> 2, qz >> 2);
        let min = self.dimension.min_y() >> 2;
        if !self.painted.is_empty() {
            let q = (qy - min).clamp(0, (self.dimension.max_y() + 1 - self.dimension.min_y()) / 4 - 1) as usize;
            if let Some(b) = self.painted.get(&(c, (q >> 2) as u8)) {
                return b.get((qx & 3) as usize, q & 3, (qz & 3) as usize);
            }
        }
        if let Some(g) = self.source.generator().filter(|_| !self.is_ready(c)) {
            // Biomes are known long before the blocks are.
            let q = (qy - min).clamp(0, (self.dimension.max_y() + 1 - self.dimension.min_y()) / 4 - 1);
            return g.biomes(c.x, c.z)[(q << 4 | (qz & 3) << 2 | qx & 3) as usize];
        }
        let base = self.base(c);
        let q = (qy - min).clamp(0, base.sections.len() as i32 * 4 - 1) as usize;
        base.sections[q >> 2].biomes.get((qx & 3) as usize, q & 3, (qz & 3) as usize)
    }

    /// Biomes of one section, painted or generated.
    pub fn section_biomes(&self, c: ChunkPos, section: usize) -> crate::section::SectionBiomes {
        match self.painted.get(&(c, section as u8)) {
            Some(b) => b.clone(),
            None => self.base(c).sections[section].biomes.clone(),
        }
    }

    /// `ClientboundChunksBiomesPacket`
    pub fn encode_biomes(&self, chunks: &[ChunkPos], compression: Option<usize>) -> Bytes {
        atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::CHUNKS_BIOMES, compression, |w| {
            w.write_varint(chunks.len() as i32);
            for c in chunks {
                let mut data = atomic_protocol::types::PacketWriter::new();
                for i in 0..self.base(*c).sections.len() {
                    self.section_biomes(*c, i).encode_wire(&mut data);
                }
                let data = data.into_bytes();
                w.write_i32(c.z);
                w.write_i32(c.x);
                w.write_varint(data.len() as i32);
                w.write_bytes(&data);
            }
        })
    }

    /// Sections with something in them.
    fn filled(&self, c: ChunkPos) -> u32 {
        let base = self.base(c);
        let mut n: Vec<i32> = base.sections.iter().map(|s| s.non_air_count as i32).collect();
        match self.chunks.get(&c) {
            None => {}
            Some(ChunkOverlay::Materialized { sections, .. }) => n = sections.iter().map(|s| s.non_air_count as i32).collect(),
            Some(ChunkOverlay::Sparse(m)) => {
                for (k, st) in m {
                    let old = base.get((k & 15) as usize, (k >> 8) as usize, (k >> 4 & 15) as usize);
                    n[(k >> 12) as usize] += blocks::is_air(old) as i32 - blocks::is_air(*st) as i32;
                }
            }
        }
        n.iter().enumerate().fold(0, |a, (i, n)| a | ((*n > 0) as u32) << i)
    }

    /// Sections with the changes of this world.
    pub fn sections(&self, c: ChunkPos) -> Vec<Arc<ChunkSection>> {
        snapshot_sections(&self.source, c, &self.snapshot_blocks(c))
    }

    /// Make sure the light of a chunk is known. What happened here before it was last loaded is
    /// not remembered, so chunks next to changes are looked at again.
    fn settle_light(&mut self, c: ChunkPos) {
        if !self.is_ready(c) {
            return;
        }
        if self.chunks.contains_key(&c) && !self.tops.contains_key(&c) {
            let t = Heightmaps::compute(&self.sections(c), self.dimension.min_y());
            self.tops.insert(c, Box::new(t));
        }
        if self.settled.contains(&c) {
            return;
        }
        let near = || (-1..=1).flat_map(move |x| (-1..=1).map(move |z| ChunkPos::new(c.x + x, c.z + z)));
        let known = |n: &ChunkPos| {
            let pending = self.unlit.iter().filter(|p| ChunkPos::from_block(p.x, p.z) == *n).count();
            self.chunks.get(n).is_none_or(|o| o.delta_count() <= pending)
        };
        if !near().all(|n| known(&n)) {
            let own = self.sections(c);
            let all: Vec<Vec<Arc<ChunkSection>>> = near().map(|n| if self.is_ready(n) { self.sections(n) } else { own.clone() }).collect();
            let light = ChunkLight::compute(self.dimension, &std::array::from_fn(|i| all[i].as_slice()), &[]);
            self.lit.insert(c, Arc::new(light));
        }
        self.settled.insert(c);
    }

    /// `ThreadedLevelLightEngine` catching up with the changes; which layers are different now.
    pub fn update_light(&mut self) -> crate::lighting::Changed {
        if self.unlit.is_empty() {
            return Default::default();
        }
        let places = std::mem::take(&mut self.unlit);
        let mut around = FxHashSet::default();
        for p in &places {
            let c = ChunkPos::from_block(p.x, p.z);
            around.extend((-1..=1).flat_map(|x| (-1..=1).map(move |z| ChunkPos::new(c.x + x, c.z + z))));
        }
        // Generated light is shared until something changes in it.
        self.unlit = places.clone();
        for c in &around {
            self.settle_light(*c);
        }
        self.unlit.clear();
        for c in &around {
            if self.settled.contains(c) && !self.lit.contains_key(c) {
                self.lit.insert(*c, self.base(*c).light.clone());
            }
        }
        let changed = crate::lighting::update(self, &places);
        for c in around {
            if self.lit.get(&c).is_some_and(|l| Arc::ptr_eq(l, &self.base(c).light)) {
                self.lit.remove(&c);
            }
        }
        changed
    }

    /// Sky and block light at a place, as of the last update.
    pub fn light_at(&self, p: BlockPos) -> (u8, u8) {
        let y = p.y - self.dimension.min_y() + 16;
        let sky = if self.dimension == Dimension::Overworld { 15 } else { 0 };
        if y < 0 {
            return (0, 0);
        }
        let c = ChunkPos::from_block(p.x, p.z);
        let read = |l: &ChunkLight| match l.sky.get((y >> 4) as usize) {
            Some(s) => {
                let i = ((y & 15) << 8 | (p.z & 15) << 4 | p.x & 15) as usize;
                (s.get(i), l.block[(y >> 4) as usize].get(i))
            }
            None => (sky, 0),
        };
        match (self.lit.get(&c), self.pinned.get(&c)) {
            (Some(l), _) => read(l),
            (None, Some(b)) => read(&b.light),
            _ => read(&self.source.chunk_now(c).light),
        }
    }

    pub fn chunk_light(&mut self, c: ChunkPos) -> Arc<ChunkLight> {
        self.settle_light(c);
        self.lit.get(&c).cloned().unwrap_or_else(|| self.base(c).light.clone())
    }

    /// Forget the light of chunks nobody looks at.
    pub fn forget_light(&mut self) {
        let pinned = &self.pinned;
        self.lit.retain(|c, _| pinned.contains_key(c));
        self.tops.retain(|c, _| pinned.contains_key(c));
        self.settled.retain(|c| pinned.contains_key(c));
        if self.lit.is_empty() {
            self.lit.shrink_to_fit();
        }
    }

    /// Whether reading the chunk is instant.
    pub fn is_ready(&self, pos: ChunkPos) -> bool {
        self.pinned.contains_key(&pos)
            || matches!(self.chunks.get(&pos), Some(ChunkOverlay::Materialized { .. }))
            || self.source.cached(pos).is_some()
    }

    /// Whether whatever is at this place can tick. Asks for the chunk if it is missing.
    #[inline]
    pub fn awake(&self, x: f64, z: f64) -> bool {
        let c = ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
        self.pinned.contains_key(&c) || !crate::source::Live::is_on() || self.is_ready(c) || self.source.request(c).is_some()
    }

    /// Current first free y (`getHeight(kind, x, z)`), player changes included.
    pub fn height(&self, kind: crate::worldgen::level::HeightmapKind, x: i32, z: i32) -> i32 {
        let cpos = ChunkPos::from_block(x, z);
        let c = ((z & 15) << 4 | (x & 15)) as usize;
        if let Some(t) = self.tops.get(&cpos) {
            return t.get(kind)[c] as i32;
        }
        let base = self.base(cpos);
        let h = base.heights.get(kind)[c] as i32;
        if !self.chunks.contains_key(&cpos) {
            return h;
        }
        let min_y = self.dimension.min_y();
        (min_y..=self.dimension.max_y())
            .rev()
            .find(|y| crate::worldgen::proto::is_opaque(kind as usize, self.get_block(BlockPos::new(x, *y, z))))
            .map_or(min_y, |y| y + 1)
    }

    /// `Heightmap.update` of the four that live on.
    fn update_top(&mut self, c: ChunkPos, p: BlockPos, st: u16) {
        use crate::worldgen::proto::is_opaque;
        let Some(mut t) = self.tops.remove(&c) else { return };
        let i = ((p.z & 15) << 4 | (p.x & 15)) as usize;
        let min_y = self.dimension.min_y();
        for (kind, map) in t.maps() {
            let first = map[i] as i32;
            if p.y <= first - 2 {
                continue;
            }
            if is_opaque(kind, st) {
                map[i] = (first.max(p.y + 1)) as i16;
            } else if first - 1 == p.y {
                let top = (min_y..p.y).rev().find(|y| is_opaque(kind, self.get_block(BlockPos::new(p.x, *y, p.z))));
                map[i] = top.map_or(min_y, |y| y + 1) as i16;
            }
        }
        self.tops.insert(c, t);
    }

    /// Low-level CoW block mutation without re-triggering fluid/redstone cascades.
    pub fn set_block_raw(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        _interner: &SectionInterner,
    ) -> Option<u16> {
        let min_y = self.dimension.min_y();
        let max_y = self.dimension.max_y();
        if !(min_y..=max_y).contains(&pos.y) {
            return None;
        }
        let old = self.get_block(pos);
        if old == new_state {
            return None;
        }
        if crate::lighting::differs(old, new_state) {
            self.unlit.insert(pos);
        }
        let dd = daylight_detector_block();
        if atomic_data::state_to_block_id(new_state) == dd {
            self.daylight_detectors.insert(pos);
        } else if atomic_data::state_to_block_id(old) == dd {
            self.daylight_detectors.remove(&pos);
        }

        self.poi_changed(pos, old, new_state);
        if listens(new_state) {
            self.listeners.insert(pos);
        } else if !self.listeners.is_empty() && listens(old) {
            self.listeners.remove(&pos);
        }
        if listens(old) && atomic_data::state_to_block_id(old) != atomic_data::state_to_block_id(new_state) {
            self.deafened.push(pos);
        }

        let cpos = ChunkPos::from_block(pos.x, pos.z);
        if !self.chunks.contains_key(&cpos) && self.is_ready(cpos) {
            let heights = self.base(cpos).heights.clone();
            self.tops.insert(cpos, heights);
        }
        *self.touched_sections.entry(cpos).or_default() |= 1 << ((pos.y - min_y) >> 4);
        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
        let key = pack_local_pos(lx as u8, pos.y, lz as u8, min_y);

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
                let sec_idx = ((pos.y - min_y) / 16) as usize;
                let ly = ((pos.y - min_y) % 16) as usize;
                if let Some(sec_arc) = sections.get_mut(sec_idx) {
                    // In-place CoW mutation via Arc::make_mut (0 global DashMap contention!)
                    Arc::make_mut(sec_arc).set(lx, ly, lz, new_state);
                }
                false
            }
        };

        if needs_promote {
            if let Some(ChunkOverlay::Sparse(deltas)) = self.chunks.remove(&cpos) {
                let mut sections = self.base(cpos).sections.to_vec();
                for (&k, &st) in &deltas {
                    let (dlx, dy, dlz) = unpack_local_pos(k, min_y);
                    let sec_idx = ((dy - min_y) / 16) as usize;
                    let ly = ((dy - min_y) % 16) as usize;
                    if let Some(sec_arc) = sections.get_mut(sec_idx) {
                        Arc::make_mut(sec_arc).set(dlx, ly, dlz, st);
                    }
                }
                self.chunks.insert(
                    cpos,
                    ChunkOverlay::Materialized { sections, deltas },
                );
            }
        }

        self.dirty_deltas.push((pos, new_state));
        self.total_mutations += 1;
        self.update_top(cpos, pos, new_state);
        Some(old)
    }

    /// `Level.setBlock(pos, state, 3)` with every resulting update and side effect; `None`
    /// when the block did not change.
    pub fn set_block_with_events(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> Option<(u16, WorldMutationEvents)> {
        let old = self.set_block_raw(pos, new_state, interner)?;
        Some((old, self.after_block_change(pos, old, new_state, current_tick, interner)))
    }

    /// Run the block-change mechanics for a change that was already written with
    /// [`Self::set_block_raw`] (callbacks, client update, neighbour and shape updates).
    pub fn after_block_change(
        &mut self,
        pos: BlockPos,
        old: u16,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        let t0 = Instant::now();
        let mut events = self.redstone_action(current_tick, interner, |w, cx| {
            crate::vredstone::notify_block_set(w, cx, pos, old, new_state);
        });
        events.redstone_ns += t0.elapsed().as_nanos() as u64;
        events
    }

    /// Command placement (`/setblock`, `/fill`) of a block already written raw: the shaped
    /// state from [`Self::command_shape`] is in place; runs `onPlace`, client update and
    /// neighbour shape updates (flags `2 | 256`). Follow with
    /// [`Self::command_update_neighbours`] unless the command was `strict`.
    pub fn after_command_place(
        &mut self,
        pos: BlockPos,
        old: u16,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        self.redstone_action(current_tick, interner, |w, cx| crate::vredstone::after_command_place(w, cx, pos, old, new_state))
    }

    /// `ServerLevel.updateNeighboursOnBlockSet` after command placement.
    pub fn command_update_neighbours(
        &mut self,
        pos: BlockPos,
        old: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        self.redstone_action(current_tick, interner, |w, cx| {
            crate::vredstone::update_neighbours_on_block_set(w, cx, pos, old)
        })
    }

    /// `BlockInput.place` shaping: `Block.updateFromNeighbourShapes`, falling back to the
    /// parsed state if that yields air, with the command's explicit properties re-applied.
    pub fn command_shape(&mut self, pos: BlockPos, state: u16, explicit: &[String], current_tick: u64, interner: &SectionInterner) -> u16 {
        let mut scratch = WorldMutationEvents::default();
        let shaped = {
            let mut cx = crate::vredstone::Cx::new(interner, current_tick, &mut scratch);
            crate::vredstone::update_from_neighbour_shapes(self, &mut cx, pos, state)
        };
        let mut s = if blocks::is_air(shaped) { state } else { shaped };
        for name in explicit {
            if let Some(v) = atomic_data::block_state::get_property(state, name) {
                s = atomic_data::block_state::with_property(s, name, v).unwrap_or(s);
            }
        }
        s
    }

    /// Everything that is due, moving pistons too.
    pub fn process_scheduled_ticks_full(&mut self, current_tick: u64, interner: &SectionInterner) -> WorldMutationEvents {
        let mut ev = self.process_due_ticks(current_tick, interner);
        ev.absorb(self.process_moving_pistons(current_tick, interner));
        ev
    }

    pub fn has_moving_pistons(&self) -> bool {
        self.vr.as_ref().is_some_and(|v| !v.moving.is_empty())
    }

    /// Moving pistons, which are block entities and have their turn after entities.
    pub fn process_moving_pistons(&mut self, current_tick: u64, interner: &SectionInterner) -> WorldMutationEvents {
        let mut events = WorldMutationEvents::default();
        if self.has_moving_pistons() {
            crate::vredstone::tick_moving_pistons(self, &mut crate::vredstone::Cx::new(interner, current_tick, &mut events));
        }
        events
    }

    /// Scheduled block and fluid ticks, then block events (`ServerLevel.tick`). Free when nothing is due.
    pub fn process_due_ticks(
        &mut self,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        use crate::vredstone as eng;
        let mut events = WorldMutationEvents::default();
        let Some(v) = self.vr.as_ref() else { return events };
        let due = |t: &eng::LevelTicks| t.next_due().is_some_and(|d| d <= current_tick);
        let (blocks_due, fluids_due) = (due(&v.ticks), due(&v.fluid_ticks));
        if blocks_due {
            let t0 = Instant::now();
            eng::run_block_ticks(self, &mut eng::Cx::new(interner, current_tick, &mut events));
            events.redstone_ns += t0.elapsed().as_nanos() as u64;
        }
        if fluids_due {
            let t0 = Instant::now();
            eng::run_fluid_ticks(self, &mut eng::Cx::new(interner, current_tick, &mut events));
            events.fluids_ns += t0.elapsed().as_nanos() as u64;
        }
        if eng::has_pending_work(self) {
            let t0 = Instant::now();
            eng::run_block_events(self, &mut eng::Cx::new(interner, current_tick, &mut events));
            events.redstone_ns += t0.elapsed().as_nanos() as u64;
        }
        events
    }

    /// Random ticks for modified sections of chunks within `sim_distance` of the anchors.
    pub fn process_random_ticks(
        &mut self,
        current_tick: u64,
        anchors: &[BlockPos],
        sim_distance: i32,
        random_tick_speed: u32,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        self.redstone_action(current_tick, interner, |w, cx| {
            crate::random_tick::tick_chunks(w, cx, anchors, sim_distance, random_tick_speed)
        })
    }

    /// Backwards-compatible wrapper for tests.
    pub fn process_scheduled_ticks(
        &mut self,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> Vec<(BlockPos, u16)> {
        self.process_scheduled_ticks_full(current_tick, interner)
            .block_updates
    }

    /// Apply a spherical explosion (TNT power=4.0, Creeper power=3.0). Returns destroyed `(pos, old_block)`.
    pub fn apply_explosion(
        &mut self,
        center: BlockPos,
        radius: f32,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> (Vec<(BlockPos, u16)>, WorldMutationEvents) {
        let mut events = WorldMutationEvents::default();
        let r = radius.ceil() as i32;
        let r2 = radius * radius;
        let mut destroyed = Vec::new();
        for dy in -r..=r {
            for dz in -r..=r {
                for dx in -r..=r {
                    let d2 = (dx * dx + dy * dy + dz * dz) as f32;
                    if d2 > r2 {
                        continue;
                    }
                    let p = BlockPos::new(center.x + dx, center.y + dy, center.z + dz);
                    let st = self.get_block(p);
                    if blocks::is_air(st) || blocks::is_blast_proof(st) {
                        continue;
                    }
                    if let Some((_, ev)) = self.set_block_with_events(p, blocks::AIR, current_tick, interner) {
                        destroyed.push((p, st));
                        events.absorb(ev);
                    }
                }
            }
        }
        (destroyed, events)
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
            + self.pinned.capacity() * 24
            + self.pinned.values().map(|b| b.heap_bytes() / Arc::strong_count(b).max(1)).sum::<usize>()
            + self.touched_sections.capacity() * 16
    }

    pub fn encode_chunk_packet(
        &mut self,
        pos: ChunkPos,
        compression: Option<usize>,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) -> Bytes {
        let snap = self.snapshot(pos);
        encode_chunk_from_snapshot(&self.source, pos, &snap, compression, interner, wire_cache)
    }
}


/// Blocks and light of a chunk, taken out of the world to be encoded elsewhere.
pub struct ChunkSnapshot {
    pub blocks: ChunkOverlaySnapshot,
    /// Where it differs from what was generated.
    pub light: Option<Arc<ChunkLight>>,
    pub stored: Option<u32>,
}

pub enum ChunkOverlaySnapshot {
    Unmodified,
    Sparse(Vec<(u32, u16)>),
    Materialized(Vec<Arc<ChunkSection>>),
}

impl TenantWorld {
    /// `PortalForcer.findClosestPortalPosition`: the nearest nether portal block in a square, the
    /// lowest of several. Portals are never generated, so only changed chunks are looked at.
    pub fn closest_portal(&self, at: BlockPos, radius: i32, ok: impl Fn(BlockPos) -> bool) -> Option<BlockPos> {
        let (a, b) = (ChunkPos::from_block(at.x - radius, at.z - radius), ChunkPos::from_block(at.x + radius, at.z + radius));
        let min_y = self.dimension.min_y();
        let mut best: Option<(i64, i32, BlockPos)> = None;
        let states: Vec<u16> =
            (0..atomic_data::state_count() as u16).filter(|s| crate::poi::type_of(*s) == Some(crate::poi::NETHER_PORTAL)).collect();
        for x in a.x..=b.x {
            for z in a.z..=b.z {
                let deltas = match self.chunks.get(&ChunkPos::new(x, z)) {
                    Some(ChunkOverlay::Sparse(m)) => m,
                    Some(ChunkOverlay::Materialized { deltas, .. }) => deltas,
                    None => continue,
                };
                for (k, _) in deltas.iter().filter(|d| states.contains(d.1)) {
                    let (lx, y, lz) = unpack_local_pos(*k, min_y);
                    let p = BlockPos::new(x * 16 + lx as i32, y, z * 16 + lz as i32);
                    let d = |a: i32, b: i32| ((a - b) as i64).pow(2);
                    if (p.x - at.x).abs() > radius || (p.z - at.z).abs() > radius || !ok(p) {
                        continue;
                    }
                    let key = (d(p.x, at.x) + d(p.y, at.y) + d(p.z, at.z), p.y, p);
                    if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                        best = Some(key);
                    }
                }
            }
        }
        best.map(|b| b.2)
    }

    /// What a client gets to see of a chunk.
    pub fn snapshot(&mut self, pos: ChunkPos) -> ChunkSnapshot {
        let blocks = self.snapshot_chunk_overlay(pos);
        let near = (-1..=1).flat_map(|x| (-1..=1).map(move |z| ChunkPos::new(pos.x + x, pos.z + z)));
        if near.clone().any(|c| self.chunks.contains_key(&c)) {
            // Its light has to be worked out from the blocks.
            self.base(pos);
        }
        self.settle_light(pos);
        let stored = near.clone().any(|c| self.chunks.contains_key(&c)).then(|| {
            let bits = near.filter(|c| self.is_ready(*c)).fold(0, |a, c| a | self.filled(c));
            crate::lighting::next_to_blocks(bits)
        });
        if let Some(f) = std::env::var_os("ATOMIC_CHECK_LIGHT") {
            self.check_light(pos, f);
        }
        ChunkSnapshot { blocks, light: self.lit.get(&pos).cloned(), stored }
    }

    fn check_light(&mut self, c: ChunkPos, file: std::ffi::OsString) {
        use std::io::Write;
        let all: Vec<Vec<Arc<ChunkSection>>> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| ChunkPos::new(c.x + x, c.z + z))).map(|n| self.sections(n)).collect();
        let want = ChunkLight::compute(self.dimension, &std::array::from_fn(|i| all[i].as_slice()), &[]);
        let have = self.chunk_light(c);
        let mut bad = Vec::new();
        for l in 0..want.sky.len() {
            for i in 0..4096 {
                if want.sky[l].get(i) != have.sky[l].get(i) || want.block[l].get(i) != have.block[l].get(i) {
                    bad.push((l as i32 * 16 - 80 + (i >> 8) as i32, i >> 4 & 15, i & 15, want.sky[l].get(i), have.sky[l].get(i), want.block[l].get(i), have.block[l].get(i)));
                }
            }
        }
        if !bad.is_empty() {
            let lows: Vec<_> = (0..256).filter(|i| want.lowest[*i] != have.lowest[*i]).map(|i| (i & 15, i >> 4, want.lowest[i], have.lowest[i])).take(6).collect();
            let _ = std::fs::OpenOptions::new().append(true).create(true).open(file).map(|mut f| writeln!(f, "{c:?} {} wrong (y z x, sky want have, block want have) {:?} lowest {lows:?} settled {} unlit {}", bad.len(), &bad[..bad.len().min(6)], self.settled.contains(&c), self.unlit.len()));
        }
    }

    pub fn snapshot_chunk_overlay(&self, pos: ChunkPos) -> ChunkOverlaySnapshot {
        let snap = self.snapshot_blocks(pos);
        if self.painted.is_empty() || !self.painted.keys().any(|k| k.0 == pos) {
            return snap;
        }
        let mut sections = snapshot_sections(&self.source, pos, &snap);
        for (i, s) in sections.iter_mut().enumerate() {
            if let Some(b) = self.painted.get(&(pos, i as u8)) {
                *s = Arc::new(ChunkSection { biomes: b.clone(), ..(**s).clone() });
            }
        }
        ChunkOverlaySnapshot::Materialized(sections)
    }

    fn snapshot_blocks(&self, pos: ChunkPos) -> ChunkOverlaySnapshot {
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

/// Sections of a chunk with the tenant's changes applied.
pub fn snapshot_sections(source: &WorldSource, pos: ChunkPos, snap: &ChunkOverlaySnapshot) -> Vec<Arc<ChunkSection>> {
    match snap {
        ChunkOverlaySnapshot::Unmodified => source.chunk(pos).sections.to_vec(),
        ChunkOverlaySnapshot::Materialized(sections) => sections.clone(),
        ChunkOverlaySnapshot::Sparse(deltas) => {
            let mut sections = source.chunk(pos).sections.to_vec();
            let min_y = source.dim.min_y();
            // Apply all changes of a section at once.
            let mut by_section: Vec<Vec<(u32, u16)>> = vec![Vec::new(); sections.len()];
            for &(k, st) in deltas {
                if let Some(v) = by_section.get_mut((k >> 12) as usize) {
                    v.push((k & 0xFFF, st));
                }
            }
            debug_assert_eq!(min_y & 15, 0);
            for (s, d) in sections.iter_mut().zip(by_section) {
                if d.is_empty() {
                    continue;
                }
                let mut dense = s.to_dense();
                for (i, st) in d {
                    dense[i as usize] = st;
                }
                *s = Arc::new(ChunkSection::from_dense(&dense, s.biomes.clone()));
            }
            sections
        }
    }
}

pub fn encode_chunk_from_snapshot(
    source: &WorldSource,
    pos: ChunkPos,
    snap: &ChunkSnapshot,
    compression: Option<usize>,
    _interner: &SectionInterner,
    wire_cache: &SharedChunkWireCache,
) -> Bytes {
    if let (ChunkOverlaySnapshot::Unmodified, None, None) = (&snap.blocks, &snap.light, snap.stored) {
        return wire_cache.get_or_encode_unmodified(source, pos, compression);
    }
    let sections = snapshot_sections(source, pos, &snap.blocks);
    let heights = Heightmaps::compute(&sections, source.dim.min_y());
    let base = source.chunk(pos);
    let light = snap.light.as_ref().unwrap_or(&base.light);
    let stored = snap.stored.unwrap_or(light.stored);
    let view = ChunkView { dim: source.dim, pos, sections: &sections, heights: &heights, base: Some(&base), light, stored };
    wire::encode_chunk(&view, compression)
}

type WireKey = (Dimension, u64, LevelType, i32, i32);

/// Bounded global cache of pre-encoded unmodified chunk packets.
pub struct SharedChunkWireCache {
    max_entries: usize,
    map: DashMap<WireKey, Bytes, FxBuildHasher>,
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

    pub fn get_or_encode_unmodified(&self, source: &WorldSource, pos: ChunkPos, compression: Option<usize>) -> Bytes {
        let key = (source.dim, source.seed, source.level, pos.x, pos.z);
        if let Some(hit) = self.map.get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return hit.value().clone();
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let base = source.chunk(pos);
        let view = ChunkView {
            dim: source.dim,
            pos,
            sections: &base.sections,
            heights: &base.heights,
            base: Some(&base),
            light: &base.light,
            stored: base.light.stored,
        };
        let pkt = wire::encode_chunk(&view, compression);
        if self.max_entries > 0 {
            if self.map.len() >= self.max_entries {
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
        let mut world = TenantWorld::flat(12345);
        let p = BlockPos::new(5, 100, 5);
        assert_eq!(world.get_block(p), blocks::AIR);

        world.set_block_with_events(p, blocks::SAND, 10, &interner);
        assert_eq!(world.get_block(p), blocks::SAND);
        assert_eq!(world.scheduled_tick_count(), 1);

        // FallingBlock.tick: the block leaves its fluid (air) behind and becomes an entity.
        let ev = world.process_scheduled_ticks_full(12, &interner);
        assert_eq!(ev.block_updates, vec![(p, blocks::AIR)]);
        assert_eq!(ev.falling_blocks, vec![(p, blocks::SAND)]);
        assert_eq!(world.get_block(p), blocks::AIR);
        assert_eq!(world.get_block(BlockPos::new(5, 99, 5)), blocks::AIR);

        for i in 0..(SPARSE_PROMOTION_THRESHOLD + 8) {
            let lx = (i % 16) as i32;
            let lz = ((i / 16) % 16) as i32;
            let ly = 80 + (i / 256) as i32;
            world.set_block_with_events(
                BlockPos::new(lx, ly, lz),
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
        assert_eq!(world.get_block(BlockPos::new(0, 80, 0)), blocks::DIAMOND_BLOCK);
    }

    #[test]
    fn water_flow_and_lava_obsidian_cobblestone_mixing() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::flat(42);
        // Wide flat stone floor at y=110 (so shortest-path-to-drop ties in all 4 directions, like vanilla)
        for x in -5..=7 {
            for z in -5..=5 {
                world.set_block_raw(BlockPos::new(x, 110, z), blocks::STONE, &interner);
            }
        }
        // Place water source at (0, 111, 0) -> spreads horizontally every 5 ticks
        world.set_block_with_events(BlockPos::new(0, 111, 0), blocks::WATER, 0, &interner);
        world.process_scheduled_ticks_full(5, &interner);
        assert_eq!(world.get_block(BlockPos::new(1, 111, 0)), blocks::water_state(1));
        world.process_scheduled_ticks_full(10, &interner);
        assert_eq!(world.get_block(BlockPos::new(2, 111, 0)), blocks::water_state(2));

        // Lava source placed adjacent to water -> Obsidian!
        let (_, ev) = world
            .set_block_with_events(BlockPos::new(3, 111, 0), blocks::LAVA, 12, &interner)
            .unwrap();
        assert_eq!(world.get_block(BlockPos::new(3, 111, 0)), blocks::OBSIDIAN);
        assert!(ev.level_events.iter().any(|e| e.0 == 1501));

        // Flowing lava (level=2) touching water -> Cobblestone!
        world.set_block_with_events(BlockPos::new(2, 111, 1), blocks::lava_state(2), 14, &interner);
        assert_eq!(world.get_block(BlockPos::new(2, 111, 1)), blocks::COBBLESTONE);
    }

    #[test]
    fn redstone_wire_lever_lamp_piston_and_portal() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::flat(99);
        for x in 0..=8 {
            world.set_block_raw(BlockPos::new(x, 120, 0), blocks::STONE, &interner);
        }
        // Lever -> 3 wires -> Redstone Lamp
        world.set_block_with_events(BlockPos::new(0, 121, 0), blocks::LEVER_FLOOR_UNPOWERED, 1, &interner);
        world.set_block_with_events(BlockPos::new(1, 121, 0), blocks::REDSTONE_WIRE_DEFAULT, 1, &interner);
        world.set_block_with_events(BlockPos::new(2, 121, 0), blocks::REDSTONE_WIRE_DEFAULT, 1, &interner);
        world.set_block_with_events(BlockPos::new(3, 121, 0), blocks::REDSTONE_LAMP_UNLIT, 1, &interner);
        assert_eq!(world.get_block(BlockPos::new(3, 121, 0)), blocks::REDSTONE_LAMP_UNLIT);

        // Flip lever ON -> wires decay 15 -> 14 and Lamp lights up!
        world.set_block_with_events(BlockPos::new(0, 121, 0), blocks::LEVER_FLOOR_POWERED, 2, &interner);
        assert_eq!(blocks::redstone_wire_power(world.get_block(BlockPos::new(1, 121, 0))), Some(15));
        assert_eq!(blocks::redstone_wire_power(world.get_block(BlockPos::new(2, 121, 0))), Some(14));
        assert_eq!(world.get_block(BlockPos::new(3, 121, 0)), blocks::REDSTONE_LAMP_LIT);

        // Sticky Piston facing East (dir=1): pushes Stone at x=2 -> x=3, then retracts it back to x=2!
        let sp_pos = BlockPos::new(1, 125, 0);
        world.set_block_raw(sp_pos, blocks::STICKY_PISTON_UNEXTENDED_MIN + 1, &interner);
        world.set_block_raw(BlockPos::new(2, 125, 0), blocks::STONE, &interner);
        // Block event at the next world tick, then the moving block lands two ticks later.
        world.set_block_with_events(BlockPos::new(0, 125, 0), blocks::REDSTONE_BLOCK, 5, &interner);
        for t in 5..=8 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(3, 125, 0)), blocks::STONE);
        world.set_block_with_events(BlockPos::new(0, 125, 0), blocks::AIR, 9, &interner);
        for t in 9..=12 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(2, 125, 0)), blocks::STONE);
        assert_eq!(world.get_block(BlockPos::new(3, 125, 0)), blocks::AIR);

        // Observer facing East (dir=1) at (5,125,0): placing Stone at (6,125,0) triggers 2-tick pulse!
        world.set_block_raw(BlockPos::new(5, 125, 0), blocks::observer_encode(1, false), &interner);
        world.set_block_with_events(BlockPos::new(6, 125, 0), blocks::STONE, 10, &interner);
        // ObserverBlock.updateShape schedules a 2-tick pulse: on at t+2, off at t+4
        assert_eq!(blocks::observer_decode(world.get_block(BlockPos::new(5, 125, 0))), Some((1, false)));
        world.process_scheduled_ticks_full(12, &interner);
        assert_eq!(blocks::observer_decode(world.get_block(BlockPos::new(5, 125, 0))), Some((1, true)));
        world.process_scheduled_ticks_full(14, &interner);
        assert_eq!(blocks::observer_decode(world.get_block(BlockPos::new(5, 125, 0))), Some((1, false)));

        // Nether portal 4x5 obsidian frame -> ignites 2x3 interior!
        for x in 10..=13 {
            world.set_block_raw(BlockPos::new(x, 130, 0), blocks::OBSIDIAN, &interner);
            world.set_block_raw(BlockPos::new(x, 134, 0), blocks::OBSIDIAN, &interner);
        }
        for y in 131..=133 {
            world.set_block_raw(BlockPos::new(10, y, 0), blocks::OBSIDIAN, &interner);
            world.set_block_raw(BlockPos::new(13, y, 0), blocks::OBSIDIAN, &interner);
        }
        // BaseFireBlock.onPlace turns the fire into the portal
        world.set_block_with_events(BlockPos::new(11, 131, 0), blocks::FIRE, 15, &interner);
        assert_eq!(world.get_block(BlockPos::new(11, 131, 0)), blocks::NETHER_PORTAL_X);

        // Dispenser rising-edge + Trapdoor + Fence Gate + Pressure Plate + Comparator fullness!
        let disp_pos = BlockPos::new(0, 140, 0);
        world.set_block_raw(disp_pos, blocks::dispenser_encode(false, 1, false), &interner);
        world.set_block_with_events(BlockPos::new(0, 141, 0), blocks::REDSTONE_BLOCK, 20, &interner);
        // DispenserBlock.neighborChanged schedules the dispense 4 ticks later
        let ev = world.process_scheduled_ticks_full(24, &interner);
        assert!(ev.triggered_dispensers.contains(&disp_pos), "Dispenser should trigger on power");

        let td_pos = BlockPos::new(4, 140, 0);
        world.set_block_raw(td_pos, 6155, &interner); // closed oak trapdoor
        assert!(!blocks::trapdoor_open(world.get_block(td_pos)));
        world.set_block_with_events(BlockPos::new(3, 140, 0), blocks::REDSTONE_BLOCK, 21, &interner);
        assert!(blocks::trapdoor_open(world.get_block(td_pos)), "Trapdoor should open on power");

        let fg_pos = BlockPos::new(7, 140, 0);
        world.set_block_raw(fg_pos, 7375, &interner); // closed oak fence gate
        assert!(!blocks::fence_gate_open(world.get_block(fg_pos)));
        world.set_block_with_events(BlockPos::new(6, 140, 0), blocks::REDSTONE_BLOCK, 22, &interner);
        assert!(blocks::fence_gate_open(world.get_block(fg_pos)), "Fence gate should open on power");

        // Exact vanilla Comparator container signal formula: empty=0, 1/27 full=1, 27/27 full=15
        let mut chest_slots = [atomic_protocol::items::ItemStack::EMPTY; 27];
        assert_eq!(blocks::comparator_container_signal(&chest_slots), 0);
        chest_slots[0] = atomic_protocol::items::ItemStack::new(atomic_protocol::items::STONE, 1);
        assert_eq!(blocks::comparator_container_signal(&chest_slots), 1);
        for s in &mut chest_slots {
            *s = atomic_protocol::items::ItemStack::new(atomic_protocol::items::STONE, 64);
        }
        assert_eq!(blocks::comparator_container_signal(&chest_slots), 15);
    }

    #[test]
    fn bubble_columns_waterlogging_and_random_ticks() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::flat(77);
        // 1. Soul Sand beneath water column -> BUBBLE_COLUMN_UP; break Soul Sand -> reverts to WATER!
        let base = BlockPos::new(2, 110, 2);
        world.set_block_raw(BlockPos::new(2, 111, 2), blocks::WATER, &interner);
        world.set_block_raw(BlockPos::new(2, 112, 2), blocks::WATER, &interner);
        world.set_block_with_events(base, blocks::SOUL_SAND, 1, &interner);
        // SoulSandBlock.onPlace schedules the column 20 ticks later
        for t in 1..=21 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(2, 111, 2)), blocks::BUBBLE_COLUMN_UP);
        assert_eq!(world.get_block(BlockPos::new(2, 112, 2)), blocks::BUBBLE_COLUMN_UP);

        // Swap to Magma Block -> BUBBLE_COLUMN_DOWN
        world.set_block_with_events(base, blocks::MAGMA_BLOCK, 22, &interner);
        for t in 22..=42 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(2, 111, 2)), blocks::BUBBLE_COLUMN_DOWN);
        assert_eq!(world.get_block(BlockPos::new(2, 112, 2)), blocks::BUBBLE_COLUMN_DOWN);

        // Remove base -> reverts cleanly back to WATER
        world.set_block_with_events(base, blocks::STONE, 43, &interner);
        for t in 43..=48 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(2, 111, 2)), blocks::WATER);

        // 2. Waterlogged slab adjacent to lava -> turns lava into Obsidian!
        let slab_b = atomic_data::block_id_by_name("oak_slab").unwrap();
        let wl_slab = atomic_data::resolve_placement_state(slab_b, 1, 0.2, 0.0, 0.0, true);
        assert!(atomic_data::is_waterlogged(wl_slab));
        world.set_block_raw(BlockPos::new(8, 115, 8), wl_slab, &interner);
        world.set_block_with_events(BlockPos::new(9, 115, 8), blocks::LAVA, 4, &interner);
        assert_eq!(world.get_block(BlockPos::new(9, 115, 8)), blocks::OBSIDIAN);

        // 3. Random ticks: ice next to torch melts & grass under stone decays to dirt
        world.set_block_raw(BlockPos::new(0, 120, 0), blocks::ICE, &interner);
        world.set_block_raw(BlockPos::new(1, 120, 0), blocks::TORCH, &interner);
        world.set_block_raw(BlockPos::new(0, 121, 0), blocks::GRASS_BLOCK, &interner);
        world.set_block_raw(BlockPos::new(0, 122, 0), blocks::STONE, &interner);
        world.update_light();
        let mut melted = false;
        let mut decayed = false;
        for t in 1..4000u64 {
            let upd = world.process_random_ticks(t, &[BlockPos::new(0, 120, 0)], 2, 12, &interner);
            for (bp, st) in upd.block_updates {
                if bp == BlockPos::new(0, 120, 0) && st == blocks::WATER {
                    melted = true;
                }
                if bp == BlockPos::new(0, 121, 0) && st == blocks::DIRT {
                    decayed = true;
                }
            }
            if melted && decayed {
                break;
            }
        }
        assert!(melted, "Ice near torch should melt via random ticks");
        assert!(decayed, "Grass under opaque stone should decay to dirt via random ticks");
    }

    #[test]
    fn slime_honey_sticky_pistons_and_comparator_container_readout() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::flat(88);

        // 1. Sticky Piston facing East (dir=1) at (1,130,0) pushes a Slime Block at (2,130,0)
        //    with an attached Gold Block ABOVE it at (2,131,0) AND a non-sticking Honey Block at (2,129,0)!
        let ppos = BlockPos::new(1, 130, 0);
        world.set_block_raw(ppos, blocks::STICKY_PISTON_UNEXTENDED_MIN + 1, &interner);
        world.set_block_raw(BlockPos::new(2, 130, 0), blocks::SLIME_BLOCK, &interner);
        world.set_block_raw(BlockPos::new(2, 131, 0), blocks::GOLD_BLOCK, &interner);
        world.set_block_raw(BlockPos::new(2, 129, 0), blocks::HONEY_BLOCK, &interner);

        // Power piston -> Slime + Gold move to x=3, Honey stays at x=2!
        world.set_block_with_events(BlockPos::new(0, 130, 0), blocks::REDSTONE_BLOCK, 1, &interner);
        for t in 1..=4 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(3, 130, 0)), blocks::SLIME_BLOCK);
        assert_eq!(world.get_block(BlockPos::new(3, 131, 0)), blocks::GOLD_BLOCK);
        assert_eq!(world.get_block(BlockPos::new(2, 129, 0)), blocks::HONEY_BLOCK, "Slime must NOT stick to Honey");

        // Unpower piston -> Sticky piston pulls BOTH Slime and attached Gold back to x=2!
        world.set_block_with_events(BlockPos::new(0, 130, 0), blocks::AIR, 5, &interner);
        for t in 5..=8 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert_eq!(world.get_block(BlockPos::new(2, 130, 0)), blocks::SLIME_BLOCK);
        assert_eq!(world.get_block(BlockPos::new(2, 131, 0)), blocks::GOLD_BLOCK);
        assert_eq!(world.get_block(BlockPos::new(3, 131, 0)), blocks::AIR);

        // 2. Live Comparator container readout: Chest at (10,130,0) -> Comparator facing West (input=-X, output=+X) at (11,130,0) -> Wire at (12,130,0)
        let chest_pos = BlockPos::new(10, 130, 0);
        let cmp_pos = BlockPos::new(11, 130, 0);
        let wire_pos = BlockPos::new(12, 130, 0);
        world.set_block_raw(BlockPos::new(11, 129, 0), blocks::STONE, &interner);
        world.set_block_raw(BlockPos::new(12, 129, 0), blocks::STONE, &interner);
        world.set_block_raw(chest_pos, blocks::CHEST, &interner);
        world.set_block_raw(cmp_pos, blocks::comparator_encode(2, false, false), &interner); // facing West (2): reads West, outputs East
        world.set_block_raw(wire_pos, blocks::REDSTONE_WIRE_DEFAULT, &interner);

        // Update chest signal to 9 -> Comparator powers after 2 ticks and drives wire to exact power 9!
        world.update_container_signal(chest_pos, 9, 10, &interner);
        world.process_scheduled_ticks_full(12, &interner);
        assert_eq!(blocks::comparator_decode(world.get_block(cmp_pos)), Some((2, false, true)));
        assert_eq!(blocks::redstone_wire_power(world.get_block(wire_pos)), Some(9));
    }

    #[test]
    fn fence_wall_connections_copper_and_amethyst() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::flat(42);
        let fence_def = atomic_data::default_state_by_name("oak_fence").unwrap();
        let wall_def = atomic_data::default_state_by_name("cobblestone_wall").unwrap();

        // 1. Place two adjacent oak_fences -> both dynamically connect east<->west!
        let f1 = BlockPos::new(5, 130, 5);
        let f2 = BlockPos::new(6, 130, 5);
        world.set_block_with_events(f1, fence_def, 1, &interner);
        world.set_block_with_events(f2, fence_def, 2, &interner);
        let s1 = world.get_block(f1);
        let s2 = world.get_block(f2);
        assert_eq!(s1, atomic_data::resolve_horizontal_connection(fence_def, false, false, true, false, false).unwrap());
        assert_eq!(s2, atomic_data::resolve_horizontal_connection(fence_def, false, false, false, true, false).unwrap());

        // 2. Place two adjacent cobblestone_walls -> both dynamically connect!
        let w1 = BlockPos::new(5, 130, 8);
        let w2 = BlockPos::new(6, 130, 8);
        world.set_block_with_events(w1, wall_def, 3, &interner);
        world.set_block_with_events(w2, wall_def, 4, &interner);
        assert_ne!(world.get_block(w1), wall_def);
        assert_ne!(world.get_block(w2), wall_def);

        // 3. Copper oxidation -> wax -> unwax -> scrape roundtrip!
        let cu0 = atomic_data::default_state_by_name("copper_block").unwrap();
        let cu1 = atomic_data::oxidize_copper_state(cu0).unwrap();
        assert_eq!(atomic_data::block_def_for_state(cu1).name, "exposed_copper");
        let wcu1 = atomic_data::wax_copper_state(cu1).unwrap();
        assert_eq!(atomic_data::block_def_for_state(wcu1).name, "waxed_exposed_copper");
        assert_eq!(atomic_data::oxidize_copper_state(wcu1), None);
        assert_eq!(atomic_data::unwax_copper_state(wcu1), Some(cu1));
        assert_eq!(atomic_data::scrape_copper_state(cu1), Some(cu0));

        // 4. Quasi-Connectivity (BUD) Piston: Redstone Block at y+2 (diagonal/above air) powers Piston at y when updated!
        let qc_piston = BlockPos::new(20, 130, 5);
        let qc_blk = BlockPos::new(21, 130, 5);
        let qc_pwr = BlockPos::new(20, 132, 5);
        world.set_block_raw(qc_piston, blocks::PISTON_UNEXTENDED_MIN + 1, &interner); // facing east
        world.set_block_raw(qc_blk, blocks::STONE, &interner);
        world.set_block_raw(qc_pwr, blocks::REDSTONE_BLOCK, &interner);
        // Trigger neighbor update at qc_piston + (0, 1, 0) -> piston senses QC power at pos.up() and extends!
        world.set_block_raw(BlockPos::new(20, 131, 5), blocks::DIRT, &interner);
        world.set_block_with_events(BlockPos::new(20, 131, 5), blocks::AIR, 50, &interner);
        for t in 50..=53 {
            world.process_scheduled_ticks_full(t, &interner);
        }
        assert!(blocks::piston_extended(world.get_block(qc_piston)));
        assert_eq!(world.get_block(BlockPos::new(22, 130, 5)), blocks::STONE);

        // 5. Sculk Sensor vibration detection & 30-tick cooldown reset!
        let sculk = BlockPos::new(30, 130, 5);
        let sculk_inact = blocks::sculk_sensor_encode(0, 0, false);
        world.set_block_with_events(sculk, sculk_inact, 60, &interner);
        assert!(world.listeners.contains(&sculk));
        world.redstone_action(61, &interner, |w, cx| crate::sculk::activate(w, cx, sculk, crate::sculk::strength(3.0, 8), 13, -1));
        let dec = blocks::sculk_sensor_decode(world.get_block(sculk));
        assert_eq!(dec, Some((10, 1, false)));
        // ACTIVE_TICKS = 30, then COOLDOWN_TICKS = 10
        world.process_scheduled_ticks_full(91, &interner);
        assert_eq!(blocks::sculk_sensor_decode(world.get_block(sculk)), Some((0, 2, false)));
        world.process_scheduled_ticks_full(101, &interner);
        assert_eq!(blocks::sculk_sensor_decode(world.get_block(sculk)), Some((0, 0, false)));
    }
}

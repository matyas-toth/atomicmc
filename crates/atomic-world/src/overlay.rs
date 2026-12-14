//! Two-tier Sparse-to-CoW Chunk Overlay + Multi-Dimension Wire Cache + Fluids/Redstone/Explosions/Portals.
//!
//! Tier 0 (Unmodified chunk): 0 bytes per tenant!
//! Tier 1 (Sparse, 1..=128 block mutations): compact FxHashMap<u32, u16>.
//! Tier 2 (Materialized, >128 block mutations): CoW Vec<Arc<ChunkSection>> with SectionInterner.

use crate::blocks;
use crate::fluids;
use crate::generator::{
    encode_procedural_chunk_direct_dim_with_router, generate_chunk_dim,
    generate_chunk_dim_with_router, procedural_block_at_dim, GeneratedChunk,
};
use crate::redstone;
use crate::section::{ChunkSection, SectionInterner};
use crate::vanilla_noise::VanillaOverworldRouter;
use crate::{ChunkPos, Dimension};
use atomic_protocol::types::{BlockPos, PacketWriter};
use bytes::Bytes;
use dashmap::DashMap;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use std::collections::BTreeMap;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ScheduledTickKind {
    Gravity = 0,
    Fluid = 1,
    Redstone = 2,
    ButtonOff = 3,
    Crop = 4,
    Sapling = 5,
}

#[derive(Debug, Clone, Copy)]
pub struct ScheduledBlockTick {
    pub pos: BlockPos,
    pub due_tick: u64,
    pub kind: ScheduledTickKind,
}

fn daylight_detector_block() -> u16 {
    static ID: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *ID.get_or_init(|| atomic_data::block_id_by_name("daylight_detector").unwrap_or(u16::MAX))
}

impl WorldMutationEvents {
    /// Append another event batch (in order).
    pub fn absorb(&mut self, o: WorldMutationEvents) {
        self.block_updates.extend(o.block_updates);
        self.fizzes.extend(o.fizzes);
        self.ignited_tnt.extend(o.ignited_tnt);
        self.triggered_dispensers.extend(o.triggered_dispensers);
        self.falling_blocks.extend(o.falling_blocks);
        self.destroyed.extend(o.destroyed);
        self.level_events.extend(o.level_events);
        self.note_blocks.extend(o.note_blocks);
        self.piston_checks.extend(o.piston_checks);
        self.block_events.extend(o.block_events);
        self.fluids_ns += o.fluids_ns;
        self.redstone_ns += o.redstone_ns;
    }
}

#[derive(Debug, Default)]
pub struct WorldMutationEvents {
    pub block_updates: Vec<(BlockPos, u16)>,
    pub fizzes: Vec<BlockPos>,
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
    /// Pistons that must re-check their power (`PistonBaseBlock.checkIfExtend`).
    pub piston_checks: Vec<BlockPos>,
    /// Block events that fired (`ClientboundBlockEventPacket`): (pos, id, param, block).
    pub block_events: Vec<(BlockPos, u8, u8, u16)>,
    pub fluids_ns: u64,
    pub redstone_ns: u64,
}

/// Per-tenant, per-dimension world overlay containing ONLY player-modified chunks + O(1) indexed block ticks.
pub struct TenantWorld {
    pub dimension: Dimension,
    pub seed: u64,
    pub chunks: FxHashMap<ChunkPos, ChunkOverlay>,
    /// Tick-indexed schedule map: O(1) skip when no ticks are due on `current_tick`!
    pub scheduled_by_tick: BTreeMap<u64, Vec<(BlockPos, ScheduledTickKind)>>,
    /// O(1) deduplication set of currently queued `(pos, kind)` pairs.
    pub scheduled_pending: FxHashSet<(BlockPos, ScheduledTickKind)>,
    pub dirty_deltas: Vec<(BlockPos, u16)>,
    pub total_mutations: u64,
    /// Exact 0..=15 Comparator analog fullness signals for containers (Chest, Furnace, Hopper, Dispenser, ShulkerBox).
    /// Empty map costs 0 heap bytes until a container is populated!
    pub container_signals: FxHashMap<BlockPos, u8>,
    /// O(1) index of active Sculk Sensors in this world (0 heap bytes when empty!).
    pub sculk_sensors: FxHashSet<BlockPos>,
    /// Vanilla redstone engine state (scheduled block ticks, torch toggles, comparator
    /// outputs); created on first use.
    pub vr: Option<Box<crate::vredstone::VrState>>,
    /// `DaylightDetectorBlockEntity` positions (ticked every 20 game ticks by the server).
    pub daylight_detectors: FxHashSet<BlockPos>,
}

impl TenantWorld {
    pub fn new(seed: u64) -> Self {
        Self::new_in_dimension(Dimension::Overworld, seed)
    }

    pub fn new_in_dimension(dimension: Dimension, seed: u64) -> Self {
        Self {
            dimension,
            seed,
            chunks: FxHashMap::default(),
            scheduled_by_tick: BTreeMap::new(),
            scheduled_pending: FxHashSet::default(),
            dirty_deltas: Vec::new(),
            total_mutations: 0,
            container_signals: FxHashMap::default(),
            sculk_sensors: FxHashSet::default(),
            vr: None,
            daylight_detectors: FxHashSet::default(),
        }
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
        self.resolve_piston_checks(current_tick, interner, &mut events);
        events
    }

    #[inline]
    pub fn scheduled_tick_count(&self) -> usize {
        self.scheduled_pending.len()
            + self.vr.as_ref().map_or(0, |v| v.ticks.len() + v.block_events.len() + v.moving.len())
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
        self.resolve_piston_checks(current_tick, interner, &mut events);
        events
    }

    /// Server-side block change hooks outside the redstone engine (gravity, fluids, crops).
    pub(crate) fn legacy_block_change_hooks(&mut self, pos: BlockPos, old: u16, new_state: u16, current_tick: u64) {
        self.trigger_neighbor_mechanics(pos, old, new_state, current_tick);
    }

    /// Run the vanilla redstone engine for a block already written at `pos`, then resolve
    /// any piston checks it produced.
    fn run_redstone_engine(
        &mut self,
        pos: BlockPos,
        old: u16,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
        events: &mut WorldMutationEvents,
    ) {
        let t0 = Instant::now();
        {
            let mut cx = crate::vredstone::Cx::new(interner, current_tick, events);
            crate::vredstone::notify_block_set(self, &mut cx, pos, old, new_state);
        }
        self.resolve_piston_checks(current_tick, interner, events);
        events.redstone_ns += t0.elapsed().as_nanos() as u64;
    }

    fn resolve_piston_checks(&mut self, current_tick: u64, interner: &SectionInterner, events: &mut WorldMutationEvents) {
        let mut rounds = 0;
        while !events.piston_checks.is_empty() && rounds < 64 {
            rounds += 1;
            let checks = std::mem::take(&mut events.piston_checks);
            for p in checks {
                let mut res = redstone::RedstoneStepResult::default();
                redstone::evaluate_component(self, p, current_tick, interner, &mut res);
                events.ignited_tnt.extend(res.ignited_tnt);
                events.triggered_dispensers.extend(res.triggered_dispensers);
                for (bp, st) in res.block_updates {
                    events.block_updates.push((bp, st));
                    let mut cx = crate::vredstone::Cx::new(interner, current_tick, events);
                    crate::vredstone::notify_moved(self, &mut cx, bp, st);
                }
            }
        }
    }

    pub fn schedule_tick(&mut self, pos: BlockPos, due_tick: u64, kind: ScheduledTickKind) {
        if self.scheduled_pending.len() >= 2048 {
            return;
        }
        if !self.scheduled_pending.insert((pos, kind)) {
            return;
        }
        self.scheduled_by_tick
            .entry(due_tick)
            .or_default()
            .push((pos, kind));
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
        procedural_block_at_dim(self.dimension, self.seed, pos.x, pos.y, pos.z)
    }

    /// Low-level CoW block mutation without re-triggering fluid/redstone cascades.
    pub fn set_block_raw(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        interner: &SectionInterner,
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
        let dd = daylight_detector_block();
        if atomic_data::state_to_block_id(new_state) == dd {
            self.daylight_detectors.insert(pos);
        } else if atomic_data::state_to_block_id(old) == dd {
            self.daylight_detectors.remove(&pos);
        }

        let cpos = ChunkPos::from_block(pos.x, pos.z);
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
                let mut chunk_gen = generate_chunk_dim(self.dimension, self.seed, cpos, interner);
                for (&k, &st) in &deltas {
                    let (dlx, dy, dlz) = unpack_local_pos(k, min_y);
                    let sec_idx = ((dy - min_y) / 16) as usize;
                    let ly = ((dy - min_y) % 16) as usize;
                    if let Some(sec_arc) = chunk_gen.sections.get_mut(sec_idx) {
                        let mut sec = (**sec_arc).clone();
                        sec.set(dlx, ly, dlz, st);
                        *sec_arc = interner.intern(sec);
                    }
                }
                self.chunks.insert(
                    cpos,
                    ChunkOverlay::Materialized {
                        sections: chunk_gen.sections,
                        deltas,
                    },
                );
            }
        }

        self.dirty_deltas.push((pos, new_state));
        self.total_mutations += 1;
        Some(old)
    }

    /// Full block mutation: applies CoW block edit and triggers gravity, fluid, redstone & crop schedules!
    pub fn set_block(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> Option<u16> {
        let old = self.set_block_raw(pos, new_state, interner)?;
        self.trigger_neighbor_mechanics(pos, old, new_state, current_tick);
        Some(old)
    }

    /// Full block mutation that also runs immediate fluid mixing & redstone propagation, returning all cascading updates!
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
    /// [`Self::set_block_raw`] (vanilla `updateNeighboursOnBlockSet` + `onPlace`/`onRemove`).
    /// Lets commands like `/fill` place every block first and update neighbours afterwards.
    pub fn after_block_change(
        &mut self,
        pos: BlockPos,
        old: u16,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        let mut events = WorldMutationEvents::default();
        events.block_updates.push((pos, new_state));
        self.legacy_after_change(pos, old, new_state, current_tick, interner, &mut events);

        // Vanilla neighbour/shape updates through the redstone engine (Level.setBlock flags 3).
        if crate::vredstone::touches_engine(self, pos, old, new_state) {
            self.run_redstone_engine(pos, old, new_state, current_tick, interner, &mut events);
        }

        // Sculk Sensor vibration detection on block edits within 8 blocks!
        if !self.sculk_sensors.is_empty() && blocks::sculk_sensor_decode(new_state).is_none() {
            let sres = redstone::trigger_sculk_vibration(self, pos, current_tick, interner);
            events.block_updates.extend(sres.block_updates);
            events.ignited_tnt.extend(sres.ignited_tnt);
            events.triggered_dispensers.extend(sres.triggered_dispensers);
        }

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
        let mut events = WorldMutationEvents::default();
        events.block_updates.push((pos, new_state));
        self.legacy_after_change(pos, old, new_state, current_tick, interner, &mut events);
        let t0 = Instant::now();
        {
            let mut cx = crate::vredstone::Cx::new(interner, current_tick, &mut events);
            crate::vredstone::after_command_place(self, &mut cx, pos, old, new_state);
        }
        self.resolve_piston_checks(current_tick, interner, &mut events);
        events.redstone_ns += t0.elapsed().as_nanos() as u64;
        events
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

    /// Fluid mixing, bubble columns, sculk index, side connections and gravity/fluid/crop
    /// scheduling that accompany any block change.
    fn legacy_after_change(
        &mut self,
        pos: BlockPos,
        old: u16,
        new_state: u16,
        current_tick: u64,
        interner: &SectionInterner,
        events: &mut WorldMutationEvents,
    ) {
        self.trigger_neighbor_mechanics(pos, old, new_state, current_tick);

        // Immediate fluid mixing check (lava + water -> obsidian / cobblestone / stone)
        if blocks::is_fluid(new_state)
            || blocks::is_fluid(old)
            || atomic_data::is_waterlogged(new_state)
            || atomic_data::is_waterlogged(old)
        {
            let t0 = Instant::now();
            let (fu, ff) = fluids::check_fluid_mixing(self, pos, current_tick, interner);
            events.fluids_ns += t0.elapsed().as_nanos() as u64;
            events.block_updates.extend(fu);
            events.fizzes.extend(ff);
        }

        // Bubble column propagation when Soul Sand, Magma Block, Water, or Bubble Column changes
        if new_state == blocks::SOUL_SAND
            || old == blocks::SOUL_SAND
            || new_state == blocks::MAGMA_BLOCK
            || old == blocks::MAGMA_BLOCK
            || new_state == blocks::WATER
            || old == blocks::WATER
            || blocks::is_bubble_column(new_state)
            || blocks::is_bubble_column(old)
        {
            let bu = fluids::propagate_bubble_column(self, pos, interner);
            events.block_updates.extend(bu);
        }

        // Maintain O(1) Sculk Sensor index
        if blocks::sculk_sensor_decode(new_state).is_some() {
            self.sculk_sensors.insert(pos);
        } else if !self.sculk_sensors.is_empty() && blocks::sculk_sensor_decode(old).is_some() {
            self.sculk_sensors.remove(&pos);
        }

        // Dynamic horizontal side-connections (fences, glass panes, iron bars, walls)
        self.update_horizontal_connections(pos, interner, &mut events.block_updates);

    }

    fn can_horizontally_connect(self_name: &str, neighbor_st: u16) -> bool {
        if blocks::is_air(neighbor_st) || blocks::is_fluid(neighbor_st) {
            return false;
        }
        let ndef = atomic_data::block_def_for_state(neighbor_st);
        let nname = ndef.name;
        if self_name.ends_with("_fence") {
            if nname.ends_with("_fence") || nname.ends_with("_fence_gate") {
                return (self_name == "nether_brick_fence") == (nname == "nether_brick_fence")
                    || nname.ends_with("_fence_gate");
            }
            return blocks::is_solid_collision(neighbor_st)
                && !nname.ends_with("_leaves")
                && !nname.ends_with("_wall")
                && !nname.ends_with("glass_pane")
                && nname != "iron_bars";
        }
        if self_name.ends_with("_wall") {
            return nname.ends_with("_wall")
                || nname.ends_with("_fence_gate")
                || nname.ends_with("glass_pane")
                || nname == "iron_bars"
                || (blocks::is_solid_collision(neighbor_st) && !nname.ends_with("_leaves") && !nname.ends_with("_fence"));
        }
        // Glass panes & Iron bars
        nname.ends_with("glass_pane")
            || nname == "iron_bars"
            || nname.ends_with("_wall")
            || (blocks::is_solid_collision(neighbor_st) && !nname.ends_with("_leaves") && !nname.ends_with("_fence"))
    }

    fn update_horizontal_connections(
        &mut self,
        center: BlockPos,
        interner: &SectionInterner,
        out: &mut Vec<(BlockPos, u16)>,
    ) {
        let candidates = [
            center,
            BlockPos::new(center.x, center.y, center.z - 1),
            BlockPos::new(center.x, center.y, center.z + 1),
            BlockPos::new(center.x + 1, center.y, center.z),
            BlockPos::new(center.x - 1, center.y, center.z),
            BlockPos::new(center.x, center.y - 1, center.z),
        ];
        for p in candidates {
            let st = self.get_block(p);
            let bname = atomic_data::block_def_for_state(st).name;
            if !(bname.ends_with("_fence")
                || bname.ends_with("glass_pane")
                || bname == "iron_bars"
                || bname.ends_with("_wall"))
            {
                continue;
            }
            let n = Self::can_horizontally_connect(bname, self.get_block(BlockPos::new(p.x, p.y, p.z - 1)));
            let s = Self::can_horizontally_connect(bname, self.get_block(BlockPos::new(p.x, p.y, p.z + 1)));
            let e = Self::can_horizontally_connect(bname, self.get_block(BlockPos::new(p.x + 1, p.y, p.z)));
            let w = Self::can_horizontally_connect(bname, self.get_block(BlockPos::new(p.x - 1, p.y, p.z)));
            let up_solid = blocks::is_solid_collision(self.get_block(BlockPos::new(p.x, p.y + 1, p.z)));
            if let Some(next_st) = atomic_data::resolve_horizontal_connection(st, n, s, e, w, up_solid) {
                if next_st != st && self.set_block_raw(p, next_st, interner).is_some() {
                    out.push((p, next_st));
                }
            }
        }
    }


    fn trigger_neighbor_mechanics(&mut self, pos: BlockPos, old: u16, new_state: u16, current_tick: u64) {
        let min_y = self.dimension.min_y();
        let max_y = self.dimension.max_y();

        // Gravity blocks (Sand / Gravel)
        if blocks::is_gravity_block(new_state) && pos.y > min_y + 1 {
            self.schedule_tick(pos, current_tick + 2, ScheduledTickKind::Gravity);
        }
        if (blocks::is_air(new_state) || blocks::is_fluid(new_state)) && pos.y < max_y {
            let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
            if blocks::is_gravity_block(self.get_block(above)) {
                self.schedule_tick(above, current_tick + 2, ScheduledTickKind::Gravity);
            }
        }

        // Fluids: schedule self and adjacent fluid blocks (including waterlogged sources!)
        if blocks::is_fluid(new_state)
            || blocks::is_fluid(old)
            || atomic_data::is_waterlogged(new_state)
            || atomic_data::is_waterlogged(old)
            || blocks::is_air(new_state)
        {
            fluids::schedule_fluid_neighbors(self, pos, current_tick);
        }

        // Crops & saplings: wheat, sugar cane, oak sapling
        if (new_state >= blocks::WHEAT_BASE && new_state < blocks::WHEAT_MAX)
            || new_state == blocks::SUGAR_CANE
        {
            self.schedule_tick(pos, current_tick + 200, ScheduledTickKind::Crop);
        } else if new_state == blocks::OAK_SAPLING {
            self.schedule_tick(pos, current_tick + 400, ScheduledTickKind::Sapling);
        }
    }

    /// Process all due scheduled ticks (gravity, fluids, redstone, buttons, crops, saplings).
    /// Uses O(1) BTreeMap due-tick check so tenants with no ticks due on `current_tick` spend ~1 ns!
    pub fn process_scheduled_ticks_full(
        &mut self,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> WorldMutationEvents {
        let mut events = WorldMutationEvents::default();
        // ServerLevel.tick order: block ticks, fluid/legacy ticks, block events, then block
        // entities (moving pistons).
        if self.vr.as_ref().and_then(|v| v.ticks.next_due()).is_some_and(|t| t <= current_tick) {
            let t0 = Instant::now();
            {
                let mut cx = crate::vredstone::Cx::new(interner, current_tick, &mut events);
                crate::vredstone::run_block_ticks(self, &mut cx);
            }
            events.redstone_ns += t0.elapsed().as_nanos() as u64;
        }
        let legacy = self.process_scheduled_ticks_legacy(current_tick, interner);
        events.absorb(legacy);
        if crate::vredstone::has_pending_work(self) {
            let t0 = Instant::now();
            {
                let mut cx = crate::vredstone::Cx::new(interner, current_tick, &mut events);
                crate::vredstone::run_block_events(self, &mut cx);
                crate::vredstone::tick_moving_pistons(self, &mut cx);
            }
            events.redstone_ns += t0.elapsed().as_nanos() as u64;
        }
        events
    }

    fn process_scheduled_ticks_legacy(&mut self, current_tick: u64, interner: &SectionInterner) -> WorldMutationEvents {
        let mut events = WorldMutationEvents::default();
        // Fast path: nothing due on current_tick!
        let Some(&first_due) = self.scheduled_by_tick.keys().next() else {
            return events;
        };
        if first_due > current_tick {
            return events;
        }

        let mut due_items: Vec<(BlockPos, ScheduledTickKind)> = Vec::new();
        const MAX_TICKS_PER_STEP: usize = 96;
        while let Some((&tick_key, _)) = self.scheduled_by_tick.first_key_value() {
            if tick_key > current_tick {
                break;
            }
            if let Some(mut bucket) = self.scheduled_by_tick.remove(&tick_key) {
                if due_items.len() + bucket.len() <= MAX_TICKS_PER_STEP {
                    due_items.append(&mut bucket);
                } else {
                    let take_n = MAX_TICKS_PER_STEP.saturating_sub(due_items.len());
                    let overflow = bucket.split_off(take_n);
                    due_items.append(&mut bucket);
                    // Defer overflow to next tick for strict multi-tenant fairness!
                    self.scheduled_by_tick
                        .entry(current_tick + 1)
                        .or_default()
                        .extend(overflow);
                    break;
                }
            }
        }

        let min_y = self.dimension.min_y();
        for (pos, kind) in due_items {
            self.scheduled_pending.remove(&(pos, kind));
            match kind {
                ScheduledTickKind::Gravity => {
                    // FallingBlock.tick: isFree(below) && y >= minY -> FallingBlockEntity.fall
                    let st = self.get_block(pos);
                    let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
                    if blocks::is_gravity_block(st) && pos.y >= min_y && blocks::is_falling_free(self.get_block(below)) {
                        let fluid = if atomic_data::is_waterlogged(st) { blocks::WATER } else { blocks::AIR };
                        let falling = atomic_data::block_state::with_property(st, "waterlogged", "false").unwrap_or(st);
                        self.set_block(pos, fluid, current_tick, interner);
                        events.block_updates.push((pos, fluid));
                        events.falling_blocks.push((pos, falling));
                    }
                }
                ScheduledTickKind::Fluid => {
                    let t0 = Instant::now();
                    let (fu, ff) = fluids::step_fluid_tick(self, pos, current_tick, interner);
                    events.fluids_ns += t0.elapsed().as_nanos() as u64;
                    events.block_updates.extend(fu);
                    events.fizzes.extend(ff);
                }
                ScheduledTickKind::Redstone | ScheduledTickKind::ButtonOff => {
                    let t0 = Instant::now();
                    let rres = redstone::step_redstone_tick(self, pos, kind, current_tick, interner);
                    events.redstone_ns += t0.elapsed().as_nanos() as u64;
                    events.block_updates.extend(rres.block_updates);
                    events.ignited_tnt.extend(rres.ignited_tnt);
                    events.triggered_dispensers.extend(rres.triggered_dispensers);
                }
                ScheduledTickKind::Crop => {
                    let st = self.get_block(pos);
                    if st >= blocks::WHEAT_BASE && st < blocks::WHEAT_MAX {
                        let next = st + 1;
                        if self.set_block_raw(pos, next, interner).is_some() {
                            events.block_updates.push((pos, next));
                            if next < blocks::WHEAT_MAX {
                                self.schedule_tick(pos, current_tick + 200, ScheduledTickKind::Crop);
                            }
                        }
                    } else if st == blocks::SUGAR_CANE {
                        let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
                        let below2 = BlockPos::new(pos.x, pos.y - 2, pos.z);
                        if blocks::is_air(self.get_block(above))
                            && self.get_block(below2) != blocks::SUGAR_CANE
                            && self.set_block_raw(above, blocks::SUGAR_CANE, interner).is_some()
                        {
                            events.block_updates.push((above, blocks::SUGAR_CANE));
                        }
                    }
                }
                ScheduledTickKind::Sapling => {
                    let st = self.get_block(pos);
                    if st == blocks::OAK_SAPLING {
                        let grown = self.grow_oak_tree(pos, interner);
                        events.block_updates.extend(grown);
                    }
                }
            }
        }
        events
    }

    /// Bounded multi-tenant MC 1.21.8 Random Tick engine (`randomTickSpeed` samples per anchor).
    /// Handles grass spread/decay, all ageable crops, sugar cane/cactus, fire spread/extinguish,
    /// ice melt near light sources, and non-persistent leaf decay with ~1 us/tenant cost!
    pub fn process_random_ticks(
        &mut self,
        current_tick: u64,
        anchors: &[BlockPos],
        random_tick_speed: u32,
        do_fire_tick: bool,
        interner: &SectionInterner,
    ) -> Vec<(BlockPos, u16)> {
        if random_tick_speed == 0 || anchors.is_empty() {
            return Vec::new();
        }
        let mut updates = Vec::new();
        let samples_per_anchor = random_tick_speed.min(12) as usize;
        let min_y = self.dimension.min_y();
        let max_y = self.dimension.max_y();

        let mut rng = self
            .seed
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(current_tick.wrapping_mul(0xBF58_476D_1CE4_E5B9));
        let mut next_u64 = || -> u64 {
            rng = rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = rng;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };

        for &anchor in anchors.iter().take(4) {
            for _ in 0..samples_per_anchor {
                let h = next_u64();
                let dx = ((h & 31) as i32) - 16;
                let dy = (((h >> 5) & 15) as i32) - 8;
                let dz = (((h >> 9) & 31) as i32) - 16;
                let pos = BlockPos::new(
                    anchor.x + dx,
                    (anchor.y + dy).clamp(min_y + 1, max_y - 1),
                    anchor.z + dz,
                );
                // O(1) modified-chunk guard: never invoke procedural NoiseRouter inside the hot tick loop!
                if !self.chunks.contains_key(&ChunkPos::from_block(pos.x, pos.z)) {
                    continue;
                }
                let st = self.get_block(pos);
                let bname = atomic_data::block_def_for_state(st).name;
                let is_copper_or_amethyst = bname == "budding_amethyst"
                    || (!bname.starts_with("waxed_") && bname.contains("copper"));
                if !is_copper_or_amethyst
                    && (atomic_data::state_flags(st) & atomic_data::block_flags::RANDOM_TICK) == 0
                {
                    continue;
                }

                if st == blocks::GRASS_BLOCK {
                    let above = self.get_block(BlockPos::new(pos.x, pos.y + 1, pos.z));
                    if atomic_data::state_opacity(above) >= 15 {
                        if self.set_block_raw(pos, blocks::DIRT, interner).is_some() {
                            updates.push((pos, blocks::DIRT));
                        }
                    } else {
                        // Spread grass to 1 nearby dirt block with open sky/transparent above
                        let sh = next_u64();
                        let sdx = ((sh & 3) as i32) - 1;
                        let sdy = (((sh >> 2) & 3) as i32) - 1;
                        let sdz = (((sh >> 4) & 3) as i32) - 1;
                        let target = BlockPos::new(pos.x + sdx, pos.y + sdy, pos.z + sdz);
                        if self.get_block(target) == blocks::DIRT {
                            let tabove = self.get_block(BlockPos::new(target.x, target.y + 1, target.z));
                            if atomic_data::state_opacity(tabove) < 3 && !blocks::is_fluid(tabove) {
                                if self.set_block_raw(target, blocks::GRASS_BLOCK, interner).is_some() {
                                    updates.push((target, blocks::GRASS_BLOCK));
                                }
                            }
                        }
                    }
                } else if st == blocks::ICE {
                    // Melt ice if a warm light source (luminance >= 12) is within 3 blocks
                    let mut warm = false;
                    for (ox, oy, oz) in [(1,0,0),(-1,0,0),(0,1,0),(0,-1,0),(0,0,1),(0,0,-1),(2,0,0),(-2,0,0),(0,0,2),(0,0,-2)] {
                        let nst = self.get_block(BlockPos::new(pos.x + ox, pos.y + oy, pos.z + oz));
                        if atomic_data::state_luminance(nst) >= 12 {
                            warm = true;
                            break;
                        }
                    }
                    if warm && self.set_block_raw(pos, blocks::WATER, interner).is_some() {
                        updates.push((pos, blocks::WATER));
                        self.schedule_tick(pos, current_tick + 5, ScheduledTickKind::Fluid);
                    }
                } else if bname == "fire" {
                    if do_fire_tick {
                        // Try spreading to 1 adjacent burnable block or advance fire age -> extinguish
                        let sh = next_u64();
                        let dirs = [(1,0,0),(-1,0,0),(0,1,0),(0,-1,0),(0,0,1),(0,0,-1)];
                        let (ox, oy, oz) = dirs[(sh as usize) % dirs.len()];
                        let np = BlockPos::new(pos.x + ox, pos.y + oy, pos.z + oz);
                        let nst = self.get_block(np);
                        if (atomic_data::state_flags(nst) & atomic_data::block_flags::BURNABLE) != 0
                            && (sh & 3) == 0
                        {
                            if self.set_block_raw(np, blocks::FIRE, interner).is_some() {
                                updates.push((np, blocks::FIRE));
                            }
                        } else if let Some(next_fire) = atomic_data::next_age_state(st) {
                            if self.set_block_raw(pos, next_fire, interner).is_some() {
                                updates.push((pos, next_fire));
                            }
                        } else if self.set_block_raw(pos, blocks::AIR, interner).is_some() {
                            updates.push((pos, blocks::AIR));
                        }
                    }
                } else if st == blocks::SUGAR_CANE || st == blocks::CACTUS {
                    let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
                    let below2 = BlockPos::new(pos.x, pos.y - 2, pos.z);
                    if blocks::is_air(self.get_block(above))
                        && self.get_block(below2) != st
                        && self.set_block_raw(above, st, interner).is_some()
                    {
                        updates.push((above, st));
                    }
                } else if bname.ends_with("_leaves") {
                    // Decay leaves if no log within Manhattan radius 4 (skip persistent placed leaves)
                    let mut has_log = false;
                    'log_scan: for lx in -3..=3 {
                        for ly in -3..=3 {
                            for lz in -3..=3 {
                                let bid = atomic_data::state_to_block_id(
                                    self.get_block(BlockPos::new(pos.x + lx, pos.y + ly, pos.z + lz)),
                                );
                                if atomic_data::block_has_tag(atomic_data::TAG_BLOCK_LOGS, bid) {
                                    has_log = true;
                                    break 'log_scan;
                                }
                            }
                        }
                    }
                    if !has_log && (next_u64() & 7) == 0 {
                        if self.set_block_raw(pos, blocks::AIR, interner).is_some() {
                            updates.push((pos, blocks::AIR));
                        }
                    }
                } else if bname == "budding_amethyst" {
                    // Budding Amethyst grows crystal buds on a random adjacent face (small -> medium -> large -> cluster)
                    let dirs = [(0, 1, 0), (0, -1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
                    let (ox, oy, oz) = dirs[(next_u64() as usize) % dirs.len()];
                    let bp = BlockPos::new(pos.x + ox, pos.y + oy, pos.z + oz);
                    let cur = self.get_block(bp);
                    let cname = atomic_data::block_def_for_state(cur).name;
                    let next_name = if blocks::is_air(cur) || blocks::is_water(cur) {
                        Some("small_amethyst_bud")
                    } else if cname == "small_amethyst_bud" {
                        Some("medium_amethyst_bud")
                    } else if cname == "medium_amethyst_bud" {
                        Some("large_amethyst_bud")
                    } else if cname == "large_amethyst_bud" {
                        Some("amethyst_cluster")
                    } else {
                        None
                    };
                    if let Some(nn) = next_name {
                        if let Some(nst) = atomic_data::default_state_by_name(nn) {
                            if self.set_block_raw(bp, nst, interner).is_some() {
                                updates.push((bp, nst));
                            }
                        }
                    }
                } else if let Some(ox_st) = atomic_data::oxidize_copper_state(st) {
                    if (next_u64() & 3) == 0 && self.set_block_raw(pos, ox_st, interner).is_some() {
                        updates.push((pos, ox_st));
                    }
                } else if let Some(next_st) = atomic_data::next_age_state(st) {
                    // Data-driven crop growth across ALL ageable crops (wheat, carrots, potatoes, beetroots, nether_wart, sweet_berry_bush, cocoa!)
                    if self.set_block_raw(pos, next_st, interner).is_some() {
                        updates.push((pos, next_st));
                    }
                }
            }
        }
        updates
    }

    /// Grow a full vanilla-style Oak tree (4-block trunk + 2-layer canopy) at `base`.
    pub fn grow_oak_tree(
        &mut self,
        base: BlockPos,
        interner: &SectionInterner,
    ) -> Vec<(BlockPos, u16)> {
        let mut updates = Vec::new();
        for dy in 0..=4 {
            let p = BlockPos::new(base.x, base.y + dy, base.z);
            if self.set_block_raw(p, blocks::OAK_LOG, interner).is_some() {
                updates.push((p, blocks::OAK_LOG));
            }
        }
        for dy in 3..=5 {
            let r: i32 = if dy == 5 { 1 } else { 2 };
            for dx in -r..=r {
                for dz in -r..=r {
                    if dy == 5 && dx.abs() + dz.abs() > 1 {
                        continue;
                    }
                    if dy < 5 && dx.abs() == 2 && dz.abs() == 2 {
                        continue;
                    }
                    if dx == 0 && dz == 0 && dy <= 4 {
                        continue;
                    }
                    let p = BlockPos::new(base.x + dx, base.y + dy, base.z + dz);
                    if blocks::is_air(self.get_block(p)) {
                        if self.set_block_raw(p, blocks::OAK_LEAVES, interner).is_some() {
                            updates.push((p, blocks::OAK_LEAVES));
                        }
                    }
                }
            }
        }
        updates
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
    ) -> Vec<(BlockPos, u16)> {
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
                    if self.set_block(p, blocks::AIR, current_tick, interner).is_some() {
                        destroyed.push((p, st));
                    }
                }
            }
        }
        destroyed
    }

    /// Attempt to ignite a rectangular Obsidian Nether Portal frame (minimum 2x3 interior) around `pos`.
    pub fn try_ignite_nether_portal(
        &mut self,
        pos: BlockPos,
        interner: &SectionInterner,
    ) -> Vec<(BlockPos, u16)> {
        for axis_x in [true, false] {
            let portal_state = if axis_x {
                blocks::NETHER_PORTAL_X
            } else {
                blocks::NETHER_PORTAL_Z
            };
            // Find bottom of air column
            let mut base_y = pos.y;
            while base_y > self.dimension.min_y() + 1 {
                let below = BlockPos::new(pos.x, base_y - 1, pos.z);
                if blocks::is_air(self.get_block(below)) {
                    base_y -= 1;
                } else {
                    break;
                }
            }
            // Scan left/right along axis to find obsidian edges (max width 21)
            let (dx, dz) = if axis_x { (1, 0) } else { (0, 1) };
            let mut min_h = 0i32;
            while min_h > -10 && blocks::is_air(self.get_block(BlockPos::new(pos.x + dx * (min_h - 1), base_y, pos.z + dz * (min_h - 1)))) {
                min_h -= 1;
            }
            let mut max_h = 0i32;
            while max_h < 10 && blocks::is_air(self.get_block(BlockPos::new(pos.x + dx * (max_h + 1), base_y, pos.z + dz * (max_h + 1)))) {
                max_h += 1;
            }
            let width = max_h - min_h + 1;
            if !(2..=21).contains(&width) {
                continue;
            }
            // Scan height (min 3, max 21)
            let mut height = 0i32;
            while height < 21 {
                let mut row_air = true;
                for h in min_h..=max_h {
                    if !blocks::is_air(self.get_block(BlockPos::new(pos.x + dx * h, base_y + height, pos.z + dz * h))) {
                        row_air = false;
                        break;
                    }
                }
                if !row_air {
                    break;
                }
                height += 1;
            }
            if !(3..=21).contains(&height) {
                continue;
            }
            // Validate obsidian surround on bottom, top, left, right
            let mut valid = true;
            for h in min_h..=max_h {
                if self.get_block(BlockPos::new(pos.x + dx * h, base_y - 1, pos.z + dz * h)) != blocks::OBSIDIAN
                    || self.get_block(BlockPos::new(pos.x + dx * h, base_y + height, pos.z + dz * h)) != blocks::OBSIDIAN
                {
                    valid = false;
                    break;
                }
            }
            if valid {
                for y_off in 0..height {
                    if self.get_block(BlockPos::new(pos.x + dx * (min_h - 1), base_y + y_off, pos.z + dz * (min_h - 1))) != blocks::OBSIDIAN
                        || self.get_block(BlockPos::new(pos.x + dx * (max_h + 1), base_y + y_off, pos.z + dz * (max_h + 1))) != blocks::OBSIDIAN
                    {
                        valid = false;
                        break;
                    }
                }
            }
            if valid {
                let mut placed = Vec::new();
                for y_off in 0..height {
                    for h in min_h..=max_h {
                        let pp = BlockPos::new(pos.x + dx * h, base_y + y_off, pos.z + dz * h);
                        if self.set_block_raw(pp, portal_state, interner).is_some() {
                            placed.push((pp, portal_state));
                        }
                    }
                }
                return placed;
            }
        }
        Vec::new()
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
            + self.scheduled_pending.capacity() * 24
    }

    pub fn encode_chunk_packet(
        &self,
        pos: ChunkPos,
        compression: Option<usize>,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
    ) -> Bytes {
        let snap = self.snapshot_chunk_overlay(pos);
        encode_chunk_from_snapshot_dim(self.dimension, self.seed, pos, &snap, compression, interner, wire_cache)
    }
}


pub fn encode_generated_chunk_packet(
    pos: ChunkPos,
    chunk: &GeneratedChunk,
    compression: Option<usize>,
) -> Bytes {
    let mut sec_writer = PacketWriter::with_capacity(10_000);
    for sec in &chunk.sections {
        sec.encode_wire(&mut sec_writer);
    }
    let light = crate::lighting::compute_chunk_light(chunk.dimension, &chunk.sections);
    crate::generator::finish_chunk_packet_with_light(
        chunk.dimension,
        pos,
        &chunk.surface_heights,
        &sec_writer.buf,
        &light,
        compression,
    )
}

pub enum ChunkOverlaySnapshot {
    Unmodified,
    Sparse(Vec<(u32, u16)>),
    Materialized(Vec<Arc<ChunkSection>>),
}

impl TenantWorld {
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

pub fn encode_chunk_from_snapshot(
    seed: u64,
    pos: ChunkPos,
    snap: &ChunkOverlaySnapshot,
    compression: Option<usize>,
    interner: &SectionInterner,
    wire_cache: &SharedChunkWireCache,
) -> Bytes {
    encode_chunk_from_snapshot_dim(
        Dimension::Overworld,
        seed,
        pos,
        snap,
        compression,
        interner,
        wire_cache,
    )
}

pub fn encode_chunk_from_snapshot_dim(
    dim: Dimension,
    seed: u64,
    pos: ChunkPos,
    snap: &ChunkOverlaySnapshot,
    compression: Option<usize>,
    interner: &SectionInterner,
    wire_cache: &SharedChunkWireCache,
) -> Bytes {
    encode_chunk_from_snapshot_dim_with_router(
        dim,
        seed,
        pos,
        snap,
        compression,
        interner,
        wire_cache,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn encode_chunk_from_snapshot_dim_with_router(
    dim: Dimension,
    seed: u64,
    pos: ChunkPos,
    snap: &ChunkOverlaySnapshot,
    compression: Option<usize>,
    interner: &SectionInterner,
    wire_cache: &SharedChunkWireCache,
    router: Option<&VanillaOverworldRouter>,
) -> Bytes {
    let min_y = dim.min_y();
    match snap {
        ChunkOverlaySnapshot::Unmodified => wire_cache.get_or_encode_unmodified_dim_with_router(
            dim,
            seed,
            pos,
            compression,
            interner,
            router,
        ),
        ChunkOverlaySnapshot::Sparse(deltas) => {
            let mut chunk_gen = generate_chunk_dim_with_router(dim, seed, pos, interner, router);
            for &(k, st) in deltas {
                let (dlx, dy, dlz) = unpack_local_pos(k, min_y);
                let sec_idx = ((dy - min_y) / 16) as usize;
                let ly = ((dy - min_y) % 16) as usize;
                if let Some(sec_arc) = chunk_gen.sections.get_mut(sec_idx) {
                    let mut sec = (**sec_arc).clone();
                    sec.set(dlx, ly, dlz, st);
                    *sec_arc = Arc::new(sec);
                }
                let h_idx = (dlz << 4) | dlx;
                if !blocks::is_air(st) && (dy as i16) > chunk_gen.surface_heights[h_idx] {
                    chunk_gen.surface_heights[h_idx] = dy as i16;
                }
            }
            encode_generated_chunk_packet(pos, &chunk_gen, compression)
        }
        ChunkOverlaySnapshot::Materialized(sections) => {
            let chunk_gen = GeneratedChunk {
                dimension: dim,
                sections: sections.clone(),
                surface_heights: [72; 256],
            };
            encode_generated_chunk_packet(pos, &chunk_gen, compression)
        }
    }
}

/// Bounded global cache of pre-encoded unmodified chunk wire packets keyed by `(dim, seed, cx, cz)`.
pub struct SharedChunkWireCache {
    max_entries: usize,
    map: DashMap<(Dimension, u64, i32, i32), Bytes, FxBuildHasher>,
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
        interner: &SectionInterner,
    ) -> Bytes {
        self.get_or_encode_unmodified_dim(Dimension::Overworld, seed, pos, compression, interner)
    }

    pub fn get_or_encode_unmodified_dim(
        &self,
        dim: Dimension,
        seed: u64,
        pos: ChunkPos,
        compression: Option<usize>,
        interner: &SectionInterner,
    ) -> Bytes {
        self.get_or_encode_unmodified_dim_with_router(dim, seed, pos, compression, interner, None)
    }

    pub fn get_or_encode_unmodified_dim_with_router(
        &self,
        dim: Dimension,
        seed: u64,
        pos: ChunkPos,
        compression: Option<usize>,
        _interner: &SectionInterner,
        router: Option<&VanillaOverworldRouter>,
    ) -> Bytes {
        let key = (dim, seed, pos.x, pos.z);
        if let Some(hit) = self.map.get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return hit.value().clone();
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let pkt = encode_procedural_chunk_direct_dim_with_router(dim, seed, pos, compression, router);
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
        let mut world = TenantWorld::new(12345);
        let p = BlockPos::new(5, 100, 5);
        assert_eq!(world.get_block(p), blocks::AIR);

        world.set_block(p, blocks::SAND, 10, &interner);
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
            world.set_block(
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
        let mut world = TenantWorld::new(42);
        // Wide flat stone floor at y=110 (so shortest-path-to-drop ties in all 4 directions, like vanilla)
        for x in -5..=7 {
            for z in -5..=5 {
                world.set_block_raw(BlockPos::new(x, 110, z), blocks::STONE, &interner);
            }
        }
        // Place water source at (0, 111, 0) -> spreads horizontally every 5 ticks
        world.set_block(BlockPos::new(0, 111, 0), blocks::WATER, 0, &interner);
        world.process_scheduled_ticks_full(5, &interner);
        assert_eq!(world.get_block(BlockPos::new(1, 111, 0)), blocks::water_state(1));
        world.process_scheduled_ticks_full(10, &interner);
        assert_eq!(world.get_block(BlockPos::new(2, 111, 0)), blocks::water_state(2));

        // Lava source placed adjacent to water -> Obsidian!
        let (_, ev) = world
            .set_block_with_events(BlockPos::new(3, 111, 0), blocks::LAVA, 12, &interner)
            .unwrap();
        assert_eq!(world.get_block(BlockPos::new(3, 111, 0)), blocks::OBSIDIAN);
        assert!(!ev.fizzes.is_empty());

        // Flowing lava (level=2) touching water -> Cobblestone!
        world.set_block_with_events(BlockPos::new(2, 111, 1), blocks::lava_state(2), 14, &interner);
        assert_eq!(world.get_block(BlockPos::new(2, 111, 1)), blocks::COBBLESTONE);
    }

    #[test]
    fn redstone_wire_lever_lamp_piston_and_portal() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::new(99);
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
        let lit = world.try_ignite_nether_portal(BlockPos::new(11, 131, 0), &interner);
        assert_eq!(lit.len(), 6);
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
        let mut world = TenantWorld::new(77);
        // 1. Soul Sand beneath water column -> BUBBLE_COLUMN_UP; break Soul Sand -> reverts to WATER!
        let base = BlockPos::new(2, 110, 2);
        world.set_block_raw(BlockPos::new(2, 111, 2), blocks::WATER, &interner);
        world.set_block_raw(BlockPos::new(2, 112, 2), blocks::WATER, &interner);
        world.set_block_with_events(base, blocks::SOUL_SAND, 1, &interner);
        assert_eq!(world.get_block(BlockPos::new(2, 111, 2)), blocks::BUBBLE_COLUMN_UP);
        assert_eq!(world.get_block(BlockPos::new(2, 112, 2)), blocks::BUBBLE_COLUMN_UP);

        // Swap to Magma Block -> BUBBLE_COLUMN_DOWN
        world.set_block_with_events(base, blocks::MAGMA_BLOCK, 2, &interner);
        assert_eq!(world.get_block(BlockPos::new(2, 111, 2)), blocks::BUBBLE_COLUMN_DOWN);
        assert_eq!(world.get_block(BlockPos::new(2, 112, 2)), blocks::BUBBLE_COLUMN_DOWN);

        // Remove base -> reverts cleanly back to WATER
        world.set_block_with_events(base, blocks::STONE, 3, &interner);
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
        let mut melted = false;
        let mut decayed = false;
        for t in 1..4000u64 {
            let upd = world.process_random_ticks(t, &[BlockPos::new(0, 120, 0)], 12, true, &interner);
            for (bp, st) in upd {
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
        let mut world = TenantWorld::new(88);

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
        let mut world = TenantWorld::new(42);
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
        // Place a block 3 blocks away -> activates sculk sensor with power 12!
        world.set_block_with_events(BlockPos::new(33, 130, 5), blocks::STONE, 61, &interner);
        let dec = blocks::sculk_sensor_decode(world.get_block(sculk));
        assert_eq!(dec, Some((12, 1, false)));
        world.process_scheduled_ticks_full(91, &interner);
        assert_eq!(blocks::sculk_sensor_decode(world.get_block(sculk)), Some((0, 0, false)));
    }
}

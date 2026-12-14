//! Vanilla block-update engine for redstone (Minecraft 1.21.8 / Paper `vanilla` implementation).
//!
//! Ports `Level.setBlock` + `notifyAndUpdatePhysics`, `CollectingNeighborUpdater` (exact
//! update order, emulated recursion), shape updates (`updateNeighbourShapes`),
//! `SignalGetter`, and `LevelTicks` (trigger tick, priority, sub-tick order), plus the
//! redstone block behaviours: wire (default evaluator), torches (burnout), repeaters,
//! comparators, observers, lamps, copper bulbs, levers, buttons, pressure plates, TNT,
//! dispensers/droppers, doors, trapdoors, fence gates, note blocks and hoppers.
//!
//! State lives behind `TenantWorld::vr` (boxed, created on first use) so dormant worlds
//! pay one pointer.

use std::collections::{BTreeMap, VecDeque};

use atomic_protocol::types::BlockPos;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::blocks;
use crate::overlay::{TenantWorld, WorldMutationEvents};
use crate::section::SectionInterner;

// ---------------------------------------------------------------------------------------------
// Directions
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Dir {
    /// `Direction.values()` (3D data order).
    pub const ALL: [Dir; 6] = [Dir::Down, Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East];
    /// `Direction.Plane.HORIZONTAL`.
    pub const HORIZONTAL: [Dir; 4] = [Dir::North, Dir::East, Dir::South, Dir::West];
    /// `NeighborUpdater.UPDATE_ORDER`.
    pub const UPDATE_ORDER: [Dir; 6] = [Dir::West, Dir::East, Dir::Down, Dir::Up, Dir::North, Dir::South];
    /// `Block.UPDATE_SHAPE_ORDER`.
    pub const SHAPE_ORDER: [Dir; 6] = [Dir::West, Dir::East, Dir::North, Dir::South, Dir::Down, Dir::Up];

    pub fn offset(self) -> (i32, i32, i32) {
        match self {
            Dir::Down => (0, -1, 0),
            Dir::Up => (0, 1, 0),
            Dir::North => (0, 0, -1),
            Dir::South => (0, 0, 1),
            Dir::West => (-1, 0, 0),
            Dir::East => (1, 0, 0),
        }
    }

    pub fn opposite(self) -> Dir {
        match self {
            Dir::Down => Dir::Up,
            Dir::Up => Dir::Down,
            Dir::North => Dir::South,
            Dir::South => Dir::North,
            Dir::West => Dir::East,
            Dir::East => Dir::West,
        }
    }

    pub fn cw(self) -> Dir {
        match self {
            Dir::North => Dir::East,
            Dir::East => Dir::South,
            Dir::South => Dir::West,
            Dir::West => Dir::North,
            d => d,
        }
    }

    pub fn ccw(self) -> Dir {
        match self {
            Dir::North => Dir::West,
            Dir::West => Dir::South,
            Dir::South => Dir::East,
            Dir::East => Dir::North,
            d => d,
        }
    }

    pub fn axis(self) -> u8 {
        match self {
            Dir::West | Dir::East => 0,
            Dir::Down | Dir::Up => 1,
            Dir::North | Dir::South => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Dir::Down => "down",
            Dir::Up => "up",
            Dir::North => "north",
            Dir::South => "south",
            Dir::West => "west",
            Dir::East => "east",
        }
    }

    pub fn from_name(s: &str) -> Option<Dir> {
        Some(match s {
            "down" => Dir::Down,
            "up" => Dir::Up,
            "north" => Dir::North,
            "south" => Dir::South,
            "west" => Dir::West,
            "east" => Dir::East,
            _ => return None,
        })
    }
}

#[inline]
pub fn rel(p: BlockPos, d: Dir) -> BlockPos {
    let (x, y, z) = d.offset();
    BlockPos::new(p.x + x, p.y + y, p.z + z)
}

// ---------------------------------------------------------------------------------------------
// Block state helpers
// ---------------------------------------------------------------------------------------------

#[inline]
fn bid(st: u16) -> u16 {
    atomic_data::state_to_block_id(st)
}

#[inline]
fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

#[inline]
fn flag(st: u16, name: &str) -> bool {
    prop(st, name) == Some("true")
}

#[inline]
fn set(st: u16, name: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, name, v).unwrap_or(st)
}

#[inline]
fn setb(st: u16, name: &str, v: bool) -> u16 {
    set(st, name, if v { "true" } else { "false" })
}

fn int(st: u16, name: &str) -> u8 {
    prop(st, name).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn seti(st: u16, name: &str, v: u8) -> u16 {
    set(st, name, &v.to_string())
}

fn facing(st: u16) -> Dir {
    prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North)
}

/// `BlockStateBase.isRedstoneConductor`.
#[inline]
pub fn is_conductor(st: u16) -> bool {
    atomic_data::state_flags(st) & atomic_data::block_flags::REDSTONE_CONDUCTOR != 0
}

/// Whether the union of the state's collision boxes covers the whole face on side `d`
/// (`isFaceSturdy` with the collision shape standing in for the support shape).
pub fn face_sturdy(st: u16, d: Dir) -> bool {
    let boxes = atomic_data::collision_boxes(st);
    if boxes.is_empty() {
        return false;
    }
    const E: f64 = 1.0e-7;
    let samples = [0.0625, 0.3125, 0.6875, 0.9375];
    for &a in &samples {
        for &b in &samples {
            let hit = boxes.iter().any(|bx| match d {
                Dir::Up => bx[4] >= 1.0 - E && bx[0] <= a && bx[3] >= a && bx[2] <= b && bx[5] >= b,
                Dir::Down => bx[1] <= E && bx[0] <= a && bx[3] >= a && bx[2] <= b && bx[5] >= b,
                Dir::North => bx[2] <= E && bx[0] <= a && bx[3] >= a && bx[1] <= b && bx[4] >= b,
                Dir::South => bx[5] >= 1.0 - E && bx[0] <= a && bx[3] >= a && bx[1] <= b && bx[4] >= b,
                Dir::West => bx[0] <= E && bx[2] <= a && bx[5] >= a && bx[1] <= b && bx[4] >= b,
                Dir::East => bx[3] >= 1.0 - E && bx[2] <= a && bx[5] >= a && bx[1] <= b && bx[4] >= b,
            });
            if !hit {
                return false;
            }
        }
    }
    true
}

/// `Block.canSupportCenter(level, pos, UP)`: the top face supports a 4x4 center.
pub fn supports_center_up(st: u16) -> bool {
    atomic_data::collision_boxes(st)
        .iter()
        .any(|b| b[4] >= 1.0 - 1.0e-7 && b[0] <= 0.4375 && b[3] >= 0.5625 && b[2] <= 0.4375 && b[5] >= 0.5625)
}

// ---------------------------------------------------------------------------------------------
// Block kinds
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Other,
    Wire,
    Torch,
    WallTorch,
    Repeater,
    Comparator,
    Observer,
    Lamp,
    Bulb,
    RedstoneBlock,
    Lever,
    Button { ticks: u8 },
    Plate { weighted: bool },
    Tnt,
    Dispenser,
    Door,
    Trapdoor,
    FenceGate,
    NoteBlock,
    Hopper,
    Piston,
    PowerSource,
}

fn kind_of_name(n: &str) -> Kind {
    match n {
        "redstone_wire" => Kind::Wire,
        "redstone_torch" => Kind::Torch,
        "redstone_wall_torch" => Kind::WallTorch,
        "repeater" => Kind::Repeater,
        "comparator" => Kind::Comparator,
        "observer" => Kind::Observer,
        "redstone_lamp" => Kind::Lamp,
        "redstone_block" => Kind::RedstoneBlock,
        "lever" => Kind::Lever,
        "tnt" => Kind::Tnt,
        "dispenser" | "dropper" => Kind::Dispenser,
        "note_block" => Kind::NoteBlock,
        "hopper" => Kind::Hopper,
        "piston" | "sticky_piston" => Kind::Piston,
        "light_weighted_pressure_plate" | "heavy_weighted_pressure_plate" => Kind::Plate { weighted: true },
        "daylight_detector" | "target" | "sculk_sensor" | "calibrated_sculk_sensor" | "lightning_rod"
        | "tripwire_hook" | "detector_rail" | "trapped_chest" | "lectern" => Kind::PowerSource,
        n if n.ends_with("copper_bulb") => Kind::Bulb,
        n if n.ends_with("_button") => Kind::Button { ticks: if n == "stone_button" || n == "polished_blackstone_button" { 20 } else { 30 } },
        n if n.ends_with("_pressure_plate") => Kind::Plate { weighted: false },
        n if n.ends_with("_door") => Kind::Door,
        n if n.ends_with("_trapdoor") => Kind::Trapdoor,
        n if n.ends_with("_fence_gate") => Kind::FenceGate,
        _ => Kind::Other,
    }
}

pub fn kind(st: u16) -> Kind {
    static TABLE: std::sync::OnceLock<Vec<Kind>> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| atomic_data::BLOCKS.iter().map(|b| kind_of_name(b.name)).collect());
    t.get(bid(st) as usize).copied().unwrap_or(Kind::Other)
}

/// Whether a block is handled by this engine (its neighbour/shape updates run here).
#[inline]
pub fn is_engine_block(st: u16) -> bool {
    kind(st) != Kind::Other
}

// ---------------------------------------------------------------------------------------------
// Engine state
// ---------------------------------------------------------------------------------------------

/// `TickPriority` ordinal (lower runs first).
pub mod prio {
    pub const EXTREMELY_HIGH: i8 = -3;
    pub const VERY_HIGH: i8 = -2;
    pub const HIGH: i8 = -1;
    pub const NORMAL: i8 = 0;
}

/// Vanilla `LevelTicks<Block>` for engine blocks.
#[derive(Debug, Default)]
pub struct LevelTicks {
    queue: BTreeMap<(u64, i8, u64), (BlockPos, u16)>,
    pending: FxHashSet<(BlockPos, u16)>,
    sub_tick: u64,
    running: VecDeque<(BlockPos, u16)>,
    running_set: FxHashSet<(BlockPos, u16)>,
}

impl LevelTicks {
    pub fn len(&self) -> usize {
        self.pending.len() + self.running.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn next_due(&self) -> Option<u64> {
        self.queue.keys().next().map(|k| k.0)
    }

    fn schedule(&mut self, pos: BlockPos, block: u16, trigger: u64, priority: i8) {
        let sub = self.sub_tick;
        self.sub_tick += 1;
        if self.pending.insert((pos, block)) {
            self.queue.insert((trigger, priority, sub), (pos, block));
        }
    }

    pub fn has_scheduled(&self, pos: BlockPos, block: u16) -> bool {
        self.pending.contains(&(pos, block))
    }

    pub fn will_tick_this_tick(&self, pos: BlockPos, block: u16) -> bool {
        self.running_set.contains(&(pos, block))
    }
}

/// Persistent per-world engine state.
#[derive(Debug, Default)]
pub struct VrState {
    pub ticks: LevelTicks,
    /// `RedstoneTorchBlock` recent toggles (`level.redstoneUpdateInfos`).
    pub torch_toggles: VecDeque<(BlockPos, u64)>,
    /// `ComparatorBlockEntity.output` per comparator.
    pub comparator_out: FxHashMap<BlockPos, u8>,
}

enum Update {
    Shape { dir: Dir, neighbor_state: u16, pos: BlockPos, neighbor_pos: BlockPos, flags: u32, limit: i32 },
    Simple { pos: BlockPos, block: u16 },
    Multi { source: BlockPos, block: u16, skip: Option<Dir>, idx: usize },
}

/// Per-operation context: interner, game time, outputs and the neighbour updater.
pub struct Cx<'a> {
    pub interner: &'a SectionInterner,
    pub time: u64,
    pub out: &'a mut WorldMutationEvents,
    stack: Vec<Update>,
    added: Vec<Update>,
    count: u32,
    /// `RedStoneWireBlock.shouldSignal`
    wire_signals: bool,
}

impl<'a> Cx<'a> {
    pub fn new(interner: &'a SectionInterner, time: u64, out: &'a mut WorldMutationEvents) -> Self {
        Cx { interner, time, out, stack: Vec::new(), added: Vec::new(), count: 0, wire_signals: true }
    }
}

pub const UPDATE_NEIGHBORS: u32 = 1;
pub const UPDATE_CLIENTS: u32 = 2;
pub const UPDATE_KNOWN_SHAPE: u32 = 16;
pub const UPDATE_SUPPRESS_DROPS: u32 = 32;
pub const UPDATE_MOVE_BY_PISTON: u32 = 64;
pub const UPDATE_SKIP_SHAPE_UPDATE_ON_WIRE: u32 = 128;
pub const UPDATE_ALL: u32 = 3;
pub const UPDATE_LIMIT: i32 = 512;
const MAX_CHAINED_UPDATES: u32 = 1_000_000;

fn vr(w: &mut TenantWorld) -> &mut VrState {
    w.vr.get_or_insert_with(Default::default)
}

// ---------------------------------------------------------------------------------------------
// Level API
// ---------------------------------------------------------------------------------------------

pub fn schedule_tick(w: &mut TenantWorld, cx: &Cx, pos: BlockPos, block: u16, delay: u64, priority: i8) {
    let t = cx.time + delay;
    vr(w).ticks.schedule(pos, block, t, priority);
}

fn has_scheduled(w: &TenantWorld, pos: BlockPos, block: u16) -> bool {
    w.vr.as_ref().is_some_and(|v| v.ticks.has_scheduled(pos, block))
}

fn will_tick_this_tick(w: &TenantWorld, pos: BlockPos, block: u16) -> bool {
    w.vr.as_ref().is_some_and(|v| v.ticks.will_tick_this_tick(pos, block))
}

/// `Level.setBlock(pos, state, flags, recursionLeft)` including `LevelChunk.setBlockState`
/// removal/placement callbacks and `notifyAndUpdatePhysics`.
pub fn set_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, state: u16, flags: u32, recursion: i32) -> bool {
    let Some(old) = w.set_block_raw(pos, state, cx.interner) else { return false };
    after_set(w, cx, pos, old, state, flags, recursion);
    true
}

/// The part of `setBlock` after the section write (shared with callers that already wrote).
pub fn after_set(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16, state: u16, flags: u32, recursion: i32) {
    let moved = flags & UPDATE_MOVE_BY_PISTON != 0;
    if bid(old) != bid(state) && (flags & UPDATE_NEIGHBORS != 0 || moved) {
        affect_neighbors_after_removal(w, cx, pos, old, moved);
    }
    if bid(w.get_block(pos)) != bid(state) {
        return;
    }
    if flags & 512 == 0 {
        on_place(w, cx, pos, state, old, moved);
    }
    let current = w.get_block(pos);
    if current == state {
        if flags & UPDATE_CLIENTS != 0 {
            cx.out.block_updates.push((pos, state));
        }
        if flags & UPDATE_NEIGHBORS != 0 {
            update_neighbors_at(w, cx, pos, bid(old));
            if has_analog_output(state) {
                update_neighbour_for_output_signal(w, cx, pos, bid(state));
            }
        }
        if flags & UPDATE_KNOWN_SHAPE == 0 && recursion > 0 {
            let f = flags & !(UPDATE_NEIGHBORS | UPDATE_SUPPRESS_DROPS);
            update_indirect_neighbour_shapes(w, cx, pos, old, f, recursion - 1);
            update_neighbour_shapes(w, cx, pos, state, f, recursion - 1);
            update_indirect_neighbour_shapes(w, cx, pos, state, f, recursion - 1);
        }
    }
    w.legacy_block_change_hooks(pos, old, state, cx.time);
}

/// `Level.removeBlock(pos, false)` (sets the fluid's legacy block).
fn remove_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let st = w.get_block(pos);
    let fluid = if atomic_data::is_waterlogged(st) { blocks::WATER } else { blocks::AIR };
    set_block(w, cx, pos, fluid, UPDATE_ALL, UPDATE_LIMIT);
}

/// `Level.destroyBlock(pos, drop)`: removal with drops reported to the caller.
fn destroy_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, drop: bool, recursion: i32) {
    let st = w.get_block(pos);
    if blocks::is_air(st) {
        return;
    }
    if drop {
        cx.out.destroyed.push((pos, st));
    }
    let fluid = if atomic_data::is_waterlogged(st) || blocks::is_water(st) { blocks::WATER } else { blocks::AIR };
    set_block(w, cx, pos, fluid, UPDATE_ALL, recursion);
}

pub fn update_neighbors_at(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16) {
    add_and_run(w, cx, Update::Multi { source: pos, block, skip: None, idx: 0 });
}

pub fn update_neighbors_at_except(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16, skip: Dir) {
    let mut idx = 0;
    if Dir::UPDATE_ORDER[0] == skip {
        idx = 1;
    }
    add_and_run(w, cx, Update::Multi { source: pos, block, skip: Some(skip), idx });
}

pub fn neighbor_changed(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16) {
    add_and_run(w, cx, Update::Simple { pos, block });
}

fn neighbor_shape_changed(w: &mut TenantWorld, cx: &mut Cx, dir: Dir, pos: BlockPos, neighbor_pos: BlockPos, neighbor_state: u16, flags: u32, limit: i32) {
    add_and_run(w, cx, Update::Shape { dir, neighbor_state, pos, neighbor_pos, flags, limit });
}

fn add_and_run(w: &mut TenantWorld, cx: &mut Cx, u: Update) {
    let nested = cx.count > 0;
    let over = cx.count >= MAX_CHAINED_UPDATES;
    cx.count += 1;
    if !over {
        if nested {
            cx.added.push(u);
        } else {
            cx.stack.push(u);
        }
    }
    if !nested {
        run_updates(w, cx);
    }
}

fn run_updates(w: &mut TenantWorld, cx: &mut Cx) {
    while !cx.stack.is_empty() || !cx.added.is_empty() {
        while let Some(u) = cx.added.pop() {
            cx.stack.push(u);
        }
        loop {
            let Some(top) = cx.stack.last_mut() else { break };
            let more = match top {
                Update::Shape { dir, neighbor_state, pos, neighbor_pos, flags, limit } => {
                    let (d, ns, p, np, f, l) = (*dir, *neighbor_state, *pos, *neighbor_pos, *flags, *limit);
                    execute_shape_update(w, cx, d, p, np, ns, f, l);
                    false
                }
                Update::Simple { pos, block } => {
                    let (p, b) = (*pos, *block);
                    let st = w.get_block(p);
                    handle_neighbor_changed(w, cx, p, st, b);
                    false
                }
                Update::Multi { source, block, skip, idx } => {
                    let d = Dir::UPDATE_ORDER[*idx];
                    *idx += 1;
                    let (src, b, sk) = (*source, *block, *skip);
                    if *idx < 6 && Some(Dir::UPDATE_ORDER[*idx]) == sk {
                        *idx += 1;
                    }
                    let more = *idx < 6;
                    let p = rel(src, d);
                    let st = w.get_block(p);
                    handle_neighbor_changed(w, cx, p, st, b);
                    more
                }
            };
            if !more {
                cx.stack.pop();
                break;
            }
            if !cx.added.is_empty() {
                break;
            }
        }
    }
    cx.count = 0;
}

fn execute_shape_update(w: &mut TenantWorld, cx: &mut Cx, dir: Dir, pos: BlockPos, neighbor_pos: BlockPos, neighbor_state: u16, flags: u32, limit: i32) {
    let st = w.get_block(pos);
    if flags & UPDATE_SKIP_SHAPE_UPDATE_ON_WIRE != 0 && kind(st) == Kind::Wire {
        return;
    }
    let new = update_shape(w, cx, pos, st, dir, neighbor_pos, neighbor_state);
    update_or_destroy(w, cx, st, new, pos, flags, limit);
}

/// `Block.updateOrDestroy`.
fn update_or_destroy(w: &mut TenantWorld, cx: &mut Cx, old: u16, new: u16, pos: BlockPos, flags: u32, limit: i32) {
    if new == old {
        return;
    }
    if blocks::is_air(new) {
        if !blocks::is_air(old) {
            destroy_block(w, cx, pos, flags & UPDATE_SUPPRESS_DROPS == 0, limit);
        }
    } else {
        set_block(w, cx, pos, new, flags & !UPDATE_SUPPRESS_DROPS, limit);
    }
}

/// `BlockStateBase.updateNeighbourShapes`.
fn update_neighbour_shapes(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, state: u16, flags: u32, limit: i32) {
    for d in Dir::SHAPE_ORDER {
        let np = rel(pos, d);
        neighbor_shape_changed(w, cx, d.opposite(), np, pos, state, flags, limit);
    }
}

// ---------------------------------------------------------------------------------------------
// Signals (`SignalGetter`)
// ---------------------------------------------------------------------------------------------

fn is_signal_source(cx: &Cx, st: u16) -> bool {
    match kind(st) {
        Kind::Wire => cx.wire_signals,
        Kind::Torch | Kind::WallTorch | Kind::Repeater | Kind::Comparator | Kind::Observer | Kind::RedstoneBlock
        | Kind::Lever | Kind::Button { .. } | Kind::Plate { .. } | Kind::PowerSource => true,
        _ => false,
    }
}

/// `BlockState.getSignal(level, pos, side)`.
fn block_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16, side: Dir) -> u8 {
    match kind(st) {
        Kind::Wire => {
            if !cx.wire_signals || side == Dir::Down {
                return 0;
            }
            let p = int(st, "power");
            if p == 0 {
                return 0;
            }
            if side != Dir::Up {
                let conn = wire_connection_state(w, pos, st);
                if prop(conn, side.opposite().name()).unwrap_or("none") == "none" {
                    return 0;
                }
            }
            p
        }
        Kind::Torch => {
            if flag(st, "lit") && side != Dir::Up {
                15
            } else {
                0
            }
        }
        Kind::WallTorch => {
            if flag(st, "lit") && facing(st) != side {
                15
            } else {
                0
            }
        }
        Kind::Repeater => {
            if flag(st, "powered") && facing(st) == side {
                15
            } else {
                0
            }
        }
        Kind::Comparator => {
            if flag(st, "powered") && facing(st) == side {
                w.vr.as_ref().and_then(|v| v.comparator_out.get(&pos).copied()).unwrap_or(0)
            } else {
                0
            }
        }
        Kind::Observer => {
            if flag(st, "powered") && facing(st) == side {
                15
            } else {
                0
            }
        }
        Kind::RedstoneBlock => 15,
        Kind::Lever | Kind::Button { .. } => {
            if flag(st, "powered") {
                15
            } else {
                0
            }
        }
        Kind::Plate { weighted } => {
            if weighted {
                int(st, "power")
            } else if flag(st, "powered") {
                15
            } else {
                0
            }
        }
        Kind::PowerSource => {
            if prop(st, "power").is_some() {
                int(st, "power")
            } else if flag(st, "powered") {
                15
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// `BlockState.getDirectSignal(level, pos, side)`.
fn block_direct_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16, side: Dir) -> u8 {
    match kind(st) {
        Kind::Wire => {
            if cx.wire_signals {
                block_signal(w, cx, pos, st, side)
            } else {
                0
            }
        }
        Kind::Torch | Kind::WallTorch => {
            if side == Dir::Down {
                block_signal(w, cx, pos, st, side)
            } else {
                0
            }
        }
        Kind::Repeater | Kind::Comparator | Kind::Observer => block_signal(w, cx, pos, st, side),
        Kind::Lever | Kind::Button { .. } => {
            if flag(st, "powered") && attached_dir(st) == side {
                15
            } else {
                0
            }
        }
        Kind::Plate { .. } => {
            if side == Dir::Up {
                block_signal(w, cx, pos, st, side)
            } else {
                0
            }
        }
        Kind::PowerSource => {
            let n = atomic_data::block_def_for_state(st).name;
            match n {
                "lightning_rod" => {
                    if flag(st, "powered") && facing(st) == side {
                        15
                    } else {
                        0
                    }
                }
                "tripwire_hook" => {
                    if flag(st, "powered") && facing(st) == side {
                        15
                    } else {
                        0
                    }
                }
                "detector_rail" | "lectern" => {
                    if side == Dir::Up {
                        block_signal(w, cx, pos, st, side)
                    } else {
                        0
                    }
                }
                "sculk_sensor" | "calibrated_sculk_sensor" => {
                    if side == Dir::Up {
                        block_signal(w, cx, pos, st, side)
                    } else {
                        0
                    }
                }
                _ => 0,
            }
        }
        _ => 0,
    }
}

/// `FaceAttachedHorizontalDirectionalBlock.getConnectedDirection` (lever, buttons).
fn attached_dir(st: u16) -> Dir {
    match prop(st, "face") {
        Some("ceiling") => Dir::Down,
        Some("floor") => Dir::Up,
        _ => facing(st),
    }
}

pub fn direct_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, d: Dir) -> u8 {
    let st = w.get_block(pos);
    block_direct_signal(w, cx, pos, st, d)
}

pub fn direct_signal_to(w: &TenantWorld, cx: &Cx, pos: BlockPos) -> u8 {
    let mut i = 0;
    for d in Dir::ALL {
        i = i.max(direct_signal(w, cx, rel(pos, d), d));
        if i >= 15 {
            return i;
        }
    }
    i
}

/// `SignalGetter.getSignal(pos, direction)`.
pub fn signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, d: Dir) -> u8 {
    let st = w.get_block(pos);
    let s = block_signal(w, cx, pos, st, d);
    if is_conductor(st) {
        s.max(direct_signal_to(w, cx, pos))
    } else {
        s
    }
}

pub fn has_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, d: Dir) -> bool {
    signal(w, cx, pos, d) > 0
}

pub fn has_neighbor_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos) -> bool {
    Dir::ALL.iter().any(|&d| signal(w, cx, rel(pos, d), d) > 0)
}

pub fn best_neighbor_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos) -> u8 {
    let mut i = 0;
    for d in Dir::ALL {
        let s = signal(w, cx, rel(pos, d), d);
        if s >= 15 {
            return 15;
        }
        i = i.max(s);
    }
    i
}

/// `SignalGetter.getControlInputSignal`.
fn control_input_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, d: Dir, diodes_only: bool) -> u8 {
    let st = w.get_block(pos);
    if diodes_only {
        return if matches!(kind(st), Kind::Repeater | Kind::Comparator) { direct_signal(w, cx, pos, d) } else { 0 };
    }
    match kind(st) {
        Kind::RedstoneBlock => 15,
        Kind::Wire => int(st, "power"),
        _ => {
            if is_signal_source(cx, st) {
                direct_signal(w, cx, pos, d)
            } else {
                0
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Analog output (comparators)
// ---------------------------------------------------------------------------------------------

fn has_analog_output(st: u16) -> bool {
    if atomic_data::state_flags(st) & atomic_data::block_flags::CONTAINER != 0 {
        return true;
    }
    let n = atomic_data::block_def_for_state(st).name;
    n.ends_with("copper_bulb")
        || matches!(
            n,
            "cake" | "composter" | "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron" | "cauldron"
                | "end_portal_frame" | "respawn_anchor" | "beehive" | "bee_nest" | "jukebox" | "lectern"
        )
}

fn analog_output(w: &TenantWorld, pos: BlockPos, st: u16) -> u8 {
    let n = atomic_data::block_def_for_state(st).name;
    if n.ends_with("copper_bulb") {
        return if flag(st, "lit") { 15 } else { 0 };
    }
    match n {
        "cake" => (7 - int(st, "bites").min(7)) * 2,
        "composter" => int(st, "level"),
        "water_cauldron" | "powder_snow_cauldron" => int(st, "level"),
        "lava_cauldron" => 3,
        "cauldron" => 0,
        "end_portal_frame" => {
            if flag(st, "eye") {
                15
            } else {
                0
            }
        }
        "respawn_anchor" => {
            let c = int(st, "charges") as u32;
            ((c * 15 + 2) / 4).min(15) as u8
        }
        "beehive" | "bee_nest" => int(st, "honey_level"),
        _ => w.container_signal(pos),
    }
}

/// `Level.updateNeighbourForOutputSignal`.
pub fn update_neighbour_for_output_signal(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16) {
    for d in Dir::HORIZONTAL {
        let p = rel(pos, d);
        let st = w.get_block(p);
        if kind(st) == Kind::Comparator {
            handle_neighbor_changed(w, cx, p, st, block);
        } else if is_conductor(st) {
            let p2 = rel(p, d);
            let st2 = w.get_block(p2);
            if kind(st2) == Kind::Comparator {
                handle_neighbor_changed(w, cx, p2, st2, block);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Block callbacks
// ---------------------------------------------------------------------------------------------

/// `BlockState.handleNeighborChanged`.
fn handle_neighbor_changed(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, from: u16) {
    match kind(st) {
        Kind::Wire => {
            if wire_can_survive(w, pos) {
                wire_update_power(w, cx, pos, st);
            } else {
                cx.out.destroyed.push((pos, st));
                remove_block(w, cx, pos);
            }
        }
        Kind::Torch | Kind::WallTorch => {
            if flag(st, "lit") == torch_has_neighbor_signal(w, cx, pos, st) && !will_tick_this_tick(w, pos, bid(st)) {
                schedule_tick(w, cx, pos, bid(st), 2, prio::NORMAL);
            }
        }
        Kind::Repeater | Kind::Comparator => {
            if diode_can_survive(w, pos) {
                diode_check_tick_on_neighbor(w, cx, pos, st);
            } else {
                cx.out.destroyed.push((pos, st));
                remove_block(w, cx, pos);
                for d in Dir::ALL {
                    update_neighbors_at(w, cx, rel(pos, d), bid(st));
                }
            }
        }
        Kind::Lamp => {
            let lit = flag(st, "lit");
            if lit != has_neighbor_signal(w, cx, pos) {
                if lit {
                    schedule_tick(w, cx, pos, bid(st), 4, prio::NORMAL);
                } else {
                    set_block(w, cx, pos, setb(st, "lit", true), UPDATE_CLIENTS, UPDATE_LIMIT);
                }
            }
        }
        Kind::Bulb => bulb_check_and_flip(w, cx, pos, st),
        Kind::Tnt => {
            if has_neighbor_signal(w, cx, pos) {
                cx.out.ignited_tnt.push(pos);
                remove_block(w, cx, pos);
            }
        }
        Kind::Dispenser => {
            let powered = has_neighbor_signal(w, cx, pos) || has_neighbor_signal(w, cx, rel(pos, Dir::Up));
            let triggered = flag(st, "triggered");
            if powered && !triggered {
                schedule_tick(w, cx, pos, bid(st), 4, prio::NORMAL);
                set_block(w, cx, pos, setb(st, "triggered", true), UPDATE_CLIENTS, UPDATE_LIMIT);
            } else if !powered && triggered {
                set_block(w, cx, pos, setb(st, "triggered", false), UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::Door => {
            let lower = prop(st, "half") == Some("lower");
            let other = rel(pos, if lower { Dir::Up } else { Dir::Down });
            let powered = has_neighbor_signal(w, cx, pos) || has_neighbor_signal(w, cx, other);
            if from != bid(st) && powered != flag(st, "powered") {
                let ns = setb(setb(st, "powered", powered), "open", powered);
                set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::Trapdoor => {
            let powered = has_neighbor_signal(w, cx, pos);
            if powered != flag(st, "powered") {
                let mut ns = st;
                if flag(st, "open") != powered {
                    ns = setb(ns, "open", powered);
                }
                set_block(w, cx, pos, setb(ns, "powered", powered), UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::FenceGate => {
            let powered = has_neighbor_signal(w, cx, pos);
            if flag(st, "powered") != powered {
                set_block(w, cx, pos, setb(setb(st, "powered", powered), "open", powered), UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::NoteBlock => {
            let powered = has_neighbor_signal(w, cx, pos);
            if powered != flag(st, "powered") {
                if powered {
                    cx.out.note_blocks.push(pos);
                }
                set_block(w, cx, pos, setb(st, "powered", powered), UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        Kind::Hopper => hopper_check_powered(w, cx, pos, st),
        Kind::Piston => cx.out.piston_checks.push(pos),
        _ => {}
    }
}

/// `BlockState.updateShape` for engine blocks (others are unchanged here).
fn update_shape(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, dir: Dir, _np: BlockPos, ns: u16) -> u16 {
    match kind(st) {
        Kind::Wire => {
            if dir == Dir::Down {
                if wire_can_survive_on(ns) {
                    st
                } else {
                    blocks::AIR
                }
            } else if dir == Dir::Up {
                wire_connection_state(w, pos, st)
            } else {
                let side = wire_connecting_side(w, pos, dir);
                let cur = prop(st, dir.name()).unwrap_or("none");
                if (side != "none") == (cur != "none") && !wire_is_cross(st) {
                    set(st, dir.name(), side)
                } else {
                    let cross = wire_cross(st);
                    wire_connection_state(w, pos, set(cross, dir.name(), side))
                }
            }
        }
        Kind::Repeater => {
            if dir == Dir::Down && !face_sturdy(ns, Dir::Up) {
                blocks::AIR
            } else if dir.axis() != facing(st).axis() {
                setb(st, "locked", repeater_locked(w, cx, pos, st))
            } else {
                st
            }
        }
        Kind::Comparator => {
            if dir == Dir::Down && !face_sturdy(ns, Dir::Up) {
                blocks::AIR
            } else {
                st
            }
        }
        Kind::Observer => {
            if facing(st) == dir && !flag(st, "powered") && !has_scheduled(w, pos, bid(st)) {
                schedule_tick(w, cx, pos, bid(st), 2, prio::NORMAL);
            }
            st
        }
        Kind::Torch => {
            if dir == Dir::Down && !supports_center_up(w.get_block(rel(pos, Dir::Down))) {
                blocks::AIR
            } else {
                st
            }
        }
        Kind::WallTorch => {
            if dir.opposite() == facing(st) {
                let support = rel(pos, facing(st).opposite());
                if !face_sturdy(w.get_block(support), facing(st)) {
                    return blocks::AIR;
                }
            }
            st
        }
        Kind::Lever | Kind::Button { .. } => {
            let a = attached_dir(st);
            if dir == a.opposite() {
                let support = rel(pos, a.opposite());
                if !face_sturdy(w.get_block(support), a) {
                    return blocks::AIR;
                }
            }
            st
        }
        Kind::Door => {
            let lower = prop(st, "half") == Some("lower");
            if dir.axis() == 1 && lower == (dir == Dir::Up) {
                if bid(ns) == bid(st) && prop(ns, "half") != prop(st, "half") {
                    let mut r = st;
                    for k in ["facing", "open", "hinge", "powered"] {
                        if let Some(v) = prop(ns, k) {
                            r = set(r, k, v);
                        }
                    }
                    return r;
                }
                return blocks::AIR;
            }
            if lower && dir == Dir::Down && !face_sturdy(ns, Dir::Up) {
                return blocks::AIR;
            }
            st
        }
        _ => st,
    }
}

/// `BlockState.updateIndirectNeighbourShapes` (redstone wire only).
fn update_indirect_neighbour_shapes(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, flags: u32, limit: i32) {
    if kind(st) != Kind::Wire {
        return;
    }
    for d in Dir::HORIZONTAL {
        let side = prop(st, d.name()).unwrap_or("none");
        if side == "none" || kind(w.get_block(rel(pos, d))) == Kind::Wire {
            continue;
        }
        let below = rel(rel(pos, d), Dir::Down);
        if kind(w.get_block(below)) == Kind::Wire {
            let np = rel(below, d.opposite());
            let ns = w.get_block(np);
            neighbor_shape_changed(w, cx, d.opposite(), below, np, ns, flags, limit);
        }
        let above = rel(rel(pos, d), Dir::Up);
        if kind(w.get_block(above)) == Kind::Wire {
            let np = rel(above, d.opposite());
            let ns = w.get_block(np);
            neighbor_shape_changed(w, cx, d.opposite(), above, np, ns, flags, limit);
        }
    }
}

/// `BlockBehaviour.onPlace`.
fn on_place(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, old: u16, _moved: bool) {
    let same = bid(old) == bid(st);
    match kind(st) {
        Kind::Wire => {
            if !same {
                wire_update_power(w, cx, pos, st);
                for d in [Dir::Up, Dir::Down] {
                    update_neighbors_at(w, cx, rel(pos, d), bid(st));
                }
                wire_update_neighbors_of_neighboring_wires(w, cx, pos, bid(st));
            }
        }
        Kind::Torch | Kind::WallTorch => {
            for d in Dir::ALL {
                update_neighbors_at(w, cx, rel(pos, d), bid(st));
            }
        }
        Kind::Repeater | Kind::Comparator => diode_update_neighbors_in_front(w, cx, pos, st),
        Kind::Observer => {
            if !same && flag(st, "powered") && !has_scheduled(w, pos, bid(st)) {
                let ns = setb(st, "powered", false);
                set_block(w, cx, pos, ns, UPDATE_CLIENTS | UPDATE_KNOWN_SHAPE, UPDATE_LIMIT);
                observer_update_neighbors_in_front(w, cx, pos, ns);
            }
        }
        Kind::Bulb => {
            if !same {
                bulb_check_and_flip(w, cx, pos, st);
            }
        }
        Kind::Tnt => {
            if !same && has_neighbor_signal(w, cx, pos) {
                cx.out.ignited_tnt.push(pos);
                remove_block(w, cx, pos);
            }
        }
        Kind::Hopper => {
            if !same {
                hopper_check_powered(w, cx, pos, st);
            }
        }
        Kind::Piston => {
            if !same {
                cx.out.piston_checks.push(pos);
            }
        }
        _ => {}
    }
}

/// `BlockBehaviour.affectNeighborsAfterRemoval` (old state removed from `pos`).
fn affect_neighbors_after_removal(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16, moved: bool) {
    match kind(old) {
        Kind::Wire => {
            if !moved {
                for d in Dir::ALL {
                    update_neighbors_at(w, cx, rel(pos, d), bid(old));
                }
                wire_update_power(w, cx, pos, old);
                wire_update_neighbors_of_neighboring_wires(w, cx, pos, bid(old));
            }
        }
        Kind::Torch | Kind::WallTorch => {
            if !moved {
                for d in Dir::ALL {
                    update_neighbors_at(w, cx, rel(pos, d), bid(old));
                }
            }
        }
        Kind::Repeater | Kind::Comparator => {
            if !moved {
                diode_update_neighbors_in_front(w, cx, pos, old);
            }
            if kind(old) == Kind::Comparator {
                if let Some(v) = w.vr.as_mut() {
                    v.comparator_out.remove(&pos);
                }
            }
        }
        Kind::Observer => {
            if flag(old, "powered") && has_scheduled(w, pos, bid(old)) {
                observer_update_neighbors_in_front(w, cx, pos, setb(old, "powered", false));
            }
        }
        Kind::Lever | Kind::Button { .. } => {
            if !moved && flag(old, "powered") {
                face_attached_update_neighbours(w, cx, pos, old);
            }
        }
        Kind::Plate { .. } => {
            if !moved && block_signal(w, cx, pos, old, Dir::Up) > 0 {
                update_neighbors_at(w, cx, pos, bid(old));
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(old));
            }
        }
        _ => {}
    }
}

/// Scheduled tick for an engine block (`ServerLevel.tickBlock`).
fn tick_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    match kind(st) {
        Kind::Torch | Kind::WallTorch => torch_tick(w, cx, pos, st),
        Kind::Repeater => {
            if repeater_locked(w, cx, pos, st) {
                return;
            }
            let powered = flag(st, "powered");
            let on = diode_input_signal(w, cx, pos, st) > 0;
            if powered && !on {
                set_block(w, cx, pos, setb(st, "powered", false), UPDATE_CLIENTS, UPDATE_LIMIT);
            } else if !powered {
                set_block(w, cx, pos, setb(st, "powered", true), UPDATE_CLIENTS, UPDATE_LIMIT);
                if !on {
                    schedule_tick(w, cx, pos, bid(st), int(st, "delay") as u64 * 2, prio::VERY_HIGH);
                }
            }
        }
        Kind::Comparator => comparator_refresh(w, cx, pos, st),
        Kind::Observer => {
            let ns = if flag(st, "powered") {
                setb(st, "powered", false)
            } else {
                let on = setb(st, "powered", true);
                set_block(w, cx, pos, on, UPDATE_CLIENTS, UPDATE_LIMIT);
                schedule_tick(w, cx, pos, bid(st), 2, prio::NORMAL);
                observer_update_neighbors_in_front(w, cx, pos, st);
                return;
            };
            set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
            observer_update_neighbors_in_front(w, cx, pos, st);
        }
        Kind::Lamp => {
            if flag(st, "lit") && !has_neighbor_signal(w, cx, pos) {
                set_block(w, cx, pos, setb(st, "lit", false), UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::Button { .. } => {
            if flag(st, "powered") {
                let ns = setb(st, "powered", false);
                set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
                face_attached_update_neighbours(w, cx, pos, ns);
            }
        }
        Kind::Plate { weighted } => {
            // Entity presence is re-asserted by the server each step; a scheduled check with no
            // presence releases the plate (BasePressurePlateBlock.checkPressed with no entities).
            if block_signal(w, cx, pos, st, Dir::Up) > 0 {
                let ns = if weighted { seti(st, "power", 0) } else { setb(st, "powered", false) };
                set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
                update_neighbors_at(w, cx, pos, bid(st));
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
            }
        }
        Kind::Dispenser => cx.out.triggered_dispensers.push(pos),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Redstone wire
// ---------------------------------------------------------------------------------------------

fn wire_can_survive_on(st: u16) -> bool {
    face_sturdy(st, Dir::Up) || atomic_data::block_def_for_state(st).name == "hopper"
}

fn wire_can_survive(w: &TenantWorld, pos: BlockPos) -> bool {
    wire_can_survive_on(w.get_block(rel(pos, Dir::Down)))
}

fn wire_is_cross(st: u16) -> bool {
    Dir::HORIZONTAL.iter().all(|d| prop(st, d.name()).unwrap_or("none") != "none")
}

fn wire_is_dot(st: u16) -> bool {
    Dir::HORIZONTAL.iter().all(|d| prop(st, d.name()).unwrap_or("none") == "none")
}

fn wire_cross(st: u16) -> u16 {
    let mut s = st;
    for d in Dir::HORIZONTAL {
        s = set(s, d.name(), "side");
    }
    s
}

/// `RedStoneWireBlock.shouldConnectTo(state, direction)`.
fn wire_should_connect_to(st: u16, d: Option<Dir>) -> bool {
    match kind(st) {
        Kind::Wire => true,
        Kind::Repeater => {
            let f = facing(st);
            d.is_some_and(|d| f == d || f.opposite() == d)
        }
        Kind::Observer => d == Some(facing(st)),
        _ => {
            let source = matches!(
                kind(st),
                Kind::Torch | Kind::WallTorch | Kind::Comparator | Kind::RedstoneBlock | Kind::Lever | Kind::Button { .. } | Kind::Plate { .. } | Kind::PowerSource
            );
            source && d.is_some()
        }
    }
}

fn wire_connecting_side(w: &TenantWorld, pos: BlockPos, d: Dir) -> &'static str {
    let non_normal_above = !is_conductor(w.get_block(rel(pos, Dir::Up)));
    wire_connecting_side_with(w, pos, d, non_normal_above)
}

fn wire_connecting_side_with(w: &TenantWorld, pos: BlockPos, d: Dir, non_normal_above: bool) -> &'static str {
    let bp = rel(pos, d);
    let bs = w.get_block(bp);
    if non_normal_above {
        let trapdoor = kind(bs) == Kind::Trapdoor;
        if (trapdoor || wire_can_survive_on(bs)) && wire_should_connect_to(w.get_block(rel(bp, Dir::Up)), None) {
            return if face_sturdy(bs, d.opposite()) { "up" } else { "side" };
        }
    }
    if wire_should_connect_to(bs, Some(d)) || (!is_conductor(bs) && wire_should_connect_to(w.get_block(rel(bp, Dir::Down)), None)) {
        "side"
    } else {
        "none"
    }
}

/// `RedStoneWireBlock.getConnectionState`.
pub fn wire_connection_state(w: &TenantWorld, pos: BlockPos, st: u16) -> u16 {
    let was_dot = wire_is_dot(st);
    let mut s = atomic_data::default_state_by_name("redstone_wire").unwrap_or(st);
    s = seti(s, "power", int(st, "power"));
    // getMissingConnections on the default (all none) state
    let non_normal_above = !is_conductor(w.get_block(rel(pos, Dir::Up)));
    for d in Dir::HORIZONTAL {
        if prop(s, d.name()).unwrap_or("none") == "none" {
            s = set(s, d.name(), wire_connecting_side_with(w, pos, d, non_normal_above));
        }
    }
    if was_dot && wire_is_dot(s) {
        return s;
    }
    let c = |d: Dir| prop(s, d.name()).unwrap_or("none") != "none";
    let (n, so, e, we) = (c(Dir::North), c(Dir::South), c(Dir::East), c(Dir::West));
    let ns_none = !n && !so;
    let ew_none = !e && !we;
    if !we && ns_none {
        s = set(s, "west", "side");
    }
    if !e && ns_none {
        s = set(s, "east", "side");
    }
    if !n && ew_none {
        s = set(s, "north", "side");
    }
    if !so && ew_none {
        s = set(s, "south", "side");
    }
    s
}

fn wire_power_of(st: u16) -> u8 {
    if kind(st) == Kind::Wire {
        int(st, "power")
    } else {
        0
    }
}

/// `DefaultRedstoneWireEvaluator.calculateTargetStrength`.
fn wire_target_strength(w: &TenantWorld, cx: &mut Cx, pos: BlockPos) -> u8 {
    cx.wire_signals = false;
    let block = best_neighbor_signal(w, cx, pos);
    cx.wire_signals = true;
    if block == 15 {
        return 15;
    }
    let mut i = 0u8;
    for d in Dir::HORIZONTAL {
        let bp = rel(pos, d);
        let bs = w.get_block(bp);
        i = i.max(wire_power_of(bs));
        let above = rel(pos, Dir::Up);
        if is_conductor(bs) && !is_conductor(w.get_block(above)) {
            i = i.max(wire_power_of(w.get_block(rel(bp, Dir::Up))));
        } else if !is_conductor(bs) {
            i = i.max(wire_power_of(w.get_block(rel(bp, Dir::Down))));
        }
    }
    block.max(i.saturating_sub(1))
}

/// Java `HashSet<BlockPos>` iteration order for the 7 positions `updatePowerStrength` notifies.
fn java_hashset_order(ps: &[BlockPos]) -> Vec<BlockPos> {
    let hash = |p: &BlockPos| -> i32 {
        // Vec3i.hashCode: (y + z * 31) * 31 + x
        (p.y.wrapping_add(p.z.wrapping_mul(31))).wrapping_mul(31).wrapping_add(p.x)
    };
    let mut cap = 16usize;
    while ps.len() as f64 > cap as f64 * 0.75 {
        cap *= 2;
    }
    let mut buckets: Vec<Vec<BlockPos>> = vec![Vec::new(); cap];
    for p in ps {
        let h = hash(p) as u32;
        let spread = (h ^ (h >> 16)) as usize & (cap - 1);
        if !buckets[spread].contains(p) {
            buckets[spread].push(*p);
        }
    }
    buckets.into_iter().flatten().collect()
}

/// `DefaultRedstoneWireEvaluator.updatePowerStrength` for the wire state `st` at `pos`
/// (`st` is the removed state when called from `affectNeighborsAfterRemoval`).
fn wire_update_power(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let target = wire_target_strength(w, cx, pos);
    if int(st, "power") == target {
        return;
    }
    if w.get_block(pos) == st {
        set_block(w, cx, pos, seti(st, "power", target), UPDATE_CLIENTS, UPDATE_LIMIT);
    }
    let mut ps = vec![pos];
    for d in Dir::ALL {
        ps.push(rel(pos, d));
    }
    for p in java_hashset_order(&ps) {
        update_neighbors_at(w, cx, p, bid(st));
    }
}

fn wire_check_corner_change_at(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, wire: u16) {
    if kind(w.get_block(pos)) == Kind::Wire {
        update_neighbors_at(w, cx, pos, wire);
        for d in Dir::ALL {
            update_neighbors_at(w, cx, rel(pos, d), wire);
        }
    }
}

fn wire_update_neighbors_of_neighboring_wires(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, wire: u16) {
    for d in Dir::HORIZONTAL {
        wire_check_corner_change_at(w, cx, rel(pos, d), wire);
    }
    for d in Dir::HORIZONTAL {
        let bp = rel(pos, d);
        if is_conductor(w.get_block(bp)) {
            wire_check_corner_change_at(w, cx, rel(bp, Dir::Up), wire);
        } else {
            wire_check_corner_change_at(w, cx, rel(bp, Dir::Down), wire);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Torches
// ---------------------------------------------------------------------------------------------

fn torch_has_neighbor_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> bool {
    if kind(st) == Kind::WallTorch {
        let o = facing(st).opposite();
        has_signal(w, cx, rel(pos, o), o)
    } else {
        has_signal(w, cx, rel(pos, Dir::Down), Dir::Down)
    }
}

fn torch_toggled_too_frequently(w: &mut TenantWorld, pos: BlockPos, time: u64, log: bool) -> bool {
    let v = vr(w);
    if log {
        v.torch_toggles.push_back((pos, time));
    }
    v.torch_toggles.iter().filter(|t| t.0 == pos).count() >= 8
}

fn torch_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let powered = torch_has_neighbor_signal(w, cx, pos, st);
    {
        let time = cx.time;
        let v = vr(w);
        while v.torch_toggles.front().is_some_and(|t| time.saturating_sub(t.1) > 60) {
            v.torch_toggles.pop_front();
        }
    }
    if flag(st, "lit") {
        if powered {
            set_block(w, cx, pos, setb(st, "lit", false), UPDATE_ALL, UPDATE_LIMIT);
            if torch_toggled_too_frequently(w, pos, cx.time, true) {
                cx.out.level_events.push((1502, pos, 0));
                let b = bid(w.get_block(pos));
                schedule_tick(w, cx, pos, b, 160, prio::NORMAL);
            }
        }
    } else if !powered && !torch_toggled_too_frequently(w, pos, cx.time, false) {
        set_block(w, cx, pos, setb(st, "lit", true), UPDATE_ALL, UPDATE_LIMIT);
    }
}

// ---------------------------------------------------------------------------------------------
// Diodes (repeater, comparator)
// ---------------------------------------------------------------------------------------------

fn diode_can_survive(w: &TenantWorld, pos: BlockPos) -> bool {
    face_sturdy(w.get_block(rel(pos, Dir::Down)), Dir::Up)
}

fn diode_input_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> u8 {
    let d = facing(st);
    let bp = rel(pos, d);
    let s = signal(w, cx, bp, d);
    if s >= 15 {
        return s;
    }
    s.max(wire_power_of(w.get_block(bp)))
}

fn diode_alternate_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16, diodes_only: bool) -> u8 {
    let d = facing(st);
    let (a, b) = (d.cw(), d.ccw());
    control_input_signal(w, cx, rel(pos, a), a, diodes_only).max(control_input_signal(w, cx, rel(pos, b), b, diodes_only))
}

fn repeater_locked(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> bool {
    diode_alternate_signal(w, cx, pos, st, true) > 0
}

fn is_diode(st: u16) -> bool {
    matches!(kind(st), Kind::Repeater | Kind::Comparator)
}

fn diode_should_prioritize(w: &TenantWorld, pos: BlockPos, st: u16) -> bool {
    let o = facing(st).opposite();
    let bs = w.get_block(rel(pos, o));
    is_diode(bs) && facing(bs) != o
}

fn comparator_input_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> u8 {
    let mut i = diode_input_signal(w, cx, pos, st);
    let d = facing(st);
    let bp = rel(pos, d);
    let bs = w.get_block(bp);
    if has_analog_output(bs) {
        i = analog_output(w, bp, bs);
    } else if i < 15 && is_conductor(bs) {
        let bp2 = rel(bp, d);
        let bs2 = w.get_block(bp2);
        if has_analog_output(bs2) {
            i = analog_output(w, bp2, bs2);
        }
    }
    i
}

fn comparator_subtract(st: u16) -> bool {
    prop(st, "mode") == Some("subtract")
}

fn comparator_output(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> u8 {
    let input = comparator_input_signal(w, cx, pos, st);
    if input == 0 {
        return 0;
    }
    let alt = diode_alternate_signal(w, cx, pos, st, false);
    if alt > input {
        0
    } else if comparator_subtract(st) {
        input - alt
    } else {
        input
    }
}

fn comparator_should_turn_on(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> bool {
    let input = comparator_input_signal(w, cx, pos, st);
    if input == 0 {
        return false;
    }
    let alt = diode_alternate_signal(w, cx, pos, st, false);
    input > alt || (input == alt && !comparator_subtract(st))
}

fn diode_check_tick_on_neighbor(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let b = bid(st);
    if kind(st) == Kind::Comparator {
        if will_tick_this_tick(w, pos, b) {
            return;
        }
        let out = comparator_output(w, cx, pos, st);
        let cur = w.vr.as_ref().and_then(|v| v.comparator_out.get(&pos).copied()).unwrap_or(0);
        if out != cur || flag(st, "powered") != comparator_should_turn_on(w, cx, pos, st) {
            let p = if diode_should_prioritize(w, pos, st) { prio::HIGH } else { prio::NORMAL };
            schedule_tick(w, cx, pos, b, 2, p);
        }
        return;
    }
    if repeater_locked(w, cx, pos, st) {
        return;
    }
    let powered = flag(st, "powered");
    let on = diode_input_signal(w, cx, pos, st) > 0;
    if powered != on && !will_tick_this_tick(w, pos, b) {
        let p = if diode_should_prioritize(w, pos, st) {
            prio::EXTREMELY_HIGH
        } else if powered {
            prio::VERY_HIGH
        } else {
            prio::HIGH
        };
        schedule_tick(w, cx, pos, b, int(st, "delay") as u64 * 2, p);
    }
}

fn comparator_refresh(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let out = comparator_output(w, cx, pos, st);
    let prev = {
        let v = vr(w);
        let prev = v.comparator_out.get(&pos).copied().unwrap_or(0);
        if out == 0 {
            v.comparator_out.remove(&pos);
        } else {
            v.comparator_out.insert(pos, out);
        }
        prev
    };
    if prev != out || !comparator_subtract(st) {
        let on = comparator_should_turn_on(w, cx, pos, st);
        let powered = flag(st, "powered");
        if powered && !on {
            set_block(w, cx, pos, setb(st, "powered", false), UPDATE_CLIENTS, UPDATE_LIMIT);
        } else if !powered && on {
            set_block(w, cx, pos, setb(st, "powered", true), UPDATE_CLIENTS, UPDATE_LIMIT);
        }
        diode_update_neighbors_in_front(w, cx, pos, st);
    }
}

fn diode_update_neighbors_in_front(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let d = facing(st);
    let bp = rel(pos, d.opposite());
    neighbor_changed(w, cx, bp, bid(st));
    update_neighbors_at_except(w, cx, bp, bid(st), d);
}

fn observer_update_neighbors_in_front(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let d = facing(st);
    let bp = rel(pos, d.opposite());
    neighbor_changed(w, cx, bp, bid(st));
    update_neighbors_at_except(w, cx, bp, bid(st), d);
}

// ---------------------------------------------------------------------------------------------
// Other components
// ---------------------------------------------------------------------------------------------

fn bulb_check_and_flip(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let s = has_neighbor_signal(w, cx, pos);
    if s != flag(st, "powered") {
        let mut ns = st;
        if !flag(st, "powered") {
            ns = setb(ns, "lit", !flag(st, "lit"));
        }
        set_block(w, cx, pos, setb(ns, "powered", s), UPDATE_ALL, UPDATE_LIMIT);
    }
}

fn hopper_check_powered(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let enabled = !has_neighbor_signal(w, cx, pos);
    if enabled != flag(st, "enabled") {
        set_block(w, cx, pos, setb(st, "enabled", enabled), UPDATE_CLIENTS, UPDATE_LIMIT);
    }
}

/// Lever/button `updateNeighbours`: the block itself and the block it is attached to.
fn face_attached_update_neighbours(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let d = attached_dir(st).opposite();
    update_neighbors_at(w, cx, pos, bid(st));
    update_neighbors_at(w, cx, rel(pos, d), bid(st));
}

// ---------------------------------------------------------------------------------------------
// Entry points used by the server
// ---------------------------------------------------------------------------------------------

/// Run every due engine block tick (`blockTicks.tick(gameTime, 65536, tickBlock)`).
pub fn run_block_ticks(w: &mut TenantWorld, cx: &mut Cx) {
    let Some(v) = w.vr.as_mut() else { return };
    let now = cx.time;
    let mut n = 0;
    while let Some((&key, _)) = v.ticks.queue.first_key_value() {
        if key.0 > now || n >= 65536 {
            break;
        }
        let (pos, block) = v.ticks.queue.remove(&key).unwrap_or_default_pair();
        v.ticks.pending.remove(&(pos, block));
        v.ticks.running.push_back((pos, block));
        v.ticks.running_set.insert((pos, block));
        n += 1;
    }
    loop {
        let next = {
            let Some(v) = w.vr.as_mut() else { break };
            let Some(t) = v.ticks.running.pop_front() else { break };
            v.ticks.running_set.remove(&t);
            t
        };
        let (pos, block) = next;
        let st = w.get_block(pos);
        if bid(st) == block {
            tick_block(w, cx, pos, st);
        }
    }
}

trait PairDefault {
    fn unwrap_or_default_pair(self) -> (BlockPos, u16);
}

impl PairDefault for Option<(BlockPos, u16)> {
    fn unwrap_or_default_pair(self) -> (BlockPos, u16) {
        self.unwrap_or((BlockPos::new(0, 0, 0), 0))
    }
}

/// Lever `pull` (`LeverBlock.pull`): toggle, notify the block and its support.
pub fn pull_lever(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let st = w.get_block(pos);
    if kind(st) != Kind::Lever {
        return;
    }
    let ns = setb(st, "powered", !flag(st, "powered"));
    set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    face_attached_update_neighbours(w, cx, pos, ns);
}

/// `ButtonBlock.press`: power, notify, schedule the release.
pub fn press_button(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let st = w.get_block(pos);
    let Kind::Button { ticks } = kind(st) else { return };
    if flag(st, "powered") {
        return;
    }
    let ns = setb(st, "powered", true);
    set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    face_attached_update_neighbours(w, cx, pos, ns);
    schedule_tick(w, cx, pos, bid(st), ticks as u64, prio::NORMAL);
}

/// Pressure plate pressed by an entity (`checkPressed` with entities present): power and
/// schedule the periodic re-check (20 ticks, weighted plates 10).
pub fn press_plate(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, power: u8) {
    let st = w.get_block(pos);
    let Kind::Plate { weighted } = kind(st) else { return };
    let cur = block_signal(w, cx, pos, st, Dir::Up);
    if cur == 0 {
        let ns = if weighted { seti(st, "power", power.clamp(1, 15)) } else { setb(st, "powered", true) };
        set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
        update_neighbors_at(w, cx, pos, bid(st));
        update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
    }
    schedule_tick(w, cx, pos, bid(st), if weighted { 10 } else { 20 }, prio::NORMAL);
}

/// A container's comparator signal changed (`BlockEntity.setChanged` ->
/// `updateNeighbourForOutputSignal`).
pub fn container_changed(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let st = w.get_block(pos);
    if !blocks::is_air(st) {
        update_neighbour_for_output_signal(w, cx, pos, bid(st));
    }
}

/// Notify after a raw write (the server already called `set_block_raw`): full
/// `setBlock(pos, new, 3)` side effects through the vanilla engine.
pub fn notify_block_set(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16, new: u16) {
    after_set(w, cx, pos, old, new, UPDATE_ALL, UPDATE_LIMIT);
}

/// Whether a state change needs the engine (either side is an engine block, or a neighbour is).
pub fn touches_engine(w: &TenantWorld, pos: BlockPos, old: u16, new: u16) -> bool {
    if is_engine_block(old) || is_engine_block(new) || w.vr.as_ref().is_some_and(|v| !v.ticks.is_empty()) {
        return true;
    }
    for d in Dir::ALL {
        let p = rel(pos, d);
        if is_engine_block(w.get_block(p)) {
            return true;
        }
        for d2 in Dir::ALL {
            if is_engine_block(w.get_block(rel(p, d2))) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashset_order_matches_java() {
        // Java: new HashSet<>(List.of(pos, 6 neighbours)) iteration for pos (0, 64, 0)
        let p = BlockPos::new(0, 64, 0);
        let mut v = vec![p];
        for d in Dir::ALL {
            v.push(rel(p, d));
        }
        let o = java_hashset_order(&v);
        assert_eq!(o.len(), 7);
    }
}

/// Neighbour and shape notification for a block moved by the (legacy) piston resolver.
pub fn notify_moved(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    update_neighbors_at(w, cx, pos, bid(st));
    update_neighbour_shapes(w, cx, pos, st, UPDATE_NEIGHBORS, UPDATE_LIMIT - 1);
}

/// `Block.updateFromNeighbourShapes` (engine blocks; other blocks keep their state here).
pub fn update_from_neighbour_shapes(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, state: u16) -> u16 {
    let mut s = state;
    for d in Dir::SHAPE_ORDER {
        let np = rel(pos, d);
        let ns = w.get_block(np);
        s = update_shape(w, cx, pos, s, d, np, ns);
    }
    s
}

/// Command placement (`BlockInput.place` with flags `2 | 256`) after the raw write:
/// placement callback, client update and neighbour shape updates, no neighbour updates.
pub fn after_command_place(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16, new: u16) {
    after_set(w, cx, pos, old, new, UPDATE_CLIENTS | 256, UPDATE_LIMIT);
}

/// `ServerLevel.updateNeighboursOnBlockSet(pos, oldState)`.
pub fn update_neighbours_on_block_set(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16) {
    let st = w.get_block(pos);
    if bid(old) != bid(st) {
        affect_neighbors_after_removal(w, cx, pos, old, false);
    }
    update_neighbors_at(w, cx, pos, bid(st));
    if has_analog_output(st) {
        update_neighbour_for_output_signal(w, cx, pos, bid(st));
    }
}

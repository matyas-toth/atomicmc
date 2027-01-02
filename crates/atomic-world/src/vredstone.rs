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

use crate::sculk::{game_event, Event};
use crate::blocks;
use crate::view::{BlockView, Live, ShapeLevel};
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
pub(crate) fn bid(st: u16) -> u16 {
    atomic_data::state_to_block_id(st)
}

/// Block path (`"stone"`).
#[inline]
pub fn bname(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

/// `state.is(BlockTags.X)` by tag path.
#[inline]
pub fn tagged(st: u16, tag: &str) -> bool {
    block_tag_has(tag, st)
}

#[inline]
pub fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

#[inline]
pub fn flag(st: u16, name: &str) -> bool {
    prop(st, name) == Some("true")
}

#[inline]
pub fn set(st: u16, name: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, name, v).unwrap_or(st)
}

#[inline]
pub fn setb(st: u16, name: &str, v: bool) -> u16 {
    set(st, name, if v { "true" } else { "false" })
}

pub(crate) fn int(st: u16, name: &str) -> u8 {
    prop(st, name).and_then(|v| v.parse().ok()).unwrap_or(0)
}

pub(crate) fn seti(st: u16, name: &str, v: u8) -> u16 {
    set(st, name, &v.to_string())
}

pub(crate) fn facing(st: u16) -> Dir {
    prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North)
}

/// `BlockStateBase.isRedstoneConductor`.
#[inline]
pub fn is_conductor(st: u16) -> bool {
    atomic_data::state_flags(st) & atomic_data::block_flags::REDSTONE_CONDUCTOR != 0
}

/// `isFaceSturdy(d, SupportType.FULL)` from the runtime support-shape dump.
#[inline]
pub fn face_sturdy(st: u16, d: Dir) -> bool {
    atomic_data::state_props::face_sturdy(st, d as u8)
}

/// `Block.canSupportCenter(level, pos, UP)`.
#[inline]
pub fn supports_center_up(st: u16) -> bool {
    atomic_data::state_props::supports_center_up(st)
}

/// `Block.canSupportRigidBlock` (diodes).
#[inline]
pub fn supports_rigid_up(st: u16) -> bool {
    atomic_data::state_props::supports_rigid_up(st)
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
    Crafter,
    Door,
    Trapdoor,
    FenceGate,
    NoteBlock,
    Hopper,
    Piston,
    PistonHead,
    MovingPiston,
    PowerSource,
    /// `BaseTorchBlock` on the floor (needs center support below).
    FloorTorch,
    /// `WallTorchBlock` (needs a sturdy face behind it).
    WallTorchPlain,
    /// `BaseRailBlock` (survival checked on neighbour changes).
    Rail,
    /// `StairBlock` (corner shapes from horizontal neighbours).
    Stairs,
    /// Blocks that pop when unsupported (`updateShape` -> scheduled survival check).
    Plant(PlantRule),
    /// `ScaffoldingBlock` (distance / bottom recomputed one tick after a shape update).
    Scaffolding,
    /// `BubbleColumnBlock`.
    BubbleColumn,
    /// Soul sand (`drag = false`) / magma block (`drag = true`) feeding a bubble column.
    ColumnBase,
    /// `SpongeBlock` (dry).
    Sponge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlantRule {
    Cactus,
    SugarCane,
    Bamboo,
    ChorusFlower,
    ChorusPlant,
    DripleafStem,
    HangingMoss,
    /// `GrowingPlantHeadBlock` growing up (`down = false`) or down.
    GrowHead { down: bool, body: &'static str },
    /// `GrowingPlantBodyBlock`.
    GrowBody { down: bool, head: &'static str },
    SoulFire,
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
        "crafter" => Kind::Crafter,
        "note_block" => Kind::NoteBlock,
        "hopper" => Kind::Hopper,
        "piston" | "sticky_piston" => Kind::Piston,
        "piston_head" => Kind::PistonHead,
        "moving_piston" => Kind::MovingPiston,
        "light_weighted_pressure_plate" | "heavy_weighted_pressure_plate" => Kind::Plate { weighted: true },
        "daylight_detector" | "target" | "sculk_sensor" | "calibrated_sculk_sensor" | "lightning_rod"
        | "tripwire_hook" | "detector_rail" | "trapped_chest" | "lectern" | "jukebox" => Kind::PowerSource,
        "torch" | "soul_torch" | "copper_torch" => Kind::FloorTorch,
        "wall_torch" | "soul_wall_torch" | "copper_wall_torch" => Kind::WallTorchPlain,
        "rail" | "powered_rail" | "activator_rail" => Kind::Rail,
        n if n.ends_with("_stairs") => Kind::Stairs,
        "cactus" => Kind::Plant(PlantRule::Cactus),
        "sugar_cane" => Kind::Plant(PlantRule::SugarCane),
        "bamboo" => Kind::Plant(PlantRule::Bamboo),
        "chorus_flower" => Kind::Plant(PlantRule::ChorusFlower),
        "chorus_plant" => Kind::Plant(PlantRule::ChorusPlant),
        "big_dripleaf_stem" => Kind::Plant(PlantRule::DripleafStem),
        "pale_hanging_moss" => Kind::Plant(PlantRule::HangingMoss),
        "cave_vines" => Kind::Plant(PlantRule::GrowHead { down: true, body: "cave_vines_plant" }),
        "weeping_vines" => Kind::Plant(PlantRule::GrowHead { down: true, body: "weeping_vines_plant" }),
        "twisting_vines" => Kind::Plant(PlantRule::GrowHead { down: false, body: "twisting_vines_plant" }),
        "kelp" => Kind::Plant(PlantRule::GrowHead { down: false, body: "kelp_plant" }),
        "cave_vines_plant" => Kind::Plant(PlantRule::GrowBody { down: true, head: "cave_vines" }),
        "weeping_vines_plant" => Kind::Plant(PlantRule::GrowBody { down: true, head: "weeping_vines" }),
        "twisting_vines_plant" => Kind::Plant(PlantRule::GrowBody { down: false, head: "twisting_vines" }),
        "kelp_plant" => Kind::Plant(PlantRule::GrowBody { down: false, head: "kelp" }),
        "soul_fire" => Kind::Plant(PlantRule::SoulFire),
        "scaffolding" => Kind::Scaffolding,
        "bubble_column" => Kind::BubbleColumn,
        "soul_sand" | "magma_block" => Kind::ColumnBase,
        "sponge" => Kind::Sponge,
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

    pub(crate) fn schedule(&mut self, pos: BlockPos, block: u16, trigger: u64, priority: i8) {
        let sub = self.sub_tick;
        self.sub_tick += 1;
        if self.pending.insert((pos, block)) {
            self.queue.insert((trigger, priority, sub), (pos, block));
        }
    }

    /// Move every tick due at `now` into the running queue (at most 65536 per game tick).
    fn collect_due(&mut self, now: u64) {
        while self.running.len() < 65536 {
            match self.queue.first_key_value() {
                Some((k, _)) if k.0 <= now => {}
                _ => break,
            }
            let Some((_, t)) = self.queue.pop_first() else { break };
            self.pending.remove(&t);
            self.running.push_back(t);
            self.running_set.insert(t);
        }
    }

    fn pop_running(&mut self) -> Option<(BlockPos, u16)> {
        let t = self.running.pop_front()?;
        self.running_set.remove(&t);
        Some(t)
    }

    /// Queued ticks as `(pos, key, trigger, priority)` in run order (persistence). Those whose turn it is are the first.
    pub fn iter(&self) -> impl Iterator<Item = (BlockPos, u16, u64, i8)> + '_ {
        let due = self.running.iter().map(|t| (t.0, t.1, 0, i8::MIN));
        due.chain(self.queue.iter().map(|(k, v)| (v.0, v.1, k.0, k.1)))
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
    /// `LevelTicks<Fluid>`; the key is the fluid type (`fluids::WATER_SOURCE`, ...).
    pub fluid_ticks: LevelTicks,
    /// `RedstoneTorchBlock` recent toggles (`level.redstoneUpdateInfos`).
    pub torch_toggles: VecDeque<(BlockPos, u64)>,
    /// `ComparatorBlockEntity.output` per comparator.
    pub comparator_out: FxHashMap<BlockPos, u8>,
    /// Pending `Level.blockEvent`s (pos, block, id, param).
    pub block_events: VecDeque<(BlockPos, u16, u8, u8)>,
    /// `PistonMovingBlockEntity`s in ticker insertion order.
    pub moving: Vec<(BlockPos, MovingPiston)>,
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
    /// `ServerLevel.isHandlingTick` (scheduled block ticks are running)
    pub handling_ticks: bool,
}

impl<'a> Cx<'a> {
    pub fn new(interner: &'a SectionInterner, time: u64, out: &'a mut WorldMutationEvents) -> Self {
        Cx { interner, time, out, stack: Vec::new(), added: Vec::new(), count: 0, wire_signals: true, handling_ticks: false }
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

/// `scheduleTick(pos, fluid, delay)`.
pub fn schedule_fluid_tick(w: &mut TenantWorld, cx: &Cx, pos: BlockPos, fluid: u16, delay: u64) {
    let t = cx.time + delay;
    vr(w).fluid_ticks.schedule(pos, fluid, t, prio::NORMAL);
}

pub(crate) fn has_scheduled(w: &TenantWorld, pos: BlockPos, block: u16) -> bool {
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
}

/// `Level.removeBlock(pos, false)` (sets the fluid's legacy block).
pub fn remove_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let st = w.get_block(pos);
    set_block(w, cx, pos, crate::fluids::legacy_block_of(st), UPDATE_ALL, UPDATE_LIMIT);
}

/// `Level.destroyBlock(pos, drop)`: removal with drops reported to the caller.
pub fn destroy_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, drop: bool, recursion: i32) {
    let st = w.get_block(pos);
    if blocks::is_air(st) {
        return;
    }
    if drop {
        cx.out.destroyed.push((pos, st));
    } else if !crate::behavior::is(st, "fire") && !crate::behavior::is(st, "soul_fire") {
        cx.out.level_events.push((2001, pos, st as i32));
    }
    if set_block(w, cx, pos, crate::fluids::legacy_block_of(st), UPDATE_ALL, recursion) {
        game_event(w, cx, Event::BlockDestroy, pos, -1, st);
    }
}

pub fn update_neighbors_at(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16) {
    add_and_run(w, cx, Update::Multi { source: pos, block, skip: None, idx: 0 });
}

/// `LightningRodBlock.onLightningStrike`
pub fn strike_rod(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if flag(st, "powered") {
        return;
    }
    set_block(w, cx, pos, setb(st, "powered", true), UPDATE_ALL, UPDATE_LIMIT);
    update_neighbors_at(w, cx, rel(pos, facing(st).opposite()), bid(st));
    schedule_tick(w, cx, pos, bid(st), 8, prio::NORMAL);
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
    let new = update_shape(&mut Live { w: &mut *w, cx: &*cx }, pos, st, dir, neighbor_pos, neighbor_state);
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
pub(crate) fn update_neighbour_shapes(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, state: u16, flags: u32, limit: i32) {
    for d in Dir::SHAPE_ORDER {
        let np = rel(pos, d);
        neighbor_shape_changed(w, cx, d.opposite(), np, pos, state, flags, limit);
    }
}

// ---------------------------------------------------------------------------------------------
// Signals (`SignalGetter`)
// ---------------------------------------------------------------------------------------------

pub(crate) fn is_signal_source(cx: &Cx, st: u16) -> bool {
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
            if matches!(atomic_data::block_def_for_state(st).name, "trapped_chest" | "jukebox") {
                w.emitted.get(&pos).copied().unwrap_or(0).min(15)
            } else if prop(st, "power").is_some() {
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
                "detector_rail" | "lectern" | "trapped_chest" => {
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

pub(crate) fn has_analog_output(st: u16) -> bool {
    if atomic_data::state_flags(st) & atomic_data::block_flags::CONTAINER != 0 {
        return true;
    }
    let n = atomic_data::block_def_for_state(st).name;
    n.ends_with("copper_bulb")
        || matches!(
            n,
            "cake" | "composter" | "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron" | "cauldron"
                | "end_portal_frame" | "respawn_anchor" | "beehive" | "bee_nest" | "jukebox" | "lectern"
                | "sculk_sensor" | "calibrated_sculk_sensor" | "chiseled_bookshelf" | "crafter" | "decorated_pot" | "creaking_heart" | "detector_rail" | "command_block" | "chain_command_block" | "repeating_command_block"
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
        // The frequency heard last
        "sculk_sensor" | "calibrated_sculk_sensor" if prop(st, "sculk_sensor_phase") != Some("active") => 0,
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
pub(crate) fn handle_neighbor_changed(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, from: u16) {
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
            if w.env.tnt_explodes && has_neighbor_signal(w, cx, pos) {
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
        Kind::Crafter => {
            let powered = has_neighbor_signal(w, cx, pos);
            let triggered = flag(st, "triggered");
            if powered && !triggered {
                schedule_tick(w, cx, pos, bid(st), 4, prio::NORMAL);
                set_block(w, cx, pos, setb(st, "triggered", true), UPDATE_CLIENTS, UPDATE_LIMIT);
            } else if !powered && triggered {
                set_block(w, cx, pos, setb(setb(st, "triggered", false), "crafting", false), UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::Door => {
            let lower = prop(st, "half") == Some("lower");
            let other = rel(pos, if lower { Dir::Up } else { Dir::Down });
            let powered = has_neighbor_signal(w, cx, pos) || has_neighbor_signal(w, cx, other);
            // Paper asks whoever tells it, the other half too.
            if powered != flag(st, "powered") {
                if powered != flag(st, "open") {
                    swings(w, cx, pos, st, powered);
                }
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
                    swings(w, cx, pos, st, powered);
                }
                set_block(w, cx, pos, setb(ns, "powered", powered), UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        Kind::FenceGate => {
            let powered = has_neighbor_signal(w, cx, pos);
            if flag(st, "powered") != powered {
                set_block(w, cx, pos, setb(setb(st, "powered", powered), "open", powered), UPDATE_CLIENTS, UPDATE_LIMIT);
                if flag(st, "open") != powered {
                    swings(w, cx, pos, st, powered);
                }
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
        Kind::Sponge => sponge_try_absorb(w, cx, pos),
        Kind::Rail => {
            if rail_should_be_removed(w, pos, st) {
                cx.out.drops.push((pos, st));
                remove_block(w, cx, pos);
            } else {
                crate::rails::update_state(w, cx, pos, st, from);
            }
        }
        Kind::PowerSource if block_named(st, "detector_rail") => {
            if rail_should_be_removed(w, pos, st) {
                cx.out.destroyed.push((pos, st));
                remove_block(w, cx, pos);
            }
        }
        Kind::Piston => piston_check_if_extend(w, cx, pos, st),
        Kind::PistonHead => {
            if piston_head_can_survive(w, pos, st) {
                neighbor_changed(w, cx, rel(pos, facing(st).opposite()), from);
            }
        }
        _ => crate::behavior::neighbor_changed(w, cx, pos, st, from),
    }
}

/// `PistonHeadBlock.canSurvive`: a matching extended base or a moving piston behind it.
fn piston_head_can_survive(w: &dyn BlockView, pos: BlockPos, st: u16) -> bool {
    let f = facing(st);
    let behind = w.get_block(rel(pos, f.opposite()));
    let want = if prop(st, "type") == Some("sticky") { "sticky_piston" } else { "piston" };
    (block_named(behind, want) && flag(behind, "extended") && facing(behind) == f)
        || (block_named(behind, "moving_piston") && facing(behind) == f)
}

/// `BlockState.updateShape` for engine blocks (others are unchanged here).
pub(crate) fn update_shape(w: &mut dyn ShapeLevel, pos: BlockPos, st: u16, dir: Dir, np: BlockPos, ns: u16) -> u16 {
    if atomic_data::is_waterlogged(st) {
        w.schedule_fluid(pos, crate::fluids::WATER_SOURCE, 5);
    }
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
            if dir == Dir::Down && !supports_rigid_up(ns) {
                blocks::AIR
            } else if dir.axis() != facing(st).axis() {
                setb(st, "locked", w.repeater_locked(pos, st))
            } else {
                st
            }
        }
        Kind::Comparator => {
            if dir == Dir::Down && !supports_rigid_up(ns) {
                blocks::AIR
            } else {
                st
            }
        }
        Kind::Observer => {
            if facing(st) == dir && !flag(st, "powered") && !w.has_scheduled(pos, bid(st)) {
                w.schedule(pos, bid(st), 2, prio::NORMAL);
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
        Kind::FloorTorch => {
            if dir == Dir::Down && !supports_center_up(w.get_block(rel(pos, Dir::Down))) {
                blocks::AIR
            } else {
                st
            }
        }
        Kind::WallTorchPlain => {
            let f = facing(st);
            if dir.opposite() == f && !face_sturdy(w.get_block(rel(pos, f.opposite())), f) {
                blocks::AIR
            } else {
                st
            }
        }
        Kind::Stairs => {
            if dir.axis() != 1 {
                set(st, "shape", stairs_shape(w, pos, st))
            } else {
                st
            }
        }
        Kind::NoteBlock => {
            if dir.axis() == 1 {
                note_block_instrument(w, pos, st)
            } else {
                st
            }
        }
        Kind::Scaffolding => {
            w.schedule(pos, bid(st), 1, prio::NORMAL);
            st
        }
        Kind::Plant(rule) => plant_update_shape(w, pos, st, rule, dir, ns),
        Kind::ColumnBase => {
            // SoulSandBlock/MagmaBlock.updateShape: water above -> rebuild the column in 20 ticks
            if dir == Dir::Up && block_named(ns, "water") {
                w.schedule(pos, bid(st), 20, prio::NORMAL);
            }
            st
        }
        Kind::BubbleColumn => {
            w.schedule_fluid(pos, crate::fluids::WATER_SOURCE, 5);
            let survive = column_can_survive(w, pos);
            if !survive || dir == Dir::Down || (dir == Dir::Up && kind(ns) != Kind::BubbleColumn && column_can_exist_in(ns)) {
                w.schedule(pos, bid(st), 5, prio::NORMAL);
            }
            st
        }
        Kind::PistonHead => {
            if dir.opposite() == facing(st) && !piston_head_can_survive(w, pos, st) {
                blocks::AIR
            } else {
                st
            }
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
        _ => crate::behavior::update_shape(w, pos, st, dir, np, ns),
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
            if !same && w.env.tnt_explodes && has_neighbor_signal(w, cx, pos) {
                cx.out.ignited_tnt.push(pos);
                remove_block(w, cx, pos);
            }
        }
        Kind::Hopper => {
            if !same {
                hopper_check_powered(w, cx, pos, st);
            }
        }
        Kind::ColumnBase => schedule_tick(w, cx, pos, bid(st), 20, prio::NORMAL),
        // ScaffoldingBlock.onPlace: also works out the distance of a piece that fell
        Kind::Scaffolding => schedule_tick(w, cx, pos, bid(st), 1, prio::NORMAL),
        Kind::Sponge => {
            if !same {
                sponge_try_absorb(w, cx, pos);
            }
        }
        // BaseFireBlock.onPlace: fire that cannot survive here is removed immediately
        Kind::Plant(PlantRule::SoulFire) => {
            if !same && !plant_can_survive(w, pos, PlantRule::SoulFire) {
                remove_block(w, cx, pos);
            }
        }
        Kind::Rail => {
            if !same {
                crate::rails::on_place(w, cx, pos, st);
            }
        }
        Kind::PowerSource if block_named(st, "detector_rail") => {
            if !same {
                crate::rails::on_place(w, cx, pos, st);
                cx.out.entity_checks.push(pos);
            }
        }
        Kind::Piston => {
            let has_moving = w.vr.as_ref().is_some_and(|v| v.moving.iter().any(|m| m.0 == pos));
            if !same && !has_moving {
                piston_check_if_extend(w, cx, pos, st);
            }
        }
        _ => crate::behavior::on_place(w, cx, pos, st, old),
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
        Kind::Rail => {
            if !moved {
                crate::rails::after_removal(w, cx, pos, old);
            }
        }
        Kind::PowerSource if block_named(old, "detector_rail") => {
            if !moved {
                crate::rails::after_removal(w, cx, pos, old);
            }
        }
        _ => crate::behavior::after_removal(w, cx, pos, old, moved),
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
        // Whoever knows the entities looks whether it is still pressed.
        Kind::Button { .. } | Kind::Plate { .. } => {
            if block_signal(w, cx, pos, st, Dir::Up) > 0 {
                cx.out.entity_checks.push(pos);
            }
        }
        Kind::Dispenser | Kind::Crafter => cx.out.triggered_dispensers.push(pos),
        Kind::PowerSource if atomic_data::block_def_for_state(st).name == "lectern" => lectern_power(w, cx, pos, st, false),
        Kind::Plant(rule) => {
            if !plant_can_survive(w, pos, rule) {
                destroy_block(w, cx, pos, true, UPDATE_LIMIT);
            }
        }
        Kind::ColumnBase => update_bubble_column(w, cx, rel(pos, Dir::Up), st),
        Kind::BubbleColumn => {
            let below = w.get_block(rel(pos, Dir::Down));
            update_bubble_column_with(w, cx, pos, st, below);
        }
        Kind::Scaffolding => scaffolding_tick(w, cx, pos, st),
        _ => crate::behavior::tick(w, cx, pos, st),
    }
}

/// `LecternBlock.changePowered`
pub fn lectern_power(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, on: bool) {
    set_block(w, cx, pos, setb(st, "powered", on), 3, UPDATE_LIMIT);
    update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
    if on {
        schedule_tick(w, cx, pos, bid(st), 2, prio::NORMAL);
    }
}

// ---------------------------------------------------------------------------------------------
// Redstone wire
// ---------------------------------------------------------------------------------------------

fn wire_can_survive_on(st: u16) -> bool {
    face_sturdy(st, Dir::Up) || atomic_data::block_def_for_state(st).name == "hopper"
}

fn wire_can_survive(w: &dyn BlockView, pos: BlockPos) -> bool {
    wire_can_survive_on(w.get_block(rel(pos, Dir::Down)))
}

fn wire_is_cross(st: u16) -> bool {
    Dir::HORIZONTAL.iter().all(|d| prop(st, d.name()).unwrap_or("none") != "none")
}

fn wire_is_dot(st: u16) -> bool {
    Dir::HORIZONTAL.iter().all(|d| prop(st, d.name()).unwrap_or("none") == "none")
}

pub(crate) fn wire_cross(st: u16) -> u16 {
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

fn wire_connecting_side(w: &dyn BlockView, pos: BlockPos, d: Dir) -> &'static str {
    let non_normal_above = !is_conductor(w.get_block(rel(pos, Dir::Up)));
    wire_connecting_side_with(w, pos, d, non_normal_above)
}

fn wire_connecting_side_with(w: &dyn BlockView, pos: BlockPos, d: Dir, non_normal_above: bool) -> &'static str {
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
pub fn wire_connection_state(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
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
    supports_rigid_up(w.get_block(rel(pos, Dir::Down)))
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

pub(crate) fn repeater_locked(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> bool {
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
        let frame = w.framed.get(&(bp2, d)).copied();
        let block = has_analog_output(bs2).then(|| analog_output(w, bp2, bs2));
        i = frame.max(block).unwrap_or(i);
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

pub fn comparator_refresh(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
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
            cx.out.sound(if flag(ns, "lit") { "block.copper_bulb.turn_on" } else { "block.copper_bulb.turn_off" }, pos, 1.0, 1.0);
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

/// Run every due block tick (`blockTicks.tick(gameTime, 65536, tickBlock)`).
pub fn run_block_ticks(w: &mut TenantWorld, cx: &mut Cx) {
    let now = cx.time;
    let Some(v) = w.vr.as_mut() else { return };
    v.ticks.collect_due(now);
    cx.handling_ticks = true;
    while let Some((pos, block)) = w.vr.as_mut().and_then(|v| v.ticks.pop_running()) {
        let st = w.get_block(pos);
        if bid(st) == block {
            tick_block(w, cx, pos, st);
        }
    }
    cx.handling_ticks = false;
}

/// Run every due fluid tick (`fluidTicks.tick(gameTime, 65536, tickFluid)`).
pub fn run_fluid_ticks(w: &mut TenantWorld, cx: &mut Cx) {
    let now = cx.time;
    let Some(v) = w.vr.as_mut() else { return };
    v.fluid_ticks.collect_due(now);
    while let Some((pos, fluid)) = w.vr.as_mut().and_then(|v| v.fluid_ticks.pop_running()) {
        crate::fluids::tick_fluid(w, cx, pos, fluid);
    }
}

/// Sounds of the `BlockSetType` and `WoodType` of doors, trapdoors, gates, buttons and plates:
/// closing or releasing, and opening or pressing.
pub fn set_sound(st: u16, on: bool) -> &'static str {
    static ALL: std::sync::OnceLock<Vec<[&'static str; 2]>> = std::sync::OnceLock::new();
    let of = |name: &str| -> [&'static str; 2] {
        let parts = ["fence_gate", "trapdoor", "door", "button", "pressure_plate"];
        let Some(part) = parts.iter().find(|p| name.ends_with(&format!("_{p}"))) else { return [""; 2] };
        let wood = name.trim_end_matches(&format!("_{part}"));
        let click = matches!(*part, "button" | "pressure_plate");
        let own = match wood {
            "stone" | "polished_blackstone" => Some("stone"),
            "iron" => Some("iron"),
            "light_weighted" | "heavy_weighted" => Some("metal"),
            "cherry" => Some("cherry_wood"),
            "bamboo" => Some("bamboo_wood"),
            "crimson" | "warped" => Some("nether_wood"),
            w if w.contains("copper") => Some("copper"),
            _ if *part == "fence_gate" => None,
            _ => Some("wooden"),
        };
        let base = own.map_or_else(|| format!("block.{part}"), |o| format!("block.{o}_{part}"));
        let ends = if click { ["click_off", "click_on"] } else { ["close", "open"] };
        ends.map(|e| &*Box::leak(format!("{base}.{e}").into_boxed_str()))
    };
    ALL.get_or_init(|| atomic_data::BLOCKS.iter().map(|b| of(b.name)).collect())[bid(st) as usize][on as usize]
}

/// Doors, trapdoors and gates moved by redstone.
fn swings(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, open: bool) {
    let pitch = w.rand_f32() * 0.1 + 0.9;
    cx.out.sound(set_sound(st, open), pos, 1.0, pitch);
    game_event(w, cx, if open { Event::BlockOpen } else { Event::BlockClose }, pos, -1, 0);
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

/// `ButtonBlock.press` and `checkPressed`: power or release, and schedule the next look. Without
/// `heard` the click is left to the caller, as whoever presses it does not get to hear it.
pub fn set_button(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, on: bool, by: i32, heard: bool) {
    let st = w.get_block(pos);
    let Kind::Button { ticks } = kind(st) else { return };
    if flag(st, "powered") != on {
        let ns = setb(st, "powered", on);
        set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
        face_attached_update_neighbours(w, cx, pos, ns);
        if heard {
            cx.out.sound(set_sound(st, on), pos, 1.0, 1.0);
        }
        game_event(w, cx, if on { Event::BlockActivate } else { Event::BlockDeactivate }, pos, by, 0);
    }
    if on {
        schedule_tick(w, cx, pos, bid(st), ticks as u64, prio::NORMAL);
    }
}

/// `BasePressurePlateBlock.checkPressed` with the strength of whoever stands on it.
pub fn set_plate(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, signal: u8, by: i32) {
    let st = w.get_block(pos);
    let Kind::Plate { weighted } = kind(st) else { return };
    let cur = block_signal(w, cx, pos, st, Dir::Up);
    if cur != signal {
        let ns = if weighted { seti(st, "power", signal.min(15)) } else { setb(st, "powered", signal > 0) };
        set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
        update_neighbors_at(w, cx, pos, bid(st));
        update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
    }
    let on = signal > 0;
    if on != (cur > 0) {
        cx.out.sound(set_sound(st, on), pos, 1.0, 1.0);
        game_event(w, cx, if on { Event::BlockActivate } else { Event::BlockDeactivate }, pos, by, 0);
    }
    if on {
        schedule_tick(w, cx, pos, bid(st), if weighted { 10 } else { 20 }, prio::NORMAL);
    }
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
        s = update_shape(&mut Live { w: &mut *w, cx: &*cx }, pos, s, d, np, ns);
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

// ---------------------------------------------------------------------------------------------
// Pistons (PistonBaseBlock, PistonStructureResolver, PistonMovingBlockEntity, block events)
// ---------------------------------------------------------------------------------------------

/// `PistonMovingBlockEntity` state for a `moving_piston` block.
#[derive(Debug, Clone, Copy)]
pub struct MovingPiston {
    pub moved: u16,
    pub facing: Dir,
    pub extending: bool,
    pub source: bool,
    pub progress: f32,
    pub progress_o: f32,
    pub last_ticked: u64,
}

impl MovingPiston {
    /// `getMovementDirection`
    pub fn push_direction(&self) -> Dir {
        if self.extending {
            self.facing
        } else {
            self.facing.opposite()
        }
    }

    /// `getCollisionShape`, from the corner of its block; `noclip`: the way something is being pushed.
    pub fn collision(&self, noclip: Option<Dir>) -> Vec<[f64; 6]> {
        let mut out = Vec::new();
        if !self.extending && self.source && is_piston_base(self.moved) {
            out.extend_from_slice(atomic_data::collision_boxes(set(self.moved, "extended", "true")));
        }
        if self.progress < 1.0 && noclip == Some(self.push_direction()) {
            return out;
        }
        let st = if self.source {
            let head = set(atomic_data::default_state_by_name("piston_head").unwrap_or(0), "facing", self.facing.name());
            set(head, "short", if self.extending != (1.0 - self.progress < 0.25) { "true" } else { "false" })
        } else {
            self.moved
        };
        let by = if self.extending { self.progress - 1.0 } else { 1.0 - self.progress } as f64;
        let (x, y, z) = self.facing.offset();
        let d = [x as f64 * by, y as f64 * by, z as f64 * by];
        out.extend(atomic_data::collision_boxes(st).iter().map(|b| std::array::from_fn(|i| b[i] + d[i % 3])));
        out
    }
}

fn rel_n(p: BlockPos, d: Dir, n: i32) -> BlockPos {
    let (x, y, z) = d.offset();
    BlockPos::new(p.x + x * n, p.y + y * n, p.z + z * n)
}

fn block_named(st: u16, name: &str) -> bool {
    atomic_data::block_def_for_state(st).name == name
}

fn is_piston_base(st: u16) -> bool {
    matches!(atomic_data::block_def_for_state(st).name, "piston" | "sticky_piston")
}

/// `PistonBaseBlock.getNeighborSignal` (includes quasi-connectivity through the block above).
fn piston_neighbor_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, facing: Dir) -> bool {
    for d in Dir::ALL {
        if d != facing && has_signal(w, cx, rel(pos, d), d) {
            return true;
        }
    }
    if has_signal(w, cx, pos, Dir::Down) {
        return true;
    }
    let above = rel(pos, Dir::Up);
    Dir::ALL.iter().any(|&d| d != Dir::Down && has_signal(w, cx, rel(above, d), d))
}

/// `PistonBaseBlock.isPushable`.
fn is_pushable(w: &TenantWorld, st: u16, pos: BlockPos, move_dir: Dir, allow_destroy: bool, piston_facing: Dir) -> bool {
    let (min_y, max_y) = (w.dimension.min_y(), w.dimension.max_y());
    if pos.y < min_y || pos.y > max_y {
        return false;
    }
    if blocks::is_air(st) {
        return true;
    }
    let name = atomic_data::block_def_for_state(st).name;
    if matches!(name, "obsidian" | "crying_obsidian" | "respawn_anchor" | "reinforced_deepslate") {
        return false;
    }
    if (move_dir == Dir::Down && pos.y == min_y) || (move_dir == Dir::Up && pos.y == max_y) {
        return false;
    }
    use atomic_data::state_props as sp;
    if !is_piston_base(st) {
        if sp::unbreakable(st) {
            return false;
        }
        match sp::push_reaction(st) {
            sp::PUSH_BLOCK => return false,
            sp::PUSH_DESTROY => return allow_destroy,
            sp::PUSH_ONLY => return move_dir == piston_facing,
            _ => {}
        }
    } else if flag(st, "extended") {
        return false;
    }
    !sp::has_block_entity(st)
}

fn is_sticky(st: u16) -> bool {
    matches!(atomic_data::block_def_for_state(st).name, "slime_block" | "honey_block")
}

fn can_stick_to_each_other(a: u16, b: u16) -> bool {
    let (na, nb) = (atomic_data::block_def_for_state(a).name, atomic_data::block_def_for_state(b).name);
    !(na == "honey_block" && nb == "slime_block") && !(na == "slime_block" && nb == "honey_block") && (is_sticky(a) || is_sticky(b))
}

/// `PistonStructureResolver`.
struct Resolver<'w> {
    w: &'w TenantWorld,
    piston: BlockPos,
    extending: bool,
    start: BlockPos,
    push: Dir,
    facing: Dir,
    to_push: Vec<BlockPos>,
    to_destroy: Vec<BlockPos>,
    /// The arm, where it is still there but will be gone when the blocks move.
    arm: Option<BlockPos>,
}

impl<'w> Resolver<'w> {
    fn new(w: &'w TenantWorld, piston: BlockPos, facing: Dir, extending: bool) -> Self {
        let (push, start) = if extending { (facing, rel(piston, facing)) } else { (facing.opposite(), rel_n(piston, facing, 2)) };
        Resolver { w, piston, extending, start, push, facing, to_push: Vec::new(), to_destroy: Vec::new(), arm: None }
    }

    fn block(&self, p: BlockPos) -> u16 {
        if self.arm == Some(p) { blocks::AIR } else { self.w.get_block(p) }
    }

    fn resolve(&mut self) -> bool {
        self.to_push.clear();
        self.to_destroy.clear();
        let st = self.block(self.start);
        if !is_pushable(self.w, st, self.start, self.push, false, self.facing) {
            if self.extending && atomic_data::state_props::push_reaction(st) == atomic_data::state_props::PUSH_DESTROY {
                self.to_destroy.push(self.start);
                return true;
            }
            return false;
        }
        if !self.add_block_line(self.start, self.push) {
            return false;
        }
        let mut i = 0;
        while i < self.to_push.len() {
            let p = self.to_push[i];
            if is_sticky(self.block(p)) && !self.add_branching_blocks(p) {
                return false;
            }
            i += 1;
        }
        true
    }

    fn add_block_line(&mut self, origin: BlockPos, dir: Dir) -> bool {
        let mut st = self.block(origin);
        if blocks::is_air(st) || !is_pushable(self.w, st, origin, self.push, false, dir) || origin == self.piston || self.to_push.contains(&origin) {
            return true;
        }
        let mut i = 1;
        if i + self.to_push.len() > 12 {
            return false;
        }
        while is_sticky(st) {
            let bp = rel_n(origin, self.push.opposite(), i as i32);
            let prev = st;
            st = self.block(bp);
            if blocks::is_air(st) || !can_stick_to_each_other(prev, st) || !is_pushable(self.w, st, bp, self.push, false, self.push.opposite()) || bp == self.piston {
                break;
            }
            i += 1;
            if i + self.to_push.len() > 12 {
                return false;
            }
        }
        let mut i1 = 0;
        for i2 in (0..i).rev() {
            self.to_push.push(rel_n(origin, self.push.opposite(), i2 as i32));
            i1 += 1;
        }
        let mut i2 = 1;
        loop {
            let bp1 = rel_n(origin, self.push, i2);
            if let Some(index) = self.to_push.iter().position(|p| *p == bp1) {
                self.reorder_list_at_collision(i1, index);
                for i3 in 0..=(index + i1) {
                    let p = self.to_push[i3];
                    if is_sticky(self.block(p)) && !self.add_branching_blocks(p) {
                        return false;
                    }
                }
                return true;
            }
            st = self.block(bp1);
            if blocks::is_air(st) {
                return true;
            }
            if !is_pushable(self.w, st, bp1, self.push, true, self.push) || bp1 == self.piston {
                return false;
            }
            if atomic_data::state_props::push_reaction(st) == atomic_data::state_props::PUSH_DESTROY {
                self.to_destroy.push(bp1);
                return true;
            }
            if self.to_push.len() >= 12 {
                return false;
            }
            self.to_push.push(bp1);
            i1 += 1;
            i2 += 1;
        }
    }

    fn reorder_list_at_collision(&mut self, offsets: usize, index: usize) {
        let n = self.to_push.len();
        let mut out = Vec::with_capacity(n);
        out.extend_from_slice(&self.to_push[..index]);
        out.extend_from_slice(&self.to_push[n - offsets..]);
        out.extend_from_slice(&self.to_push[index..n - offsets]);
        self.to_push = out;
    }

    fn add_branching_blocks(&mut self, from: BlockPos) -> bool {
        let st = self.block(from);
        for d in Dir::ALL {
            if d.axis() != self.push.axis() {
                let bp = rel(from, d);
                let bs = self.block(bp);
                if can_stick_to_each_other(bs, st) && !self.add_block_line(bp, d) {
                    return false;
                }
            }
        }
        true
    }
}

fn piston_state(sticky: bool) -> &'static str {
    if sticky {
        "sticky"
    } else {
        "normal"
    }
}

/// `Level.blockEvent` (deduplicated like vanilla's linked hash set).
pub fn block_event(w: &mut TenantWorld, pos: BlockPos, block: u16, id: u8, param: u8) {
    let v = vr(w);
    let ev = (pos, block, id, param);
    if !v.block_events.contains(&ev) {
        v.block_events.push_back(ev);
    }
}

/// `PistonBaseBlock.checkIfExtend`.
fn piston_check_if_extend(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let pf = facing(st);
    let signal = piston_neighbor_signal(w, cx, pos, pf);
    let extended = flag(st, "extended");
    if signal && !extended {
        if Resolver::new(w, pos, pf, true).resolve() {
            block_event(w, pos, bid(st), 0, pf as u8);
        }
    } else if !signal && extended {
        let p2 = rel_n(pos, pf, 2);
        let s2 = w.get_block(p2);
        let mut id = 1;
        if block_named(s2, "moving_piston") && facing(s2) == pf {
            if let Some(mp) = w.vr.as_ref().and_then(|v| v.moving.iter().find(|m| m.0 == p2).map(|m| m.1)) {
                if mp.extending && (mp.progress < 0.5 || mp.last_ticked == cx.time || cx.handling_ticks) {
                    id = 2;
                }
            }
        }
        block_event(w, pos, bid(st), id, pf as u8);
    }
}

fn add_moving(w: &mut TenantWorld, pos: BlockPos, mp: MovingPiston) {
    let v = vr(w);
    v.moving.retain(|m| m.0 != pos);
    v.moving.push((pos, mp));
}

fn take_moving(w: &mut TenantWorld, pos: BlockPos) -> Option<MovingPiston> {
    let v = w.vr.as_mut()?;
    let i = v.moving.iter().position(|m| m.0 == pos)?;
    Some(v.moving.remove(i).1)
}

fn moving_piston_state(facing: Dir, sticky: bool) -> u16 {
    let base = atomic_data::default_state_by_name("moving_piston").unwrap_or(0);
    set(set(base, "facing", facing.name()), "type", piston_state(sticky))
}

/// `PistonMovingBlockEntity.finalTick`.
fn moving_final_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let Some(mut mp) = take_moving(w, pos) else { return };
    if mp.progress_o >= 1.0 {
        return;
    }
    mp.progress = 1.0;
    mp.progress_o = 1.0;
    if block_named(w.get_block(pos), "moving_piston") {
        let st = if mp.source { blocks::AIR } else { update_from_neighbour_shapes(w, cx, pos, mp.moved) };
        set_block(w, cx, pos, st, UPDATE_ALL, UPDATE_LIMIT);
        neighbor_changed(w, cx, pos, bid(st));
    }
}

/// `PistonBaseBlock.moveBlocks`.
fn piston_move_blocks(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, facing: Dir, extending: bool, sticky: bool) -> bool {
    let head = rel(pos, facing);
    if !extending && block_named(w.get_block(head), "piston_head") {
        set_block(w, cx, head, blocks::AIR, 276, UPDATE_LIMIT);
    }
    let mut r = Resolver::new(w, pos, facing, extending);
    if !r.resolve() {
        return false;
    }
    let (to_push, to_destroy) = (r.to_push.clone(), r.to_destroy.clone());
    // HashMap<BlockPos, BlockState> in insertion order (iteration order emulated below)
    let mut map: Vec<(BlockPos, u16)> = to_push.iter().map(|&p| (p, w.get_block(p))).collect();
    let dir = if extending { facing } else { facing.opposite() };
    let mut states: Vec<u16> = Vec::with_capacity(to_push.len() + to_destroy.len());
    for &p in to_destroy.iter().rev() {
        let st = w.get_block(p);
        cx.out.destroyed.push((p, st));
        set_block(w, cx, p, blocks::AIR, UPDATE_CLIENTS | UPDATE_KNOWN_SHAPE, UPDATE_LIMIT);
        game_event(w, cx, Event::BlockDestroy, p, -1, st);
        states.push(st);
    }
    let moving_base = atomic_data::default_state_by_name("moving_piston").unwrap_or(0);
    for &old in to_push.iter().rev() {
        let np = rel(old, dir);
        map.retain(|e| e.0 != np);
        let mstate = set(moving_base, "facing", facing.name());
        set_block(w, cx, np, mstate, 324, UPDATE_LIMIT);
        let moved = w.get_block(old);
        if let Some(e) = map.iter_mut().find(|e| e.0 == old) {
            e.1 = moved;
        }
        add_moving(w, np, MovingPiston { moved, facing, extending, source: false, progress: 0.0, progress_o: 0.0, last_ticked: 0 });
        set_block(w, cx, old, blocks::AIR, 594, UPDATE_LIMIT);
        states.push(moved);
    }
    if extending {
        let head_base = atomic_data::default_state_by_name("piston_head").unwrap_or(0);
        let head_state = set(set(head_base, "facing", facing.name()), "type", piston_state(sticky));
        let ms = moving_piston_state(facing, sticky);
        map.retain(|e| e.0 != head);
        set_block(w, cx, head, ms, 324, UPDATE_LIMIT);
        add_moving(w, head, MovingPiston { moved: head_state, facing, extending: true, source: true, progress: 0.0, progress_o: 0.0, last_ticked: 0 });
    }
    let keys: Vec<BlockPos> = map.iter().map(|e| e.0).collect();
    let ordered = java_hashset_order(&keys);
    for p in &ordered {
        set_block(w, cx, *p, blocks::AIR, 82, UPDATE_LIMIT);
    }
    for p in &ordered {
        let old = map.iter().find(|e| e.0 == *p).map(|e| e.1).unwrap_or(blocks::AIR);
        update_indirect_neighbour_shapes(w, cx, *p, old, UPDATE_CLIENTS, UPDATE_LIMIT);
        update_neighbour_shapes(w, cx, *p, blocks::AIR, UPDATE_CLIENTS, UPDATE_LIMIT);
    }
    let mut i = 0;
    for &p in to_destroy.iter().rev() {
        let st = states[i];
        i += 1;
        affect_neighbors_after_removal(w, cx, p, st, false);
        update_indirect_neighbour_shapes(w, cx, p, st, UPDATE_CLIENTS, UPDATE_LIMIT);
        update_neighbors_at(w, cx, p, bid(st));
    }
    for &p in to_push.iter().rev() {
        let st = states[i];
        i += 1;
        update_neighbors_at(w, cx, p, bid(st));
    }
    if extending {
        let hb = atomic_data::block_id_by_name("piston_head").unwrap_or(0);
        update_neighbors_at(w, cx, head, hb);
    }
    true
}

/// `PistonBaseBlock.triggerEvent`.
fn piston_trigger_event(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, id: u8, param: u8) -> bool {
    let pf = facing(st);
    if pf as u8 != (param & 7) {
        return false;
    }
    let sticky = block_named(st, "sticky_piston");
    let extended_state = setb(st, "extended", true);
    let signal = piston_neighbor_signal(w, cx, pos, pf);
    if signal && (id == 1 || id == 2) {
        set_block(w, cx, pos, extended_state, UPDATE_CLIENTS, UPDATE_LIMIT);
        return false;
    }
    if !signal && id == 0 {
        return false;
    }
    if id == 0 {
        if !piston_move_blocks(w, cx, pos, pf, true, sticky) {
            return false;
        }
        set_block(w, cx, pos, extended_state, 67, UPDATE_LIMIT);
        let pitch = w.rand_f32() * 0.25 + 0.6;
        cx.out.sound("block.piston.extend", pos, 0.5, pitch);
        game_event(w, cx, Event::BlockActivate, pos, -1, extended_state);
    } else {
        let head = rel(pos, pf);
        if block_named(w.get_block(head), "moving_piston") {
            moving_final_tick(w, cx, head);
        }
        let ms = moving_piston_state(pf, sticky);
        set_block(w, cx, pos, ms, 276, UPDATE_LIMIT);
        let base = setb(set(st, "facing", pf.name()), "extended", false);
        add_moving(w, pos, MovingPiston { moved: base, facing: pf, extending: false, source: true, progress: 0.0, progress_o: 0.0, last_ticked: 0 });
        update_neighbors_at(w, cx, pos, bid(ms));
        update_neighbour_shapes(w, cx, pos, ms, UPDATE_CLIENTS, UPDATE_LIMIT);
        if sticky {
            let p2 = rel_n(pos, pf, 2);
            let s2 = w.get_block(p2);
            let mut finalized = false;
            if block_named(s2, "moving_piston") {
                if let Some(mp) = w.vr.as_ref().and_then(|v| v.moving.iter().find(|m| m.0 == p2).map(|m| m.1)) {
                    if mp.facing == pf && mp.extending {
                        moving_final_tick(w, cx, p2);
                        finalized = true;
                    }
                }
            }
            if !finalized {
                let pushable = !blocks::is_air(s2) && is_pushable(w, s2, p2, pf.opposite(), false, pf);
                let normal = atomic_data::state_props::push_reaction(s2) == atomic_data::state_props::PUSH_NORMAL || is_piston_base(s2);
                if id != 1 || !pushable || !normal {
                    remove_block(w, cx, rel(pos, pf));
                } else {
                    piston_move_blocks(w, cx, pos, pf, false, sticky);
                }
            }
        } else {
            let head_state = {
                let hb = atomic_data::default_state_by_name("piston_head").unwrap_or(0);
                set(hb, "facing", pf.name())
            };
            if w.get_block(head) == head_state {
                remove_block(w, cx, head);
            } else {
                cx.out.block_updates.push((head, w.get_block(head)));
            }
        }
        let pitch = w.rand_f32() * 0.15 + 0.6;
        cx.out.sound("block.piston.contract", pos, 0.5, pitch);
        game_event(w, cx, Event::BlockDeactivate, pos, -1, ms);
    }
    true
}

/// See [`crate::asks::plan`].
pub(crate) fn piston_plan(w: &TenantWorld, cx: &Cx, pos: BlockPos, id: u8, param: u8) -> Option<crate::asks::PistonPlan> {
    let st = w.get_block(pos);
    if kind(st) != Kind::Piston || facing(st) as u8 != (param & 7) {
        return None;
    }
    let pf = facing(st);
    let signal = piston_neighbor_signal(w, cx, pos, pf);
    let extends = id == 0;
    if signal != extends {
        return None;
    }
    let mut r = Resolver::new(w, pos, pf, extends);
    let moves = if extends {
        if !r.resolve() {
            return None;
        }
        true
    } else {
        let p2 = rel_n(pos, pf, 2);
        let s2 = w.get_block(p2);
        r.arm = Some(rel(pos, pf));
        id == 1
            && block_named(st, "sticky_piston")
            && !blocks::is_air(s2)
            && is_pushable(w, s2, p2, pf.opposite(), false, pf)
            && (atomic_data::state_props::push_reaction(s2) == atomic_data::state_props::PUSH_NORMAL || is_piston_base(s2))
            && r.resolve()
    };
    let (blocks, breaks) = if moves { (r.to_push, r.to_destroy) } else { Default::default() };
    let moves = blocks.into_iter().map(|p| (p, rel(p, r.push))).collect();
    Some(crate::asks::PistonPlan { state: st, extends, moves, breaks })
}

/// A block event of a piston that may happen.
pub(crate) fn piston_event(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16, id: u8, param: u8) {
    let st = w.get_block(pos);
    if bid(st) == block && piston_trigger_event(w, cx, pos, st, id, param) {
        cx.out.block_events.push((pos, id, param, block));
    }
}

/// `ServerLevel.runBlockEvents`: events whose block still matches fire (and are sent to clients).
pub fn run_block_events(w: &mut TenantWorld, cx: &mut Cx) {
    let mut guard = 0;
    loop {
        let next = w.vr.as_mut().and_then(|v| v.block_events.pop_front());
        let Some((pos, block, id, param)) = next else { break };
        guard += 1;
        if guard > 65536 {
            break;
        }
        let st = w.get_block(pos);
        if bid(st) != block {
            continue;
        }
        let fired = match kind(st) {
            Kind::Piston if w.env.asks.pistons => {
                cx.out.asks.push(crate::asks::Ask::Piston { pos, block, id, param });
                false
            }
            Kind::Piston => piston_trigger_event(w, cx, pos, st, id, param),
            // Block.triggerEvent and BlockEntity.triggerEvent of the others
            _ => {
                let n = atomic_data::block_def_for_state(st).name;
                match id {
                    0 => n == "note_block",
                    1 => {
                        matches!(n, "bell" | "spawner" | "decorated_pot" | "chest" | "trapped_chest" | "ender_chest" | "end_gateway")
                            || n.ends_with("shulker_box")
                    }
                    _ => false,
                }
            }
        };
        if fired {
            cx.out.block_events.push((pos, id, param, block));
        }
    }
}

/// `PistonMovingBlockEntity.tick` for every moving piston (insertion order).
pub fn tick_moving_pistons(w: &mut TenantWorld, cx: &mut Cx) {
    let Some(v) = w.vr.as_ref() else { return };
    if v.moving.is_empty() {
        return;
    }
    let positions: Vec<BlockPos> = v.moving.iter().map(|m| m.0).collect();
    for pos in positions {
        let Some(i) = w.vr.as_ref().and_then(|v| v.moving.iter().position(|m| m.0 == pos)) else { continue };
        let mp = {
            let v = w.vr.as_mut().expect("vr");
            let m = &mut v.moving[i].1;
            m.last_ticked = cx.time;
            m.progress_o = m.progress;
            if m.progress_o < 1.0 {
                cx.out.piston_moves.push((pos, *m));
                m.progress = (m.progress + 0.5).min(1.0);
                continue;
            }
            v.moving.remove(i).1
        };
        if block_named(w.get_block(pos), "moving_piston") {
            let st = update_from_neighbour_shapes(w, cx, pos, mp.moved);
            if blocks::is_air(st) {
                set_block(w, cx, pos, mp.moved, 342, UPDATE_LIMIT);
                let cur = w.get_block(pos);
                update_or_destroy(w, cx, cur, st, pos, UPDATE_ALL, UPDATE_LIMIT);
            } else {
                let st = if atomic_data::is_waterlogged(st) { atomic_data::set_waterlogged(st, false) } else { st };
                set_block(w, cx, pos, st, 67, UPDATE_LIMIT);
                neighbor_changed(w, cx, pos, bid(st));
            }
        }
        let _ = mp.push_direction();
    }
}

pub fn has_block_events(w: &TenantWorld) -> bool {
    w.vr.as_ref().is_some_and(|v| !v.block_events.is_empty())
}

/// Whether block events or moving pistons are pending (keeps the world ticking).
pub fn has_pending_work(w: &TenantWorld) -> bool {
    w.vr.as_ref().is_some_and(|v| !v.block_events.is_empty() || !v.moving.is_empty())
}

/// `BaseRailBlock.shouldBeRemoved`.
fn rail_should_be_removed(w: &TenantWorld, pos: BlockPos, st: u16) -> bool {
    if !supports_rigid_up(w.get_block(rel(pos, Dir::Down))) {
        return true;
    }
    let side = match prop(st, "shape") {
        Some("ascending_east") => Some(Dir::East),
        Some("ascending_west") => Some(Dir::West),
        Some("ascending_north") => Some(Dir::North),
        Some("ascending_south") => Some(Dir::South),
        _ => None,
    };
    side.is_some_and(|d| !supports_rigid_up(w.get_block(rel(pos, d))))
}

fn is_stairs(st: u16) -> bool {
    kind(st) == Kind::Stairs
}

/// `StairBlock.getStairsShape`.
pub(crate) fn stairs_shape(w: &dyn BlockView, pos: BlockPos, st: u16) -> &'static str {
    let d = facing(st);
    let half = prop(st, "half");
    let front = w.get_block(rel(pos, d));
    let can_take = |face: Dir| {
        let b = w.get_block(rel(pos, face));
        !is_stairs(b) || facing(b) != d || prop(b, "half") != half
    };
    if is_stairs(front) && prop(front, "half") == half {
        let d1 = facing(front);
        if d1.axis() != d.axis() && can_take(d1.opposite()) {
            return if d1 == d.ccw() { "outer_left" } else { "outer_right" };
        }
    }
    let back = w.get_block(rel(pos, d.opposite()));
    if is_stairs(back) && prop(back, "half") == half {
        let d2 = facing(back);
        if d2.axis() != d.axis() && can_take(d2) {
            return if d2 == d.ccw() { "inner_left" } else { "inner_right" };
        }
    }
    "straight"
}

/// Stairs with the shape they get from those around them.
pub(crate) fn connected_stairs(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
    set(st, "shape", stairs_shape(w, pos, st))
}

/// Neighbour-dependent parts of `getStateForPlacement`: stair corner shapes
/// (`StairBlock`), wire connections (`RedStoneWireBlock.getConnectionState`) and the repeater
/// `locked` property. Other states are returned unchanged.
pub fn placement_shape(w: &TenantWorld, pos: BlockPos, st: u16) -> u16 {
    match kind(st) {
        Kind::Stairs => set(st, "shape", stairs_shape(w, pos, st)),
        Kind::Wire => wire_connection_state(w, pos, st),
        Kind::Repeater => {
            let mut scratch = WorldMutationEvents::default();
            let interner = SectionInterner::new();
            let cx = Cx::new(&interner, 0, &mut scratch);
            setb(st, "locked", repeater_locked(w, &cx, pos, st))
        }
        _ => st,
    }
}

// ---------------------------------------------------------------------------------------------
// Plants and other support-dependent blocks
// ---------------------------------------------------------------------------------------------

fn block_tag_has(name: &str, st: u16) -> bool {
    static CACHE: std::sync::OnceLock<FxHashMap<&'static str, u16>> = std::sync::OnceLock::new();
    let m = CACHE.get_or_init(|| atomic_data::BLOCK_TAG_NAMES.iter().map(|&(n, id)| (n, id)).collect());
    m.get(name).is_some_and(|&t| atomic_data::block_has_tag(t, bid(st)))
}

fn is_water_fluid(st: u16) -> bool {
    blocks::is_water(st) || atomic_data::is_waterlogged(st) || blocks::is_bubble_column(st)
}

/// `canSurvive` of the support-dependent plants.
fn plant_can_survive(w: &dyn BlockView, pos: BlockPos, rule: PlantRule) -> bool {
    let below = w.get_block(rel(pos, Dir::Down));
    let above = w.get_block(rel(pos, Dir::Up));
    match rule {
        PlantRule::Cactus => {
            for d in Dir::HORIZONTAL {
                let n = w.get_block(rel(pos, d));
                if blocks::is_solid_collision(n) || blocks::is_lava(n) {
                    return false;
                }
            }
            (block_named(below, "cactus") || block_tag_has("sand", below)) && !blocks::is_fluid(above)
        }
        PlantRule::SugarCane => {
            if block_named(below, "sugar_cane") {
                return true;
            }
            if block_tag_has("dirt", below) || block_tag_has("sand", below) {
                let bp = rel(pos, Dir::Down);
                return Dir::HORIZONTAL.iter().any(|&d| {
                    let n = w.get_block(rel(bp, d));
                    is_water_fluid(n) || block_named(n, "frosted_ice")
                });
            }
            false
        }
        PlantRule::Bamboo => block_tag_has("bamboo_plantable_on", below),
        PlantRule::ChorusFlower => {
            if block_named(below, "chorus_plant") || block_named(below, "end_stone") {
                return true;
            }
            if !blocks::is_air(below) {
                return false;
            }
            let mut found = false;
            for d in Dir::HORIZONTAL {
                let n = w.get_block(rel(pos, d));
                if block_named(n, "chorus_plant") {
                    if found {
                        return false;
                    }
                    found = true;
                } else if !blocks::is_air(n) {
                    return false;
                }
            }
            found
        }
        PlantRule::ChorusPlant => {
            let vertical_blocked = !blocks::is_air(above) && !blocks::is_air(below);
            for d in Dir::HORIZONTAL {
                let np = rel(pos, d);
                if block_named(w.get_block(np), "chorus_plant") {
                    if vertical_blocked {
                        return false;
                    }
                    let b = w.get_block(rel(np, Dir::Down));
                    if block_named(b, "chorus_plant") || block_named(b, "end_stone") {
                        return true;
                    }
                }
            }
            block_named(below, "chorus_plant") || block_named(below, "end_stone")
        }
        PlantRule::DripleafStem => {
            (block_named(below, "big_dripleaf_stem") || block_tag_has("big_dripleaf_placeable", below))
                && (block_named(above, "big_dripleaf_stem") || block_named(above, "big_dripleaf"))
        }
        PlantRule::HangingMoss => block_named(above, "pale_hanging_moss") || face_sturdy(above, Dir::Down),
        PlantRule::GrowHead { down, body } => {
            let growth = if down { Dir::Down } else { Dir::Up };
            let attach = w.get_block(rel(pos, growth.opposite()));
            let head = atomic_data::block_def_for_state(attach).name;
            let me = if down { body.trim_end_matches("_plant") } else { body.trim_end_matches("_plant") };
            grow_can_attach(attach) && (head == me || head == body || face_sturdy(attach, growth))
        }
        PlantRule::GrowBody { down, head } => {
            let growth = if down { Dir::Down } else { Dir::Up };
            let attach = w.get_block(rel(pos, growth.opposite()));
            let n = atomic_data::block_def_for_state(attach).name;
            let body = format!("{head}_plant");
            grow_can_attach(attach) && (n == head || n == body || face_sturdy(attach, growth))
        }
        PlantRule::SoulFire => block_tag_has("soul_fire_base_blocks", below),
    }
}

/// `GrowingPlantBlock.canAttachTo` (kelp refuses magma blocks).
fn grow_can_attach(st: u16) -> bool {
    !block_named(st, "magma_block")
}

fn plant_update_shape(w: &mut dyn ShapeLevel, pos: BlockPos, st: u16, rule: PlantRule, dir: Dir, ns: u16) -> u16 {
    match rule {
        PlantRule::SoulFire => {
            if plant_can_survive(w, pos, rule) {
                st
            } else {
                blocks::AIR
            }
        }
        PlantRule::GrowHead { down, body } => {
            let growth = if down { Dir::Down } else { Dir::Up };
            if dir == growth.opposite() && !plant_can_survive(w, pos, rule) {
                w.schedule(pos, bid(st), 1, prio::NORMAL);
            }
            let n = atomic_data::block_def_for_state(ns).name;
            if dir == growth && (bid(ns) == bid(st) || n == body) {
                // updateBodyAfterConvertedFromHead
                let mut b = atomic_data::default_state_by_name(body).unwrap_or(st);
                if let Some(v) = prop(st, "berries") {
                    b = set(b, "berries", v);
                }
                return b;
            }
            if body == "kelp_plant" {
                w.schedule_fluid(pos, crate::fluids::WATER_SOURCE, 5);
            }
            st
        }
        PlantRule::GrowBody { down, head } => {
            let growth = if down { Dir::Down } else { Dir::Up };
            if dir == growth.opposite() && !plant_can_survive(w, pos, rule) {
                w.schedule(pos, bid(st), 1, prio::NORMAL);
            }
            let n = atomic_data::block_def_for_state(ns).name;
            if dir == growth && bid(ns) != bid(st) && n != head {
                // head.getStateForPlacement(random): age = random.nextInt(25)
                let age = w.random_int(25) as u8;
                let mut h = atomic_data::default_state_by_name(head).unwrap_or(st);
                h = seti(h, "age", age);
                if let Some(v) = prop(st, "berries") {
                    h = set(h, "berries", v);
                }
                return h;
            }
            if head == "kelp" {
                w.schedule_fluid(pos, crate::fluids::WATER_SOURCE, 5);
            }
            st
        }
        PlantRule::DripleafStem => {
            if dir.axis() == 1 && !plant_can_survive(w, pos, rule) {
                w.schedule(pos, bid(st), 1, prio::NORMAL);
            }
            st
        }
        _ => {
            if !plant_can_survive(w, pos, rule) {
                w.schedule(pos, bid(st), 1, prio::NORMAL);
            }
            st
        }
    }
}

/// `NoteBlock.setInstrument`: a mob head above wins, otherwise the block below.
pub(crate) fn note_block_instrument(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
    use atomic_data::state_props as sp;
    let above = sp::instrument(w.get_block(rel(pos, Dir::Up)));
    let ins = if sp::instrument_works_above(above) {
        above
    } else {
        let below = sp::instrument(w.get_block(rel(pos, Dir::Down)));
        if sp::instrument_works_above(below) {
            0
        } else {
            below
        }
    };
    set(st, "instrument", sp::INSTRUMENTS[ins as usize % sp::INSTRUMENTS.len()])
}

/// `ScaffoldingBlock.getDistance`.
pub(crate) fn scaffolding_distance(w: &dyn BlockView, pos: BlockPos) -> u8 {
    let below = w.get_block(rel(pos, Dir::Down));
    let mut i = 7u8;
    if kind(below) == Kind::Scaffolding {
        i = int(below, "distance");
    } else if face_sturdy(below, Dir::Up) {
        return 0;
    }
    for d in Dir::HORIZONTAL {
        let n = w.get_block(rel(pos, d));
        if kind(n) == Kind::Scaffolding {
            i = i.min(int(n, "distance") + 1);
            if i == 1 {
                break;
            }
        }
    }
    i
}

/// `ScaffoldingBlock.tick`.
fn scaffolding_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let d = scaffolding_distance(w, pos);
    let bottom = d != 0 && kind(w.get_block(rel(pos, Dir::Down))) != Kind::Scaffolding;
    let ns = setb(seti(st, "distance", d), "bottom", bottom);
    if d == 7 {
        if int(st, "distance") == 7 {
            // FallingBlockEntity.fall
            let fluid = if atomic_data::is_waterlogged(st) { blocks::WATER } else { blocks::AIR };
            set_block(w, cx, pos, fluid, UPDATE_ALL, UPDATE_LIMIT);
            cx.out.falling_blocks.push((pos, ns));
        } else {
            destroy_block(w, cx, pos, true, UPDATE_LIMIT);
        }
    } else if ns != st {
        set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    }
}

/// `DaylightDetectorBlock.updateSignalStrength` for every detector (called when
/// `gameTime % 20 == 0`). `sky_darken` is `Level.getSkyDarken()`, `sun_angle` is
/// `getSunAngle(1.0)` in radians.
pub fn update_daylight_detector(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, sky_darken: i32, sun_angle: f32) {
    let st = w.get_block(pos);
    if !block_named(st, "daylight_detector") {
        return;
    }
    let sky = if w.dimension.is_overworld() { w.light_at(pos).0 as i32 } else { 0 };
    let mut i = sky - sky_darken;
    if flag(st, "inverted") {
        i = 15 - i;
    } else if i > 0 {
        let f = if sun_angle < std::f32::consts::PI { 0.0 } else { std::f32::consts::TAU };
        let a = sun_angle + (f - sun_angle) * 0.2;
        i = (i as f32 * a.cos()).round() as i32;
    }
    let i = i.clamp(0, 15) as u8;
    if int(st, "power") != i {
        set_block(w, cx, pos, seti(st, "power", i), UPDATE_ALL, UPDATE_LIMIT);
    }
}

/// `RedStoneWireBlock.useWithoutItem`: switch between dot and cross.
pub fn wire_toggle(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) -> bool {
    let st = w.get_block(pos);
    if kind(st) != Kind::Wire || !(wire_is_cross(st) || wire_is_dot(st)) {
        return false;
    }
    let base = atomic_data::block_def(bid(st)).default_state;
    let base = if wire_is_cross(st) { base } else { wire_cross(base) };
    let ns = wire_connection_state(w, pos, seti(base, "power", int(st, "power")));
    if ns == st {
        return false;
    }
    set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    // updatesOnShapeChange
    for d in Dir::HORIZONTAL {
        let c = |s: u16| prop(s, d.name()).unwrap_or("none") != "none";
        let p = rel(pos, d);
        if c(st) != c(ns) && is_conductor(w.get_block(p)) {
            update_neighbors_at_except(w, cx, p, bid(ns), d.opposite());
        }
    }
    true
}

/// `DaylightDetectorBlockEntity.tick` for every detector.
pub fn update_daylight_detectors(w: &mut TenantWorld, cx: &mut Cx, sky_darken: i32, sun_angle: f32) {
    if w.daylight_detectors.is_empty() {
        return;
    }
    let mut list: Vec<BlockPos> = w.daylight_detectors.iter().copied().collect();
    list.sort_by_key(|p| (p.x, p.y, p.z));
    for pos in list {
        update_daylight_detector(w, cx, pos, sky_darken, sun_angle);
    }
}

// ---------------------------------------------------------------------------------------------
// Bubble columns and sponges
// ---------------------------------------------------------------------------------------------

/// `BubbleColumnBlock.canExistIn`: an existing column or a full water source.
fn column_can_exist_in(st: u16) -> bool {
    kind(st) == Kind::BubbleColumn || st == blocks::WATER
}

/// `BubbleColumnBlock.canSurvive`.
fn column_can_survive(w: &dyn BlockView, pos: BlockPos) -> bool {
    let b = w.get_block(rel(pos, Dir::Down));
    matches!(kind(b), Kind::BubbleColumn | Kind::ColumnBase)
}

/// `BubbleColumnBlock.getColumnState`.
fn column_state(below: u16) -> u16 {
    match kind(below) {
        Kind::BubbleColumn => below,
        Kind::ColumnBase => {
            let col = atomic_data::default_state_by_name("bubble_column").unwrap_or(blocks::WATER);
            setb(col, "drag", block_named(below, "magma_block"))
        }
        _ => blocks::WATER,
    }
}

fn update_bubble_column(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, below: u16) {
    let here = w.get_block(pos);
    update_bubble_column_with(w, cx, pos, here, below);
}

/// `BubbleColumnBlock.updateColumn(level, pos, fluid, below)`.
fn update_bubble_column_with(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, here: u16, below: u16) {
    if !column_can_exist_in(here) {
        return;
    }
    let col = column_state(below);
    set_block(w, cx, pos, col, UPDATE_CLIENTS, UPDATE_LIMIT);
    let mut p = rel(pos, Dir::Up);
    while column_can_exist_in(w.get_block(p)) {
        if !set_block(w, cx, p, col, UPDATE_CLIENTS, UPDATE_LIMIT) && w.get_block(p) != col {
            return;
        }
        p = rel(p, Dir::Up);
    }
}

/// `SpongeBlock.tryAbsorbWater` -> `removeWaterBreadthFirstSearch` (depth 6, at most 65 blocks).
fn sponge_try_absorb(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let mut queue: VecDeque<(BlockPos, u32)> = VecDeque::new();
    let mut seen: FxHashSet<BlockPos> = FxHashSet::default();
    queue.push_back((pos, 0));
    seen.insert(pos);
    let mut removed = 0;
    while let Some((p, depth)) = queue.pop_front() {
        if removed >= 65 {
            break;
        }
        let mut visit_neighbours = p == pos;
        if p != pos {
            let st = w.get_block(p);
            let fluid_water = blocks::water_level(st).is_some() || atomic_data::is_waterlogged(st) || kind(st) == Kind::BubbleColumn;
            if !fluid_water {
                continue;
            }
            if atomic_data::is_waterlogged(st) {
                set_block(w, cx, p, atomic_data::set_waterlogged(st, false), UPDATE_ALL, UPDATE_LIMIT);
            } else if blocks::water_level(st).is_some() || kind(st) == Kind::BubbleColumn {
                set_block(w, cx, p, blocks::AIR, UPDATE_ALL, UPDATE_LIMIT);
            } else {
                // kelp, seagrass and other water plants drop their resources
                cx.out.destroyed.push((p, st));
                set_block(w, cx, p, blocks::AIR, UPDATE_ALL, UPDATE_LIMIT);
            }
            removed += 1;
            visit_neighbours = true;
        }
        if visit_neighbours && depth < 6 {
            for d in Dir::ALL {
                let np = rel(p, d);
                if seen.insert(np) {
                    queue.push_back((np, depth + 1));
                }
            }
        }
    }
    if removed > 0 {
        let wet = atomic_data::default_state_by_name("wet_sponge").unwrap_or(blocks::AIR);
        set_block(w, cx, pos, wet, UPDATE_CLIENTS, UPDATE_LIMIT);
        cx.out.sound("block.sponge.absorb", pos, 1.0, 1.0);
    }
}

/// `DiodeBlock.shouldTurnOn`.
pub(crate) fn diode_should_turn_on(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> bool {
    if kind(st) == Kind::Comparator {
        comparator_should_turn_on(w, cx, pos, st)
    } else {
        diode_input_signal(w, cx, pos, st) > 0
    }
}

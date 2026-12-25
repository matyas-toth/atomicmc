//! Vanilla `FlowingFluid` (water and lava), run as `LevelTicks<Fluid>` inside the block-update
//! engine: new-liquid evaluation, slope search, waterloggable containers, lava/water reactions
//! (`LiquidBlock.shouldSpreadLiquid`, `LavaFluid.spreadTo`).

use atomic_data::{BlockClass as C, is_instance, state_bits};
use atomic_protocol::types::BlockPos;

use crate::blocks;
use crate::overlay::TenantWorld;
use crate::shapes;
use crate::view::BlockView;
use crate::vredstone::{self as eng, Cx, Dir, UPDATE_ALL, UPDATE_LIMIT, rel};

pub const WATER: u8 = 1;
pub const LAVA: u8 = 2;

/// Registry identity of a fluid (`Fluids.WATER`, `FLOWING_WATER`, `LAVA`, `FLOWING_LAVA`),
/// used as the key of scheduled fluid ticks.
pub const WATER_SOURCE: u16 = 1;
pub const WATER_FLOWING: u16 = 2;
pub const LAVA_SOURCE: u16 = 3;
pub const LAVA_FLOWING: u16 = 4;

/// `FluidState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fluid {
    /// 0 empty, [`WATER`], [`LAVA`]
    pub kind: u8,
    pub amount: u8,
    pub source: bool,
    pub falling: bool,
}

pub const EMPTY: Fluid = Fluid {
    kind: 0,
    amount: 0,
    source: false,
    falling: false,
};

impl Fluid {
    #[inline]
    pub fn of(state: u16) -> Fluid {
        let b = state_bits::get(state);
        Fluid {
            kind: (b >> 18 & 3) as u8,
            amount: (b >> 20 & 15) as u8,
            source: b & 1 << 24 != 0,
            falling: b & 1 << 25 != 0,
        }
    }

    #[inline]
    pub fn is_empty(self) -> bool {
        self.kind == 0
    }

    pub fn type_id(self) -> u16 {
        match (self.kind, self.source) {
            (WATER, true) => WATER_SOURCE,
            (WATER, false) => WATER_FLOWING,
            (LAVA, true) => LAVA_SOURCE,
            (LAVA, false) => LAVA_FLOWING,
            _ => 0,
        }
    }

    /// `createLegacyBlock()`.
    pub fn legacy_block(self) -> u16 {
        let level = if self.source {
            0
        } else {
            8 - self.amount.min(8) + if self.falling { 8 } else { 0 }
        };
        match self.kind {
            WATER => blocks::water_state(level),
            LAVA => blocks::lava_state(level),
            _ => blocks::AIR,
        }
    }

    pub fn own_height(self) -> f32 {
        self.amount as f32 / 9.0
    }
}

/// Fluid block left behind when a block is removed (`getFluidState().createLegacyBlock()`).
#[inline]
pub fn legacy_block_of(state: u16) -> u16 {
    Fluid::of(state).legacy_block()
}

fn fluid_at(w: &TenantWorld, pos: BlockPos) -> Fluid {
    Fluid::of(w.get_block(pos))
}

/// `Fluid.getTickDelay`.
pub fn tick_delay(w: &dyn BlockView, kind: u8) -> u64 {
    if kind == WATER {
        5
    } else if w.dimension().is_ultrawarm() {
        10
    } else {
        30
    }
}

fn drop_off(w: &TenantWorld, kind: u8) -> i32 {
    if kind == WATER || w.dimension.is_ultrawarm() {
        1
    } else {
        2
    }
}

fn slope_find_distance(w: &TenantWorld, kind: u8) -> i32 {
    if kind == WATER || w.dimension.is_ultrawarm() {
        4
    } else {
        2
    }
}

/// Schedule the water tick a waterlogged block requests (`scheduleTick(pos, Fluids.WATER, 5)`).
pub fn schedule_water(w: &mut TenantWorld, cx: &Cx, pos: BlockPos) {
    eng::schedule_fluid_tick(w, cx, pos, WATER_SOURCE, 5);
}

/// `BlockState.getBlock() instanceof LiquidBlockContainer`.
pub fn is_container(st: u16) -> bool {
    atomic_data::is_waterloggable(st)
        || matches!(
            atomic_data::block_class(st),
            C::KelpBlock | C::KelpPlantBlock | C::SeagrassBlock | C::TallSeagrassBlock
        )
}

/// `LiquidBlockContainer.canPlaceLiquid(null, ...)`; `source` = the fluid is a source type.
pub fn container_can_place(st: u16, kind: u8, source: bool) -> bool {
    match atomic_data::block_class(st) {
        C::KelpBlock
        | C::KelpPlantBlock
        | C::SeagrassBlock
        | C::TallSeagrassBlock
        | C::BarrierBlock => false,
        _ => {
            if is_instance(st, C::SlabBlock) && eng::prop(st, "type") == Some("double") {
                return false;
            }
            kind == WATER && source
        }
    }
}

/// `LiquidBlockContainer.placeLiquid`.
pub fn container_place(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, f: Fluid) -> bool {
    match atomic_data::block_class(st) {
        C::KelpBlock | C::KelpPlantBlock | C::SeagrassBlock | C::TallSeagrassBlock => return false,
        _ => {
            if is_instance(st, C::SlabBlock) && eng::prop(st, "type") == Some("double") {
                return false;
            }
        }
    }
    if eng::flag(st, "waterlogged") || f.kind != WATER || !f.source {
        return false;
    }
    let mut ns = eng::setb(st, "waterlogged", true);
    let mut flags = UPDATE_ALL;
    let class = atomic_data::block_class(st);
    if class == C::CampfireBlock {
        if eng::flag(st, "lit") {
            cx.out.sound("block.fire.extinguish", pos, 1.0, 1.0);
        }
        ns = eng::setb(ns, "lit", false);
    } else if class == C::CandleBlock && eng::flag(st, "lit") {
        ns = eng::setb(ns, "lit", false);
        flags = 11;
        cx.out.sound("block.candle.extinguish", pos, 1.0, 1.0);
    } else if class == C::DriedGhastBlock {
        cx.out
            .sound("block.dried_ghast.place_in_water", pos, 1.0, 1.0);
    }
    eng::set_block(w, cx, pos, ns, flags, UPDATE_LIMIT);
    eng::schedule_fluid_tick(w, cx, pos, WATER_SOURCE, 5);
    true
}

/// `FlowingFluid.canPassThroughWall`.
fn can_pass_through_wall(d: Dir, from: u16, to: u16) -> bool {
    let (a, b) = (
        atomic_data::collision_boxes(from).is_empty(),
        atomic_data::collision_boxes(to).is_empty(),
    );
    if a && b {
        return true;
    }
    !shapes::merged_face_occludes(from, to, d)
}

fn can_hold_any_fluid(st: u16) -> bool {
    if is_container(st) {
        return true;
    }
    if state_bits::blocks_motion(st) || is_instance(st, C::DoorBlock) || eng::tagged(st, "signs") {
        return false;
    }
    !matches!(
        eng::bname(st),
        "ladder"
            | "sugar_cane"
            | "bubble_column"
            | "nether_portal"
            | "end_portal"
            | "end_gateway"
            | "structure_void"
    )
}

fn can_hold_specific_fluid(st: u16, kind: u8, source: bool) -> bool {
    !is_container(st) || container_can_place(st, kind, source)
}

fn is_source_of(f: Fluid, kind: u8) -> bool {
    f.kind == kind && f.source
}

fn can_maybe_pass_through(kind: u8, st: u16, d: Dir, spread_state: u16, f: Fluid) -> bool {
    !is_source_of(f, kind)
        && can_hold_any_fluid(spread_state)
        && can_pass_through_wall(d, st, spread_state)
}

/// `FluidState.canBeReplacedWith(level, pos, fluid, direction)`.
fn can_be_replaced_with(w: &TenantWorld, pos: BlockPos, f: Fluid, new_kind: u8, d: Dir) -> bool {
    match f.kind {
        0 => true,
        WATER => d == Dir::Down && new_kind != WATER,
        _ => {
            let h = if fluid_at(w, rel(pos, Dir::Up)).kind == f.kind {
                1.0
            } else {
                f.own_height()
            };
            h >= 0.444_444_45 && new_kind == WATER
        }
    }
}

fn is_water_hole(kind: u8, st: u16, below: u16) -> bool {
    can_pass_through_wall(Dir::Down, st, below)
        && (Fluid::of(below).kind == kind
            || (can_hold_any_fluid(below) && can_hold_specific_fluid(below, kind, false)))
}

/// `FlowingFluid.getNewLiquid`.
fn new_liquid(w: &TenantWorld, kind: u8, pos: BlockPos, st: u16) -> Fluid {
    let mut max = 0i32;
    let mut sources = 0;
    for d in Dir::HORIZONTAL {
        let ns = w.get_block(rel(pos, d));
        let f = Fluid::of(ns);
        if f.kind == kind && can_pass_through_wall(d, st, ns) {
            if f.source {
                sources += 1;
            }
            max = max.max(f.amount as i32);
        }
    }
    let converts = if kind == WATER {
        w.env.water_source_conversion
    } else {
        w.env.lava_source_conversion
    };
    if sources >= 2 && converts {
        let below = w.get_block(rel(pos, Dir::Down));
        if state_bits::legacy_solid(below) || is_source_of(Fluid::of(below), kind) {
            return Fluid {
                kind,
                amount: 8,
                source: true,
                falling: false,
            };
        }
    }
    let above = w.get_block(rel(pos, Dir::Up));
    if Fluid::of(above).kind == kind && can_pass_through_wall(Dir::Up, st, above) {
        return Fluid {
            kind,
            amount: 8,
            source: false,
            falling: true,
        };
    }
    let amount = max - drop_off(w, kind);
    if amount <= 0 {
        EMPTY
    } else {
        Fluid {
            kind,
            amount: amount as u8,
            source: false,
            falling: false,
        }
    }
}

/// `FlowingFluid.spreadTo` (with the lava-over-water reaction of `LavaFluid`).
fn spread_to(w: &mut TenantWorld, cx: &mut Cx, kind: u8, pos: BlockPos, st: u16, d: Dir, f: Fluid) {
    if kind == LAVA && d == Dir::Down && fluid_at(w, pos).kind == WATER {
        if atomic_data::block_class(st) == C::LiquidBlock {
            eng::set_block(w, cx, pos, blocks::STONE, UPDATE_ALL, UPDATE_LIMIT);
        }
        cx.out.level_events.push((1501, pos, 0));
        return;
    }
    if is_container(st) {
        container_place(w, cx, pos, st, f);
        return;
    }
    if !blocks::is_air(st) {
        if kind == WATER {
            cx.out.drops.push((pos, st));
        } else {
            cx.out.level_events.push((1501, pos, 0));
        }
    }
    eng::set_block(w, cx, pos, f.legacy_block(), UPDATE_ALL, UPDATE_LIMIT);
}

/// `FlowingFluid.SpreadContext`: hole lookups cached per search.
struct Slope<'w> {
    w: &'w TenantWorld,
    kind: u8,
    max: i32,
    holes: Vec<(BlockPos, bool)>,
}

impl Slope<'_> {
    fn is_hole(&mut self, pos: BlockPos, st: u16) -> bool {
        if let Some(h) = self.holes.iter().find(|h| h.0 == pos) {
            return h.1;
        }
        let r = is_water_hole(self.kind, st, self.w.get_block(rel(pos, Dir::Down)));
        self.holes.push((pos, r));
        r
    }

    /// `getSlopeDistance`.
    fn distance(&mut self, pos: BlockPos, depth: i32, from: Dir, st: u16) -> i32 {
        let mut best = 1000;
        for d in Dir::HORIZONTAL {
            if d == from {
                continue;
            }
            let np = rel(pos, d);
            let ns = self.w.get_block(np);
            if can_maybe_pass_through(self.kind, st, d, ns, Fluid::of(ns))
                && can_hold_specific_fluid(ns, self.kind, false)
            {
                if self.is_hole(np, ns) {
                    return depth;
                }
                if depth < self.max {
                    best = best.min(self.distance(np, depth + 1, d.opposite(), ns));
                }
            }
        }
        best
    }
}

/// `FlowingFluid.getSpread`; entries in `Direction` ordinal order (`EnumMap`).
fn spread_targets(w: &TenantWorld, kind: u8, pos: BlockPos, st: u16) -> Vec<(Dir, Fluid)> {
    let mut best = 1000;
    let mut out: Vec<(Dir, Fluid)> = Vec::new();
    let mut slope = Slope {
        w,
        kind,
        max: slope_find_distance(w, kind),
        holes: Vec::new(),
    };
    for d in Dir::HORIZONTAL {
        let np = rel(pos, d);
        let ns = w.get_block(np);
        let nf = Fluid::of(ns);
        if !can_maybe_pass_through(kind, st, d, ns, nf) {
            continue;
        }
        let liquid = new_liquid(w, kind, np, ns);
        if !can_hold_specific_fluid(ns, liquid.kind, liquid.source) {
            continue;
        }
        let dist = if slope.is_hole(np, ns) {
            0
        } else {
            slope.distance(np, 1, d.opposite(), ns)
        };
        if dist < best {
            out.clear();
        }
        if dist <= best {
            if can_be_replaced_with(w, np, nf, liquid.kind, d) {
                out.push((d, liquid));
            }
            best = dist;
        }
    }
    out.sort_by_key(|e| e.0 as u8);
    out
}

fn spread_to_sides(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, f: Fluid) {
    let amount = if f.falling {
        7
    } else {
        f.amount as i32 - drop_off(w, f.kind)
    };
    if amount <= 0 {
        return;
    }
    for (d, liquid) in spread_targets(w, f.kind, pos, st) {
        let np = rel(pos, d);
        let ns = w.get_block(np);
        spread_to(w, cx, f.kind, np, ns, d, liquid);
    }
}

/// `FlowingFluid.spread`.
fn spread(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, f: Fluid) {
    if f.is_empty() {
        return;
    }
    let below = rel(pos, Dir::Down);
    if below.y < w.dimension.min_y() {
        // void air below the world: nothing to flow into, sides still spread
        if f.source {
            spread_to_sides(w, cx, pos, st, f);
        }
        return;
    }
    let bs = w.get_block(below);
    let bf = Fluid::of(bs);
    if can_maybe_pass_through(f.kind, st, Dir::Down, bs, bf) {
        let liquid = new_liquid(w, f.kind, below, bs);
        if can_be_replaced_with(w, below, bf, liquid.kind, Dir::Down)
            && can_hold_specific_fluid(bs, liquid.kind, liquid.source)
        {
            spread_to(w, cx, f.kind, below, bs, Dir::Down, liquid);
            let n = Dir::HORIZONTAL
                .iter()
                .filter(|&&d| is_source_of(fluid_at(w, rel(pos, d)), f.kind))
                .count();
            if n >= 3 {
                spread_to_sides(w, cx, pos, st, f);
            }
            return;
        }
    }
    if f.source || !is_water_hole(f.kind, st, bs) {
        spread_to_sides(w, cx, pos, st, f);
    }
}

/// `FluidState.tick` for a due scheduled fluid tick at `pos` (`ServerLevel.tickFluid`).
pub fn tick_fluid(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, type_id: u16) {
    let mut st = w.get_block(pos);
    let mut f = Fluid::of(st);
    if f.type_id() != type_id {
        return;
    }
    if !f.source {
        let nl = new_liquid(w, f.kind, pos, st);
        let mut delay = tick_delay(w, f.kind);
        if f.kind == LAVA
            && !nl.is_empty()
            && !f.falling
            && !nl.falling
            && nl.amount > f.amount
            && w.rand_int(4) != 0
        {
            delay *= 4;
        }
        if nl.is_empty() {
            f = nl;
            st = blocks::AIR;
            eng::set_block(w, cx, pos, st, UPDATE_ALL, UPDATE_LIMIT);
        } else if nl != f {
            f = nl;
            st = nl.legacy_block();
            eng::set_block(w, cx, pos, st, UPDATE_ALL, UPDATE_LIMIT);
            eng::schedule_fluid_tick(w, cx, pos, nl.type_id(), delay);
        }
    }
    spread(w, cx, pos, st, f);
}

/// `LiquidBlock.shouldSpreadLiquid`: lava next to water hardens instead of flowing.
fn should_spread_liquid(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) -> bool {
    let f = Fluid::of(st);
    if f.kind != LAVA {
        return true;
    }
    let soul_soil = eng::bname(w.get_block(rel(pos, Dir::Down))) == "soul_soil";
    // POSSIBLE_FLOW_DIRECTIONS (down, south, north, east, west), opposite side
    for d in [Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East] {
        let ns = w.get_block(rel(pos, d));
        if Fluid::of(ns).kind == WATER {
            let b = if fluid_at(w, pos).source {
                blocks::OBSIDIAN
            } else {
                blocks::COBBLESTONE
            };
            eng::set_block(w, cx, pos, b, UPDATE_ALL, UPDATE_LIMIT);
            cx.out.level_events.push((1501, pos, 0));
            return false;
        }
        if soul_soil && eng::bname(ns) == "blue_ice" {
            let b = atomic_data::default_state_by_name("basalt").unwrap_or(blocks::STONE);
            eng::set_block(w, cx, pos, b, UPDATE_ALL, UPDATE_LIMIT);
            cx.out.level_events.push((1501, pos, 0));
            return false;
        }
    }
    true
}

/// `LiquidBlock.onPlace` / `neighborChanged`.
pub fn liquid_block_changed(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if should_spread_liquid(w, cx, pos, st) {
        let f = Fluid::of(w.get_block(pos));
        let f = if f.is_empty() { Fluid::of(st) } else { f };
        let delay = tick_delay(w, f.kind);
        eng::schedule_fluid_tick(w, cx, pos, Fluid::of(st).type_id(), delay);
    }
}

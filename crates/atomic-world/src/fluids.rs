//! Vanilla Minecraft 1.21.8 Fluid Simulation (Water & Lava):
//! - Water: 5-tick schedule, drop-off 1 (range 7), infinite 2-source creation, falling level=8, drainage.
//! - Lava: 30-tick schedule in Overworld (drop-off 2, range 3) / 10-tick in Nether (drop-off 1, range 7).
//! - Fluid Mixing:
//!   - Lava source touching water -> Obsidian (2400) + fizz
//!   - Flowing lava touching water -> Cobblestone (14) + fizz
//!   - Water flowing down onto lava -> Stone (1) or Obsidian (2400) + fizz

use crate::blocks;
use crate::overlay::{ScheduledTickKind, TenantWorld};
use crate::section::SectionInterner;
use atomic_protocol::types::BlockPos;

pub const HORIZONTAL_DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluidKind {
    Water,
    Lava,
}

impl FluidKind {
    pub fn of_block(state: u16) -> Option<(Self, u8)> {
        if let Some(lvl) = blocks::water_level(state) {
            Some((Self::Water, lvl))
        } else if atomic_data::is_waterlogged(state) || blocks::is_bubble_column(state) {
            Some((Self::Water, 0))
        } else if let Some(lvl) = blocks::lava_level(state) {
            Some((Self::Lava, lvl))
        } else {
            None
        }
    }

    #[inline]
    pub fn state_for_level(self, level: u8) -> u16 {
        match self {
            Self::Water => blocks::water_state(level),
            Self::Lava => blocks::lava_state(level),
        }
    }

    #[inline]
    pub fn tick_delay(self, ultrawarm: bool) -> u64 {
        match self {
            Self::Water => 5,
            Self::Lava => if ultrawarm { 10 } else { 30 },
        }
    }

    #[inline]
    pub fn dropoff(self, ultrawarm: bool) -> u8 {
        match self {
            Self::Water => 1,
            Self::Lava => if ultrawarm { 1 } else { 2 },
        }
    }
}

/// Check water + lava mixing around `pos`. Returns `(block_updates, fizz_positions)`.
pub fn check_fluid_mixing(
    world: &mut TenantWorld,
    pos: BlockPos,
    current_tick: u64,
    interner: &SectionInterner,
) -> (Vec<(BlockPos, u16)>, Vec<BlockPos>) {
    let mut updates = Vec::new();
    let mut fizzes = Vec::new();
    let cur = world.get_block(pos);

    // Case 1: `pos` is LAVA -> check if any horizontal or above neighbor is WATER (or waterlogged/bubble column!)
    if let Some(lava_lvl) = blocks::lava_level(cur) {
        let mut touches_water = false;
        let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
        if blocks::is_water_or_waterlogged(world.get_block(above)) {
            touches_water = true;
        }
        for (dx, dz) in HORIZONTAL_DIRS {
            if blocks::is_water_or_waterlogged(world.get_block(BlockPos::new(pos.x + dx, pos.y, pos.z + dz))) {
                touches_water = true;
                break;
            }
        }
        if touches_water {
            let result = if lava_lvl == 0 {
                blocks::OBSIDIAN
            } else {
                blocks::COBBLESTONE
            };
            if world.set_block_raw(pos, result, interner).is_some() {
                updates.push((pos, result));
                fizzes.push(pos);
            }
            return (updates, fizzes);
        }
    }

    // Case 2: `pos` is WATER -> check adjacent LAVA blocks (harden them!) and lava directly below (stone/obsidian)
    if blocks::is_water(cur) {
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        if let Some(lava_lvl) = blocks::lava_level(world.get_block(below)) {
            let result = if lava_lvl == 0 {
                blocks::OBSIDIAN
            } else {
                blocks::STONE
            };
            if world.set_block_raw(below, result, interner).is_some() {
                updates.push((below, result));
                fizzes.push(below);
            }
        }
        for (dx, dz) in HORIZONTAL_DIRS {
            let np = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
            if let Some(lava_lvl) = blocks::lava_level(world.get_block(np)) {
                let result = if lava_lvl == 0 {
                    blocks::OBSIDIAN
                } else {
                    blocks::COBBLESTONE
                };
                if world.set_block_raw(np, result, interner).is_some() {
                    updates.push((np, result));
                    fizzes.push(np);
                    // Reschedule neighbors of hardened lava
                    schedule_fluid_neighbors(world, np, current_tick);
                }
            }
        }
    }

    (updates, fizzes)
}

pub fn schedule_fluid_neighbors(world: &mut TenantWorld, pos: BlockPos, current_tick: u64) {
    let ultrawarm = world.dimension.is_ultrawarm();
    let check_list = [
        pos,
        BlockPos::new(pos.x + 1, pos.y, pos.z),
        BlockPos::new(pos.x - 1, pos.y, pos.z),
        BlockPos::new(pos.x, pos.y, pos.z + 1),
        BlockPos::new(pos.x, pos.y, pos.z - 1),
        BlockPos::new(pos.x, pos.y + 1, pos.z),
        BlockPos::new(pos.x, pos.y - 1, pos.z),
    ];
    for p in check_list {
        if let Some((kind, _)) = FluidKind::of_block(world.get_block(p)) {
            world.schedule_tick(
                p,
                current_tick + kind.tick_delay(ultrawarm),
                ScheduledTickKind::Fluid,
            );
        }
    }
}

/// Vanilla shortest-path-to-drop distance helper (depth 1..=max_dist).
/// Returns distance to nearest open block underneath, or `max_dist + 1` if none.
fn slope_distance(
    world: &TenantWorld,
    pos: BlockPos,
    dist: u8,
    max_dist: u8,
    from_dx: i32,
    from_dz: i32,
) -> u8 {
    let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
    if blocks::is_replaceable_by_fluid(world.get_block(below)) {
        return dist;
    }
    if dist >= max_dist {
        return max_dist + 1;
    }
    let mut best = max_dist + 1;
    for (dx, dz) in HORIZONTAL_DIRS {
        if dx == -from_dx && dz == -from_dz {
            continue;
        }
        let np = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
        let nst = world.get_block(np);
        if blocks::is_replaceable_by_fluid(nst) || blocks::is_fluid(nst) {
            let d = slope_distance(world, np, dist + 1, max_dist.min(best - 1), dx, dz);
            if d < best {
                best = d;
                if best == dist + 1 {
                    break;
                }
            }
        }
    }
    best
}

/// Process a single scheduled fluid tick at `pos`. Returns `(block_updates, fizz_positions)`.
pub fn step_fluid_tick(
    world: &mut TenantWorld,
    pos: BlockPos,
    current_tick: u64,
    interner: &SectionInterner,
) -> (Vec<(BlockPos, u16)>, Vec<BlockPos>) {
    let cur = world.get_block(pos);
    let Some((kind, cur_lvl)) = FluidKind::of_block(cur) else {
        return (Vec::new(), Vec::new());
    };

    let (mut updates, mut fizzes) = check_fluid_mixing(world, pos, current_tick, interner);
    if !updates.is_empty() && !blocks::is_fluid(world.get_block(pos)) {
        return (updates, fizzes);
    }

    let ultrawarm = world.dimension.is_ultrawarm();
    let dropoff = kind.dropoff(ultrawarm);
    let delay = kind.tick_delay(ultrawarm);

    // Effective flow level: 0 = source (depth 8), 8..=15 = falling (depth 8), 1..=7 = depth (8 - level)
    let mut effective_level = cur_lvl;

    // 1. If not a source block, recompute target level from neighbors (drainage / infinite water source!)
    if cur_lvl != 0 {
        let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
        let above_same = FluidKind::of_block(world.get_block(above))
            .map(|(k, _)| k == kind)
            .unwrap_or(false);

        let mut adjacent_sources = 0u8;
        let mut best_neighbor_depth: i8 = 0; // depth in 1..=8
        for (dx, dz) in HORIZONTAL_DIRS {
            let np = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
            if let Some((nk, nl)) = FluidKind::of_block(world.get_block(np)) {
                if nk == kind {
                    if nl == 0 {
                        adjacent_sources += 1;
                        best_neighbor_depth = best_neighbor_depth.max(8);
                    } else if nl >= 8 {
                        best_neighbor_depth = best_neighbor_depth.max(8);
                    } else {
                        let d = (8 - nl) as i8;
                        best_neighbor_depth = best_neighbor_depth.max(d);
                    }
                }
            }
        }

        // Infinite water source rule: >= 2 adjacent water sources + solid or water source below
        let below_st = world.get_block(BlockPos::new(pos.x, pos.y - 1, pos.z));
        let new_level_opt = if kind == FluidKind::Water
            && adjacent_sources >= 2
            && (blocks::is_solid_collision(below_st) || blocks::water_level(below_st) == Some(0))
        {
            Some(0u8)
        } else if above_same {
            Some(8u8)
        } else {
            let new_depth = best_neighbor_depth - dropoff as i8;
            if new_depth <= 0 {
                None // Drain to AIR!
            } else {
                Some((8 - new_depth) as u8)
            }
        };

        match new_level_opt {
            None => {
                if world.set_block_raw(pos, blocks::AIR, interner).is_some() {
                    updates.push((pos, blocks::AIR));
                    schedule_fluid_neighbors(world, pos, current_tick);
                }
                return (updates, fizzes);
            }
            Some(new_lvl) if new_lvl != cur_lvl => {
                let ns = kind.state_for_level(new_lvl);
                if world.set_block_raw(pos, ns, interner).is_some() {
                    updates.push((pos, ns));
                    schedule_fluid_neighbors(world, pos, current_tick);
                    world.schedule_tick(pos, current_tick + delay, ScheduledTickKind::Fluid);
                }
                effective_level = new_lvl;
            }
            _ => {}
        }
    }

    // 2. Spread downward first (falling fluid = level 8)
    let min_y = world.dimension.min_y();
    let mut spread_down = false;
    if pos.y > min_y + 1 {
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        let below_st = world.get_block(below);
        if blocks::is_replaceable_by_fluid(below_st) {
            let falling = kind.state_for_level(8);
            if world.set_block_raw(below, falling, interner).is_some() {
                updates.push((below, falling));
                world.schedule_tick(below, current_tick + delay, ScheduledTickKind::Fluid);
                let (mu, mf) = check_fluid_mixing(world, below, current_tick, interner);
                updates.extend(mu);
                fizzes.extend(mf);
            }
            spread_down = true;
        } else if let Some((bk, _)) = FluidKind::of_block(below_st) {
            if bk != kind {
                let (mu, mf) = check_fluid_mixing(world, pos, current_tick, interner);
                updates.extend(mu);
                fizzes.extend(mf);
            } else {
                spread_down = true;
            }
        }
    }

    // 3. Spread horizontally if on solid ground or source block (using vanilla shortest-path-to-drop!)
    if !spread_down || effective_level == 0 {
        let my_depth: i8 = if effective_level == 0 || effective_level >= 8 {
            8
        } else {
            (8 - effective_level) as i8
        };
        let next_depth = my_depth - dropoff as i8;
        if next_depth > 0 {
            let next_lvl = (8 - next_depth) as u8;
            let next_st = kind.state_for_level(next_lvl);
            let max_slope = if kind == FluidKind::Water || ultrawarm { 4u8 } else { 2u8 };
            let mut dir_dists = [max_slope + 2; 4];
            let mut min_dist = max_slope + 2;
            let mut can_spread_dir = [false; 4];

            for (i, &(dx, dz)) in HORIZONTAL_DIRS.iter().enumerate() {
                let np = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
                let nst = world.get_block(np);
                let can_spread = if blocks::is_replaceable_by_fluid(nst) {
                    true
                } else if let Some((nk, nl)) = FluidKind::of_block(nst) {
                    nk == kind && nl != 0 && nl < 8 && nl > next_lvl
                } else {
                    false
                };
                can_spread_dir[i] = can_spread;
                if can_spread || FluidKind::of_block(nst).map(|(nk, _)| nk == kind).unwrap_or(false) {
                    let d = slope_distance(world, np, 1, max_slope, dx, dz);
                    dir_dists[i] = d;
                    if d < min_dist {
                        min_dist = d;
                    }
                }
            }

            for (i, &(dx, dz)) in HORIZONTAL_DIRS.iter().enumerate() {
                if !can_spread_dir[i] || dir_dists[i] > min_dist {
                    continue;
                }
                let np = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
                if world.set_block_raw(np, next_st, interner).is_some() {
                    updates.push((np, next_st));
                    world.schedule_tick(np, current_tick + delay, ScheduledTickKind::Fluid);
                    let (mu, mf) = check_fluid_mixing(world, np, current_tick, interner);
                    updates.extend(mu);
                    fizzes.extend(mf);
                }
            }
        }
    }

    (updates, fizzes)
}

/// Propagate MC 1.21.8 Bubble Columns upward from Soul Sand (`drag=false`) or Magma Block (`drag=true`),
/// or revert orphaned bubble columns back to `WATER` source blocks when the base block is removed!
pub fn propagate_bubble_column(
    world: &mut TenantWorld,
    changed: BlockPos,
    interner: &SectionInterner,
) -> Vec<(BlockPos, u16)> {
    let mut updates = Vec::new();
    let max_y = world.dimension.max_y();

    // Find the column base: either `changed` itself (if soul_sand/magma/air below water) or scan downward through bubble columns
    let mut base_y = changed.y;
    while base_y > world.dimension.min_y() {
        let st = world.get_block(BlockPos::new(changed.x, base_y, changed.z));
        if blocks::is_bubble_column(st) || st == blocks::WATER {
            base_y -= 1;
        } else {
            break;
        }
    }
    let base_st = world.get_block(BlockPos::new(changed.x, base_y, changed.z));
    let desired = if base_st == blocks::SOUL_SAND {
        Some(blocks::BUBBLE_COLUMN_UP)
    } else if base_st == blocks::MAGMA_BLOCK {
        Some(blocks::BUBBLE_COLUMN_DOWN)
    } else {
        None
    };

    let mut y = base_y + 1;
    let limit = (base_y + 64).min(max_y);
    while y <= limit {
        let p = BlockPos::new(changed.x, y, changed.z);
        let st = world.get_block(p);
        if st == blocks::WATER || blocks::is_bubble_column(st) {
            let target = desired.unwrap_or(blocks::WATER);
            if st != target {
                if world.set_block_raw(p, target, interner).is_some() {
                    updates.push((p, target));
                }
            }
            y += 1;
        } else {
            break;
        }
    }
    updates
}

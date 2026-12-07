//! Vanilla-Style A* WalkNodeEvaluator Pathfinding & Axis-Separated AABB Entity Physics.
//!
//! Zero per-tenant persistent allocation: paths are computed on-demand with bounded `BinaryHeap`
//! expansion (`max_nodes <= 128`) and stored as compact 8-waypoint `Vec<BlockPos>` caches on active mobs.

use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::overlay::TenantWorld;
use rustc_hash::FxHashMap;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AStarNode {
    pos: BlockPos,
    f_score: i32,
    g_score: i32,
}

impl Ord for AStarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap by f_score, tie-break by lower g_score
        other
            .f_score
            .cmp(&self.f_score)
            .then_with(|| other.g_score.cmp(&self.g_score))
    }
}

impl PartialOrd for AStarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[inline]
fn octile_heuristic(a: BlockPos, b: BlockPos) -> i32 {
    let dx = (a.x - b.x).abs();
    let dy = (a.y - b.y).abs();
    let dz = (a.z - b.z).abs();
    let (mn, mx) = if dx < dz { (dx, dz) } else { (dz, dx) };
    // 10 per cardinal, 14 per diagonal, 12 per vertical
    14 * mn + 10 * (mx - mn) + 12 * dy
}

#[inline]
fn is_hazard(state: u16, fire_immune: bool) -> bool {
    if !fire_immune && blocks::is_lava(state) {
        return true;
    }
    let name = atomic_data::block_def_for_state(state).name;
    if name == "cactus" || name == "sweet_berry_bush" || name == "wither_rose" {
        return true;
    }
    if !fire_immune && (name == "fire" || name == "soul_fire" || name == "campfire" || name == "magma_block") {
        return true;
    }
    false
}

/// Check if an entity of height `clearance_blocks` (2 for normal, 3 for Enderman/IronGolem) can stand at `pos`.
#[inline]
pub fn is_walkable_node(
    world: &TenantWorld,
    pos: BlockPos,
    clearance_blocks: i32,
    fire_immune: bool,
) -> Option<i32> {
    let below = world.get_block(BlockPos::new(pos.x, pos.y - 1, pos.z));
    if is_hazard(below, fire_immune) {
        return None;
    }
    let foot = world.get_block(pos);
    if is_hazard(foot, fire_immune) {
        return None;
    }

    let in_water = blocks::is_water(foot);
    if !in_water && !blocks::is_solid_collision(below) {
        return None;
    }
    for dy in 0..clearance_blocks {
        let st = world.get_block(BlockPos::new(pos.x, pos.y + dy, pos.z));
        if blocks::is_solid_collision(st) {
            return None;
        }
    }
    // Slight penalty for walking through water
    Some(if in_water { 8 } else { 0 })
}

/// Bounded A* pathfinder returning waypoints from `start` toward `goal` (handles 1-block step-ups,
/// safe 1..3-block drops, walls, obstacles, and no-corner-clipping diagonals).
pub fn find_walk_path(
    world: &TenantWorld,
    start: BlockPos,
    goal: BlockPos,
    clearance_blocks: i32,
    fire_immune: bool,
    max_expansions: usize,
) -> Vec<BlockPos> {
    if start == goal {
        return Vec::new();
    }
    let mut open = BinaryHeap::with_capacity(64);
    let mut g_map: FxHashMap<BlockPos, i32> = FxHashMap::default();
    let mut came_from: FxHashMap<BlockPos, BlockPos> = FxHashMap::default();

    g_map.insert(start, 0);
    open.push(AStarNode {
        pos: start,
        g_score: 0,
        f_score: octile_heuristic(start, goal),
    });

    let mut best_pos = start;
    let mut best_h = octile_heuristic(start, goal);
    let mut expanded = 0usize;

    const DIRS: [(i32, i32, i32); 8] = [
        (1, 0, 10),
        (-1, 0, 10),
        (0, 1, 10),
        (0, -1, 10),
        (1, 1, 14),
        (1, -1, 14),
        (-1, 1, 14),
        (-1, -1, 14),
    ];

    while let Some(cur) = open.pop() {
        if cur.pos == goal || (cur.pos.x == goal.x && cur.pos.z == goal.z && (cur.pos.y - goal.y).abs() <= 1) {
            best_pos = cur.pos;
            break;
        }
        if let Some(&known_g) = g_map.get(&cur.pos) {
            if cur.g_score > known_g {
                continue;
            }
        }
        expanded += 1;
        if expanded >= max_expansions {
            break;
        }

        let h_cur = octile_heuristic(cur.pos, goal);
        if h_cur < best_h {
            best_h = h_cur;
            best_pos = cur.pos;
        }

        for &(dx, dz, base_cost) in &DIRS {
            // Diagonal anti-corner-clipping check
            if dx != 0 && dz != 0 {
                let c1 = world.get_block(BlockPos::new(cur.pos.x + dx, cur.pos.y, cur.pos.z));
                let c2 = world.get_block(BlockPos::new(cur.pos.x, cur.pos.y, cur.pos.z + dz));
                if blocks::is_solid_collision(c1) || blocks::is_solid_collision(c2) {
                    continue;
                }
            }

            // Try flat (dy=0), jump step-up (dy=+1), and safe drop (dy=-1, -2, -3)
            let mut next_opt: Option<(BlockPos, i32)> = None;
            let flat = BlockPos::new(cur.pos.x + dx, cur.pos.y, cur.pos.z + dz);
            if let Some(pen) = is_walkable_node(world, flat, clearance_blocks, fire_immune) {
                next_opt = Some((flat, base_cost + pen));
            } else {
                // Step up +1 (requires headroom above current cell!)
                let head_above = world.get_block(BlockPos::new(cur.pos.x, cur.pos.y + clearance_blocks, cur.pos.z));
                let up = BlockPos::new(cur.pos.x + dx, cur.pos.y + 1, cur.pos.z + dz);
                if !blocks::is_solid_collision(head_above) {
                    if let Some(pen) = is_walkable_node(world, up, clearance_blocks, fire_immune) {
                        next_opt = Some((up, base_cost + 4 + pen));
                    }
                }
                // Drop down -1..-3 (requires passable cell at current y before falling!)
                if next_opt.is_none() && !blocks::is_solid_collision(world.get_block(flat)) {
                    for drop in 1..=3 {
                        let down = BlockPos::new(cur.pos.x + dx, cur.pos.y - drop, cur.pos.z + dz);
                        if let Some(pen) = is_walkable_node(world, down, clearance_blocks, fire_immune) {
                            next_opt = Some((down, base_cost + drop * 2 + pen));
                            break;
                        }
                    }
                }
            }

            if let Some((npos, step_cost)) = next_opt {
                let tentative_g = cur.g_score + step_cost;
                if tentative_g < g_map.get(&npos).copied().unwrap_or(i32::MAX) {
                    g_map.insert(npos, tentative_g);
                    came_from.insert(npos, cur.pos);
                    open.push(AStarNode {
                        pos: npos,
                        g_score: tentative_g,
                        f_score: tentative_g + octile_heuristic(npos, goal),
                    });
                }
            }
        }
    }

    if best_pos == start {
        return Vec::new();
    }
    let mut path = Vec::new();
    let mut cur = best_pos;
    while cur != start {
        path.push(cur);
        match came_from.get(&cur) {
            Some(&prev) => cur = prev,
            None => break,
        }
    }
    path.reverse();
    path
}

/// Result of one axis-separated AABB collision step.
#[derive(Debug, Clone, Copy)]
pub struct AabbStepResult {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub on_ground: bool,
    pub collided_h: bool,
}

/// Check if an AABB centered horizontally at `(x, z)` with base at `y` intersects any solid block.
pub fn aabb_collides_world(
    world: &TenantWorld,
    x: f64,
    y: f64,
    z: f64,
    half_w: f64,
    height: f64,
) -> bool {
    let min_x = (x - half_w).floor() as i32;
    let max_x = (x + half_w).floor() as i32;
    let min_y = y.floor() as i32;
    let max_y = (y + height - 1e-4).floor() as i32;
    let min_z = (z - half_w).floor() as i32;
    let max_z = (z + half_w).floor() as i32;
    for by in min_y..=max_y {
        for bz in min_z..=max_z {
            for bx in min_x..=max_x {
                if blocks::is_solid_collision(world.get_block(BlockPos::new(bx, by, bz))) {
                    return true;
                }
            }
        }
    }
    false
}

/// Axis-separated swept AABB collision step (Y -> X -> Z, with 1-block vanilla auto-step-up on horizontal hit).
#[allow(clippy::too_many_arguments)]
pub fn step_aabb_physics(
    world: &TenantWorld,
    x: f64,
    y: f64,
    z: f64,
    mut vx: f64,
    mut vy: f64,
    mut vz: f64,
    width: f64,
    height: f64,
    gravity: f64,
    drag: f64,
) -> AabbStepResult {
    let hw = (width * 0.5).max(0.15);
    vy -= gravity;

    // 1. Vertical Y axis
    let mut ny = y + vy;
    let mut on_ground = false;
    if aabb_collides_world(world, x, ny, z, hw, height) {
        if vy < 0.0 {
            ny = (ny.floor() + 1.0).min(y);
            on_ground = true;
        } else {
            ny = y;
        }
        vy = 0.0;
    }

    // 2. Horizontal X axis (with 1-block step-up if on_ground)
    let mut nx = x + vx;
    let mut collided_h = false;
    if vx.abs() > 1e-6 && aabb_collides_world(world, nx, ny, z, hw, height) {
        if on_ground && !aabb_collides_world(world, nx, ny + 1.0, z, hw, height) {
            ny += 1.0;
        } else {
            nx = x;
            vx = 0.0;
            collided_h = true;
        }
    }

    // 3. Horizontal Z axis (with 1-block step-up if on_ground)
    let mut nz = z + vz;
    if vz.abs() > 1e-6 && aabb_collides_world(world, nx, ny, nz, hw, height) {
        if on_ground && !aabb_collides_world(world, nx, ny + 1.0, nz, hw, height) {
            ny += 1.0;
        } else {
            nz = z;
            vz = 0.0;
            collided_h = true;
        }
    }

    vx *= drag;
    vz *= drag;
    vy *= 0.98;

    AabbStepResult {
        x: nx,
        y: ny,
        z: nz,
        vx,
        vy,
        vz,
        on_ground,
        collided_h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_world::section::SectionInterner;

    #[test]
    fn astar_routes_around_solid_wall_and_lava_hazard() {
        let interner = SectionInterner::new();
        let mut world = TenantWorld::new(77);
        // Flat stone floor at y=100 across x=-4..=10, z=-4..=6
        for x in -4..=10 {
            for z in -4..=6 {
                world.set_block_raw(BlockPos::new(x, 100, z), blocks::STONE, &interner);
                for y in 101..=105 {
                    world.set_block_raw(BlockPos::new(x, y, z), blocks::AIR, &interner);
                }
            }
        }
        // Build a 3-high solid wall across x=3, z=-2..=2 (blocking direct path from (0,101,0) to (6,101,0))
        for z in -2..=2 {
            for y in 101..=103 {
                world.set_block_raw(BlockPos::new(3, y, z), blocks::STONE, &interner);
            }
        }
        // Put lava on the z=-3 detour so A* MUST route through z=3!
        world.set_block_raw(BlockPos::new(3, 100, -3), blocks::LAVA, &interner);

        let path = find_walk_path(
            &world,
            BlockPos::new(0, 101, 0),
            BlockPos::new(6, 101, 0),
            2,
            false,
            256,
        );
        assert!(!path.is_empty(), "A* failed to find detour path");
        assert_eq!(*path.last().unwrap(), BlockPos::new(6, 101, 0));
        // Must NOT walk through the wall or lava!
        for p in &path {
            assert!(!blocks::is_solid_collision(world.get_block(*p)));
            assert!(!blocks::is_lava(world.get_block(BlockPos::new(p.x, p.y - 1, p.z))));
        }
        assert!(path.iter().any(|p| p.z >= 3), "A* should route around wall via z>=3");

        // Verify AABB collision stops entity against solid wall
        let step = step_aabb_physics(&world, 2.5, 101.0, 0.5, 0.8, 0.0, 0.0, 0.6, 1.8, 0.08, 0.91);
        assert!(step.collided_h);
        assert!(step.x < 3.0);
    }
}

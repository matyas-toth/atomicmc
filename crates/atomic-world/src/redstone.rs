//! Vanilla Minecraft 1.21.8 Redstone Simulation (Sunrise Wire-Graph BFS Relaxation):
//! - Strong vs Weak block power separation
//! - Redstone wire 0..=15 decay + automatic 1296-state visual cardinal connections
//! - Redstone torch inverter (2-tick delay), redstone block (power 15), lever, stone button (20-tick pulse)
//! - Redstone repeater (2/4/6/8-tick delay), redstone lamp, oak door auto open/close, piston push (up to 12 blocks), TNT ignition!

use crate::blocks;
use crate::overlay::{ScheduledTickKind, TenantWorld};
use crate::section::SectionInterner;
use atomic_protocol::types::BlockPos;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;

const CARDINAL_6: [(i32, i32, i32); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

const HORIZ_4: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)]; // N, S, W, E

#[derive(Debug, Default)]
pub struct RedstoneStepResult {
    pub block_updates: Vec<(BlockPos, u16)>,
    pub ignited_tnt: Vec<BlockPos>,
    pub triggered_dispensers: Vec<BlockPos>,
}

/// Direct strong power emitted by a non-wire source block at `pos` toward `target`.
fn direct_strong_power(world: &TenantWorld, pos: BlockPos, target: BlockPos) -> u8 {
    let st = world.get_block(pos);
    if st == blocks::REDSTONE_BLOCK || st == blocks::REDSTONE_TORCH_LIT {
        return 15;
    }
    if blocks::lever_powered(st) || blocks::button_powered(st) {
        return 15;
    }
    if blocks::is_pressure_plate(st) {
        let pp = blocks::pressure_plate_power(st);
        if pp > 0 {
            return pp;
        }
    }
    if let Some((_, dpow)) = blocks::daylight_detector_decode(st) {
        if dpow > 0 {
            return dpow;
        }
    }
    if let Some((_, facing, _, powered)) = blocks::repeater_decode(st) {
        if powered {
            // Repeater outputs in front of its facing direction
            let (ox, oz) = repeater_front_offset(facing);
            if pos.x + ox == target.x && pos.y == target.y && pos.z + oz == target.z {
                return 15;
            }
        }
    }
    if let Some((dir, powered)) = blocks::observer_decode(st) {
        if powered {
            // Observer outputs power 15 out its BACK (opposite its facing dir!)
            let (dx, dy, dz) = dir6_offset(dir);
            if pos.x - dx == target.x && pos.y - dy == target.y && pos.z - dz == target.z {
                return 15;
            }
        }
    }
    if let Some((facing, _, powered)) = blocks::comparator_decode(st) {
        if powered {
            let (ox, oz) = repeater_front_offset(facing);
            if pos.x + ox == target.x && pos.y == target.y && pos.z + oz == target.z {
                return 15;
            }
        }
    }
    0
}

#[inline]
fn dir6_offset(dir: u8) -> (i32, i32, i32) {
    match dir % 6 {
        0 => (0, 0, -1), // N
        1 => (1, 0, 0),  // E
        2 => (0, 0, 1),  // S
        3 => (-1, 0, 0), // W
        4 => (0, 1, 0),  // U
        _ => (0, -1, 0), // D
    }
}

#[inline]
fn repeater_front_offset(facing: u8) -> (i32, i32) {
    // 0=N(0,-1), 1=S(0,1), 2=W(-1,0), 3=E(1,0)
    match facing % 4 {
        0 => (0, -1),
        1 => (0, 1),
        2 => (-1, 0),
        _ => (1, 0),
    }
}

/// Compute non-wire external signal feeding into `pos` (ignoring redstone wires for Sunrise BFS graph).
fn external_signal_at(world: &TenantWorld, pos: BlockPos) -> u8 {
    let mut best = 0u8;
    for (dx, dy, dz) in CARDINAL_6 {
        let np = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
        let p = direct_strong_power(world, np, pos);
        if p > best {
            best = p;
        }
        // Solid conductor powered strongly by an adjacent non-wire source
        let nst = world.get_block(np);
        if blocks::is_solid_conductor(nst) {
            for (sx, sy, sz) in CARDINAL_6 {
                let sp = BlockPos::new(np.x + sx, np.y + sy, np.z + sz);
                if sp == pos {
                    continue;
                }
                let spow = direct_strong_power(world, sp, np);
                if spow > best {
                    best = spow;
                }
            }
        }
    }
    best
}

/// Total redstone power received by a component or conductor block at `pos` (including adjacent wires).
pub fn received_power(world: &TenantWorld, pos: BlockPos) -> u8 {
    let mut best = external_signal_at(world, pos);
    for (dx, dy, dz) in CARDINAL_6 {
        let np = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
        if let Some(wp) = blocks::redstone_wire_power(world.get_block(np)) {
            if wp > best {
                best = wp;
            }
        }
        // Weak power through solid conductor from a wire directly on top or adjacent
        let nst = world.get_block(np);
        if blocks::is_solid_conductor(nst) {
            let above_n = BlockPos::new(np.x, np.y + 1, np.z);
            if let Some(wp) = blocks::redstone_wire_power(world.get_block(above_n)) {
                if wp > best {
                    best = wp;
                }
            }
        }
    }
    best
}

fn wire_connects_to(st: u16) -> bool {
    blocks::is_redstone_wire(st)
        || st == blocks::REDSTONE_BLOCK
        || st == blocks::REDSTONE_TORCH_LIT
        || st == blocks::REDSTONE_TORCH_UNLIT
        || blocks::is_lever(st)
        || blocks::is_stone_button(st)
        || blocks::is_repeater(st)
        || st == blocks::REDSTONE_LAMP_LIT
        || st == blocks::REDSTONE_LAMP_UNLIT
        || blocks::is_piston(st)
        || blocks::is_sticky_piston(st)
        || blocks::observer_decode(st).is_some()
        || blocks::comparator_decode(st).is_some()
        || blocks::is_dispenser(st)
        || blocks::is_dropper(st)
        || blocks::is_pressure_plate(st)
        || blocks::is_trapdoor(st)
        || blocks::is_fence_gate(st)
        || blocks::daylight_detector_decode(st).is_some()
        || blocks::is_oak_door(st)
        || st == blocks::TNT
}

fn wire_conn_dir(world: &TenantWorld, pos: BlockPos, dx: i32, dz: i32) -> u8 {
    let side = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
    let side_st = world.get_block(side);
    if wire_connects_to(side_st) {
        return 1; // side
    }
    let up = BlockPos::new(pos.x + dx, pos.y + 1, pos.z + dz);
    if blocks::is_redstone_wire(world.get_block(up)) && !blocks::is_solid_conductor(world.get_block(BlockPos::new(pos.x, pos.y + 1, pos.z))) {
        return 0; // up
    }
    let down = BlockPos::new(pos.x + dx, pos.y - 1, pos.z + dz);
    if !blocks::is_solid_conductor(side_st) && blocks::is_redstone_wire(world.get_block(down)) {
        return 1; // side (stepping down)
    }
    2 // none
}

fn wire_neighbors(world: &TenantWorld, pos: BlockPos) -> Vec<BlockPos> {
    let mut out = Vec::with_capacity(4);
    let above_blocked = blocks::is_solid_conductor(world.get_block(BlockPos::new(pos.x, pos.y + 1, pos.z)));
    for (dx, dz) in HORIZ_4 {
        let side = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
        let side_st = world.get_block(side);
        if blocks::is_redstone_wire(side_st) {
            out.push(side);
        } else if blocks::is_solid_conductor(side_st) {
            if !above_blocked {
                let up = BlockPos::new(pos.x + dx, pos.y + 1, pos.z + dz);
                if blocks::is_redstone_wire(world.get_block(up)) {
                    out.push(up);
                }
            }
        } else {
            let down = BlockPos::new(pos.x + dx, pos.y - 1, pos.z + dz);
            if blocks::is_redstone_wire(world.get_block(down)) {
                out.push(down);
            }
        }
    }
    out
}

/// Propagate redstone changes around `origin` using Sunrise's connected-component wire graph BFS.
pub fn propagate_redstone(
    world: &mut TenantWorld,
    origin: BlockPos,
    current_tick: u64,
    interner: &SectionInterner,
) -> RedstoneStepResult {
    let mut res = RedstoneStepResult::default();

    // 1. Collect connected wire component touching `origin` (bounded at 256 wires per cascade for DoS safety)
    let mut visited_wires: FxHashSet<BlockPos> = FxHashSet::default();
    let mut discover_q: VecDeque<BlockPos> = VecDeque::new();
    let mut seeds = Vec::with_capacity(14);
    seeds.push(origin);
    for (dx, dy, dz) in CARDINAL_6 {
        let p = BlockPos::new(origin.x + dx, origin.y + dy, origin.z + dz);
        seeds.push(p);
        for (dx2, dy2, dz2) in CARDINAL_6 {
            let p2 = BlockPos::new(p.x + dx2, p.y + dy2, p.z + dz2);
            if blocks::is_redstone_wire(world.get_block(p2)) {
                seeds.push(p2);
            }
        }
    }
    for s in seeds {
        if blocks::is_redstone_wire(world.get_block(s)) && visited_wires.insert(s) {
            discover_q.push_back(s);
        }
    }
    while let Some(wpos) = discover_q.pop_front() {
        if visited_wires.len() >= 256 {
            break;
        }
        for nb in wire_neighbors(world, wpos) {
            if visited_wires.insert(nb) {
                discover_q.push_back(nb);
            }
        }
    }

    // 2. Relax wire powers via BFS from external power sources (exact 0..=15 decay!)
    let mut wire_power: FxHashMap<BlockPos, u8> = FxHashMap::default();
    let mut relax_q: VecDeque<BlockPos> = VecDeque::new();
    for &wpos in &visited_wires {
        let ext = external_signal_at(world, wpos);
        wire_power.insert(wpos, ext);
        if ext > 0 {
            relax_q.push_back(wpos);
        }
    }
    while let Some(wpos) = relax_q.pop_front() {
        let cur_p = wire_power.get(&wpos).copied().unwrap_or(0);
        if cur_p <= 1 {
            continue;
        }
        let next_p = cur_p - 1;
        for nb in wire_neighbors(world, wpos) {
            if !visited_wires.contains(&nb) {
                continue;
            }
            let prev = wire_power.get(&nb).copied().unwrap_or(0);
            if next_p > prev {
                wire_power.insert(nb, next_p);
                relax_q.push_back(nb);
            }
        }
    }

    // Apply updated wire block states (power + visual connections)
    let mut affected_components: FxHashSet<BlockPos> = FxHashSet::default();
    affected_components.insert(origin);
    for (dx, dy, dz) in CARDINAL_6 {
        let p = BlockPos::new(origin.x + dx, origin.y + dy, origin.z + dz);
        affected_components.insert(p);
        for (dx2, dy2, dz2) in CARDINAL_6 {
            affected_components.insert(BlockPos::new(p.x + dx2, p.y + dy2, p.z + dz2));
        }
    }

    for &wpos in &visited_wires {
        let p = wire_power.get(&wpos).copied().unwrap_or(0);
        let n = wire_conn_dir(world, wpos, 0, -1);
        let s = wire_conn_dir(world, wpos, 0, 1);
        let e = wire_conn_dir(world, wpos, 1, 0);
        let w = wire_conn_dir(world, wpos, -1, 0);
        let new_st = blocks::redstone_wire_state(p, n, s, e, w);
        if world.set_block_raw(wpos, new_st, interner).is_some() {
            res.block_updates.push((wpos, new_st));
        }
        for (dx, dy, dz) in CARDINAL_6 {
            affected_components.insert(BlockPos::new(wpos.x + dx, wpos.y + dy, wpos.z + dz));
        }
    }

    // 3. Evaluate all neighboring redstone components (lamps, doors, torches, repeaters, comparators, observers, pistons, TNT)
    for cpos in affected_components {
        // Trigger Observers whose front face is `origin`!
        let cst = world.get_block(cpos);
        if let Some((dir, powered)) = blocks::observer_decode(cst) {
            let (dx, dy, dz) = dir6_offset(dir);
            if cpos.x + dx == origin.x && cpos.y + dy == origin.y && cpos.z + dz == origin.z && !powered {
                let on = blocks::observer_encode(dir, true);
                if world.set_block_raw(cpos, on, interner).is_some() {
                    res.block_updates.push((cpos, on));
                    world.schedule_tick(cpos, current_tick + 2, ScheduledTickKind::Redstone);
                }
            }
        }
        evaluate_component(world, cpos, current_tick, interner, &mut res);
    }

    res
}

fn evaluate_component(
    world: &mut TenantWorld,
    pos: BlockPos,
    current_tick: u64,
    interner: &SectionInterner,
    res: &mut RedstoneStepResult,
) {
    let st = world.get_block(pos);

    // Redstone Lamp
    if st == blocks::REDSTONE_LAMP_LIT || st == blocks::REDSTONE_LAMP_UNLIT {
        let powered = received_power(world, pos) > 0;
        let target = if powered {
            blocks::REDSTONE_LAMP_LIT
        } else {
            blocks::REDSTONE_LAMP_UNLIT
        };
        if target != st && world.set_block_raw(pos, target, interner).is_some() {
            res.block_updates.push((pos, target));
        }
        return;
    }

    // Oak Door
    if blocks::is_oak_door(st) {
        let powered = received_power(world, pos) > 0;
        let target = blocks::set_oak_door_open(st, powered, powered);
        if target != st && world.set_block_raw(pos, target, interner).is_some() {
            res.block_updates.push((pos, target));
        }
        return;
    }

    // Trapdoor (Oak & Iron)
    if blocks::is_trapdoor(st) {
        let powered = received_power(world, pos) > 0;
        let target = blocks::set_trapdoor_open(st, powered, powered);
        if target != st && world.set_block_raw(pos, target, interner).is_some() {
            res.block_updates.push((pos, target));
        }
        return;
    }

    // Fence Gate
    if blocks::is_fence_gate(st) {
        let powered = received_power(world, pos) > 0;
        let target = blocks::set_fence_gate_open(st, powered, powered);
        if target != st && world.set_block_raw(pos, target, interner).is_some() {
            res.block_updates.push((pos, target));
        }
        return;
    }

    // Dispenser & Dropper (rising-edge trigger with quasi-connectivity check at pos.up()!)
    if let Some((is_dropper, dir, triggered)) = blocks::dispenser_decode(st) {
        let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
        let powered = received_power(world, pos) > 0 || received_power(world, above) > 0;
        if powered && !triggered {
            let next = blocks::dispenser_encode(is_dropper, dir, true);
            if world.set_block_raw(pos, next, interner).is_some() {
                res.block_updates.push((pos, next));
            }
            res.triggered_dispensers.push(pos);
        } else if !powered && triggered {
            let next = blocks::dispenser_encode(is_dropper, dir, false);
            if world.set_block_raw(pos, next, interner).is_some() {
                res.block_updates.push((pos, next));
            }
        }
        return;
    }

    // Redstone Torch (inverter with 2-tick delay when supporting block below is powered)
    if st == blocks::REDSTONE_TORCH_LIT || st == blocks::REDSTONE_TORCH_UNLIT {
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        let should_be_lit = received_power(world, below) == 0;
        let is_lit = st == blocks::REDSTONE_TORCH_LIT;
        if should_be_lit != is_lit {
            world.schedule_tick(pos, current_tick + 2, ScheduledTickKind::Redstone);
        }
        return;
    }

    // Repeater (configurable 2/4/6/8-tick delay)
    if let Some((delay, facing, _locked, powered)) = blocks::repeater_decode(st) {
        let (fx, fz) = repeater_front_offset(facing);
        let back = BlockPos::new(pos.x - fx, pos.y, pos.z - fz);
        let back_power = blocks::redstone_wire_power(world.get_block(back))
            .unwrap_or_else(|| received_power(world, back));
        let should_power = back_power > 0;
        if should_power != powered {
            world.schedule_tick(
                pos,
                current_tick + (delay as u64) * 2,
                ScheduledTickKind::Redstone,
            );
        }
        return;
    }

    // Comparator (compare & subtract modes with 2-tick delay!)
    if let Some((facing, subtract, powered)) = blocks::comparator_decode(st) {
        let (fx, fz) = repeater_front_offset(facing);
        let back = BlockPos::new(pos.x - fx, pos.y, pos.z - fz);
        let side_l = BlockPos::new(pos.x - fz, pos.y, pos.z + fx);
        let side_r = BlockPos::new(pos.x + fz, pos.y, pos.z - fx);
        let rear_p = blocks::redstone_wire_power(world.get_block(back))
            .unwrap_or_else(|| received_power(world, back));
        let side_p = blocks::redstone_wire_power(world.get_block(side_l))
            .unwrap_or(0)
            .max(blocks::redstone_wire_power(world.get_block(side_r)).unwrap_or(0));
        let out_p = if subtract {
            rear_p.saturating_sub(side_p)
        } else if rear_p >= side_p {
            rear_p
        } else {
            0
        };
        let should_power = out_p > 0;
        if should_power != powered {
            world.schedule_tick(pos, current_tick + 2, ScheduledTickKind::Redstone);
        }
        return;
    }

    // Piston & Sticky Piston (pushes up to 12 movable blocks; Sticky Piston pulls block on retraction!)
    if blocks::is_piston(st) || blocks::is_sticky_piston(st) {
        let is_sticky = blocks::is_sticky_piston(st);
        let powered = received_power(world, pos) > 0;
        let extended = if is_sticky {
            blocks::sticky_piston_extended(st)
        } else {
            blocks::piston_extended(st)
        };
        let (ext_min, unext_min) = if is_sticky {
            (blocks::STICKY_PISTON_EXTENDED_MIN, blocks::STICKY_PISTON_UNEXTENDED_MIN)
        } else {
            (blocks::PISTON_EXTENDED_MIN, blocks::PISTON_UNEXTENDED_MIN)
        };
        let dir_idx = if extended { st - ext_min } else { st - unext_min };
        let (dx, dy, dz) = dir6_offset(dir_idx as u8);
        if powered && !extended {
            // Scan push line (max 12 blocks)
            let mut line = Vec::new();
            let mut can_push = true;
            for step in 1..=13 {
                let p = BlockPos::new(pos.x + dx * step, pos.y + dy * step, pos.z + dz * step);
                let bst = world.get_block(p);
                if blocks::is_air(bst) || blocks::is_fluid(bst) {
                    break;
                }
                if step == 13 || blocks::is_blast_proof(bst) || blocks::is_chest(bst) || blocks::is_furnace(bst) {
                    can_push = false;
                    break;
                }
                line.push((p, bst));
            }
            if can_push {
                for &(p, bst) in line.iter().rev() {
                    let dst = BlockPos::new(p.x + dx, p.y + dy, p.z + dz);
                    if world.set_block_raw(dst, bst, interner).is_some() {
                        res.block_updates.push((dst, bst));
                    }
                }
                let head_pos = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
                let head_st = blocks::PISTON_HEAD_BASE + dir_idx;
                if world.set_block_raw(head_pos, head_st, interner).is_some() {
                    res.block_updates.push((head_pos, head_st));
                }
                let ext_st = ext_min + dir_idx;
                if world.set_block_raw(pos, ext_st, interner).is_some() {
                    res.block_updates.push((pos, ext_st));
                }
            }
        } else if !powered && extended {
            let head_pos = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
            if world.set_block_raw(head_pos, blocks::AIR, interner).is_some() {
                res.block_updates.push((head_pos, blocks::AIR));
            }
            // Sticky Piston retracts the block directly beyond its head!
            if is_sticky {
                let pull_pos = BlockPos::new(pos.x + dx * 2, pos.y + dy * 2, pos.z + dz * 2);
                let pull_st = world.get_block(pull_pos);
                if !blocks::is_air(pull_st)
                    && !blocks::is_fluid(pull_st)
                    && !blocks::is_blast_proof(pull_st)
                    && !blocks::is_chest(pull_st)
                    && !blocks::is_furnace(pull_st)
                {
                    if world.set_block_raw(pull_pos, blocks::AIR, interner).is_some() {
                        res.block_updates.push((pull_pos, blocks::AIR));
                    }
                    if world.set_block_raw(head_pos, pull_st, interner).is_some() {
                        res.block_updates.push((head_pos, pull_st));
                    }
                }
            }
            let unext_st = unext_min + dir_idx;
            if world.set_block_raw(pos, unext_st, interner).is_some() {
                res.block_updates.push((pos, unext_st));
            }
        }
        return;
    }

    // TNT Ignition!
    if st == blocks::TNT && received_power(world, pos) > 0 {
        if world.set_block_raw(pos, blocks::AIR, interner).is_some() {
            res.block_updates.push((pos, blocks::AIR));
            res.ignited_tnt.push(pos);
        }
    }
}

/// Process a scheduled delayed redstone tick (torch inverter, repeater delay, or button release).
pub fn step_redstone_tick(
    world: &mut TenantWorld,
    pos: BlockPos,
    kind: ScheduledTickKind,
    current_tick: u64,
    interner: &SectionInterner,
) -> RedstoneStepResult {
    let st = world.get_block(pos);

    if kind == ScheduledTickKind::ButtonOff {
        if blocks::button_powered(st) {
            let off = blocks::set_button_powered(st, false);
            let mut res = RedstoneStepResult::default();
            if world.set_block_raw(pos, off, interner).is_some() {
                res.block_updates.push((pos, off));
                let prop = propagate_redstone(world, pos, current_tick, interner);
                res.block_updates.extend(prop.block_updates);
                res.ignited_tnt.extend(prop.ignited_tnt);
                res.triggered_dispensers.extend(prop.triggered_dispensers);
            }
            return res;
        }
        if blocks::is_pressure_plate(st) && blocks::pressure_plate_power(st) > 0 {
            let off = blocks::set_pressure_plate_power(st, 0);
            let mut res = RedstoneStepResult::default();
            if world.set_block_raw(pos, off, interner).is_some() {
                res.block_updates.push((pos, off));
                let prop = propagate_redstone(world, pos, current_tick, interner);
                res.block_updates.extend(prop.block_updates);
                res.ignited_tnt.extend(prop.ignited_tnt);
                res.triggered_dispensers.extend(prop.triggered_dispensers);
            }
            return res;
        }
    }

    if st == blocks::REDSTONE_TORCH_LIT || st == blocks::REDSTONE_TORCH_UNLIT {
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        let should_lit = received_power(world, below) == 0;
        let target = if should_lit {
            blocks::REDSTONE_TORCH_LIT
        } else {
            blocks::REDSTONE_TORCH_UNLIT
        };
        let mut res = RedstoneStepResult::default();
        if target != st && world.set_block_raw(pos, target, interner).is_some() {
            res.block_updates.push((pos, target));
            let prop = propagate_redstone(world, pos, current_tick, interner);
            res.block_updates.extend(prop.block_updates);
            res.ignited_tnt.extend(prop.ignited_tnt);
        }
        return res;
    }

    if let Some((delay, facing, locked, powered)) = blocks::repeater_decode(st) {
        let (fx, fz) = repeater_front_offset(facing);
        let back = BlockPos::new(pos.x - fx, pos.y, pos.z - fz);
        let back_power = blocks::redstone_wire_power(world.get_block(back))
            .unwrap_or_else(|| received_power(world, back));
        let should_power = back_power > 0;
        let mut res = RedstoneStepResult::default();
        if should_power != powered {
            let target = blocks::repeater_encode(delay, facing, locked, should_power);
            if world.set_block_raw(pos, target, interner).is_some() {
                res.block_updates.push((pos, target));
                let prop = propagate_redstone(world, pos, current_tick, interner);
                res.block_updates.extend(prop.block_updates);
                res.ignited_tnt.extend(prop.ignited_tnt);
            }
        }
        return res;
    }

    if let Some((dir, powered)) = blocks::observer_decode(st) {
        if powered {
            let off = blocks::observer_encode(dir, false);
            let mut res = RedstoneStepResult::default();
            if world.set_block_raw(pos, off, interner).is_some() {
                res.block_updates.push((pos, off));
                let prop = propagate_redstone(world, pos, current_tick, interner);
                res.block_updates.extend(prop.block_updates);
                res.ignited_tnt.extend(prop.ignited_tnt);
            }
            return res;
        }
    }

    if let Some((facing, subtract, powered)) = blocks::comparator_decode(st) {
        let (fx, fz) = repeater_front_offset(facing);
        let back = BlockPos::new(pos.x - fx, pos.y, pos.z - fz);
        let side_l = BlockPos::new(pos.x - fz, pos.y, pos.z + fx);
        let side_r = BlockPos::new(pos.x + fz, pos.y, pos.z - fx);
        let rear_p = blocks::redstone_wire_power(world.get_block(back))
            .unwrap_or_else(|| received_power(world, back));
        let side_p = blocks::redstone_wire_power(world.get_block(side_l))
            .unwrap_or(0)
            .max(blocks::redstone_wire_power(world.get_block(side_r)).unwrap_or(0));
        let out_p = if subtract {
            rear_p.saturating_sub(side_p)
        } else if rear_p >= side_p {
            rear_p
        } else {
            0
        };
        let should_power = out_p > 0;
        let mut res = RedstoneStepResult::default();
        if should_power != powered {
            let target = blocks::comparator_encode(facing, subtract, should_power);
            if world.set_block_raw(pos, target, interner).is_some() {
                res.block_updates.push((pos, target));
                let prop = propagate_redstone(world, pos, current_tick, interner);
                res.block_updates.extend(prop.block_updates);
                res.ignited_tnt.extend(prop.ignited_tnt);
            }
        }
        return res;
    }

    RedstoneStepResult::default()
}

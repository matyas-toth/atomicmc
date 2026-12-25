//! Sculk sensor activation (`SculkSensorBlock.activate`) for vibrations near indexed sensors.

use atomic_protocol::types::BlockPos;

use crate::overlay::TenantWorld;
use crate::vredstone::{
    Cx, Dir, UPDATE_ALL, UPDATE_LIMIT, bid, bname, flag, prio, prop, rel, schedule_tick, set,
    set_block, seti, update_neighbors_at,
};

/// A game event at `origin`: every inactive sensor in range (8 blocks, calibrated 16)
/// activates with power falling off with distance.
pub fn vibration(w: &mut TenantWorld, cx: &mut Cx, origin: BlockPos) {
    let mut hits: Vec<(BlockPos, u8)> = Vec::new();
    for &p in &w.sculk_sensors {
        let st = w.get_block(p);
        let radius = if bname(st) == "calibrated_sculk_sensor" {
            16
        } else {
            8
        };
        let d2 = (p.x - origin.x).pow(2) + (p.y - origin.y).pow(2) + (p.z - origin.z).pow(2);
        if d2 == 0 || d2 > radius * radius || prop(st, "sculk_sensor_phase") != Some("inactive") {
            continue;
        }
        // VibrationSystem.getRedstoneStrengthForDistance
        let dist = (d2 as f64).sqrt();
        let power = 15 - (15.0 / radius as f64 * dist).floor() as i32;
        hits.push((p, power.max(1) as u8));
    }
    hits.sort_by_key(|h| (h.0.x, h.0.y, h.0.z));
    for (p, power) in hits {
        activate(w, cx, p, power);
    }
}

/// `SculkSensorBlock.activate`.
pub fn activate(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, power: u8) {
    let st = w.get_block(pos);
    let ns = seti(set(st, "sculk_sensor_phase", "active"), "power", power);
    set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    let active = if bname(st) == "calibrated_sculk_sensor" {
        10
    } else {
        30
    };
    schedule_tick(w, cx, pos, bid(st), active, prio::NORMAL);
    update_neighbors_at(w, cx, pos, bid(st));
    update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
    if !flag(st, "waterlogged") {
        cx.out.sound("block.sculk_sensor.clicking", pos, 1.0, 1.0);
    }
}

//! Ravagers: biting, being stunned by shields and roaring (`Ravager`).

use super::hurt::note;
use super::{index_of, Cx};
use crate::vanilla::attributes::{attr, get, get_mut};
use crate::vanilla::nbt::Tag;
use atomic_protocol::types::BlockPos;
use atomic_world::sculk::Event;

const BITE: &str = "AttackTick";
const STUN: &str = "StunTick";
const ROAR: &str = "RoarTick";

fn set(c: &mut Cx, k: &str, v: i32) {
    c.mm().keep_mut().nbt.get_or_insert_with(Default::default).put(k, Tag::Int(v));
}

/// `isImmobile`
pub fn stands_still(c: &Cx) -> bool {
    c.m().keep.is_some() && [BITE, STUN, ROAR].iter().any(|k| note(c.m(), k) > 0.0)
}

/// Stunned and roaring ones see nobody.
pub fn dazed(c: &Cx) -> bool {
    c.m().keep.is_some() && (note(c.m(), STUN) > 0.0 || note(c.m(), ROAR) > 0.0)
}

/// Before it bites.
pub fn bites(c: &mut Cx) {
    set(c, BITE, 10);
    c.event(4);
    c.sound("entity.ravager.attack", 1.0, 1.0);
}

/// What `aiStep` adds to that of others.
pub fn tick(c: &mut Cx) {
    let to = if stands_still(c) {
        0.0
    } else {
        let want = if c.ai().target.is_some() { 0.35 } else { 0.3 };
        let now = c.m().ext.as_ref().and_then(|e| get(&e.attributes, attr::MOVEMENT_SPEED)).and_then(|a| a.base).unwrap_or(0.3);
        now + 0.1 * (want - now)
    };
    let now = c.m().ext.as_ref().and_then(|e| get(&e.attributes, attr::MOVEMENT_SPEED)).and_then(|a| a.base);
    if now.unwrap_or(0.3) != to {
        get_mut(&mut c.mm().ext_mut().attributes, attr::MOVEMENT_SPEED).base = Some(to);
    }
    if c.ai().h_collision && c.mob_griefing() {
        through_leaves(c);
    }
    if c.m().keep.is_none() {
        return;
    }
    let [bite, stun, roars] = [BITE, STUN, ROAR].map(|k| note(c.m(), k) as i32);
    if roars > 0 {
        set(c, ROAR, roars - 1);
        if roars == 11 {
            roar(c);
        }
    }
    if bite > 0 {
        set(c, BITE, bite - 1);
    }
    if stun > 0 {
        set(c, STUN, stun - 1);
        if stun == 1 {
            c.sound("entity.ravager.roar", 1.0, 1.0);
            set(c, ROAR, 20);
        }
    }
}

fn through_leaves(c: &mut Cx) {
    let b = c.bb().inflate(0.2);
    let (lo, hi) = (b.min.map(|v| v.floor() as i32), b.max.map(|v| v.floor() as i32));
    let mut broke = false;
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let q = BlockPos::new(x, y, z);
                if atomic_data::is_instance(c.state(q), atomic_data::BlockClass::LeavesBlock) && c.may_alter(q) {
                    c.rt.destroy_block(c.g, c.dim, q, true, c.interner);
                    broke = true;
                }
            }
        }
    }
    if !broke && c.ai().on_ground {
        super::living::jump_from_ground(c);
    }
}

fn roar(c: &mut Cx) {
    let b = c.bb().inflate(4.0);
    let griefs = c.mob_griefing();
    let name = |k: u16| atomic_data::entity_def(k).map_or("", |d| d.name);
    let near: Vec<_> = c.mobs_in(&b).chain(c.players().filter(|p| p.alive && p.bb().intersects(&b))).collect();
    for e in near {
        let n = name(e.kind);
        if !e.player && (n == "ravager" || !griefs && n == "armor_stand") {
            continue;
        }
        if e.player || !matches!(n, "evoker" | "illusioner" | "pillager" | "vindicator") {
            c.hurt(&e, 6.0, "mob_attack");
        }
        if !e.player {
            toss(c, e.id);
        }
    }
    let id = c.id;
    c.g.entity_event(Event::EntityAction, id, id);
    c.event(69);
}

/// `strongKnockback`
fn toss(c: &mut Cx, id: i32) {
    let p = c.pos();
    if let Some(i) = index_of(c.g, id) {
        let m = &mut c.g.mobs[i];
        let (dx, dz) = (m.x - p[0], m.z - p[2]);
        let d = (dx * dx + dz * dz).max(0.001);
        (m.vx, m.vy, m.vz) = (m.vx + dx / d * 4.0, m.vy + 0.2, m.vz + dz / d * 4.0);
        c.rt.sync_mob_motion(c.g, i);
    } else if let Some(q) = c.g.players.get(&id) {
        let (dx, dz) = (q.x - p[0], q.z - p[2]);
        let d = (dx * dx + dz * dz).max(0.001);
        c.g.shift_player(id, [dx / d * 4.0, 0.2, dz / d * 4.0]);
    }
}

/// `blockedByItem`: a shield in the way of its bite.
pub fn blocked(c: &mut Cx, by: i32) {
    if note(c.m(), ROAR) != 0.0 {
        return;
    }
    if c.rng().f64() < 0.5 {
        set(c, STUN, 40);
        c.sound("entity.ravager.stunned", 1.0, 1.0);
        c.event(39);
        // Entity.push: both make room for each other
        let p = c.pos();
        let Some(q) = c.g.players.get(&by).map(|q| [q.x, q.z]) else { return };
        let (dx, dz) = (p[0] - q[0], p[2] - q[1]);
        let most = dx.abs().max(dz.abs());
        if most >= 0.01f32 as f64 {
            let r = most.sqrt();
            let k = (1.0 / r).min(1.0) * 0.05f32 as f64 / r;
            c.g.shift_player(by, [-dx * k, 0.0, -dz * k]);
            let m = c.mm();
            (m.vx, m.vz) = (m.vx + dx * k, m.vz + dz * k);
        }
    } else {
        toss(c, by);
    }
    if let Some(p) = c.g.players.get_mut(&by) {
        p.hurt_marked = true;
    }
}

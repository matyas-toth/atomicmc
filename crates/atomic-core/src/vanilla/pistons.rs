//! What moving blocks do to whoever is in the way (`PistonMovingBlockEntity`): the blocks themselves
//! move in `atomic_world::vredstone`.

use super::selector::EntityKind;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::block_state::with_property;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::{collide_pushed, Aabb, Pushing, Stance};
use atomic_world::vredstone::{Dir, MovingPiston};
use atomic_world::Dimension;

/// How far pistons moved an entity this tick; more than half a block they may not.
pub type Moved = (i32, i64, [f64; 3]);

fn axis(d: Dir) -> (usize, f64) {
    let (x, y, z) = d.offset();
    match (x, y, z) {
        (0, 0, z) => (2, z as f64),
        (0, y, 0) => (1, y as f64),
        (x, ..) => (0, x as f64),
    }
}

/// `PistonMath.getMovementArea`
fn area(b: &Aabb, d: Dir, by: f64) -> Aabb {
    let (a, s) = axis(d);
    let mut out = *b;
    let face = if s > 0.0 { b.max[a] } else { b.min[a] };
    let by = by * s;
    (out.min[a], out.max[a]) = (face + by.min(0.0), face + by.max(0.0));
    out
}

/// `getMovement`: how far something has to go to get out of the way.
fn way(head: &Aabb, d: Dir, b: &Aabb) -> f64 {
    let (a, s) = axis(d);
    if s > 0.0 { head.max[a] - b.min[a] } else { b.max[a] - head.min[a] }
}

fn around(a: &Aabb, b: &Aabb) -> Aabb {
    Aabb { min: std::array::from_fn(|i| a.min[i].min(b.min[i])), max: std::array::from_fn(|i| a.max[i].max(b.max[i])) }
}

/// `getPistonPushReaction`; None for those pistons pass through.
fn pushable(kind: &str) -> bool {
    !matches!(kind, "area_effect_cloud" | "marker" | "interaction" | "ominous_item_spawner" | "evoker_fangs" | "ender_dragon" | "lightning_bolt")
        && !kind.ends_with("_display")
}

impl TenantRuntime {
    /// `moveCollidedEntities` and `moveStuckEntities` for half a block of movement of the first; the
    /// others have their turn later.
    pub(crate) fn piston_moves(&self, g: &mut TenantInner, dim: Dimension, turns: &[(BlockPos, MovingPiston)]) {
        let Some((pos, p)) = turns.first().map(|t| (t.0, &t.1)) else { return };
        let name = atomic_data::block_def_for_state(p.moved).name;
        let to = if p.extending { p.facing } else { p.facing.opposite() };
        // getCollisionRelatedBlockState
        let shape = if !p.extending && p.source && matches!(name, "piston" | "sticky_piston") {
            let head = atomic_data::default_state_by_name("piston_head").unwrap_or(0);
            let head = with_property(head, "facing", p.facing.name()).unwrap_or(head);
            with_property(head, "short", if p.progress > 0.25 { "true" } else { "false" }).unwrap_or(head)
        } else {
            p.moved
        };
        let ahead = if p.extending { p.progress - 1.0 } else { 1.0 - p.progress } as f64;
        let (fx, fy, fz) = p.facing.offset();
        let off = [pos.x as f64 + ahead * fx as f64, pos.y as f64 + ahead * fy as f64, pos.z as f64 + ahead * fz as f64];
        let boxes: Vec<Aabb> = atomic_data::collision_boxes(shape)
            .iter()
            .map(|b| Aabb { min: [b[0] + off[0], b[1] + off[1], b[2] + off[2]], max: [b[3] + off[0], b[4] + off[1], b[5] + off[2]] })
            .collect();
        let by = 0.5;
        let views = g.entity_views();
        let bodies = || {
            views.iter().filter(|v| v.dim == dim && v.gamemode != Some(3) && pushable(v.type_name)).map(|v| {
                let marker = v.type_name == "armor_stand" && g.mobs.iter().any(|m| m.entity_id == v.eid && super::armor_stand::stand(m).is_some_and(|s| s.marker()));
                (v.eid, v.kind, Aabb::of_entity(v.pos.0, v.pos.1, v.pos.2, v.width, v.height), marker)
            })
        };
        let mut moves: Vec<(i32, f64, bool, bool)> = Vec::new();
        let mut flung = Vec::new();
        if let Some(whole) = boxes.iter().copied().reduce(|a, b| around(&a, &b)) {
            let reach = around(&area(&whole, to, by), &whole);
            for (id, kind, b, marker) in bodies().filter(|e| e.2.intersects(&reach)) {
                if marker {
                    continue;
                }
                let slime = name == "slime_block";
                if slime && kind == EntityKind::Player {
                    flung.push(id);
                    continue;
                }
                let mut d: f64 = 0.0;
                for part in &boxes {
                    let a = area(part, to, by);
                    if a.intersects(&b) {
                        d = d.max(way(&a, to, &b));
                        if d >= by {
                            break;
                        }
                    }
                }
                moves.push((id, d, slime, false));
            }
        }
        // Honey takes along who stands on it.
        if name == "honey_block" && !matches!(to, Dir::Up | Dir::Down) {
            let top = boxes.iter().map(|b| b.max[1]).fold(0.0, f64::max);
            let over = Aabb { min: [off[0], top, off[2]], max: [off[0] + 1.0, off[1] + 1.500_001, off[2] + 1.0] };
            for (id, _, b, marker) in bodies().filter(|e| e.2.intersects(&over)) {
                let c = [(b.min[0] + b.max[0]) / 2.0, (b.min[2] + b.max[2]) / 2.0];
                let on = c[0] >= over.min[0] && c[0] <= over.max[0] && c[1] >= over.min[2] && c[1] <= over.max[2];
                if on && !marker && g.grounded(id) {
                    moves.push((id, by, false, true));
                }
            }
        }
        for id in flung {
            if let Some(p) = g.players.get_mut(&id) {
                let (a, s) = axis(to);
                p.moves.watch.flung(std::array::from_fn(|k| if k == a { s } else { 0.0 }));
            }
        }
        let push = Pushing { to: Some(to), behind: turns };
        for (id, d, slime, stuck) in moves {
            if slime {
                g.set_speed(id, to);
            }
            if stuck {
                self.piston_moves_entity(g, dim, id, to, d, push);
            } else if d > 0.0 {
                self.piston_moves_entity(g, dim, id, to, d.min(by) + 0.01, push);
                if !p.extending && p.source {
                    self.out_of_the_base(g, dim, pos, id, by, push);
                }
            }
        }
    }

    /// `fixEntityWithinPistonBase`
    fn out_of_the_base(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, id: i32, by: f64, push: Pushing) {
        let Some(v) = g.entity_view(id) else { return };
        let b = Aabb::of_entity(v.pos.0, v.pos.1, v.pos.2, v.width, v.height);
        let p = [pos.x as f64, pos.y as f64, pos.z as f64];
        let block = Aabb { min: p, max: p.map(|v| v + 1.0) };
        if !b.intersects(&block) {
            return;
        }
        let Some(back) = push.to.map(Dir::opposite) else { return };
        let within = Aabb { min: std::array::from_fn(|i| b.min[i].max(block.min[i])), max: std::array::from_fn(|i| b.max[i].min(block.max[i])) };
        let (d, d1) = (way(&block, back, &b) + 0.01, way(&block, back, &within) + 0.01);
        if (d - d1).abs() < 0.01 {
            self.piston_moves_entity(g, dim, id, back, d.min(by) + 0.01, push);
        }
    }

    /// `Entity.move(MoverType.PISTON)`
    fn piston_moves_entity(&self, g: &mut TenantInner, dim: Dimension, id: i32, to: Dir, by: f64, push: Pushing) {
        let now = g.meta.world_age;
        let (a, s) = axis(to);
        // limitPistonMovement
        g.piston_moved.retain(|m| m.1 == now);
        let i = g.piston_moved.iter().position(|m| m.0 == id).unwrap_or_else(|| {
            g.piston_moved.push((id, now, [0.0; 3]));
            g.piston_moved.len() - 1
        });
        let so_far = &mut g.piston_moved[i].2[a];
        let all = (by * s + *so_far).clamp(-0.51, 0.51);
        let step = all - *so_far;
        *so_far = all;
        if step.abs() <= 1.0e-5 {
            return;
        }
        let Some(v) = g.entity_view(id) else { return };
        let b = Aabb::of_entity(v.pos.0, v.pos.1, v.pos.2, v.width, v.height);
        let mut d = [0.0; 3];
        d[a] = step;
        let who = Stance { feet: b.min[1], descending: g.players.get(&id).is_some_and(|p| p.vitals.is_sneaking) };
        let Some(w) = g.world_for(dim) else { return };
        let moved = collide_pushed(w, &b, d, who, push);
        g.shift_entity(id, moved);
        if moved[a] != d[a] {
            g.stop_entity(id, a);
        }
        g.survival_dirty = true;
    }
}

impl TenantInner {
    fn grounded(&self, id: i32) -> bool {
        if let Some(p) = self.players.get(&id) {
            return p.on_ground;
        }
        if let Some(i) = self.mobs.iter().position(|m| m.entity_id == id) {
            return super::cmd_misc::mob_on_ground(self, i);
        }
        if let Some(i) = self.dropped_items.iter().find(|i| i.entity_id == id) {
            return i.vy.abs() < 0.05;
        }
        self.vehicles.iter().find(|v| v.entity_id == id).is_none_or(|v| v.phys.on_ground)
    }

    /// Moves an entity of any kind by so much.
    fn shift_entity(&mut self, id: i32, d: [f64; 3]) {
        macro_rules! at {
            ($l:expr) => {
                if let Some(e) = $l.iter_mut().find(|e| e.entity_id == id) {
                    (e.x, e.y, e.z) = (e.x + d[0], e.y + d[1], e.z + d[2]);
                    return;
                }
            };
        }
        if let Some(p) = self.players.get_mut(&id) {
            (p.x, p.y, p.z) = (p.x + d[0], p.y + d[1], p.z + d[2]);
            return;
        }
        at!(self.mobs);
        at!(self.dropped_items);
        at!(self.vehicles);
        at!(self.primed_tnts);
        at!(self.falling_blocks);
        at!(self.xp_orbs);
        at!(self.generic_entities);
        at!(self.arrows);
    }

    /// The speed of an entity along one axis.
    fn speed_along(&mut self, id: i32, a: usize) -> Option<&mut f64> {
        macro_rules! at {
            ($l:expr) => {
                if let Some(e) = $l.iter_mut().find(|e| e.entity_id == id) {
                    return Some([&mut e.vx, &mut e.vy, &mut e.vz].into_iter().nth(a).expect("an axis"));
                }
            };
        }
        at!(self.mobs);
        at!(self.dropped_items);
        at!(self.vehicles);
        at!(self.primed_tnts);
        at!(self.falling_blocks);
        at!(self.xp_orbs);
        at!(self.arrows);
        None
    }

    /// Slime blocks throw what they hit.
    fn set_speed(&mut self, id: i32, to: Dir) {
        let (a, s) = axis(to);
        if let Some(v) = self.speed_along(id, a) {
            *v = s;
        }
    }

    fn stop_entity(&mut self, id: i32, a: usize) {
        if let Some(v) = self.speed_along(id, a) {
            *v = 0.0;
        }
    }
}

//! Minecarts among others: who pushes them, whom they push or take along, and what rails, blocks and falls do to
//! them. How they roll is in [`super::vehicle`].

use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;
use atomic_world::blocks::comparator_container_signal;
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;

use rustc_hash::FxHashMap;

use super::living::{damage_id, damage_tags, player_fall_damage};
use super::nbt::Tag;
use super::riding::body;
use super::vehicle::{Around, VehicleStep};
use crate::mob::living::push_apart;
use crate::mob_ai::{VehicleEntity, VehicleKind, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};

/// Where everybody was when mobs or vehicles began to tick: a cart only looks closer at those near it.
#[derive(Default)]
pub(crate) struct Crowd {
    mobs: Cells,
    vehicles: Cells,
    /// How many vehicles there were
    count: usize,
}

/// Columns of the world with who is in them: place in the list, id, x and z.
type Cells = FxHashMap<(Dimension, i32, i32), Vec<(usize, i32, f64, f64)>>;

/// Side of a column in blocks.
const CELL: f64 = 8.0;
/// How far a mob may be from where it was, plus half of the widest.
const MOBS_NEAR: f64 = 10.0;
/// The same for vehicles, which are all small and slow.
const VEHICLES_NEAR: f64 = 3.0;

fn cells(l: impl Iterator<Item = (usize, i32, Dimension, f64, f64)>) -> Cells {
    let mut cells = Cells::default();
    for (i, id, dim, x, z) in l {
        let c = |v: f64| (v / CELL).floor() as i32;
        cells.entry((dim, c(x), c(z))).or_default().push((i, id, x, z));
    }
    cells
}

/// Places and ids of those that may touch a box, in the order of the list.
fn near(l: &Cells, dim: Dimension, b: &Aabb, by: f64) -> Vec<(usize, i32)> {
    let mut found = Vec::new();
    if l.is_empty() {
        return found;
    }
    let (lo, hi) = (b.min.map(|v| v - by), b.max.map(|v| v + by));
    let c = |v: f64| (v / CELL).floor() as i32;
    for x in c(lo[0])..=c(hi[0]) {
        for z in c(lo[2])..=c(hi[2]) {
            let there = l.get(&(dim, x, z)).into_iter().flatten();
            let within = there.filter(|e| e.2 > lo[0] && e.2 < hi[0] && e.3 > lo[2] && e.3 < hi[2]);
            found.extend(within.map(|e| (e.0, e.1)));
        }
    }
    found.sort();
    found
}

impl Crowd {
    /// Nobody, if there are no minecarts. Mobs push carts, so they only need the vehicles.
    pub fn new(g: &TenantInner, with_mobs: bool) -> Self {
        let count = g.vehicles.len();
        if !g.vehicles.iter().any(is_cart) {
            return Crowd { count, ..Crowd::default() };
        }
        // There can be thousands of mobs in Worlds where nobody is.
        let mut dims: Vec<Dimension> = Vec::new();
        for v in g.vehicles.iter().filter(|v| with_mobs && is_cart(v)) {
            if !dims.contains(&v.dimension) && g.world_for(v.dimension).is_none_or(|w| w.awake(v.x, v.z)) {
                dims.push(v.dimension);
            }
        }
        let mobs = g.mobs.iter().enumerate().filter(|(_, m)| dims.contains(&m.dimension));
        Crowd {
            mobs: cells(mobs.map(|(i, m)| (i, m.entity_id, m.dimension, m.x, m.z))),
            vehicles: cells(g.vehicles.iter().enumerate().map(|(i, v)| (i, v.entity_id, v.dimension, v.x, v.z))),
            count,
        }
    }

    fn vehicles<'a>(&self, g: &'a TenantInner, dim: Dimension, b: &Aabb) -> impl Iterator<Item = &'a VehicleEntity> {
        near(&self.vehicles, dim, b, VEHICLES_NEAR)
            .into_iter()
            .filter_map(|e| place_from(&g.vehicles, e))
            .map(|i| &g.vehicles[i])
    }

    fn mobs<'a>(&self, g: &'a TenantInner, dim: Dimension, b: &Aabb) -> impl Iterator<Item = &'a WorldMob> {
        near(&self.mobs, dim, b, MOBS_NEAR).into_iter().filter_map(|(i, id)| {
            g.mobs.get(i).filter(|m| m.entity_id == id).or_else(|| crate::mob::index_of(g, id).map(|i| &g.mobs[i]))
        })
    }
}

/// Place of a vehicle in `g.vehicles`, which is in the order of the ids.
pub(crate) fn place(l: &[VehicleEntity], id: i32) -> Option<usize> {
    l.binary_search_by_key(&id, |v| v.entity_id).ok()
}

/// Place of one that was at another before: those in front of it may be gone.
fn place_from(l: &[VehicleEntity], (was, id): (usize, i32)) -> Option<usize> {
    if l.get(was).is_some_and(|v| v.entity_id == id) { Some(was) } else { place(l, id) }
}

impl TenantInner {
    pub(crate) fn vehicle(&self, id: i32) -> Option<&VehicleEntity> {
        place(&self.vehicles, id).map(|i| &self.vehicles[i])
    }

    pub(crate) fn vehicle_mut(&mut self, id: i32) -> Option<&mut VehicleEntity> {
        place(&self.vehicles, id).map(|i| &mut self.vehicles[i])
    }
}

pub(crate) fn is_cart(v: &VehicleEntity) -> bool {
    v.kind != VehicleKind::Boat
}

fn vehicle_box(v: &VehicleEntity) -> Aabb {
    let d = &super::entity_data::VANILLA_ENTITY_TYPES[v.entity_type_id as usize];
    Aabb::of_entity(v.x, v.y, v.z, d.width as f64, d.height as f64)
}

/// `LivingEntity.isPushable`
fn pushable(m: &WorldMob) -> bool {
    m.health > 0.0
        && match m.def().name {
            "bat" | "armor_stand" | "ender_dragon" => false,
            "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" | "camel" => {
                m.rider.is_none()
            }
            _ => true,
        }
}

/// Carts that touch a box, other than the one somebody rides.
pub(crate) fn carts_at(g: &TenantInner, dim: Dimension, b: &Aabb, rides: Option<i32>) -> Vec<i32> {
    g.vehicles.iter().filter(|v| touches(v, dim, b, rides)).map(|v| v.entity_id).collect()
}

fn touches(v: &VehicleEntity, dim: Dimension, b: &Aabb, rides: Option<i32>) -> bool {
    let close = v.x > b.min[0] - 1.0 && v.x < b.max[0] + 1.0 && v.z > b.min[2] - 1.0 && v.z < b.max[2] + 1.0;
    close && v.dimension == dim && is_cart(v) && Some(v.entity_id) != rides && vehicle_box(v).intersects(b)
}

/// The same while a tick goes on, without a look at every cart.
pub(crate) fn carts_near(g: &TenantInner, dim: Dimension, b: &Aabb, rides: Option<i32>) -> Vec<i32> {
    let crowd = &g.riding.crowd;
    if crowd.count != g.vehicles.len() {
        return carts_at(g, dim, b, rides);
    }
    crowd.vehicles(g, dim, b).filter(|v| touches(v, dim, b, rides)).map(|v| v.entity_id).collect()
}

/// `Entity.push(x, 0, z)` of somebody alive.
fn push_living(g: &mut TenantInner, id: i32, x: f64, z: f64) {
    if let Some(p) = g.players.get_mut(&id) {
        p.pushed = [p.pushed[0] + x, p.pushed[1] + z];
    } else if let Some(i) = crate::mob::index_of(g, id) {
        let m = &mut g.mobs[i];
        (m.vx, m.vz) = (m.vx + x, m.vz + z);
        if let Some(a) = &mut m.ai {
            a.impulse = true;
        }
    }
}

/// Players tick after all else, and mobs after the carts that are older than they are: they push those carts now.
pub(crate) fn late_pushes(g: &mut TenantInner) {
    for (by, left) in std::mem::take(&mut g.riding.pushes) {
        let Some(b) = body(g, by) else { continue };
        let player = g.players.contains_key(&by);
        let rides = g.vehicle_of(by);
        for id in carts_near(g, b.dim, &b.bb(), rides).into_iter().filter(|v| player || *v < by).take(left) {
            push_cart(g, id, by);
        }
    }
}

/// How far something at `b` drives a cart at `a` away.
fn drive(a: [f64; 2], b: [f64; 2]) -> Option<(f64, f64)> {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let far = dx * dx + dz * dz;
    if far < 1.0e-4f32 as f64 {
        return None;
    }
    let far = far.sqrt();
    let k = (1.0 / far).min(1.0) * 0.1f32 as f64 * 0.5;
    Some((dx / far * k, dz / far * k))
}

/// `AbstractMinecart.push(entity)`: what touches the cart drives it away.
pub(crate) fn push_cart(g: &mut TenantInner, id: i32, by: i32) {
    if g.riding.passengers(id).contains(&by) {
        return;
    }
    let (Some(a), Some(b)) = (body(g, id), body(g, by)) else { return };
    let Some((x, z)) = drive([a.pos[0], a.pos[2]], [b.pos[0], b.pos[2]]) else { return };
    if g.vehicle(by).is_some_and(is_cart) {
        if let (Some(i), Some(o)) = (place(&g.vehicles, id), place(&g.vehicles, by)) {
            push_other_cart(&mut g.vehicles, i, o, x, z);
        }
        return;
    }
    if let Some(v) = g.vehicle_mut(id) {
        (v.vx, v.vz) = (v.vx - x, v.vz - z);
    }
    push_living(g, by, x / 4.0, z / 4.0);
}

/// `AbstractMinecart.pushOtherMinecart`, by their places in the list
fn push_other_cart(l: &mut [VehicleEntity], i: usize, other: usize, x: f64, z: f64) {
    let state = |v: &VehicleEntity| ([v.x, v.z], [v.vx, v.vz], v.yaw, v.kind == VehicleKind::FurnaceMinecart);
    let (a, b) = (state(&l[i]), state(&l[other]));
    // Carts next to each other on two tracks leave each other alone.
    let d = [b.0[0] - a.0[0], b.0[1] - a.0[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let turn = a.2 * (std::f64::consts::PI / 180.0) as f32;
    let along = (d[0] * crate::mob::cos(turn) as f64 + d[1] * crate::mob::sin(turn) as f64) / len;
    if along.abs() < 0.8f32 as f64 {
        return;
    }
    let (v, w) = (a.1, b.1);
    let (v, w) = match (a.3, b.3) {
        (false, true) => ([v[0] * 0.2 + w[0] - x, v[1] * 0.2 + w[1] - z], w.map(|c| c * 0.95)),
        (true, false) => (v.map(|c| c * 0.95), [w[0] * 0.2 + v[0] + x, w[1] * 0.2 + v[1] + z]),
        _ => {
            let mid = [(v[0] + w[0]) / 2.0, (v[1] + w[1]) / 2.0];
            ([v[0] * 0.2 + mid[0] - x, v[1] * 0.2 + mid[1] - z], [w[0] * 0.2 + mid[0] + x, w[1] * 0.2 + mid[1] + z])
        }
    };
    (l[i].vx, l[i].vz) = (v[0], v[1]);
    (l[other].vx, l[other].vz) = (w[0], w[1]);
}

/// `ServerPlayer.getLastClientMoveIntent`: the keys held, turned the way the player looks.
fn intent(input: u8, yaw: f32) -> [f64; 2] {
    let axis = |plus: u8, minus: u8| (input & plus != 0) as i32 as f64 - (input & minus != 0) as i32 as f64;
    let (x, z) = (axis(4, 8), axis(1, 2));
    if x == 0.0 && z == 0.0 {
        return [0.0; 2];
    }
    let len = (x * x + z * z).sqrt().max(1.0);
    let (x, z) = (x / len, z / len);
    let a = yaw * (std::f64::consts::PI / 180.0) as f32;
    let (s, c) = (crate::mob::sin(a) as f64, crate::mob::cos(a) as f64);
    [x * c - z * s, z * c + x * s]
}

/// What a cart shows to a comparator.
fn load(g: &TenantInner, v: &VehicleEntity) -> Option<u8> {
    let slots = v.container.as_deref()?;
    let unopened = g.extras.get(&v.entity_id).is_some_and(|n| n.get("LootTable").is_some());
    let n = if v.kind == VehicleKind::HopperMinecart { 5 } else { 27 };
    (!unopened).then(|| comparator_container_signal(&slots[..n]))
}

/// `DetectorRailBlock.checkPressed` and `getAnalogOutputSignal`: whether a cart is on the rail, and the signal.
pub(crate) fn on_detector(g: &TenantInner, dim: Dimension, pos: BlockPos) -> (bool, u8) {
    let p = [pos.x as f64, pos.y as f64, pos.z as f64];
    let b = Aabb { min: [p[0] + 0.2, p[1], p[2] + 0.2], max: [p[0] + 0.8, p[1] + 0.8, p[2] + 0.8] };
    let on = carts_at(g, dim, &b, None);
    let there: Vec<&VehicleEntity> = g.vehicles.iter().filter(|v| on.contains(&v.entity_id)).collect();
    let command = there.iter().find(|v| v.kind == VehicleKind::CommandMinecart).map(|v| {
        let n = g.extras.get(&v.entity_id).and_then(|n| n.get("SuccessCount")).and_then(Tag::as_f64).unwrap_or(0.0);
        n.clamp(0.0, 15.0) as u8
    });
    let signal = command.or_else(|| there.iter().find(|v| v.container.is_some()).map(|v| load(g, v).unwrap_or(0)));
    (!there.is_empty(), signal.unwrap_or(0))
}

impl TenantRuntime {
    /// What the cart will meet on its way.
    pub(crate) fn around_cart(&self, g: &TenantInner, id: i32) -> Around {
        let Some(v) = g.vehicle(id) else { return Around::default() };
        // Pushes in a crowd add up to any speed, but no cart moves faster than this. It may first be put onto a slope.
        let [x, z] = [v.vx, v.vz].map(|v| v.clamp(-0.4, 0.4));
        let b = vehicle_box(v).expand_towards([x, v.vy, z]);
        let b = Aabb { min: b.min.map(|c| c - 1.1), max: b.max.map(|c| c + 1.1) };
        let dim = v.dimension;
        let riders = !g.riding.passengers(id).is_empty();
        let apart = |o: i32| !riders || g.root_vehicle(o) != g.root_vehicle(id);
        let mut bodies = Vec::new();
        for m in g.riding.crowd.mobs(g, dim, &b) {
            let bb = super::dispenser::mob_box(m);
            if m.dimension == dim && bb.intersects(&b) && pushable(m) && apart(m.entity_id) {
                bodies.push(bb);
            }
        }
        for p in g.players.values().filter(|p| p.dimension == dim && p.gamemode != 3 && !p.vitals.is_dead) {
            let bb = super::player_move::bb(p);
            if bb.intersects(&b) && apart(p.entity_id) {
                bodies.push(bb);
            }
        }
        let others = g.riding.crowd.vehicles(g, dim, &b).filter(|o| o.entity_id != id);
        bodies.extend(others.map(vehicle_box).filter(|bb| bb.intersects(&b)));
        let driver = v.passenger_eid.and_then(|p| g.players.get(&p));
        Around { bodies, intent: driver.map_or([0.0; 2], |p| intent(p.input, p.yaw)), load: load(g, v) }
    }

    /// What a tick of a cart leads to, apart from its own way.
    pub(crate) fn cart_ticked(&self, g: &mut TenantInner, id: i32, step: &VehicleStep, interner: &SectionInterner) {
        if let Some((far, on)) = step.landed {
            self.cart_landed(g, id, far, on, interner);
        }
        if let Some(powered) = step.activator {
            self.activate_cart(g, id, powered, interner);
        }
        let place = if step.pains.is_empty() { None } else { g.place_of(id) };
        let mut hiss = false;
        for (kind, amount) in &step.pains {
            if g.vehicle(id).is_none() {
                break;
            }
            hiss |= self.hurt_vehicle(g, id, *amount, damage_tags(damage_id(kind)), None, interner) && *kind == "lava";
        }
        if let (true, Some((dim, at))) = (hiss, place) {
            let pitch = 2.0 + g.world_for_mut(dim).rand_f32() * 0.4;
            g.play_sound(dim, (at[0], at[1], at[2]), "entity.generic.burn", 6, 0.4, pitch, None, self.compression());
        }
        self.cart_meets(g, id);
    }

    /// `AbstractMinecart.activateMinecart`
    fn activate_cart(&self, g: &mut TenantInner, id: i32, powered: bool, interner: &SectionInterner) {
        let Some(v) = g.vehicle_mut(id) else { return };
        match v.kind {
            VehicleKind::HopperMinecart => v.enabled = !powered,
            VehicleKind::TntMinecart if powered => self.prime_minecart(g, id),
            VehicleKind::CommandMinecart if powered => self.minecart_commands(g, id, interner),
            VehicleKind::Minecart if powered => {
                if v.phys.hurt_time == 0 {
                    v.phys.hurt_side = !v.phys.hurt_side;
                    v.phys.hurt_time = 10;
                    v.phys.damage = 50.0;
                }
                self.eject_passengers(g, id);
            }
            _ => {}
        }
    }

    /// `Block.fallOn` and `Entity.causeFallDamage`: the cart is fine, those in it are not.
    fn cart_landed(&self, g: &mut TenantInner, id: i32, far: f64, on: BlockPos, interner: &SectionInterner) {
        self.hit_the_ground(g, id, far, on);
        let Some(v) = g.vehicle(id) else { return };
        let (dim, tnt) = (v.dimension, v.kind == VehicleKind::TntMinecart);
        let st = g.world_for_mut(dim).get_block(on);
        let far = match atomic_data::block_def_for_state(st).name {
            "powder_snow" => return,
            n if n.ends_with("_bed") => far * 0.5,
            _ => far,
        };
        for r in g.riding.passengers(id).to_vec() {
            self.rider_falls(g, r, far, st);
        }
        if tnt && far >= 3.0 {
            self.explode_minecart(g, id, (far / 10.0).powi(2), None, interner);
        }
    }

    fn rider_falls(&self, g: &mut TenantInner, id: i32, far: f64, st: u16) {
        if let Some(p) = g.players.get(&id) {
            if !matches!(p.gamemode, 0 | 2) || !g.features().combat {
                return;
            }
            // The distance is halved already.
            let bed = atomic_data::block_def_for_state(st).name.ends_with("_bed");
            let d = player_fall_damage(p, far, if bed { atomic_world::blocks::STONE } else { st });
            if far >= 2.0 {
                self.award_custom(g, id, "fall_one_cm", (far * 100.0).round() as i32);
            }
            if d >= 1.0 && self.damage_player_locked(g, id, d, damage_id("fall"), None) {
                self.player_sound(
                    g,
                    id,
                    if d > 4.0 { "entity.player.big_fall" } else { "entity.player.small_fall" },
                    7,
                    1.0,
                    1.0,
                    true,
                );
            }
        } else if crate::mob::index_of(g, id).is_some() {
            self.mob_fell_with(g, id, far, st);
        }
    }

    /// `OldMinecartBehavior.pushAndPickupEntities`
    fn cart_meets(&self, g: &mut TenantInner, id: i32) {
        let Some(v) = g.vehicle(id) else { return };
        let (dim, bb) = (v.dimension, vehicle_box(v));
        let by = 0.2f32 as f64;
        let area =
            Aabb { min: [bb.min[0] - by, bb.min[1], bb.min[2] - by], max: [bb.max[0] + by, bb.max[1], bb.max[2] + by] };
        let takes = v.kind == VehicleKind::Minecart && v.vx * v.vx + v.vz * v.vz >= 0.01;
        let stands_push = v.kind == VehicleKind::Minecart;
        let at = [v.x, v.y, v.z];
        let mut stands = Vec::new();
        let mut living: Vec<(i32, bool)> = Vec::new();
        if takes || stands_push {
            for m in g.riding.crowd.mobs(g, dim, &area) {
                if m.dimension != dim {
                    continue;
                }
                let b = super::dispenser::mob_box(m);
                if takes && pushable(m) && b.intersects(&area) {
                    living.push((m.entity_id, m.def().name != "iron_golem"));
                }
                // ArmorStand.pushEntities
                let far = (m.x - at[0]).powi(2) + (m.y - at[1]).powi(2) + (m.z - at[2]).powi(2);
                if far <= 0.2 && super::armor_stand::is_stand(m) && b.intersects(&bb) {
                    stands.push(m.entity_id);
                }
            }
        }
        if takes {
            let near = g.players.values().filter(|p| p.dimension == dim && p.gamemode != 3 && !p.vitals.is_dead);
            living.extend(near.filter(|p| super::player_move::bb(p).intersects(&area)).map(|p| (p.entity_id, false)));
        }
        let mut carts = near(&g.riding.crowd.vehicles, dim, &area, VEHICLES_NEAR);
        carts.retain(|e| {
            let v = place_from(&g.vehicles, *e).map(|i| &g.vehicles[i]).filter(|v| v.entity_id != id);
            v.is_some_and(|v| is_cart(v) && vehicle_box(v).intersects(&area))
        });
        for s in stands {
            push_cart(g, id, s);
        }
        for (o, boards) in living {
            if boards && g.riding.passengers(id).is_empty() && g.vehicle_of(o).is_none() {
                self.start_riding(g, o, id, false);
            } else if g.root_vehicle(o) != g.root_vehicle(id) {
                // Entity.push
                let (Some(a), Some(b)) = (body(g, o), body(g, id)) else { continue };
                let Some((x, z)) = push_apart((a.pos[0], a.pos[2]), (b.pos[0], b.pos[2])) else { continue };
                if g.riding.passengers(o).is_empty() {
                    push_living(g, o, -x, -z);
                }
                if let Some(v) = g.vehicle_mut(id).filter(|v| v.passenger_eid.is_none()) {
                    (v.vx, v.vz) = (v.vx + x, v.vz + z);
                }
            }
        }
        // There can be hundreds of them in one place, so this does without the detours of `push_cart`.
        let Some(me) = place(&g.vehicles, id) else { return };
        for o in carts {
            let Some(i) = place_from(&g.vehicles, o) else { continue };
            let (a, b) = (&g.vehicles[i], &g.vehicles[me]);
            if a.passenger_eid.is_some() && g.riding.passengers(o.1).contains(&id) {
                continue;
            }
            if let Some((x, z)) = drive([a.x, a.z], [b.x, b.z]) {
                push_other_cart(&mut g.vehicles, i, me, x, z);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crowd_knows_who_is_near() {
        let dim = Dimension::OVERWORLD;
        let at = [(3, 9.0), (5, 0.5), (8, 500.0), (9, -7.0), (12, -2.0)];
        let l = cells(at.into_iter().enumerate().map(|(i, (id, x))| (i, id, dim, x, 0.5)));
        let b = Aabb { min: [0.0; 3], max: [1.0; 3] };
        assert_eq!(near(&l, dim, &b, 3.0), [(1, 5), (4, 12)]);
        // In the order of the list, whichever columns they are in
        assert_eq!(near(&l, dim, &b, 10.0), [(0, 3), (1, 5), (3, 9), (4, 12)]);
        assert!(near(&l, Dimension::THE_NETHER, &b, 10.0).is_empty());
    }

    #[test]
    fn keys_push_the_way_the_player_looks() {
        let near = |a: [f64; 2], b: [f64; 2]| {
            assert!((a[0] - b[0]).abs() < 1.0e-3 && (a[1] - b[1]).abs() < 1.0e-3, "{a:?} is not {b:?}")
        };
        near(intent(1, 0.0), [0.0, 1.0]);
        near(intent(1, -90.0), [1.0, 0.0]);
        near(intent(2, -90.0), [-1.0, 0.0]);
        near(intent(1 | 4, 0.0), [0.5f64.sqrt(), 0.5f64.sqrt()]);
        near(intent(1 | 2, 0.0), [0.0, 0.0]);
    }
}

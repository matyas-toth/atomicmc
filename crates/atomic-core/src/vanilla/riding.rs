//! Who sits on whom: mounting, dismounting and carrying passengers (`Entity.startRiding`,
//! `positionRider`, `getDismountLocationForPassenger`).

use atomic_world::sculk::Event;
use super::nbt::Tag;
use super::attributes::attr;
use super::player_move::{farthest, new_collision, no_blocks_around, relative, send_teleport, Mount};
use crate::mob_ai::VehicleKind;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::fluids::{self, Fluid};
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, collide_with_step, Aabb};
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{tagged, Dir};
use atomic_world::Dimension;
use rustc_hash::FxHashMap;

/// Passengers by vehicle, first the one at the reins. Entities keep the link to their vehicle.
#[derive(Default)]
pub struct Riding {
    on: FxHashMap<i32, Vec<i32>>,
    /// `boardingCooldown`: game time from which an entity can board again.
    wait: FxHashMap<i32, i64>,
    /// Who pushes minecarts once these have ticked, and how many at most
    pub(crate) pushes: Vec<(i32, usize)>,
    pub(crate) crowd: super::minecart::Crowd,
}

impl Riding {
    pub fn passengers(&self, vehicle: i32) -> &[i32] {
        self.on.get(&vehicle).map_or(&[], Vec::as_slice)
    }
}

/// What riding needs to know about an entity of any kind.
#[derive(Clone, Copy)]
pub(crate) struct Body {
    pub dim: Dimension,
    pub pos: [f64; 3],
    pub yaw: f32,
    /// The yaw of `getMotionDirection`
    travel: f32,
    pub w: f64,
    pub h: f64,
    pub kind: &'static str,
    /// Size compared with the type's normal one.
    scale: f64,
    player: bool,
    pub living: bool,
    /// How far a camel that is getting up or down moves its riders
    lift: [f64; 2],
}

impl Body {
    pub(super) fn bb(&self) -> Aabb {
        Aabb::of_entity(self.pos[0], self.pos[1], self.pos[2], self.w, self.h)
    }
}

pub(crate) fn body(g: &TenantInner, id: i32) -> Option<Body> {
    if let Some(p) = g.players.get(&id) {
        let (w, h, _) = super::player_move::dims(p);
        return Some(Body { dim: p.dimension, pos: [p.x, p.y, p.z], yaw: p.yaw, travel: p.yaw, w, h, kind: "player", scale: 1.0, player: true, living: true, lift: [0.0; 2] });
    }
    if let Some(m) = crate::mob::index_of(g, id).map(|i| &g.mobs[i]) {
        let (w, h, _) = crate::mob::dims(m);
        let d = &super::entity_data::VANILLA_ENTITY_TYPES[m.entity_type_id as usize];
        let scale = if h > 0.0 { h / d.height as f64 } else { 1.0 };
        return Some(Body { dim: m.dimension, pos: [m.x, m.y, m.z], yaw: m.yaw, travel: m.yaw, w, h, kind: d.name, scale, player: false, living: true, lift: [true, false].map(|f| crate::mob::beasts::saddle_lift(m, g.meta.world_age, f, scale)) });
    }
    if let Some(v) = g.vehicle(id) {
        let d = &super::entity_data::VANILLA_ENTITY_TYPES[v.entity_type_id as usize];
        let (w, h) = (d.width as f64, d.height as f64);
        // OldMinecartBehavior.getMotionDirection: a cart lies across its yaw
        let travel = if super::minecart::is_cart(v) { v.yaw + if v.phys.flipped { 270.0 } else { 90.0 } } else { v.yaw };
        return Some(Body { dim: v.dimension, pos: [v.x, v.y, v.z], yaw: v.yaw, travel, w, h, kind: d.name, scale: 1.0, player: false, living: false, lift: [0.0; 2] });
    }
    None
}

/// `Entity.getGravity` of something to ride
pub(super) fn gravity(g: &TenantInner, id: i32) -> f64 {
    match g.mobs.iter().find(|m| m.entity_id == id) {
        Some(m) if m.ext.as_ref().is_some_and(|x| x.no_gravity) => 0.0,
        Some(m) => crate::mob::attribute(m, attr::GRAVITY),
        None => 0.04,
    }
}

fn set_pos(g: &mut TenantInner, id: i32, p: [f64; 3]) {
    if let Some(m) = g.players.get_mut(&id) {
        (m.x, m.y, m.z) = (p[0], p[1], p[2]);
        m.vitals.fall_distance = 0.0;
        // What the client tells about itself is measured from here.
        m.moves.rest_at(p);
    } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
        (m.x, m.y, m.z) = (p[0], p[1], p[2]);
        if let Some(a) = m.ai.as_mut() {
            a.fall_distance = 0.0;
        }
        crate::mob::near::moved(g, id);
    } else if let Some(m) = g.vehicles.iter_mut().find(|m| m.entity_id == id) {
        (m.x, m.y, m.z) = (p[0], p[1], p[2]);
    }
}

fn is_boat(kind: &str) -> bool {
    kind.ends_with("_boat") || kind.ends_with("_raft")
}

/// `EntityAttachment.PASSENGER` points of a type.
fn seats(kind: &str) -> Option<&'static [[f64; 3]]> {
    Some(match kind {
        "cat" => &[[0.0, 0.5125f32 as f64, 0.0]],
        "chicken" => &[[0.0, 0.7, -0.1]],
        "cow" | "mooshroom" => &[[0.0, 1.36875f32 as f64, 0.0]],
        "donkey" | "goat" => &[[0.0, 1.1125f32 as f64, 0.0]],
        "drowned" | "piglin" | "piglin_brute" | "zombie" => &[[0.0, 2.0125f32 as f64, 0.0]],
        "elder_guardian" => &[[0.0, 2.350625f32 as f64, 0.0]],
        "enderman" => &[[0.0, 2.80625f32 as f64, 0.0]],
        "endermite" | "silverfish" => &[[0.0, 0.2375f32 as f64, 0.0]],
        "ender_dragon" => &[[0.0, 3.0f32 as f64, 0.0]],
        "evoker" | "illusioner" | "pillager" | "vindicator" | "zombified_piglin" => &[[0.0, 2.0f32 as f64, 0.0]],
        "fox" => &[[0.0, 0.6375, -0.25]],
        "frog" => &[[0.0, 0.375, -0.25]],
        "ghast" => &[[0.0, 4.0625f32 as f64, 0.0]],
        "happy_ghast" => &[[0.0, 4.0, 1.7], [-1.7, 4.0, 0.0], [0.0, 4.0, -1.7], [1.7, 4.0, 0.0]],
        "guardian" => &[[0.0, 0.975f32 as f64, 0.0]],
        "hoglin" | "zoglin" => &[[0.0, 1.49375f32 as f64, 0.0]],
        "horse" => &[[0.0, 1.44375f32 as f64, 0.0]],
        "husk" => &[[0.0, 2.075f32 as f64, 0.0]],
        "llama" | "trader_llama" => &[[0.0, 1.37, -0.3]],
        "mule" => &[[0.0, 1.2125f32 as f64, 0.0]],
        "ocelot" => &[[0.0, 0.6375f32 as f64, 0.0]],
        "parrot" => &[[0.0, 0.4625f32 as f64, 0.0]],
        "phantom" => &[[0.0, 0.3375f32 as f64, 0.0]],
        "pig" => &[[0.0, 0.86875f32 as f64, 0.0]],
        "ravager" => &[[0.0, 2.2625, -0.0625]],
        "sheep" => &[[0.0, 1.2375f32 as f64, 0.0]],
        "skeleton_horse" | "zombie_horse" => &[[0.0, 1.31875f32 as f64, 0.0]],
        "sniffer" => &[[0.0, 2.09375f32 as f64, 0.0]],
        "spider" => &[[0.0, 0.765f32 as f64, 0.0]],
        "turtle" => &[[0.0, 0.55625, -0.25]],
        "vex" => &[[0.0, 0.7375f32 as f64, 0.0]],
        "warden" => &[[0.0, 3.15f32 as f64, 0.0]],
        "witch" => &[[0.0, 2.2625f32 as f64, 0.0]],
        "wolf" => &[[0.0, 0.81875, -0.0625]],
        "zombie_villager" => &[[0.0, 2.125f32 as f64, 0.0]],
        k if k == "minecart" || k.ends_with("_minecart") => &[[0.0, 0.1875f32 as f64, 0.0]],
        _ => return None,
    })
}

/// `EntityAttachments.getAverage(PASSENGER)`: where saddles and armor fall off.
pub(crate) fn seat_middle(m: &crate::mob_ai::WorldMob) -> [f64; 3] {
    let (_, h, _) = crate::mob::dims(m);
    let t = &super::entity_data::VANILLA_ENTITY_TYPES[m.entity_type_id as usize];
    let k = h / t.height as f64;
    match seats(t.name) {
        Some(l) => [0, 1, 2].map(|i| l.iter().map(|s| s[i]).sum::<f64>() / l.len() as f64 * k),
        None => [0.0, h, 0.0],
    }
}

/// `EntityAttachment.VEHICLE`: how far above its feet something sits.
fn seat_height(kind: &str) -> f64 {
    let off: f32 = match kind {
        "player" => return 0.6,
        "allay" | "vex" => 0.04,
        "bogged" | "drowned" | "husk" | "piglin" | "piglin_brute" | "skeleton" | "stray" | "zombie" | "zombie_villager" | "zombified_piglin" => -0.7,
        "evoker" | "illusioner" | "pillager" | "vindicator" => -0.6,
        "ghast" | "happy_ghast" => 0.5,
        "giant" => -3.75,
        "phantom" => -0.125,
        "wither_skeleton" => -0.875,
        _ => 0.0,
    };
    -off as f64
}

/// `Vec3.yRot(-yaw)`
fn turn(v: [f64; 3], yaw: f32) -> [f64; 3] {
    let a = -yaw * (std::f32::consts::PI / 180.0);
    let (s, c) = (a.sin() as f64, a.cos() as f64);
    [v[0] * c + v[2] * s, v[1], v[2] * c - v[0] * s]
}

/// `getPassengerAttachmentPoint`
fn seat(v: &Body, rider: &Body, index: usize, count: usize) -> [f64; 3] {
    let animal = !rider.player
        && atomic_data::entity_id_by_name(rider.kind).and_then(atomic_data::entity_def).is_some_and(|d| d.category == atomic_data::MobCategory::Creature);
    if is_boat(v.kind) {
        let mut x = if v.kind.contains("_chest_") { 0.15f32 } else { 0.0 };
        if count > 1 {
            x = if index == 0 { 0.2 } else { -0.6 };
            if animal {
                x += 0.2;
            }
        }
        let y = if v.kind.ends_with("_raft") { v.h as f32 * 0.888_888_9 } else { v.h as f32 / 3.0 };
        return turn([0.0, y as f64, x as f64], v.yaw);
    }
    if v.kind == "camel" {
        let mut f = 0.5f32;
        if count > 1 {
            if index > 0 {
                f = -0.7;
            }
            if animal {
                f += 0.2;
            }
        }
        return turn([0.0, v.h - (0.375 * v.scale) + v.lift[(index > 0) as usize], f as f64 * v.scale], v.yaw);
    }
    if v.kind.ends_with("minecart") && matches!(rider.kind, "villager" | "wandering_trader") {
        return [0.0; 3];
    }
    match seats(v.kind) {
        Some(l) => turn(l[index.min(l.len() - 1)].map(|c| c * v.scale), v.yaw),
        None => [0.0, v.h, 0.0],
    }
}

// ---------------------------------------------------------------------------------------------
// Getting off
// ---------------------------------------------------------------------------------------------

fn climbable(st: u16) -> bool {
    tagged(st, "climbable") || atomic_data::block_def_for_state(st).name.ends_with("trapdoor") && atomic_data::block_state::get_property(st, "open") == Some("true")
}

/// `getBlockFloorHeight`
fn floor_height(w: &TenantWorld, p: BlockPos, skip_ladders: bool) -> Option<f64> {
    let top = |p: BlockPos| {
        let st = w.get_block(p);
        if skip_ladders && climbable(st) {
            return None;
        }
        atomic_data::collision_boxes(st).iter().map(|b| b[4]).reduce(f64::max)
    };
    match top(p) {
        Some(h) => Some(h),
        None => top(BlockPos::new(p.x, p.y - 1, p.z)).filter(|h| *h >= 1.0).map(|h| h - 1.0),
    }
    .filter(|h| *h < 1.0)
}

fn fits(w: &TenantWorld, at: [f64; 3], width: f64, height: f64) -> bool {
    let b = Aabb::of_entity(at[0], at[1], at[2], width, height);
    !block_collisions(w, &b).iter().any(|c| c.intersects(&b))
}

/// `getCollisionHorizontalEscapeVector`
fn escape(vehicle: f64, passenger: f64, yaw: f32) -> (f64, f64) {
    let d = (vehicle + passenger + 1.0e-5f32 as f64) / 2.0;
    let a = yaw * (std::f32::consts::PI / 180.0);
    let (x, z) = (-crate::mob::sin(a), crate::mob::cos(a));
    let m = x.abs().max(z.abs());
    (x as f64 * d / m as f64, z as f64 * d / m as f64)
}

/// `DismountHelper.offsetsForDirection`
fn offsets(d: Dir) -> [(i32, i32); 8] {
    let (dx, _, dz) = d.offset();
    let (cx, cz) = (-dz, dx);
    let (ox, oz) = (-dx, -dz);
    [(cx, cz), (-cx, -cz), (ox + cx, oz + cz), (ox - cx, oz - cz), (dx + cx, dz + cz), (dx - cx, dz - cz), (ox, oz), (dx, dz)]
}

/// `getMotionDirection`
fn heading(yaw: f32) -> Dir {
    match ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) {
        0 => Dir::South,
        1 => Dir::West,
        2 => Dir::North,
        _ => Dir::East,
    }
}

/// Heights a rider can have when getting off (`getDismountPoses`): standing, crouching, swimming.
fn poses(r: &Body) -> &'static [(i32, f64)] {
    if r.player {
        &[(0, 1.8), (5, 1.5), (3, 0.6)]
    } else {
        &[(0, 0.0)]
    }
}

/// `getDismountLocationForPassenger`: where and in which pose.
fn landing(w: &TenantWorld, v: &Body, r: &Body) -> ([f64; 3], i32) {
    let top = ([v.pos[0], v.pos[1] + v.h, v.pos[2]], 0);
    let tall = |h: f64| if h == 0.0 { r.h } else { h };
    let feet = BlockPos::new(v.pos[0].floor() as i32, v.pos[1].floor() as i32, v.pos[2].floor() as i32);
    if is_boat(v.kind) {
        let (x, z) = escape(v.w * std::f32::consts::SQRT_2 as f64, r.w, r.yaw);
        let (x, z) = (v.pos[0] + x, v.pos[2] + z);
        let p = BlockPos::new(x.floor() as i32, (v.pos[1] + v.h).floor() as i32, z.floor() as i32);
        let below = BlockPos::new(p.x, p.y - 1, p.z);
        if Fluid::of(w.get_block(below)).kind != fluids::WATER {
            let spots: Vec<[f64; 3]> = [p, below].iter().filter_map(|q| Some([x, q.y as f64 + floor_height(w, *q, false)?, z])).collect();
            for (pose, h) in poses(r) {
                if let Some(s) = spots.iter().find(|s| fits(w, **s, r.w, tall(*h))) {
                    return (*s, *pose);
                }
            }
        }
        return top;
    }
    if v.kind == "pig" || v.kind.ends_with("minecart") {
        let cart = v.kind != "pig";
        for (pose, h) in poses(r) {
            let ups: &[i32] = match (cart, *pose) {
                (false, _) => &[0],
                (true, 0) => &[0, 1, -1],
                (true, 5) => &[0, 1, -1],
                _ => &[0, 1],
            };
            for up in ups {
                for (dx, dz) in offsets(heading(v.travel)) {
                    let q = BlockPos::new(feet.x + dx, feet.y + up, feet.z + dz);
                    let Some(f) = floor_height(w, q, cart) else { continue };
                    let s = [q.x as f64 + 0.5, q.y as f64 + f, q.z as f64 + 0.5];
                    if fits(w, s, r.w.min(1.0), tall(*h)) {
                        return (s, *pose);
                    }
                }
            }
        }
        return top;
    }
    if v.kind == "strider" {
        let mut seen: Vec<BlockPos> = Vec::new();
        for a in [0.0, -22.5, 22.5, -45.0, 45.0] {
            let (x, z) = escape(v.w, r.w, r.yaw + a);
            let (mut y, low) = (v.pos[1] + v.h, v.pos[1] - 0.5);
            let mut q = BlockPos::new((v.pos[0] + x).floor() as i32, y.floor() as i32, (v.pos[2] + z).floor() as i32);
            while y > low {
                if !seen.contains(&q) {
                    seen.push(q);
                }
                q.y -= 1;
                y -= 1.0;
            }
        }
        for q in seen {
            if Fluid::of(w.get_block(q)).kind == fluids::LAVA {
                continue;
            }
            let Some(f) = floor_height(w, q, false) else { continue };
            let s = [q.x as f64 + 0.5, q.y as f64 + f, q.z as f64 + 0.5];
            for (pose, h) in poses(r) {
                if fits(w, s, r.w, tall(*h)) {
                    return (s, *pose);
                }
            }
        }
        return top;
    }
    if matches!(v.kind, "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" | "camel") {
        for side in [90.0, -90.0] {
            let (x, z) = escape(v.w, r.w, v.yaw + side);
            let (x, z) = (v.pos[0] + x, v.pos[2] + z);
            for (pose, h) in poses(r) {
                let limit = v.pos[1] + v.h + 0.75;
                let mut q = BlockPos::new(x.floor() as i32, v.pos[1].floor() as i32, z.floor() as i32);
                loop {
                    let f = floor_height(w, q, false);
                    if f.is_some_and(|f| q.y as f64 + f > limit) {
                        break;
                    }
                    if let Some(f) = f {
                        let s = [x, q.y as f64 + f, z];
                        if fits(w, s, r.w, tall(*h)) {
                            return (s, *pose);
                        }
                    }
                    q.y += 1;
                    if q.y as f64 >= limit {
                        break;
                    }
                }
            }
        }
        return (v.pos, 0);
    }
    top
}

impl TenantInner {
    /// The entity somebody rides.
    pub fn vehicle_of(&self, id: i32) -> Option<i32> {
        match self.players.get(&id) {
            Some(p) => p.riding_vehicle,
            None => self.mob(id).and_then(|m| m.vehicle),
        }
    }

    pub fn root_vehicle(&self, mut id: i32) -> i32 {
        while let Some(v) = self.vehicle_of(id) {
            id = v;
        }
        id
    }

    fn set_link(&mut self, rider: i32, vehicle: Option<i32>) {
        if let Some(p) = self.players.get_mut(&rider) {
            p.riding_vehicle = vehicle;
            p.moves.watch.forget();
        } else if let Some(m) = self.mobs.iter_mut().find(|m| m.entity_id == rider) {
            m.vehicle = vehicle;
        }
    }

    /// Keep the shortcut to the first passenger current.
    pub(super) fn set_first(&mut self, vehicle: i32) {
        let first = self.riding.passengers(vehicle).first().copied();
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.entity_id == vehicle) {
            v.passenger_eid = first;
        } else if let Some(m) = self.mobs.iter_mut().find(|m| m.entity_id == vehicle) {
            m.rider = first;
        }
    }

    /// The player steering an entity (`getControllingPassenger`).
    pub fn driver(&self, vehicle: i32) -> Option<i32> {
        let first = *self.riding.passengers(vehicle).first()?;
        let p = self.players.get(&first)?;
        let holds = |n: &str| {
            [p.inventory.hotbar_slot(p.held_slot), p.inventory.slots[45]].iter().any(|s| !s.is_empty() && atomic_protocol::items::item_name(s.item_id) == n)
        };
        let Some(m) = self.mobs.iter().find(|m| m.entity_id == vehicle) else {
            return self.vehicles.iter().any(|v| v.entity_id == vehicle && v.kind == VehicleKind::Boat).then_some(first);
        };
        let steers = match m.def().name {
            "pig" => m.saddled() && holds("carrot_on_a_stick"),
            "strider" => m.saddled() && holds("warped_fungus_on_a_stick"),
            "happy_ghast" => !m.worn(6).is_empty() && !crate::mob::ghasts::waits(m),
            "llama" | "trader_llama" => false,
            "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "camel" => m.saddled(),
            _ => false,
        };
        steers.then_some(first)
    }
}

impl TenantRuntime {
    /// `PlayerRideableJumping.handleStartJump`: the client jumps by itself, the server only shows it.
    pub(crate) fn rides_jump(&self, g: &mut TenantInner, eid: i32, power: i32) {
        let Some(v) = g.vehicle_of(eid).filter(|v| power > 0 && g.driver(*v) == Some(eid)) else { return };
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == v) else { return };
        let (name, dim, now) = (g.mobs[i].def().name, g.mobs[i].dimension, g.meta.world_age.max(0) as u64);
        let interner = self.interner.clone();
        let mut c = crate::mob::Cx { rt: self, g, interner: &interner, id: v, i, dim, now };
        match name {
            "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" => {
                c.mm().keep_mut().rears = 20;
                let s = if name == "skeleton_horse" { "entity.skeleton_horse.jump" } else { "entity.horse.jump" };
                c.sound(s, 0.4, 1.0);
            }
            "camel" if !crate::mob::beasts::refuses(&c) => crate::mob::beasts::dash(&mut c),
            _ => {}
        }
    }

    /// `Entity.startRiding`
    pub(crate) fn start_riding(&self, g: &mut TenantInner, rider: i32, vehicle: i32, force: bool) -> bool {
        let (Some(r), Some(v)) = (body(g, rider), body(g, vehicle)) else { return false };
        if rider == vehicle || r.dim != v.dim || g.vehicle_of(rider) == Some(vehicle) || g.root_vehicle(vehicle) == rider {
            return false;
        }
        let n = g.riding.passengers(vehicle).len();
        let in_fluid = |up: f64, kind: u8| {
            let p = BlockPos::new(v.pos[0].floor() as i32, (v.pos[1] + up).floor() as i32, v.pos[2].floor() as i32);
            g.world_for(v.dim).is_some_and(|w| Fluid::of(w.get_block(p)).kind == kind)
        };
        let room = if is_boat(v.kind) {
            n < if v.kind.contains("_chest_") { 1 } else { 2 } && !in_fluid(v.h, fluids::WATER)
        } else {
            match v.kind {
                "camel" => n <= 2,
                "happy_ghast" => n < 4,
                "strider" => n == 0 && !in_fluid(1.0, fluids::LAVA),
                _ => n == 0,
            }
        };
        let sneaking = g.players.get(&rider).is_some_and(|p| p.vitals.is_sneaking);
        let waits = g.riding.wait.get(&rider).is_some_and(|t| *t > g.meta.world_age);
        if !force && (sneaking || waits || !room) {
            return false;
        }
        if g.vehicle_of(rider).is_some() {
            self.stop_riding(g, rider);
        }
        let first_is_player = g.riding.passengers(vehicle).first().is_some_and(|f| g.players.contains_key(f));
        let l = g.riding.on.entry(vehicle).or_default();
        if r.player && !first_is_player {
            l.insert(0, rider);
        } else {
            l.push(rider);
        }
        g.set_link(rider, Some(vehicle));
        g.set_first(vehicle);
        self.seat_rider(g, vehicle, rider);
        g.entity_event(Event::EntityMount, vehicle, rider);
        let comp = self.compression();
        if let Some(p) = g.players.get_mut(&rider) {
            p.pose = 0;
            let at = [p.x, p.y, p.z];
            send_teleport(p, at, (0.0, 0.0), relative::X_ROT | relative::Y_ROT, comp);
        }
        self.send_effects_of(g, vehicle, rider, true);
        self.ghast_ridden(g, vehicle, true);
        self.tell_passengers(g, vehicle, None);
        let players: Vec<i32> = g.riding.passengers(vehicle).iter().copied().filter(|p| g.players.contains_key(p)).collect();
        players.into_iter().for_each(|p| self.criterion(g, p, "started_riding", &|_, _, _| true));
        true
    }

    fn tell_passengers(&self, g: &TenantInner, vehicle: i32, also: Option<i32>) {
        let pkt = encode_set_passengers(vehicle, g.riding.passengers(vehicle), self.compression());
        if let Some(p) = also.and_then(|a| g.players.get(&a)) {
            if !p.tracked.contains(&vehicle) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        g.to_watchers(vehicle, pkt);
    }

    /// Riders are shown the effects of the living thing below them.
    fn send_effects_of(&self, g: &TenantInner, vehicle: i32, rider: i32, add: bool) {
        use crate::combat::EffectSyncEvent as E;
        let (Some(p), Some(m)) = (g.players.get(&rider), g.mobs.iter().find(|m| m.entity_id == vehicle)) else { return };
        for e in m.ext.iter().flat_map(|x| x.effects.list.iter()) {
            let ev = if add { E::Add(*e) } else { E::Remove { effect_id: e.effect_id } };
            let _ = p.tx.try_send(ev.packet(vehicle, self.compression()));
        }
    }

    /// `positionRider`
    fn seat_rider(&self, g: &mut TenantInner, vehicle: i32, rider: i32) {
        let (Some(v), Some(r)) = (body(g, vehicle), body(g, rider)) else { return };
        let l = g.riding.passengers(vehicle);
        let i = l.iter().position(|p| *p == rider).unwrap_or(0);
        let s = seat(&v, &r, i, l.len());
        let up = seat_height(r.kind) * r.scale;
        set_pos(g, rider, [v.pos[0] + s[0], v.pos[1] + s[1] - up, v.pos[2] + s[2]]);
    }

    /// Let go of the vehicle without going anywhere (`removeVehicle`).
    pub(crate) fn leave_vehicle(&self, g: &mut TenantInner, rider: i32) -> Option<i32> {
        let vehicle = g.vehicle_of(rider)?;
        if let Some(l) = g.riding.on.get_mut(&vehicle) {
            l.retain(|r| *r != rider);
            if l.is_empty() {
                g.riding.on.remove(&vehicle);
            }
        }
        g.set_link(rider, None);
        g.set_first(vehicle);
        if !g.players.contains_key(&rider) {
            g.riding.wait.insert(rider, g.meta.world_age + 60);
        }
        self.send_effects_of(g, vehicle, rider, false);
        self.ghast_ridden(g, vehicle, false);
        self.tell_passengers(g, vehicle, Some(rider));
        g.entity_event(Event::EntityDismount, vehicle, rider);
        Some(vehicle)
    }

    /// `LivingEntity.stopRiding`: get off next to the vehicle.
    pub(crate) fn stop_riding(&self, g: &mut TenantInner, rider: i32) {
        let old = g.vehicle_of(rider).and_then(|v| body(g, v));
        if self.leave_vehicle(g, rider).is_none() {
            return;
        }
        let Some(r) = body(g, rider).filter(|r| r.living) else { return };
        let (at, pose) = match (old, g.world_for(r.dim)) {
            (Some(v), Some(w)) => {
                let under = w.get_block(BlockPos::new(v.pos[0].floor() as i32, v.pos[1].floor() as i32, v.pos[2].floor() as i32));
                if tagged(under, "portals") {
                    ([r.pos[0], r.pos[1].max(v.pos[1]), r.pos[2]], 0)
                } else {
                    landing(w, &v, &r)
                }
            }
            _ => (r.pos, 0),
        };
        let comp = self.compression();
        match g.players.get_mut(&rider) {
            Some(p) => {
                p.pose = pose as u8;
                p.vitals.fall_distance = 0.0;
                let rel = relative::X_ROT | relative::Y_ROT | relative::DELTA;
                send_teleport(p, at, (0.0, 0.0), rel, comp);
            }
            None => set_pos(g, rider, at),
        }
    }

    /// What `ConversionType.SINGLE` does with the first passenger of `old` and with what `old` rides:
    /// both go on with `new`, which has taken its place.
    pub(crate) fn hand_over_riding(&self, g: &mut TenantInner, old: i32, new: i32) {
        if let Some(r) = g.riding.passengers(old).first().copied() {
            self.stop_riding(g, r);
            g.riding.wait.remove(&r);
            self.start_riding(g, r, new, false);
        }
        if let Some(v) = g.vehicle_of(old) {
            self.stop_riding(g, old);
            self.start_riding(g, new, v, false);
        }
    }

    pub(crate) fn eject_passengers(&self, g: &mut TenantInner, vehicle: i32) {
        for r in g.riding.passengers(vehicle).to_vec().into_iter().rev() {
            self.stop_riding(g, r);
        }
    }

    /// After a vehicle has ticked: its passengers tick and are put back in their seats.
    pub(crate) fn tick_passengers(&self, g: &mut TenantInner, vehicle: i32, now: u64, interner: &SectionInterner) {
        if g.riding.on.is_empty() {
            return;
        }
        for r in g.riding.passengers(vehicle).to_vec() {
            if g.players.contains_key(&r) {
                // Player.rideTick
                let off = g.players.get(&r).is_some_and(|p| p.vitals.is_sneaking);
                if off {
                    self.stop_riding(g, r);
                    continue;
                }
            } else if let Some(i) = g.mobs.iter().position(|m| m.entity_id == r) {
                let m = &mut g.mobs[i];
                (m.vx, m.vy, m.vz) = (0.0, 0.0, 0.0);
                self.tick_mob(g, i, now, interner);
            }
            if g.vehicle_of(r) == Some(vehicle) {
                self.seat_rider(g, vehicle, r);
            }
            self.tick_passengers(g, r, now, interner);
        }
    }

    /// Passengers of vehicles that are gone, and passengers that are gone.
    pub(crate) fn tidy_riding(&self, g: &mut TenantInner) {
        if g.riding.on.is_empty() {
            return;
        }
        let now = g.meta.world_age;
        g.riding.wait.retain(|_, t| *t > now);
        let all: Vec<(i32, Vec<i32>)> = g.riding.on.iter().map(|(v, l)| (*v, l.clone())).collect();
        for (v, l) in all {
            let there = body(g, v);
            for r in &l {
                match (there, body(g, *r)) {
                    (Some(b), Some(o)) if b.dim == o.dim => {}
                    (_, Some(_)) => self.stop_riding(g, *r),
                    _ => {
                        if let Some(l) = g.riding.on.get_mut(&v) {
                            l.retain(|x| x != r);
                        }
                        g.set_first(v);
                        self.tell_passengers(g, v, None);
                    }
                }
            }
            if g.riding.passengers(v).is_empty() {
                g.riding.on.remove(&v);
            }
        }
    }

    /// `AbstractBoat.tick`: mobs that touch a boat with a free seat get in.
    pub(crate) fn board_boat(&self, g: &mut TenantInner, boat: i32) {
        let Some(b) = body(g, boat) else { return };
        if g.riding.passengers(boat).first().is_some_and(|p| g.players.contains_key(p)) {
            return;
        }
        let bb = b.bb();
        let area = Aabb { min: [bb.min[0] - 0.2, bb.min[1] - 0.01, bb.min[2] - 0.2], max: [bb.max[0] + 0.2, bb.max[1] - 0.01, bb.max[2] + 0.2] };
        let near: Vec<i32> = g
            .mobs
            .iter()
            .filter(|m| m.dimension == b.dim && m.vehicle.is_none() && m.health > 0.0)
            .filter(|m| (m.x - b.pos[0]).abs() < 8.0 && (m.z - b.pos[2]).abs() < 8.0)
            .filter(|m| {
                use atomic_data::MobCategory::*;
                let d = m.def();
                !matches!(d.category, WaterCreature | WaterAmbient | UndergroundWater) && !matches!(d.name, "armor_stand" | "creaking")
            })
            .filter(|m| crate::mob::dims(m).0 < b.w && super::dispenser::mob_box(m).intersects(&area))
            .map(|m| m.entity_id)
            .collect();
        for m in near {
            self.start_riding(g, m, boat, false);
        }
    }

    /// `ServerGamePacketListenerImpl.handleMoveVehicle`
    pub fn handle_move_vehicle(&self, eid: i32, to: [f64; 3], yaw: f32, pitch: f32) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get(&eid) else { return };
        if !to.iter().all(|v| v.is_finite()) || !yaw.is_finite() || !pitch.is_finite() {
            self.disconnect_player(p, &Text::tr("multiplayer.disconnect.invalid_vehicle_movement", vec![]));
            return;
        }
        if p.moves.is_awaiting() || p.vitals.is_dead {
            return;
        }
        let root = g.root_vehicle(eid);
        if root == eid || g.driver(root) != Some(eid) {
            return;
        }
        let Some(v) = body(g, root) else { return };
        let (step, grounded) = match g.mobs.iter().find(|m| m.entity_id == root) {
            Some(m) => (crate::mob::attribute(m, attr::STEP_HEIGHT), m.ai.as_ref().is_some_and(|a| a.on_ground)),
            None => (0.0, false),
        };
        let floats = !g.settings.allow_flight && v.kind != "happy_ghast" && gravity(g, root) > 0.0;
        let Some(p) = g.players.get_mut(&eid) else { return };
        let [x, y, z] = [to[0].clamp(-3.0e7, 3.0e7), to[1].clamp(-2.0e7, 2.0e7), to[2].clamp(-3.0e7, 3.0e7)];
        let to = [x, y, z];
        let mut mount = p.moves.mount.filter(|m| m.id == root).unwrap_or(Mount::at(root, v.pos));
        let far = farthest(to, mount.first_good, v.pos, mount.last_good);
        let n = p.moves.count(far <= 0.0);
        let name = p.username.clone();
        let comp = self.compression();
        let back = |g: &mut TenantInner| {
            if let Some(p) = g.players.get_mut(&eid) {
                p.moves.watch.told();
                let _ = p.tx.try_send(encode_move_vehicle_cb(v.pos[0], v.pos[1], v.pos[2], v.yaw, 0.0, comp));
            }
        };
        let kind = v.kind;
        // Twice as far as somebody on foot
        if far > (20.0 * n).powi(2) {
            let [x, y, z] = [0, 1, 2].map(|i| to[i] - mount.first_good[i]);
            tracing::warn!(instance = self.whereabouts(), "{kind} (vehicle of {name}) moved too quickly! {x},{y},{z}");
            return back(g);
        }
        let delta = [0, 1, 2].map(|i| to[i] - mount.last_good[i]);
        let (old, new) = (v.bb(), Aabb::of_entity(x, y, z, v.w, v.h));
        let Some(w) = g.world_for(v.dim) else { return };
        let moved = if delta == [0.0; 3] { delta } else { collide_with_step(w, &old, delta, grounded, step, false) };
        let after = [0, 1, 2].map(|i| v.pos[i] + moved[i]);
        let off = (x - after[0]).powi(2) + (z - after[2]).powi(2);
        if off > 0.0625 {
            tracing::warn!(instance = self.whereabouts(), "{kind} (vehicle of {name}) moved wrongly! {}", off.sqrt());
            return back(g);
        }
        if (after != to || new != old) && new_collision(w, &old, &new, false) {
            return back(g);
        }
        if let Some(safe) = self.believes_ride(g, eid, root, to, &new) {
            set_pos(g, root, safe);
            for r in g.riding.passengers(root).to_vec() {
                self.seat_rider(g, root, r);
            }
            if let Some(p) = g.players.get_mut(&eid) {
                p.moves.mount = Some(Mount::at(root, safe));
                let _ = p.tx.try_send(encode_move_vehicle_cb(safe[0], safe[1], safe[2], v.yaw, 0.0, comp));
            }
            return;
        }
        let Some(w) = g.world_for(v.dim) else { return };
        mount.last_good = to;
        mount.floating = floats && !mount.held && delta[1] >= -0.03125 && no_blocks_around(w, &new);
        if delta[1] != 0.0 {
            mount.held = delta[1] < 0.0 && moved[1] != delta[1];
        }
        let cells: Vec<(i32, BlockPos, BlockPos)> = g
            .riding
            .passengers(root)
            .iter()
            .filter_map(|r| {
                let p = g.players.get(r)?;
                let cell = |x: f64, y: f64, z: f64| BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
                Some((*r, cell(p.x, p.y, p.z), cell(p.x + x - v.pos[0], p.y + y - v.pos[1], p.z + z - v.pos[2])))
            })
            .collect();
        for &(r, from, to) in &cells {
            let may = self.may_move(g, r, from, to);
            // A plugin may have taken somebody off, or put it all elsewhere.
            if g.driver(root) != Some(eid) || body(g, root).is_none_or(|b| b.pos != v.pos || b.dim != v.dim) {
                return;
            }
            if !may {
                return back(g);
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.moves.mount = Some(mount);
            if delta.iter().map(|d| d * d).sum::<f64>() > 1.0e-5f32 as f64 {
                p.last_action = std::time::Instant::now();
            }
        }
        if let Some(b) = g.vehicles.iter_mut().find(|b| b.entity_id == root) {
            (b.x, b.y, b.z, b.yaw, b.pitch) = (x, y, z, yaw, pitch);
        } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == root) {
            (m.x, m.y, m.z, m.yaw) = (x, y, z, yaw);
            if let Some(a) = m.ai.as_mut() {
                (a.pitch, a.head_yaw, a.body_yaw) = (pitch, yaw, yaw);
                a.fall_distance = 0.0;
                let d = [x - v.pos[0], y - v.pos[1], z - v.pos[2]];
                let (interner, now) = (self.interner.clone(), g.meta.world_age.max(0) as u64);
                if let Some(i) = crate::mob::index_of(g, root) {
                    let mut c = crate::mob::Cx { rt: self, g, interner: &interner, id: root, i, dim: v.dim, now };
                    crate::mob::living::ridden(&mut c, d);
                }
            }
        }
        for r in g.riding.passengers(root).to_vec() {
            self.seat_rider(g, root, r);
        }
        for (r, from, to) in cells {
            self.player_moved(g, r, from, to);
        }
    }
}

/// `Passengers` and `RootVehicle` tags
pub fn passenger_tags(t: Option<&Tag>) -> Vec<super::nbt::Compound> {
    match t {
        Some(Tag::List(l)) => l.iter().filter_map(Tag::as_compound).cloned().collect(),
        _ => Vec::new(),
    }
}

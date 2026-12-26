//! Movement of players: checking what clients send (`ServerGamePacketListenerImpl.handleMovePlayer`),
//! teleports and their confirmation, falling, footsteps and what blocks do to someone inside them.

use atomic_world::sculk::Event;
use super::contact;
use super::living::damage_id;
use crate::combat::effect_id;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_data::state_bits;
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::physics::{block_collisions, collide_with_step, fluid_push, Aabb};
use atomic_world::vredstone::tagged;
use atomic_world::overlay::TenantWorld;
use atomic_world::{blocks, ChunkPos, Dimension};

/// What the server remembers about a player's movement.
#[derive(Debug, Clone, Copy)]
pub struct Moves {
    /// Position at the start of the tick and the last accepted one.
    first_good: [f64; 3],
    last_good: [f64; 3],
    /// Where plugins last heard of the player, and whether it was put there.
    heard: [f64; 3],
    heard_rot: (f32, f32),
    just_teleported: bool,
    /// Movement packets this tick and how many are allowed.
    packets: i32,
    allowed: i32,
    last_tick: i64,
    /// Teleport the client has not confirmed; its movement does not count until then.
    awaiting: Option<[f64; 3]>,
    teleport_id: i32,
    /// `moveDist` / `nextStep`
    dist: f32,
    next_step: f32,
    /// Hovering without permission, and for how long.
    floating: bool,
    floating_ticks: u16,
    /// Position when blocks last acted on the player.
    old: [f64; 3],
    in_powder_snow: bool,
    pub frozen: i32,
    /// `remainingFireTicks` below zero: how long fire takes to catch.
    fire_delay: i32,
    /// The block walked in and the boots, for their enchantments, and the soul speed that works.
    pub cell: Option<BlockPos>,
    pub boots: atomic_protocol::items::ItemStack,
    pub soul: u8,
    pub swimming: bool,
    /// `startAutoSpinAttack`: how long it still spins, and with what.
    pub spin: Option<(u8, atomic_protocol::items::ItemStack)>,
    /// What hit the player and still sticks out of it.
    pub stuck: super::living::Stuck,
}

impl Moves {
    /// `getKnownMovement`: how far the client moved this tick.
    pub fn known(&self, at: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|k| at[k] - self.first_good[k])
    }

    /// Carried here by a vehicle: what comes next is measured from this place.
    pub fn rest_at(&mut self, p: [f64; 3]) {
        (self.first_good, self.last_good, self.old) = (p, p, p);
    }

    pub fn is_awaiting(&self) -> bool {
        self.awaiting.is_some()
    }

    pub fn at(p: [f64; 3]) -> Self {
        Moves {
            first_good: p,
            last_good: p,
            heard: p,
            heard_rot: (0.0, 0.0),
            just_teleported: false,
            packets: 0,
            allowed: 1,
            last_tick: 0,
            awaiting: None,
            teleport_id: 0,
            dist: 0.0,
            next_step: 1.0,
            floating: false,
            floating_ticks: 0,
            old: p,
            in_powder_snow: false,
            frozen: 0,
            fire_delay: -20,
            cell: None,
            boots: atomic_protocol::items::ItemStack::EMPTY,
            soul: 0,
            swimming: false,
            spin: None,
            stuck: Default::default(),
        }
    }

    /// State of someone who has just died, keeping the teleport count.
    pub fn fresh(&self) -> Self {
        Moves { teleport_id: self.teleport_id, ..Moves::at(self.last_good) }
    }
}

/// `Relative` bits of a teleport.
pub mod relative {
    pub const X: u32 = 1;
    pub const Y: u32 = 2;
    pub const Z: u32 = 4;
    pub const Y_ROT: u32 = 8;
    pub const X_ROT: u32 = 16;
    pub const DELTA_X: u32 = 32;
    pub const DELTA_Y: u32 = 64;
    pub const DELTA_Z: u32 = 128;
    /// With `ROTATE_DELTA`
    pub const DELTA: u32 = 480;
}

/// Width, height and eye height of a player.
pub fn dims(p: &ConnectedPlayer) -> (f64, f64, f64) {
    let (w, h, e) = match p.pose {
        _ if p.sleep.bed.is_some() => (0.2f32, 0.2f32, 0.2f32),
        1 | 3 | 4 => (0.6, 0.6, 0.4),
        5 => (0.6, 1.5, 1.27),
        _ => (0.6, 1.8, 1.62),
    };
    let s = if p.attributes.is_empty() { 1.0 } else { super::living::player_attribute(p, "scale") as f32 };
    ((w * s) as f64, (h * s) as f64, (e * s) as f64)
}

pub fn bb(p: &ConnectedPlayer) -> Aabb {
    let (w, h, _) = dims(p);
    Aabb::of_entity(p.x, p.y, p.z, w, h)
}

/// `Entity.getOnPos(offset)`: the block carrying an entity.
pub(crate) fn on_pos(w: &TenantWorld, b: &Aabb, at: [f64; 3], on_ground: bool, off: f64) -> BlockPos {
    let y = (at[1] - off).floor() as i32;
    let centre = BlockPos::new(at[0].floor() as i32, y, at[2].floor() as i32);
    if !on_ground {
        return centre;
    }
    // findSupportingBlock
    let feet = Aabb { min: [b.min[0], at[1] - 1.0e-6, b.min[2]], max: [b.max[0], at[1], b.max[2]] };
    let mut best: Option<(f64, BlockPos)> = None;
    for x in feet.min[0].floor() as i32..=feet.max[0].floor() as i32 {
        for z in feet.min[2].floor() as i32..=feet.max[2].floor() as i32 {
            for y in [(at[1] - 1.0e-6).floor() as i32 - 1, (at[1] - 1.0e-6).floor() as i32] {
                let q = BlockPos::new(x, y, z);
                let hit = atomic_data::collision_boxes(w.get_block(q)).iter().any(|s| {
                    let (x, y, z) = (x as f64, y as f64, z as f64);
                    Aabb { min: [x + s[0], y + s[1], z + s[2]], max: [x + s[3], y + s[4], z + s[5]] }.intersects(&feet)
                });
                if hit {
                    let c = [x as f64 + 0.5 - at[0], y as f64 + 0.5 - at[1], z as f64 + 0.5 - at[2]];
                    let d = c.iter().map(|v| v * v).sum();
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, q));
                    }
                }
            }
        }
    }
    let Some((_, q)) = best else { return centre };
    if off <= 1.0e-5 {
        return q;
    }
    let st = w.get_block(q);
    let tall = off <= 0.5 && tagged(st, "fences") || tagged(st, "walls") || tagged(st, "fence_gates");
    if tall {
        q
    } else {
        BlockPos::new(q.x, y, q.z)
    }
}

fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

/// `hasNewCollision`: blocks in the way that were not touched before.
fn new_collision(w: &TenantWorld, old: &Aabb, new: &Aabb) -> bool {
    block_collisions(w, &new.deflate(1.0e-7)).iter().any(|s| !s.intersects(&old.deflate(1.0e-7)))
}

/// `Player.maybeBackOffFromEdge` for someone sneaking.
fn back_off(w: &TenantWorld, b: &Aabb, d: [f64; 3], step: f64) -> [f64; 3] {
    let falls = |x: f64, z: f64| {
        let q = Aabb {
            min: [b.min[0] + 1.0e-7 + x, b.min[1] - step - 1.0e-7, b.min[2] + 1.0e-7 + z],
            max: [b.max[0] - 1.0e-7 + x, b.min[1], b.max[2] - 1.0e-7 + z],
        };
        block_collisions(w, &q).is_empty()
    };
    let shorten = |v: f64| if v.abs() <= 0.05 { 0.0 } else { v - 0.05f64.copysign(v) };
    let (mut x, mut z) = (d[0], d[2]);
    while x != 0.0 && falls(x, 0.0) {
        x = shorten(x);
    }
    while z != 0.0 && falls(0.0, z) {
        z = shorten(z);
    }
    while x != 0.0 && z != 0.0 && falls(x, z) {
        (x, z) = (shorten(x), shorten(z));
    }
    [x, d[1], z]
}

fn now_ticks() -> i64 {
    crate::tenant::lag_compensation_tick()
}

/// Position update a client must confirm (`internalTeleport`). `to` is relative where `rel` says so.
pub fn send_teleport(p: &mut ConnectedPlayer, to: [f64; 3], rot: (f32, f32), rel: u32, comp: Option<usize>) {
    let pkt = teleport_packet(p, to, rot, rel, comp);
    let _ = p.tx.try_send(pkt);
}

pub fn teleport_packet(p: &mut ConnectedPlayer, to: [f64; 3], rot: (f32, f32), rel: u32, comp: Option<usize>) -> bytes::Bytes {
    let base = [p.x, p.y, p.z];
    let pick = |i: usize, bit: u32| if rel & bit != 0 { base[i] + to[i] } else { to[i] };
    (p.x, p.y, p.z) = (pick(0, relative::X), pick(1, relative::Y), pick(2, relative::Z));
    p.yaw = if rel & relative::Y_ROT != 0 { p.yaw + rot.0 } else { rot.0 };
    p.pitch = (if rel & relative::X_ROT != 0 { p.pitch + rot.1 } else { rot.1 }).clamp(-90.0, 90.0);
    let at = [p.x, p.y, p.z];
    let m = &mut p.moves;
    m.teleport_id = if m.teleport_id == i32::MAX - 1 { 0 } else { m.teleport_id + 1 };
    m.awaiting = Some(at);
    (m.first_good, m.last_good, m.old) = (at, at, at);
    (m.heard, m.heard_rot, m.just_teleported) = (at, (p.yaw, p.pitch), true);
    let id = m.teleport_id;
    build_packet(play_cb::PLAYER_POSITION, comp, |w| {
        w.write_varint(id);
        to.iter().for_each(|v| w.write_f64(*v));
        (0..3).for_each(|_| w.write_f64(0.0));
        w.write_f32(rot.0);
        w.write_f32(rot.1);
        w.write_i32(rel as i32);
    })
}

impl TenantRuntime {
    /// `handleAcceptTeleportPacket`
    pub fn handle_accept_teleport(&self, eid: i32, id: i32) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get_mut(&eid) else { return };
        if id != p.moves.teleport_id {
            return;
        }
        match p.moves.awaiting.take() {
            Some(at) => {
                (p.x, p.y, p.z) = (at[0], at[1], at[2]);
                p.moves.last_good = at;
            }
            None => self.disconnect_player(p, &Text::tr("multiplayer.disconnect.invalid_player_movement", vec![])),
        }
    }

    pub(crate) fn disconnect_player(&self, p: &ConnectedPlayer, reason: &Text) {
        let _ = p.tx.try_send(build_packet(play_cb::DISCONNECT, self.compression(), |w| reason.write_nbt(w)));
        p.tx.close();
    }

    /// `handleMovePlayer`; false when the player stays where it was.
    pub(crate) fn move_player(&self, g: &mut TenantInner, eid: i32, to: [Option<f64>; 3], rot: Option<(f32, f32)>, on_ground: bool) -> bool {
        let comp = self.compression();
        let normal = g.tick_rate.runs_normally();
        let unchecked = |g: &TenantInner, n: &str| super::gamerules::GameRules::index_of(n).is_some_and(|i| g.gamerules.get_bool(i));
        let (free, free_gliding) = (unchecked(g, "disablePlayerMovementCheck"), unchecked(g, "disableElytraMovementCheck"));
        let Some(p) = g.players.get_mut(&eid) else { return false };
        let finite = to.iter().flatten().all(|v| v.is_finite()) && rot.is_none_or(|r| r.0.is_finite() && r.1.is_finite());
        if !finite {
            self.disconnect_player(p, &Text::tr("multiplayer.disconnect.invalid_player_movement", vec![]));
            return false;
        }
        let (yaw, pitch) = rot.map_or((p.yaw, p.pitch), |(y, x)| (crate::mob::wrap_degrees(y), crate::mob::wrap_degrees(x).clamp(-90.0, 90.0)));
        if p.moves.awaiting.is_some() || p.riding_vehicle.is_some() {
            p.moves.allowed = 20;
            (p.yaw, p.pitch) = (yaw, pitch);
            return false;
        }
        let from = [p.x, p.y, p.z];
        let d = [
            to[0].unwrap_or(p.x).clamp(-3.0e7, 3.0e7),
            to[1].unwrap_or(p.y).clamp(-2.0e7, 2.0e7),
            to[2].unwrap_or(p.z).clamp(-3.0e7, 3.0e7),
        ];
        let d2 = |a: [f64; 3]| (0..3).map(|i| (d[i] - a[i]).powi(2)).sum::<f64>();
        let far = d2(p.moves.first_good).max(d2(from) - 1.0).max(d2(p.moves.last_good) - 1.0);
        if normal {
            let m = &mut p.moves;
            m.packets += 1;
            let now = now_ticks();
            m.allowed = (m.allowed + (now - m.last_tick).clamp(0, 1000) as i32).max(1);
            m.last_tick = now;
            let n = if m.packets > m.allowed.max(5) { 1 } else { m.packets };
            if rot.is_none() && far <= 0.0 {
                m.allowed = 20;
            } else {
                m.allowed -= 1;
            }
            // Walking and flying speed both come to one block per tick here.
            let limit = (if p.is_gliding { 300.0 } else { 100.0f64 }).max((10.0 * n as f64).powi(2));
            if !free && !(p.is_gliding && free_gliding) && far > limit {
                let (at, r) = (from, (p.yaw, p.pitch));
                send_teleport(p, at, r, 0, comp);
                return false;
            }
        }
        let spectator = p.gamemode == 3;
        let delta = [0, 1, 2].map(|i| d[i] - p.moves.last_good[i]);
        let (was_grounded, sneaking, flying) = (p.on_ground, p.vitals.is_sneaking, p.flying);
        let mut jumped = false;
        if was_grounded && !on_ground && delta[1] > 0.0 {
            // jumpFromGround
            jumped = true;
            let e = if p.vitals.is_sprinting { 0.2 } else { 0.05 };
            if p.gamemode == 0 || p.gamemode == 2 {
                p.vitals.add_exhaustion(e);
            }
        }
        let step = super::living::player_attribute(p, "step_height");
        let old_box = bb(p);
        let (dim, gliding, creative) = (p.dimension, p.is_gliding, p.gamemode == 1);
        let fall = p.vitals.fall_distance as f64;
        let w = g.world_for_mut(dim);
        let moved = if spectator {
            delta
        } else {
            let mut mv = delta;
            if !flying && mv[1] <= 0.0 && sneaking && (was_grounded || fall < step) {
                mv = back_off(w, &old_box, mv, step);
            }
            if mv == [0.0; 3] {
                mv
            } else {
                collide_with_step(w, &old_box, mv, was_grounded, step)
            }
        };
        let after = [0, 1, 2].map(|i| from[i] + moved[i]);
        let collided = after != d;
        let wrong = (d[0] - after[0]).powi(2) + (d[2] - after[2]).powi(2) > 0.0625 && !creative && !spectator;
        let new_box = old_box.moved([d[0] - from[0], d[1] - from[1], d[2] - from[2]]);
        let allowed = spectator || !wrong && !((collided || new_box != old_box) && new_collision(w, &old_box, &new_box));
        self.player_steps(g, eid, moved, after, on_ground);
        let Some(p) = g.players.get_mut(&eid) else { return false };
        if !allowed {
            send_teleport(p, from, (yaw, pitch), 0, comp);
            p.on_ground = on_ground;
            self.player_fell(g, eid, 0.0, on_ground);
            return false;
        }
        // Paper hands PlayerMoveEvents the place it told of last, and gives up the first movement
        // after a teleport that does not start there.
        let m = &mut p.moves;
        let turned = (m.heard_rot.0 - yaw).abs() + (m.heard_rot.1 - pitch).abs();
        if ((0..3).map(|i| (m.heard[i] - d[i]).powi(2)).sum::<f64>() > 1.0 / 256.0 || turned > 10.0) && !p.vitals.is_dead {
            let same = m.heard == from && m.heard_rot == (p.yaw, p.pitch);
            (m.heard, m.heard_rot) = (d, (yaw, pitch));
            if !same && std::mem::take(&mut m.just_teleported) {
                return false;
            }
        }
        (p.x, p.y, p.z, p.yaw, p.pitch) = (d[0], d[1], d[2], yaw, pitch);
        p.on_ground = on_ground;
        let dy = d[1] - from[1];
        p.moves.floating = !was_grounded
            && dy >= -0.03125
            && !matches!(p.gamemode, 1 | 3)
            && !gliding
            && !p.vitals.effects.has(effect_id::LEVITATION);
        self.player_fell(g, eid, dy, on_ground);
        let Some(p) = g.players.get_mut(&eid) else { return true };
        if delta[1] > 0.0 {
            p.vitals.fall_distance = 0.0;
        }
        p.moves.last_good = d;
        if jumped {
            self.award_custom(g, eid, "jump", 1);
        }
        self.moved(g, eid, [d[0] - from[0], dy, d[2] - from[2]]);
        true
    }

    /// Whether a player touches water, and whether its eyes are in it.
    pub(crate) fn water_contact(&self, g: &TenantInner, eid: i32) -> (bool, bool) {
        let Some(p) = g.players.get(&eid) else { return (false, false) };
        let Some(w) = g.world_for(p.dimension) else { return (false, false) };
        let touching = fluid_push(w, &bb(p), &mut [0.0; 3], true, 0.0, false, true).touching;
        let eye = p.y + dims(p).2;
        let q = BlockPos::new(p.x.floor() as i32, eye.floor() as i32, p.z.floor() as i32);
        let st = w.get_block(q);
        let eyes = state_bits::fluid_kind(st) == 1 && {
            let full = state_bits::fluid_kind(w.get_block(BlockPos::new(q.x, q.y + 1, q.z))) == 1;
            let h = if full { 1.0 } else { state_bits::fluid_amount(st) as f64 / 9.0 };
            q.y as f64 + h > eye
        };
        (touching, eyes)
    }

    /// `updateSwimming`, `updatePlayerPose` and `checkAutoSpinAttack`
    pub(crate) fn tick_pose(&self, g: &mut TenantInner, eid: i32, in_water: bool, under: bool) {
        self.spins(g, eid);
        let Some(p) = g.players.get(&eid).filter(|p| !p.vitals.is_dead) else { return };
        let rides = p.riding_vehicle.is_some();
        let Some(w) = g.world_for(p.dimension) else { return };
        let feet = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        let swims = p.vitals.is_sprinting && !p.flying && !rides && if p.moves.swimming { in_water } else { under && state_bits::fluid_kind(w.get_block(feet)) == 1 };
        let want = if p.sleep.bed.is_some() {
            2
        } else if swims {
            3
        } else if p.is_gliding {
            1
        } else if p.moves.spin.is_some() {
            4
        } else if p.vitals.is_sneaking && !p.flying {
            5
        } else {
            0
        };
        let scale = if p.attributes.is_empty() { 1.0 } else { super::living::player_attribute(p, "scale") };
        let fits = |pose: u8| {
            let (width, h) = match pose {
                2 => (0.2f32, 0.2f32),
                1 | 3 | 4 => (0.6, 0.6),
                5 => (0.6, 1.5),
                _ => (0.6, 1.8),
            };
            let b = Aabb::of_entity(p.x, p.y, p.z, width as f64 * scale, h as f64 * scale).deflate(1.0e-7);
            !atomic_world::physics::block_collisions(w, &b).iter().any(|o| o.intersects(&b))
        };
        let pose = if p.gamemode == 3 || rides || fits(want) {
            Some(want).filter(|_| p.gamemode == 3 || fits(3))
        } else if !fits(3) {
            None
        } else if fits(5) {
            Some(5)
        } else {
            Some(3)
        };
        if let Some(p) = g.players.get_mut(&eid) {
            p.moves.swimming = swims;
            p.pose = pose.unwrap_or(p.pose);
        }
    }

    /// A riptide carries its player into the first living thing in the way.
    fn spins(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let Some((left, _)) = &mut p.moves.spin else { return };
        *left -= 1;
        let (over, b, dim) = (*left == 0, bb(p), p.dimension);
        let hit = g
            .mobs
            .iter()
            .filter(|m| m.dimension == dim && m.health > 0.0 && super::dispenser::mob_box(m).intersects(&b))
            .map(|m| m.entity_id)
            .chain(g.players.values().filter(|o| o.entity_id != eid && o.dimension == dim && o.gamemode != 3 && !o.vitals.is_dead && bb(o).intersects(&b)).map(|o| o.entity_id))
            .next();
        if let Some(t) = hit {
            let interner = self.interner.clone();
            self.attack(g, eid, t, &interner);
        }
        if let Some(p) = g.players.get_mut(&eid).filter(|_| over || hit.is_some()) {
            p.moves.spin = None;
        }
    }

    /// `Entity.checkFallDamage` with `Block.fallOn`.
    fn player_fell(&self, g: &mut TenantInner, eid: i32, dy: f64, on_ground: bool) {
        let (water, _) = self.water_contact(g, eid);
        let Some(p) = g.players.get_mut(&eid) else { return };
        if water {
            p.vitals.fall_distance = 0.0;
        } else if dy < 0.0 && !(p.flying || p.vitals.effects.has(effect_id::SLOW_FALLING) || p.vitals.effects.has(effect_id::LEVITATION)) {
            p.vitals.fall_distance -= dy as f32;
        }
        if p.is_gliding {
            if on_ground {
                p.is_gliding = false;
            } else if dy > -0.5 {
                p.vitals.fall_distance = p.vitals.fall_distance.min(1.0);
            }
        }
        if !on_ground {
            return;
        }
        let fall = p.vitals.fall_distance;
        self.landed(g, eid);
        let Some(p) = g.players.get(&eid) else { return };
        if fall >= 2.0 && matches!(p.gamemode, 0 | 2) {
            self.award_custom(g, eid, "fall_one_cm", (fall as f64 * 100.0).round() as i32);
        }
        let Some(p) = g.players.get(&eid) else { return };
        if fall > 0.0 && p.gamemode != 3 {
            let (dim, at, b) = (p.dimension, [p.x, p.y, p.z], bb(p));
            let w = g.world_for_mut(dim);
            let on = on_pos(w, &b, at, true, 0.2f32 as f64);
            let st = w.get_block(on);
            self.hit_the_ground(g, eid, fall as f64, on);
            let p = &g.players[&eid];
            let power = (fall as f64 + 1.0e-6 - super::living::player_attribute(p, "safe_fall_distance")).floor().max(0.0);
            if power > 0.0 && !blocks::is_air(st) {
                let n = (150.0 * (0.2f32 as f64 + power / 15.0).min(2.5)) as i32;
                self.block_particles(g, dim, at, st, n, 0.15);
            }
            let dmg = if matches!(p.gamemode, 0 | 2) { super::living::player_fall_damage(p, fall as f64, st) } else { 0.0 };
            if dmg >= 1.0 && self.damage_player_locked(g, eid, dmg, damage_id("fall"), None) {
                self.player_sound(g, eid, if dmg > 4.0 { "entity.player.big_fall" } else { "entity.player.small_fall" }, 7, 1.0, 1.0, true);
                let below = BlockPos::new(at[0].floor() as i32, (at[1] - 0.2f32 as f64).floor() as i32, at[2].floor() as i32);
                let st = g.world_for_mut(dim).get_block(below);
                if !blocks::is_air(st) {
                    let s = atomic_data::sound_type(st);
                    self.player_sound(g, eid, s.fall, 7, s.volume * 0.5, s.pitch * 0.75, true);
                }
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.vitals.fall_distance = 0.0;
        }
    }

    /// `ServerLevel.sendParticles` of block fragments.
    pub(crate) fn block_particles(&self, g: &TenantInner, dim: Dimension, at: [f64; 3], st: u16, count: i32, speed: f32) {
        self.particles(g, dim, ("block", Some(st as i32)), at, count, [0.0; 3], speed);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn send_particles(&self, g: &TenantInner, dim: Dimension, kind: &str, at: [f64; 3], count: i32, delta: [f32; 3], speed: f32) {
        self.particles(g, dim, (kind, None), at, count, delta, speed);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn particles(&self, g: &TenantInner, dim: Dimension, kind: (&str, Option<i32>), at: [f64; 3], count: i32, delta: [f32; 3], speed: f32) {
        let id = super::cmd_admin::particle_id(kind.0).unwrap_or(0);
        let pkt = build_packet(play_cb::LEVEL_PARTICLES, self.compression(), |w| {
            w.write_bool(false);
            w.write_bool(false);
            at.iter().for_each(|v| w.write_f64(*v));
            delta.iter().for_each(|v| w.write_f32(*v));
            w.write_f32(speed);
            w.write_i32(count);
            w.write_varint(id);
            if let Some(o) = kind.1 {
                w.write_varint(o);
            }
        });
        for p in g.players.values().filter(|p| p.dimension == dim) {
            let c = [p.x.floor() + 0.5, p.y.floor() + 0.5, p.z.floor() + 0.5];
            if (0..3).map(|i| (c[i] - at[i]).powi(2)).sum::<f64>() < 1024.0 {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }

    /// `applyMovementEmissionAndPlaySound`: footsteps and swimming, heard by everyone else.
    fn player_steps(&self, g: &mut TenantInner, eid: i32, moved: [f64; 3], at: [f64; 3], on_ground: bool) {
        let Some(p) = g.players.get(&eid) else { return };
        if p.flying || p.gamemode == 3 || p.on_ground && p.vitals.is_sneaking {
            return;
        }
        let (dim, grounded, swimming, sneaking) = (p.dimension, on_ground, p.pose == 3, p.vitals.is_sneaking);
        let b = bb(p).moved([at[0] - p.x, at[1] - p.y, at[2] - p.z]);
        let Some(w) = g.world_for(dim) else { return };
        let below = on_pos(w, &b, at, grounded, 1.0e-5);
        let st = w.get_block(below);
        let climbs = tagged(st, "climbable") || name_of(st) == "powder_snow";
        let (full, flat) = (
            ((moved[0] * moved[0] + moved[1] * moved[1] + moved[2] * moved[2]).sqrt() * 0.6f32 as f64) as f32,
            ((moved[0] * moved[0] + moved[2] * moved[2]).sqrt() * 0.6f32 as f64) as f32,
        );
        let water = fluid_push(w, &b, &mut [0.0; 3], true, 0.0, false, true).touching;
        let legacy = on_pos(w, &b, at, grounded, 0.2f32 as f64);
        let above = BlockPos::new(legacy.x, legacy.y + 1, legacy.z);
        let (lst, ast) = (w.get_block(legacy), w.get_block(above));
        let Some(p) = g.players.get_mut(&eid) else { return };
        let next = p.moves.dist + if climbs { full } else { flat };
        p.moves.dist = next;
        if p.moves.dist <= p.moves.next_step || blocks::is_air(st) {
            return;
        }
        let walks = (grounded || climbs || sneaking && moved[1] == 0.0) && !swimming;
        if !walks && !water {
            return;
        }
        p.moves.next_step = p.moves.dist.trunc() + 1.0;
        g.game_event(dim, if walks { Event::Step } else { Event::Swim }, at, eid, if walks { st } else { 0 });
        let speed = ((moved[0] * moved[0] + moved[2] * moved[2]) * 0.2f32 as f64 + moved[1] * moved[1]).sqrt() as f32 * 0.35;
        let play = |name: &str, vol: f32, pitch: f32| {
            g.play_sound(dim, (at[0], at[1], at[2]), name, 7, vol, pitch, Some(eid), self.compression())
        };
        let muffled = |st: u16| {
            let s = atomic_data::sound_type(st);
            (s.step, s.volume * 0.05, s.pitch * 0.8)
        };
        if !walks || water {
            play("entity.player.swim", speed.min(1.0), 1.0);
            if walks && !blocks::is_air(lst) {
                let (n, v, p) = muffled(lst);
                play(n, v, p);
            }
            return;
        }
        if blocks::is_air(lst) {
            return;
        }
        let normal = |st: u16| {
            let s = atomic_data::sound_type(st);
            (s.step, s.volume * 0.15, s.pitch)
        };
        if tagged(ast, "combination_step_sound_blocks") {
            let ((n, v, p), (n2, v2, p2)) = (normal(ast), muffled(lst));
            play(n, v, p);
            play(n2, v2, p2);
        } else {
            let (n, v, p) = normal(if tagged(ast, "inside_step_sound_blocks") { ast } else { lst });
            play(n, v, p);
        }
    }

    /// `ServerGamePacketListenerImpl.tick` and the block part of `LivingEntity.aiStep`, once per tick.
    pub(crate) fn tick_player_moves(&self, g: &mut TenantInner) {
        let may_fly = g.settings.allow_flight;
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let Some(p) = g.players.get_mut(&eid) else { continue };
            let at = [p.x, p.y, p.z];
            (p.moves.first_good, p.moves.last_good, p.moves.packets) = (at, at, 0);
            if !may_fly && p.moves.floating && p.sleep.bed.is_none() && p.riding_vehicle.is_none() && !p.vitals.is_dead {
                let (b, dim) = (bb(p), p.dimension);
                let near = g.world_for(dim).is_some_and(|w| {
                    let q = Aabb { min: [b.min[0] - 0.0625, b.min[1] - 0.55, b.min[2] - 0.0625], max: [b.max[0] + 0.0625, b.max[1] + 0.0625, b.max[2] + 0.0625] };
                    let r = |lo: f64, hi: f64| lo.floor() as i32..=hi.floor() as i32;
                    r(q.min[0], q.max[0]).any(|x| {
                        r(q.min[1], q.max[1]).any(|y| r(q.min[2], q.max[2]).any(|z| !blocks::is_air(w.get_block(BlockPos::new(x, y, z)))))
                    })
                });
                let Some(p) = g.players.get_mut(&eid) else { continue };
                p.moves.floating_ticks = if near { 0 } else { p.moves.floating_ticks + 1 };
                if p.moves.floating_ticks > 80 {
                    self.disconnect_player(p, &Text::tr("multiplayer.disconnect.flying", vec![]));
                    continue;
                }
            } else {
                p.moves.floating_ticks = 0;
            }
            self.player_in_blocks(g, eid);
        }
    }

    /// `applyEffectsFromBlocks` and freezing.
    fn player_in_blocks(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let at = [p.x, p.y, p.z];
        let old = std::mem::replace(&mut p.moves.old, at);
        if p.riding_vehicle.is_some() {
            self.rode(g, eid, [at[0] - old[0], at[1] - old[1], at[2] - old[2]]);
        }
        let Some(p) = g.players.get_mut(&eid) else { return };
        if p.gamemode == 3 || p.vitals.is_dead || p.client_wait > 0 {
            return;
        }
        p.moves.stuck.tick();
        self.player_walks(g, eid);
        let Some(p) = g.players.get_mut(&eid) else { return };
        let (dim, b, sneaking, on_ground) = (p.dimension, bb(p), p.vitals.is_sneaking, p.on_ground);
        let worn = [5, 6, 7, 8].iter().any(|i| {
            let n = atomic_protocol::items::item_name(p.inventory.slots[*i].item_id);
            !p.inventory.slots[*i].is_empty() && n.starts_with("leather_")
        });
        let was_burning = p.vitals.fire_ticks > 0;
        let raining = g.raining;
        let w = g.world_for_mut(dim);
        let hot_floor = on_ground && !sneaking && name_of(w.get_block(on_pos(w, &b, at, true, 0.2f32 as f64))) == "magma_block";
        // Blocks passed on the way, at most a few per tick.
        let d = [0, 1, 2].map(|i| at[i] - old[i]);
        let len = d.iter().map(|v| v * v).sum::<f64>().sqrt();
        let steps = if len > 10.0 { 0 } else { (len / 0.5).ceil() as i32 };
        let mut cells: Vec<BlockPos> = Vec::new();
        for s in (0..=steps).rev() {
            let k = if steps == 0 { 0.0 } else { s as f64 / steps as f64 };
            let q = b.moved([-d[0] * k, -d[1] * k, -d[2] * k]).deflate(1.0e-5);
            let r = |i: usize| q.min[i].floor() as i32..=q.max[i].floor() as i32;
            for (x, y, z) in r(0).flat_map(|x| r(1).flat_map(move |y| r(2).map(move |z| (x, y, z)))) {
                let c = BlockPos::new(x, y, z);
                if !cells.contains(&c) {
                    cells.push(c);
                }
            }
        }
        let on = on_pos(w, &b, at, true, 0.2f32 as f64);
        let mut touched: Vec<(BlockPos, u16, bool)> = Vec::new();
        if on_ground && contact::touchy(w.get_block(on)) & contact::STEP != 0 {
            touched.push((on, w.get_block(on), true));
        }
        touched.extend(cells.iter().map(|c| (*c, w.get_block(*c), false)).filter(|c| contact::touchy(c.1) & contact::INSIDE != 0));
        for (q, st, step) in touched {
            if step {
                self.stands_on(g, eid, q, st);
            } else {
                self.is_inside(g, eid, q, st);
            }
        }
        let w = g.world_for_mut(dim);
        let mut hits: Vec<(f32, &str)> = Vec::new();
        let (mut snow, mut fire, mut lava, mut douse, mut wither, mut slow) = (false, 0, false, false, false, false);
        for c in cells {
            let st = w.get_block(c);
            if blocks::is_air(st) {
                continue;
            }
            match name_of(st) {
                "cobweb" => slow = true,
                "sweet_berry_bush" => {
                    slow = true;
                    if prop(st, "age") != Some("0") && (d[0].abs() >= 0.003f32 as f64 || d[2].abs() >= 0.003f32 as f64) {
                        hits.push((1.0, "sweet_berry_bush"));
                    }
                }
                "powder_snow" => {
                    snow = true;
                    douse = true;
                    slow = true;
                }
                "cactus" => hits.push((1.0, "cactus")),
                "fire" => {
                    fire += 1;
                    hits.push((1.0, "in_fire"));
                }
                "soul_fire" => {
                    fire += 1;
                    hits.push((2.0, "in_fire"));
                }
                "campfire" if prop(st, "lit") == Some("true") => hits.push((1.0, "campfire")),
                "soul_campfire" if prop(st, "lit") == Some("true") => hits.push((2.0, "campfire")),
                "wither_rose" => wither = true,
                "lava_cauldron" => lava = true,
                "bubble_column" => slow = true,
                _ => {}
            }
            match state_bits::fluid_kind(st) {
                2 if c.y as f64 + state_bits::fluid_amount(st) as f64 / 9.0 > b.min[1] => lava = true,
                1 if c.y as f64 + state_bits::fluid_amount(st) as f64 / 9.0 > b.min[1] => douse = true,
                _ => {}
            }
        }
        if raining && dim == Dimension::Overworld {
            let feet = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            douse |= atomic_world::behavior::raining_at(w, feet) || atomic_world::behavior::raining_at(w, BlockPos::new(feet.x, b.max[1].floor() as i32, feet.z));
        }
        let catch = 1 + (w.rand_f32() * 2.0) as i32;
        let tick = p_tick(g, eid);
        let burn = |p: &ConnectedPlayer, t: i32| (t as f64 * super::living::player_attribute(p, "burning_time")).ceil() as u16;
        let Some(p) = g.players.get_mut(&eid) else { return };
        if slow {
            p.vitals.fall_distance = 0.0;
        }
        p.moves.in_powder_snow = snow;
        let can_freeze = !worn;
        if snow && can_freeze {
            p.moves.frozen = (p.moves.frozen + 1).min(140);
        } else {
            p.moves.frozen = (p.moves.frozen - 2).max(0);
        }
        if fire > 0 {
            let m = &mut p.moves;
            if p.vitals.fire_ticks > 0 {
                p.vitals.fire_ticks += catch as u16;
            } else {
                m.fire_delay += 1;
            }
            if p.vitals.fire_ticks > 0 || p.moves.fire_delay >= 0 {
                p.vitals.fire_ticks = p.vitals.fire_ticks.max(burn(p, 160));
                p.moves.frozen = 0;
            }
        }
        if lava {
            p.vitals.fire_ticks = p.vitals.fire_ticks.max(burn(p, 300));
            p.vitals.fall_distance *= 0.5;
            p.moves.frozen = 0;
            hits.push((4.0, "lava"));
        }
        if douse {
            p.vitals.fire_ticks = 0;
        }
        if p.vitals.fire_ticks == 0 && fire == 0 {
            p.moves.fire_delay = -20;
        }
        let frozen_hurt = tick % 40 == 0 && p.moves.frozen >= 140 && can_freeze;
        let doused = was_burning && p.vitals.fire_ticks == 0 && douse;
        if hot_floor {
            hits.insert(0, (1.0, "hot_floor"));
        }
        if frozen_hurt {
            hits.push((1.0, "freeze"));
        }
        if doused {
            let (a, b) = (g.world_for_mut(dim).rand_f32(), g.world_for_mut(dim).rand_f32());
            self.player_sound(g, eid, "entity.generic.extinguish_fire", 7, 0.7, 1.6 + (a - b) * 0.4, false);
        }
        for (n, kind) in hits {
            self.damage_player_locked(g, eid, n, damage_id(kind), None);
        }
        if wither && g.settings.difficulty != 0 {
            self.add_effect(g, eid, effect_id::WITHER, 0, 40);
        }
    }

    /// `isInWall`: the head is inside something solid.
    pub(crate) fn player_in_wall(&self, g: &TenantInner, p: &ConnectedPlayer) -> bool {
        if p.gamemode == 3 || p.sleep.bed.is_some() {
            return false;
        }
        let (width, _, eye) = dims(p);
        let h = width * 0.8f32 as f64 / 2.0;
        let y = p.y + eye;
        let head = Aabb { min: [p.x - h, y - 5.0e-7, p.z - h], max: [p.x + h, y + 5.0e-7, p.z + h] };
        let Some(w) = g.world_for(p.dimension) else { return false };
        let r = |i: usize| head.min[i].floor() as i32..=head.max[i].floor() as i32;
        r(0).any(|x| {
            r(1).any(|y| {
                r(2).any(|z| {
                    let st = w.get_block(BlockPos::new(x, y, z));
                    state_bits::suffocating(st)
                        && atomic_data::collision_boxes(st).iter().any(|s| {
                            let (x, y, z) = (x as f64, y as f64, z as f64);
                            Aabb { min: [x + s[0], y + s[1], z + s[2]], max: [x + s[3], y + s[4], z + s[5]] }.intersects(&head)
                        })
                })
            })
        })
    }

    /// The chunk under a player may have changed.
    pub(crate) fn follow_player(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let c = ChunkPos::from_block(p.x.floor() as i32, p.z.floor() as i32);
        if c != p.center_chunk {
            p.center_chunk = c;
            let _ = p.tx.try_send(encode_set_center_chunk(c.x, c.z, self.compression()));
            self.update_view(g, eid);
        }
    }
}

fn p_tick(g: &TenantInner, eid: i32) -> u32 {
    g.players.get(&eid).map_or(1, |p| p.vitals.tick_count)
}

//! `MoveControl`, `LookControl`, `JumpControl`, `BodyRotationControl` and their variants.

use super::path::PathType;
use super::{cos, rotate_if_necessary, rotate_towards, sin, wrap_degrees, yaw_to, Cx, Ent, RAD};
use crate::vanilla::attributes::attr;
use atomic_protocol::types::BlockPos;
use atomic_world::vredstone::tagged;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Op {
    #[default]
    Wait,
    MoveTo,
    Strafe,
    Jumping,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum MoveKind {
    #[default]
    Ground,
    /// `FlyingMoveControl(maxTurn, hoversInPlace)`
    Fly { max_turn: f32, hover: bool },
    /// `SmoothSwimmingMoveControl`
    Swim { max_x: f32, max_y: f32, water: f32, land: f32, buoyant: bool },
    Slime { yaw: f32, delay: i32, aggressive: bool },
    Ghast { duration: i32, careful: bool },
    Vex,
    Phantom { speed: f32 },
    Guardian,
    Fish,
    Drowned,
    Turtle,
    Rabbit { next: f64 },
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Move {
    pub kind: MoveKind,
    pub op: Op,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub speed: f64,
    pub forward: f32,
    pub right: f32,
}

impl Move {
    /// `setWantedPosition`
    pub fn to(&mut self, p: [f64; 3], speed: f64) {
        (self.x, self.y, self.z, self.speed) = (p[0], p[1], p[2], speed);
        if self.op != Op::Jumping {
            self.op = Op::MoveTo;
        }
        if let MoveKind::Rabbit { next } = &mut self.kind {
            if speed > 0.0 {
                *next = speed;
            }
        }
    }
    pub fn strafe(&mut self, forward: f32, right: f32) {
        self.op = Op::Strafe;
        self.forward = forward;
        self.right = right;
        self.speed = 0.25;
    }
    pub fn has_wanted(&self) -> bool {
        self.op == Op::MoveTo
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LookKind {
    #[default]
    Normal,
    /// `SmoothSwimmingLookControl(maxYRotFromCenter)`
    Swim { max: i32 },
    /// Ghasts, slimes and phantoms turn their body themselves.
    None,
    /// Shulkers keep their pitch.
    KeepPitch,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Look {
    pub kind: LookKind,
    pub cooldown: u8,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw_speed: f32,
    pub pitch_speed: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Body {
    pub stable: i32,
    pub last_head: f32,
}

/// `Mob.getMaxHeadYRot`
pub fn max_head_yaw(name: &str) -> f32 {
    match name {
        "axolotl" | "dolphin" => 1.0,
        "frog" => 5.0,
        "goat" => 15.0,
        "camel" | "breeze" => 30.0,
        "armadillo" => 32.0,
        "ravager" => 45.0,
        "sniffer" => 50.0,
        "shulker" => 180.0,
        _ => 75.0,
    }
}

/// `Mob.getMaxHeadXRot`
pub fn max_head_pitch(name: &str) -> f32 {
    match name {
        "slime" | "magma_cube" => 0.0,
        "axolotl" | "dolphin" => 1.0,
        "guardian" | "elder_guardian" | "shulker" => 180.0,
        _ => 40.0,
    }
}

/// `Mob.getHeadRotSpeed`
pub fn head_speed(name: &str) -> f32 {
    match name {
        "frog" => 35.0,
        "breeze" => 25.0,
        _ => 10.0,
    }
}

impl Cx<'_> {
    /// `setSpeed`: also the forward input.
    pub fn set_speed(&mut self, v: f32) {
        let a = self.aim();
        a.speed = v;
        a.zza = v;
    }

    /// `LookControl.setLookAt(x, y, z, yaw, pitch)`
    pub fn look_at(&mut self, p: [f64; 3], yaw: f32, pitch: f32) {
        let l = &mut self.aim().look;
        (l.x, l.y, l.z) = (p[0], p[1], p[2]);
        l.yaw_speed = yaw;
        l.pitch_speed = pitch;
        l.cooldown = 2;
    }

    pub fn look_at_ent(&mut self, e: &Ent, yaw: f32, pitch: f32) {
        self.look_at([e.x, e.eye_y(), e.z], yaw, pitch);
    }

    /// `Mob.lookAt(entity, maxYaw, maxPitch)`: turns the body.
    pub fn face(&mut self, e: &Ent, yaw: f32, pitch: f32) {
        let m = self.m();
        let (dx, dz) = (e.x - m.x, e.z - m.z);
        let dy = e.eye_y() - self.eye_y();
        let f = yaw_to(dx, dz);
        let f1 = -((crate::mob::atan2(dy, (dx * dx + dz * dz).sqrt()) * 180.0 / std::f32::consts::PI as f64) as f32);
        let m = self.mm();
        m.yaw += wrap_degrees(f - m.yaw).clamp(-yaw, yaw);
        let a = self.aim();
        a.pitch += wrap_degrees(f1 - a.pitch).clamp(-pitch, pitch);
    }

    fn walkable(&self, dx: f32, dz: f32) -> bool {
        let m = self.m();
        let p = BlockPos::new((m.x + dx as f64).floor() as i32, m.y.floor() as i32, (m.z + dz as f64).floor() as i32);
        super::path::static_type(self.w(), p) == PathType::Walkable
    }

    pub fn tick_move(&mut self) {
        if super::beasts::plays_dead(self.m()) {
            return;
        }
        if self.ai().mv.op == Op::MoveTo {
            super::beasts::gets_up(self);
        }
        match self.ai().mv.kind {
            MoveKind::Ground => self.move_ground(),
            MoveKind::Fly { max_turn, hover } => self.move_fly(max_turn, hover),
            MoveKind::Swim { max_x, max_y, water, land, buoyant } => self.move_swim(max_x, max_y, water, land, buoyant),
            MoveKind::Guardian => self.move_guardian(),
            MoveKind::Fish => self.move_fish(),
            MoveKind::Drowned => self.move_drowned(),
            MoveKind::Turtle => self.move_turtle(),
            MoveKind::Rabbit { next } => {
                let a = self.ai();
                if a.on_ground && !a.jumping && !a.jump {
                    self.rabbit_speed(0.0);
                } else if a.mv.op == Op::MoveTo || a.mv.op == Op::Jumping {
                    self.rabbit_speed(next);
                }
                self.move_ground();
            }
            MoveKind::Slime { .. } | MoveKind::Ghast { .. } | MoveKind::Vex | MoveKind::Phantom { .. } => self.move_special(),
        }
    }

    /// `Rabbit.setSpeedModifier`
    pub fn rabbit_speed(&mut self, v: f64) {
        let v = if self.ai().in_water { 1.5 } else { v };
        let a = self.aim();
        a.nav.speed = v;
        let p = [a.mv.x, a.mv.y, a.mv.z];
        a.mv.to(p, v);
    }

    fn turn_to(&mut self, yaw: f32, max: f32) {
        let m = self.mm();
        // MoveControl.rotlerp keeps the yaw within 0..360
        let mut y = m.yaw + wrap_degrees(yaw - m.yaw).clamp(-max, max);
        if y < 0.0 {
            y += 360.0;
        } else if y > 360.0 {
            y -= 360.0;
        }
        m.yaw = y;
    }

    pub(super) fn move_ground(&mut self) {
        let mv = self.ai().mv;
        match mv.op {
            Op::Strafe => {
                let f = self.attr(attr::MOVEMENT_SPEED) as f32;
                let f1 = mv.speed as f32 * f;
                let (mut fw, mut rt) = (mv.forward, mv.right);
                let len = f1 / (fw * fw + rt * rt).sqrt().max(1.0);
                fw *= len;
                rt *= len;
                let (s, c) = (sin(self.m().yaw * RAD), cos(self.m().yaw * RAD));
                let (dx, dz) = (fw * c - rt * s, rt * c + fw * s);
                let (mut forward, mut right) = (mv.forward, mv.right);
                if !self.walkable(dx, dz) {
                    (forward, right) = (1.0, 0.0);
                }
                self.set_speed(f1);
                let a = self.aim();
                (a.mv.forward, a.mv.right) = (forward, right);
                a.zza = forward;
                a.xxa = right;
                a.mv.op = Op::Wait;
            }
            Op::MoveTo => {
                self.aim().mv.op = Op::Wait;
                let p = self.pos();
                let (dx, dy, dz) = (mv.x - p[0], mv.y - p[1], mv.z - p[2]);
                if dx * dx + dy * dy + dz * dz < 2.500_000_3e-7f32 as f64 {
                    self.aim().zza = 0.0;
                    return;
                }
                self.turn_to(yaw_to(dx, dz), 90.0);
                let speed = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
                self.set_speed(speed);
                let b = self.block();
                let st = self.state(b);
                let top = atomic_data::collision_boxes(st).iter().map(|b| b[4]).fold(f64::NEG_INFINITY, f64::max);
                let step = self.attr(attr::STEP_HEIGHT);
                let w = self.dims().0;
                if dy > step && dx * dx + dz * dz < w.max(1.0)
                    || top.is_finite() && p[1] < top + b.y as f64 && !tagged(st, "doors") && !tagged(st, "fences")
                {
                    let a = self.aim();
                    a.jump = true;
                    a.mv.op = Op::Jumping;
                }
            }
            Op::Jumping => {
                let speed = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
                self.set_speed(speed);
                let a = self.aim();
                if a.on_ground || a.in_water || a.in_lava {
                    a.mv.op = Op::Wait;
                }
            }
            Op::Wait => self.aim().zza = 0.0,
        }
    }

    fn move_fly(&mut self, max_turn: f32, hover: bool) {
        let mv = self.ai().mv;
        if mv.op == Op::MoveTo {
            self.aim().mv.op = Op::Wait;
            self.set_no_gravity(true);
            let p = self.pos();
            let (dx, dy, dz) = (mv.x - p[0], mv.y - p[1], mv.z - p[2]);
            let d = dx * dx + dy * dy + dz * dz;
            if d < 2.500_000_3e-7f32 as f64 {
                let a = self.aim();
                a.yya = 0.0;
                a.zza = 0.0;
                return;
            }
            self.turn_to(yaw_to(dx, dz), 90.0);
            let at = if self.ai().on_ground { attr::MOVEMENT_SPEED } else { attr::FLYING_SPEED };
            let speed = (mv.speed * self.attr(at)) as f32;
            self.set_speed(speed);
            let h = (dx * dx + dz * dz).sqrt();
            if dy.abs() > 1.0e-5 || h.abs() > 1.0e-5 {
                let f = -((crate::mob::atan2(dy, h) * 180.0 / std::f32::consts::PI as f64) as f32);
                let a = self.aim();
                a.pitch += wrap_degrees(f - a.pitch).clamp(-max_turn, max_turn);
                a.yya = if dy > 0.0 { speed } else { -speed };
            }
        } else {
            if !hover {
                self.set_no_gravity(false);
            }
            let a = self.aim();
            a.yya = 0.0;
            a.zza = 0.0;
        }
    }

    pub fn set_no_gravity(&mut self, v: bool) {
        let m = self.mm();
        if m.ext.as_ref().is_some_and(|e| e.no_gravity) != v {
            m.ext_mut().no_gravity = v;
        }
    }

    fn move_swim(&mut self, max_x: f32, max_y: f32, water: f32, land: f32, buoyant: bool) {
        if buoyant && self.ai().in_water {
            self.mm().vy += 0.005;
        }
        let mv = self.ai().mv;
        if mv.op != Op::MoveTo || self.ai().nav.done() {
            let a = self.aim();
            a.speed = 0.0;
            (a.xxa, a.yya, a.zza) = (0.0, 0.0, 0.0);
            return;
        }
        let p = self.pos();
        let (dx, dy, dz) = (mv.x - p[0], mv.y - p[1], mv.z - p[2]);
        if dx * dx + dy * dy + dz * dz < 2.500_000_3e-7f32 as f64 {
            self.aim().zza = 0.0;
            return;
        }
        self.turn_to(yaw_to(dx, dz), max_y);
        let yaw = self.m().yaw;
        let a = self.aim();
        a.body_yaw = yaw;
        a.head_yaw = yaw;
        let speed = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
        if self.ai().in_water {
            self.set_speed(speed * water);
            let h = (dx * dx + dz * dz).sqrt();
            let a = self.aim();
            if dy.abs() > 1.0e-5 || h.abs() > 1.0e-5 {
                let f = -((crate::mob::atan2(dy, h) * 180.0 / std::f32::consts::PI as f64) as f32);
                let f = wrap_degrees(f).clamp(-max_x, max_x);
                a.pitch += wrap_degrees(f - a.pitch).clamp(-5.0, 5.0);
            }
            let (c, s) = (cos(a.pitch * RAD), sin(a.pitch * RAD));
            a.zza = c * speed;
            a.yya = -s * speed;
        } else {
            let off = wrap_degrees(self.m().yaw - yaw_to(dx, dz)).abs();
            // getTurningSpeedFactor(delta) = 1 - clamp((delta - 10) / 50)
            let f = 1.0 - ((off - 10.0) / 50.0).clamp(0.0, 1.0);
            self.set_speed(speed * land * f);
        }
    }

    fn move_guardian(&mut self) {
        let mv = self.ai().mv;
        if mv.op != Op::MoveTo || self.ai().nav.done() {
            self.set_speed(0.0);
            return;
        }
        let p = self.pos();
        let d = [mv.x - p[0], mv.y - p[1], mv.z - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let n = d.map(|v| v / len);
        self.turn_to(yaw_to(d[0], d[2]), 90.0);
        let yaw = self.m().yaw;
        self.aim().body_yaw = yaw;
        let f = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
        let speed = self.ai().speed + 0.125 * (f - self.ai().speed);
        self.set_speed(speed);
        let tick = (self.ai().tick_count as i32 + self.id) as f64;
        let w = (tick * 0.5).sin() * 0.05;
        let (c, s) = (cos(yaw * RAD) as f64, sin(yaw * RAD) as f64);
        let u = (tick * 0.75).sin() * 0.05;
        let mut v = self.vel();
        v[0] += w * c;
        v[1] += u * (s + c) * 0.25 + speed as f64 * n[1] * 0.1;
        v[2] += w * s;
        self.set_vel(v);
        let (ex, ey, ez) = (p[0] + n[0] * 2.0, self.eye_y() + n[1] / len, p[2] + n[2] * 2.0);
        let l = self.ai().look;
        let (mut x, mut y, mut z) = (l.x, l.y, l.z);
        if l.cooldown == 0 {
            (x, y, z) = (ex, ey, ez);
        }
        let mix = |a: f64, b: f64| a + 0.125 * (b - a);
        self.look_at([mix(x, ex), mix(y, ey), mix(z, ez)], 10.0, 40.0);
    }

    fn move_fish(&mut self) {
        if self.ai().eye_in_water {
            self.mm().vy += 0.005;
        }
        let mv = self.ai().mv;
        if mv.op == Op::MoveTo && !self.ai().nav.done() {
            let f = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
            let speed = self.ai().speed + 0.125 * (f - self.ai().speed);
            self.set_speed(speed);
            let p = self.pos();
            let (dx, dy, dz) = (mv.x - p[0], mv.y - self.eye_y(), mv.z - p[2]);
            if dy != 0.0 {
                let len = (dx * dx + dy * dy + dz * dz).sqrt();
                self.mm().vy += speed as f64 * (dy / len) * 0.1;
            }
            if dx != 0.0 || dz != 0.0 {
                self.turn_to(yaw_to(dx, dz), 90.0);
                let yaw = self.m().yaw;
                self.aim().body_yaw = yaw;
            }
        } else {
            self.set_speed(0.0);
        }
    }

    fn move_drowned(&mut self) {
        let t = self.target();
        let searching = matches!(self.ai().special, super::special::Special::Drowned { searching: true });
        let wants_swim = searching || t.is_some_and(|t| t.in_water);
        if wants_swim && self.ai().in_water {
            if t.is_some_and(|t| t.y > self.m().y) || searching {
                self.mm().vy += 0.002;
            }
            let mv = self.ai().mv;
            if mv.op != Op::MoveTo || self.ai().nav.done() {
                self.set_speed(0.0);
                return;
            }
            let p = self.pos();
            let (dx, dy, dz) = (mv.x - p[0], mv.y - p[1], mv.z - p[2]);
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            self.turn_to(yaw_to(dx, dz), 90.0);
            let yaw = self.m().yaw;
            self.aim().body_yaw = yaw;
            let f = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
            let s = self.ai().speed + 0.125 * (f - self.ai().speed);
            self.set_speed(s);
            let m = self.mm();
            m.vx += s as f64 * dx * 0.005;
            m.vy += s as f64 * (dy / len) * 0.1;
            m.vz += s as f64 * dz * 0.005;
        } else {
            if !self.ai().on_ground {
                self.mm().vy -= 0.008;
            }
            self.move_ground();
        }
    }

    fn move_turtle(&mut self) {
        // updateSpeed
        if self.ai().in_water {
            self.mm().vy += 0.005;
            if self.m().is_baby {
                let s = (self.ai().speed / 3.0).max(0.06);
                self.set_speed(s);
            }
        } else if self.ai().on_ground {
            let s = (self.ai().speed / 2.0).max(0.06);
            self.set_speed(s);
        }
        let mv = self.ai().mv;
        if mv.op == Op::MoveTo && !self.ai().nav.done() {
            let p = self.pos();
            let (dx, dy, dz) = (mv.x - p[0], mv.y - p[1], mv.z - p[2]);
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            if len < 1.0e-5 {
                self.set_speed(0.0);
                return;
            }
            self.turn_to(yaw_to(dx, dz), 90.0);
            let yaw = self.m().yaw;
            self.aim().body_yaw = yaw;
            let f = (mv.speed * self.attr(attr::MOVEMENT_SPEED)) as f32;
            let s = self.ai().speed + 0.125 * (f - self.ai().speed);
            self.set_speed(s);
            self.mm().vy += s as f64 * (dy / len) * 0.1;
        } else {
            self.set_speed(0.0);
        }
    }

    pub fn tick_look(&mut self) {
        let l = self.ai().look;
        if l.kind == LookKind::None || super::beasts::plays_dead(self.m()) {
            return;
        }
        let p = self.pos();
        let eye = self.eye_y();
        let name = self.name();
        let nav_done = self.ai().nav.done();
        let a = self.aim();
        if l.kind == LookKind::Normal {
            a.pitch = 0.0;
        }
        let (dx, dy, dz) = (l.x - p[0], l.y - eye, l.z - p[2]);
        let h = (dx * dx + dz * dz).sqrt();
        let pitch = (dy.abs() > 1.0e-5 || h > 1.0e-5).then(|| -((crate::mob::atan2(dy, h) * 180.0 / std::f32::consts::PI as f64) as f32));
        let yaw = (dz.abs() > 1.0e-5 || dx.abs() > 1.0e-5).then(|| yaw_to(dx, dz));
        if l.cooldown > 0 {
            a.look.cooldown -= 1;
            if let LookKind::Swim { max } = l.kind {
                if let Some(y) = yaw {
                    a.head_yaw = rotate_towards(a.head_yaw, y + 20.0, l.yaw_speed);
                }
                if let Some(x) = pitch {
                    a.pitch = rotate_towards(a.pitch, x + 10.0, l.pitch_speed);
                }
                let d = wrap_degrees(a.head_yaw - a.body_yaw);
                if d < -(max as f32) {
                    a.body_yaw -= 4.0;
                } else if d > max as f32 {
                    a.body_yaw += 4.0;
                }
                return;
            }
            if let Some(y) = yaw {
                a.head_yaw = rotate_towards(a.head_yaw, y, l.yaw_speed);
            }
            if let Some(x) = pitch {
                a.pitch = rotate_towards(a.pitch, x, l.pitch_speed);
            }
        } else {
            if let LookKind::Swim { max } = l.kind {
                if nav_done {
                    a.pitch = rotate_towards(a.pitch, 0.0, 5.0);
                }
                a.head_yaw = rotate_towards(a.head_yaw, a.body_yaw, l.yaw_speed.max(10.0));
                let d = wrap_degrees(a.head_yaw - a.body_yaw);
                if d < -(max as f32) {
                    a.body_yaw -= 4.0;
                } else if d > max as f32 {
                    a.body_yaw += 4.0;
                }
                return;
            }
            a.head_yaw = rotate_towards(a.head_yaw, a.body_yaw, 10.0);
        }
        if !nav_done {
            a.head_yaw = rotate_if_necessary(a.head_yaw, a.body_yaw, max_head_yaw(name));
        }
    }

    /// `BodyRotationControl.clientTick`
    pub fn tick_body(&mut self) {
        let max = max_head_yaw(self.name());
        let (yaw, x, z) = (self.m().yaw, self.m().x, self.m().z);
        let kind = self.ai().mv.kind;
        let a = self.aim();
        match kind {
            MoveKind::Slime { .. } | MoveKind::Phantom { .. } | MoveKind::Ghast { .. } => {
                a.head_yaw = if matches!(kind, MoveKind::Phantom { .. }) { a.body_yaw } else { yaw };
                a.body_yaw = yaw;
                return;
            }
            _ => {}
        }
        let (dx, dz) = (x - a.old[0], z - a.old[2]);
        if dx * dx + dz * dz > 2.500_000_3e-7f32 as f64 {
            a.body_yaw = yaw;
            a.head_yaw = rotate_if_necessary(a.head_yaw, a.body_yaw, max);
            a.body.last_head = a.head_yaw;
            a.body.stable = 0;
        } else if (a.head_yaw - a.body.last_head).abs() > 15.0 {
            a.body.stable = 0;
            a.body.last_head = a.head_yaw;
            a.body_yaw = rotate_if_necessary(a.body_yaw, a.head_yaw, max);
        } else {
            a.body.stable += 1;
            if a.body.stable > 10 {
                let f = ((a.body.stable - 10) as f32 / 10.0).clamp(0.0, 1.0);
                a.body_yaw = rotate_if_necessary(a.body_yaw, a.head_yaw, max * (1.0 - f));
            }
        }
    }
}

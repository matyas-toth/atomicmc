//! `PathNavigation` and its ground, climbing, swimming, amphibious and flying variants.

use super::path::{Evaluator, Finder, Path, PathType, Walker};
use super::{Cx, Ent};
use crate::vanilla::attributes::attr;
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::{clip_blocks, clip_outline, ClipFluid};
use atomic_world::vredstone::tagged;
use atomic_world::{blocks, ChunkPos};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavKind {
    #[default]
    Ground,
    Climber,
    Water,
    Amphibious,
    Flying,
}

#[derive(Debug, Clone, Default)]
pub struct Nav {
    pub kind: NavKind,
    pub path: Option<Path>,
    pub target: Option<BlockPos>,
    pub speed: f64,
    pub can_float: bool,
    pub open_doors: bool,
    pub pass_doors: bool,
    pub over_fences: bool,
    pub avoid_sun: bool,
    pub shallow: bool,
    pub required_len: f32,
    pub visited_mult: f32,
    pub stuck: bool,
    reach: i32,
    tick: i32,
    last_check: i32,
    last_pos: [f64; 3],
    node: Option<BlockPos>,
    timer: i64,
    last_timeout: u64,
    limit: f64,
    delayed: bool,
    recomputed: u64,
    /// `WallClimberNavigation.pathToPosition`
    climb_to: Option<BlockPos>,
    failures: u16,
    last_failure: u64,
}

impl Nav {
    pub fn new(kind: NavKind) -> Self {
        Nav { kind, pass_doors: kind != NavKind::Water, required_len: 16.0, visited_mult: 1.0, ..Default::default() }
    }

    pub fn done(&self) -> bool {
        self.path.as_ref().is_none_or(|p| p.done())
    }

    pub fn stop(&mut self) {
        self.path = None;
    }

    fn reset_timeout(&mut self) {
        self.node = None;
        self.timer = 0;
        self.limit = 0.0;
        self.stuck = false;
    }

    /// `canNavigateGround`
    pub fn ground(&self) -> bool {
        matches!(self.kind, NavKind::Ground | NavKind::Climber | NavKind::Amphibious)
    }
}

/// Bottom centre of a block.
pub fn bottom_center(p: BlockPos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

fn block_of(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

impl Cx<'_> {
    fn can_update_path(&self) -> bool {
        let a = self.ai();
        match a.nav.kind {
            NavKind::Ground | NavKind::Climber => a.on_ground || a.in_water || a.in_lava,
            NavKind::Water => a.in_water || a.in_lava || self.name() == "dolphin",
            NavKind::Amphibious | NavKind::Flying => true,
        }
    }

    /// `getTempMobPos`
    fn temp_pos(&self) -> [f64; 3] {
        let p = self.pos();
        match self.ai().nav.kind {
            NavKind::Ground | NavKind::Climber => {
                let y = if self.ai().in_water && self.ai().nav.can_float {
                    let b = self.block();
                    let mut y = b.y;
                    let mut n = 0;
                    loop {
                        if !blocks::is_water(self.state(BlockPos::new(b.x, y, b.z))) {
                            break y;
                        }
                        y += 1;
                        n += 1;
                        if n > 16 {
                            break b.y;
                        }
                    }
                } else {
                    (p[1] + 0.5).floor() as i32
                };
                [p[0], y as f64, p[2]]
            }
            NavKind::Water | NavKind::Amphibious => [p[0], p[1] + self.dims().1 * 0.5, p[2]],
            NavKind::Flying => p,
        }
    }

    fn walker(&self) -> Walker {
        let (w, h, _) = self.dims();
        let a = self.ai();
        let mut malus = a.malus;
        let mut eval = Evaluator::Walk;
        match a.nav.kind {
            NavKind::Ground | NavKind::Climber => {}
            NavKind::Water => eval = Evaluator::Swim { breach: self.name() == "dolphin" },
            NavKind::Flying => eval = Evaluator::Fly,
            NavKind::Amphibious => {
                malus[PathType::Water as usize] = 0.0;
                malus[PathType::Walkable as usize] = 6.0;
                malus[PathType::WaterBorder as usize] = 4.0;
                eval = Evaluator::Amphibious { shallow: a.nav.shallow };
            }
        }
        Walker {
            eval,
            pos: self.pos(),
            width: w as f32,
            height: h as f32,
            on_ground: a.on_ground,
            in_water: a.in_water,
            step: self.attr(attr::STEP_HEIGHT) as f32,
            can_float: a.nav.can_float,
            open_doors: a.nav.open_doors,
            pass_doors: a.nav.pass_doors,
            over_fences: a.nav.over_fences,
            max_fall: self.max_fall(),
            on_lava: self.name() == "strider",
            malus,
            rng: a.rng.0,
            home: super::creaking::state(self.m()).and_then(|s| s.home),
        }
    }

    /// `Mob.getMaxFallDistance`
    pub fn max_fall(&self) -> i32 {
        let safe = self.attr(attr::SAFE_FALL_DISTANCE) as i32;
        let name = self.name();
        if self.ai().target.is_none() || matches!(name, "bat" | "bee" | "chicken") {
            return safe;
        }
        let m = self.m();
        let mut i = (m.health - super::living::max_health(m) * 0.33) as i32;
        i -= (3 - self.difficulty() as i32) * 4;
        safe + i.max(0)
    }

    /// `createPath(targets, ...)`
    pub fn path_to(&mut self, targets: &[BlockPos], accuracy: i32) -> Option<Path> {
        let len = (self.attr(attr::FOLLOW_RANGE) as f32).max(self.ai().nav.required_len);
        self.path_within(targets, accuracy, len)
    }

    pub fn path_within(&mut self, targets: &[BlockPos], accuracy: i32, range: f32) -> Option<Path> {
        if targets.is_empty() || self.m().y < self.dim.min_y() as f64 || !self.can_update_path() {
            return None;
        }
        let nav = &self.ai().nav;
        if let (Some(p), Some(t)) = (&nav.path, nav.target) {
            if !p.done() && targets.contains(&t) {
                return Some(p.clone());
            }
        }
        let max = (self.attr(attr::FOLLOW_RANGE) as f32).max(nav.required_len) * 16.0;
        let max = (max.floor() * nav.visited_mult) as i32;
        let walker = self.walker();
        let p = Finder::new(self.w(), &walker).find(targets, range, accuracy, max);
        if let Some(p) = &p {
            let nav = &mut self.aim().nav;
            nav.target = Some(p.target);
            nav.reach = accuracy;
            nav.reset_timeout();
        }
        p
    }

    /// `createPath(pos, accuracy)`: ground mobs aim for the floor below or above the position.
    pub fn path_to_block(&mut self, p: BlockPos, accuracy: i32) -> Option<Path> {
        let kind = self.ai().nav.kind;
        if kind == NavKind::Climber {
            self.aim().nav.climb_to = Some(p);
        }
        let mut p = p;
        if matches!(kind, NavKind::Ground | NavKind::Climber) {
            if !self.w().is_ready(ChunkPos::from_block(p.x, p.z)) {
                return None;
            }
            let (min, max) = (self.dim.min_y(), self.dim.max_y());
            let air = |c: &Self, y: i32| blocks::is_air(c.state(BlockPos::new(p.x, y, p.z)));
            let solid = |c: &Self, y: i32| state_bits::legacy_solid(c.state(BlockPos::new(p.x, y, p.z)));
            let mut y = p.y;
            if air(self, y) {
                let mut d = y - 1;
                while d >= min && air(self, d) {
                    d -= 1;
                }
                if d >= min {
                    return self.path_to(&[BlockPos::new(p.x, d + 1, p.z)], accuracy);
                }
                y += 1;
                while y <= max && air(self, y) {
                    y += 1;
                }
            }
            if solid(self, y) {
                y += 1;
                while y <= max && solid(self, y) {
                    y += 1;
                }
            }
            p.y = y;
        }
        self.path_to(&[p], accuracy)
    }

    /// `createPath(entity, accuracy)`
    pub fn path_to_ent(&mut self, e: &Ent, accuracy: i32) -> Option<Path> {
        match self.ai().nav.kind {
            NavKind::Water | NavKind::Amphibious => self.path_to(&[e.block()], accuracy),
            _ => self.path_to_block(e.block(), accuracy),
        }
    }

    /// `moveTo(x, y, z, speed)`
    pub fn go_to(&mut self, p: [f64; 3], speed: f64) -> bool {
        self.go_to_within(p, 1, speed)
    }

    pub fn go_to_within(&mut self, p: [f64; 3], accuracy: i32, speed: f64) -> bool {
        let path = self.path_to_block(block_of(p), accuracy);
        self.follow(path, speed)
    }

    /// `moveTo(entity, speed)`
    pub fn go_to_ent(&mut self, e: &Ent, speed: f64) -> bool {
        if self.ai().nav.kind == NavKind::Climber {
            return match self.path_to_ent(e, 0) {
                Some(p) => self.follow(Some(p), speed),
                None => {
                    let nav = &mut self.aim().nav;
                    nav.climb_to = Some(e.block());
                    nav.speed = speed;
                    true
                }
            };
        }
        // Paper: after ten failures in a row wait two seconds between tries.
        let now = self.now;
        let nav = &self.ai().nav;
        if nav.failures > 10 && nav.path.is_none() && now < nav.last_failure + 40 {
            return false;
        }
        let p = self.path_to_ent(e, 1);
        let ok = p.is_some() && self.follow(p, speed);
        let nav = &mut self.aim().nav;
        if ok {
            nav.failures = 0;
            nav.last_failure = 0;
        } else {
            nav.failures = nav.failures.saturating_add(1);
            nav.last_failure = now;
        }
        ok
    }

    /// `moveTo(path, speed)`
    pub fn follow(&mut self, path: Option<Path>, speed: f64) -> bool {
        let Some(path) = path else {
            self.aim().nav.path = None;
            return false;
        };
        let nav = &mut self.aim().nav;
        if !nav.path.as_ref().is_some_and(|p| p.same(&path)) {
            nav.path = Some(path);
        }
        if nav.done() {
            return false;
        }
        self.trim_path();
        if self.ai().nav.path.as_ref().is_none_or(|p| p.nodes.is_empty()) {
            return false;
        }
        let at = self.temp_pos();
        let nav = &mut self.aim().nav;
        nav.speed = speed;
        nav.last_check = nav.tick;
        nav.last_pos = at;
        true
    }

    fn trim_path(&mut self) {
        let Some(mut path) = self.aim().nav.path.take() else { return };
        for i in 0..path.nodes.len() {
            let n = path.nodes[i];
            if tagged(self.state(BlockPos::new(n.x, n.y, n.z)), "cauldrons") {
                path.nodes[i].y += 1;
                if let Some(next) = path.nodes.get_mut(i + 1) {
                    if n.y >= next.y {
                        next.y = n.y + 1;
                    }
                }
            }
        }
        if self.ai().nav.avoid_sun {
            let p = self.pos();
            let here = block_of([p[0], p[1] + 0.5, p[2]]);
            if !self.sky(here) {
                if let Some(i) = path.nodes.iter().position(|n| self.sky(BlockPos::new(n.x, n.y, n.z))) {
                    path.nodes.truncate(i);
                }
            }
        }
        self.aim().nav.path = Some(path);
    }

    /// `level.canSeeSky(pos)`
    pub fn sky(&self, p: BlockPos) -> bool {
        self.dim == atomic_world::Dimension::Overworld && self.w().light_at(p).0 >= 15
    }

    pub fn tick_nav(&mut self) {
        let kind = self.ai().nav.kind;
        if kind == NavKind::Climber && self.ai().nav.done() {
            self.tick_climb();
            return;
        }
        self.aim().nav.tick += 1;
        if self.ai().nav.delayed {
            self.recompute();
        }
        if self.ai().nav.done() {
            return;
        }
        let w = self.dims().0 as f32;
        if self.can_update_path() {
            self.follow_path();
        } else {
            let t = self.temp_pos();
            let on_ground = self.ai().on_ground;
            if let Some(p) = &mut self.aim().nav.path {
                let n = p.entity_pos(p.next, w);
                let same = t[0].floor() == n[0].floor() && t[2].floor() == n[2].floor();
                if same && (kind == NavKind::Flying && t[1].floor() == n[1].floor() || kind != NavKind::Flying && t[1] > n[1] && !on_ground)
                {
                    p.next += 1;
                }
            }
        }
        if self.ai().nav.done() {
            return;
        }
        let nav = &self.ai().nav;
        let p = nav.path.as_ref().unwrap();
        let (mut to, speed) = (p.entity_pos(p.next, w), nav.speed);
        if matches!(kind, NavKind::Ground | NavKind::Climber) {
            // getGroundY
            let b = block_of(to);
            let below = self.state(BlockPos::new(b.x, b.y - 1, b.z));
            if !blocks::is_air(below) {
                to[1] = (b.y - 1) as f64 + atomic_data::collision_boxes(below).iter().map(|b| b[4]).fold(0.0, f64::max);
            }
        }
        self.aim().mv.to(to, speed);
    }

    fn tick_climb(&mut self) {
        let Some(t) = self.ai().nav.climb_to else { return };
        let (w, p) = (self.dims().0, self.pos());
        let near = |b: BlockPos| {
            let d = (b.x as f64 + 0.5 - p[0]).powi(2) + (b.y as f64 + 0.5 - p[1]).powi(2) + (b.z as f64 + 0.5 - p[2]).powi(2);
            d < w * w
        };
        if near(t) || p[1] > t.y as f64 && near(BlockPos::new(t.x, p[1].floor() as i32, t.z)) {
            self.aim().nav.climb_to = None;
        } else {
            let speed = self.ai().nav.speed;
            self.aim().mv.to([t.x as f64, t.y as f64, t.z as f64], speed);
        }
    }

    fn recompute(&mut self) {
        let now = self.now;
        if now.saturating_sub(self.ai().nav.recomputed) <= 20 {
            self.aim().nav.delayed = true;
            return;
        }
        let nav = &mut self.aim().nav;
        if let Some(t) = nav.target {
            nav.path = None;
            let reach = nav.reach;
            let p = self.path_to(&[t], reach);
            let nav = &mut self.aim().nav;
            nav.path = p;
            nav.recomputed = now;
            nav.delayed = false;
        }
    }

    fn follow_path(&mut self) {
        let t = self.temp_pos();
        let p = self.pos();
        let w = self.dims().0 as f32;
        let reach = if w > 0.75 { w / 2.0 } else { 0.75 - w / 2.0 } as f64;
        let path = self.ai().nav.path.as_ref().unwrap();
        let n = path.nodes[path.next];
        let near = (p[0] - (n.x as f64 + 0.5)).abs() < reach
            && (p[2] - (n.z as f64 + 0.5)).abs() < reach
            && (p[1] - n.y as f64).abs() < 1.0;
        let cut = !matches!(n.ty, PathType::DangerFire | PathType::DangerOther | PathType::WalkableDoor);
        if near || cut && self.should_skip(t) {
            self.aim().nav.path.as_mut().unwrap().next += 1;
        }
        self.detect_stuck(t);
    }

    /// `shouldTargetNextNodeInDirection`
    fn should_skip(&self, at: [f64; 3]) -> bool {
        let path = self.ai().nav.path.as_ref().unwrap();
        if path.next + 1 >= path.nodes.len() {
            return false;
        }
        let c = |i: usize| [path.nodes[i].x as f64 + 0.5, path.nodes[i].y as f64, path.nodes[i].z as f64 + 0.5];
        let a = c(path.next);
        let d2 = |b: [f64; 3]| (b[0] - at[0]).powi(2) + (b[1] - at[1]).powi(2) + (b[2] - at[2]).powi(2);
        if d2(a) >= 4.0 {
            return false;
        }
        if self.can_move_directly(at, path.entity_pos(path.next, self.dims().0 as f32)) {
            return true;
        }
        let b = c(path.next + 1);
        let (da, db) = (d2(a), d2(b));
        if db >= da && da >= 0.5 {
            return false;
        }
        let (la, lb) = (da.sqrt(), db.sqrt());
        if la < 1.0e-5 || lb < 1.0e-5 {
            return false;
        }
        let dot: f64 = (0..3).map(|i| (a[i] - at[i]) / la * (b[i] - at[i]) / lb).sum();
        dot < 0.0
    }

    fn can_move_directly(&self, a: [f64; 3], b: [f64; 3]) -> bool {
        let ai = self.ai();
        let to = [b[0], b[1] + self.dims().1 * 0.5, b[2]];
        match ai.nav.kind {
            NavKind::Ground | NavKind::Climber => false,
            NavKind::Amphibious if !(ai.in_water || ai.in_lava) => false,
            NavKind::Water | NavKind::Amphibious => clip_blocks(self.w(), a, to).is_none(),
            NavKind::Flying => {
                clip_blocks(self.w(), a, to).is_none() && clip_outline(self.w(), a, to, ClipFluid::Any).is_none_or(|h| {
                    state_bits::fluid_kind(self.state(h.pos)) == 0
                })
            }
        }
    }

    fn detect_stuck(&mut self, at: [f64; 3]) {
        let speed = self.ai().speed;
        let now = self.now;
        let nav = &mut self.aim().nav;
        let dist = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        if nav.tick - nav.last_check > 100 {
            let f = if speed >= 1.0 { speed } else { speed * speed } * 100.0 * 0.25;
            if dist(at, nav.last_pos) < f as f64 {
                nav.stuck = true;
                nav.path = None;
            } else {
                nav.stuck = false;
            }
            nav.last_check = nav.tick;
            nav.last_pos = at;
        }
        let Some(p) = nav.path.as_ref().filter(|p| !p.done()) else { return };
        let n = p.nodes[p.next];
        let node = BlockPos::new(n.x, n.y, n.z);
        if nav.node == Some(node) {
            nav.timer += now as i64 - nav.last_timeout as i64;
        } else {
            nav.node = Some(node);
            nav.limit = if speed > 0.0 { dist(at, bottom_center(node)) / speed as f64 * 20.0 } else { 0.0 };
        }
        if nav.limit > 0.0 && nav.timer as f64 > nav.limit * 3.0 {
            nav.reset_timeout();
            nav.path = None;
        }
        nav.last_timeout = now;
    }

    /// `isStableDestination`
    pub fn stable_destination(&self, p: BlockPos) -> bool {
        let below = BlockPos::new(p.x, p.y - 1, p.z);
        match self.ai().nav.kind {
            NavKind::Ground | NavKind::Climber => state_bits::solid_render(self.state(below)),
            NavKind::Water => !state_bits::solid_render(self.state(p)),
            NavKind::Amphibious => !blocks::is_air(self.state(below)),
            NavKind::Flying => atomic_world::shapes::collision_face_full(self.state(p), atomic_world::vredstone::Dir::Up),
        }
    }
}

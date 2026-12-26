//! The ender dragon: how it flies, lands, fights and dies (`EnderDragon` and its phases).

use super::goals::COMBAT;
use super::living::move_relative;
use super::special::projectile;
use super::{atan2, cos, sin, wrap_degrees as wrap, Cx, Ent, RAD};
use crate::mob_ai::{ProjectileKind, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::attr;
use crate::vanilla::damage_data::tag;
use crate::vanilla::living::damage_tags;
use crate::vanilla::player_hurt::Blame;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::sculk::Event;
use atomic_world::vredstone::tagged;
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{blocks, Dimension};

pub const HOLDING: u8 = 0;
const STRAFE: u8 = 1;
const APPROACH: u8 = 2;
const LANDING: u8 = 3;
const TAKEOFF: u8 = 4;
const FLAMING: u8 = 5;
const SCANNING: u8 = 6;
const ATTACKING: u8 = 7;
const CHARGING: u8 = 8;
const DYING: u8 = 9;
const HOVER: u8 = 10;

/// Head, neck, body, tail (three), wings: width and height.
const SIZES: [[f64; 2]; 8] = [[1.0, 1.0], [3.0, 3.0], [5.0, 3.0], [2.0, 2.0], [2.0, 2.0], [2.0, 2.0], [4.0, 2.0], [4.0, 2.0]];
const HEAD: usize = 0;
const NECK: usize = 1;
const BODY: usize = 2;
const TAIL: usize = 3;
const WINGS: [usize; 2] = [6, 7];

/// Which of the 24 places around the fountain are next to each other.
const NEXT_TO: [u32; 24] = [
    6146, 8197, 8202, 16404, 32808, 32848, 65696, 131392, 131712, 263424, 526848, 525313, 1581057, 3166214, 2138120, 6373424, 4358208, 12910976, 9044480,
    9706496, 15216640, 13688832, 11763712, 8257536,
];

#[derive(Debug, Clone, Default)]
struct Path {
    nodes: Vec<[i32; 3]>,
    next: usize,
}

impl Path {
    fn done(&self) -> bool {
        self.next >= self.nodes.len()
    }
}

#[derive(Debug, Clone)]
pub struct Dragon {
    pub phase: u8,
    /// `getFlyTargetLocation`
    target: Option<[f64; 3]>,
    path: Option<Path>,
    /// Which way it goes round while it waits and while it hunts
    clockwise: [bool; 2],
    /// Ticks in this phase, however it counts them
    time: i32,
    flames: i32,
    victim: Option<i32>,
    flame: Option<i32>,
    first: bool,
    turn: f32,
    in_wall: bool,
    history: Box<[(f64, f32); 64]>,
    head: i32,
    nodes: Option<Box<[[i32; 3]; 24]>>,
    crystal: Option<i32>,
    sitting_damage: f32,
    pub death_time: i32,
    xp: i32,
    killer: Option<i32>,
    parts: [[f64; 3]; 8],
}

impl Default for Dragon {
    fn default() -> Self {
        Dragon {
            phase: HOVER,
            target: None,
            path: None,
            clockwise: [false; 2],
            time: 0,
            flames: 0,
            victim: None,
            flame: None,
            first: false,
            turn: 0.0,
            in_wall: false,
            history: Box::new([(0.0, 0.0); 64]),
            head: -1,
            nodes: None,
            crystal: None,
            sitting_damage: 0.0,
            death_time: 0,
            xp: 0,
            killer: None,
            parts: [[0.0; 3]; 8],
        }
    }
}

impl Dragon {
    fn sits(&self) -> bool {
        matches!(self.phase, FLAMING | SCANNING | ATTACKING | HOVER)
    }

    /// `dead`: it does not know yet.
    pub fn beaten(&self) -> bool {
        self.killer.is_some()
    }

    fn sample(&self, back: i32) -> (f64, f32) {
        self.history[((self.head - back) & 63) as usize]
    }

    fn record(&mut self, y: f64, yaw: f32) {
        if self.head < 0 {
            self.history.fill((y, yaw));
        }
        self.head = (self.head + 1) & 63;
        self.history[self.head as usize] = (y, yaw);
    }
}

pub fn is_dragon(m: &WorldMob) -> bool {
    m.def().name == "ender_dragon"
}

pub fn state(m: &WorldMob) -> Option<&Dragon> {
    m.keep.as_ref().and_then(|k| k.dragon.as_deref())
}

pub fn state_mut(m: &mut WorldMob) -> Option<&mut Dragon> {
    m.keep.as_mut().and_then(|k| k.dragon.as_deref_mut())
}

/// Boxes of its parts. Before it has ticked they are nowhere near it.
pub fn parts(m: &WorldMob) -> Option<[Aabb; 8]> {
    let d = state(m)?;
    Some(std::array::from_fn(|k| {
        let p = d.parts[k];
        Aabb::of_entity(p[0], p[1], p[2], SIZES[k][0], SIZES[k][1])
    }))
}

/// The dragon an entity id is a part of, and which part.
pub fn part_of(g: &TenantInner, id: i32) -> Option<(usize, u8)> {
    let i = g.mobs.iter().position(|m| id > m.entity_id && id <= m.entity_id + 8 && is_dragon(m))?;
    Some((i, (id - g.mobs[i].entity_id - 1) as u8))
}

fn d<'a>(c: &'a Cx<'_>) -> &'a Dragon {
    state(c.m()).expect("a dragon")
}

fn dm<'a>(c: &'a mut Cx<'_>) -> &'a mut Dragon {
    state_mut(c.mm()).expect("a dragon")
}

/// `EnderDragonPhaseManager.setPhase`
pub fn set_phase(rt: &TenantRuntime, g: &mut TenantInner, i: usize, phase: u8) {
    let m = &mut g.mobs[i];
    let Some(s) = state_mut(m).filter(|s| s.phase != phase) else { return };
    if let Some(f) = s.flame.take() {
        g.generic_entities.retain(|e| e.entity_id != f);
    }
    let Some(s) = state_mut(&mut g.mobs[i]) else { return };
    s.phase = phase;
    (s.target, s.path, s.time, s.victim) = (None, None, 0, None);
    s.first = phase == TAKEOFF;
    if phase == FLAMING {
        s.flames += 1;
    }
    let _ = rt;
}

fn enter(c: &mut Cx, phase: u8) {
    set_phase(c.rt, c.g, c.i, phase);
}

/// How many crystals the fight it belongs to still has; nothing without a fight.
fn crystals(c: &Cx) -> Option<i32> {
    c.g.state.fight.as_ref().filter(|f| c.dim == Dimension::TheEnd && f.dragon == Some(c.m().uuid)).map(|f| f.crystals_alive)
}

/// Without crystals it keeps to the inner places.
fn from(c: &Cx) -> usize {
    if crystals(c).unwrap_or(0) == 0 { 12 } else { 0 }
}

fn top(c: &Cx) -> BlockPos {
    BlockPos::new(0, c.w().height(HeightmapKind::MotionBlockingNoLeaves, 0, 0), 0)
}

fn nodes(c: &mut Cx) -> [[i32; 3]; 24] {
    if let Some(n) = &d(c).nodes {
        return **n;
    }
    let ring = |r: f32, step: f32, k: i32| {
        let a = 2.0 * (-std::f32::consts::PI + step * k as f32);
        ((r * cos(a)).floor() as i32, (r * sin(a)).floor() as i32)
    };
    let all: [[i32; 3]; 24] = std::array::from_fn(|i| {
        let i = i as i32;
        let (x, z, up) = match i {
            0..12 => {
                let (x, z) = ring(60.0, std::f32::consts::PI / 12.0, i);
                (x, z, 5)
            }
            12..20 => {
                let (x, z) = ring(40.0, std::f32::consts::PI / 8.0, i - 12);
                (x, z, 15)
            }
            _ => {
                let (x, z) = ring(20.0, std::f32::consts::PI / 4.0, i - 20);
                (x, z, 5)
            }
        };
        [x, (c.w().height(HeightmapKind::MotionBlockingNoLeaves, x, z) + up).max(73), z]
    });
    dm(c).nodes = Some(Box::new(all));
    all
}

fn apart(a: [i32; 3], b: [i32; 3]) -> f32 {
    let f = [0, 1, 2].map(|k| (b[k] - a[k]) as f32);
    (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt()
}

/// `findClosestNode`
fn closest(c: &mut Cx, p: [f64; 3]) -> usize {
    let all = nodes(c);
    let p = p.map(|v| v.floor() as i32);
    let mut best = (10000.0f32, 0);
    for (i, n) in all.iter().enumerate().skip(from(c)) {
        let f = apart(p, *n).powi(2);
        if f < best.0 {
            best = (f, i);
        }
    }
    best.1
}

fn closest_to_me(c: &mut Cx) -> usize {
    let p = c.pos();
    closest(c, p)
}

/// `findPath`: over the places next to each other, then to `last`.
fn find_path(c: &mut Cx, start: usize, end: usize, last: Option<[i32; 3]>) -> Option<Path> {
    let all = nodes(c);
    let least = from(c);
    let far = |i: usize| apart(all[i], all[end]);
    let mut cost = [f32::MAX; 24];
    let mut came = [usize::MAX; 24];
    let mut closed = [false; 24];
    let mut open = vec![start];
    cost[start] = 0.0;
    let mut nearest = start;
    let mut goal = None;
    while !open.is_empty() {
        let k = (0..open.len()).min_by(|a, b| (cost[open[*a]] + far(open[*a])).total_cmp(&(cost[open[*b]] + far(open[*b])))).unwrap_or(0);
        let n = open.swap_remove(k);
        if n == end {
            goal = Some(n);
            break;
        }
        if far(n) < far(nearest) {
            nearest = n;
        }
        closed[n] = true;
        for m in (least..24).filter(|m| NEXT_TO[n] >> m & 1 != 0) {
            if closed[m] {
                continue;
            }
            let f = cost[n] + apart(all[n], all[m]);
            if !open.contains(&m) || f < cost[m] {
                came[m] = n;
                cost[m] = f;
                if !open.contains(&m) {
                    open.push(m);
                }
            }
        }
    }
    let mut n = match goal {
        Some(n) => n,
        None if nearest == start => return None,
        None => nearest,
    };
    let mut l: Vec<[i32; 3]> = last.into_iter().collect();
    loop {
        l.push(all[n]);
        if came[n] == usize::MAX || n == start {
            break;
        }
        n = came[n];
    }
    l.reverse();
    Some(Path { nodes: l, next: 0 })
}

/// `navigateToNextPathNode`
fn go_on(c: &mut Cx) {
    let up = c.rng().f32() * 20.0;
    let s = dm(c);
    if let Some(p) = s.path.as_mut().filter(|p| !p.done()) {
        let n = p.nodes[p.next];
        p.next += 1;
        s.target = Some([n[0] as f64, (n[1] as f32 + up) as f64, n[2] as f64]);
    }
}

fn path_done(c: &Cx) -> Option<bool> {
    d(c).path.as_ref().map(Path::done)
}

fn set_path(c: &mut Cx, p: Option<Path>, skip: bool) {
    dm(c).path = p.map(|mut p| {
        p.next += skip as usize;
        p
    });
}

/// The next place on its way round.
fn round(c: &mut Cx, which: usize, outer: bool) {
    let at = closest_to_me(c);
    let mut to = at as i32;
    if c.rng().int(8) == 0 {
        let s = dm(c);
        s.clockwise[which] = !s.clockwise[which];
        to += 6;
    }
    to += if d(c).clockwise[which] { 1 } else { -1 };
    let to = if outer { to.rem_euclid(12) } else { ((to - 12) & 7) + 12 };
    let p = find_path(c, at, to as usize, None);
    set_path(c, p, true);
}

fn nearest_player(c: &mut Cx, cond: super::goals::Cond, at: [f64; 3], fits: impl Fn(&Ent) -> bool) -> Option<Ent> {
    let l: Vec<Ent> = c.players().filter(|p| p.alive && fits(p)).collect();
    let l: Vec<Ent> = l.into_iter().filter(|e| c.test(cond, e)).collect();
    l.into_iter().min_by(|a, b| a.dist2(at).total_cmp(&b.dist2(at)))
}

fn blind() -> super::goals::Cond {
    super::goals::Cond { see: false, ..COMBAT }
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

/// Whether it is where it wanted to be, or lost.
fn arrived(c: &Cx) -> bool {
    let x = d(c).target.map_or(0.0, |t| dist2(t, c.pos()));
    !(100.0..=22500.0).contains(&x)
}

/// `StrafePlayerPhase.setTarget`
fn hunts(c: &mut Cx, e: &Ent) {
    enter(c, STRAFE);
    let start = closest_to_me(c);
    let end = closest(c, e.pos());
    let b = e.pos().map(|v| v.floor() as i32);
    let p = c.pos();
    let far = ((b[0] as f64 - p[0]).powi(2) + (b[2] as f64 - p[2]).powi(2)).sqrt();
    let y = (e.y + (0.4f32 as f64 + far / 80.0 - 1.0).min(10.0)).floor() as i32;
    dm(c).victim = Some(e.id);
    let path = find_path(c, start, end, Some([b[0], y, b[2]]));
    let some = path.is_some();
    set_path(c, path, true);
    if some {
        go_on(c);
    }
}

fn holding(c: &mut Cx) {
    if !arrived(c) {
        return;
    }
    if path_done(c) == Some(true) {
        let t = top(c);
        let n = crystals(c).unwrap_or(0);
        if c.rng().int(n + 3) == 0 {
            enter(c, APPROACH);
            return;
        }
        let e = nearest_player(c, blind(), [t.x as f64, t.y as f64, t.z as f64], |_| true);
        if let Some(e) = e {
            let far = ((e.x - t.x as f64 - 0.5).powi(2) + (e.y - t.y as f64 - 0.5).powi(2) + (e.z - t.z as f64 - 0.5).powi(2)) / 512.0;
            if c.rng().int((far + 2.0) as i32) == 0 || c.rng().int(n + 2) == 0 {
                hunts(c, &e);
                return;
            }
        }
    }
    if path_done(c) != Some(false) {
        let outer = crystals(c).is_some();
        round(c, 0, outer);
    }
    go_on(c);
}

/// `calculateViewVector`
fn view(pitch: f32, yaw: f32) -> [f64; 3] {
    let (f, f1) = (pitch * RAD, -yaw * RAD);
    let (cy, sy, cp, sp) = (cos(f1), sin(f1), cos(f), sin(f));
    [(sy * cp) as f64, -sp as f64, (cy * cp) as f64]
}

/// Which way its body points, flat.
fn heading(yaw: f32, y: f64) -> [f64; 3] {
    let (s, k) = (sin(yaw * RAD) as f64, -cos(yaw * RAD) as f64);
    let l = (s * s + y * y + k * k).sqrt();
    if l < 1.0e-5 { [0.0; 3] } else { [s / l, y / l, k / l] }
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1.0e-5 { [0.0; 3] } else { v.map(|x| x / l) }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn strafing(c: &mut Cx) {
    let Some(t) = d(c).victim.and_then(|v| c.ent(v)) else {
        enter(c, HOLDING);
        return;
    };
    let p = c.pos();
    if path_done(c) == Some(true) {
        let far = ((t.x - p[0]).powi(2) + (t.z - p[2]).powi(2)).sqrt();
        dm(c).target = Some([t.x, t.y + (0.4f32 as f64 + far / 80.0 - 1.0).min(10.0), t.z]);
    }
    if arrived(c) {
        if path_done(c) != Some(false) {
            let outer = crystals(c).is_some_and(|n| n > 0);
            round(c, 1, outer);
        }
        go_on(c);
    }
    if t.dist2(p) >= 4096.0 || !c.sees(&t) {
        let s = dm(c);
        s.time = (s.time - 1).max(0);
        return;
    }
    dm(c).time += 1;
    let yaw = c.m().yaw;
    let f = dot(heading(yaw, 0.0), unit([t.x - p[0], 0.0, t.z - p[2]])) as f32;
    let f = ((f as f64).acos() * 180.0 / std::f32::consts::PI as f64) as f32 + 0.5;
    if d(c).time < 5 || !(0.0..10.0).contains(&f) {
        return;
    }
    let v = view(0.0, yaw);
    let h = d(c).parts[HEAD];
    let at = [h[0] - v[0], h[1] + 0.5 + 0.5, h[2] - v[2]];
    let way = unit([t.x - at[0], t.y + t.h * 0.5 - at[1], t.z - at[2]]);
    if !c.m().ext.as_ref().is_some_and(|e| e.silent) {
        let b = c.block();
        c.g.level_event(c.dim, 1017, b, 0, false, c.rt.compression());
    }
    projectile(c, at, way.map(|k| k * 0.1), 0.0, ProjectileKind::DragonFireball, ItemStack::EMPTY);
    enter(c, HOLDING);
}

fn approaching(c: &mut Cx) {
    if !arrived(c) {
        return;
    }
    if path_done(c) != Some(false) {
        let at = closest_to_me(c);
        let t = top(c);
        let to = match nearest_player(c, blind(), [t.x as f64, t.y as f64, t.z as f64], |_| true) {
            Some(e) => {
                let v = unit([e.x, 0.0, e.z]);
                closest(c, [-v[0] * 40.0, 105.0, -v[2] * 40.0])
            }
            None => closest(c, [40.0, t.y as f64, 0.0]),
        };
        let p = find_path(c, at, to, Some([t.x, t.y, t.z]));
        set_path(c, p, true);
    }
    go_on(c);
    if path_done(c) == Some(true) {
        enter(c, LANDING);
    }
}

fn taking_off(c: &mut Cx) {
    if !d(c).first && d(c).path.is_some() {
        let t = top(c);
        if dist2([t.x as f64 + 0.5, t.y as f64 + 0.5, t.z as f64 + 0.5], c.pos()) >= 100.0 {
            enter(c, HOLDING);
        }
        return;
    }
    dm(c).first = false;
    let at = closest_to_me(c);
    // getHeadLookVector
    let t = top(c);
    let far = dist2([t.x as f64 + 0.5, t.y as f64 + 0.5, t.z as f64 + 0.5], c.pos()).sqrt() as f32;
    let f = 6.0 / (far / 4.0).max(1.0);
    let v = view(-f * 1.5 * 5.0, c.m().yaw);
    let to = closest(c, [-v[0] * 40.0, 105.0, -v[2] * 40.0]) as i32;
    let to = if crystals(c).is_some_and(|n| n > 0) { to.rem_euclid(12) } else { ((to - 12) & 7) + 12 };
    let p = find_path(c, at, to as usize, None);
    let some = p.is_some();
    set_path(c, p, true);
    if some {
        go_on(c);
    }
}

fn flaming(c: &mut Cx) {
    let s = dm(c);
    s.time += 1;
    if s.time >= 200 {
        let next = if s.flames >= 4 { TAKEOFF } else { SCANNING };
        enter(c, next);
        return;
    }
    if s.time != 10 {
        return;
    }
    let h = s.parts[HEAD];
    let p = c.pos();
    let v = unit([h[0] - p[0], 0.0, h[2] - p[2]]);
    let (x, z, top) = (h[0] + v[0] * 5.0 / 2.0, h[2] + v[2] * 5.0 / 2.0, h[1] + 0.5);
    let mut y = top;
    while blocks::is_air(c.state(BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32))) {
        y -= 1.0;
        if y < 0.0 {
            y = top;
            break;
        }
    }
    let id = c.id;
    let flame = c.rt.spread_breath(c.g, c.dim, [x, y.floor() + 1.0, z], Some(id), 5.0, 200, 0.0, 0);
    dm(c).flame = Some(flame);
}

fn scanning(c: &mut Cx) {
    let s = dm(c);
    s.time += 1;
    let time = s.time;
    let p = c.pos();
    if let Some(e) = nearest_player(c, COMBAT.range(20.0), p, |e| (e.y - p[1]).abs() <= 10.0) {
        if time > 25 {
            enter(c, ATTACKING);
            return;
        }
        let yaw = c.m().yaw;
        let f = dot(heading(yaw, 0.0), unit([e.x - p[0], 0.0, e.z - p[2]])) as f32;
        let f = ((f as f64).acos() * 180.0 / std::f32::consts::PI as f64) as f32 + 0.5;
        if (0.0..=10.0).contains(&f) {
            return;
        }
        let h = d(c).parts[HEAD];
        let (dx, dz) = (e.x - h[0], e.z - h[2]);
        let turn = 180.0 - atan2(dx, dz) * 180.0 / std::f32::consts::PI as f64 - yaw as f64;
        let turn = ((turn + 180.0).rem_euclid(360.0) - 180.0).clamp(-100.0, 100.0);
        let far = (dx * dx + dz * dz).sqrt() as f32 + 1.0;
        let s = dm(c);
        s.turn = s.turn * 0.8 + turn as f32 * (0.7 / far.min(40.0) / far);
        let by = s.turn;
        c.mm().yaw += by;
    } else if time >= 100 {
        let e = nearest_player(c, COMBAT.range(150.0), p, |_| true);
        enter(c, TAKEOFF);
        if let Some(e) = e {
            enter(c, CHARGING);
            dm(c).target = Some(e.pos());
        }
    }
}

/// `doServerTick` of the phase
fn act(c: &mut Cx) {
    match d(c).phase {
        HOLDING => holding(c),
        STRAFE => strafing(c),
        APPROACH => approaching(c),
        LANDING => {
            let t = top(c);
            let to = *dm(c).target.get_or_insert([t.x as f64 + 0.5, t.y as f64, t.z as f64 + 0.5]);
            if dist2(to, c.pos()) < 1.0 {
                dm(c).flames = 0;
                enter(c, SCANNING);
            }
        }
        TAKEOFF => taking_off(c),
        FLAMING => flaming(c),
        SCANNING => scanning(c),
        ATTACKING => {
            let s = dm(c);
            s.time += 1;
            if s.time > 40 {
                enter(c, FLAMING);
            }
        }
        CHARGING => {
            let lost = d(c).target.is_none_or(|t| !(100.0..=22500.0).contains(&dist2(t, c.pos())));
            let s = dm(c);
            if s.target.is_none() {
                enter(c, HOLDING);
            } else if s.time > 0 {
                s.time += 1;
                if s.time > 10 {
                    enter(c, HOLDING);
                } else if lost {
                    s.time += 1;
                }
            } else if lost {
                s.time += 1;
            }
        }
        DYING => {
            let y = c.w().height(HeightmapKind::MotionBlocking, 0, 0);
            let to = *dm(c).target.get_or_insert([0.5, y as f64, 0.5]);
            let near = !(100.0..=22500.0).contains(&dist2(to, c.pos()));
            c.mm().health = if near { 0.0 } else { 1.0 };
        }
        _ => {
            let p = c.pos();
            dm(c).target.get_or_insert(p);
        }
    }
}

fn fly(c: &mut Cx) {
    let s = d(c);
    let Some(to) = s.target.filter(|_| s.phase != HOVER) else { return };
    let phase = s.phase;
    let speed = match phase {
        LANDING => 1.5f32,
        CHARGING | DYING => 3.0,
        _ => 0.6,
    } as f64;
    let p = c.pos();
    let v = c.vel();
    let (dx, dy, dz) = (to[0] - p[0], to[1] - p[1], to[2] - p[2]);
    let far = dx * dx + dy * dy + dz * dz;
    let flat = (dx * dx + dz * dz).sqrt();
    let dy = if flat > 0.0 { (dy / flat).clamp(-speed, speed) } else { dy };
    let pace = (v[0] * v[0] + v[2] * v[2]).sqrt() as f32 + 1.0;
    c.set_vel([v[0], v[1] + dy * 0.01, v[2]]);
    c.mm().yaw = wrap(c.m().yaw);
    let yaw = c.m().yaw;
    let way = unit([to[0] - p[0], to[1] - p[1], to[2] - p[2]]);
    let nose = heading(yaw, c.vel()[1]);
    let max = ((dot(nose, way) as f32 + 0.5) / 1.5).max(0.0);
    if dx.abs() > 1.0e-5f32 as f64 || dz.abs() > 1.0e-5f32 as f64 {
        let f = wrap(180.0 - atan2(dx, dz) as f32 * (180.0 / std::f32::consts::PI) - yaw).clamp(-50.0, 50.0);
        let turn = if phase == LANDING { pace.min(40.0) / pace } else { 0.7 / pace.min(40.0) / pace };
        let s = dm(c);
        s.turn = s.turn * 0.8 + f * turn;
        let by = s.turn * 0.1;
        c.mm().yaw += by;
    }
    let f = (2.0 / (far + 1.0)) as f32;
    move_relative(c, 0.06 * (max * f + (1.0 - f)), [0.0, 0.0, -1.0]);
    let k = if d(c).in_wall { 0.8f32 as f64 } else { 1.0 };
    let v = c.vel();
    let m = c.mm();
    (m.x, m.y, m.z) = (m.x + v[0] * k, m.y + v[1] * k, m.z + v[2] * k);
    let k = 0.8 + 0.15 * (dot(unit(v), nose) + 1.0) / 2.0;
    c.set_vel([v[0] * k, v[1] * 0.91f32 as f64, v[2] * k]);
}

fn place(c: &mut Cx, part: usize, off: [f64; 3]) {
    let p = c.pos();
    dm(c).parts[part] = [p[0] + off[0], p[1] + off[1], p[2] + off[2]];
}

fn part_box(c: &Cx, k: usize) -> Aabb {
    let p = d(c).parts[k];
    Aabb::of_entity(p[0], p[1], p[2], SIZES[k][0], SIZES[k][1])
}

/// Living things in a box which are not beyond it all.
fn those_in(c: &Cx, b: &Aabb) -> Vec<Ent> {
    c.mobs_in(b).chain(c.players().filter(|p| p.alive && p.bb().intersects(b))).filter(|e| !e.player || e.gamemode != 1 && e.gamemode != 3).collect()
}

/// `knockBack`: its wings throw everybody away.
fn sweep(c: &mut Cx, k: usize) {
    let b = part_box(c, k).inflate(4.0);
    let b = Aabb { min: [b.min[0], b.min[1], b.min[2]], max: [b.max[0], b.max[1] - 4.0, b.max[2]] };
    let mid = d(c).parts[BODY];
    let sits = d(c).sits();
    for e in those_in(c, &b) {
        let (dx, dz) = (e.x - mid[0], e.z - mid[2]);
        let r = (dx * dx + dz * dz).max(0.1);
        let v = [dx / r * 4.0, 0.2f32 as f64, dz / r * 4.0];
        let last = if e.player {
            c.g.shift_player(e.id, v);
            c.g.players.get(&e.id).and_then(|p| p.last_hurt_by)
        } else if let Some(i) = super::index_of(c.g, e.id) {
            let m = &mut c.g.mobs[i];
            (m.vx, m.vy, m.vz) = (m.vx + v[0], m.vy + v[1], m.vz + v[2]);
            m.last_hurt_by
        } else {
            continue;
        };
        if !sits && last.is_none_or(|l| l.1 + 2 < c.now) {
            c.hurt(&e, 5.0, "mob_attack");
            c.sync();
            c.post_attack(e.id);
        }
    }
}

fn bite(c: &mut Cx, k: usize) {
    let b = part_box(c, k).inflate(1.0);
    for e in those_in(c, &b) {
        c.hurt(&e, 10.0, "mob_attack");
        c.sync();
        c.post_attack(e.id);
    }
}

/// `checkWalls`: whether something it cannot break is in its way.
fn break_through(c: &mut Cx, k: usize) -> bool {
    let b = part_box(c, k);
    let (lo, hi) = (b.min.map(|v| v.floor() as i32), b.max.map(|v| v.floor() as i32));
    let griefs = c.mob_griefing();
    let (mut stuck, mut l) = (false, Vec::new());
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let p = BlockPos::new(x, y, z);
                let st = c.state(p);
                if blocks::is_air(st) || tagged(st, "dragon_transparent") {
                    continue;
                }
                if griefs && !tagged(st, "dragon_immune") {
                    l.push((p, st));
                } else {
                    stuck = true;
                }
            }
        }
    }
    if l.is_empty() {
        return stuck;
    }
    for (p, st) in l {
        let left = if atomic_data::is_waterlogged(st) { blocks::WATER } else { blocks::AIR };
        c.set_block(p, left, 3);
    }
    let mut any = |k: usize| lo[k] + c.rng().int(hi[k] - lo[k] + 1);
    let p = BlockPos::new(any(0), any(1), any(2));
    c.g.level_event(c.dim, 2008, p, 0, false, c.rt.compression());
    stuck
}

/// `checkCrystals`: the nearest one heals it.
fn heal(c: &mut Cx) {
    if let Some(id) = d(c).crystal {
        if !c.g.generic_entities.iter().any(|e| e.entity_id == id) {
            dm(c).crystal = None;
        } else if c.ai().tick_count % 10 == 0 {
            let most = c.attr(attr::MAX_HEALTH) as f32;
            let m = c.mm();
            if m.health < most {
                m.health = (m.health + 1.0).min(most);
            }
        }
    }
    if c.rng().int(10) == 0 {
        let b = c.bb().inflate(32.0);
        let p = c.pos();
        let near = |e: &&crate::mob_ai::GenericEntity| e.dimension == c.dim && e.kind() == "end_crystal" && Aabb::of_entity(e.x, e.y, e.z, 2.0, 2.0).intersects(&b);
        let l = c.g.generic_entities.iter().filter(near).min_by(|a, b| dist2([a.x, a.y, a.z], p).total_cmp(&dist2([b.x, b.y, b.z], p)));
        let id = l.map(|e| e.entity_id);
        dm(c).crystal = id;
    }
}

/// `EnderDragon.tick`
pub fn tick(c: &mut Cx, no_ai: bool) {
    let p = c.pos();
    c.mm().keep_mut().dragon.get_or_insert_with(Default::default);
    let a = c.aim();
    a.tick_count += 1;
    a.old = p;
    a.seen.clear();
    a.unsent = true;
    if c.m().health <= 0.0 {
        dies(c);
        return;
    }
    super::sounds::ambient(c);
    heal(c);
    let yaw = wrap(c.m().yaw);
    c.mm().yaw = yaw;
    if no_ai {
        return;
    }
    dm(c).record(p[1], yaw);
    let phase = d(c).phase;
    act(c);
    if d(c).phase != phase {
        act(c);
    }
    fly(c);
    let yaw = c.m().yaw;
    let a = c.aim();
    (a.head_yaw, a.body_yaw) = (yaw, yaw);
    // Where its parts are
    let s = d(c);
    let bend = (s.sample(5).0 - s.sample(10).0) as f32 * 10.0 * RAD;
    let (co, si) = (cos(bend), sin(bend));
    let (sy, cy) = (sin(yaw * RAD), cos(yaw * RAD));
    place(c, BODY, [(sy * 0.5) as f64, 0.0, (-cy * 0.5) as f64]);
    place(c, WINGS[0], [(cy * 4.5) as f64, 2.0, (sy * 4.5) as f64]);
    place(c, WINGS[1], [(cy * -4.5) as f64, 2.0, (sy * -4.5) as f64]);
    if c.m().invulnerable_ticks <= 10 {
        sweep(c, WINGS[0]);
        sweep(c, WINGS[1]);
        bite(c, HEAD);
        bite(c, NECK);
    }
    let s = d(c);
    let lean = yaw * RAD - s.turn * 0.01;
    let (sh, ch) = (sin(lean), cos(lean));
    let up = if s.sits() { -1.0f32 } else { (s.sample(5).0 - s.sample(0).0) as f32 };
    place(c, HEAD, [(sh * 6.5 * co) as f64, (up + si * 6.5) as f64, (-ch * 6.5 * co) as f64]);
    place(c, NECK, [(sh * 5.5 * co) as f64, (up + si * 5.5) as f64, (-ch * 5.5 * co) as f64]);
    let mid = d(c).sample(5);
    for i in 0..3 {
        let s = d(c).sample(12 + i as i32 * 2);
        let f = yaw * RAD + wrap(s.1 - mid.1) * RAD;
        let (sf, cf) = (sin(f), cos(f));
        let far = (i + 1) as f32 * 2.0;
        let off = [-(sy * 1.5 + sf * far) * co, 0.0, (cy * 1.5 + cf * far) * co];
        place(c, TAIL + i, [off[0] as f64, s.0 - mid.0 - ((far + 1.5) * si) as f64 + 1.5, off[2] as f64]);
    }
    let mut stuck = false;
    for k in [HEAD, NECK, BODY] {
        stuck |= break_through(c, k);
    }
    dm(c).in_wall = stuck;
    let i = c.i;
    c.rt.fight_sees(c.g, i);
}

/// `tickDeath`
fn dies(c: &mut Cx) {
    let i = c.i;
    c.rt.fight_sees(c.g, i);
    let s = dm(c);
    s.death_time += 1;
    let (time, xp) = (s.death_time, s.xp);
    let p = c.pos();
    let at = (p[0], p[1], p[2]);
    if time > 150 && time % 5 == 0 {
        c.rt.award_xp_locked(c.g, c.dim, at, (xp as f32 * 0.08).floor() as i32);
    }
    if time == 1 && !c.m().ext.as_ref().is_some_and(|e| e.silent) {
        // Everybody hears it, from its side of the world.
        let far = (c.g.settings.view_distance as f64) * 16.0;
        for q in c.g.players.values() {
            let (dx, dz) = (p[0] - q.x, p[2] - q.z);
            let l = dx * dx + dz * dz;
            let (x, z) = if l > far * far { (q.x + dx / l.sqrt() * far, q.z + dz / l.sqrt() * far) } else { (p[0], p[2]) };
            let b = BlockPos::new(x as i32, p[1] as i32, z as i32);
            let _ = q.tx.try_send(atomic_protocol::packets::encode_level_event(1028, b, 0, true, c.rt.compression()));
        }
    }
    let up = 0.1f32 as f64;
    c.mm().y += up;
    dm(c).parts.iter_mut().for_each(|p| p[1] += up);
    if time >= 200 {
        c.rt.award_xp_locked(c.g, c.dim, at, (xp as f32 * 0.2).floor() as i32);
        c.rt.slay(c.g, i, false);
    }
}

impl TenantRuntime {
    /// `EnderDragon.kill` and the end of its death: it is gone at once.
    pub(crate) fn slay(&self, g: &mut TenantInner, i: usize, killed: bool) {
        if killed {
            self.fight_sees(g, i);
        }
        let m = g.mobs.remove(i);
        g.game_event(m.dimension, Event::EntityDie, [m.x, m.y, m.z], m.entity_id, 0);
        if let Some(f) = state(&m).and_then(|s| s.flame) {
            g.generic_entities.retain(|e| e.entity_id != f);
        }
        self.dragon_killed(g, &m);
        g.survival_dirty = true;
    }

    /// `EnderDragon.hurt(part, source, amount)`
    pub(super) fn hurt_dragon(&self, g: &mut TenantInner, i: usize, amount: f32, dtype: i32, from: &Blame) -> crate::vanilla::cmd_misc::MobHurt {
        let none = crate::vanilla::cmd_misc::MobHurt::default();
        g.mobs[i].keep_mut().dragon.get_or_insert_with(Default::default);
        let Some(s) = state(&g.mobs[i]) else { return none };
        let (phase, sits) = (s.phase, s.sits());
        if phase == DYING {
            return none;
        }
        let mut amount = amount;
        if sits && phase != HOVER {
            // Arrows burn off a sitting one.
            let hit = |a: &&mut crate::mob_ai::ArrowProjectile| from.direct == Some(a.entity_id) && matches!(a.kind, ProjectileKind::Arrow { .. } | ProjectileKind::Trident { .. } | ProjectileKind::WindCharge);
            if let Some(a) = g.arrows.iter_mut().find(hit) {
                a.fire = true;
                amount = 0.0;
            }
        }
        if from.part != Some(HEAD as u8) {
            amount = amount / 4.0 + amount.min(1.0);
        }
        if amount < 0.01 {
            return none;
        }
        let hit = crate::vanilla::cmd_misc::MobHurt { hurt: true, ..none };
        let player = from.by.is_some_and(|b| g.players.contains_key(&b));
        if !player && damage_tags(dtype) & tag::ALWAYS_HURTS_ENDER_DRAGONS == 0 {
            return hit;
        }
        let before = g.mobs[i].health;
        let inner = Blame { part: Some(u8::MAX), ..*from };
        let r = self.hurt_mob_at(g, i, amount, dtype, &inner);
        if r.died {
            self.dragon_falls(g, i, from.by);
        }
        if g.mobs[i].health <= 0.0 && !sits {
            g.mobs[i].health = 1.0;
            set_phase(self, g, i, DYING);
        }
        let m = &mut g.mobs[i];
        let (lost, most) = (before - m.health, m.max_health());
        if let Some(s) = state_mut(m).filter(|s| s.sits()) {
            s.sitting_damage += lost;
            if s.sitting_damage > 0.25 * most {
                s.sitting_damage = 0.0;
                set_phase(self, g, i, TAKEOFF);
            }
        }
        hit
    }

    /// `LivingEntity.die` of a dragon, which goes on for a while.
    fn dragon_falls(&self, g: &mut TenantInner, i: usize, by: Option<i32>) {
        let (id, now) = (g.mobs[i].entity_id, g.meta.world_age.max(0) as u64);
        if state(&g.mobs[i]).is_none_or(|s| s.xp > 0 || s.killer.is_some()) {
            return;
        }
        let credit = by.filter(|a| g.players.contains_key(a)).or_else(|| g.mobs[i].hurt_by_player.filter(|p| now.saturating_sub(p.1) < 100).map(|p| p.0));
        if let Some(p) = credit {
            self.award_kill(g, p, None);
            if by == Some(p) {
                self.award_stat(g, p, crate::vanilla::stats::KILLED, g.mobs[i].entity_type_id, 1);
            }
            let e = crate::vanilla::advancements::mob_subject(&g.mobs[i]);
            let kind = g.mobs[i].last_damage.map_or(18, |d| d.0);
            self.criterion_blow(g, p, "player_killed_entity", &e, kind, 0.0);
        }
        g.entity_event(Event::EntityDie, id, id);
        g.to_watchers(id, atomic_protocol::packets::encode_entity_event(id, 3, self.compression()));
        let first = g.state.fight.as_ref().is_some_and(|f| f.dragon == Some(g.mobs[i].uuid) && !f.previously_killed);
        let loot = g.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_MOB_LOOT);
        if let Some(s) = state_mut(&mut g.mobs[i]) {
            s.killer = by.or(Some(-1));
            s.xp = if !loot { 0 } else if first { 12000 } else { 500 };
        }
    }

    /// `EnderDragon.onCrystalDestroyed`
    pub(crate) fn dragon_loses_crystal(&self, g: &mut TenantInner, i: usize, crystal: i32, at: [f64; 3], by: Option<i32>) {
        let (id, dim, now) = (g.mobs[i].entity_id, g.mobs[i].dimension, g.meta.world_age.max(0) as u64);
        let interner = self.interner.clone();
        let mut c = Cx { rt: self, g, interner: &interner, id, i, dim, now };
        if c.m().ai.is_none() || state(c.m()).is_none() {
            return;
        }
        let corner = at.map(f64::floor);
        let by = by.filter(|b| c.g.players.contains_key(b));
        let who = match by {
            Some(b) => c.ent(b),
            // Nobody in particular looks for whoever is near the crystal.
            None => {
                let l: Vec<Ent> = c.players().filter(|p| p.alive && p.vulnerable_player() && p.dist2(corner) < 4096.0).collect();
                l.into_iter().min_by(|a, b| a.dist2(corner).total_cmp(&b.dist2(corner)))
            }
        };
        if d(&c).crystal == Some(crystal) {
            let from = Blame { by: who.map(|w| w.id), direct: Some(crystal), at: Some(at), part: Some(HEAD as u8), ..Blame::default() };
            let kind = crate::vanilla::living::damage_id(if who.is_some() { "player_explosion" } else { "explosion" });
            c.rt.hurt_mob_at(c.g, i, 10.0, kind, &from);
        }
        if d(&c).phase == HOLDING {
            if let Some(e) = who.filter(Ent::vulnerable_player) {
                hunts(&mut c, &e);
            }
        }
    }
}

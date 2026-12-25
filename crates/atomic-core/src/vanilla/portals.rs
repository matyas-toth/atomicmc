//! Travelling between dimensions: nether portals, end portals and end gateways (`PortalProcessor`,
//! `NetherPortalBlock`, `EndPortalBlock`, `EndGatewayBlock`, `PortalForcer`).
//!
//! Who stands in a portal is kept in a side table, so entities that never see one carry nothing.
//! The other side may not be generated yet; the traveller waits in the portal until it is, and
//! the tick goes on for everybody else.

use super::entity_nbt::be_nbt;
use super::nbt::Tag;
use super::player_move::{relative, send_teleport};
use super::riding::{body, Body};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::block_state::{get_property, with_property};
use atomic_data::state_bits;
use atomic_protocol::packets::{encode_block_event, encode_game_event, encode_level_event};
use atomic_protocol::types::BlockPos;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::overlay::TenantWorld;
use atomic_world::section::SectionInterner;
use atomic_world::{blocks, ChunkPos, Dimension};
use rustc_hash::FxHashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Nether,
    End,
    Gateway,
}

/// `PortalProcessor`
#[derive(Debug, Clone, Copy)]
struct Travel {
    gate: Gate,
    at: BlockPos,
    time: i32,
    inside: bool,
}

/// What an entity has to do with portals: the one it stands in and `portalCooldown`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Crossing {
    travel: Option<Travel>,
    pub cooldown: i32,
}

#[derive(Debug, Default)]
pub struct Portals {
    pub crossings: FxHashMap<i32, Crossing>,
}

/// Where a portal leads.
enum Exit {
    Nowhere,
    /// The terrain there is still being made.
    Later,
    To(Transition),
}

#[derive(Debug, Clone, Copy)]
struct Transition {
    dim: Dimension,
    pos: [f64; 3],
    rot: (f32, f32),
    /// [`relative`] flags
    rel: u32,
    sound: bool,
}

/// `Relative.ROTATE_DELTA`
const ROTATE_DELTA: u32 = 256;
const DELTA: u32 = relative::DELTA | ROTATE_DELTA;
const ROTATION: u32 = relative::Y_ROT | relative::X_ROT;

static GATES: LazyLock<Vec<(u16, Gate)>> = LazyLock::new(|| {
    let x = atomic_data::default_state_by_name("nether_portal").unwrap_or(0);
    let mut l = vec![(x, Gate::Nether)];
    l.extend(["x", "z"].iter().filter_map(|a| with_property(x, "axis", a)).filter(|s| *s != x).map(|s| (s, Gate::Nether)));
    l.extend(atomic_data::default_state_by_name("end_portal").map(|s| (s, Gate::End)));
    l.extend(atomic_data::default_state_by_name("end_gateway").map(|s| (s, Gate::Gateway)));
    l
});

fn gate_of(st: u16) -> Option<Gate> {
    if blocks::is_air(st) {
        return None;
    }
    GATES.iter().find(|g| g.0 == st).map(|g| g.1)
}

/// The portal a box touches.
fn touched(w: &TenantWorld, b: &Aabb) -> Option<(Gate, BlockPos)> {
    let r = |i: usize| (b.min[i] + 1.0e-5).floor() as i32..=(b.max[i] - 1.0e-5).floor() as i32;
    for x in r(0) {
        for y in r(1) {
            for z in r(2) {
                let p = BlockPos::new(x, y, z);
                let Some(g) = gate_of(w.get_block(p)) else { continue };
                // The end portal is a sheet between 6 and 12 sixteenths of the block.
                if g != Gate::End || b.max[1] > y as f64 + 0.375 && b.min[1] < y as f64 + 0.75 {
                    return Some((g, p));
                }
            }
        }
    }
    None
}

/// `BlockUtil.FoundRectangle`
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rect {
    min: BlockPos,
    w: i32,
    h: i32,
}

fn along(p: BlockPos, x_axis: bool, n: i32, up: i32) -> BlockPos {
    if x_axis {
        BlockPos::new(p.x + n, p.y + up, p.z)
    } else {
        BlockPos::new(p.x, p.y + up, p.z + n)
    }
}

/// `BlockUtil.getLargestRectangleAround` with 21 as the limit both ways.
fn largest_rectangle(c: BlockPos, x_axis: bool, is: impl Fn(BlockPos) -> bool) -> Rect {
    let limit = |n: i32, step: (i32, i32), max: i32| {
        (0..max).take_while(|i| is(along(c, x_axis, n + step.0 * (i + 1), step.1 * (i + 1)))).count() as i32
    };
    let (left, right) = (limit(0, (-1, 0), 21), limit(0, (1, 0), 21));
    let n = (left + 1 + right) as usize;
    let mut bounds = vec![(0, 0); n];
    let mid = left as usize;
    bounds[mid] = (limit(0, (0, -1), 21), limit(0, (0, 1), 21));
    for i in 1..=mid {
        let b = bounds[mid + 1 - i];
        bounds[mid - i] = (limit(-(i as i32), (0, -1), b.0), limit(-(i as i32), (0, 1), b.1));
    }
    for i in 1..=right as usize {
        let b = bounds[mid + i - 1];
        bounds[mid + i] = (limit(i as i32, (0, -1), b.0), limit(i as i32, (0, 1), b.1));
    }
    let base = bounds[mid].0;
    let mut best = (0, 0, 0, 0);
    let mut heights = vec![0; n];
    for y in (0..=base).rev() {
        for (h, b) in heights.iter_mut().zip(&bounds) {
            let (lo, hi) = (base - b.0, base + b.1);
            *h = if (lo..=hi).contains(&y) { hi + 1 - y } else { 0 };
        }
        let (from, to, h) = max_rectangle(&heights);
        let w = 1 + to - from;
        if w * h > best.2 * best.3 {
            best = (from, y, w, h);
        }
    }
    Rect { min: along(c, x_axis, best.0 - left, best.1 - base), w: best.2, h: best.3 }
}

/// `BlockUtil.getMaxRectangleLocation`: `(first, last, height)`.
fn max_rectangle(heights: &[i32]) -> (i32, i32, i32) {
    let (mut from, mut to, mut best) = (0i32, 0i32, 0);
    let mut stack = vec![0usize];
    for i in 1..=heights.len() {
        let h = heights.get(i).copied().unwrap_or(0);
        while let Some(&t) = stack.last() {
            let top = heights[t];
            if h >= top {
                stack.push(i);
                break;
            }
            stack.pop();
            let start = stack.last().map_or(0, |s| *s as i32 + 1);
            if top * (i as i32 - start) > best * (to - from) {
                (to, from, best) = (i as i32, start, top);
            }
        }
        if stack.is_empty() {
            stack.push(i);
        }
    }
    (from, to - 1, best)
}

/// `PortalShape.getRelativePosition`
fn relative_position(r: &Rect, x_axis: bool, pos: [f64; 3], w: f64, h: f64) -> [f64; 3] {
    let (dw, dh) = (r.w as f64 - w, r.h as f64 - h);
    let (a, across, ma, mc) = if x_axis { (pos[0], pos[2], r.min.x, r.min.z) } else { (pos[2], pos[0], r.min.z, r.min.x) };
    let x = if dw > 0.0 { ((a - (ma as f64 + w / 2.0)) / dw).clamp(0.0, 1.0) } else { 0.5 };
    let y = if dh > 0.0 { ((pos[1] - r.min.y as f64) / dh).clamp(0.0, 1.0) } else { 0.0 };
    [x, y, across - (mc as f64 + 0.5)]
}

/// `PortalShape.findCollisionFreePosition`: the nearest place up to a block higher where an
/// entity of this size fits.
fn free_position(w: &TenantWorld, pos: [f64; 3], wd: f64, h: f64) -> [f64; 3] {
    if wd > 4.0 || h > 4.0 {
        return pos;
    }
    let c = [pos[0], pos[1] + h / 2.0, pos[2]];
    let e = 1.0e-6;
    let lo = [c[0] - wd / 2.0 - e, c[1] - e, c[2] - wd / 2.0 - e];
    let hi = [c[0] + wd / 2.0 + e, c[1] + 1.0 + e, c[2] + wd / 2.0 + e];
    let half = [wd / 2.0, h / 2.0, wd / 2.0];
    let around = Aabb { min: [lo[0] - wd, lo[1] - h, lo[2] - wd], max: [hi[0] + wd, hi[1] + h, hi[2] + wd] };
    let walls: Vec<([f64; 3], [f64; 3])> = block_collisions(w, &around)
        .iter()
        .map(|b| (std::array::from_fn(|i| b.min[i] - half[i]), std::array::from_fn(|i| b.max[i] + half[i])))
        .collect();
    // Cut the room along every wall and take the free piece that is nearest.
    let cuts: [Vec<f64>; 3] = std::array::from_fn(|i| {
        let mut l: Vec<f64> = walls.iter().flat_map(|w| [w.0[i], w.1[i]]).filter(|v| *v > lo[i] && *v < hi[i]).chain([lo[i], hi[i]]).collect();
        l.sort_by(f64::total_cmp);
        l.dedup();
        l
    });
    let mut best: Option<(f64, [f64; 3])> = None;
    for x in cuts[0].windows(2) {
        for y in cuts[1].windows(2) {
            for z in cuts[2].windows(2) {
                let mid = [(x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0, (z[0] + z[1]) / 2.0];
                if walls.iter().any(|w| (0..3).all(|i| mid[i] > w.0[i] && mid[i] < w.1[i])) {
                    continue;
                }
                let q = [c[0].clamp(x[0], x[1]), c[1].clamp(y[0], y[1]), c[2].clamp(z[0], z[1])];
                let d: f64 = (0..3).map(|i| (q[i] - c[i]).powi(2)).sum();
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, q));
                }
            }
        }
    }
    best.map_or(pos, |b| [b.1[0], b.1[1] - h / 2.0, b.1[2]])
}

fn replaceable(w: &TenantWorld, p: BlockPos) -> bool {
    let st = w.get_block(p);
    (blocks::is_air(st) || state_bits::replaceable(st)) && state_bits::fluid_kind(st) == 0
}

fn indestructible(st: u16) -> bool {
    matches!(
        atomic_data::block_def_for_state(st).name,
        "barrier" | "bedrock" | "end_portal_frame" | "end_portal" | "end_gateway" | "command_block" | "repeating_command_block" | "chain_command_block"
            | "structure_block" | "jigsaw"
    )
}

/// `PortalForcer.canHostFrame`
fn hosts_frame(w: &TenantWorld, p: BlockPos, x_axis: bool, off: i32) -> bool {
    // Clockwise of east is south, of south is west.
    let side = |q: BlockPos| if x_axis { BlockPos::new(q.x, q.y, q.z + off) } else { BlockPos::new(q.x - off, q.y, q.z) };
    (-1..3).all(|i| {
        (-1..4).all(|y| {
            let q = side(along(p, x_axis, i, y));
            let st = w.get_block(q);
            !indestructible(st) && if y < 0 { state_bits::legacy_solid(st) } else { replaceable(w, q) }
        })
    })
}

/// `BlockPos.spiralAround(center, size, EAST, SOUTH)`
fn spiral(c: BlockPos, size: i32) -> Vec<(i32, i32)> {
    const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let (mut x, mut z) = (c.x, c.z + 1);
    let (mut leg, mut leg_size, mut index) = (-1i32, 0, 0);
    let mut out = Vec::new();
    loop {
        let d = DIRS[((leg + 4) % 4) as usize];
        (x, z) = (x + d.0, z + d.1);
        if index >= leg_size {
            if leg >= 4 * size {
                return out;
            }
            leg += 1;
            index = 0;
            leg_size = leg / 2 + 1;
        }
        index += 1;
        out.push((x, z));
    }
}

/// All chunks within some blocks exist; asks for those that do not.
fn ready(w: &TenantWorld, p: BlockPos, r: i32) -> bool {
    let (a, b) = (ChunkPos::from_block(p.x - r, p.z - r), ChunkPos::from_block(p.x + r, p.z + r));
    let mut all = true;
    for x in a.x..=b.x {
        for z in a.z..=b.z {
            let c = ChunkPos::new(x, z);
            all &= w.is_ready(c) || w.source.request(c).is_some();
        }
    }
    all
}

/// Limits of the world: border and `clampToBounds`.
#[derive(Clone, Copy)]
struct Bounds([f64; 4]);

impl Bounds {
    fn of(g: &TenantInner) -> Self {
        let b = g.state.border.unwrap_or_default();
        let h = b.size() / 2.0;
        Bounds([(b.x - h).max(-2.9999984e7), (b.x + h).min(2.9999984e7), (b.z - h).max(-2.9999984e7), (b.z + h).min(2.9999984e7)])
    }

    fn clamp(&self, x: f64, y: f64, z: f64) -> BlockPos {
        let b = self.0;
        BlockPos::new(x.max(b[0]).min(b[1] - 1.0e-5).floor() as i32, y.floor() as i32, z.max(b[2]).min(b[3] - 1.0e-5).floor() as i32)
    }

    fn has(&self, x: i32, z: i32) -> bool {
        let b = self.0;
        (x + 1) as f64 > b[0] && (x as f64) < b[1] && (z + 1) as f64 > b[2] && (z as f64) < b[3]
    }
}

fn rotate(v: [f64; 3], by: f32) -> [f64; 3] {
    let f = by * (std::f32::consts::PI / 180.0);
    let (c, s) = (f.cos() as f64, f.sin() as f64);
    [v[0] * c + v[2] * s, v[1], v[2] * c - v[0] * s]
}

/// Items at rest only look around every fourth tick.
fn item_moves(i: &crate::mob_ai::DroppedItemEntity) -> bool {
    !i.on_ground || i.vx * i.vx + i.vz * i.vz > 1.0e-5 || (i.tick_count as i32 + i.entity_id) % 4 == 0
}

macro_rules! each_thing {
    ($g:expr, $all:expr, $f:expr) => {
        $g.dropped_items.iter().filter(|e| $all || item_moves(e)).for_each(|e| $f(e.entity_id, e.dimension, [e.x, e.y, e.z], 0.25, 0.25));
        $g.primed_tnts.iter().for_each(|e| $f(e.entity_id, e.dimension, [e.x, e.y, e.z], 0.98, 0.98));
        $g.falling_blocks.iter().for_each(|e| $f(e.entity_id, e.dimension, [e.x, e.y, e.z], 0.98, 0.98));
        $g.xp_orbs.iter().for_each(|e| $f(e.entity_id, e.dimension, [e.x, e.y, e.z], 0.5, 0.5));
        $g.arrows.iter().filter(|e| !e.in_ground).for_each(|e| $f(e.entity_id, e.dimension, [e.x, e.y, e.z], 0.5, 0.5));
    };
}

macro_rules! move_thing {
    ($g:expr, $id:expr, $t:expr, $($list:ident),*) => {
        $(if let Some(e) = $g.$list.iter_mut().find(|e| e.entity_id == $id) {
            e.dimension = $t.dim;
            (e.x, e.y, e.z) = ($t.pos[0], $t.pos[1], $t.pos[2]);
            if $t.rel & ROTATE_DELTA != 0 && $t.rel & relative::Y_ROT != 0 {
                let v = rotate([e.vx, e.vy, e.vz], -$t.rot.0);
                (e.vx, e.vy, e.vz) = (v[0], v[1], v[2]);
            }
            return;
        })*
    };
}

impl TenantRuntime {
    /// `Entity.handlePortal` and the blocks entities are inside of, for everything there is.
    pub(crate) fn tick_portals(&self, g: &mut TenantInner, interner: &SectionInterner) {
        let mut inside: Vec<(i32, Gate, BlockPos)> = Vec::new();
        {
            let g = &*g;
            let mut look = |id: i32, dim: Dimension, p: [f64; 3], w: f64, h: f64| {
                let Some(world) = g.world_for(dim) else { return };
                if let Some((gate, at)) = touched(world, &Aabb::of_entity(p[0], p[1], p[2], w, h)) {
                    inside.push((id, gate, at));
                }
            };
            for p in g.players.values().filter(|p| p.gamemode != 3 && !p.vitals.is_dead && !p.won) {
                let (w, h, _) = super::player_move::dims(p);
                look(p.entity_id, p.dimension, [p.x, p.y, p.z], w, h);
            }
            for m in g.mobs.iter().filter(|m| m.active_until as i64 >= g.meta.world_age && m.health > 0.0) {
                let (w, h, _) = crate::mob::dims(m);
                look(m.entity_id, m.dimension, [m.x, m.y, m.z], w, h);
            }
            for v in &g.vehicles {
                let d = &super::entity_data::VANILLA_ENTITY_TYPES[v.entity_type_id as usize];
                look(v.entity_id, v.dimension, [v.x, v.y, v.z], d.width as f64, d.height as f64);
            }
            each_thing!(g, false, look);
        }
        inside.retain(|i| g.vehicle_of(i.0).is_none());
        // Players leave at the start of their tick, everything else at the end of its own.
        for (id, gate, at) in &inside {
            if !g.players.contains_key(id) {
                self.enter_portal(g, *id, *gate, *at);
            }
        }
        let mut ids: Vec<i32> = g.portals.crossings.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            self.handle_portal(g, id, interner);
        }
        for (id, gate, at) in &inside {
            if g.players.contains_key(id) {
                self.enter_portal(g, *id, *gate, *at);
            }
        }
        if !g.block_entities.resting.is_empty() {
            let now = g.meta.world_age;
            g.block_entities.resting.retain(|_, t| *t > now);
        }
    }

    /// `getDimensionChangingDelay`
    fn portal_delay(&self, g: &TenantInner, id: i32) -> i32 {
        let first = g.riding.passengers(id).first();
        if g.arrows.iter().any(|a| a.entity_id == id) {
            return 2;
        }
        if g.vehicles.iter().any(|v| v.entity_id == id) || g.players.contains_key(&id) || first.is_some_and(|f| g.players.contains_key(f)) {
            10
        } else {
            300
        }
    }

    /// `entityInside` of the portal blocks, `setAsInsidePortal`
    fn enter_portal(&self, g: &mut TenantInner, id: i32, gate: Gate, at: BlockPos) {
        let kind = g.mobs.iter().find(|m| m.entity_id == id).map_or("", |m| m.def().name);
        if matches!(kind, "ender_dragon" | "wither") {
            return;
        }
        let Some(dim) = where_is(g, id).map(|b| b.0) else { return };
        if gate == Gate::Gateway {
            if g.block_entities.resting.contains_key(&(dim, at)) {
                return;
            }
            self.rest_gateway(g, dim, at);
        }
        if gate == Gate::End && dim == Dimension::TheEnd && g.players.get(&id).is_some_and(|p| !p.adv.seen_credits) {
            return self.win_game(g, id);
        }
        let delay = self.portal_delay(g, id);
        let c = g.portals.crossings.entry(id).or_default();
        if c.cooldown > 0 {
            c.cooldown = delay;
            return;
        }
        match &mut c.travel {
            Some(t) if t.gate == gate => {
                if !t.inside {
                    (t.at, t.inside) = (at, true);
                }
            }
            t => *t = Some(Travel { gate, at, time: 0, inside: true }),
        }
    }

    /// `TheEndGatewayBlockEntity.triggerCooldown`
    fn rest_gateway(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos) {
        g.block_entities.resting.insert((dim, at), g.meta.world_age + 40);
        let block = atomic_data::block_id_by_name("end_gateway").unwrap_or(0) as i32;
        g.broadcast_near(dim, at, 64.0, -1, encode_block_event(at, 1, 0, block, self.compression()));
    }

    fn handle_portal(&self, g: &mut TenantInner, id: i32, interner: &SectionInterner) {
        let Some(mut c) = g.portals.crossings.get(&id).copied() else { return };
        if where_is(g, id).is_none() {
            g.portals.crossings.remove(&id);
            return;
        }
        c.cooldown = (c.cooldown - 1).max(0);
        if let Some(mut t) = c.travel {
            let mut go = false;
            if t.inside {
                t.inside = false;
                let free = g.vehicle_of(id).is_none()
                    && g.players.get(&id).is_none_or(|p| !p.vitals.is_dead && p.sleep.bed.is_none())
                    && g.mobs.iter().find(|m| m.entity_id == id).is_none_or(|m| m.health > 0.0 && m.sleeping().is_none());
                if free {
                    go = t.time >= self.transition_time(g, id, t.gate);
                    t.time += 1;
                }
            } else {
                t.time = (t.time - 4).max(0);
            }
            if go {
                let old = c.cooldown;
                c.cooldown = self.portal_delay(g, id);
                match self.portal_exit(g, id, &t, interner) {
                    Exit::Later => {
                        t.time -= 1;
                        t.inside = true;
                        c.cooldown = old;
                    }
                    Exit::Nowhere => {}
                    Exit::To(to) => {
                        c.travel = Some(t);
                        g.portals.crossings.insert(id, c);
                        self.travel(g, id, to);
                        return;
                    }
                }
            }
            c.travel = (go || t.time > 0).then_some(t);
        }
        if c.travel.is_none() && c.cooldown == 0 {
            g.portals.crossings.remove(&id);
        } else {
            g.portals.crossings.insert(id, c);
        }
    }

    /// `Portal.getPortalTransitionTime`
    fn transition_time(&self, g: &TenantInner, id: i32, gate: Gate) -> i32 {
        use super::gamerules::rule;
        match g.players.get(&id).filter(|_| gate == Gate::Nether) {
            Some(p) => {
                let creative = matches!(p.gamemode, 1 | 3);
                g.gamerules.get_int(if creative { rule::PLAYERS_NETHER_PORTAL_CREATIVE_DELAY } else { rule::PLAYERS_NETHER_PORTAL_DEFAULT_DELAY }).max(0)
            }
            None => 0,
        }
    }

    /// `Portal.getPortalDestination`
    fn portal_exit(&self, g: &mut TenantInner, id: i32, t: &Travel, interner: &SectionInterner) -> Exit {
        match t.gate {
            Gate::Nether => self.nether_exit(g, id, t.at, interner),
            Gate::End => self.end_exit(g, id, interner),
            Gate::Gateway => self.gateway_exit(g, id, t.at, interner),
        }
    }

    fn nether_exit(&self, g: &mut TenantInner, id: i32, at: BlockPos, interner: &SectionInterner) -> Exit {
        let Some((dim, pos, w, h)) = where_is(g, id) else { return Exit::Nowhere };
        if !g.settings.allow_nether {
            return Exit::Nowhere;
        }
        let to = if dim == Dimension::TheNether { Dimension::Overworld } else { Dimension::TheNether };
        let scale = |d: Dimension| if d == Dimension::TheNether { 8.0 } else { 1.0 };
        let k = scale(dim) / scale(to);
        let bounds = Bounds::of(g);
        let exit = bounds.clamp(pos[0] * k, pos[1], pos[2] * k);
        let radius = if to == Dimension::TheNether { 16 } else { 128 };
        let living = body(g, id).is_some_and(|b| b.living);
        let from = g.world_for_mut(dim);
        let here = from.get_block(at);
        let axis = get_property(here, "axis");
        let (x_axis, offset) = match axis {
            Some(a) => {
                let r = largest_rectangle(at, a == "x", |p| from.get_block(p) == here);
                let mut o = relative_position(&r, a == "x", pos, w, h);
                if living {
                    // Entity.resetForwardDirectionOfRelativePortalPosition
                    o[2] = 0.0;
                }
                (a == "x", o)
            }
            None => (true, [0.5, 0.0, 0.0]),
        };
        let world = g.world_for_mut(to);
        let rect = match world.closest_portal(exit, radius, |p| bounds.has(p.x, p.z)) {
            Some(p) => {
                if !ready(world, p, 22) {
                    return Exit::Later;
                }
                let st = world.get_block(p);
                largest_rectangle(p, get_property(st, "axis") == Some("x"), |q| world.get_block(q) == st)
            }
            None => {
                if !ready(world, exit, 20) {
                    return Exit::Later;
                }
                match self.create_portal(g, to, exit, x_axis, bounds, interner) {
                    Some(r) => r,
                    None => return Exit::Nowhere,
                }
            }
        };
        let world = g.world_for_mut(to);
        let x_there = get_property(world.get_block(rect.min), "axis").is_none_or(|a| a == "x");
        let along = w / 2.0 + (rect.w as f64 - w) * offset[0];
        let up = (rect.h as f64 - h) * offset[1];
        let across = 0.5 + offset[2];
        let (dx, dz) = if x_there { (along, across) } else { (across, along) };
        let pos = free_position(world, [rect.min.x as f64 + dx, rect.min.y as f64 + up, rect.min.z as f64 + dz], w, h);
        let turn = if x_axis == x_there { 0.0 } else { 90.0 };
        Exit::To(Transition { dim: to, pos, rot: (turn, 0.0), rel: DELTA | ROTATION, sound: true })
    }

    /// `PortalForcer.createPortal`
    fn create_portal(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, x_axis: bool, bounds: Bounds, interner: &SectionInterner) -> Option<Rect> {
        let w = g.world_for_mut(dim);
        let min = w.dimension.min_y();
        let logical = if dim == Dimension::Overworld { 384 } else { 256 };
        let logical = if dim == Dimension::TheNether { 128 } else { logical };
        let top = w.dimension.max_y().min(min + logical - 1);
        let mut best: [Option<(i64, BlockPos)>; 2] = [None, None];
        for (x, z) in spiral(at, 16) {
            let step = along(BlockPos::new(x, 0, z), x_axis, 1, 0);
            if !bounds.has(x, z) || !bounds.has(step.x, step.z) {
                continue;
            }
            let mut y = top.min(w.height(HeightmapKind::MotionBlocking, x, z));
            while y >= min {
                if replaceable(w, BlockPos::new(x, y, z)) {
                    let high = y;
                    while y > min && replaceable(w, BlockPos::new(x, y - 1, z)) {
                        y -= 1;
                    }
                    let room = high - y;
                    let p = BlockPos::new(x, y, z);
                    if y + 4 <= top && (room <= 0 || room >= 3) && hosts_frame(w, p, x_axis, 0) {
                        let d = |a: i32, b: i32| ((a - b) as i64).pow(2);
                        let d2 = d(at.x, x) + d(at.y, y) + d(at.z, z);
                        if best[0].is_none_or(|b| b.0 > d2) && hosts_frame(w, p, x_axis, -1) && hosts_frame(w, p, x_axis, 1) {
                            best[0] = Some((d2, p));
                        }
                        if best[0].is_none() && best[1].is_none_or(|b| b.0 > d2) {
                            best[1] = Some((d2, p));
                        }
                    }
                }
                y -= 1;
            }
        }
        let obsidian = atomic_data::default_state_by_name("obsidian").unwrap_or(0);
        let p = match best[0].or(best[1]) {
            Some((_, p)) => p,
            None => {
                let (lo, hi) = ((min + 1).max(70), top - 9);
                if hi < lo {
                    return None;
                }
                let q = along(BlockPos::new(at.x, at.y.clamp(lo, hi), at.z), x_axis, -1, 0);
                let p = bounds.clamp(q.x as f64, q.y as f64, q.z as f64);
                for side in -1..2 {
                    for n in 0..2 {
                        for up in -1..3 {
                            let q = along(p, x_axis, n, up);
                            let q = if x_axis { BlockPos::new(q.x, q.y, q.z + side) } else { BlockPos::new(q.x - side, q.y, q.z) };
                            self.set_state(g, dim, interner, q, if up < 0 { obsidian } else { blocks::AIR }, 3);
                        }
                    }
                }
                p
            }
        };
        for n in -1..3 {
            for up in -1..4 {
                if n == -1 || n == 2 || up == -1 || up == 3 {
                    self.set_state(g, dim, interner, along(p, x_axis, n, up), obsidian, 3);
                }
            }
        }
        let portal = atomic_data::default_state_by_name("nether_portal")?;
        let portal = with_property(portal, "axis", if x_axis { "x" } else { "z" }).unwrap_or(portal);
        for n in 0..2 {
            for up in 0..3 {
                self.set_state(g, dim, interner, along(p, x_axis, n, up), portal, 18);
            }
        }
        Some(Rect { min: p, w: 2, h: 3 })
    }

    fn end_exit(&self, g: &mut TenantInner, id: i32, interner: &SectionInterner) -> Exit {
        let Some((dim, ..)) = where_is(g, id) else { return Exit::Nowhere };
        let (yaw, pitch) = match g.players.get(&id) {
            Some(p) => (p.yaw, p.pitch),
            None => (body(g, id).map_or(0.0, |b| b.yaw), 0.0),
        };
        if dim == Dimension::TheEnd {
            if g.players.contains_key(&id) {
                let (dim, pos, yaw, _) = self.find_respawn(g, id, interner);
                return Exit::To(Transition { dim, pos, rot: (yaw, 0.0), rel: 0, sound: false });
            }
            let (p, turn) = (g.spawn_point(), g.spawn_angle());
            let w = g.world_for_mut(Dimension::Overworld);
            if !ready(w, p, 1) {
                return Exit::Later;
            }
            let y = w.height(HeightmapKind::MotionBlockingNoLeaves, p.x, p.z);
            let pos = [p.x as f64 + 0.5, y as f64, p.z as f64 + 0.5];
            return Exit::To(Transition { dim: Dimension::Overworld, pos, rot: (yaw + turn, pitch), rel: DELTA, sound: true });
        }
        let to = Dimension::TheEnd;
        // ServerLevel.END_SPAWN_POINT
        let at = BlockPos::new(100, 50, 0);
        if !ready(g.world_for_mut(to), at, 4) {
            return Exit::Later;
        }
        let obsidian = atomic_data::default_state_by_name("obsidian").unwrap_or(0);
        // EndPlatformFeature.createEndPlatform
        for z in -2..=2 {
            for x in -2..=2 {
                for y in -1..3 {
                    let p = BlockPos::new(at.x + x, at.y - 1 + y, at.z + z);
                    let want = if y < 0 { obsidian } else { blocks::AIR };
                    if g.world_for_mut(to).get_block(p) != want {
                        self.destroy_block(g, to, p, true, interner);
                        self.set_state(g, to, interner, p, want, 3);
                    }
                }
            }
        }
        let y = if g.players.contains_key(&id) { 49.0 } else { 50.0 };
        Exit::To(Transition { dim: to, pos: [100.5, y, 0.5], rot: (90.0, pitch), rel: DELTA, sound: true })
    }

    fn gateway_exit(&self, g: &mut TenantInner, id: i32, at: BlockPos, interner: &SectionInterner) -> Exit {
        let Some((dim, ..)) = where_is(g, id) else { return Exit::Nowhere };
        let Some(n) = be_nbt(g, dim, at) else { return Exit::Nowhere };
        let exact = n.get("ExactTeleport").and_then(Tag::as_f64) == Some(1.0);
        let exit = match n.get("exit_portal") {
            Some(Tag::IntArray(p)) if p.len() == 3 => Some(BlockPos::new(p[0], p[1], p[2])),
            _ => None,
        };
        let exit = match exit {
            Some(p) => p,
            None if dim == Dimension::TheEnd => match self.make_gateway(g, at, interner) {
                Some(p) => p,
                None => return Exit::Later,
            },
            None => return Exit::Nowhere,
        };
        let w = g.world_for_mut(dim);
        if !ready(w, exit, 6) {
            return Exit::Later;
        }
        let p = if exact {
            exit
        } else {
            let p = tallest(w, BlockPos::new(exit.x, exit.y + 2, exit.z), 5, false);
            BlockPos::new(p.x, p.y + 1, p.z)
        };
        let pearl = g.arrows.iter().any(|a| a.entity_id == id && matches!(a.kind, crate::mob_ai::ProjectileKind::EnderPearl));
        let rel = if pearl { 0 } else { DELTA | ROTATION };
        Exit::To(Transition { dim, pos: [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], rot: (0.0, 0.0), rel, sound: false })
    }

    /// The other end of a gateway the dragon left behind, a thousand blocks out
    /// (`findOrCreateValidTeleportPos`); `None` while that terrain is being made.
    fn make_gateway(&self, g: &mut TenantInner, at: BlockPos, interner: &SectionInterner) -> Option<BlockPos> {
        let dim = Dimension::TheEnd;
        let len = ((at.x as f64).powi(2) + (at.z as f64).powi(2)).sqrt();
        let d = if len < 1.0e-5 { [0.0; 2] } else { [at.x as f64 / len, at.z as f64 / len] };
        let mut p = [d[0] * 1024.0, d[1] * 1024.0];
        let w = g.world_for_mut(dim);
        let chunk = |p: [f64; 2]| ChunkPos::new((p[0] / 16.0).floor() as i32, (p[1] / 16.0).floor() as i32);
        let empty = |p: [f64; 2]| {
            let c = chunk(p);
            if !w.is_ready(c) && w.source.request(c).is_none() {
                return None;
            }
            Some(!w.sections(c).iter().any(|s| s.any_state(|st| !blocks::is_air(st))))
        };
        for _ in 0..16 {
            if empty(p)? {
                break;
            }
            p = [p[0] - d[0] * 16.0, p[1] - d[1] * 16.0];
        }
        for _ in 0..16 {
            if !empty(p)? {
                break;
            }
            p = [p[0] + d[0] * 16.0, p[1] + d[1] * 16.0];
        }
        let c = chunk(p);
        if !ready(w, BlockPos::new(c.x * 16 + 8, 0, c.z * 16 + 8), 28) {
            return None;
        }
        // findValidSpawnInChunk
        let full = |w: &TenantWorld, p: BlockPos| atomic_data::state_props::full_block(w.get_block(p));
        let stone = atomic_data::default_state_by_name("end_stone").unwrap_or(0);
        let mut best: Option<(f64, BlockPos)> = None;
        for z in 0..16 {
            for y in 30..=w.dimension.max_y() - 2 {
                for x in 0..16 {
                    let q = BlockPos::new(c.x * 16 + x, y, c.z * 16 + z);
                    if w.get_block(q) != stone || full(w, BlockPos::new(q.x, y + 1, q.z)) || full(w, BlockPos::new(q.x, y + 2, q.z)) {
                        continue;
                    }
                    let d = super::super::mob::brain::center(q).iter().map(|v| v * v).sum::<f64>();
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, q));
                    }
                }
            }
        }
        let ground = match best {
            Some((_, q)) => q,
            None => {
                let q = BlockPos::new((p[0] + 0.5).floor() as i32, 75, (p[1] + 0.5).floor() as i32);
                self.world_act(g, dim, interner, |w, cx| {
                    let (_, extra) = atomic_world::live::place_feature(w, cx, "end_island", q);
                    cx.out.placed.push(extra);
                });
                q
            }
        };
        let top = tallest(g.world_for_mut(dim), ground, 16, true);
        let gate = BlockPos::new(top.x, top.y + 10, top.z);
        // EndGatewayFeature.place
        let state = |n: &str| atomic_data::default_state_by_name(n).unwrap_or(0);
        for x in -1i32..=1 {
            for y in -2i32..=2 {
                for z in -1i32..=1 {
                    let tip = y.abs() == 2;
                    let st = match (x == 0, y == 0, z == 0) {
                        (true, true, true) => state("end_gateway"),
                        (_, true, _) => blocks::AIR,
                        (true, _, true) => state("bedrock"),
                        (a, _, b) if (a || b) && !tip => state("bedrock"),
                        _ => blocks::AIR,
                    };
                    self.set_state(g, dim, interner, BlockPos::new(gate.x + x, gate.y + y, gate.z + z), st, 3);
                }
            }
        }
        for (from, to) in [(gate, at), (at, gate)] {
            let c = g.block_entity_extra.entry((dim, from)).or_default();
            c.put("exit_portal", Tag::IntArray(vec![to.x, to.y, to.z]));
            g.block_entities.entry((dim, from)).or_insert(crate::inventory::BlockEntityState::Generic);
        }
        g.survival_dirty = true;
        Some(gate)
    }

    /// `Entity.teleport`, passengers and all.
    fn travel(&self, g: &mut TenantInner, id: i32, t: Transition) {
        let Some((_, old, ..)) = where_is(g, id) else { return };
        let riders = g.riding.passengers(id).to_vec();
        let turn = if t.rel & relative::Y_ROT != 0 { t.rot.0 } else { 0.0 };
        for r in riders.iter().rev() {
            self.leave_vehicle(g, *r);
        }
        for r in &riders {
            let Some((_, p, ..)) = where_is(g, *r) else { continue };
            let pos = std::array::from_fn(|i| t.pos[i] + p[i] - old[i]);
            let c = g.portals.crossings.entry(*r).or_default();
            c.cooldown = c.cooldown.max(10);
            self.travel(g, *r, Transition { pos, ..t });
        }
        self.arrive(g, id, t);
        for r in riders {
            self.start_riding(g, r, id, true);
        }
        let _ = turn;
        g.survival_dirty = true;
    }

    fn arrive(&self, g: &mut TenantInner, id: i32, t: Transition) {
        let comp = self.compression();
        if let Some(p) = g.players.get_mut(&id) {
            p.portal_cooldown = g.portals.crossings.get(&id).map_or(0, |c| c.cooldown.max(0) as u16);
            if p.dimension == t.dim {
                p.vitals.fall_distance = 0.0;
                send_teleport(p, t.pos, t.rot, t.rel, comp);
                self.follow_player(g, id);
            } else {
                self.change_dimension(g, id, t.dim, t.pos, t.rot, t.rel);
            }
            if t.sound {
                if let Some(p) = g.players.get(&id) {
                    let _ = p.tx.try_send(encode_level_event(1032, BlockPos::new(0, 0, 0), 0, false, comp));
                }
            }
            return;
        }
        if let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) {
            self.unleash(g, id, true);
            let m = &mut g.mobs[i];
            let old = m.yaw;
            m.yaw = if t.rel & relative::Y_ROT != 0 { m.yaw + t.rot.0 } else { t.rot.0 };
            let v = rotate([m.vx, m.vy, m.vz], old - m.yaw);
            (m.vx, m.vy, m.vz) = (v[0], v[1], v[2]);
            if m.dimension != t.dim {
                // Another entity from the same data: it has to find its way again.
                m.dimension = t.dim;
                m.ai = None;
            }
            (m.x, m.y, m.z) = (t.pos[0], t.pos[1], t.pos[2]);
            return;
        }
        if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) {
            v.dimension = t.dim;
            (v.x, v.y, v.z) = (t.pos[0], t.pos[1], t.pos[2]);
            let old = v.yaw;
            v.yaw = if t.rel & relative::Y_ROT != 0 { v.yaw + t.rot.0 } else { t.rot.0 };
            let u = rotate([v.vx, v.vy, v.vz], old - v.yaw);
            (v.vx, v.vy, v.vz) = (u[0], u[1], u[2]);
            return;
        }
        move_thing!(g, id, t, dropped_items, primed_tnts, falling_blocks, xp_orbs, arrows);
    }

    /// `ServerPlayer.showEndCredits`: gone from the world until the client has seen them.
    fn win_game(&self, g: &mut TenantInner, id: i32) {
        if g.vehicle_of(id).is_some() {
            self.leave_vehicle(g, id);
        }
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&id) else { return };
        p.won = true;
        p.adv.seen_credits = true;
        let _ = p.tx.try_send(encode_game_event(4, 0.0, comp));
        g.survival_dirty = true;
    }
}

/// `TheEndGatewayBlockEntity.findTallestBlock`
fn tallest(w: &TenantWorld, p: BlockPos, r: i32, bedrock: bool) -> BlockPos {
    let mut best: Option<BlockPos> = None;
    let rock = atomic_data::default_state_by_name("bedrock").unwrap_or(0);
    for x in -r..=r {
        for z in -r..=r {
            if x == 0 && z == 0 && !bedrock {
                continue;
            }
            let low = best.map_or(w.dimension.min_y(), |b| b.y);
            let mut y = w.dimension.max_y();
            while y > low {
                let q = BlockPos::new(p.x + x, y, p.z + z);
                let st = w.get_block(q);
                if atomic_data::state_props::full_block(st) && (bedrock || st != rock) {
                    best = Some(q);
                    break;
                }
                y -= 1;
            }
        }
    }
    best.unwrap_or(p)
}

/// Dimension, position, width and height of any entity that can travel.
fn where_is(g: &TenantInner, id: i32) -> Option<(Dimension, [f64; 3], f64, f64)> {
    if let Some(Body { dim, pos, w, h, .. }) = body(g, id) {
        return Some((dim, pos, w, h));
    }
    let mut out = None;
    each_thing!(g, true, |i: i32, dim: Dimension, p: [f64; 3], w: f64, h: f64| {
        if i == id {
            out = Some((dim, p, w, h));
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spiral_covers_a_square() {
        let l = spiral(BlockPos::new(0, 0, 0), 2);
        assert_eq!(l[..5], [(0, 0), (1, 0), (1, 1), (0, 1), (-1, 1)]);
        assert_eq!(l.len(), 25);
        assert!(l.iter().all(|p| p.0.abs() <= 2 && p.1.abs() <= 2));
    }

    #[test]
    fn rectangles_are_found_around_a_block() {
        // Three wide and four high, with a bump on top
        let is = |p: BlockPos| p.z == 0 && (10..13).contains(&p.x) && (5..9).contains(&p.y) || p == BlockPos::new(11, 9, 0);
        for c in [BlockPos::new(10, 5, 0), BlockPos::new(12, 8, 0), BlockPos::new(11, 6, 0)] {
            assert_eq!(largest_rectangle(c, true, is), Rect { min: BlockPos::new(10, 5, 0), w: 3, h: 4 });
        }
    }

    #[test]
    fn people_keep_their_place_in_a_portal() {
        let r = Rect { min: BlockPos::new(10, 5, 0), w: 2, h: 3 };
        let p = relative_position(&r, true, [11.0, 5.0, 0.7], 0.6, 1.8);
        assert!((p[0] - 0.5).abs() < 1e-9 && p[1] == 0.0 && (p[2] - 0.2).abs() < 1e-9);
    }
}

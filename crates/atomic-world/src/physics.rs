//! Vanilla entity physics primitives: block collision (`Entity.collide` /
//! `Shapes.collide` with `Direction.axisStepOrder`), fluid flow (`FlowingFluid.getFlow`) and
//! fluid pushing (`Entity.updateFluidHeightAndDoFluidPushing`). Pure functions over a world.

use crate::blocks;
use crate::overlay::TenantWorld;
use crate::vredstone::{Dir, MovingPiston};
use atomic_data::{state_bits, BlockClass};
use atomic_protocol::types::BlockPos;

const EPS: f64 = 1.0e-7;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb {
    /// Entity box from feet position and dimensions (`EntityDimensions.makeBoundingBox`).
    pub fn of_entity(x: f64, y: f64, z: f64, width: f64, height: f64) -> Self {
        let hw = width / 2.0;
        Aabb { min: [x - hw, y, z - hw], max: [x + hw, y + height, z + hw] }
    }

    pub fn moved(&self, d: [f64; 3]) -> Self {
        Aabb {
            min: [self.min[0] + d[0], self.min[1] + d[1], self.min[2] + d[2]],
            max: [self.max[0] + d[0], self.max[1] + d[1], self.max[2] + d[2]],
        }
    }

    pub fn deflate(&self, v: f64) -> Self {
        Aabb {
            min: [self.min[0] + v, self.min[1] + v, self.min[2] + v],
            max: [self.max[0] - v, self.max[1] - v, self.max[2] - v],
        }
    }

    /// `AABB.expandTowards`
    pub fn expand_towards(&self, d: [f64; 3]) -> Self {
        let mut b = *self;
        for a in 0..3 {
            if d[a] < 0.0 {
                b.min[a] += d[a];
            } else {
                b.max[a] += d[a];
            }
        }
        b
    }

    pub fn intersects(&self, o: &Aabb) -> bool {
        (0..3).all(|a| self.min[a] < o.max[a] && self.max[a] > o.min[a])
    }

    pub fn inflate(&self, v: f64) -> Self {
        self.deflate(-v)
    }

    /// `AABB.contains(Vec3)`
    pub fn contains(&self, p: [f64; 3]) -> bool {
        (0..3).all(|a| p[a] >= self.min[a] && p[a] < self.max[a])
    }

    /// `AABB.clip(from, to)`: entry point of the segment into this box.
    pub fn clip(&self, from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let mut t = 1.0;
        aabb_clip_face(self, from, d, &mut t)?;
        Some([from[0] + t * d[0], from[1] + t * d[1], from[2] + t * d[2]])
    }
}

/// `AABB.getDirection`: updates `t` with the nearest face crossing and returns its face
/// (0 down, 1 up, 2 north, 3 south, 4 west, 5 east).
fn aabb_clip_face(b: &Aabb, from: [f64; 3], d: [f64; 3], t: &mut f64) -> Option<u8> {
    let mut face = None;
    // (axis, other axes) in vanilla order: x, y, z
    for (a, u, v) in [(0usize, 1usize, 2usize), (1, 0, 2), (2, 0, 1)] {
        let (plane, f) = if d[a] > EPS {
            (b.min[a], [4u8, 0, 2][a])
        } else if d[a] < -EPS {
            (b.max[a], [5u8, 1, 3][a])
        } else {
            continue;
        };
        let s = (plane - from[a]) / d[a];
        let pu = from[u] + s * d[u];
        let pv = from[v] + s * d[v];
        if 0.0 < s
            && s < *t
            && b.min[u] - EPS < pu
            && pu < b.max[u] + EPS
            && b.min[v] - EPS < pv
            && pv < b.max[v] + EPS
        {
            *t = s;
            face = Some(f);
        }
    }
    face
}

/// Result of a block ray trace (`BlockHitResult`).
#[derive(Debug, Clone, Copy)]
pub struct BlockHit {
    pub pos: BlockPos,
    pub loc: [f64; 3],
    /// Hit face (`Direction` 3D data index).
    pub face: u8,
}

/// `ClipContext.Fluid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipFluid {
    None,
    SourceOnly,
    Any,
}

/// Boxes of a block where it stands, in block-local coordinates.
///
/// Bamboo, pointed dripstone and flowers stand up to a quarter of a block away from the middle, to a side
/// that depends on where they are (`BlockBehaviour.OffsetType.XZ`). The tables hold them as they are at
/// 0, 0, 0, which is as far to the north-west as they go.
#[derive(Debug, Clone, Copy)]
pub struct Boxes {
    table: &'static [[f64; 6]],
    /// `getMaxHorizontalOffset`: how far the table is from the middle
    most: f64,
    offset: [f64; 2],
}

impl Boxes {
    const NONE: Boxes = Boxes::fixed(&[]);

    const fn fixed(table: &'static [[f64; 6]]) -> Self {
        Boxes { table, most: 0.0, offset: [0.0; 2] }
    }

    /// `VoxelShape.move(state.getOffset(pos))`
    fn offset(table: &'static [[f64; 6]], most: f64, pos: BlockPos) -> Self {
        // Mth.getSeed(x, 0, z)
        let s = pos.x.wrapping_mul(3_129_871) as i64 ^ (pos.z as i64).wrapping_mul(116_129_781);
        let s = s.wrapping_mul(s).wrapping_mul(42_317_861).wrapping_add(s.wrapping_mul(11)) >> 16;
        let side = |bits: i64| (((bits & 15) as f32 / 15.0) as f64 - 0.5) * 0.5;
        Boxes { table, most, offset: [side(s), side(s >> 8)].map(|d| d.clamp(-most, most)) }
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = [f64; 6]> + Clone {
        let Boxes { table, most, offset: [x, z] } = *self;
        table.iter().map(move |b| [b[0] + most + x, b[1], b[2] + most + z, b[3] + most + x, b[4], b[5] + most + z])
    }

    /// The boxes in the world, for the block at `pos`.
    #[inline]
    pub fn at(&self, pos: BlockPos) -> impl Iterator<Item = Aabb> + Clone {
        let p = [pos.x as f64, pos.y as f64, pos.z as f64];
        self.iter().map(move |b| Aabb { min: [p[0] + b[0], p[1] + b[1], p[2] + b[2]], max: [p[0] + b[3], p[1] + b[4], p[2] + b[5]] })
    }
}

/// `getCollisionShape` of a block at `pos`, whoever asks.
#[inline]
pub fn collision_boxes_at(st: u16, pos: BlockPos) -> Boxes {
    let boxes = atomic_data::collision_boxes(st);
    if boxes.is_empty() {
        return Boxes::NONE;
    }
    match atomic_data::block_class(st) {
        BlockClass::BambooStalkBlock => Boxes::offset(boxes, 0.25, pos),
        BlockClass::PointedDripstoneBlock => Boxes::offset(boxes, 0.125, pos),
        _ => Boxes::fixed(boxes),
    }
}

/// `getShape` of a block at `pos`.
pub fn outline_boxes_at(st: u16, pos: BlockPos) -> Boxes {
    use BlockClass as C;
    let boxes = atomic_data::outline_boxes(st);
    match atomic_data::block_class(st) {
        C::BambooStalkBlock | C::BambooSaplingBlock | C::FlowerBlock | C::EyeblossomBlock | C::WitherRoseBlock | C::MangrovePropaguleBlock => {
            Boxes::offset(boxes, 0.25, pos)
        }
        C::PointedDripstoneBlock => Boxes::offset(boxes, 0.125, pos),
        _ => Boxes::fixed(boxes),
    }
}

/// `VoxelShape.clip` of `boxes` (in the world), the shape of the block at `pos`.
fn clip_shape(boxes: impl Iterator<Item = Aabb> + Clone, pos: BlockPos, from: [f64; 3], to: [f64; 3]) -> Option<BlockHit> {
    if boxes.clone().next().is_none() {
        return None;
    }
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < EPS {
        return None;
    }
    let probe = [from[0] + d[0] * 0.001, from[1] + d[1] * 0.001, from[2] + d[2] * 0.001];
    if boxes.clone().any(|b| b.contains(probe)) {
        // Direction.getApproximateNearest(d).getOpposite()
        let (mut best, mut face) = (f64::NEG_INFINITY, 0u8);
        for (f, n) in [(0u8, [0.0, -1.0, 0.0]), (1, [0.0, 1.0, 0.0]), (2, [0.0, 0.0, -1.0]), (3, [0.0, 0.0, 1.0]), (4, [-1.0, 0.0, 0.0]), (5, [1.0, 0.0, 0.0])] {
            let dot = d[0] * n[0] + d[1] * n[1] + d[2] * n[2];
            if dot > best {
                best = dot;
                face = f;
            }
        }
        return Some(BlockHit { pos, loc: probe, face: face ^ 1 });
    }
    let mut t = 1.0;
    let mut face = None;
    for b in boxes {
        if let Some(f) = aabb_clip_face(&b, from, d, &mut t) {
            face = Some(f);
        }
    }
    face.map(|f| BlockHit { pos, loc: [from[0] + t * d[0], from[1] + t * d[1], from[2] + t * d[2]], face: f })
}

/// `Level.clip` with `ClipContext.Block.COLLIDER` and `Fluid.NONE`.
pub fn clip_blocks(world: &TenantWorld, from: [f64; 3], to: [f64; 3]) -> Option<BlockHit> {
    clip_states(|p| world.get_block(p), from, to)
}

/// [`clip_blocks`] through blocks somebody already knows.
pub fn clip_states(mut state: impl FnMut(BlockPos) -> u16, from: [f64; 3], to: [f64; 3]) -> Option<BlockHit> {
    traverse_blocks(from, to, |p| {
        let st = state(p);
        if blocks::is_air(st) {
            return None;
        }
        clip_shape(collision_boxes_at(st, p).at(p), p, from, to)
    })
}

/// `Level.clip` with `ClipContext.Block.OUTLINE` and the given fluid mode (player picking).
pub fn clip_outline(world: &TenantWorld, from: [f64; 3], to: [f64; 3], fluid: ClipFluid) -> Option<BlockHit> {
    traverse_blocks(from, to, |p| {
        let st = world.get_block(p);
        if blocks::is_air(st) {
            return None;
        }
        let block = clip_shape(outline_boxes_at(st, p).at(p), p, from, to);
        let f = crate::fluids::Fluid::of(st);
        let pick = match fluid {
            ClipFluid::None => false,
            ClipFluid::SourceOnly => f.source,
            ClipFluid::Any => !f.is_empty(),
        };
        if !pick {
            return block;
        }
        let above = crate::fluids::Fluid::of(world.get_block(BlockPos::new(p.x, p.y + 1, p.z)));
        let h = if above.kind == f.kind { 1.0 } else { f.own_height() as f64 };
        let liquid = clip_shape(Boxes::fixed(&[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]).at(p).map(|mut b| { b.max[1] = p.y as f64 + h; b }), p, from, to);
        let d2 = |h: &Option<BlockHit>| h.map_or(f64::MAX, |h| (0..3).map(|i| (h.loc[i] - from[i]).powi(2)).sum::<f64>());
        if d2(&block) <= d2(&liquid) {
            block
        } else {
            liquid
        }
    })
}

/// `BlockGetter.isBlockInLine`
pub fn in_line(world: &TenantWorld, from: [f64; 3], to: [f64; 3], is: impl Fn(u16) -> bool) -> bool {
    traverse_blocks(from, to, |p| is(world.get_block(p)).then_some(BlockHit { pos: p, loc: to, face: 0 })).is_some()
}

/// `Mth.floor`, without the call that `f64::floor` is where SSE4.1 is not a given.
#[inline(always)]
pub(crate) fn floor(x: f64) -> i32 {
    let i = x as i32;
    i.saturating_sub((x < i as f64) as i32)
}

/// `BlockGetter.traverseBlocks`.
fn traverse_blocks(from: [f64; 3], to: [f64; 3], mut test: impl FnMut(BlockPos) -> Option<BlockHit>) -> Option<BlockHit> {
    if from == to {
        return None;
    }
    let lerp = |t: f64, a: [f64; 3], b: [f64; 3]| [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]), a[2] + t * (b[2] - a[2])];
    let end = lerp(-1.0e-7, to, from);
    let start = lerp(-1.0e-7, from, to);
    let mut c = start.map(floor);
    let mut check = |c: [i32; 3]| test(BlockPos::new(c[0], c[1], c[2]));
    if let Some(h) = check(c) {
        return Some(h);
    }
    let d = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let mut step = [0i32; 3];
    let mut delta = [f64::MAX; 3];
    let mut next = [f64::MAX; 3];
    for a in 0..3 {
        step[a] = if d[a] > 0.0 { 1 } else if d[a] < 0.0 { -1 } else { 0 };
        if step[a] != 0 {
            delta[a] = step[a] as f64 / d[a];
            let frac = start[a] - c[a] as f64;
            next[a] = delta[a] * if step[a] > 0 { 1.0 - frac } else { frac };
        }
    }
    while next[0] <= 1.0 || next[1] <= 1.0 || next[2] <= 1.0 {
        let a = if next[0] < next[1] {
            if next[0] < next[2] { 0 } else { 2 }
        } else if next[1] < next[2] {
            1
        } else {
            2
        };
        c[a] += step[a];
        next[a] += delta[a];
        if let Some(h) = check(c) {
            return Some(h);
        }
    }
    None
}

/// While something is pushed by a piston: which way, and the moving blocks that are not further yet.
#[derive(Clone, Copy, Default)]
pub struct Pushing<'a> {
    pub to: Option<Dir>,
    pub behind: &'a [(BlockPos, MovingPiston)],
}

/// `EntityCollisionContext`: who asks for the shape of a block, for blocks where that matters.
#[derive(Debug, Clone, Copy)]
pub struct Stance {
    /// Height of its feet
    pub feet: f64,
    /// A player who sneaks
    pub descending: bool,
}

impl Stance {
    /// `CollisionContext.empty()`
    pub const NOBODY: Stance = Stance { feet: f64::INFINITY, descending: false };

    pub fn at(feet: f64) -> Self {
        Stance { feet, descending: false }
    }
}

/// `getCollisionShape` of a block at `pos` for `who`.
#[inline]
pub fn collision_boxes_for(st: u16, pos: BlockPos, who: Stance) -> Boxes {
    let boxes = collision_boxes_at(st, pos);
    if boxes.is_empty() || atomic_data::block_class(st) != BlockClass::ScaffoldingBlock {
        return boxes;
    }
    // ScaffoldingBlock: one stands on top of it, and goes through it otherwise
    let above = |top: f64| who.feet > pos.y as f64 + top - 1.0e-5f32 as f64;
    if above(1.0) && !who.descending {
        boxes
    } else if crate::vredstone::int(st, "distance") != 0 && crate::vredstone::flag(st, "bottom") && above(0.0) {
        Boxes::fixed(&[[0.0, 0.0, 0.0, 1.0, 0.125, 1.0]])
    } else {
        Boxes::NONE
    }
}

/// World-space collision boxes of all blocks intersecting `query`, whoever asks.
pub fn block_collisions(world: &TenantWorld, query: &Aabb) -> Vec<Aabb> {
    block_collisions_for(world, query, Stance::NOBODY)
}

/// World-space collision boxes that the blocks intersecting `query` have for `who`.
pub fn block_collisions_for(world: &TenantWorld, query: &Aabb, who: Stance) -> Vec<Aabb> {
    block_collisions_while(world, query, who, Pushing::default())
}

pub fn block_collisions_while(world: &TenantWorld, query: &Aabb, who: Stance, push: Pushing) -> Vec<Aabb> {
    let mut out = Vec::new();
    let moving = world.vr.as_ref().map_or(&[][..], |v| &v.moving[..]);
    // Static block shapes stay within their own cell, but fences, walls and gates reach half a block
    // into the one above; only moving pistons spill over to the sides.
    let pad = if moving.is_empty() { 0 } else { 1 };
    let lo = [
        (query.min[0] - EPS).floor() as i32 - pad,
        (query.min[1] - EPS).floor() as i32 - 1,
        (query.min[2] - EPS).floor() as i32 - pad,
    ];
    let hi = [
        (query.max[0] + EPS).floor() as i32 + pad,
        (query.max[1] + EPS).floor() as i32 + pad,
        (query.max[2] + EPS).floor() as i32 + pad,
    ];
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let p = BlockPos::new(x, y, z);
                let st = world.get_block(p);
                out.extend(collision_boxes_for(st, p, who).at(p).filter(|b| b.intersects(query)));
                if !moving.is_empty() && atomic_data::block_class(st) == BlockClass::MovingPistonBlock {
                    if let Some((_, m)) = push.behind.iter().chain(moving).find(|m| m.0 == p) {
                        let world = |b: &[f64; 6]| Aabb {
                            min: [x as f64 + b[0], y as f64 + b[1], z as f64 + b[2]],
                            max: [x as f64 + b[3], y as f64 + b[4], z as f64 + b[5]],
                        };
                        out.extend(m.collision(push.to).iter().map(world).filter(|b| b.intersects(query)));
                    }
                }
            }
        }
    }
    out
}

/// `VoxelShape.collide(axis, box, d)` for a list of boxes.
fn collide_axis(axis: usize, bb: &Aabb, shapes: &[Aabb], mut d: f64) -> f64 {
    if d.abs() < EPS {
        return 0.0;
    }
    let (o1, o2) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    for s in shapes {
        if s.max[o1] - EPS <= bb.min[o1] || s.min[o1] + EPS >= bb.max[o1] {
            continue;
        }
        if s.max[o2] - EPS <= bb.min[o2] || s.min[o2] + EPS >= bb.max[o2] {
            continue;
        }
        if d > 0.0 && s.min[axis] >= bb.max[axis] - EPS {
            let gap = s.min[axis] - bb.max[axis];
            if gap < d {
                d = gap.max(0.0);
            }
        } else if d < 0.0 && s.max[axis] <= bb.min[axis] + EPS {
            let gap = s.max[axis] - bb.min[axis];
            if gap > d {
                d = gap.min(0.0);
            }
        }
    }
    d
}

/// `Entity.collideWithShapes` along `Direction.axisStepOrder` (Y first, then the larger of X/Z last).
pub fn collide_with_shapes(movement: [f64; 3], bb: &Aabb, shapes: &[Aabb]) -> [f64; 3] {
    if shapes.is_empty() {
        return movement;
    }
    let order: [usize; 3] = if movement[0].abs() < movement[2].abs() { [1, 2, 0] } else { [1, 0, 2] };
    let mut out = [0.0f64; 3];
    for &a in &order {
        let d = movement[a];
        if d != 0.0 {
            let moved = bb.moved(out);
            out[a] = collide_axis(a, &moved, shapes, d);
        }
    }
    out
}

/// `Entity.collide` without step-up (non-living entities) against blocks only.
pub fn collide(world: &TenantWorld, bb: &Aabb, movement: [f64; 3]) -> [f64; 3] {
    if movement == [0.0, 0.0, 0.0] {
        return movement;
    }
    let shapes = block_collisions_for(world, &bb.expand_towards(movement), Stance::at(bb.min[1]));
    collide_with_shapes(movement, bb, &shapes)
}

/// [`collide`] for something a piston pushes.
pub fn collide_pushed(world: &TenantWorld, bb: &Aabb, movement: [f64; 3], who: Stance, push: Pushing) -> [f64; 3] {
    collide_with_shapes(movement, bb, &block_collisions_while(world, &bb.expand_towards(movement), who, push))
}

/// `Entity.collide` with step-up (`maxUpStep`) for living entities; `descending` for a player who sneaks.
pub fn collide_with_step(world: &TenantWorld, bb: &Aabb, movement: [f64; 3], on_ground: bool, step: f64, descending: bool) -> [f64; 3] {
    let who = Stance { feet: bb.min[1], descending };
    let shapes = block_collisions_for(world, &bb.expand_towards(movement), who);
    let v = if movement == [0.0, 0.0, 0.0] { movement } else { collide_with_shapes(movement, bb, &shapes) };
    let hx = movement[0] != v[0];
    let vy = movement[1] != v[1];
    let hz = movement[2] != v[2];
    let landed = vy && movement[1] < 0.0;
    if step > 0.0 && (landed || on_ground) && (hx || hz) {
        let base = if landed { bb.moved([0.0, v[1], 0.0]) } else { *bb };
        let mut sbb = base.expand_towards([movement[0], step, movement[2]]);
        if !landed {
            sbb = sbb.expand_towards([0.0, -EPS, 0.0]);
        }
        let shapes2 = block_collisions_for(world, &sbb, who);
        let mut best = v;
        // Candidate step heights: the step itself plus every box top within reach.
        let mut heights: Vec<f64> = vec![step];
        for s in &shapes2 {
            let h = s.max[1] - base.min[1];
            if h > 0.0 && h <= step {
                heights.push(h);
            }
        }
        heights.sort_by(|a, b| a.total_cmp(b));
        heights.dedup();
        for h in heights {
            let up = collide_with_shapes([movement[0], h, movement[2]], &base, &shapes2);
            let hdist = up[0] * up[0] + up[2] * up[2];
            if hdist > best[0] * best[0] + best[2] * best[2] {
                let y_off = base.min[1] - bb.min[1];
                best = [up[0], up[1] + y_off, up[2]];
            }
        }
        return best;
    }
    v
}

fn holds(st: u16, water: bool) -> bool {
    state_bits::fluid_kind(st) == if water { 1 } else { 2 }
}

/// Fluid amount in a block state (8 = source/falling full, 1..7 flowing), 0 = none. Waterlogged blocks, bubble columns,
/// kelp and seagrass hold a water source too.
fn fluid_amount(st: u16, water: bool) -> u8 {
    if holds(st, water) { state_bits::fluid_amount(st) } else { 0 }
}

fn is_falling(st: u16, water: bool) -> bool {
    holds(st, water) && state_bits::fluid_falling(st)
}

/// `FluidState.getOwnHeight()`
fn own_height(st: u16, water: bool) -> f32 {
    fluid_amount(st, water) as f32 / 9.0
}

/// `FluidState.getHeight()`: 1.0 if the same fluid is above, else the own height.
fn fluid_height(world: &TenantWorld, pos: BlockPos, water: bool) -> f32 {
    let st = world.get_block(pos);
    if fluid_amount(st, water) == 0 {
        return 0.0;
    }
    let above = world.get_block(BlockPos::new(pos.x, pos.y + 1, pos.z));
    if fluid_amount(above, water) > 0 { 1.0 } else { own_height(st, water) }
}

fn blocks_motion(st: u16) -> bool {
    !atomic_data::collision_boxes(st).is_empty() && !blocks::is_fluid(st)
}

/// `FlowingFluid.getFlow` (normalised flow vector of the fluid at `pos`).
pub fn fluid_flow(world: &TenantWorld, pos: BlockPos, water: bool) -> [f64; 3] {
    let st = world.get_block(pos);
    let my = own_height(st, water);
    let mut d = 0.0f64;
    let mut d1 = 0.0f64;
    // Direction.Plane.HORIZONTAL order: NORTH, EAST, SOUTH, WEST
    for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
        let p2 = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
        let n = world.get_block(p2);
        let affects = fluid_amount(n, water) > 0 || (fluid_amount(n, !water) == 0 && !blocks::is_fluid(n)) || blocks::is_air(n);
        if !affects {
            continue;
        }
        let mut h = own_height(n, water);
        let mut f1 = 0.0f32;
        if h == 0.0 {
            if !blocks_motion(n) {
                let below = world.get_block(BlockPos::new(p2.x, p2.y - 1, p2.z));
                let affects_b = fluid_amount(below, water) > 0 || !blocks::is_fluid(below);
                if affects_b {
                    h = own_height(below, water);
                    if h > 0.0 {
                        f1 = my - (h - 0.888_888_9);
                    }
                }
            }
        } else if h > 0.0 {
            f1 = my - h;
        }
        if f1 != 0.0 {
            d += dx as f64 * f1 as f64;
            d1 += dz as f64 * f1 as f64;
        }
    }
    let mut v = [d, 0.0, d1];
    if is_falling(st, water) {
        for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            let side = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
            let side_up = BlockPos::new(side.x, side.y + 1, side.z);
            if blocks_motion(world.get_block(side)) || blocks_motion(world.get_block(side_up)) {
                v = normalize(v);
                v[1] -= 6.0;
                break;
            }
        }
    }
    normalize(v)
}

pub fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1.0e-5 { [0.0, 0.0, 0.0] } else { [v[0] / l, v[1] / l, v[2] / l] }
}

/// Result of `updateFluidHeightAndDoFluidPushing` for one fluid.
#[derive(Debug, Clone, Copy, Default)]
pub struct FluidContact {
    pub touching: bool,
    pub height: f64,
}

/// `Entity.updateFluidHeightAndDoFluidPushing(fluid, scale)`: returns contact and adds the push
/// to `vel` (entities that are not players get a normalised flow).
pub fn fluid_push(world: &TenantWorld, bb: &Aabb, vel: &mut [f64; 3], water: bool, scale: f64, pushed: bool, is_player: bool) -> FluidContact {
    let b = bb.deflate(0.001);
    let (x0, x1) = (b.min[0].floor() as i32, b.max[0].ceil() as i32);
    let (y0, y1) = (b.min[1].floor() as i32, b.max[1].ceil() as i32);
    let (z0, z1) = (b.min[2].floor() as i32, b.max[2].ceil() as i32);
    let mut d = 0.0f64;
    let mut touching = false;
    let mut flow = [0.0f64; 3];
    let mut n = 0;
    for x in x0..x1 {
        for y in y0..y1 {
            for z in z0..z1 {
                let p = BlockPos::new(x, y, z);
                let h = fluid_height(world, p, water);
                if h <= 0.0 {
                    continue;
                }
                let top = y as f64 + h as f64;
                if top >= b.min[1] {
                    touching = true;
                    d = d.max(top - b.min[1]);
                    if pushed {
                        let mut f = fluid_flow(world, p, water);
                        if d < 0.4 {
                            f = [f[0] * d, f[1] * d, f[2] * d];
                        }
                        flow = [flow[0] + f[0], flow[1] + f[1], flow[2] + f[2]];
                        n += 1;
                    }
                }
            }
        }
    }
    let len = (flow[0] * flow[0] + flow[1] * flow[1] + flow[2] * flow[2]).sqrt();
    if len > 0.0 {
        if n > 0 {
            flow = [flow[0] / n as f64, flow[1] / n as f64, flow[2] / n as f64];
        }
        if !is_player {
            flow = normalize(flow);
        }
        let mut push = [flow[0] * scale, flow[1] * scale, flow[2] * scale];
        let plen = (push[0] * push[0] + push[1] * push[1] + push[2] * push[2]).sqrt();
        if vel[0].abs() < 0.003 && vel[2].abs() < 0.003 && plen < 0.0045 {
            let nn = normalize(push);
            push = [nn[0] * 0.0045, nn[1] * 0.0045, nn[2] * 0.0045];
        }
        vel[0] += push[0];
        vel[1] += push[1];
        vel[2] += push[2];
    }
    FluidContact { touching, height: d }
}

/// `Block.getFriction()` (slipperiness) of the block under an entity.
pub fn friction_below(world: &TenantWorld, x: f64, y: f64, z: f64) -> f32 {
    // getBlockPosBelowThatAffectsMyMovement: floor(y - 0.5000001)
    let st = world.get_block(BlockPos::new(x.floor() as i32, (y - 0.500_000_1).floor() as i32, z.floor() as i32));
    atomic_data::block_def_for_state(st).slipperiness
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_order_and_floor() {
        let shapes = [Aabb { min: [0.0, 0.0, 0.0], max: [1.0, 1.0, 1.0] }];
        let bb = Aabb::of_entity(0.5, 1.5, 0.5, 0.25, 0.25);
        let r = collide_with_shapes([0.0, -1.0, 0.0], &bb, &shapes);
        assert!((r[1] + 0.5).abs() < 1e-9);
    }

    /// Numbers of Paper 1.21.8, from tools/dumpers/DumpOffsets.java
    #[test]
    fn bamboo_and_dripstone_stand_where_the_client_sees_them() {
        let st = |n| atomic_data::default_state_by_name(n).unwrap();
        let only = |b: Boxes| {
            let all: Vec<_> = b.iter().collect();
            assert_eq!(all.len(), 1);
            all[0]
        };
        let (zero, here, far) = (BlockPos::new(0, 0, 0), BlockPos::new(-1238, 132, 3328), BlockPos::new(1_000_003, 5, -2_000_001));
        let bamboo = st("bamboo");
        assert_eq!(only(collision_boxes_at(bamboo, zero)), [0.15625, 0.0, 0.15625, 0.34375, 1.0, 0.34375]);
        assert_eq!(
            only(collision_boxes_at(bamboo, here)),
            [0.5895833373069763, 0.0, 0.3229166716337204, 0.7770833373069763, 1.0, 0.5104166716337204]
        );
        assert_eq!(
            only(collision_boxes_at(bamboo, far)),
            [0.4895833432674408, 0.0, 0.6229166686534882, 0.6770833432674408, 1.0, 0.8104166686534882]
        );
        assert_eq!(only(collision_boxes_at(st("pointed_dripstone"), here)), [0.4375, 0.0, 0.2291666716337204, 0.8125, 0.6875, 0.6041666716337204]);
        assert_eq!(
            only(outline_boxes_at(st("poppy"), here)),
            [0.4958333373069763, 0.0, 0.2291666716337204, 0.8708333373069763, 0.625, 0.6041666716337204]
        );
    }

    #[test]
    fn one_walks_between_bamboo_that_stands_apart() {
        let interner = crate::section::SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        let bamboo = atomic_data::default_state_by_name("bamboo").unwrap();
        // Two stalks in neighbouring blocks: the pair of this row that is widest apart, and the closest one.
        let gap = |x: i32| {
            let edge = |x: i32, i: usize| x as f64 + collision_boxes_at(bamboo, BlockPos::new(x, 80, 4)).iter().next().unwrap()[i];
            (edge(x, 3), edge(x + 1, 0))
        };
        let wide = (0..15).max_by(|a, b| (gap(*a).1 - gap(*a).0).total_cmp(&(gap(*b).1 - gap(*b).0))).unwrap();
        let tight = (0..15).min_by(|a, b| (gap(*a).1 - gap(*a).0).total_cmp(&(gap(*b).1 - gap(*b).0))).unwrap();
        for (x, through) in [(wide, true), (tight, false)] {
            for x in [x, x + 1] {
                for y in 80..83 {
                    w.set_block_raw(BlockPos::new(x, y, 4), bamboo, &interner);
                }
            }
            let (a, b) = gap(x);
            assert_eq!(b - a > 0.6, through);
            let went = collide_with_step(&w, &Aabb::of_entity((a + b) / 2.0, 80.0, 3.0, 0.6, 1.8), [0.0, 0.0, 3.0], false, 0.6, false)[2];
            assert_eq!(went == 3.0, through, "{went}");
            for x in [x, x + 1] {
                for y in 80..83 {
                    w.set_block_raw(BlockPos::new(x, y, 4), blocks::AIR, &interner);
                }
            }
        }
    }

    #[test]
    fn scaffolding_only_carries_who_is_above_and_does_not_sneak() {
        let interner = crate::section::SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        let stable = atomic_data::default_state_by_name("scaffolding").unwrap();
        let prop = |st, k, v| atomic_data::block_state::with_property(st, k, v).unwrap();
        let stable = prop(prop(stable, "distance", "0"), "bottom", "false");
        let hangs = prop(prop(stable, "distance", "1"), "bottom", "true");
        w.set_block_raw(BlockPos::new(4, 80, 4), stable, &interner);
        w.set_block_raw(BlockPos::new(8, 80, 8), hangs, &interner);
        let go = |x: f64, y: f64, dy: f64, sneaks| collide_with_step(&w, &Aabb::of_entity(x, y, x, 0.6, 1.8), [0.0, dy, 0.0], false, 0.6, sneaks)[1];
        // On top, sneaking or not, and inside
        assert_eq!(go(4.5, 81.0, -0.15, false), 0.0);
        assert_eq!(go(4.5, 81.0, -0.15, true), -0.15);
        assert_eq!(go(4.5, 80.5, -0.15, false), -0.15);
        // Up, with the head against the top plate
        assert_eq!(go(4.5, 79.0, 0.2, false), 0.2);
        // A piece without support has a thin floor, even for who sneaks, but not from below.
        assert!((go(8.5, 80.25, -0.5, true) + 0.125).abs() < 1.0e-9);
        assert_eq!(go(8.5, 79.5, -0.25, true), -0.25);
        // Whoever asks without being anywhere sees the full shape.
        assert!(!block_collisions(&w, &Aabb::of_entity(4.5, 80.5, 4.5, 0.6, 1.8)).is_empty());
    }

    #[test]
    fn plants_under_water_hold_water() {
        let interner = crate::section::SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        let b = Aabb::of_entity(4.5, 80.2, 4.5, 0.6, 1.8);
        for plant in ["kelp", "kelp_plant", "seagrass", "tall_seagrass"] {
            let st = atomic_data::default_state_by_name(plant).unwrap();
            for y in 80..83 {
                w.set_block_raw(BlockPos::new(4, y, 4), st, &interner);
            }
            let c = fluid_push(&w, &b, &mut [0.0; 3], true, 0.0, false, true);
            assert!(c.touching && c.height > 1.7, "{plant}: {c:?}");
            assert!(!fluid_push(&w, &b, &mut [0.0; 3], false, 0.0, false, true).touching, "{plant}");
        }
    }

    /// The level in a state of water or lava, where 0 is a source and 8 and more falls, next to what the table says.
    #[test]
    fn fluids_are_as_deep_as_their_level_says() {
        for level in 0..16u8 {
            let amount = if level == 0 || level >= 8 { 8 } else { 8 - level };
            for (st, water) in [(blocks::water_state(level), true), (blocks::lava_state(level), false)] {
                assert_eq!((fluid_amount(st, water), fluid_amount(st, !water), is_falling(st, water)), (amount, 0, level >= 8), "{st}");
            }
        }
        let st = |n| atomic_data::default_state_by_name(n).unwrap();
        assert_eq!(fluid_amount(st("bubble_column"), true), 8);
        assert_eq!(fluid_amount(atomic_data::set_waterlogged(st("oak_slab"), true), true), 8);
        assert_eq!(fluid_amount(st("oak_slab"), true), 0);
    }
}

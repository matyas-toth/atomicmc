//! `WorldGenLevel`: what features and structure pieces may do to the world.

use super::random::RandomSource;
use crate::blocks;
use crate::view::ShapeLevel;
use atomic_protocol::types::BlockPos;

/// `Heightmap.Types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum HeightmapKind {
    WorldSurfaceWg = 0,
    WorldSurface = 1,
    OceanFloorWg = 2,
    OceanFloor = 3,
    MotionBlocking = 4,
    MotionBlockingNoLeaves = 5,
}

impl HeightmapKind {
    pub fn parse(s: &str) -> Self {
        match s {
            "WORLD_SURFACE_WG" => Self::WorldSurfaceWg,
            "WORLD_SURFACE" => Self::WorldSurface,
            "OCEAN_FLOOR_WG" => Self::OceanFloorWg,
            "OCEAN_FLOOR" => Self::OceanFloor,
            "MOTION_BLOCKING" => Self::MotionBlocking,
            _ => Self::MotionBlockingNoLeaves,
        }
    }
}

/// Random source handed to features.
pub type Rand<'a> = &'a mut dyn RandomSource;

/// Block access used by features, tree decorators and structure pieces. Implemented by the
/// generation region (3x3 proto chunks) and by live worlds (saplings, bone meal), so feature
/// code is written once.
pub trait WorldGenLevel: ShapeLevel {
    fn seed(&self) -> i64;
    fn min_y(&self) -> i32;
    /// Inclusive (`getMaxY`).
    fn max_y(&self) -> i32;
    fn sea_level(&self) -> i32;
    /// `ensureCanWrite`.
    fn can_write(&self, pos: BlockPos) -> bool;
    /// `setBlock(pos, state, flags)`; false when outside the writable region.
    fn set_block(&mut self, pos: BlockPos, state: u16, flags: u32) -> bool;
    /// `getHeight(kind, x, z)`: first free y above the matching top block.
    fn height(&self, kind: HeightmapKind, x: i32, z: i32) -> i32;
    /// Biome id at a block position (zoomed through `BiomeManager`).
    fn biome(&mut self, pos: BlockPos) -> u8;
    fn mark_post_process(&mut self, pos: BlockPos);
    /// Attach block entity data (loot tables, spawners, banner patterns) as SNBT without
    /// `x`/`y`/`z`/`id`.
    fn set_block_entity(&mut self, pos: BlockPos, id: &str, snbt: String);
    /// Add an entity from SNBT (without `Pos`/`id`).
    fn add_entity(&mut self, id: &str, pos: [f64; 3], snbt: String);
    /// `level.getRandom()`.
    fn level_random(&mut self) -> Rand<'_>;
    /// `destroyBlock(pos, drop)`.
    fn destroy_block(&mut self, pos: BlockPos, drop: bool);
    /// `playSound` and `levelEvent`, which nobody hears while a world is made.
    fn sound(&mut self, _id: &'static str, _pos: BlockPos) {}
    fn level_event(&mut self, _id: i32, _pos: BlockPos, _data: i32) {}
    /// `Block.pushEntitiesUp`
    fn push_up(&mut self, _pos: BlockPos) {}
}

/// `isEmptyBlock`.
#[inline]
pub fn empty(l: &dyn WorldGenLevel, p: BlockPos) -> bool {
    blocks::is_air(l.get_block(p))
}

#[inline]
pub fn off(p: BlockPos, x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos::new(p.x + x, p.y + y, p.z + z)
}

#[inline]
pub fn up(p: BlockPos, n: i32) -> BlockPos {
    off(p, 0, n, 0)
}

pub use crate::vredstone::rel as rel_dir;

/// `BlockPos.betweenClosed`: x fastest, then y, then z.
pub fn between(a: BlockPos, b: BlockPos) -> impl Iterator<Item = BlockPos> {
    let (lo, hi) = (
        BlockPos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
        BlockPos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
    );
    (lo.z..=hi.z).flat_map(move |z| (lo.y..=hi.y).flat_map(move |y| (lo.x..=hi.x).map(move |x| BlockPos::new(x, y, z))))
}

/// `BlockPos.withinManhattan`.
pub fn within_manhattan(p: BlockPos, sx: i32, sy: i32, sz: i32) -> impl Iterator<Item = BlockPos> {
    (0..=sx + sy + sz).flat_map(move |depth| {
        let mx = sx.min(depth);
        (-mx..=mx).flat_map(move |x| {
            let my = sy.min(depth - x.abs());
            (-my..=my).flat_map(move |y| {
                let z = depth - x.abs() - y.abs();
                let n = if z > sz {
                    0
                } else if z == 0 {
                    1
                } else {
                    2
                };
                (0..n).map(move |i| off(p, x, y, if i == 0 { z } else { -z }))
            })
        })
    })
}

pub fn manhattan(a: BlockPos, b: BlockPos) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs()
}

/// `Util.shuffle`.
pub fn shuffle<T>(v: &mut [T], r: Rand) {
    for i in (2..=v.len()).rev() {
        let j = r.next_int(i as i32) as usize;
        v.swap(i - 1, j);
    }
}

pub use super::pos_set::PosSet;

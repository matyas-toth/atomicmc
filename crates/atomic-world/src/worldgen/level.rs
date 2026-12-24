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

/// `java.util.HashSet<BlockPos>` with its iteration order, which decides the order tree
/// decorators and patch vegetation consume random numbers in, and how leaf distances spread.
#[derive(Default, Clone)]
pub struct PosSet {
    buckets: Vec<Vec<BlockPos>>,
    len: usize,
    /// No element lives in a bucket below this index.
    first: usize,
}

fn pos_hash(p: BlockPos) -> u32 {
    let h = (p.y.wrapping_add(p.z.wrapping_mul(31))).wrapping_mul(31).wrapping_add(p.x) as u32;
    h ^ (h >> 16)
}

impl PosSet {
    fn bucket(&self, p: BlockPos) -> usize {
        pos_hash(p) as usize & (self.buckets.len() - 1)
    }

    pub fn contains(&self, p: &BlockPos) -> bool {
        self.len != 0 && self.buckets[self.bucket(*p)].contains(p)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn insert(&mut self, p: BlockPos) -> bool {
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
        }
        let b = self.bucket(p);
        if self.buckets[b].contains(&p) {
            return false;
        }
        // `treeifyBin` resizes small tables instead of treeifying.
        let long_chain = self.buckets[b].len() >= 8 && self.buckets.len() < 64;
        self.buckets[b].push(p);
        self.first = self.first.min(b);
        self.len += 1;
        if long_chain {
            self.grow();
        }
        if self.len > self.buckets.len() * 3 / 4 {
            self.grow();
        }
        true
    }

    fn grow(&mut self) {
        let old = std::mem::take(&mut self.buckets);
        self.buckets = vec![Vec::new(); old.len() * 2];
        for p in old.into_iter().flatten() {
            let b = self.bucket(p);
            self.buckets[b].push(p);
        }
        self.first = 0;
    }

    /// `iterator().next()` followed by `remove()`.
    pub fn pop_first(&mut self) -> Option<BlockPos> {
        if self.len == 0 {
            return None;
        }
        while self.buckets[self.first].is_empty() {
            self.first += 1;
        }
        self.len -= 1;
        Some(self.buckets[self.first].remove(0))
    }

    /// Elements in `HashSet` iteration order.
    pub fn iter(&self) -> impl Iterator<Item = &BlockPos> {
        self.buckets.iter().flatten()
    }

    pub fn iter_order(&self) -> Vec<BlockPos> {
        self.iter().copied().collect()
    }
}

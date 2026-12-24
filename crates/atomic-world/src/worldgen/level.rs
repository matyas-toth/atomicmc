//! `WorldGenLevel`: what features and structure pieces may do to the world.

use atomic_protocol::types::BlockPos;

use crate::Dimension;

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

/// Block access used by features, tree decorators and structure pieces. Implemented by the
/// generation region (3x3 proto chunks) and by live worlds (saplings, bone meal), so feature
/// code is written once.
pub trait WorldGenLevel {
    fn dimension(&self) -> Dimension;
    fn seed(&self) -> i64;
    fn min_y(&self) -> i32;
    /// Exclusive upper bound (`minY + height`).
    fn max_y_exclusive(&self) -> i32;
    fn sea_level(&self) -> i32;
    /// Block state id; air outside the build height.
    fn block(&self, pos: BlockPos) -> u16;
    /// `setBlock(pos, state, flags)`; false when outside the writable region.
    fn set_block(&mut self, pos: BlockPos, state: u16, flags: u32) -> bool;
    /// `getHeight(kind, x, z)`: first free y above the matching top block.
    fn height(&self, kind: HeightmapKind, x: i32, z: i32) -> i32;
    /// Biome path (`"plains"`) at a block position (zoomed through `BiomeManager`).
    fn biome(&self, pos: BlockPos) -> &'static str;
    /// Attach block entity data (loot tables, spawners, banner patterns) as SNBT without
    /// `x`/`y`/`z`/`id`.
    fn set_block_entity(&mut self, pos: BlockPos, id: &'static str, snbt: String);
    /// Add an entity from SNBT (without `Pos`/`id`).
    fn add_entity(&mut self, id: &str, pos: [f64; 3], snbt: String);
    /// `scheduleTick(pos, fluid, 0)` after generation.
    fn schedule_fluid_tick(&mut self, pos: BlockPos);
    fn schedule_block_tick(&mut self, pos: BlockPos, delay: u32);
}

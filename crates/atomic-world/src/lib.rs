pub mod blocks;
pub mod generator;
pub mod overlay;
pub mod section;

pub const WORLD_MIN_Y: i32 = -64;
pub const WORLD_HEIGHT: i32 = 384;
pub const WORLD_MAX_Y: i32 = WORLD_MIN_Y + WORLD_HEIGHT - 1;
pub const NUM_SECTIONS: usize = 24;
pub const SECTION_VOLUME: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    #[inline]
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    #[inline]
    pub const fn from_block(bx: i32, bz: i32) -> Self {
        Self {
            x: bx.div_euclid(16),
            z: bz.div_euclid(16),
        }
    }
}

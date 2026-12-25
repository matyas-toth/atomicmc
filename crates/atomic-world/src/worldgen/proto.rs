//! `ProtoChunk`: dense chunk under construction with the generator's heightmaps.

use super::level::HeightmapKind;
use crate::Dimension;
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;

pub const HEIGHTMAPS: usize = 6;

/// Generated block entity (`nbt` is SNBT without position and id).
#[derive(Debug, Clone, PartialEq)]
pub struct ProtoBlockEntity {
    pub pos: BlockPos,
    pub id: String,
    pub nbt: String,
}

/// Generated entity (`nbt` is SNBT without position and id).
#[derive(Debug, Clone, PartialEq)]
pub struct ProtoEntity {
    pub id: String,
    pub pos: [f64; 3],
    pub nbt: String,
}

#[derive(Clone)]
pub struct Proto {
    pub dim: Dimension,
    pub cx: i32,
    pub cz: i32,
    pub min_y: i32,
    pub height: i32,
    /// `[y][z][x]`
    pub blocks: Vec<u16>,
    /// First free y relative to `min_y` per column (`[z][x]`), per heightmap type.
    pub heights: [[u16; 256]; HEIGHTMAPS],
    /// Quart biomes `[y][z][x]`.
    pub biomes: Vec<u8>,
    /// Positions whose fluids/shapes update when the chunk is promoted.
    pub post_process: Vec<BlockPos>,
    pub block_entities: Vec<ProtoBlockEntity>,
    pub entities: Vec<ProtoEntity>,
    /// `(position, fluid)`
    pub fluid_ticks: Vec<(BlockPos, u16)>,
    /// `(position, block, delay)`
    pub block_ticks: Vec<(BlockPos, u16, u32)>,
    /// Carving mask, same layout as `blocks`.
    pub carved: Vec<u64>,
    /// Heightmaps updated by `set`: the `_WG` pair until carving is done, the final four after.
    pub final_heightmaps: bool,
}

/// `Heightmap.Types.isOpaque`.
#[inline]
pub fn is_opaque(kind: usize, st: u16) -> bool {
    match kind {
        0 | 1 => !crate::blocks::is_air(st),
        2 | 3 => state_bits::blocks_motion(st),
        4 => state_bits::blocks_motion(st) || state_bits::fluid_kind(st) != 0,
        _ => {
            (state_bits::blocks_motion(st) || state_bits::fluid_kind(st) != 0)
                && !atomic_data::is_instance(st, atomic_data::BlockClass::LeavesBlock)
        }
    }
}

impl Proto {
    pub fn new(dim: Dimension, cx: i32, cz: i32) -> Self {
        let n = (dim.height() * 256) as usize;
        Proto {
            dim,
            cx,
            cz,
            min_y: dim.min_y(),
            height: dim.height(),
            blocks: vec![0; n],
            heights: [[0; 256]; HEIGHTMAPS],
            biomes: Vec::new(),
            post_process: Vec::new(),
            block_entities: Vec::new(),
            entities: Vec::new(),
            fluid_ticks: Vec::new(),
            block_ticks: Vec::new(),
            carved: vec![0; n / 64],
            final_heightmaps: false,
        }
    }

    #[inline(always)]
    pub fn index(&self, x: i32, y: i32, z: i32) -> usize {
        (((y - self.min_y) << 8) | ((z & 15) << 4) | (x & 15)) as usize
    }

    #[inline]
    pub fn in_height(&self, y: i32) -> bool {
        y >= self.min_y && y < self.min_y + self.height
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        if self.in_height(y) { self.blocks[self.index(x, y, z)] } else { 0 }
    }

    /// Raw write without heightmap updates.
    #[inline(always)]
    pub fn put(&mut self, x: i32, y: i32, z: i32, st: u16) {
        let i = self.index(x, y, z);
        self.blocks[i] = st;
    }

    /// Fill a noise cell with one state per layer, without heightmap updates.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_cell(&mut self, x: i32, y: i32, z: i32, w: i32, h: i32, state: impl Fn(i32) -> u16) {
        for yy in y..y + h {
            let s = state(yy);
            if s == 0 {
                continue;
            }
            for zz in z..z + w {
                let i = self.index(x, yy, zz);
                self.blocks[i..i + w as usize].fill(s);
            }
        }
    }

    /// `ProtoChunk.setBlockState`.
    pub fn set(&mut self, x: i32, y: i32, z: i32, st: u16) -> Option<u16> {
        if !self.in_height(y) {
            return None;
        }
        let i = self.index(x, y, z);
        let old = std::mem::replace(&mut self.blocks[i], st);
        let kinds: &[usize] = if self.final_heightmaps { &[1, 3, 4, 5] } else { &[0, 2] };
        for k in kinds {
            self.update_heightmap(*k, x, y, z, st);
        }
        Some(old)
    }

    /// `Heightmap.update`.
    fn update_heightmap(&mut self, kind: usize, x: i32, y: i32, z: i32, st: u16) {
        let c = (((z & 15) << 4) | (x & 15)) as usize;
        let first = self.heights[kind][c] as i32;
        let ry = y - self.min_y;
        if ry <= first - 2 {
            return;
        }
        if is_opaque(kind, st) {
            if ry >= first {
                self.heights[kind][c] = ry as u16 + 1;
            }
        } else if first - 1 == ry {
            let mut h = 0;
            for yy in (0..ry).rev() {
                if is_opaque(kind, self.blocks[((yy as usize) << 8) | c]) {
                    h = yy as u16 + 1;
                    break;
                }
            }
            self.heights[kind][c] = h;
        }
    }

    fn prime(&mut self, kinds: &[usize]) {
        for c in 0..256usize {
            let mut left: [bool; HEIGHTMAPS] = [false; HEIGHTMAPS];
            for k in kinds {
                self.heights[*k][c] = 0;
                left[*k] = true;
            }
            let mut n = kinds.len();
            for y in (0..self.height as usize).rev() {
                let st = self.blocks[(y << 8) | c];
                if st == 0 {
                    continue;
                }
                for k in kinds {
                    if left[*k] && is_opaque(*k, st) {
                        self.heights[*k][c] = y as u16 + 1;
                        left[*k] = false;
                        n -= 1;
                    }
                }
                if n == 0 {
                    break;
                }
            }
        }
    }

    pub fn prime_worldgen_heightmaps(&mut self) {
        self.prime(&[0, 2]);
    }

    /// `Heightmap.primeHeightmaps(chunk, FINAL_HEIGHTMAPS)`.
    pub fn prime_final_heightmaps(&mut self) {
        self.prime(&[1, 3, 4, 5]);
    }

    /// First free y (`getHeight(kind, x, z) + 1`).
    #[inline]
    pub fn first_free(&self, kind: HeightmapKind, x: i32, z: i32) -> i32 {
        self.heights[kind as usize][(((z & 15) << 4) | (x & 15)) as usize] as i32 + self.min_y
    }

    pub fn mark_post_process(&mut self, x: i32, y: i32, z: i32) {
        if self.in_height(y) {
            self.post_process.push(BlockPos::new(x, y, z));
        }
    }

    /// Stored biome at quart coordinates (clamped vertically, `ChunkAccess.getNoiseBiome`).
    #[inline]
    pub fn biome(&self, qx: i32, qy: i32, qz: i32) -> u8 {
        let y = (qy - (self.min_y >> 2)).clamp(0, (self.height >> 2) - 1);
        self.biomes[((y << 4) | ((qz & 3) << 2) | (qx & 3)) as usize]
    }

    #[inline]
    pub fn carve_mark(&mut self, x: i32, y: i32, z: i32) -> bool {
        let i = self.index(x, y, z);
        let old = self.carved[i >> 6] >> (i & 63) & 1 != 0;
        self.carved[i >> 6] |= 1 << (i & 63);
        old
    }
}

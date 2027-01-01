//! `WorldGenRegion`: the 3x3 proto chunks one chunk's decoration may read and write.

use super::biome;
use super::level::{HeightmapKind, Rand, WorldGenLevel};
use super::pipeline::Generator;
use super::proto::{Carved, Column, ProtoBlockEntity, ProtoEntity};
use super::random::Rng;
use crate::view::{BlockView, ShapeLevel};
use crate::vredstone::bname;
use crate::DimensionKind;
use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Changed blocks around a chunk. There are thousands per chunk, and they are kept for a while, so
/// each takes 6 bytes: where it is in the 3x3 chunks (`y`, `z` and `x`), then its state.
#[derive(Default)]
pub struct Changes {
    /// Lowest corner of the 3x3 chunks.
    from: (i32, i32, i32),
    list: Box<[[u16; 3]]>,
}

impl Changes {
    fn new(from: (i32, i32, i32), list: impl Iterator<Item = (BlockPos, u16)>) -> Self {
        let pack = |(p, st): (BlockPos, u16)| {
            let (x, y, z) = (p.x - from.0, p.y - from.1, p.z - from.2);
            debug_assert!((0..48).contains(&x) && (0..48).contains(&z) && y >= 0);
            [y as u16, (z << 8 | x) as u16, st]
        };
        // Collected in two steps, as nobody knows the length before.
        Changes { from, list: list.map(pack).collect::<Vec<_>>().into_boxed_slice() }
    }

    pub fn iter(&self) -> impl Iterator<Item = (BlockPos, u16)> + '_ {
        let (x, y, z) = self.from;
        self.list.iter().map(move |[h, xz, st]| (BlockPos::new(x + (xz & 255) as i32, y + *h as i32, z + (xz >> 8) as i32), *st))
    }
}

/// What decorating one chunk changed, relative to the carved chunks around it.
#[derive(Default)]
pub struct Decoration {
    /// Final state of every changed block, in first-write order.
    pub blocks: Changes,
    pub block_entities: Vec<ProtoBlockEntity>,
    pub entities: Vec<ProtoEntity>,
    pub post_process: Vec<BlockPos>,
    pub fluid_ticks: Vec<(BlockPos, u16)>,
    pub block_ticks: Vec<(BlockPos, u16, u32)>,
}

pub struct Region<'a> {
    source: &'a Generator,
    cx: i32,
    cz: i32,
    min_y: i32,
    height: i32,
    columns: Vec<Column>,
    written: Vec<(BlockPos, u16)>,
    seen: rustc_hash::FxHashSet<BlockPos>,
    block_entities: FxHashMap<BlockPos, (String, String)>,
    pub out: Decoration,
    random: Rng,
    biomes: FxHashMap<(i32, i32), Arc<[u8]>>,
    /// Last zoom cell and its biome if uniform.
    last_cell: Option<((i32, i32, i32), Option<u8>)>,
    /// Every write with the feature that made it (diagnostics only).
    pub trace: Option<Vec<(BlockPos, u16, &'static str)>>,
    pub current: &'static str,
}

impl<'a> Region<'a> {
    /// `chunks` are the nine carved chunks, x major (`(dx + 1) * 3 + dz + 1`).
    pub fn new(source: &'a Generator, cx: i32, cz: i32, chunks: &[Arc<Carved>]) -> Self {
        let dim = source.noise.dim;
        let random = source.region_random.at(cx * 16, 0, cz * 16);
        let columns = chunks.iter().map(|c| c.column()).collect();
        Region {
            source,
            cx,
            cz,
            min_y: dim.min_y(),
            height: dim.height(),
            columns,
            written: Vec::new(),
            seen: Default::default(),
            block_entities: FxHashMap::default(),
            out: Decoration::default(),
            random,
            biomes: FxHashMap::default(),
            last_cell: None,
            trace: None,
            current: "",
        }
    }

    /// Apply the decoration of a chunk generated earlier; it is not part of this chunk's output.
    pub fn preload(&mut self, d: &Decoration) {
        for (p, st) in d.blocks.iter() {
            if let Some(ci) = self.column(p.x, p.z) {
                self.write(ci, p, st);
            }
        }
    }

    /// Block and heightmap write; the old state.
    fn write(&mut self, ci: usize, p: BlockPos, st: u16) -> u16 {
        let i = self.index(p);
        self.columns[ci].set(i, st)
    }

    #[inline]
    fn column(&self, x: i32, z: i32) -> Option<usize> {
        let (dx, dz) = ((x >> 4) - self.cx + 1, (z >> 4) - self.cz + 1);
        if (0..3).contains(&dx) && (0..3).contains(&dz) { Some((dx * 3 + dz) as usize) } else { None }
    }

    #[inline]
    fn index(&self, p: BlockPos) -> usize {
        (((p.y - self.min_y) << 8) | ((p.z & 15) << 4) | (p.x & 15)) as usize
    }

    /// Stored quart biome.
    fn quart(&mut self, x: i32, y: i32, z: i32) -> u8 {
        let q = (y - (self.min_y >> 2)).clamp(0, (self.height >> 2) - 1);
        let key = (x >> 2, z >> 2);
        let source = self.source;
        let c = self.biomes.entry(key).or_insert_with(|| source.biomes(key.0, key.1));
        c[((q << 4) | ((z & 3) << 2) | (x & 3)) as usize]
    }

    pub fn into_decoration(self) -> Decoration {
        let mut out = self.out;
        let changed = self.written.into_iter().filter_map(|(p, original)| {
            let c = {
                let (dx, dz) = ((p.x >> 4) - self.cx + 1, (p.z >> 4) - self.cz + 1);
                &self.columns[(dx * 3 + dz) as usize]
            };
            let i = (((p.y - self.min_y) << 8) | ((p.z & 15) << 4) | (p.x & 15)) as usize;
            let now = c.get(i);
            (now != original).then_some((p, now))
        });
        out.blocks = Changes::new((self.cx * 16 - 16, self.min_y, self.cz * 16 - 16), changed);
        let mut be: Vec<_> = self.block_entities.into_iter().collect();
        be.sort_by_key(|(p, _)| (p.y, p.z, p.x));
        out.block_entities = be.into_iter().map(|(pos, (id, nbt))| ProtoBlockEntity { pos, id, nbt }).collect();
        out
    }
}

impl BlockView for Region<'_> {
    #[inline]
    fn get_block(&self, p: BlockPos) -> u16 {
        if p.y < self.min_y || p.y >= self.min_y + self.height {
            return 0;
        }
        let Some(c) = self.column(p.x, p.z) else { return 0 };
        self.columns[c].get(self.index(p))
    }

    fn dimension(&self) -> DimensionKind {
        self.source.noise.dim
    }

    /// Chunks are not lit yet: full sky light, no block light.
    fn raw_brightness(&self, _pos: BlockPos) -> u8 {
        if self.source.noise.dim == DimensionKind::TheNether { 0 } else { 15 }
    }
}

impl ShapeLevel for Region<'_> {
    fn schedule(&mut self, pos: BlockPos, block: u16, delay: u64, _priority: i8) {
        self.out.block_ticks.push((pos, block, delay as u32));
    }
    fn schedule_fluid(&mut self, pos: BlockPos, fluid: u16, _delay: u64) {
        self.out.fluid_ticks.push((pos, fluid));
    }
    fn has_scheduled(&self, pos: BlockPos, block: u16) -> bool {
        self.out.block_ticks.iter().any(|t| t.0 == pos && t.1 == block)
    }
    fn random_int(&mut self, bound: i32) -> i32 {
        use super::random::RandomSource;
        self.random.next_int(bound)
    }
    fn repeater_locked(&self, _pos: BlockPos, _st: u16) -> bool {
        false
    }
}

impl WorldGenLevel for Region<'_> {
    fn seed(&self) -> i64 {
        self.source.noise.seed
    }
    fn min_y(&self) -> i32 {
        self.min_y
    }
    fn max_y(&self) -> i32 {
        self.min_y + self.height - 1
    }
    fn sea_level(&self) -> i32 {
        self.source.noise.sea_level
    }
    #[inline]
    fn can_write(&self, p: BlockPos) -> bool {
        self.column(p.x, p.z).is_some()
    }

    fn set_block(&mut self, p: BlockPos, st: u16, flags: u32) -> bool {
        let Some(ci) = self.column(p.x, p.z) else { return false };
        if p.y < self.min_y || p.y >= self.min_y + self.height {
            return true;
        }
        if let Some(t) = &mut self.trace {
            t.push((p, st, self.current));
        }
        let old = self.write(ci, p, st);
        if self.seen.insert(p) {
            self.written.push((p, old));
        }
        if old != st && !self.block_entities.is_empty() {
            // Block entities disappear with their block; a new block of the same kind keeps none.
            let same = atomic_data::state_to_block_id(old) == atomic_data::state_to_block_id(st);
            if !same {
                self.block_entities.remove(&p);
            }
        }
        if flags & 16 == 0 && matches!(bname(st), "brown_mushroom" | "red_mushroom" | "magma_block") {
            self.mark_post_process(p);
        }
        true
    }

    #[inline]
    fn height(&self, kind: HeightmapKind, x: i32, z: i32) -> i32 {
        match self.column(x, z) {
            Some(c) => self.columns[c].heights[kind as usize][(((z & 15) << 4) | (x & 15)) as usize] as i32 + self.min_y,
            None => self.min_y,
        }
    }

    fn biome(&mut self, p: BlockPos) -> u8 {
        let cell = biome::zoom_cell(p);
        let uniform = match self.last_cell {
            Some((c, u)) if c == cell => u,
            _ => {
                let u = biome::uniform_cell(cell, |x, y, z| self.quart(x, y, z));
                self.last_cell = Some((cell, u));
                u
            }
        };
        if let Some(b) = uniform {
            return b;
        }
        let (x, y, z) = biome::zoom(self.source.noise.zoom_seed, p);
        self.quart(x, y, z)
    }

    fn mark_post_process(&mut self, p: BlockPos) {
        if self.can_write(p) && p.y >= self.min_y && p.y < self.min_y + self.height {
            self.out.post_process.push(p);
        }
    }

    fn set_block_entity(&mut self, p: BlockPos, id: &str, snbt: String) {
        if self.can_write(p) {
            self.block_entities.insert(p, (id.to_string(), snbt));
        }
    }

    fn add_entity(&mut self, id: &str, pos: [f64; 3], snbt: String) {
        self.out.entities.push(ProtoEntity { id: id.to_string(), pos, nbt: snbt });
    }

    fn level_random(&mut self) -> Rand<'_> {
        &mut self.random
    }

    fn destroy_block(&mut self, p: BlockPos, _drop: bool) {
        self.set_block(p, 0, 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_stay_what_they_were() {
        let from = (-928, -64, 1216);
        let list: Vec<_> = [(0, 0, 0), (47, 383, 47), (16, 255, 31), (1, 256, 0)]
            .iter()
            .enumerate()
            .map(|(i, (x, y, z))| (BlockPos::new(from.0 + x, from.1 + y, from.2 + z), u16::MAX - i as u16))
            .collect();
        assert_eq!(Changes::new(from, list.iter().copied()).iter().collect::<Vec<_>>(), list);
    }
}

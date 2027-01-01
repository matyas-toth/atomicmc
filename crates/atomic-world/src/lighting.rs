//! `LevelLightEngine`: exact sky and block light.
//!
//! Light follows from the blocks alone, so a generated chunk carries its light like its blocks:
//! computed once from the 3x3 chunks around it and shared by every tenant. Worlds keep their own
//! light only for chunks where a change reached, section by section.

use crate::blocks::AIR;
use crate::section::ChunkSection;
use crate::shapes::{covers, face_rects, Rect};
use crate::vredstone::Dir;
use crate::{ChunkPos, DimensionKind};
use atomic_data::{block_class, state_luminance, state_opacity, BlockClass as C};
use atomic_protocol::types::{BlockPos, PacketWriter};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

/// Light a block takes away (`BlockState.getLightBlock`).
#[inline]
pub fn light_opacity(state: u16) -> u8 {
    state_opacity(state)
}

/// `useShapeForLightOcclusion`
fn shaped(state: u16) -> bool {
    let prop = |k: &str| atomic_data::block_state::get_property(state, k);
    match block_class(state) {
        C::DaylightDetectorBlock
        | C::DirtPathBlock
        | C::EnchantingTableBlock
        | C::EndPortalFrameBlock
        | C::FarmBlock
        | C::LecternBlock
        | C::PistonHeadBlock
        | C::SculkSensorBlock
        | C::CalibratedSculkSensorBlock
        | C::SculkShriekerBlock
        | C::SnowLayerBlock
        | C::StairBlock
        | C::WeatheringCopperStairBlock
        | C::StonecutterBlock => true,
        C::SlabBlock | C::WeatheringCopperSlabBlock => prop("type") != Some("double"),
        C::PistonBaseBlock => prop("extended") == Some("true"),
        _ => false,
    }
}

struct Facts {
    /// Opacity, light given off, and whether the shape matters (0x80).
    state: Vec<(u8, u8)>,
    faces: FxHashMap<u16, [Vec<Rect>; 6]>,
}

fn facts() -> &'static Facts {
    static F: OnceLock<Facts> = OnceLock::new();
    F.get_or_init(|| {
        let n = atomic_data::state_count() as u16;
        let mut faces = FxHashMap::default();
        let state = (0..n)
            .map(|s| {
                let with_shape = shaped(s);
                if with_shape {
                    faces.insert(s, Dir::ALL.map(|d| face_rects(atomic_data::outline_boxes(s), d)));
                }
                (state_opacity(s).min(15) | (with_shape as u8) << 7, state_luminance(s))
            })
            .collect();
        Facts { state, faces }
    })
}

impl Facts {
    #[inline]
    fn cost(&self, s: u16) -> u8 {
        (self.state[s as usize].0 & 15).max(1)
    }

    #[inline]
    fn has_shape(&self, s: u16) -> bool {
        self.state[s as usize].0 & 0x80 != 0
    }

    /// `LightEngine.shapeOccludes`: nothing gets from one block to the next one in direction `d`.
    #[inline]
    fn blocked(&self, from: u16, to: u16, d: Dir) -> bool {
        if !self.has_shape(from) && !self.has_shape(to) {
            return false;
        }
        let mut l: Vec<Rect> = Vec::new();
        l.extend(self.faces.get(&from).into_iter().flat_map(|f| &f[d as usize]));
        l.extend(self.faces.get(&to).into_iter().flat_map(|f| &f[d.opposite() as usize]));
        covers(&l, [0.0, 0.0, 1.0, 1.0])
    }

    /// `ChunkSkyLightSources.isEdgeOccluded`: the sky does not reach `below` through `above`.
    #[inline]
    fn roofed(&self, above: u16, below: u16) -> bool {
        self.state[below as usize].0 & 15 != 0 || self.blocked(above, below, Dir::Down)
    }
}

/// Whether light changes when one block takes the place of another.
pub fn differs(a: u16, b: u16) -> bool {
    let f = facts();
    a != b && (f.state[a as usize] != f.state[b as usize] || f.has_shape(a))
}

/// Light of one section, 4 bits each in the order `[y][z][x]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layer {
    Flat(u8),
    Full(Arc<[u8; 2048]>),
}

impl Layer {
    #[inline]
    pub fn get(&self, i: usize) -> u8 {
        match self {
            Layer::Flat(v) => *v,
            Layer::Full(a) => a[i >> 1] >> ((i & 1) * 4) & 15,
        }
    }

    fn set(&mut self, i: usize, v: u8) {
        if let Layer::Flat(old) = self {
            if *old == v {
                return;
            }
            *self = Layer::Full(Arc::new([*old * 0x11; 2048]));
        }
        if let Layer::Full(a) = self {
            let b = &mut Arc::make_mut(a)[i >> 1];
            *b = if i & 1 == 0 { *b & 0xF0 | v } else { *b & 0x0F | v << 4 };
        }
    }

    fn from_dense(l: &[u8]) -> Self {
        if l.iter().all(|v| *v == l[0]) {
            return Layer::Flat(l[0]);
        }
        let mut a = [0u8; 2048];
        a.iter_mut().zip(l.chunks_exact(2)).for_each(|(o, p)| *o = p[0] | p[1] << 4);
        Layer::Full(Arc::new(a))
    }

    pub fn heap_bytes(&self) -> usize {
        matches!(self, Layer::Full(_)) as usize * 2064
    }

    fn bytes(&self) -> [u8; 2048] {
        match self {
            Layer::Flat(v) => [v * 0x11; 2048],
            Layer::Full(a) => **a,
        }
    }
}

/// Below every block, for columns the sky falls right through.
const OPEN: i16 = i16::MIN;

/// Light of a chunk: one layer per section, one below and one above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkLight {
    pub sky: Box<[Layer]>,
    pub block: Box<[Layer]>,
    /// `ChunkSkyLightSources`: lowest y the sky reaches straight down, per column `[z][x]`.
    pub lowest: Box<[i16; 256]>,
    /// Layers clients are told about: those next to anything but air.
    pub stored: u32,
}

/// Bits of the layers next to sections with blocks.
pub fn next_to_blocks(filled: u32) -> u32 {
    filled | filled << 1 | filled << 2
}

/// `[z][x]` neighbours of a column in a region 48 wide.
const W: usize = 48;

impl ChunkLight {
    /// Light of a superflat or empty chunk whose neighbours are the same.
    pub fn compute_alone(dim: DimensionKind, sections: &[Arc<ChunkSection>]) -> Self {
        Self::compute(dim, &[sections; 9], &[])
    }

    /// Light of the chunk in the middle of 3x3 (x major), with some blocks changed: their column
    /// counted from the first chunk (`[x, z]`), their height above the bottom, and what they are.
    pub fn compute(dim: DimensionKind, near: &[&[Arc<ChunkSection>]; 9], changes: &[(usize, usize, usize, u16)]) -> Self {
        let f = facts();
        let n = near[4].len();
        let min_y = dim.min_y();
        let filled = |s: &[Arc<ChunkSection>]| s.iter().enumerate().fold(0u32, |a, (i, s)| a | ((s.non_air_count > 0) as u32) << i);
        let stored = next_to_blocks(near.iter().fold(0, |a, s| a | filled(s)));
        // Nothing but air above this.
        let used = near.iter().map(|s| s.iter().rposition(|s| s.non_air_count > 0).map_or(0, |i| i + 1)).max().unwrap_or(0);
        // Blocks on top shine into the section above.
        let used = if used == 0 { 0 } else { used + 1 };
        let h = used * 16;
        let has_sky = dim == DimensionKind::Overworld;
        let mut states = vec![AIR; W * W * h];
        let mut glow: Vec<(u32, u8)> = Vec::new();
        for (c, sections) in near.iter().enumerate() {
            let (x0, z0) = (c / 3 * 16, c % 3 * 16);
            for (i, s) in sections.iter().take(used).enumerate() {
                if s.non_air_count == 0 {
                    continue;
                }
                let dense = s.to_dense();
                let glows = s.any_state(|b| f.state[b as usize].1 > 0);
                for (row, b) in dense.chunks_exact(16).enumerate() {
                    let at = ((i * 16 + (row >> 4)) * W + z0 + (row & 15)) * W + x0;
                    states[at..at + 16].copy_from_slice(b);
                    if glows {
                        glow.extend(b.iter().enumerate().filter_map(|(k, b)| Some(((at + k) as u32, Some(f.state[*b as usize].1).filter(|v| *v > 0)?))));
                    }
                }
            }
        }
        for (x, z, y, st) in changes.iter().filter(|c| c.2 < h) {
            let i = (y * W + z) * W + x;
            if f.state[states[i] as usize].1 > 0 {
                glow.retain(|g| g.0 != i as u32);
            }
            states[i] = *st;
            if f.state[*st as usize].1 > 0 {
                glow.push((i as u32, f.state[*st as usize].1));
            }
        }
        // How far a place is from the chunk in the middle: light that ends before it is no use.
        let away = |v: usize| if v < 16 { 16 - v as i32 } else { (v as i32 - 31).max(0) } as u8;
        let spread = |light: &mut [u8], q: &mut VecDeque<(u32, u8)>| {
            while let Some((at, level)) = q.pop_front() {
                let i = at as usize;
                if light[i] != level {
                    continue;
                }
                let (x, z, y) = (i % W, i / W % W, i / (W * W));
                if level <= (away(x) + away(z)).max(1) {
                    continue;
                }
                let from = states[i];
                for d in Dir::ALL {
                    let j = match d {
                        Dir::Down if y > 0 => i - W * W,
                        Dir::Up if y + 1 < h => i + W * W,
                        Dir::North if z > 0 => i - W,
                        Dir::South if z + 1 < W => i + W,
                        Dir::West if x > 0 => i - 1,
                        Dir::East if x + 1 < W => i + 1,
                        _ => continue,
                    };
                    if light[j] + 1 >= level {
                        continue;
                    }
                    let to = states[j];
                    let v = level.saturating_sub(f.cost(to));
                    if v > light[j] && !f.blocked(from, to, d) {
                        light[j] = v;
                        if v > 1 {
                            q.push_back((j as u32, v));
                        }
                    }
                }
            }
        };
        let mut q = VecDeque::new();
        let mut block = vec![0u8; W * W * h];
        // Brightest first, so that few places are visited twice.
        glow.sort_unstable_by_key(|g| std::cmp::Reverse(g.1));
        for (at, v) in glow {
            block[at as usize] = v;
            q.push_back((at, v));
        }
        spread(&mut block, &mut q);
        let mut lowest = vec![OPEN; W * W];
        let mut sky = Vec::new();
        if has_sky {
            sky = vec![0u8; W * W * h];
            for (c, low) in lowest.iter_mut().enumerate() {
                let mut above = AIR;
                for y in (0..h).rev() {
                    let i = y * W * W + c;
                    if f.roofed(above, states[i]) {
                        *low = (min_y + y as i32 + 1) as i16;
                        break;
                    }
                    above = states[i];
                    sky[i] = 15;
                }
            }
            for z in 0..W {
                for x in 0..W {
                    let c = z * W + x;
                    let low = |c: usize| if lowest[c] == OPEN { 0 } else { (lowest[c] as i32 - min_y) as usize };
                    let from = low(c);
                    // Up to where a neighbour column is roofed; the lowest one also looks down.
                    let mut to = from + 1;
                    for (ok, o) in [(x > 0, c.wrapping_sub(1)), (x + 1 < W, c + 1), (z > 0, c.wrapping_sub(W)), (z + 1 < W, c + W)] {
                        if ok {
                            to = to.max(low(o));
                        }
                    }
                    q.extend((from..to.min(h)).map(|y| ((y * W * W + c) as u32, 15)));
                }
            }
            spread(&mut sky, &mut q);
        }
        let cut = |light: &[u8], above: u8, below: u8| -> Box<[Layer]> {
            let mut out = vec![Layer::Flat(below)];
            let mut dense = [0u8; 4096];
            for i in 0..n + 1 {
                if i >= used {
                    out.push(Layer::Flat(above));
                    continue;
                }
                for (row, o) in dense.chunks_exact_mut(16).enumerate() {
                    let at = ((i * 16 + (row >> 4)) * W + 16 + (row & 15)) * W + 16;
                    o.copy_from_slice(&light[at..at + 16]);
                }
                out.push(Layer::from_dense(&dense));
            }
            out.into()
        };
        let own: Box<[i16; 256]> = Box::new(std::array::from_fn(|i| lowest[(16 + (i >> 4)) * W + 16 + (i & 15)]));
        let void = has_sky && own.iter().all(|l| *l == OPEN);
        ChunkLight {
            sky: if has_sky { cut(&sky, 15, void as u8 * 15) } else { vec![Layer::Flat(0); n + 2].into() },
            block: cut(&block, 0, 0),
            lowest: own,
            stored,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.sky.iter().chain(&self.block).map(|l| std::mem::size_of::<Layer>() + l.heap_bytes()).sum::<usize>() + 512
    }

    /// `ClientboundLightUpdatePacketData` of the layers in `mask`.
    pub fn write_wire(&self, w: &mut PacketWriter, sky: u32, block: u32) {
        let split = |l: &[Layer], mask: u32| {
            let (mut full, mut empty) = (0u64, 0u64);
            for (i, l) in l.iter().enumerate().filter(|(i, _)| mask >> i & 1 != 0) {
                *(if *l == Layer::Flat(0) { &mut empty } else { &mut full }) |= 1 << i;
            }
            (full, empty)
        };
        let (s, b) = (split(&self.sky, sky), split(&self.block, block));
        for m in [s.0, b.0, s.1, b.1] {
            w.write_varint((m != 0) as i32);
            if m != 0 {
                w.write_u64(m);
            }
        }
        for (l, m) in [(&self.sky, s.0), (&self.block, b.0)] {
            w.write_varint(m.count_ones() as i32);
            for (_, l) in l.iter().enumerate().filter(|(i, _)| m >> i & 1 != 0) {
                w.write_varint(2048);
                w.write_bytes(&l.bytes());
            }
        }
    }
}

/// What the engine needs to know about a world.
pub trait LitWorld {
    fn dim(&self) -> DimensionKind;
    fn state(&self, p: BlockPos) -> u16;
    /// Light of a chunk to read; `None` when it is not there.
    fn light(&self, c: ChunkPos) -> Option<&ChunkLight>;
    /// Light of a chunk to change.
    fn light_mut(&mut self, c: ChunkPos) -> Option<&mut ChunkLight>;
}

/// Layers that changed, per chunk: sky, block.
pub type Changed = FxHashMap<ChunkPos, (u32, u32)>;

struct Engine<'a, T> {
    w: &'a mut T,
    f: &'static Facts,
    sky: bool,
    min_y: i32,
    height: i32,
    /// Place, level, and the direction it came from.
    less: VecDeque<(BlockPos, u8, Option<Dir>)>,
    /// Place, level, and whether the place shines on its own; other entries only count while the
    /// place still has that level.
    more: VecDeque<(BlockPos, u8, bool)>,
    changed: Changed,
}

impl<T: LitWorld> Engine<'_, T> {
    /// Layer and index of a place, if there is light at all.
    fn at(&self, p: BlockPos) -> Option<(usize, usize)> {
        let y = p.y - self.min_y + 16;
        (0..self.height + 32).contains(&y).then(|| ((y >> 4) as usize, ((y & 15) << 8 | (p.z & 15) << 4 | p.x & 15) as usize))
    }

    fn get(&self, p: BlockPos) -> Option<u8> {
        let (l, i) = self.at(p)?;
        let c = self.w.light(ChunkPos::from_block(p.x, p.z))?;
        Some(if self.sky { &c.sky } else { &c.block }[l].get(i))
    }

    fn set(&mut self, p: BlockPos, v: u8) {
        let Some((l, i)) = self.at(p) else { return };
        let c = ChunkPos::from_block(p.x, p.z);
        let Some(light) = self.w.light_mut(c) else { return };
        let layer = &mut if self.sky { &mut light.sky } else { &mut light.block }[l];
        if layer.get(i) != v {
            layer.set(i, v);
            let e = self.changed.entry(c).or_default();
            *(if self.sky { &mut e.0 } else { &mut e.1 }) |= 1 << l;
        }
    }

    fn lowest(&self, x: i32, z: i32) -> Option<i32> {
        let l = self.w.light(ChunkPos::from_block(x, z))?.lowest[((z & 15) << 4 | x & 15) as usize];
        Some(if l == OPEN { i32::MIN } else { l as i32 })
    }

    /// What a place shines with on its own.
    fn own(&self, p: BlockPos, st: u16) -> u8 {
        if !self.sky {
            return self.f.state[st as usize].1;
        }
        if self.lowest(p.x, p.z).is_some_and(|l| p.y >= l) { 15 } else { 0 }
    }

    /// `checkNode`
    fn check(&mut self, p: BlockPos) {
        let Some(old) = self.get(p) else { return };
        let own = self.own(p, self.w.state(p));
        if own < old {
            self.set(p, 0);
            self.less.push_back((p, old, None));
        } else if self.sky && own == 15 {
            // The shape may let light out in other directions now.
            self.less.push_back((p, 15, None));
        } else {
            // Light around may get in now.
            self.less.push_back((p, 1, None));
        }
        if own > 0 {
            self.more.push_back((p, own, true));
        }
    }

    /// The column of a changed block: the sky may reach less far down, or further.
    fn check_column(&mut self, p: BlockPos) {
        let Some(old) = self.lowest(p.x, p.z) else { return };
        let bottom = self.min_y - 16;
        let mut above = self.w.state(BlockPos::new(p.x, p.y + 1, p.z));
        // Above the changed block and the one on top of it, everything is as it was.
        if p.y + 1 < old {
            return;
        }
        let mut new = i32::MIN;
        let mut y = p.y;
        if old > p.y + 1 && old != i32::MIN {
            new = old;
            y = self.min_y - 1;
        }
        while y >= self.min_y {
            let st = self.w.state(BlockPos::new(p.x, y, p.z));
            if self.f.roofed(above, st) {
                new = y + 1;
                break;
            }
            above = st;
            y -= 1;
        }
        if new == old {
            return;
        }
        if let Some(l) = self.w.light_mut(ChunkPos::from_block(p.x, p.z)) {
            l.lowest[((p.z & 15) << 4 | p.x & 15) as usize] = if new == i32::MIN { OPEN } else { new as i16 };
        }
        for y in old.max(bottom)..new {
            let q = BlockPos::new(p.x, y, p.z);
            self.set(q, 0);
            self.less.push_back((q, 15, None));
        }
        for y in (new.max(bottom)..old.min(self.min_y + self.height + 16)).rev() {
            let q = BlockPos::new(p.x, y, p.z);
            self.set(q, 15);
            self.more.push_back((q, 15, true));
        }
    }

    fn step(p: BlockPos, d: Dir) -> BlockPos {
        let (x, y, z) = match d {
            Dir::Down => (0, -1, 0),
            Dir::Up => (0, 1, 0),
            Dir::North => (0, 0, -1),
            Dir::South => (0, 0, 1),
            Dir::West => (-1, 0, 0),
            Dir::East => (1, 0, 0),
        };
        BlockPos::new(p.x + x, p.y + y, p.z + z)
    }

    fn run(&mut self) {
        while let Some((p, level, from)) = self.less.pop_front() {
            for d in Dir::ALL {
                if from == Some(d.opposite()) {
                    continue;
                }
                let q = Self::step(p, d);
                let Some(v) = self.get(q).filter(|v| *v > 0) else { continue };
                let own = self.own(q, self.w.state(q));
                if v < level && !(self.sky && own == 15) {
                    self.set(q, 0);
                    if own < v {
                        self.less.push_back((q, v, Some(d)));
                    }
                    if own > 0 {
                        self.more.push_back((q, own, true));
                    }
                } else {
                    self.more.push_back((q, v, false));
                }
            }
        }
        while let Some((p, level, own)) = self.more.pop_front() {
            match self.get(p) {
                Some(v) if v < level && own => self.set(p, level),
                Some(v) if v != level => continue,
                Some(_) => {}
                None => continue,
            }
            if level <= 1 {
                continue;
            }
            let from = self.w.state(p);
            for d in Dir::ALL {
                let q = Self::step(p, d);
                let Some(old) = self.get(q).filter(|v| v + 1 < level) else { continue };
                let to = self.w.state(q);
                let v = level.saturating_sub(self.f.cost(to));
                if v > old && !self.f.blocked(from, to, d) {
                    self.set(q, v);
                    if v > 1 {
                        self.more.push_back((q, v, false));
                    }
                }
            }
        }
    }
}

/// Bring the light up to date after blocks changed at `places` (`LightEngine.runLightUpdates`).
pub fn update<T: LitWorld>(w: &mut T, places: &FxHashSet<BlockPos>) -> Changed {
    let dim = w.dim();
    let mut e = Engine {
        w,
        f: facts(),
        sky: false,
        min_y: dim.min_y(),
        height: dim.height(),
        less: VecDeque::new(),
        more: VecDeque::new(),
        changed: Changed::default(),
    };
    places.iter().for_each(|p| e.check(*p));
    e.run();
    if dim == DimensionKind::Overworld {
        e.sky = true;
        // From the top, so that every column is looked at once with all of its changes.
        let mut l: Vec<BlockPos> = places.iter().copied().collect();
        l.sort_unstable_by_key(|p| (p.x, p.z, std::cmp::Reverse(p.y)));
        l.iter().for_each(|p| e.check_column(*p));
        l.iter().for_each(|p| e.check(*p));
        e.run();
    }
    e.changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::TenantWorld;
    use crate::section::SectionInterner;
    use crate::worldgen::random::{LegacyRandom, RandomSource};

    fn st(s: &str) -> u16 {
        let (name, props) = s.split_once('[').unwrap_or((s, ""));
        let base = atomic_data::default_state_by_name(name).unwrap();
        props.trim_end_matches(']').split(',').filter(|p| !p.is_empty()).fold(base, |b, p| {
            let (k, v) = p.split_once('=').unwrap();
            atomic_data::block_state::with_property(b, k, v).unwrap()
        })
    }

    /// Everything from scratch, to compare changes with.
    fn full(w: &TenantWorld, c: ChunkPos) -> ChunkLight {
        let s: Vec<Vec<Arc<ChunkSection>>> = (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| (x, z)))
            .map(|(x, z)| w.sections(ChunkPos::new(c.x + x, c.z + z)))
            .collect();
        ChunkLight::compute(w.dimension.kind, &std::array::from_fn(|i| s[i].as_slice()), &[])
    }

    #[test]
    fn a_torch_in_a_dark_room() {
        let interner = SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        for x in -4..=4 {
            for z in -4..=4 {
                w.set_block_raw(BlockPos::new(x, 100, z), st("stone"), &interner);
            }
        }
        w.set_block_raw(BlockPos::new(0, 95, 0), st("torch"), &interner);
        w.update_light();
        assert_eq!(w.light_at(BlockPos::new(3, 95, 0)), (13, 11));
        assert_eq!(w.light_at(BlockPos::new(0, 101, 0)).0, 15);
        assert_eq!(w.light_at(BlockPos::new(0, 99, 0)).0, 10);
        w.set_block_raw(BlockPos::new(0, 95, 0), AIR, &interner);
        w.update_light();
        assert_eq!(w.light_at(BlockPos::new(3, 95, 0)).1, 0);
    }

    #[test]
    fn full_blocks_that_let_light_through() {
        for s in ["slime_block", "shulker_box", "spawner", "mangrove_roots", "honey_block", "lava", "ladder[waterlogged=true]", "iron_bars[waterlogged=true]"] {
            assert_eq!(light_opacity(st(s)), 1, "{s}");
        }
        for s in ["barrier", "glass", "ladder", "iron_bars"] {
            assert_eq!(light_opacity(st(s)), 0, "{s}");
        }
        for s in ["stone", "tinted_glass"] {
            assert_eq!(light_opacity(st(s)), 15, "{s}");
        }
    }

    #[test]
    fn changes_end_up_where_a_new_start_does() {
        let interner = SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        let mut r = LegacyRandom::new(5);
        let kinds: Vec<u16> = [
            "stone", "stone", "stone", "glass", "torch", "glowstone", "water", "oak_leaves", "oak_slab[type=bottom]", "oak_slab[type=top]",
            "oak_stairs[facing=north]", "snow[layers=5]", "lava", "tinted_glass", "farmland", "air", "air", "air", "air",
        ]
        .iter()
        .map(|s| if *s == "air" { AIR } else { st(s) })
        .collect();
        for round in 0..60 {
            for _ in 0..80 {
                let p = BlockPos::new(r.next_int(24) - 4, -60 + r.next_int(20), r.next_int(24) - 4);
                w.set_block_raw(p, kinds[r.next_int(kinds.len() as i32) as usize], &interner);
            }
            w.update_light();
            if round % 12 != 11 {
                continue;
            }
            for c in [ChunkPos::new(0, 0), ChunkPos::new(-1, 0), ChunkPos::new(1, 1), ChunkPos::new(0, -1)] {
                let (a, b) = (w.chunk_light(c), full(&w, c));
                assert_eq!(a.lowest, b.lowest, "sources of {c:?} in round {round}");
                for l in 0..a.sky.len() {
                    for i in 0..4096 {
                        let at = || (c, l, i >> 8, i >> 4 & 15, i & 15, round);
                        assert_eq!(a.block[l].get(i), b.block[l].get(i), "block light {:?}", at());
                        assert_eq!(a.sky[l].get(i), b.sky[l].get(i), "sky light {:?}", at());
                    }
                }
            }
        }
    }
}

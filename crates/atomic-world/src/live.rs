//! Features, structures and templates placed in a world that is being played in: trees growing
//! from saplings, bone meal patches, `/place`. The feature code is the generator's own.

use crate::overlay::TenantWorld;
use crate::source::WorldSource;
use crate::view::{BlockView, ShapeLevel};
use crate::vredstone::{self as eng, bid, tagged, Cx, UPDATE_LIMIT};
use crate::worldgen::feature::Registry;
use crate::worldgen::level::{between, off, HeightmapKind, Rand, WorldGenLevel};
use crate::worldgen::proto::{ProtoBlockEntity, ProtoEntity};
use crate::worldgen::random::{LegacyRandom, RandomSource, Rng};
use crate::worldgen::structure::{self, Placing};
use crate::worldgen::template::{self, BoundingBox, Mirror, Rotation, Settings};
use crate::worldgen::biome;
use crate::{blocks, ChunkPos, Dimension};
use atomic_protocol::types::BlockPos;
use std::sync::Arc;

/// Block entities and entities created along with the blocks.
#[derive(Debug, Default)]
pub struct Extra {
    pub block_entities: Vec<ProtoBlockEntity>,
    pub entities: Vec<ProtoEntity>,
}

struct LiveLevel<'a, 'b> {
    w: &'a mut TenantWorld,
    cx: &'a mut Cx<'b>,
    random: Rng,
    extra: Extra,
}

impl BlockView for LiveLevel<'_, '_> {
    #[inline]
    fn get_block(&self, pos: BlockPos) -> u16 {
        self.w.get_block(pos)
    }
    fn dimension(&self) -> Dimension {
        self.w.dimension
    }
    fn raw_brightness(&self, pos: BlockPos) -> u8 {
        BlockView::raw_brightness(&*self.w, pos)
    }
}

impl ShapeLevel for LiveLevel<'_, '_> {
    fn schedule(&mut self, pos: BlockPos, block: u16, delay: u64, priority: i8) {
        eng::schedule_tick(self.w, self.cx, pos, block, delay, priority);
    }
    fn schedule_fluid(&mut self, pos: BlockPos, fluid: u16, delay: u64) {
        eng::schedule_fluid_tick(self.w, self.cx, pos, fluid, delay);
    }
    fn has_scheduled(&self, pos: BlockPos, block: u16) -> bool {
        eng::has_scheduled(self.w, pos, block)
    }
    fn random_int(&mut self, bound: i32) -> i32 {
        self.random.next_int(bound)
    }
    fn repeater_locked(&self, pos: BlockPos, st: u16) -> bool {
        eng::repeater_locked(self.w, self.cx, pos, st)
    }
}

impl WorldGenLevel for LiveLevel<'_, '_> {
    fn seed(&self) -> i64 {
        self.w.seed as i64
    }
    fn min_y(&self) -> i32 {
        self.w.dimension.min_y()
    }
    fn max_y(&self) -> i32 {
        self.w.dimension.max_y()
    }
    fn sea_level(&self) -> i32 {
        match self.w.source.generator() {
            Some(g) => g.noise.sea_level,
            None => -63,
        }
    }
    fn can_write(&self, _pos: BlockPos) -> bool {
        true
    }
    fn set_block(&mut self, pos: BlockPos, state: u16, flags: u32) -> bool {
        let old = self.w.get_block(pos);
        if bid(old) != bid(state) {
            self.extra.block_entities.retain(|b| b.pos != pos);
        }
        eng::set_block(self.w, self.cx, pos, state, flags, UPDATE_LIMIT)
    }
    fn height(&self, kind: HeightmapKind, x: i32, z: i32) -> i32 {
        self.w.height(kind, x, z)
    }
    fn biome(&mut self, pos: BlockPos) -> u8 {
        self.w.biome(pos)
    }
    fn mark_post_process(&mut self, _pos: BlockPos) {}
    fn set_block_entity(&mut self, pos: BlockPos, id: &str, nbt: String) {
        self.extra.block_entities.retain(|b| b.pos != pos);
        self.extra.block_entities.push(ProtoBlockEntity { pos, id: id.to_string(), nbt });
    }
    fn add_entity(&mut self, id: &str, pos: [f64; 3], nbt: String) {
        self.extra.entities.push(ProtoEntity { id: id.to_string(), pos, nbt });
    }
    fn level_random(&mut self) -> Rand<'_> {
        &mut self.random
    }
    fn destroy_block(&mut self, pos: BlockPos, drop: bool) {
        let st = self.w.get_block(pos);
        if blocks::is_air(st) {
            return;
        }
        if drop {
            self.cx.out.destroyed.push((pos, st));
        }
        self.set_block(pos, 0, 3);
    }
    fn sound(&mut self, id: &'static str, pos: BlockPos) {
        self.cx.out.sound(id, pos, 1.0, 1.0);
    }
    fn level_event(&mut self, id: i32, pos: BlockPos, data: i32) {
        self.cx.out.level_events.push((id, pos, data));
    }
    fn push_up(&mut self, pos: BlockPos) {
        self.cx.out.pushed_up.push(pos);
    }
}

/// `SculkSpreader.updateCursors` of a catalyst.
pub fn spread_sculk(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, cursors: &mut Vec<crate::sculk::Cursor>) {
    use crate::worldgen::feature::sculk as s;
    let mut r = LegacyRandom::new(w.rand_u64() as i64);
    let rep = crate::worldgen::feature::config::BlockSet::tag("sculk_replaceable");
    s::update_cursors(&mut level(w, cx), &mut r, pos, cursors, true, &rep, &s::LIVE);
}

fn level<'a, 'b>(w: &'a mut TenantWorld, cx: &'a mut Cx<'b>) -> LiveLevel<'a, 'b> {
    let seed = w.rand_u64() as i64;
    LiveLevel { w, cx, random: Rng::Legacy(LegacyRandom::new(seed)), extra: Extra::default() }
}

/// `ConfiguredFeature.place` in a live world.
pub fn place_feature(w: &mut TenantWorld, cx: &mut Cx, name: &'static str, pos: BlockPos) -> (bool, Extra) {
    let f = Registry::of(w.dimension).configured(name);
    let mut r = LegacyRandom::new(w.rand_u64() as i64);
    let mut l = level(w, cx);
    let ok = f.place(&mut l, &mut r, pos);
    (ok, l.extra)
}

/// What the fight for the End builds.
#[derive(Debug, Clone, Copy)]
pub enum DragonWork {
    Fountain { at: BlockPos, active: bool },
    Gateway(BlockPos),
    Tower(crate::worldgen::feature::end::EndSpike),
}

pub fn dragon_work(w: &mut TenantWorld, cx: &mut Cx, work: DragonWork) -> Extra {
    use crate::worldgen::feature::end;
    let mut r = LegacyRandom::new(w.rand_u64() as i64);
    let mut l = level(w, cx);
    match work {
        DragonWork::Fountain { at, active } => end::podium(&mut l, at, active),
        DragonWork::Gateway(p) => {
            end::gateway(&mut l, p, None, false);
        }
        DragonWork::Tower(s) => end::place_spike(&mut l, &mut r, s, true),
    }
    l.extra
}

/// A flower of the biome, as bone meal on grass makes them.
pub fn place_flower(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let all = Registry::of(w.dimension).flowers(w.biome(pos));
    if all.is_empty() {
        return;
    }
    let f = all[w.rand_int(all.len() as u32) as usize].clone();
    let mut r = LegacyRandom::new(w.rand_u64() as i64);
    let mut l = level(w, cx);
    f.place(&mut l, &mut r, pos, None);
}

/// `TreeGrower`: chance of the second kinds, then mega, second mega, tree, second tree, with
/// flowers around, second with flowers.
type Grower = (f32, [&'static str; 6]);

fn grower(name: &str) -> Option<Grower> {
    Some(match name {
        "oak_sapling" => (0.1, ["", "", "oak", "fancy_oak", "oak_bees_005", "fancy_oak_bees_005"]),
        "spruce_sapling" => (0.5, ["mega_spruce", "mega_pine", "spruce", "", "", ""]),
        "mangrove_propagule" => (0.85, ["", "", "mangrove", "tall_mangrove", "", ""]),
        "azalea" | "flowering_azalea" => (0.0, ["", "", "azalea_tree", "", "", ""]),
        "birch_sapling" => (0.0, ["", "", "birch", "", "birch_bees_005", ""]),
        "jungle_sapling" => (0.0, ["mega_jungle_tree", "", "jungle_tree_no_vine", "", "", ""]),
        "acacia_sapling" => (0.0, ["", "", "acacia", "", "", ""]),
        "cherry_sapling" => (0.0, ["", "", "cherry", "", "cherry_bees_005", ""]),
        "dark_oak_sapling" => (0.0, ["dark_oak", "", "", "", "", ""]),
        "pale_oak_sapling" => (0.0, ["pale_oak_bonemeal", "", "", "", "", ""]),
        _ => return None,
    })
}

/// `TreeGrower.growTree`; also grows huge mushrooms (`MushroomBlock.growMushroom`).
pub fn grow(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) -> (bool, Extra) {
    let name = atomic_data::block_def_for_state(st).name;
    let mushroom = match name {
        "brown_mushroom" => Some("huge_brown_mushroom"),
        "red_mushroom" => Some("huge_red_mushroom"),
        _ => None,
    };
    if let Some(f) = mushroom {
        eng::set_block(w, cx, pos, 0, 3, UPDATE_LIMIT);
        let (ok, extra) = place_feature(w, cx, f, pos);
        if !ok {
            eng::set_block(w, cx, pos, st, 3, UPDATE_LIMIT);
        }
        return (ok, extra);
    }
    let Some((chance, [mega, mega2, tree, tree2, flower, flower2])) = grower(name) else { return (false, Extra::default()) };
    let mega = if !mega2.is_empty() && w.rand_f32() < chance { mega2 } else { mega };
    if !mega.is_empty() {
        for i in [0, -1] {
            for k in [0, -1] {
                let four = [off(pos, i, 0, k), off(pos, i + 1, 0, k), off(pos, i, 0, k + 1), off(pos, i + 1, 0, k + 1)];
                if four.iter().any(|q| bid(w.get_block(*q)) != bid(st)) {
                    continue;
                }
                for q in four {
                    eng::set_block(w, cx, q, 0, 260, UPDATE_LIMIT);
                }
                let (ok, extra) = place_feature(w, cx, mega, four[0]);
                if !ok {
                    for q in four {
                        eng::set_block(w, cx, q, st, 260, UPDATE_LIMIT);
                    }
                }
                return (ok, extra);
            }
        }
    }
    let flowers = between(off(pos, -2, -1, -2), off(pos, 2, 1, 2)).any(|q| tagged(w.get_block(q), "flowers"));
    let second = w.rand_f32() < chance;
    let f = match (second, flowers) {
        (true, true) if !flower2.is_empty() => flower2,
        (true, _) if !tree2.is_empty() => tree2,
        (_, true) if !flower.is_empty() => flower,
        _ => tree,
    };
    if f.is_empty() {
        return (false, Extra::default());
    }
    let left = match atomic_data::state_bits::fluid_kind(st) {
        1 => atomic_data::default_state_by_name("water").unwrap_or(0),
        _ => 0,
    };
    eng::set_block(w, cx, pos, left, 260, UPDATE_LIMIT);
    let (ok, extra) = place_feature(w, cx, f, pos);
    if !ok {
        eng::set_block(w, cx, pos, st, 260, UPDATE_LIMIT);
    } else if w.get_block(pos) == left {
        cx.out.block_updates.push((pos, left));
    }
    (ok, extra)
}

/// `/place structure`: generated anywhere, ignoring biomes. `None` when it cannot generate.
pub fn place_structure(w: &mut TenantWorld, cx: &mut Cx, name: &str, pos: BlockPos) -> Option<Extra> {
    let source: Arc<WorldSource> = w.source.clone();
    let g = source.generator()?;
    let def = structure::defs().iter().find(|d| d.name == name)?;
    let c = ChunkPos::from_block(pos.x, pos.z);
    let s = structure::generate_anywhere(g, def, c.x, c.z)?;
    let (lo, hi) = (s.bb.min, s.bb.max);
    let mut r = LegacyRandom::new(w.rand_u64() as i64);
    let (y0, y1) = (w.dimension.min_y(), w.dimension.max_y() + 1);
    let mut l = level(w, cx);
    for z in lo.z >> 4..=hi.z >> 4 {
        for x in lo.x >> 4..=hi.x >> 4 {
            let area = BoundingBox::new(x * 16, y0, z * 16, x * 16 + 15, y1, z * 16 + 15);
            s.place(&mut Placing { l: &mut l, r: &mut r, area, cx: x, cz: z, pivot: pos, source: g, def, start: (c.x, c.z) });
        }
    }
    Some(l.extra)
}

/// `/place template`
pub fn place_template(w: &mut TenantWorld, cx: &mut Cx, name: &str, pos: BlockPos, rotation: Rotation, mirror: Mirror, seed: i64) -> Option<Extra> {
    let t = template::find(name)?;
    let s = Settings::new(rotation, mirror);
    let mut r = LegacyRandom::new(if seed == 0 { w.rand_u64() as i64 } else { seed });
    let mut l = level(w, cx);
    t.place(&mut l, pos, pos, &s, &mut r, 2).then_some(l.extra)
}

/// `BiomeSource.findClosestBiome3d(pos, 6400, 32, 64)` for `/locate biome`.
pub fn locate_biome(w: &TenantWorld, pos: BlockPos, wanted: &[u8]) -> Option<(BlockPos, u8)> {
    let mut ys = Vec::new();
    let (lo, hi) = (w.dimension.min_y() + 1, w.dimension.max_y() + 1);
    if (lo..=hi).contains(&pos.y) {
        // Mth.outFromOrigin
        ys.push(pos.y);
        for d in (64..).step_by(64) {
            if pos.y + d > hi && pos.y - d < lo {
                break;
            }
            ys.extend([pos.y + d, pos.y - d].into_iter().filter(|y| (lo..=hi).contains(y)));
        }
    }
    let g = w.source.generator();
    let at = |x: i32, y: i32, z: i32| match g {
        Some(g) => g.noise.biome_at_quart(x >> 2, y >> 2, z >> 2),
        None => biome::biome_id("plains"),
    };
    // BlockPos.spiralAround(ZERO, 200, EAST, SOUTH)
    let dirs = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let (mut x, mut z) = (0, 1);
    let (mut leg, mut size, mut i) = (-1i32, 0, 0);
    loop {
        let d = dirs[((leg + 4) % 4) as usize];
        (x, z) = (x + d.0, z + d.1);
        if i >= size {
            if leg >= 800 {
                return None;
            }
            leg += 1;
            i = 0;
            size = leg / 2 + 1;
        }
        i += 1;
        let (bx, bz) = (pos.x + x * 32, pos.z + z * 32);
        for y in &ys {
            let b = at(bx, *y, bz);
            if wanted.contains(&b) {
                return Some((BlockPos::new(bx, *y, bz), b));
            }
        }
    }
}

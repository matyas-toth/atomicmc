//! `BonemealableBlock`: valid targets and growth for every block class, plus
//! `BoneMealItem.growWaterPlant`.

use atomic_data::{BlockClass as C, block_class, is_instance, state_bits};
use atomic_protocol::types::BlockPos;

use crate::behavior::{self, can_survive, is, raw_brightness};
use crate::blocks;
use crate::fluids::{self, Fluid};
use crate::overlay::TenantWorld;
use crate::random_tick::{
    self, bamboo_height_above, bamboo_height_below, grow_bamboo, growing_can_grow_into,
    growing_head, max_age,
};
use crate::vredstone::{
    Cx, Dir, UPDATE_ALL, UPDATE_CLIENTS, UPDATE_LIMIT, bid, bname, facing, flag, int, prop, rel,
    set, set_block, setb, seti, tagged,
};

fn dflt(name: &str) -> u16 {
    atomic_data::default_state_by_name(name).unwrap_or(blocks::AIR)
}

fn up(p: BlockPos, n: i32) -> BlockPos {
    BlockPos::new(p.x, p.y + n, p.z)
}

/// `BigDripleafBlock.canReplace` / `canPlaceAt`.
fn dripleaf_can_place(w: &TenantWorld, p: BlockPos) -> bool {
    let st = w.get_block(p);
    p.y <= w.dimension.max_y()
        && (blocks::is_air(st) || is(st, "water") || is(st, "small_dripleaf"))
}

fn dripleaf_put(w: &mut TenantWorld, cx: &mut Cx, p: BlockPos, name: &str, d: Dir) {
    let f = Fluid::of(w.get_block(p));
    let s = setb(
        set(dflt(name), "facing", d.name()),
        "waterlogged",
        f.kind == fluids::WATER && f.source,
    );
    set_block(w, cx, p, s, UPDATE_ALL, UPDATE_LIMIT);
}

/// `BlockUtil.getTopConnectedBlock(level, pos, stem, UP, big_dripleaf)`.
fn dripleaf_top(w: &TenantWorld, pos: BlockPos) -> Option<BlockPos> {
    let mut p = up(pos, 1);
    while is(w.get_block(p), "big_dripleaf_stem") {
        p = up(p, 1);
    }
    is(w.get_block(p), "big_dripleaf").then_some(p)
}

/// `BonemealableBlock.findSpreadableNeighbourPos` (neighbours tried in random order).
fn spreadable(w: &mut TenantWorld, pos: BlockPos, st: u16) -> Option<BlockPos> {
    let mut dirs = Dir::HORIZONTAL;
    for i in (1..4).rev() {
        let j = w.rand_int(i as u32 + 1) as usize;
        dirs.swap(i, j);
    }
    dirs.into_iter()
        .map(|d| rel(pos, d))
        .find(|&p| blocks::is_air(w.get_block(p)) && can_survive(w, p, st))
}

fn has_spreadable(w: &TenantWorld, pos: BlockPos, st: u16) -> bool {
    Dir::HORIZONTAL
        .iter()
        .map(|&d| rel(pos, d))
        .any(|p| blocks::is_air(w.get_block(p)) && can_survive(w, p, st))
}

/// Head position of a growing plant column.
fn growing_head_pos(w: &TenantWorld, pos: BlockPos, st: u16) -> Option<(BlockPos, u16)> {
    let head_name = bname(st).strip_suffix("_plant")?;
    let (d, _) = growing_head(dflt(head_name))?;
    let mut p = rel(pos, d);
    while bid(w.get_block(p)) == bid(st) {
        p = rel(p, d);
    }
    let h = w.get_block(p);
    is(h, head_name).then_some((p, h))
}

fn pitcher_lower(w: &TenantWorld, pos: BlockPos, st: u16) -> Option<(BlockPos, u16)> {
    if prop(st, "half") == Some("lower") {
        return Some((pos, st));
    }
    let p = rel(pos, Dir::Down);
    let s = w.get_block(p);
    (is(s, "pitcher_crop") && prop(s, "half") == Some("lower")).then_some((p, s))
}

/// `isValidBonemealTarget`.
pub fn is_valid_target(w: &TenantWorld, pos: BlockPos, st: u16) -> bool {
    let above = w.get_block(up(pos, 1));
    match block_class(st) {
        C::AzaleaBlock => Fluid::of(above).is_empty(),
        C::BambooSaplingBlock | C::GrassBlock | C::NyliumBlock => blocks::is_air(above),
        C::BonemealableFeaturePlacerBlock => blocks::is_air(above),
        C::BambooStalkBlock => {
            let a = bamboo_height_above(w, pos);
            a + bamboo_height_below(w, pos) + 1 < 16 && int(w.get_block(up(pos, a)), "stage") != 1
        }
        C::BigDripleafBlock => {
            blocks::is_air(above) || is(above, "water") || is(above, "small_dripleaf")
        }
        C::BigDripleafStemBlock => {
            dripleaf_top(w, pos).is_some_and(|p| dripleaf_can_place(w, up(p, 1)))
        }
        C::BushBlock | C::FireflyBushBlock => has_spreadable(w, pos, st),
        C::TallDryGrassBlock => has_spreadable(w, pos, dflt("short_dry_grass")),
        C::CaveVinesBlock | C::CaveVinesPlantBlock => !flag(st, "berries"),
        C::CocoaBlock => int(st, "age") < 2,
        C::FlowerBedBlock
        | C::MushroomBlock
        | C::ShortDryGrassBlock
        | C::SmallDripleafBlock
        | C::TallFlowerBlock
        | C::SaplingBlock => true,
        C::FungusBlock => is(
            w.get_block(rel(pos, Dir::Down)),
            if is(st, "warped_fungus") {
                "warped_nylium"
            } else {
                "crimson_nylium"
            },
        ),
        C::GlowLichenBlock => Dir::ALL
            .iter()
            .any(|&d| crate::multiface::can_spread_in_any_direction(w, pos, st, d.opposite())),
        C::WeepingVinesPlantBlock | C::TwistingVinesPlantBlock | C::KelpPlantBlock => {
            growing_head_pos(w, pos, st).is_some_and(|(p, h)| {
                let (d, _) = growing_head(h).unwrap_or((Dir::Up, 0.0));
                growing_can_grow_into(h, w.get_block(rel(p, d)))
            })
        }
        C::WeepingVinesBlock | C::TwistingVinesBlock | C::KelpBlock => {
            let (d, _) = growing_head(st).unwrap_or((Dir::Up, 0.0));
            growing_can_grow_into(st, w.get_block(rel(pos, d)))
        }
        C::HangingMossBlock => blocks::is_air(w.get_block(rel(moss_tip(w, pos), Dir::Down))),
        C::MangroveLeavesBlock | C::RootedDirtBlock => {
            blocks::is_air(w.get_block(rel(pos, Dir::Down)))
        }
        C::MangrovePropaguleBlock => !flag(st, "hanging") || int(st, "age") < 4,
        C::MossyCarpetBlock => {
            flag(st, "bottom") && behavior::moss_carpet_topper(w, pos, || true) != blocks::AIR
        }
        C::NetherrackBlock => {
            atomic_data::state_opacity(above) == 0
                && (-1..=1).any(|x| {
                    (-1..=1).any(|y| {
                        (-1..=1).any(|z| {
                            tagged(
                                w.get_block(BlockPos::new(pos.x + x, pos.y + y, pos.z + z)),
                                "nylium",
                            )
                        })
                    })
                })
        }
        C::PitcherCropBlock => pitcher_lower(w, pos, st).is_some_and(|(p, s)| {
            let age = int(s, "age") + 1;
            let a = w.get_block(up(p, 1));
            age <= 4
                && raw_brightness(w, p) >= 8
                && (age < 3 || blocks::is_air(a) || is(a, "pitcher_crop"))
        }),
        C::SeaPickleBlock => {
            flag(st, "waterlogged") && tagged(w.get_block(rel(pos, Dir::Down)), "coral_blocks")
        }
        C::SeagrassBlock => is(above, "water"),
        C::StemBlock => int(st, "age") != 7,
        C::SweetBerryBushBlock => int(st, "age") < 3,
        C::TallGrassBlock => {
            let g = grown_grass(st);
            can_survive(w, pos, g) && blocks::is_air(above)
        }
        _ if is_instance(st, C::CropBlock) => {
            int(st, "age")
                < if is(st, "torchflower_crop") {
                    2
                } else {
                    max_age(st)
                }
        }
        _ => false,
    }
}

fn moss_tip(w: &TenantWorld, pos: BlockPos) -> BlockPos {
    let mut p = pos;
    while is(w.get_block(rel(p, Dir::Down)), "pale_hanging_moss") {
        p = rel(p, Dir::Down);
    }
    p
}

fn grown_grass(st: u16) -> u16 {
    dflt(if is(st, "fern") {
        "large_fern"
    } else {
        "tall_grass"
    })
}

/// `isBonemealSuccess`.
fn success(w: &mut TenantWorld, st: u16) -> bool {
    match block_class(st) {
        C::AzaleaBlock | C::SaplingBlock => w.rand_f32() < 0.45,
        C::MangrovePropaguleBlock => flag(st, "hanging") || w.rand_f32() < 0.45,
        C::FungusBlock | C::MushroomBlock => w.rand_f32() < 0.4,
        _ => true,
    }
}

/// `BoneMealItem.growCrop`: true when the target accepted the bone meal.
pub fn grow_crop(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) -> bool {
    let st = w.get_block(pos);
    if !is_valid_target(w, pos, st) {
        return false;
    }
    if success(w, st) {
        perform(w, cx, pos, st);
    }
    true
}

fn put(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, flags: u32) {
    set_block(w, cx, pos, st, flags, UPDATE_LIMIT);
}

/// `performBonemeal`.
fn perform(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    match block_class(st) {
        C::AzaleaBlock => cx.out.grow_trees.push((pos, st)),
        C::BambooSaplingBlock => put(
            w,
            cx,
            up(pos, 1),
            set(dflt("bamboo"), "leaves", "small"),
            UPDATE_ALL,
        ),
        C::BambooStalkBlock => {
            let mut a = bamboo_height_above(w, pos);
            let mut n = a + bamboo_height_below(w, pos) + 1;
            for _ in 0..1 + w.rand_int(2) {
                let p = up(pos, a);
                let s = w.get_block(p);
                if n >= 16
                    || !is(s, "bamboo")
                    || int(s, "stage") == 1
                    || !blocks::is_air(w.get_block(up(p, 1)))
                {
                    return;
                }
                grow_bamboo(w, cx, p, s, n);
                a += 1;
                n += 1;
            }
        }
        C::BigDripleafBlock => {
            let p = up(pos, 1);
            if dripleaf_can_place(w, p) {
                dripleaf_put(w, cx, pos, "big_dripleaf_stem", facing(st));
                dripleaf_put(w, cx, p, "big_dripleaf", facing(st));
            }
        }
        C::BigDripleafStemBlock => {
            if let Some(p) = dripleaf_top(w, pos) {
                dripleaf_put(w, cx, p, "big_dripleaf_stem", facing(st));
                dripleaf_put(w, cx, up(p, 1), "big_dripleaf", facing(st));
            }
        }
        C::BonemealableFeaturePlacerBlock => {
            cx.out.features.push((
                if is(st, "pale_moss_block") {
                    "pale_moss_patch_bonemeal"
                } else {
                    "moss_patch_bonemeal"
                },
                up(pos, 1),
            ));
        }
        C::BushBlock | C::FireflyBushBlock => {
            if let Some(p) = spreadable(w, pos, st) {
                put(
                    w,
                    cx,
                    p,
                    atomic_data::block_def(bid(st)).default_state,
                    UPDATE_ALL,
                );
            }
        }
        C::TallDryGrassBlock => {
            let s = dflt("short_dry_grass");
            if let Some(p) = spreadable(w, pos, s) {
                put(w, cx, p, s, UPDATE_ALL);
            }
        }
        C::CaveVinesBlock | C::CaveVinesPlantBlock => {
            put(w, cx, pos, setb(st, "berries", true), UPDATE_CLIENTS)
        }
        C::CocoaBlock => put(
            w,
            cx,
            pos,
            seti(st, "age", int(st, "age") + 1),
            UPDATE_CLIENTS,
        ),
        C::FlowerBedBlock => {
            let n = int(st, "flower_amount");
            if n < 4 {
                put(w, cx, pos, seti(st, "flower_amount", n + 1), UPDATE_CLIENTS);
            } else {
                cx.out.items.push((pos, bname(st), 1));
            }
        }
        C::FungusBlock => {
            cx.out.features.push((
                if is(st, "warped_fungus") {
                    "warped_fungus_planted"
                } else {
                    "crimson_fungus_planted"
                },
                pos,
            ));
        }
        C::GlowLichenBlock => crate::multiface::spread_from_random_face(w, cx, pos, st),
        C::GrassBlock => grass(w, cx, pos),
        C::WeepingVinesPlantBlock | C::TwistingVinesPlantBlock | C::KelpPlantBlock => {
            if let Some((p, h)) = growing_head_pos(w, pos, st) {
                grow_head(w, cx, p, h);
            }
        }
        C::WeepingVinesBlock | C::TwistingVinesBlock | C::KelpBlock => grow_head(w, cx, pos, st),
        C::HangingMossBlock => {
            let p = rel(moss_tip(w, pos), Dir::Down);
            if blocks::is_air(w.get_block(p)) {
                put(w, cx, p, setb(st, "tip", true), UPDATE_ALL);
            }
        }
        C::MangroveLeavesBlock => {
            let s = seti(setb(dflt("mangrove_propagule"), "hanging", true), "age", 0);
            put(w, cx, rel(pos, Dir::Down), s, UPDATE_CLIENTS);
        }
        C::MangrovePropaguleBlock => {
            if flag(st, "hanging") {
                put(
                    w,
                    cx,
                    pos,
                    seti(st, "age", (int(st, "age") + 1).min(4)),
                    UPDATE_CLIENTS,
                );
            } else {
                random_tick::advance_tree(w, cx, pos, st);
            }
        }
        C::SaplingBlock => random_tick::advance_tree(w, cx, pos, st),
        C::MossyCarpetBlock => {
            let t = behavior::moss_carpet_topper(w, pos, || true);
            if t != blocks::AIR {
                put(w, cx, up(pos, 1), t, UPDATE_ALL);
            }
        }
        C::MushroomBlock => cx.out.features.push((
            if is(st, "red_mushroom") {
                "huge_red_mushroom"
            } else {
                "huge_brown_mushroom"
            },
            pos,
        )),
        C::NetherrackBlock => {
            let (mut warped, mut crimson) = (false, false);
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let n = bname(w.get_block(BlockPos::new(pos.x + x, pos.y + y, pos.z + z)));
                        warped |= n == "warped_nylium";
                        crimson |= n == "crimson_nylium";
                    }
                }
            }
            let name = match (warped, crimson) {
                (true, true) => {
                    if w.rand_int(2) == 0 {
                        "warped_nylium"
                    } else {
                        "crimson_nylium"
                    }
                }
                (true, false) => "warped_nylium",
                (false, true) => "crimson_nylium",
                _ => return,
            };
            put(w, cx, pos, dflt(name), UPDATE_ALL);
        }
        C::NyliumBlock => {
            let p = up(pos, 1);
            if is(st, "crimson_nylium") {
                cx.out
                    .features
                    .push(("crimson_forest_vegetation_bonemeal", p));
            } else {
                cx.out
                    .features
                    .push(("warped_forest_vegetation_bonemeal", p));
                cx.out.features.push(("nether_sprouts_bonemeal", p));
                if w.rand_int(8) == 0 {
                    cx.out.features.push(("twisting_vines_bonemeal", p));
                }
            }
        }
        C::PitcherCropBlock => {
            if let Some((p, s)) = pitcher_lower(w, pos, st) {
                random_tick::pitcher_grow(w, cx, p, s, 1);
            }
        }
        C::RootedDirtBlock => put(
            w,
            cx,
            rel(pos, Dir::Down),
            dflt("hanging_roots"),
            UPDATE_ALL,
        ),
        C::SeaPickleBlock => sea_pickles(w, cx, pos, st),
        C::SeagrassBlock => {
            let t = dflt("tall_seagrass");
            put(w, cx, pos, set(t, "half", "lower"), UPDATE_CLIENTS);
            put(w, cx, up(pos, 1), set(t, "half", "upper"), UPDATE_CLIENTS);
        }
        C::ShortDryGrassBlock => put(w, cx, pos, dflt("tall_dry_grass"), UPDATE_ALL),
        C::SmallDripleafBlock => {
            let (p, s) = if prop(st, "half") == Some("lower") {
                (pos, st)
            } else {
                let b = rel(pos, Dir::Down);
                (b, w.get_block(b))
            };
            if !is(s, "small_dripleaf") {
                return;
            }
            let a = up(p, 1);
            let legacy = fluids::legacy_block_of(w.get_block(a));
            put(w, cx, a, legacy, 18);
            // BigDripleafBlock.placeWithRandomHeight
            let want = 1 + w.rand_int(4) as i32 + 1;
            let mut n = 0;
            while n < want && dripleaf_can_place(w, up(p, n)) {
                n += 1;
            }
            let top = p.y + n - 1;
            for y in p.y..top {
                dripleaf_put(
                    w,
                    cx,
                    BlockPos::new(p.x, y, p.z),
                    "big_dripleaf_stem",
                    facing(s),
                );
            }
            dripleaf_put(
                w,
                cx,
                BlockPos::new(p.x, top, p.z),
                "big_dripleaf",
                facing(s),
            );
        }
        C::StemBlock => {
            let age = (int(st, "age") + 2 + w.rand_int(4) as u8).min(7);
            let s = seti(st, "age", age);
            put(w, cx, pos, s, UPDATE_CLIENTS);
            if age == 7 {
                random_tick::random_tick(w, cx, pos, s);
            }
        }
        C::SweetBerryBushBlock => put(
            w,
            cx,
            pos,
            seti(st, "age", (int(st, "age") + 1).min(3)),
            UPDATE_CLIENTS,
        ),
        C::TallFlowerBlock => cx.out.items.push((pos, bname(st), 1)),
        C::TallGrassBlock => {
            let g = grown_grass(st);
            put(w, cx, pos, set(g, "half", "lower"), UPDATE_CLIENTS);
            put(w, cx, up(pos, 1), set(g, "half", "upper"), UPDATE_CLIENTS);
        }
        _ if is_instance(st, C::CropBlock) => {
            // BeetrootBlock: a third of the usual increase; torchflower: always 1
            let inc = 2 + w.rand_int(4) as u8;
            let inc = match block_class(st) {
                C::BeetrootBlock => inc / 3,
                C::TorchflowerCropBlock => 1,
                _ => inc,
            };
            let max = if is(st, "torchflower_crop") {
                2
            } else {
                max_age(st)
            };
            let s = random_tick::crop_state_for_age(st, (int(st, "age") + inc).min(max));
            put(w, cx, pos, s, UPDATE_CLIENTS);
        }
        _ => {}
    }
}

/// `GrowingPlantHeadBlock.performBonemeal`.
fn grow_head(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let Some((d, _)) = growing_head(st) else {
        return;
    };
    let n = if is(st, "kelp") {
        1
    } else {
        // NetherVines.getBlocksToGrowWhenBonemealed
        let mut c = 1.0;
        let mut i = 0;
        while w.rand_f64() < c {
            c *= 0.826;
            i += 1;
        }
        i
    };
    let mut p = rel(pos, d);
    let mut age = (int(st, "age") + 1).min(25);
    for _ in 0..n {
        if !growing_can_grow_into(st, w.get_block(p)) {
            break;
        }
        put(w, cx, p, seti(st, "age", age), UPDATE_ALL);
        p = rel(p, d);
        age = (age + 1).min(25);
    }
}

/// `GrassBlock.performBonemeal`.
fn grass(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let block = bid(w.get_block(pos));
    let start = up(pos, 1);
    let short = dflt("short_grass");
    'outer: for i in 0..128 {
        let mut p = start;
        for _ in 0..i / 16 {
            let dy = (w.rand_int(3) as i32 - 1) * w.rand_int(3) as i32 / 2;
            p = BlockPos::new(
                p.x + w.rand_int(3) as i32 - 1,
                p.y + dy,
                p.z + w.rand_int(3) as i32 - 1,
            );
            if bid(w.get_block(rel(p, Dir::Down))) != block
                || atomic_data::state_props::full_block(w.get_block(p))
            {
                continue 'outer;
            }
        }
        let st = w.get_block(p);
        if st == short && w.rand_int(10) == 0 && is_valid_target(w, p, st) {
            perform(w, cx, p, st);
        }
        if blocks::is_air(w.get_block(p)) {
            if w.rand_int(8) == 0 {
                cx.out.features.push(("flower_bonemeal", p));
            } else if can_survive(w, p, short) {
                // placed feature grass_bonemeal: a single short grass
                put(w, cx, p, short, UPDATE_CLIENTS);
            }
        }
    }
}

fn sea_pickles(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let (mut width, mut half) = (1, 0);
    for i in 0..5 {
        for j in 0..width {
            for y in pos.y - 1..=pos.y {
                let p = BlockPos::new(pos.x - 2 + i, y, pos.z - half + j);
                if p != pos
                    && w.rand_int(6) == 0
                    && is(w.get_block(p), "water")
                    && tagged(w.get_block(rel(p, Dir::Down)), "coral_blocks")
                {
                    let n = w.rand_int(4) as u8 + 1;
                    put(w, cx, p, seti(dflt("sea_pickle"), "pickles", n), UPDATE_ALL);
                }
            }
        }
        if i < 2 {
            width += 2;
            half += 1;
        } else {
            width -= 2;
            half -= 1;
        }
    }
    put(w, cx, pos, seti(st, "pickles", 4), UPDATE_CLIENTS);
}

/// `BoneMealItem.growWaterPlant`; `warm` = the biome produces corals from bone meal.
pub fn grow_water_plant(
    w: &mut TenantWorld,
    cx: &mut Cx,
    pos: BlockPos,
    side: Option<Dir>,
    warm: bool,
) -> bool {
    let st = w.get_block(pos);
    if !is(st, "water") || Fluid::of(st).amount != 8 {
        return false;
    }
    let seagrass = dflt("seagrass");
    'outer: for i in 0..128 {
        let mut p = pos;
        for _ in 0..i / 16 {
            let dy = (w.rand_int(3) as i32 - 1) * w.rand_int(3) as i32 / 2;
            p = BlockPos::new(
                p.x + w.rand_int(3) as i32 - 1,
                p.y + dy,
                p.z + w.rand_int(3) as i32 - 1,
            );
            if atomic_data::state_props::full_block(w.get_block(p)) {
                continue 'outer;
            }
        }
        let mut place = seagrass;
        if warm {
            let horizontal = side.filter(|d| d.axis() != 1);
            if let (0, Some(d)) = (i, horizontal) {
                place = set(
                    random_from_tag(w, "wall_corals").unwrap_or(place),
                    "facing",
                    d.name(),
                );
            } else if w.rand_int(4) == 0 {
                place = random_from_tag(w, "underwater_bonemeals").unwrap_or(place);
            }
        }
        if tagged(place, "wall_corals") {
            for _ in 0..4 {
                if can_survive(w, p, place) {
                    break;
                }
                let d = Dir::HORIZONTAL[w.rand_int(4) as usize];
                place = set(place, "facing", d.name());
            }
        }
        if can_survive(w, p, place) {
            let here = w.get_block(p);
            if is(here, "water") && Fluid::of(here).amount == 8 {
                put(w, cx, p, place, UPDATE_ALL);
            } else if bid(here) == bid(seagrass)
                && is_valid_target(w, p, here)
                && w.rand_int(10) == 0
            {
                perform(w, cx, p, here);
            }
        }
    }
    true
}

fn random_from_tag(w: &mut TenantWorld, tag: &str) -> Option<u16> {
    let all: Vec<u16> = atomic_data::BLOCKS
        .iter()
        .map(|b| b.default_state)
        .filter(|&s| tagged(s, tag))
        .collect();
    if all.is_empty() {
        return None;
    }
    let i = w.rand_int(all.len() as u32) as usize;
    Some(all[i])
}

/// Light needed by nothing here; kept close to the growth rules it documents.
#[allow(dead_code)]
fn blocks_motion(st: u16) -> bool {
    state_bits::blocks_motion(st)
}

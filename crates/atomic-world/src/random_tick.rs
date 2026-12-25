//! Random ticks (`BlockState.randomTick`), per implementing class, and the chunk sampling loop
//! of `ServerLevel.tickChunk`.

use atomic_data::{BlockClass as C, block_class, is_instance, state_bits};
use atomic_protocol::types::BlockPos;

use crate::behavior::{
    self, block_light, can_survive, is, local_brightness, raining_at, raw_brightness,
};
use crate::blocks;
use crate::fluids::{self, Fluid};
use crate::overlay::TenantWorld;
use crate::vredstone::{
    Cx, Dir, UPDATE_ALL, UPDATE_CLIENTS, UPDATE_LIMIT, bid, bname, face_sturdy, flag,
    has_scheduled, int, neighbor_changed, prio, prop, rel, remove_block, schedule_tick, set,
    set_block, setb, seti, tagged,
};
use crate::{ChunkPos, Dimension};

fn dflt(name: &str) -> u16 {
    atomic_data::default_state_by_name(name).unwrap_or(blocks::AIR)
}

fn offset(p: BlockPos, x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos::new(p.x + x, p.y + y, p.z + z)
}

fn is_air_at(w: &TenantWorld, p: BlockPos) -> bool {
    p.y <= w.dimension.max_y() && blocks::is_air(w.get_block(p))
}

/// `CropBlock.getGrowthSpeed`.
fn growth_speed(w: &TenantWorld, pos: BlockPos, block: u16) -> f32 {
    let mut f = 1.0f32;
    let below = rel(pos, Dir::Down);
    for dx in -1..=1 {
        for dz in -1..=1 {
            let st = w.get_block(offset(below, dx, 0, dz));
            let mut v = 0.0;
            if is(st, "farmland") {
                v = if int(st, "moisture") > 0 { 3.0 } else { 1.0 };
            }
            if dx != 0 || dz != 0 {
                v /= 4.0;
            }
            f += v;
        }
    }
    let same = |x: i32, z: i32| bid(w.get_block(offset(pos, x, 0, z))) == block;
    let ew = same(-1, 0) || same(1, 0);
    let ns = same(0, -1) || same(0, 1);
    if (ew && ns) || same(-1, -1) || same(1, -1) || same(1, 1) || same(-1, 1) {
        f /= 2.0;
    }
    f
}

fn growth_roll(w: &mut TenantWorld, pos: BlockPos, block: u16) -> bool {
    let speed = growth_speed(w, pos, block);
    (w.rand_f32() as f64) < 100.0 / (100.0 * (25.0 / speed + 1.0).floor() as f64)
}

/// Maximum `age` value of the block (0 when it has none).
pub fn max_age(st: u16) -> u8 {
    atomic_data::block_state::block_properties(bid(st))
        .find(|p| p.name == "age")
        .map_or(0, |p| (p.values.len() - 1) as u8)
}

fn set_age(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, age: u8) {
    set_block(
        w,
        cx,
        pos,
        seti(st, "age", age),
        UPDATE_CLIENTS,
        UPDATE_LIMIT,
    );
}

fn crop_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if raw_brightness(w, pos) < 9 {
        return;
    }
    let max = if is(st, "torchflower_crop") {
        2
    } else {
        max_age(st)
    };
    let age = int(st, "age");
    if age < max && growth_roll(w, pos, bid(st)) {
        let ns = crop_state_for_age(st, age + 1);
        set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
    }
}

/// `CropBlock.getStateForAge` (the torchflower crop turns into the flower).
pub fn crop_state_for_age(st: u16, age: u8) -> u16 {
    if is(st, "torchflower_crop") && age >= 2 {
        dflt("torchflower")
    } else {
        seti(st, "age", age)
    }
}

/// `SpreadingSnowyDirtBlock.canBeGrass`.
fn can_be_grass(w: &TenantWorld, pos: BlockPos) -> bool {
    let above = w.get_block(rel(pos, Dir::Up));
    if is(above, "snow") && int(above, "layers") == 1 {
        return true;
    }
    if Fluid::of(above).amount == 8 {
        return false;
    }
    light_into(above) < 15
}

/// `LightEngine.getLightBlockInto(state, above, UP, above.getLightBlock())` for a full ground
/// block: a full bottom face blocks all light.
fn light_into(above: u16) -> u8 {
    if face_sturdy(above, Dir::Down) && state_bits::solid_render(above) {
        15
    } else {
        atomic_data::state_opacity(above)
    }
}

/// `BambooStalkBlock.growBamboo`.
pub fn grow_bamboo(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, height: i32) {
    let bp = rel(pos, Dir::Down);
    let bp2 = rel(bp, Dir::Down);
    let (b1, b2) = (w.get_block(bp), w.get_block(bp2));
    let mut leaves = "none";
    let mut update = false;
    if height >= 1 {
        if !is(b1, "bamboo") || prop(b1, "leaves") == Some("none") {
            leaves = "small";
        } else {
            leaves = "large";
            update = is(b2, "bamboo");
        }
    }
    let age = if int(st, "age") != 1 && !is(b2, "bamboo") {
        0
    } else {
        1
    };
    let stage = if (height < 11 || w.rand_f32() >= 0.25) && height != 15 {
        0
    } else {
        1
    };
    let ns = seti(
        set(seti(dflt("bamboo"), "age", age), "leaves", leaves),
        "stage",
        stage,
    );
    set_block(w, cx, rel(pos, Dir::Up), ns, UPDATE_ALL, UPDATE_LIMIT);
    if update {
        set_block(
            w,
            cx,
            bp,
            set(b1, "leaves", "small"),
            UPDATE_ALL,
            UPDATE_LIMIT,
        );
        set_block(
            w,
            cx,
            bp2,
            set(b2, "leaves", "none"),
            UPDATE_ALL,
            UPDATE_LIMIT,
        );
    }
}

pub fn bamboo_height_below(w: &TenantWorld, pos: BlockPos) -> i32 {
    (1..=16)
        .take_while(|&i| is(w.get_block(offset(pos, 0, -i, 0)), "bamboo"))
        .count() as i32
}

pub fn bamboo_height_above(w: &TenantWorld, pos: BlockPos) -> i32 {
    (1..=16)
        .take_while(|&i| is(w.get_block(offset(pos, 0, i, 0)), "bamboo"))
        .count() as i32
}

// ---------------------------------------------------------------------------------------------
// Chorus
// ---------------------------------------------------------------------------------------------

fn chorus_neighbors_empty(w: &TenantWorld, pos: BlockPos, except: Option<Dir>) -> bool {
    Dir::HORIZONTAL
        .iter()
        .all(|&d| Some(d) == except || is_air_at(w, rel(pos, d)))
}

/// `ChorusPlantBlock.getStateWithConnections`.
pub fn chorus_plant_state(w: &TenantWorld, pos: BlockPos) -> u16 {
    let mut s = dflt("chorus_plant");
    for d in Dir::ALL {
        let n = w.get_block(rel(pos, d));
        s = setb(
            s,
            d.name(),
            is(n, "chorus_plant")
                || is(n, "chorus_flower")
                || (d == Dir::Down && is(n, "end_stone")),
        );
    }
    s
}

fn chorus_flower_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let above = rel(pos, Dir::Up);
    let age = int(st, "age");
    if !is_air_at(w, above) || age >= 5 {
        return;
    }
    let mut grow_up = false;
    let mut on_end_stone = false;
    let below = w.get_block(rel(pos, Dir::Down));
    if is(below, "end_stone") {
        grow_up = true;
    } else if is(below, "chorus_plant") {
        let mut i = 1;
        for _ in 0..4 {
            let s = w.get_block(offset(pos, 0, -(i + 1), 0));
            if !is(s, "chorus_plant") {
                on_end_stone = is(s, "end_stone");
                break;
            }
            i += 1;
        }
        if i < 2 || i <= w.rand_int(if on_end_stone { 5 } else { 4 }) as i32 {
            grow_up = true;
        }
    } else if blocks::is_air(below) {
        grow_up = true;
    }
    if grow_up && chorus_neighbors_empty(w, above, None) && is_air_at(w, offset(pos, 0, 2, 0)) {
        let p = chorus_plant_state(w, pos);
        set_block(w, cx, pos, p, UPDATE_CLIENTS, UPDATE_LIMIT);
        set_block(
            w,
            cx,
            above,
            seti(st, "age", age),
            UPDATE_CLIENTS,
            UPDATE_LIMIT,
        );
        cx.out.level_events.push((1033, above, 0));
    } else if age < 4 {
        let mut n = w.rand_int(4);
        if on_end_stone {
            n += 1;
        }
        let mut grew = false;
        for _ in 0..n {
            let d = Dir::HORIZONTAL[w.rand_int(4) as usize];
            let p = rel(pos, d);
            if is_air_at(w, p)
                && is_air_at(w, rel(p, Dir::Down))
                && chorus_neighbors_empty(w, p, Some(d.opposite()))
            {
                set_block(
                    w,
                    cx,
                    p,
                    seti(st, "age", age + 1),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
                cx.out.level_events.push((1033, p, 0));
                grew = true;
            }
        }
        if grew {
            let p = chorus_plant_state(w, pos);
            set_block(w, cx, pos, p, UPDATE_CLIENTS, UPDATE_LIMIT);
        } else {
            set_age(w, cx, pos, st, 5);
            cx.out.level_events.push((1034, pos, 0));
        }
    } else {
        set_age(w, cx, pos, st, 5);
        cx.out.level_events.push((1034, pos, 0));
    }
}

// ---------------------------------------------------------------------------------------------
// Vines
// ---------------------------------------------------------------------------------------------

fn vine_accepts(w: &TenantWorld, neighbour: BlockPos, d: Dir) -> bool {
    // isAcceptableNeighbour(level, neighborPos, attachedFace)
    behavior::multiface_can_attach(w, rel(neighbour, d.opposite()), d)
}

fn vine_can_spread(w: &TenantWorld, pos: BlockPos) -> bool {
    let mut left = 5;
    for dx in -4..=4 {
        for dy in -1..=1 {
            for dz in -4..=4 {
                if is(w.get_block(offset(pos, dx, dy, dz)), "vine") {
                    left -= 1;
                    if left <= 0 {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn vine_horizontal(st: u16) -> bool {
    Dir::HORIZONTAL.iter().any(|d| flag(st, d.name()))
}

fn vine_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if !w.env.do_vines_spread || w.rand_f32() >= 0.25 {
        return;
    }
    let d = Dir::ALL[w.rand_int(6) as usize];
    let vine = dflt("vine");
    let above = rel(pos, Dir::Up);
    if d.axis() != 1 && !flag(st, d.name()) {
        if !vine_can_spread(w, pos) {
            return;
        }
        let p1 = rel(pos, d);
        let s1 = w.get_block(p1);
        if blocks::is_air(s1) {
            let (cw, ccw) = (d.cw(), d.ccw());
            let (a, b) = (flag(st, cw.name()), flag(st, ccw.name()));
            let (p2, p3) = (rel(p1, cw), rel(p1, ccw));
            let o = d.opposite();
            let mut place = |w: &mut TenantWorld, p, face: Dir| {
                set_block(
                    w,
                    cx,
                    p,
                    setb(vine, face.name(), true),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            };
            if a && vine_accepts(w, p2, cw) {
                place(w, p1, cw);
            } else if b && vine_accepts(w, p3, ccw) {
                place(w, p1, ccw);
            } else if a && is_air_at(w, p2) && vine_accepts(w, rel(pos, cw), o) {
                place(w, p2, o);
            } else if b && is_air_at(w, p3) && vine_accepts(w, rel(pos, ccw), o) {
                place(w, p3, o);
            } else if (w.rand_f32() as f64) < 0.05 && vine_accepts(w, rel(p1, Dir::Up), Dir::Up) {
                place(w, p1, Dir::Up);
            }
        } else if vine_accepts(w, p1, d) {
            set_block(
                w,
                cx,
                pos,
                setb(st, d.name(), true),
                UPDATE_CLIENTS,
                UPDATE_LIMIT,
            );
        }
        return;
    }
    if d == Dir::Up && pos.y < w.dimension.max_y() {
        if behavior::vine_can_support(w, pos, d) {
            set_block(
                w,
                cx,
                pos,
                setb(st, "up", true),
                UPDATE_CLIENTS,
                UPDATE_LIMIT,
            );
            return;
        }
        if is_air_at(w, above) {
            if !vine_can_spread(w, pos) {
                return;
            }
            let mut s = st;
            for h in Dir::HORIZONTAL {
                if w.rand_int(2) == 0 || !vine_accepts(w, rel(above, h), h) {
                    s = setb(s, h.name(), false);
                }
            }
            if vine_horizontal(s) {
                set_block(w, cx, above, s, UPDATE_CLIENTS, UPDATE_LIMIT);
            }
            return;
        }
    }
    if pos.y > w.dimension.min_y() {
        let bp = rel(pos, Dir::Down);
        let b = w.get_block(bp);
        if blocks::is_air(b) || is(b, "vine") {
            let base = if blocks::is_air(b) { vine } else { b };
            let mut s = base;
            for h in Dir::HORIZONTAL {
                if w.rand_int(2) == 0 && flag(st, h.name()) {
                    s = setb(s, h.name(), true);
                }
            }
            if s != base && vine_horizontal(s) {
                set_block(w, cx, bp, s, UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Copper
// ---------------------------------------------------------------------------------------------

/// Weathering stage of a `WeatheringCopper` block.
fn weather_stage(st: u16) -> Option<u8> {
    let n = bname(st);
    if n.starts_with("waxed_") || !n.contains("copper") {
        return None;
    }
    let weathering = matches!(
        block_class(st),
        C::WeatheringCopperBulbBlock
            | C::WeatheringCopperDoorBlock
            | C::WeatheringCopperFullBlock
            | C::WeatheringCopperGrateBlock
            | C::WeatheringCopperSlabBlock
            | C::WeatheringCopperStairBlock
            | C::WeatheringCopperTrapDoorBlock
    );
    if !weathering {
        return None;
    }
    Some(if n.starts_with("exposed_") {
        1
    } else if n.starts_with("weathered_") {
        2
    } else if n.starts_with("oxidized_") {
        3
    } else {
        0
    })
}

/// `ChangeOverTimeBlock.changeOverTime`.
fn copper_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if w.rand_f32() >= 0.056_888_89 {
        return;
    }
    let Some(stage) = weather_stage(st) else {
        return;
    };
    let (mut same, mut higher) = (0, 0);
    for dx in -4i32..=4 {
        for dy in -4i32..=4 {
            for dz in -4i32..=4 {
                let m = dx.abs() + dy.abs() + dz.abs();
                if m == 0 || m > 4 {
                    continue;
                }
                if let Some(s) = weather_stage(w.get_block(offset(pos, dx, dy, dz))) {
                    if s < stage {
                        return;
                    }
                    if s > stage {
                        higher += 1;
                    } else {
                        same += 1;
                    }
                }
            }
        }
    }
    let f = (higher + 1) as f32 / (higher + same + 1) as f32;
    let chance = f * f * if stage == 0 { 0.75 } else { 1.0 };
    if w.rand_f32() < chance {
        if let Some(next) = atomic_data::oxidize_copper_state(st) {
            set_block(w, cx, pos, next, UPDATE_ALL, UPDATE_LIMIT);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Lava fire spread
// ---------------------------------------------------------------------------------------------

fn lava_random_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    if !w.env.do_fire_tick {
        return;
    }
    let n = w.rand_int(3);
    if n > 0 {
        let mut p = pos;
        for _ in 0..n {
            p = offset(p, w.rand_int(3) as i32 - 1, 1, w.rand_int(3) as i32 - 1);
            let st = w.get_block(p);
            if blocks::is_air(st) {
                if Dir::ALL
                    .iter()
                    .any(|&d| state_bits::ignited_by_lava(w.get_block(rel(p, d))))
                {
                    let f = behavior::fire_state(w, p);
                    set_block(w, cx, p, f, UPDATE_ALL, UPDATE_LIMIT);
                    return;
                }
            } else if state_bits::blocks_motion(st) {
                return;
            }
        }
    } else {
        for _ in 0..3 {
            let p = offset(pos, w.rand_int(3) as i32 - 1, 0, w.rand_int(3) as i32 - 1);
            let up = rel(p, Dir::Up);
            if is_air_at(w, up) && state_bits::ignited_by_lava(w.get_block(p)) {
                let f = behavior::fire_state(w, p);
                set_block(w, cx, up, f, UPDATE_ALL, UPDATE_LIMIT);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------------------------

/// `StemBlock` fruit and attached stem names.
fn stem_parts(st: u16) -> (&'static str, &'static str) {
    if is(st, "melon_stem") {
        ("melon", "attached_melon_stem")
    } else {
        ("pumpkin", "attached_pumpkin_stem")
    }
}

/// `PitcherCropBlock.grow`.
pub fn pitcher_grow(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, inc: u8) {
    let age = (int(st, "age") + inc).min(4);
    let above = rel(pos, Dir::Up);
    let a = w.get_block(above);
    if int(st, "age") >= 4
        || raw_brightness(w, pos) < 8
        || (age >= 3 && !(blocks::is_air(a) || is(a, "pitcher_crop")))
    {
        return;
    }
    let ns = seti(st, "age", age);
    set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
    if age >= 3 {
        set_block(
            w,
            cx,
            above,
            set(ns, "half", "upper"),
            UPDATE_ALL,
            UPDATE_LIMIT,
        );
    }
}

/// Growth direction, tick probability and grow-into rule of `GrowingPlantHeadBlock`s.
pub fn growing_head(st: u16) -> Option<(Dir, f64)> {
    Some(match block_class(st) {
        C::CaveVinesBlock => (Dir::Down, 0.1),
        C::WeepingVinesBlock => (Dir::Down, 0.1),
        C::TwistingVinesBlock => (Dir::Up, 0.1),
        C::KelpBlock => (Dir::Up, 0.14),
        _ => return None,
    })
}

pub fn growing_can_grow_into(head: u16, st: u16) -> bool {
    if is(head, "kelp") {
        is(st, "water")
    } else {
        blocks::is_air(st)
    }
}

/// `getGrowIntoState`: the next head state.
pub fn growing_next(w: &mut TenantWorld, st: u16) -> u16 {
    let s = seti(st, "age", (int(st, "age") + 1) % 26);
    if is(st, "cave_vines") {
        let berries = w.rand_f32() < 0.11;
        setb(s, "berries", berries)
    } else {
        s
    }
}

/// `BlockState.randomTick`.
pub fn random_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let above = rel(pos, Dir::Up);
    match block_class(st) {
        C::BambooSaplingBlock => {
            if w.rand_f32() < 1.0 / 3.0 && is_air_at(w, above) && raw_brightness(w, above) >= 9 {
                set_block(
                    w,
                    cx,
                    above,
                    set(dflt("bamboo"), "leaves", "small"),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
            }
        }
        C::BambooStalkBlock => {
            if int(st, "stage") == 0
                && w.rand_f32() < 1.0 / 3.0
                && is_air_at(w, above)
                && raw_brightness(w, above) >= 9
            {
                let h = bamboo_height_below(w, pos) + 1;
                if h < 16 {
                    grow_bamboo(w, cx, pos, st, h);
                }
            }
        }
        C::BeetrootBlock | C::TorchflowerCropBlock => {
            if w.rand_int(3) != 0 {
                crop_tick(w, cx, pos, st);
            }
        }
        C::BuddingAmethystBlock => {
            if w.rand_int(5) == 0 {
                let d = Dir::ALL[w.rand_int(6) as usize];
                let p = rel(pos, d);
                let s = w.get_block(p);
                let facing_ok = prop(s, "facing") == Some(d.name());
                let next = if blocks::is_air(s) || (is(s, "water") && Fluid::of(s).amount == 8) {
                    "small_amethyst_bud"
                } else if is(s, "small_amethyst_bud") && facing_ok {
                    "medium_amethyst_bud"
                } else if is(s, "medium_amethyst_bud") && facing_ok {
                    "large_amethyst_bud"
                } else if is(s, "large_amethyst_bud") && facing_ok {
                    "amethyst_cluster"
                } else {
                    return;
                };
                let f = Fluid::of(s);
                let ns = setb(
                    set(dflt(next), "facing", d.name()),
                    "waterlogged",
                    f.kind == fluids::WATER && f.source,
                );
                set_block(w, cx, p, ns, UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::CactusBlock => {
            if !is_air_at(w, above) {
                return;
            }
            let age = int(st, "age");
            let mut i = 1;
            while is(w.get_block(offset(pos, 0, -i, 0)), "cactus") {
                i += 1;
                if i == 3 && age == 15 {
                    return;
                }
            }
            if age == 8 && can_survive(w, above, dflt("cactus")) {
                let chance = if i >= 3 { 0.25 } else { 0.1 };
                if w.rand_f64() <= chance {
                    set_block(
                        w,
                        cx,
                        above,
                        dflt("cactus_flower"),
                        UPDATE_ALL,
                        UPDATE_LIMIT,
                    );
                }
            } else if age == 15 && i < 3 {
                set_block(w, cx, above, dflt("cactus"), UPDATE_ALL, UPDATE_LIMIT);
                let ns = seti(st, "age", 0);
                set_block(w, cx, pos, ns, 260, UPDATE_LIMIT);
                neighbor_changed(w, cx, above, bid(st));
            }
            if age < 15 {
                set_block(w, cx, pos, seti(st, "age", age + 1), 260, UPDATE_LIMIT);
            }
        }
        C::ChorusFlowerBlock => chorus_flower_tick(w, cx, pos, st),
        C::CocoaBlock => {
            let age = int(st, "age");
            if w.rand_f32() < 0.2 && age < 2 {
                set_age(w, cx, pos, st, age + 1);
            }
        }
        C::DriedGhastBlock => {
            if (flag(st, "waterlogged") || int(st, "hydration") > 0)
                && !has_scheduled(w, pos, bid(st))
            {
                schedule_tick(w, cx, pos, bid(st), 5000, prio::NORMAL);
            }
        }
        C::EyeblossomBlock => behavior::eyeblossom_change(w, cx, pos, st, true),
        C::FlowerPotBlock => {
            let open = is(st, "potted_open_eyeblossom");
            if (open || is(st, "potted_closed_eyeblossom"))
                && w.dimension == Dimension::Overworld
                && open != w.env.natural_night
            {
                set_block(
                    w,
                    cx,
                    pos,
                    dflt(if open {
                        "potted_closed_eyeblossom"
                    } else {
                        "potted_open_eyeblossom"
                    }),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
            }
        }
        C::FarmBlock => {
            let m = int(st, "moisture");
            let near = (-4..=4).any(|dx| {
                (-4..=4).any(|dz| {
                    (0..=1).any(|dy| {
                        Fluid::of(w.get_block(offset(pos, dx, dy, dz))).kind == fluids::WATER
                    })
                })
            });
            if !near && !raining_at(w, above) {
                if m > 0 {
                    set_block(
                        w,
                        cx,
                        pos,
                        seti(st, "moisture", m - 1),
                        UPDATE_CLIENTS,
                        UPDATE_LIMIT,
                    );
                } else if !tagged(w.get_block(above), "maintains_farmland") {
                    behavior::turn_to_dirt(w, cx, pos);
                }
            } else if m < 7 {
                set_block(
                    w,
                    cx,
                    pos,
                    seti(st, "moisture", 7),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            }
        }
        C::CaveVinesBlock | C::WeepingVinesBlock | C::TwistingVinesBlock | C::KelpBlock => {
            let Some((d, chance)) = growing_head(st) else {
                return;
            };
            if int(st, "age") < 25 && w.rand_f64() < chance {
                let p = rel(pos, d);
                if growing_can_grow_into(st, w.get_block(p)) {
                    let ns = growing_next(w, st);
                    set_block(w, cx, p, ns, UPDATE_ALL, UPDATE_LIMIT);
                }
            }
        }
        C::IceBlock | C::FrostedIceBlock => {
            if block_light(w, pos) as i32 > 11 - atomic_data::state_opacity(st) as i32 {
                behavior::melt_ice(w, cx, pos);
            }
        }
        C::SnowLayerBlock => {
            if block_light(w, pos) > 11 {
                cx.out.drops.push((pos, st));
                remove_block(w, cx, pos);
            }
        }
        C::LiquidBlock => {
            if Fluid::of(st).kind == fluids::LAVA {
                lava_random_tick(w, cx, pos);
            }
        }
        C::MangrovePropaguleBlock => {
            if flag(st, "hanging") {
                let age = int(st, "age");
                if age < 4 {
                    set_age(w, cx, pos, st, age + 1);
                }
            } else if w.rand_f32() < 1.0 / 7.0 {
                advance_tree(w, cx, pos, st);
            }
        }
        C::SaplingBlock => {
            if local_brightness(w, above) >= 9 && w.rand_f32() < 1.0 / 7.0 {
                advance_tree(w, cx, pos, st);
            }
        }
        C::MushroomBlock => {
            if w.rand_f32() >= 0.04 {
                return;
            }
            let mut left = 5;
            for dx in -4..=4 {
                for dy in -1..=1 {
                    for dz in -4..=4 {
                        if bid(w.get_block(offset(pos, dx, dy, dz))) == bid(st) {
                            left -= 1;
                            if left <= 0 {
                                return;
                            }
                        }
                    }
                }
            }
            let mut from = pos;
            let step = |w: &mut TenantWorld, p: BlockPos| {
                offset(
                    p,
                    w.rand_int(3) as i32 - 1,
                    w.rand_int(2) as i32 - w.rand_int(2) as i32,
                    w.rand_int(3) as i32 - 1,
                )
            };
            let mut p = step(w, from);
            for _ in 0..4 {
                if is_air_at(w, p) && can_survive(w, p, st) {
                    from = p;
                }
                p = step(w, from);
            }
            if is_air_at(w, p) && can_survive(w, p, st) {
                set_block(w, cx, p, st, UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        C::NetherPortalBlock => {
            if w.dimension == Dimension::Overworld
                && w.env.do_mob_spawning
                && w.rand_int(2000) < w.env.difficulty as u32
            {
                let mut p = pos;
                while is(w.get_block(p), "nether_portal") {
                    p = rel(p, Dir::Down);
                }
                if face_sturdy(w.get_block(p), Dir::Up) {
                    cx.out
                        .spawns
                        .push(("zombified_piglin", rel(p, Dir::Up), Dir::North));
                }
            }
        }
        C::NetherWartBlock => {
            let age = int(st, "age");
            if age < 3 && w.rand_f32() < 0.1 {
                set_age(w, cx, pos, st, age + 1);
            }
        }
        C::NyliumBlock => {
            if light_into(w.get_block(above)) >= 15 {
                set_block(w, cx, pos, dflt("netherrack"), UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::PitcherCropBlock => {
            // ticks only for the lower half below the maximum age
            if prop(st, "half") == Some("lower") {
                let speed = growth_speed(w, pos, bid(st));
                if (w.rand_f32() as f64) < 100.0 / (100.0 * ((25.0 / speed).floor() as f64 + 1.0)) {
                    pitcher_grow(w, cx, pos, st, 1);
                }
            }
        }
        C::PointedDripstoneBlock => behavior::dripstone_random_tick(w, cx, pos, st),
        C::RedStoneOreBlock => {
            if flag(st, "lit") {
                set_block(w, cx, pos, setb(st, "lit", false), UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::GrassBlock | C::MyceliumBlock => {
            if !can_be_grass(w, pos) {
                set_block(w, cx, pos, blocks::DIRT, UPDATE_ALL, UPDATE_LIMIT);
            } else if local_brightness(w, above) >= 9 {
                let base = dflt(bname(st));
                for _ in 0..4 {
                    let p = offset(
                        pos,
                        w.rand_int(3) as i32 - 1,
                        w.rand_int(5) as i32 - 3,
                        w.rand_int(3) as i32 - 1,
                    );
                    if p == pos || w.get_block(p) != blocks::DIRT {
                        continue;
                    }
                    let a = w.get_block(rel(p, Dir::Up));
                    if can_be_grass(w, p) && Fluid::of(a).kind != fluids::WATER {
                        set_block(
                            w,
                            cx,
                            p,
                            setb(base, "snowy", tagged(a, "snow")),
                            UPDATE_ALL,
                            UPDATE_LIMIT,
                        );
                    }
                }
            }
        }
        C::StemBlock => {
            if raw_brightness(w, pos) < 9 || !growth_roll(w, pos, bid(st)) {
                return;
            }
            let age = int(st, "age");
            if age < 7 {
                set_age(w, cx, pos, st, age + 1);
                return;
            }
            let d = Dir::HORIZONTAL[w.rand_int(4) as usize];
            let p = rel(pos, d);
            let ground = w.get_block(rel(p, Dir::Down));
            if is_air_at(w, p) && (is(ground, "farmland") || tagged(ground, "dirt")) {
                let (fruit, attached) = stem_parts(st);
                set_block(w, cx, p, dflt(fruit), UPDATE_ALL, UPDATE_LIMIT);
                set_block(
                    w,
                    cx,
                    pos,
                    set(dflt(attached), "facing", d.name()),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
            }
        }
        C::SugarCaneBlock => {
            if is_air_at(w, above) {
                let mut i = 1;
                while is(w.get_block(offset(pos, 0, -i, 0)), "sugar_cane") {
                    i += 1;
                }
                if i < 3 {
                    let age = int(st, "age");
                    if age < 15 {
                        set_block(w, cx, pos, seti(st, "age", age + 1), 260, UPDATE_LIMIT);
                    } else {
                        set_block(w, cx, above, dflt("sugar_cane"), UPDATE_ALL, UPDATE_LIMIT);
                        set_block(w, cx, pos, seti(st, "age", 0), 260, UPDATE_LIMIT);
                    }
                }
            }
        }
        C::SweetBerryBushBlock => {
            let age = int(st, "age");
            if age < 3 && w.rand_f32() < 0.2 && raw_brightness(w, above) >= 9 {
                set_age(w, cx, pos, st, age + 1);
            }
        }
        C::TurtleEggBlock => {
            let hatch_now = w.env.turtle_egg_window || w.rand_int(500) == 0;
            if hatch_now && tagged(w.get_block(rel(pos, Dir::Down)), "sand") {
                let h = int(st, "hatch");
                if h < 2 {
                    set_block(
                        w,
                        cx,
                        pos,
                        seti(st, "hatch", h + 1),
                        UPDATE_CLIENTS,
                        UPDATE_LIMIT,
                    );
                    cx.out.sound("entity.turtle.egg_crack", pos, 0.7, 1.0);
                } else {
                    cx.out.sound("entity.turtle.egg_hatch", pos, 0.7, 1.0);
                    remove_block(w, cx, pos);
                    for _ in 0..int(st, "eggs") {
                        cx.out.level_events.push((2001, pos, st as i32));
                        cx.out.spawns.push(("turtle", pos, Dir::North));
                    }
                }
            }
        }
        C::VineBlock => vine_tick(w, cx, pos, st),
        C::WeatheringCopperDoorBlock => {
            if prop(st, "half") == Some("lower") {
                copper_tick(w, cx, pos, st);
            }
        }
        C::WeatheringCopperBulbBlock
        | C::WeatheringCopperFullBlock
        | C::WeatheringCopperGrateBlock
        | C::WeatheringCopperSlabBlock
        | C::WeatheringCopperStairBlock
        | C::WeatheringCopperTrapDoorBlock => copper_tick(w, cx, pos, st),
        _ => {
            if is_instance(st, C::LeavesBlock) {
                if !flag(st, "persistent") && int(st, "distance") == 7 {
                    cx.out.drops.push((pos, st));
                    remove_block(w, cx, pos);
                }
            } else if is_instance(st, C::CropBlock) {
                crop_tick(w, cx, pos, st);
            }
        }
    }
}

/// `SaplingBlock.advanceTree`.
pub fn advance_tree(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if int(st, "stage") == 0 {
        set_block(w, cx, pos, seti(st, "stage", 1), 260, UPDATE_LIMIT);
    } else {
        cx.out.grow_trees.push((pos, st));
    }
}

/// `ServerLevel.tickChunk` random ticks for the chunks around `anchors` (block positions of
/// players) within the simulation distance. Only chunks with an overlay are sampled:
/// untouched procedural terrain has no pending growth.
pub fn tick_chunks(
    w: &mut TenantWorld,
    cx: &mut Cx,
    anchors: &[BlockPos],
    sim_distance: i32,
    speed: u32,
) {
    if speed == 0 || anchors.is_empty() || w.touched_sections.is_empty() {
        return;
    }
    let min_y = w.dimension.min_y();
    let mut todo: Vec<(ChunkPos, u32)> = Vec::new();
    for (&cp, &mask) in &w.touched_sections {
        let near = anchors.iter().any(|a| {
            let c = ChunkPos::from_block(a.x, a.z);
            (c.x - cp.x).abs() <= sim_distance && (c.z - cp.z).abs() <= sim_distance
        });
        if near {
            todo.push((cp, mask));
        }
    }
    todo.sort_unstable_by_key(|t| (t.0.x, t.0.z));
    for (cp, mask) in todo {
        for sec in 0..32 {
            if mask & (1 << sec) == 0 {
                continue;
            }
            for _ in 0..speed {
                let r = w.rand_int(4096) as i32;
                let p = BlockPos::new(
                    cp.x * 16 + (r & 15),
                    min_y + sec * 16 + (r >> 8),
                    cp.z * 16 + (r >> 4 & 15),
                );
                let st = w.get_block(p);
                if state_bits::randomly_ticking(st) {
                    random_tick(w, cx, p, st);
                }
            }
        }
    }
}

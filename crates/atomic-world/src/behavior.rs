//! Block behaviours outside redstone, ported per implementing class: survival
//! (`canSurvive`), shape updates (`updateShape`), placement callbacks (`onPlace`), neighbour
//! callbacks and scheduled ticks. Dispatched from the block-update engine for every class
//! the redstone part does not handle itself.

use atomic_data::{BlockClass as C, block_class, is_instance, state_bits};
use atomic_protocol::types::BlockPos;

use crate::Dimension;
use crate::blocks;
use crate::fluids::{self, Fluid};
use crate::overlay::TenantWorld;
use crate::shapes;
use crate::view::{BlockView, ShapeLevel};
use crate::vredstone::{
    Cx, Dir, UPDATE_ALL, UPDATE_CLIENTS, UPDATE_LIMIT, bid, bname, destroy_block, face_sturdy,
    facing, flag, has_neighbor_signal, has_scheduled, int, prio, prop, rel, remove_block,
    schedule_tick, set, set_block, setb, seti, tagged, update_neighbors_at,
};

const AIR: u16 = blocks::AIR;

#[inline]
fn dflt(name: &str) -> u16 {
    atomic_data::default_state_by_name(name).unwrap_or(AIR)
}

#[inline]
pub(crate) fn is(st: u16, name: &str) -> bool {
    bname(st) == name
}

#[inline]
pub(crate) fn center(st: u16, d: Dir) -> bool {
    state_bits::center_sturdy(st, d as u8)
}

#[inline]
fn rigid_up(st: u16) -> bool {
    state_bits::rigid_sturdy(st, 1)
}

/// `LevelReader.getRawBrightness(pos, 0)`.
pub fn raw_brightness(w: &dyn BlockView, pos: BlockPos) -> u8 {
    w.raw_brightness(pos)
}

/// `getMaxLocalRawBrightness(pos)` (sky light reduced by the time of day / weather).
pub fn local_brightness(w: &TenantWorld, pos: BlockPos) -> u8 {
    let (sky, block) = crate::lighting::sample_light_at(w, pos);
    sky.saturating_sub(w.env.sky_darken).max(block)
}

pub fn block_light(w: &TenantWorld, pos: BlockPos) -> u8 {
    crate::lighting::sample_light_at(w, pos).1
}

/// `Level.isRainingAt`.
pub fn raining_at(w: &TenantWorld, pos: BlockPos) -> bool {
    if !w.env.raining || w.dimension != Dimension::Overworld {
        return false;
    }
    for y in pos.y..=w.dimension.max_y() {
        let st = w.get_block(BlockPos::new(pos.x, y, pos.z));
        if state_bits::blocks_motion(st) || !Fluid::of(st).is_empty() {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------
// canSurvive
// ---------------------------------------------------------------------------------------------

/// `VegetationBlock.mayPlaceOn(below, level, belowPos)`.
fn may_place_on(w: &dyn BlockView, st: u16, below: u16, below_pos: BlockPos) -> bool {
    let base = |b: u16| tagged(b, "dirt") || is(b, "farmland");
    match block_class(st) {
        C::AttachedStemBlock | C::StemBlock | C::PitcherCropBlock => is(below, "farmland"),
        C::AzaleaBlock => is(below, "clay") || base(below),
        C::CactusFlowerBlock => {
            is(below, "cactus") || is(below, "farmland") || center(below, Dir::Up)
        }
        C::DryVegetationBlock | C::ShortDryGrassBlock | C::TallDryGrassBlock => {
            tagged(below, "dry_vegetation_may_place_on")
        }
        C::FungusBlock => {
            tagged(below, "nylium")
                || is(below, "mycelium")
                || is(below, "soul_soil")
                || base(below)
        }
        C::MangrovePropaguleBlock => base(below) || is(below, "clay"),
        C::MushroomBlock => state_bits::solid_render(below),
        C::NetherSproutsBlock | C::RootsBlock => {
            tagged(below, "nylium") || is(below, "soul_soil") || base(below)
        }
        C::NetherWartBlock => is(below, "soul_sand"),
        C::SeaPickleBlock => {
            shapes::collision_face_nonempty(below, Dir::Up) || face_sturdy(below, Dir::Up)
        }
        C::SeagrassBlock | C::TallSeagrassBlock => {
            face_sturdy(below, Dir::Up) && !is(below, "magma_block")
        }
        C::SmallDripleafBlock => {
            let f = Fluid::of(w.get_block(rel(below_pos, Dir::Up)));
            tagged(below, "small_dripleaf_placeable")
                || (f.kind == fluids::WATER && f.source && base(below))
        }
        C::WaterlilyBlock => {
            let f = Fluid::of(below);
            let fa = Fluid::of(w.get_block(rel(below_pos, Dir::Up)));
            ((f.kind == fluids::WATER && f.source) || is_instance(below, C::IceBlock))
                && fa.is_empty()
        }
        C::WitherRoseBlock => {
            base(below) || matches!(bname(below), "netherrack" | "soul_sand" | "soul_soil")
        }
        _ if is_instance(st, C::CropBlock) => is(below, "farmland"),
        _ => base(below),
    }
}

fn double_plant_lower_below(w: &dyn BlockView, pos: BlockPos, st: u16) -> bool {
    let b = w.get_block(rel(pos, Dir::Down));
    bid(b) == bid(st) && prop(b, "half") == Some("lower")
}

/// `MultifaceBlock.canAttachTo(level, pos, direction)`.
pub fn multiface_can_attach(w: &dyn BlockView, pos: BlockPos, d: Dir) -> bool {
    multiface_attachable(w.get_block(rel(pos, d)), d)
}

fn multiface_attachable(st: u16, d: Dir) -> bool {
    let o = d.opposite();
    face_sturdy(st, o) || shapes::collision_face_full(st, o)
}

/// `BellBlock.getConnectedDirection`.
fn bell_connected(st: u16) -> Dir {
    match prop(st, "attachment") {
        Some("floor") => Dir::Up,
        Some("ceiling") => Dir::Down,
        _ => facing(st).opposite(),
    }
}

fn hanging_dir(st: u16) -> Dir {
    // LanternBlock.getConnectedDirection
    if flag(st, "hanging") {
        Dir::Down
    } else {
        Dir::Up
    }
}

fn tip_dir(st: u16) -> Dir {
    prop(st, "vertical_direction")
        .and_then(Dir::from_name)
        .unwrap_or(Dir::Up)
}

fn is_dripstone(st: u16, d: Dir) -> bool {
    is(st, "pointed_dripstone") && tip_dir(st) == d
}

pub fn dripstone_valid_placement(w: &dyn BlockView, pos: BlockPos, d: Dir) -> bool {
    let b = w.get_block(rel(pos, d.opposite()));
    face_sturdy(b, d) || is_dripstone(b, d)
}

/// Whether `HangingSignBlock` on a wall may attach (`WallHangingSignBlock.canAttachTo` is only
/// checked on placement; survival is unconditional).
pub fn can_survive(w: &dyn BlockView, pos: BlockPos, st: u16) -> bool {
    let below_pos = rel(pos, Dir::Down);
    let behind_sturdy = || {
        let f = facing(st);
        face_sturdy(w.get_block(rel(pos, f.opposite())), f)
    };
    match block_class(st) {
        C::AmethystClusterBlock
        | C::BaseCoralWallFanBlock
        | C::CoralWallFanBlock
        | C::LadderBlock
        | C::TripWireHookBlock
        | C::WallTorchBlock
        | C::RedstoneWallTorchBlock => behind_sturdy(),
        C::BambooSaplingBlock | C::BambooStalkBlock => {
            tagged(w.get_block(below_pos), "bamboo_plantable_on")
        }
        C::BannerBlock | C::CakeBlock | C::CandleCakeBlock | C::StandingSignBlock => {
            state_bits::legacy_solid(w.get_block(below_pos))
        }
        C::BaseCoralPlantBlock
        | C::BaseCoralPlantTypeBlock
        | C::BaseCoralFanBlock
        | C::CoralPlantBlock
        | C::CoralFanBlock
        | C::LeafLitterBlock => face_sturdy(w.get_block(below_pos), Dir::Up),
        C::PressurePlateBlock | C::WeightedPressurePlateBlock => {
            let b = w.get_block(below_pos);
            rigid_up(b) || center(b, Dir::Up)
        }
        C::RailBlock | C::PoweredRailBlock | C::DetectorRailBlock => {
            rigid_up(w.get_block(below_pos))
        }
        C::TorchBlock | C::RedstoneTorchBlock | C::CandleBlock => {
            center(w.get_block(below_pos), Dir::Up)
        }
        C::BellBlock => {
            let o = bell_connected(st).opposite();
            if o == Dir::Up {
                center(w.get_block(rel(pos, Dir::Up)), Dir::Down)
            } else {
                face_sturdy(w.get_block(rel(pos, o)), o.opposite())
            }
        }
        C::BigDripleafBlock => {
            let b = w.get_block(below_pos);
            is(b, "big_dripleaf")
                || is(b, "big_dripleaf_stem")
                || tagged(b, "big_dripleaf_placeable")
        }
        C::BigDripleafStemBlock => {
            let b = w.get_block(below_pos);
            let a = w.get_block(rel(pos, Dir::Up));
            (is(b, "big_dripleaf_stem") || tagged(b, "big_dripleaf_placeable"))
                && (is(a, "big_dripleaf_stem") || is(a, "big_dripleaf"))
        }
        C::BubbleColumnBlock => matches!(
            bname(w.get_block(below_pos)),
            "bubble_column" | "magma_block" | "soul_sand"
        ),
        C::CactusBlock => {
            for d in Dir::HORIZONTAL {
                let n = w.get_block(rel(pos, d));
                if state_bits::legacy_solid(n) || Fluid::of(n).kind == fluids::LAVA {
                    return false;
                }
            }
            let b = w.get_block(below_pos);
            (is(b, "cactus") || tagged(b, "sand"))
                && block_class(w.get_block(rel(pos, Dir::Up))) != C::LiquidBlock
        }
        C::CarpetBlock | C::WoolCarpetBlock => !blocks::is_air(w.get_block(below_pos)),
        C::MossyCarpetBlock => {
            let b = w.get_block(below_pos);
            if flag(st, "bottom") {
                !blocks::is_air(b)
            } else {
                is(b, "pale_moss_carpet") && flag(b, "bottom")
            }
        }
        C::CeilingHangingSignBlock => center(w.get_block(rel(pos, Dir::Up)), Dir::Down),
        C::ChorusFlowerBlock => {
            let b = w.get_block(below_pos);
            if is(b, "chorus_plant") || is(b, "end_stone") {
                return true;
            }
            if !blocks::is_air(b) {
                return false;
            }
            let mut found = false;
            for d in Dir::HORIZONTAL {
                let n = w.get_block(rel(pos, d));
                if is(n, "chorus_plant") {
                    if found {
                        return false;
                    }
                    found = true;
                } else if !blocks::is_air(n) {
                    return false;
                }
            }
            found
        }
        C::ChorusPlantBlock => {
            let b = w.get_block(below_pos);
            let both = !blocks::is_air(w.get_block(rel(pos, Dir::Up))) && !blocks::is_air(b);
            for d in Dir::HORIZONTAL {
                let np = rel(pos, d);
                if is(w.get_block(np), "chorus_plant") {
                    if both {
                        return false;
                    }
                    let nb = w.get_block(rel(np, Dir::Down));
                    if is(nb, "chorus_plant") || is(nb, "end_stone") {
                        return true;
                    }
                }
            }
            is(b, "chorus_plant") || is(b, "end_stone")
        }
        C::CocoaBlock => tagged(w.get_block(rel(pos, facing(st))), "jungle_logs"),
        C::RepeaterBlock | C::ComparatorBlock => rigid_up(w.get_block(below_pos)),
        C::DirtPathBlock => {
            let a = w.get_block(rel(pos, Dir::Up));
            !state_bits::legacy_solid(a) || is_instance(a, C::FenceGateBlock)
        }
        C::FarmBlock => {
            let a = w.get_block(rel(pos, Dir::Up));
            !state_bits::legacy_solid(a)
                || is_instance(a, C::FenceGateBlock)
                || block_class(a) == C::MovingPistonBlock
        }
        C::DoorBlock | C::WeatheringCopperDoorBlock => {
            let b = w.get_block(below_pos);
            if prop(st, "half") == Some("lower") {
                face_sturdy(b, Dir::Up)
            } else {
                bid(b) == bid(st)
            }
        }
        C::DoublePlantBlock | C::TallFlowerBlock => {
            if prop(st, "half") == Some("upper") {
                double_plant_lower_below(w, pos, st)
            } else {
                may_place_on(w, st, w.get_block(below_pos), below_pos)
            }
        }
        C::SmallDripleafBlock => {
            if prop(st, "half") == Some("upper") {
                double_plant_lower_below(w, pos, st)
            } else {
                may_place_on(w, st, w.get_block(below_pos), below_pos)
            }
        }
        C::TallSeagrassBlock => {
            if prop(st, "half") == Some("upper") {
                double_plant_lower_below(w, pos, st)
            } else {
                let f = Fluid::of(w.get_block(pos));
                may_place_on(w, st, w.get_block(below_pos), below_pos)
                    && f.kind == fluids::WATER
                    && f.amount == 8
            }
        }
        C::PitcherCropBlock => {
            let lower = prop(st, "half") == Some("lower");
            if lower && raw_brightness(w, pos) < 8 {
                return false;
            }
            if lower {
                may_place_on(w, st, w.get_block(below_pos), below_pos)
            } else {
                double_plant_lower_below(w, pos, st)
            }
        }
        C::ButtonBlock | C::LeverBlock => {
            let d = match prop(st, "face") {
                Some("ceiling") => Dir::Down,
                Some("floor") => Dir::Up,
                _ => facing(st),
            }
            .opposite();
            face_sturdy(w.get_block(rel(pos, d)), d.opposite())
        }
        C::FireBlock => face_sturdy(w.get_block(below_pos), Dir::Up) || valid_fire_location(w, pos),
        C::SoulFireBlock => tagged(w.get_block(below_pos), "soul_fire_base_blocks"),
        C::FrogspawnBlock => {
            let f = Fluid::of(w.get_block(below_pos));
            f.kind == fluids::WATER && f.source && Fluid::of(w.get_block(pos)).is_empty()
        }
        C::CaveVinesBlock
        | C::CaveVinesPlantBlock
        | C::WeepingVinesBlock
        | C::WeepingVinesPlantBlock => {
            let b = w.get_block(rel(pos, Dir::Up));
            face_sturdy(b, Dir::Down) || growing_part(st, b)
        }
        C::TwistingVinesBlock | C::TwistingVinesPlantBlock => {
            let b = w.get_block(below_pos);
            face_sturdy(b, Dir::Up) || growing_part(st, b)
        }
        C::KelpBlock | C::KelpPlantBlock => {
            let b = w.get_block(below_pos);
            !is(b, "magma_block") && (face_sturdy(b, Dir::Up) || growing_part(st, b))
        }
        C::HangingMossBlock => {
            let a = w.get_block(rel(pos, Dir::Up));
            multiface_attachable(a, Dir::Up) || is(a, "pale_hanging_moss")
        }
        C::HangingRootsBlock => face_sturdy(w.get_block(rel(pos, Dir::Up)), Dir::Down),
        C::LanternBlock => {
            let o = hanging_dir(st).opposite();
            center(w.get_block(rel(pos, o)), o.opposite())
        }
        C::MangrovePropaguleBlock => {
            if flag(st, "hanging") {
                is(w.get_block(rel(pos, Dir::Up)), "mangrove_leaves")
            } else {
                may_place_on(w, st, w.get_block(below_pos), below_pos)
            }
        }
        C::MultifaceBlock
        | C::GlowLichenBlock
        | C::SculkVeinBlock
        | C::MultifaceSpreadeableBlock => {
            let mut any = false;
            for d in Dir::ALL {
                if flag(st, d.name()) {
                    if !multiface_can_attach(w, pos, d) {
                        return false;
                    }
                    any = true;
                }
            }
            any
        }
        C::MushroomBlock => {
            let b = w.get_block(below_pos);
            tagged(b, "mushroom_grow_block")
                || (raw_brightness(w, pos) < 13 && may_place_on(w, st, b, below_pos))
        }
        C::PointedDripstoneBlock => dripstone_valid_placement(w, pos, tip_dir(st)),
        C::RedStoneWireBlock => {
            let b = w.get_block(below_pos);
            face_sturdy(b, Dir::Up) || is(b, "hopper")
        }
        C::ScaffoldingBlock => crate::vredstone::scaffolding_distance(w, pos) < 7,
        C::SnowLayerBlock => {
            let b = w.get_block(below_pos);
            !tagged(b, "snow_layer_cannot_survive_on")
                && (tagged(b, "snow_layer_can_survive_on")
                    || shapes::collision_face_full(b, Dir::Up)
                    || (is(b, "snow") && int(b, "layers") == 8))
        }
        C::SporeBlossomBlock => {
            center(w.get_block(rel(pos, Dir::Up)), Dir::Down)
                && Fluid::of(w.get_block(pos)).kind != fluids::WATER
        }
        C::SugarCaneBlock => {
            let b = w.get_block(below_pos);
            if is(b, "sugar_cane") {
                return true;
            }
            if tagged(b, "dirt") || tagged(b, "sand") {
                for d in Dir::HORIZONTAL {
                    let n = w.get_block(rel(below_pos, d));
                    if Fluid::of(n).kind == fluids::WATER || is(n, "frosted_ice") {
                        return true;
                    }
                }
            }
            false
        }
        C::VineBlock => vine_has_faces(vine_updated_state(w, pos, st)),
        C::WallBannerBlock | C::WallSignBlock => {
            state_bits::legacy_solid(w.get_block(rel(pos, facing(st).opposite())))
        }
        _ if is_instance(st, C::CropBlock) => {
            raw_brightness(w, pos) >= 8 && may_place_on(w, st, w.get_block(below_pos), below_pos)
        }
        _ if is_instance(st, C::VegetationBlock) => {
            may_place_on(w, st, w.get_block(below_pos), below_pos)
        }
        _ => true,
    }
}

/// Head/body relation of a `GrowingPlantBlock` pair.
fn growing_part(st: u16, other: u16) -> bool {
    let (a, b) = (bname(st), bname(other));
    let strip = |n: &'static str| n.strip_suffix("_plant").unwrap_or(n);
    strip(a) == strip(b)
}

// ---------------------------------------------------------------------------------------------
// Connections (fences, panes, walls)
// ---------------------------------------------------------------------------------------------

/// `Block.isExceptionForConnection`.
fn connection_exception(st: u16) -> bool {
    is_instance(st, C::LeavesBlock)
        || matches!(
            bname(st),
            "barrier" | "carved_pumpkin" | "jack_o_lantern" | "melon" | "pumpkin"
        )
        || tagged(st, "shulker_boxes")
}

fn gate_connects(st: u16, d: Dir) -> bool {
    is_instance(st, C::FenceGateBlock) && facing(st).axis() == d.cw().axis()
}

/// Whether the cross-collision block `st` connects to `ns` on side `d` (its neighbour in
/// direction `d`): `FenceBlock.connectsTo`, `IronBarsBlock.attachsTo`, `WallBlock.connectsTo`.
pub fn connects_to(st: u16, ns: u16, d: Dir) -> bool {
    let sturdy = !connection_exception(ns) && face_sturdy(ns, d.opposite());
    if is_instance(st, C::FenceBlock) {
        let same =
            tagged(ns, "fences") && tagged(ns, "wooden_fences") == tagged(st, "wooden_fences");
        sturdy || same || gate_connects(ns, d.opposite())
    } else if is_instance(st, C::IronBarsBlock) {
        sturdy || is_instance(ns, C::IronBarsBlock) || tagged(ns, "walls")
    } else {
        tagged(ns, "walls")
            || sturdy
            || is_instance(ns, C::IronBarsBlock)
            || gate_connects(ns, d.opposite())
    }
}

/// `WallBlock.updateShape(level, state, abovePos, above, n, e, s, w)`.
fn wall_state(st: u16, above: u16, conn: [bool; 4]) -> u16 {
    let rects = shapes::face_rects(atomic_data::collision_boxes(above), Dir::Down);
    let u = |a: f64| a / 16.0;
    // TEST_SHAPES_WALL: boxZ(2, 16, 0, 9) rotated (N, E, S, W)
    let tests = [
        [u(7.0), 0.0, u(9.0), u(9.0)],
        [u(7.0), u(7.0), 1.0, u(9.0)],
        [u(7.0), u(7.0), u(9.0), 1.0],
        [0.0, u(7.0), u(9.0), u(9.0)],
    ];
    let mut s = st;
    let mut side = ["none"; 4];
    for (i, d) in Dir::HORIZONTAL.iter().enumerate() {
        side[i] = if !conn[i] {
            "none"
        } else if shapes::covers(&rects, tests[i]) {
            "tall"
        } else {
            "low"
        };
        s = set(s, d.name(), side[i]);
    }
    let raise = {
        let [n, e, so, we] = side;
        if is_instance(above, C::WallBlock) && flag(above, "up") {
            true
        } else {
            let (nn, ne, ns, nw) = (n == "none", e == "none", so == "none", we == "none");
            if (nn && ns && nw && ne) || nn != ns || nw != ne {
                true
            } else {
                let tall = (n == "tall" && so == "tall") || (e == "tall" && we == "tall");
                !tall
                    && (tagged(above, "wall_post_override")
                        || shapes::covers(&rects, [u(7.0), u(7.0), u(9.0), u(9.0)]))
            }
        }
    };
    setb(s, "up", raise)
}

/// Wall state computed from all four neighbours (`WallBlock.getStateForPlacement`).
pub fn wall_placement(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
    let mut conn = [false; 4];
    for (i, d) in Dir::HORIZONTAL.iter().enumerate() {
        conn[i] = connects_to(st, w.get_block(rel(pos, *d)), *d);
    }
    wall_state(st, w.get_block(rel(pos, Dir::Up)), conn)
}

fn wall_update(w: &dyn BlockView, pos: BlockPos, st: u16, d: Dir, ns: u16) -> u16 {
    let mut conn = [false; 4];
    for (i, h) in Dir::HORIZONTAL.iter().enumerate() {
        conn[i] = if *h == d {
            connects_to(st, ns, d)
        } else {
            prop(st, h.name()).unwrap_or("none") != "none"
        };
    }
    let above = if d == Dir::Up {
        ns
    } else {
        w.get_block(rel(pos, Dir::Up))
    };
    wall_state(st, above, conn)
}

// ---------------------------------------------------------------------------------------------
// Vines, moss carpet
// ---------------------------------------------------------------------------------------------

pub fn vine_has_faces(st: u16) -> bool {
    ["up", "north", "east", "south", "west"]
        .iter()
        .any(|n| flag(st, n))
}

/// `VineBlock.canSupportAtFace`.
pub fn vine_can_support(w: &dyn BlockView, pos: BlockPos, d: Dir) -> bool {
    if d == Dir::Down {
        return false;
    }
    if multiface_can_attach(w, pos, d) {
        return true;
    }
    if d.axis() == 1 {
        return false;
    }
    let a = w.get_block(rel(pos, Dir::Up));
    is(a, "vine") && flag(a, d.name())
}

fn vine_updated_state(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
    let mut s = st;
    let above = w.get_block(rel(pos, Dir::Up));
    if flag(s, "up") {
        // isAcceptableNeighbour(level, above, DOWN) checks the face opposite to DOWN
        s = setb(s, "up", multiface_attachable(above, Dir::Down));
    }
    for d in Dir::HORIZONTAL {
        if flag(s, d.name()) {
            let ok = vine_can_support(w, pos, d) || (is(above, "vine") && flag(above, d.name()));
            s = setb(s, d.name(), ok);
        }
    }
    s
}

fn moss_carpet_has_faces(st: u16) -> bool {
    flag(st, "bottom")
        || Dir::HORIZONTAL
            .iter()
            .any(|d| prop(st, d.name()).unwrap_or("none") != "none")
}

/// `MossyCarpetBlock.getUpdatedState`.
pub fn moss_carpet_updated(w: &dyn BlockView, pos: BlockPos, st: u16, tip: bool) -> u16 {
    let base = flag(st, "bottom");
    let tip = tip || base;
    let above = w.get_block(rel(pos, Dir::Up));
    let below = w.get_block(rel(pos, Dir::Down));
    let mut s = st;
    for d in Dir::HORIZONTAL {
        let n = d.name();
        let mut side = if multiface_can_attach(w, pos, d) {
            if tip {
                "low"
            } else {
                prop(s, n).unwrap_or("none")
            }
        } else {
            "none"
        };
        if side == "low" {
            if is(above, "pale_moss_carpet")
                && prop(above, n) != Some("none")
                && !flag(above, "bottom")
            {
                side = "tall";
            }
            if !base && is(below, "pale_moss_carpet") && prop(below, n) == Some("none") {
                side = "none";
            }
        }
        s = set(s, n, side);
    }
    s
}

/// `MossyCarpetBlock.createTopperWithSideChance`; `keep` decides each side.
pub fn moss_carpet_topper(w: &dyn BlockView, pos: BlockPos, mut keep: impl FnMut() -> bool) -> u16 {
    let ap = rel(pos, Dir::Up);
    let a = w.get_block(ap);
    let carpet = is(a, "pale_moss_carpet");
    if (carpet && flag(a, "bottom")) || (!carpet && !state_bits::replaceable(a)) {
        return AIR;
    }
    let mut s = moss_carpet_updated(w, ap, setb(dflt("pale_moss_carpet"), "bottom", false), true);
    for d in Dir::HORIZONTAL {
        if prop(s, d.name()) != Some("none") && !keep() {
            s = set(s, d.name(), "none");
        }
    }
    if moss_carpet_has_faces(s) && s != a {
        s
    } else {
        AIR
    }
}

// ---------------------------------------------------------------------------------------------
// Pointed dripstone
// ---------------------------------------------------------------------------------------------

/// `PointedDripstoneBlock.calculateDripstoneThickness`.
pub fn dripstone_thickness(w: &dyn BlockView, pos: BlockPos, d: Dir, merge: bool) -> &'static str {
    let o = d.opposite();
    let ahead = w.get_block(rel(pos, d));
    if is_dripstone(ahead, o) {
        return if !merge && prop(ahead, "thickness") != Some("tip_merge") {
            "tip"
        } else {
            "tip_merge"
        };
    }
    if !is_dripstone(ahead, d) {
        return "tip";
    }
    match prop(ahead, "thickness") {
        Some("tip") | Some("tip_merge") => "frustum",
        _ => {
            if is_dripstone(w.get_block(rel(pos, o)), d) {
                "middle"
            } else {
                "base"
            }
        }
    }
}

fn dripstone_tip(st: u16, merge: bool) -> bool {
    is(st, "pointed_dripstone") && matches!(prop(st, "thickness"), Some("tip"))
        || merge && prop(st, "thickness") == Some("tip_merge")
}

fn find_vertical(
    w: &TenantWorld,
    pos: BlockPos,
    d: Dir,
    max: i32,
    pass: impl Fn(u16) -> bool,
    hit: impl Fn(u16) -> bool,
) -> Option<BlockPos> {
    let mut p = pos;
    for _ in 1..max {
        p = rel(p, d);
        let st = w.get_block(p);
        if hit(st) {
            return Some(p);
        }
        if p.y < w.dimension.min_y() || p.y > w.dimension.max_y() || !pass(st) {
            return None;
        }
    }
    None
}

fn dripstone_find_tip(
    w: &TenantWorld,
    pos: BlockPos,
    st: u16,
    max: i32,
    merge: bool,
) -> Option<BlockPos> {
    if dripstone_tip(st, merge) {
        return Some(pos);
    }
    let d = tip_dir(st);
    find_vertical(
        w,
        pos,
        d,
        max,
        |s| is_dripstone(s, d),
        |s| dripstone_tip(s, merge),
    )
}

fn can_drip_through(st: u16) -> bool {
    blocks::is_air(st)
        || (!state_bits::solid_render(st)
            && Fluid::of(st).is_empty()
            && !shapes::column_blocked(st, 6.0 / 16.0, 10.0 / 16.0))
}

/// `getFluidAboveStalactite`: (position, fluid kind, state) above the root block.
fn dripstone_fluid_above(
    w: &TenantWorld,
    pos: BlockPos,
    st: u16,
) -> Option<(BlockPos, Fluid, u16)> {
    if !is_dripstone(st, Dir::Down) {
        return None;
    }
    let root = find_vertical(
        w,
        pos,
        Dir::Up,
        11,
        |s| is_dripstone(s, Dir::Down),
        |s| !is(s, "pointed_dripstone"),
    )?;
    let p = rel(root, Dir::Up);
    let s = w.get_block(p);
    let f = if is(s, "mud") && !w.dimension.is_ultrawarm() {
        Fluid {
            kind: fluids::WATER,
            amount: 8,
            source: true,
            falling: false,
        }
    } else {
        Fluid::of(s)
    };
    Some((p, f, s))
}

fn dripstone_can_grow_tip(w: &TenantWorld, pos: BlockPos, st: u16) -> bool {
    let d = tip_dir(st);
    let n = w.get_block(rel(pos, d));
    Fluid::of(n).is_empty()
        && (blocks::is_air(n) || (dripstone_tip(n, false) && tip_dir(n) == d.opposite()))
}

fn dripstone_create(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, d: Dir, thickness: &str) {
    let f = Fluid::of(w.get_block(pos));
    let s = set(
        set(dflt("pointed_dripstone"), "vertical_direction", d.name()),
        "thickness",
        thickness,
    );
    set_block(
        w,
        cx,
        pos,
        setb(s, "waterlogged", f.kind == fluids::WATER && f.source),
        UPDATE_ALL,
        UPDATE_LIMIT,
    );
}

fn dripstone_grow(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, d: Dir) {
    let np = rel(pos, d);
    let n = w.get_block(np);
    if dripstone_tip(n, false) && tip_dir(n) == d.opposite() {
        let (up, down) = if tip_dir(n) == Dir::Up {
            (np, rel(np, Dir::Up))
        } else {
            (rel(np, Dir::Down), np)
        };
        dripstone_create(w, cx, down, Dir::Down, "tip_merge");
        dripstone_create(w, cx, up, Dir::Up, "tip_merge");
    } else if blocks::is_air(n) || is(n, "water") {
        dripstone_create(w, cx, np, d, "tip");
    }
}

/// `PointedDripstoneBlock.randomTick`.
pub fn dripstone_random_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let start =
        is_dripstone(st, Dir::Down) && !is(w.get_block(rel(pos, Dir::Up)), "pointed_dripstone");
    let chance = w.rand_f32();
    if start && chance <= 0.175_781_25 {
        if let Some((fp, f, src)) = dripstone_fluid_above(w, pos, st) {
            let limit = match (f.kind, f.source) {
                (fluids::WATER, true) => 0.175_781_25,
                (fluids::LAVA, true) => 0.058_593_75,
                _ => 0.0,
            };
            if chance < limit {
                if let Some(tip) = dripstone_find_tip(w, pos, st, 11, false) {
                    if is(src, "mud") && f.kind == fluids::WATER {
                        set_block(w, cx, fp, dflt("clay"), UPDATE_ALL, UPDATE_LIMIT);
                        cx.out.level_events.push((1504, tip, 0));
                    } else {
                        let water = f.kind == fluids::WATER;
                        let hit = move |s: u16| {
                            is(s, "cauldron")
                                || (water && is(s, "water_cauldron") && int(s, "level") < 3)
                        };
                        if let Some(c) = find_vertical(w, tip, Dir::Down, 11, can_drip_through, hit)
                        {
                            cx.out.level_events.push((1504, tip, 0));
                            let b = bid(w.get_block(c));
                            schedule_tick(w, cx, c, b, (50 + tip.y - c.y) as u64, prio::NORMAL);
                        }
                    }
                }
            }
        }
    }
    if w.rand_f32() < 0.011_377_778 && start {
        let (a, a2) = (
            w.get_block(rel(pos, Dir::Up)),
            w.get_block(rel(rel(pos, Dir::Up), Dir::Up)),
        );
        if is(a, "dripstone_block") && is(a2, "water") && Fluid::of(a2).source {
            if let Some(tip) = dripstone_find_tip(w, pos, st, 7, false) {
                let ts = w.get_block(tip);
                if is_dripstone(ts, Dir::Down)
                    && prop(ts, "thickness") == Some("tip")
                    && !flag(ts, "waterlogged")
                    && dripstone_can_grow_tip(w, tip, ts)
                {
                    if w.rand_int(2) == 0 {
                        dripstone_grow(w, cx, tip, Dir::Down);
                    } else {
                        dripstone_grow_stalagmite(w, cx, tip);
                    }
                }
            }
        }
    }
}

fn dripstone_grow_stalagmite(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let mut p = pos;
    for _ in 0..10 {
        p = rel(p, Dir::Down);
        let st = w.get_block(p);
        if !Fluid::of(st).is_empty() {
            return;
        }
        if dripstone_tip(st, false) && tip_dir(st) == Dir::Up && dripstone_can_grow_tip(w, p, st) {
            dripstone_grow(w, cx, p, Dir::Up);
            return;
        }
        let below = rel(p, Dir::Down);
        if dripstone_valid_placement(w, p, Dir::Up)
            && Fluid::of(w.get_block(below)).kind != fluids::WATER
        {
            dripstone_grow(w, cx, below, Dir::Up);
            return;
        }
        if !can_drip_through(st) {
            return;
        }
    }
}

fn dripstone_fall(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let mut p = pos;
    let mut s = st;
    while is_dripstone(s, Dir::Down) {
        falling_block(w, cx, p, s);
        if dripstone_tip(s, true) {
            break;
        }
        p = rel(p, Dir::Down);
        s = w.get_block(p);
    }
}

// ---------------------------------------------------------------------------------------------
// Fire
// ---------------------------------------------------------------------------------------------

fn ignite_odds(st: u16) -> i32 {
    if flag(st, "waterlogged") {
        return 0;
    }
    atomic_data::FIRE_ODDS
        .get(bid(st) as usize)
        .map_or(0, |o| o.0 as i32)
}

fn burn_odds(st: u16) -> i32 {
    if flag(st, "waterlogged") {
        return 0;
    }
    atomic_data::FIRE_ODDS
        .get(bid(st) as usize)
        .map_or(0, |o| o.1 as i32)
}

fn valid_fire_location(w: &dyn BlockView, pos: BlockPos) -> bool {
    Dir::ALL
        .iter()
        .any(|&d| ignite_odds(w.get_block(rel(pos, d))) > 0)
}

/// `BaseFireBlock.getState(level, pos)`.
pub fn fire_state(w: &dyn BlockView, pos: BlockPos) -> u16 {
    let below = w.get_block(rel(pos, Dir::Down));
    if tagged(below, "soul_fire_base_blocks") {
        return dflt("soul_fire");
    }
    let mut s = dflt("fire");
    if ignite_odds(below) == 0 && !face_sturdy(below, Dir::Up) {
        for d in Dir::ALL {
            if d != Dir::Down {
                s = setb(s, d.name(), ignite_odds(w.get_block(rel(pos, d))) > 0);
            }
        }
    }
    s
}

fn fire_state_with_age(w: &dyn BlockView, pos: BlockPos, age: u8) -> u16 {
    let s = fire_state(w, pos);
    if is(s, "fire") {
        seti(s, "age", age)
    } else {
        s
    }
}

fn near_rain(w: &TenantWorld, pos: BlockPos) -> bool {
    w.env.raining
        && (raining_at(w, pos)
            || [Dir::West, Dir::East, Dir::North, Dir::South]
                .iter()
                .any(|&d| raining_at(w, rel(pos, d))))
}

fn schedule_fire(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, block: u16) {
    let delay = 30 + w.rand_int(10) as u64;
    schedule_tick(w, cx, pos, block, delay, prio::NORMAL);
}

fn check_burn_out(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, chance: i32, age: u8) {
    let st = w.get_block(pos);
    if w.rand_int(chance as u32) as i32 >= burn_odds(st) {
        return;
    }
    let tnt = is(st, "tnt");
    if w.rand_int(age as u32 + 10) < 5 && !raining_at(w, pos) {
        let a = (age as u32 + w.rand_int(5) / 4).min(15) as u8;
        let ns = fire_state_with_age(w, pos, a);
        set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    } else if !tnt {
        remove_block(w, cx, pos);
    }
    if tnt {
        remove_block(w, cx, pos);
        cx.out.ignited_tnt.push(pos);
    }
}

fn fire_tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    schedule_fire(w, cx, pos, bid(st));
    if !w.env.do_fire_tick {
        return;
    }
    if !can_survive(w, pos, st) {
        remove_block(w, cx, pos);
    }
    let below = w.get_block(rel(pos, Dir::Down));
    let infiniburn = tagged(
        below,
        match w.dimension {
            Dimension::Overworld => "infiniburn_overworld",
            Dimension::TheNether => "infiniburn_nether",
            Dimension::TheEnd => "infiniburn_end",
        },
    );
    let age = int(st, "age");
    if !infiniburn && w.env.raining && near_rain(w, pos) && w.rand_f32() < 0.2 + age as f32 * 0.03 {
        remove_block(w, cx, pos);
        return;
    }
    let min = (age as u32 + w.rand_int(3) / 2).min(15) as u8;
    if age != min {
        set_block(w, cx, pos, seti(st, "age", min), 260, UPDATE_LIMIT);
    }
    if !infiniburn {
        if !valid_fire_location(w, pos) {
            if !face_sturdy(below, Dir::Up) || age > 3 {
                remove_block(w, cx, pos);
            }
            return;
        }
        if age == 15 && w.rand_int(4) == 0 && ignite_odds(below) == 0 {
            remove_block(w, cx, pos);
            return;
        }
    }
    for (d, c) in [
        (Dir::East, 300),
        (Dir::West, 300),
        (Dir::Down, 250),
        (Dir::Up, 250),
        (Dir::North, 300),
        (Dir::South, 300),
    ] {
        check_burn_out(w, cx, rel(pos, d), c, age);
    }
    for dx in -1..=1 {
        for dz in -1..=1 {
            for dy in -1..=4 {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                let bound = if dy > 1 { 100 + (dy - 1) * 100 } else { 100 };
                let p = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
                if !blocks::is_air(w.get_block(p)) {
                    continue;
                }
                let odds = Dir::ALL
                    .iter()
                    .map(|&d| ignite_odds(w.get_block(rel(p, d))))
                    .max()
                    .unwrap_or(0);
                if odds == 0 {
                    continue;
                }
                let c = (odds + 40 + w.env.difficulty as i32 * 7) / (age as i32 + 30);
                if c > 0
                    && w.rand_int(bound as u32) as i32 <= c
                    && (!w.env.raining || !near_rain(w, p))
                {
                    let a = (age as u32 + w.rand_int(5) / 4).min(15) as u8;
                    let ns = fire_state_with_age(w, p, a);
                    set_block(w, cx, p, ns, UPDATE_ALL, UPDATE_LIMIT);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Nether portals (`PortalShape`)
// ---------------------------------------------------------------------------------------------

/// A detected portal frame interior.
#[derive(Debug, Clone, Copy)]
pub struct PortalShape {
    pub axis_x: bool,
    pub bottom_left: BlockPos,
    pub right: Dir,
    pub width: i32,
    pub height: i32,
    pub portal_blocks: i32,
}

fn shift(p: BlockPos, d: Dir, n: i32) -> BlockPos {
    let (x, y, z) = d.offset();
    BlockPos::new(p.x + x * n, p.y + y * n, p.z + z * n)
}

fn portal_empty(st: u16) -> bool {
    blocks::is_air(st) || tagged(st, "fire") || is(st, "nether_portal")
}

fn portal_edge(w: &dyn BlockView, pos: BlockPos, d: Dir) -> i32 {
    for i in 0..=21 {
        let p = shift(pos, d, i);
        let st = w.get_block(p);
        if !portal_empty(st) {
            return if is(st, "obsidian") { i } else { 0 };
        }
        if !is(w.get_block(rel(p, Dir::Down)), "obsidian") {
            break;
        }
    }
    0
}

impl PortalShape {
    /// `findAnyShape`.
    pub fn find_any(w: &dyn BlockView, pos: BlockPos, axis_x: bool) -> PortalShape {
        let right = if axis_x { Dir::West } else { Dir::South };
        let none = |bl| PortalShape {
            axis_x,
            bottom_left: bl,
            right,
            width: 0,
            height: 0,
            portal_blocks: 0,
        };
        let floor = w.dimension().min_y().max(pos.y - 21);
        let mut p = pos;
        while p.y > floor && portal_empty(w.get_block(rel(p, Dir::Down))) {
            p = rel(p, Dir::Down);
        }
        let left = right.opposite();
        let i = portal_edge(w, p, left) - 1;
        if i < 0 {
            return none(pos);
        }
        let bl = shift(p, left, i);
        let width = portal_edge(w, bl, right);
        if !(2..=21).contains(&width) {
            return none(bl);
        }
        let mut portal_blocks = 0;
        let mut height = 21;
        'rows: for y in 0..21 {
            let row = shift(bl, Dir::Up, y);
            if !is(w.get_block(shift(row, right, -1)), "obsidian")
                || !is(w.get_block(shift(row, right, width)), "obsidian")
            {
                height = y;
                break;
            }
            for x in 0..width {
                let st = w.get_block(shift(row, right, x));
                if !portal_empty(st) {
                    height = y;
                    break 'rows;
                }
                if is(st, "nether_portal") {
                    portal_blocks += 1;
                }
            }
        }
        let top = shift(bl, Dir::Up, height);
        if !(3..=21).contains(&height)
            || (0..width).any(|x| !is(w.get_block(shift(top, right, x)), "obsidian"))
        {
            height = 0;
        }
        PortalShape {
            axis_x,
            bottom_left: bl,
            right,
            width,
            height,
            portal_blocks,
        }
    }

    pub fn is_valid(&self) -> bool {
        (2..=21).contains(&self.width) && (3..=21).contains(&self.height)
    }

    pub fn is_complete(&self) -> bool {
        self.is_valid() && self.portal_blocks == self.width * self.height
    }

    /// `findEmptyPortalShape(level, pos, preferredAxis)`.
    pub fn find_empty(w: &dyn BlockView, pos: BlockPos, axis_x: bool) -> Option<PortalShape> {
        [axis_x, !axis_x]
            .into_iter()
            .map(|a| Self::find_any(w, pos, a))
            .find(|s| s.is_valid() && s.portal_blocks == 0)
    }

    pub fn create(&self, w: &mut TenantWorld, cx: &mut Cx) {
        let st = set(
            dflt("nether_portal"),
            "axis",
            if self.axis_x { "x" } else { "z" },
        );
        for y in 0..self.height {
            for x in 0..self.width {
                set_block(
                    w,
                    cx,
                    shift(shift(self.bottom_left, Dir::Up, y), self.right, x),
                    st,
                    18,
                    UPDATE_LIMIT,
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// updateShape
// ---------------------------------------------------------------------------------------------

/// `ChestBlock.getConnectedDirection`.
pub fn chest_connected_dir(st: u16) -> Dir {
    if prop(st, "type") == Some("left") {
        facing(st).cw()
    } else {
        facing(st).ccw()
    }
}

fn leaf_distance(st: u16) -> i32 {
    if tagged(st, "logs") {
        0
    } else {
        prop(st, "distance")
            .and_then(|v| v.parse().ok())
            .unwrap_or(7)
    }
}

pub(crate) fn leaves_distance_state(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
    let mut i = 7;
    for d in Dir::ALL {
        i = i.min(leaf_distance(w.get_block(rel(pos, d))) + 1);
        if i == 1 {
            break;
        }
    }
    seti(st, "distance", i as u8)
}

fn water_adjacent(w: &dyn BlockView, pos: BlockPos) -> bool {
    Dir::ALL
        .iter()
        .any(|&d| Fluid::of(w.get_block(rel(pos, d))).kind == fluids::WATER)
}

fn coral_alive_schedule(w: &mut dyn ShapeLevel, pos: BlockPos, st: u16) {
    if !flag(st, "waterlogged") && !water_adjacent(w, pos) {
        let t = 60 + w.random_int(40) as u64;
        w.schedule(pos, bid(st), t, prio::NORMAL);
    }
}

/// `ConcretePowderBlock.touchesLiquid`.
pub fn concrete_touches_liquid(w: &dyn BlockView, pos: BlockPos) -> bool {
    let water = |st: u16| Fluid::of(st).kind == fluids::WATER;
    let mut cur = w.get_block(pos);
    for d in Dir::ALL {
        if d != Dir::Down || water(cur) {
            cur = w.get_block(rel(pos, d));
            if water(cur) && !face_sturdy(cur, d.opposite()) {
                return true;
            }
        }
    }
    false
}

pub fn concrete_of(st: u16) -> u16 {
    bname(st).strip_suffix("_powder").map(dflt).unwrap_or(st)
}

fn trip_wire_connects(ns: u16, d: Dir) -> bool {
    if is(ns, "tripwire_hook") {
        facing(ns) == d.opposite()
    } else {
        is(ns, "tripwire")
    }
}

/// `BlockState.updateShape` (the generic waterlogged tick already ran).
pub fn update_shape(
    w: &mut dyn ShapeLevel,
    pos: BlockPos,
    st: u16,
    dir: Dir,
    np: BlockPos,
    ns: u16,
) -> u16 {
    let class = block_class(st);
    let horizontal = dir.axis() != 1;
    match class {
        C::Block | C::AirBlock => st,
        C::AmethystClusterBlock
        | C::LadderBlock
        | C::WallBannerBlock
        | C::WallSignBlock
        | C::TripWireHookBlock
        | C::BaseCoralWallFanBlock => {
            if dir == facing(st).opposite() && !can_survive(w, pos, st) {
                AIR
            } else {
                st
            }
        }
        C::AttachedStemBlock => {
            let fruit = if is(st, "attached_melon_stem") {
                "melon"
            } else {
                "pumpkin"
            };
            if !is(ns, fruit) && dir == facing(st) {
                return seti(
                    dflt(if fruit == "melon" {
                        "melon_stem"
                    } else {
                        "pumpkin_stem"
                    }),
                    "age",
                    7,
                );
            }
            survive_or_air(w, pos, st)
        }
        C::BambooSaplingBlock => {
            if !can_survive(w, pos, st) {
                AIR
            } else if dir == Dir::Up && is(ns, "bamboo") {
                dflt("bamboo")
            } else {
                st
            }
        }
        C::BannerBlock
        | C::BaseCoralPlantBlock
        | C::BaseCoralPlantTypeBlock
        | C::BaseCoralFanBlock
        | C::PressurePlateBlock
        | C::WeightedPressurePlateBlock
        | C::TorchBlock
        | C::CakeBlock
        | C::CandleCakeBlock
        | C::StandingSignBlock => down_survive(w, pos, st, dir),
        C::BedBlock => {
            let f = facing(st);
            let head = prop(st, "part") == Some("head");
            if dir != if head { f.opposite() } else { f } {
                st
            } else if bid(ns) == bid(st) && prop(ns, "part") != prop(st, "part") {
                setb(st, "occupied", flag(ns, "occupied"))
            } else {
                AIR
            }
        }
        C::BellBlock => {
            let attach = prop(st, "attachment").unwrap_or("floor");
            let o = bell_connected(st).opposite();
            if o == dir && !can_survive(w, pos, st) && attach != "double_wall" {
                return AIR;
            }
            if dir.axis() == facing(st).axis() {
                if attach == "double_wall" && !face_sturdy(ns, dir) {
                    return set(
                        set(st, "attachment", "single_wall"),
                        "facing",
                        dir.opposite().name(),
                    );
                }
                if attach == "single_wall" && o.opposite() == dir && face_sturdy(ns, facing(st)) {
                    return set(st, "attachment", "double_wall");
                }
            }
            st
        }
        C::BigDripleafBlock => {
            if dir == Dir::Down && !can_survive(w, pos, st) {
                AIR
            } else if dir == Dir::Up && is(ns, "big_dripleaf") {
                let s = set(dflt("big_dripleaf_stem"), "facing", facing(st).name());
                setb(s, "waterlogged", flag(st, "waterlogged"))
            } else {
                st
            }
        }
        C::BrushableBlock => {
            w.schedule(pos, bid(st), 2, prio::NORMAL);
            st
        }
        C::CampfireBlock => {
            if dir == Dir::Down {
                setb(st, "signal_fire", is(ns, "hay_block"))
            } else {
                st
            }
        }
        C::CarpetBlock
        | C::WoolCarpetBlock
        | C::FrogspawnBlock
        | C::SnowLayerBlock
        | C::SeaPickleBlock => survive_or_air(w, pos, st),
        C::CeilingHangingSignBlock | C::HangingRootsBlock | C::SporeBlossomBlock => {
            if dir == Dir::Up && !can_survive(w, pos, st) {
                AIR
            } else {
                st
            }
        }
        C::ChestBlock | C::TrappedChestBlock => {
            if bid(ns) == bid(st) && horizontal {
                let t = prop(ns, "type").unwrap_or("single");
                if prop(st, "type") == Some("single")
                    && t != "single"
                    && facing(st) == facing(ns)
                    && chest_connected_dir(ns) == dir.opposite()
                {
                    return set(st, "type", if t == "left" { "right" } else { "left" });
                }
            } else if prop(st, "type") != Some("single") && chest_connected_dir(st) == dir {
                return set(st, "type", "single");
            }
            st
        }
        C::CocoaBlock => {
            if dir == facing(st) && !can_survive(w, pos, st) {
                AIR
            } else {
                st
            }
        }
        C::ConcretePowderBlock => {
            if concrete_touches_liquid(w, pos) {
                return concrete_of(st);
            }
            w.schedule(pos, bid(st), 2, prio::NORMAL);
            st
        }
        C::CoralBlock => {
            if !water_adjacent(w, pos) {
                let t = 60 + w.random_int(40) as u64;
                w.schedule(pos, bid(st), t, prio::NORMAL);
            }
            st
        }
        C::CoralFanBlock | C::CoralPlantBlock => {
            if dir == Dir::Down && !can_survive(w, pos, st) {
                return AIR;
            }
            coral_alive_schedule(w, pos, st);
            st
        }
        C::CoralWallFanBlock => {
            if dir.opposite() == facing(st) && !can_survive(w, pos, st) {
                return AIR;
            }
            coral_alive_schedule(w, pos, st);
            st
        }
        C::CreakingHeartBlock => {
            w.schedule(pos, bid(st), 1, prio::NORMAL);
            st
        }
        C::DirtPathBlock | C::FarmBlock => {
            if dir == Dir::Up && !can_survive(w, pos, st) {
                w.schedule(pos, bid(st), 1, prio::NORMAL);
            }
            st
        }
        C::DoublePlantBlock | C::TallFlowerBlock | C::SmallDripleafBlock => {
            double_plant_shape(w, pos, st, dir, ns)
        }
        C::TallSeagrassBlock => {
            // DoublePlantBlock.updateShape; the block carries water itself
            double_plant_shape(w, pos, st, dir, ns)
        }
        C::PitcherCropBlock => {
            if int(st, "age") >= 3 {
                double_plant_shape(w, pos, st, dir, ns)
            } else {
                survive_or_air(w, pos, st)
            }
        }
        C::FenceBlock | C::IronBarsBlock | C::StainedGlassPaneBlock => {
            if horizontal {
                setb(st, dir.name(), connects_to(st, ns, dir))
            } else {
                st
            }
        }
        C::WallBlock => {
            if dir == Dir::Down {
                st
            } else {
                wall_update(w, pos, st, dir, ns)
            }
        }
        C::FenceGateBlock => {
            if facing(st).cw().axis() != dir.axis() {
                st
            } else {
                let wall =
                    tagged(ns, "walls") || tagged(w.get_block(rel(pos, dir.opposite())), "walls");
                setb(st, "in_wall", wall)
            }
        }
        C::FireBlock => {
            if !can_survive(w, pos, st) {
                AIR
            } else {
                fire_state_with_age(w, pos, int(st, "age"))
            }
        }
        C::SoulFireBlock => survive_or_air(w, pos, st),
        C::HugeMushroomBlock => {
            if bid(ns) == bid(st) {
                setb(st, dir.name(), false)
            } else {
                st
            }
        }
        C::LanternBlock => {
            if hanging_dir(st).opposite() == dir && !can_survive(w, pos, st) {
                AIR
            } else {
                st
            }
        }
        C::MangrovePropaguleBlock => {
            // the UP check first, then VegetationBlock.updateShape
            survive_or_air(w, pos, st)
        }
        C::MossyCarpetBlock => {
            if !can_survive(w, pos, st) {
                return AIR;
            }
            let s = moss_carpet_updated(w, pos, st, false);
            if moss_carpet_has_faces(s) { s } else { AIR }
        }
        C::MultifaceBlock
        | C::GlowLichenBlock
        | C::SculkVeinBlock
        | C::MultifaceSpreadeableBlock => {
            if !Dir::ALL.iter().any(|d| flag(st, d.name())) {
                return AIR;
            }
            if flag(st, dir.name()) && !multiface_attachable(ns, dir) {
                let s = setb(st, dir.name(), false);
                if Dir::ALL.iter().any(|d| flag(s, d.name())) {
                    s
                } else {
                    AIR
                }
            } else {
                st
            }
        }
        C::NetherPortalBlock => {
            let axis_x = prop(st, "axis") == Some("x");
            let own = if axis_x { 0 } else { 2 };
            let cross = own != dir.axis() && horizontal;
            if !cross
                && !is(ns, "nether_portal")
                && !PortalShape::find_any(w, pos, axis_x).is_complete()
            {
                AIR
            } else {
                st
            }
        }
        C::PointedDripstoneBlock => {
            if horizontal {
                return st;
            }
            let t = tip_dir(st);
            if t == Dir::Down && w.has_scheduled(pos, bid(st)) {
                return st;
            }
            if dir == t.opposite() && !can_survive(w, pos, st) {
                w.schedule(
                    pos,
                    bid(st),
                    if t == Dir::Down { 2 } else { 1 },
                    prio::NORMAL,
                );
                return st;
            }
            let merge = prop(st, "thickness") == Some("tip_merge");
            let th = dripstone_thickness(w, pos, t, merge);
            set(st, "thickness", th)
        }
        C::SnowyDirtBlock | C::GrassBlock | C::MyceliumBlock | C::SpreadingSnowyDirtBlock => {
            if dir == Dir::Up {
                setb(st, "snowy", tagged(ns, "snow"))
            } else {
                st
            }
        }
        C::TripWireBlock => {
            if horizontal {
                setb(st, dir.name(), trip_wire_connects(ns, dir))
            } else {
                st
            }
        }
        C::VineBlock => {
            if dir == Dir::Down {
                return st;
            }
            let s = vine_updated_state(w, pos, st);
            if vine_has_faces(s) { s } else { AIR }
        }
        C::WallHangingSignBlock => st,
        C::LiquidBlock => {
            let (f, nf) = (Fluid::of(st), Fluid::of(ns));
            if f.source || nf.source {
                let d = fluids::tick_delay(w, f.kind);
                w.schedule_fluid(pos, f.type_id(), d);
            }
            st
        }
        C::BigDripleafStemBlock => {
            if !horizontal && !can_survive(w, pos, st) {
                w.schedule(pos, bid(st), 1, prio::NORMAL);
            }
            st
        }
        _ => {
            if is_instance(st, C::LeavesBlock) {
                let i = leaf_distance(ns) + 1;
                if i != 1 || int(st, "distance") as i32 != i {
                    w.schedule(pos, bid(st), 1, prio::NORMAL);
                }
                return st;
            }
            if is_instance(st, C::FallingBlock) {
                w.schedule(pos, bid(st), falling_delay(st), prio::NORMAL);
                return st;
            }
            if is_instance(st, C::VegetationBlock) {
                let s = survive_or_air(w, pos, st);
                if s != AIR && class == C::SeagrassBlock {
                    w.schedule_fluid(pos, fluids::WATER_SOURCE, 5);
                }
                return s;
            }
            let _ = np;
            st
        }
    }
}

fn survive_or_air(w: &dyn BlockView, pos: BlockPos, st: u16) -> u16 {
    if can_survive(w, pos, st) { st } else { AIR }
}

fn down_survive(w: &dyn BlockView, pos: BlockPos, st: u16, dir: Dir) -> u16 {
    if dir == Dir::Down && !can_survive(w, pos, st) {
        AIR
    } else {
        st
    }
}

/// `DoublePlantBlock.updateShape` followed by `VegetationBlock.updateShape`.
fn double_plant_shape(w: &dyn BlockView, pos: BlockPos, st: u16, dir: Dir, ns: u16) -> u16 {
    let lower = prop(st, "half") == Some("lower");
    let other_half_side = dir.axis() == 1 && lower == (dir == Dir::Up);
    if other_half_side && !(bid(ns) == bid(st) && prop(ns, "half") != prop(st, "half")) {
        return AIR;
    }
    survive_or_air(w, pos, st)
}

fn falling_delay(st: u16) -> u64 {
    if is(st, "dragon_egg") { 5 } else { 2 }
}

/// `FallingBlock.isFree`.
pub fn is_free(st: u16) -> bool {
    blocks::is_air(st)
        || tagged(st, "fire")
        || block_class(st) == C::LiquidBlock
        || state_bits::replaceable(st)
}

/// `FallingBlockEntity.fall(level, pos, state)`.
pub fn falling_block(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let fluid = fluids::legacy_block_of(st);
    set_block(w, cx, pos, fluid, UPDATE_ALL, UPDATE_LIMIT);
    let falling = if flag(st, "waterlogged") {
        setb(st, "waterlogged", false)
    } else {
        st
    };
    cx.out.falling_blocks.push((pos, falling));
}

// ---------------------------------------------------------------------------------------------
// onPlace / neighborChanged / affectNeighborsAfterRemoval
// ---------------------------------------------------------------------------------------------

/// `BlockBehaviour.onPlace`.
pub fn on_place(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, old: u16) {
    let same = bid(old) == bid(st);
    match block_class(st) {
        C::Block | C::AirBlock => {}
        C::LiquidBlock => fluids::liquid_block_changed(w, cx, pos, st),
        C::FireBlock | C::SoulFireBlock => {
            if !same {
                let mut lit_portal = false;
                if w.dimension != Dimension::TheEnd {
                    if let Some(shape) = PortalShape::find_empty(w, pos, true) {
                        shape.create(w, cx);
                        lit_portal = true;
                    }
                }
                if !lit_portal && !can_survive(w, pos, st) {
                    remove_block(w, cx, pos);
                }
            }
            if block_class(st) == C::FireBlock {
                schedule_fire(w, cx, pos, bid(st));
            }
        }
        C::BrushableBlock => schedule_tick(w, cx, pos, bid(st), 2, prio::NORMAL),
        C::ComposterBlock => {
            if int(st, "level") == 7 {
                schedule_tick(w, cx, pos, bid(st), 20, prio::NORMAL);
            }
        }
        C::CoralFanBlock | C::CoralPlantBlock | C::CoralWallFanBlock => coral_alive_schedule(
            &mut crate::view::Live {
                w: &mut *w,
                cx: &*cx,
            },
            pos,
            st,
        ),
        C::FrogspawnBlock => {
            let t = 3600 + w.rand_int(8400) as u64;
            schedule_tick(w, cx, pos, bid(st), t, prio::NORMAL);
        }
        C::FrostedIceBlock => {
            let t = 60 + w.rand_int(61) as u64;
            schedule_tick(w, cx, pos, bid(st), t, prio::NORMAL);
        }
        C::LightningRodBlock => {
            if !same && flag(st, "powered") && !has_scheduled(w, pos, bid(st)) {
                set_block(w, cx, pos, setb(st, "powered", false), 18, UPDATE_LIMIT);
            }
        }
        C::SculkSensorBlock | C::CalibratedSculkSensorBlock | C::TargetBlock => {
            if !same && int(st, "power") > 0 && !has_scheduled(w, pos, bid(st)) {
                set_block(w, cx, pos, seti(st, "power", 0), 18, UPDATE_LIMIT);
            }
        }
        C::SnifferEggBlock => {
            let boosted = tagged(w.get_block(rel(pos, Dir::Down)), "sniffer_egg_hatch_boost");
            if boosted {
                cx.out.level_events.push((3009, pos, 0));
            }
            let t = if boosted { 4000 } else { 8000 } + w.rand_int(300) as u64;
            schedule_tick(w, cx, pos, bid(st), t, prio::NORMAL);
        }
        C::TripWireBlock => {
            if !same {
                tripwire_update_source(w, cx, pos, st);
            }
        }
        C::TurtleEggBlock => {
            if tagged(w.get_block(rel(pos, Dir::Down)), "sand") {
                cx.out.level_events.push((2012, pos, 15));
            }
        }
        C::WetSpongeBlock => {
            if w.dimension.is_ultrawarm() {
                set_block(w, cx, pos, dflt("sponge"), UPDATE_ALL, UPDATE_LIMIT);
                cx.out.level_events.push((2009, pos, 0));
                cx.out.sound("block.wet_sponge.dries", pos, 1.0, 0.77);
            }
        }
        C::CarvedPumpkinBlock => {
            if !same {
                cx.out.golem_checks.push(pos);
            }
        }
        _ => {
            if is_instance(st, C::FallingBlock) {
                schedule_tick(w, cx, pos, bid(st), falling_delay(st), prio::NORMAL);
            }
        }
    }
}

/// `BlockState.handleNeighborChanged`.
pub fn neighbor_changed(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, from: u16) {
    match block_class(st) {
        C::Block | C::AirBlock => {}
        C::LiquidBlock => fluids::liquid_block_changed(w, cx, pos, st),
        C::SkullBlock
        | C::PlayerHeadBlock
        | C::WitherSkullBlock
        | C::PiglinWallSkullBlock
        | C::WallSkullBlock
        | C::PlayerWallHeadBlock
        | C::WitherWallSkullBlock => {
            let p = has_neighbor_signal(w, cx, pos);
            if p != flag(st, "powered") {
                set_block(
                    w,
                    cx,
                    pos,
                    setb(st, "powered", p),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            }
        }
        C::BellBlock => {
            let p = has_neighbor_signal(w, cx, pos);
            if p != flag(st, "powered") {
                if p {
                    ring_bell(w, cx, pos, st, facing(st));
                }
                set_block(w, cx, pos, setb(st, "powered", p), UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::BigDripleafBlock => {
            if has_neighbor_signal(w, cx, pos) {
                dripleaf_reset(w, cx, pos, st);
            }
        }
        C::CrafterBlock => {
            let p = has_neighbor_signal(w, cx, pos);
            let t = flag(st, "triggered");
            if p && !t {
                schedule_tick(w, cx, pos, bid(st), 4, prio::NORMAL);
                set_block(
                    w,
                    cx,
                    pos,
                    setb(st, "triggered", true),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            } else if !p && t {
                set_block(
                    w,
                    cx,
                    pos,
                    setb(setb(st, "triggered", false), "crafting", false),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            }
        }
        C::FrostedIceBlock => {
            if from == bid(st) && frosted_ice_fewer_neighbours(w, pos, bid(st), 2) {
                melt_ice(w, cx, pos);
            }
        }
        _ => {}
    }
}

/// `BellBlock.attemptToRing`.
pub fn ring_bell(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, d: Dir) {
    crate::vredstone::block_event(w, pos, bid(st), 1, d as u8);
    cx.out.sound("block.bell.use", pos, 2.0, 1.0);
}

/// `affectNeighborsAfterRemoval` for non-redstone classes.
pub fn after_removal(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16, moved: bool) {
    match block_class(old) {
        C::Block | C::AirBlock => {}
        C::LecternBlock => {
            if flag(old, "powered") {
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(old));
            }
        }
        C::LightningRodBlock => {
            if flag(old, "powered") {
                update_neighbors_at(w, cx, rel(pos, facing(old).opposite()), bid(old));
            }
        }
        C::SculkSensorBlock | C::CalibratedSculkSensorBlock => {
            if prop(old, "sculk_sensor_phase") == Some("active") {
                update_neighbors_at(w, cx, pos, bid(old));
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(old));
            }
        }
        C::TripWireBlock => {
            if !moved {
                tripwire_update_source(w, cx, pos, setb(old, "powered", true));
            }
        }
        C::TripWireHookBlock => {
            if !moved {
                let (a, p) = (flag(old, "attached"), flag(old, "powered"));
                if a || p {
                    tripwire_calculate(w, cx, pos, old, true, false, -1, None);
                }
                if p {
                    tripwire_notify(w, cx, pos, facing(old), bid(old));
                }
            }
        }
        _ => {
            // Containers.updateNeighboursAfterDestroy
            if crate::vredstone::has_analog_output(old)
                && atomic_data::state_props::has_block_entity(old)
            {
                crate::vredstone::update_neighbour_for_output_signal(w, cx, pos, bid(old));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tripwire
// ---------------------------------------------------------------------------------------------

/// `TripWireBlock.updateSource`.
pub fn tripwire_update_source(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    for d in [Dir::South, Dir::West] {
        for i in 1..42 {
            let p = shift(pos, d, i);
            let s = w.get_block(p);
            if is(s, "tripwire_hook") {
                if facing(s) == d.opposite() {
                    tripwire_calculate(w, cx, p, s, false, true, i, Some(st));
                }
                break;
            }
            if !is(s, "tripwire") {
                break;
            }
        }
    }
}

fn tripwire_notify(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, d: Dir, block: u16) {
    update_neighbors_at(w, cx, pos, block);
    update_neighbors_at(w, cx, rel(pos, d.opposite()), block);
}

fn tripwire_sound(
    cx: &mut Cx,
    pos: BlockPos,
    attached: bool,
    powered: bool,
    was_attached: bool,
    was_powered: bool,
) {
    if powered && !was_powered {
        cx.out.sound("block.tripwire.click_on", pos, 0.4, 0.6);
    } else if !powered && was_powered {
        cx.out.sound("block.tripwire.click_off", pos, 0.4, 0.5);
    } else if attached && !was_attached {
        cx.out.sound("block.tripwire.attach", pos, 0.4, 0.7);
    } else if !attached && was_attached {
        cx.out.sound("block.tripwire.detach", pos, 0.4, 1.2);
    }
}

/// `TripWireHookBlock.calculateState`.
#[allow(clippy::too_many_arguments)]
pub fn tripwire_calculate(
    w: &mut TenantWorld,
    cx: &mut Cx,
    pos: BlockPos,
    hook: u16,
    attaching: bool,
    notify: bool,
    search: i32,
    wire: Option<u16>,
) {
    let d = facing(hook);
    let (was_attached, was_powered) = (flag(hook, "attached"), flag(hook, "powered"));
    let block = bid(hook);
    let mut attached = !attaching;
    let mut powered = false;
    let mut dist = 0;
    let mut wires: [Option<u16>; 42] = [None; 42];
    for i in 1..42i32 {
        let p = shift(pos, d, i);
        let mut s = w.get_block(p);
        if is(s, "tripwire_hook") {
            if facing(s) == d.opposite() {
                dist = i;
            }
            break;
        }
        if !is(s, "tripwire") && i != search {
            wires[i as usize] = None;
            attached = false;
        } else {
            if i == search {
                s = wire.unwrap_or(s);
            }
            let armed = !flag(s, "disarmed");
            powered |= armed && flag(s, "powered");
            wires[i as usize] = Some(s);
            if i == search {
                schedule_tick(w, cx, pos, block, 10, prio::NORMAL);
                attached &= armed;
            }
        }
    }
    attached &= dist > 1;
    powered &= attached;
    let ns = setb(
        setb(
            atomic_data::block_def(block).default_state,
            "attached",
            attached,
        ),
        "powered",
        powered,
    );
    if dist > 0 {
        let p = shift(pos, d, dist);
        let o = d.opposite();
        set_block(
            w,
            cx,
            p,
            set(ns, "facing", o.name()),
            UPDATE_ALL,
            UPDATE_LIMIT,
        );
        tripwire_notify(w, cx, p, o, block);
        tripwire_sound(cx, p, attached, powered, was_attached, was_powered);
    }
    tripwire_sound(cx, pos, attached, powered, was_attached, was_powered);
    if !attaching {
        if is(w.get_block(pos), "tripwire_hook") {
            set_block(
                w,
                cx,
                pos,
                set(ns, "facing", d.name()),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
        }
        if notify {
            tripwire_notify(w, cx, pos, d, block);
        }
    }
    if was_attached != attached {
        for i in 1..dist {
            if let Some(s) = wires[i as usize] {
                let p = shift(pos, d, i);
                if matches!(bname(w.get_block(p)), "tripwire" | "tripwire_hook") {
                    set_block(
                        w,
                        cx,
                        p,
                        setb(s, "attached", attached),
                        UPDATE_ALL,
                        UPDATE_LIMIT,
                    );
                }
            }
        }
    }
}

/// `TripWireBlock.checkPressed`: `pressed` = an entity that triggers blocks touches the wire.
pub fn tripwire_check(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, pressed: bool) {
    let st = w.get_block(pos);
    if !is(st, "tripwire") {
        return;
    }
    if pressed != flag(st, "powered") {
        let ns = setb(st, "powered", pressed);
        set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
        tripwire_update_source(w, cx, pos, ns);
    }
    if pressed {
        schedule_tick(w, cx, pos, bid(st), 10, prio::NORMAL);
    }
}

// ---------------------------------------------------------------------------------------------
// Big dripleaf, frosted ice
// ---------------------------------------------------------------------------------------------

fn dripleaf_reset(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    if prop(st, "tilt") != Some("none") {
        set_block(
            w,
            cx,
            pos,
            set(st, "tilt", "none"),
            UPDATE_CLIENTS,
            UPDATE_LIMIT,
        );
        cx.out.sound("block.big_dripleaf.tilt_up", pos, 1.0, 1.0);
    }
}

/// `BigDripleafBlock.setTiltAndScheduleTick`.
pub fn dripleaf_tilt(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, tilt: &str) {
    set_block(
        w,
        cx,
        pos,
        set(st, "tilt", tilt),
        UPDATE_CLIENTS,
        UPDATE_LIMIT,
    );
    if tilt != "unstable" {
        cx.out.sound("block.big_dripleaf.tilt_down", pos, 1.0, 1.0);
    }
    let delay = match tilt {
        "unstable" | "partial" => 10,
        "full" => 100,
        _ => return,
    };
    schedule_tick(w, cx, pos, bid(st), delay, prio::NORMAL);
}

fn frosted_ice_fewer_neighbours(w: &TenantWorld, pos: BlockPos, block: u16, n: usize) -> bool {
    Dir::ALL
        .iter()
        .filter(|&&d| bid(w.get_block(rel(pos, d))) == block)
        .count()
        < n
}

/// `IceBlock.melt`.
pub fn melt_ice(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    if w.dimension.is_ultrawarm() {
        remove_block(w, cx, pos);
    } else {
        set_block(w, cx, pos, blocks::WATER, UPDATE_ALL, UPDATE_LIMIT);
        crate::vredstone::neighbor_changed(w, cx, pos, bid(blocks::WATER));
    }
}

/// `slightlyMelt`: returns whether it melted completely.
fn slightly_melt(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) -> bool {
    let age = int(st, "age");
    if age < 3 {
        set_block(
            w,
            cx,
            pos,
            seti(st, "age", age + 1),
            UPDATE_CLIENTS,
            UPDATE_LIMIT,
        );
        false
    } else {
        melt_ice(w, cx, pos);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Scheduled ticks
// ---------------------------------------------------------------------------------------------

/// `FarmBlock.turnToDirt`.
pub fn turn_to_dirt(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    cx.out.pushed_up.push(pos);
    set_block(w, cx, pos, blocks::DIRT, UPDATE_ALL, UPDATE_LIMIT);
}

/// Overworld night as seen by eyeblossoms and creaking hearts (`isNaturalNight`).
fn natural_night(w: &TenantWorld) -> bool {
    w.dimension == Dimension::Overworld && w.env.natural_night
}

pub fn eyeblossom_change(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, long: bool) {
    let open = is(st, "open_eyeblossom");
    if w.dimension != Dimension::Overworld || natural_night(w) == open {
        return;
    }
    let (name, snd) = if open {
        ("closed_eyeblossom", "close")
    } else {
        ("open_eyeblossom", "open")
    };
    set_block(w, cx, pos, dflt(name), UPDATE_ALL, UPDATE_LIMIT);
    for dx in -3..=3 {
        for dy in -2..=2 {
            for dz in -3..=3 {
                let p = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
                if w.get_block(p) == st {
                    let d = ((dx * dx + dy * dy + dz * dz) as f64).sqrt();
                    let (lo, hi) = ((d * 5.0) as u32, (d * 10.0) as u32);
                    let t = lo + w.rand_int(hi - lo + 1);
                    schedule_tick(w, cx, p, bid(st), t as u64, prio::NORMAL);
                }
            }
        }
    }
    let suffix = if long { "_long" } else { "" };
    let id: &'static str = match (snd, suffix) {
        ("open", "") => "block.eyeblossom.open",
        ("open", _) => "block.eyeblossom.open_long",
        (_, "") => "block.eyeblossom.close",
        _ => "block.eyeblossom.close_long",
    };
    cx.out.sound(id, pos, 1.0, 1.0);
}

/// `BlockState.tick` for non-redstone classes.
pub fn tick(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let class = block_class(st);
    match class {
        C::Block => {}
        C::FireBlock => fire_tick(w, cx, pos, st),
        C::DirtPathBlock | C::FarmBlock => {
            if !can_survive(w, pos, st) {
                turn_to_dirt(w, cx, pos);
            }
        }
        C::BigDripleafBlock => {
            if has_neighbor_signal(w, cx, pos) {
                dripleaf_reset(w, cx, pos, st);
            } else {
                match prop(st, "tilt") {
                    Some("unstable") => dripleaf_tilt(w, cx, pos, st, "partial"),
                    Some("partial") => dripleaf_tilt(w, cx, pos, st, "full"),
                    Some("full") => dripleaf_reset(w, cx, pos, st),
                    _ => {}
                }
            }
        }
        C::BigDripleafStemBlock => {
            if !can_survive(w, pos, st) {
                destroy_block(w, cx, pos, true, UPDATE_LIMIT);
            }
        }
        C::BrushableBlock => {
            cx.out.brushable_resets.push(pos);
            if is_free(w.get_block(rel(pos, Dir::Down))) && pos.y >= w.dimension.min_y() {
                falling_block(w, cx, pos, st);
            }
        }
        C::ComposterBlock => {
            if int(st, "level") == 7 {
                set_block(w, cx, pos, seti(st, "level", 8), UPDATE_ALL, UPDATE_LIMIT);
                cx.out.sound("block.composter.ready", pos, 1.0, 1.0);
            }
        }
        C::CoralBlock => {
            if !water_adjacent(w, pos) {
                set_block(
                    w,
                    cx,
                    pos,
                    dflt(&format!("dead_{}", bname(st))),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            }
        }
        C::CoralFanBlock | C::CoralPlantBlock | C::CoralWallFanBlock => {
            if !flag(st, "waterlogged") && !water_adjacent(w, pos) {
                let mut ns = setb(dflt(&format!("dead_{}", bname(st))), "waterlogged", false);
                if class == C::CoralWallFanBlock {
                    ns = set(ns, "facing", facing(st).name());
                }
                set_block(w, cx, pos, ns, UPDATE_CLIENTS, UPDATE_LIMIT);
            }
        }
        C::CrafterBlock => cx.out.triggered_dispensers.push(pos),
        C::CreakingHeartBlock => {
            let axis = prop(st, "axis").unwrap_or("y");
            let ends = match axis {
                "x" => [Dir::East, Dir::West],
                "z" => [Dir::South, Dir::North],
                _ => [Dir::Up, Dir::Down],
            };
            let logs = ends.iter().all(|&d| {
                let n = w.get_block(rel(pos, d));
                tagged(n, "pale_oak_logs") && prop(n, "axis") == Some(axis)
            });
            if logs && prop(st, "creaking_heart_state") == Some("uprooted") {
                let ns = set(
                    st,
                    "creaking_heart_state",
                    if natural_night(w) { "awake" } else { "dormant" },
                );
                set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::DriedGhastBlock => {
            let h = int(st, "hydration");
            if flag(st, "waterlogged") {
                if h < 3 {
                    set_block(
                        w,
                        cx,
                        pos,
                        seti(st, "hydration", h + 1),
                        UPDATE_CLIENTS,
                        UPDATE_LIMIT,
                    );
                    cx.out.sound("block.dried_ghast.transition", pos, 1.0, 1.0);
                } else {
                    remove_block(w, cx, pos);
                    cx.out.spawns.push(("happy_ghast", pos, facing(st)));
                    cx.out.sound("entity.ghastling.spawn", pos, 1.0, 1.0);
                }
            } else if h > 0 {
                set_block(
                    w,
                    cx,
                    pos,
                    seti(st, "hydration", h - 1),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
            }
        }
        C::EyeblossomBlock => eyeblossom_change(w, cx, pos, st, false),
        C::FrogspawnBlock => {
            if !can_survive(w, pos, st) {
                destroy_block(w, cx, pos, false, UPDATE_LIMIT);
            } else {
                destroy_block(w, cx, pos, false, UPDATE_LIMIT);
                cx.out.sound("block.frogspawn.hatch", pos, 1.0, 1.0);
                let n = 2 + w.rand_int(4);
                for _ in 0..n {
                    cx.out.spawns.push(("tadpole", pos, Dir::North));
                }
            }
        }
        C::FrostedIceBlock => {
            let bright = local_brightness(w, pos) as i32;
            let need = 11 - int(st, "age") as i32 - atomic_data::state_opacity(st) as i32;
            let try_melt = (w.rand_int(3) == 0 || frosted_ice_fewer_neighbours(w, pos, bid(st), 4))
                && bright > need;
            if try_melt && slightly_melt(w, cx, pos, st) {
                for d in Dir::ALL {
                    let p = rel(pos, d);
                    let s = w.get_block(p);
                    if bid(s) == bid(st) && !slightly_melt(w, cx, p, s) {
                        let t = 20 + w.rand_int(21) as u64;
                        schedule_tick(w, cx, p, bid(st), t, prio::NORMAL);
                    }
                }
            } else {
                let t = 20 + w.rand_int(21) as u64;
                schedule_tick(w, cx, pos, bid(st), t, prio::NORMAL);
            }
        }
        C::LecternBlock => {
            if flag(st, "powered") {
                set_block(
                    w,
                    cx,
                    pos,
                    setb(st, "powered", false),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
            }
        }
        C::LightningRodBlock => {
            set_block(
                w,
                cx,
                pos,
                setb(st, "powered", false),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
            update_neighbors_at(w, cx, rel(pos, facing(st).opposite()), bid(st));
        }
        C::SculkCatalystBlock => {
            if flag(st, "bloom") {
                set_block(
                    w,
                    cx,
                    pos,
                    setb(st, "bloom", false),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
            }
        }
        C::SculkSensorBlock | C::CalibratedSculkSensorBlock => match prop(st, "sculk_sensor_phase")
        {
            Some("active") => {
                let ns = seti(set(st, "sculk_sensor_phase", "cooldown"), "power", 0);
                set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
                schedule_tick(w, cx, pos, bid(st), 10, prio::NORMAL);
                update_neighbors_at(w, cx, pos, bid(st));
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
            }
            Some("cooldown") => {
                set_block(
                    w,
                    cx,
                    pos,
                    set(st, "sculk_sensor_phase", "inactive"),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
                if !flag(st, "waterlogged") {
                    cx.out
                        .sound("block.sculk_sensor.clicking_stop", pos, 1.0, 0.9);
                }
            }
            _ => {}
        },
        C::SculkShriekerBlock => {
            if flag(st, "shrieking") {
                set_block(
                    w,
                    cx,
                    pos,
                    setb(st, "shrieking", false),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
            }
        }
        C::SnifferEggBlock => {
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
                cx.out.sound("block.sniffer_egg.crack", pos, 0.7, 1.0);
                // handleBlockGrowEvent -> setBlock keeps the block; onPlace reschedules
            } else {
                cx.out.sound("block.sniffer_egg.hatch", pos, 0.7, 1.0);
                destroy_block(w, cx, pos, false, UPDATE_LIMIT);
                cx.out.spawns.push(("sniffer", pos, Dir::North));
            }
        }
        C::TargetBlock => {
            if int(st, "power") != 0 {
                set_block(w, cx, pos, seti(st, "power", 0), UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::PointedDripstoneBlock => {
            if tip_dir(st) == Dir::Up {
                if !can_survive(w, pos, st) {
                    destroy_block(w, cx, pos, true, UPDATE_LIMIT);
                }
            } else {
                dripstone_fall(w, cx, pos, st);
            }
        }
        C::TripWireBlock => {
            if flag(st, "powered") {
                cx.out.entity_checks.push(pos);
            }
        }
        C::TripWireHookBlock => tripwire_calculate(w, cx, pos, st, false, true, -1, None),
        C::DetectorRailBlock => {
            if flag(st, "powered") {
                cx.out.entity_checks.push(pos);
            }
        }
        C::CauldronBlock | C::LayeredCauldronBlock => {
            // AbstractCauldronBlock.tick: a stalactite above drips into this cauldron
            let tip = find_vertical(w, pos, Dir::Up, 11, can_drip_through, |s| {
                is_dripstone(s, Dir::Down)
                    && prop(s, "thickness") == Some("tip")
                    && !flag(s, "waterlogged")
            });
            if let Some(tip) = tip {
                let ts = w.get_block(tip);
                if let Some((_, f, _)) = dripstone_fluid_above(w, tip, ts) {
                    cauldron_drip(w, cx, pos, st, f);
                }
            }
        }
        _ => {
            if is_instance(st, C::LeavesBlock) {
                let ns = leaves_distance_state(w, pos, st);
                set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
            } else if class == C::ConcretePowderBlock || is_instance(st, C::FallingBlock) {
                if is_free(w.get_block(rel(pos, Dir::Down))) && pos.y >= w.dimension.min_y() {
                    falling_block(w, cx, pos, st);
                }
            }
        }
    }
}

fn cauldron_drip(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, f: Fluid) {
    if !f.source {
        return;
    }
    if is(st, "cauldron") {
        if f.kind == fluids::WATER {
            set_block(
                w,
                cx,
                pos,
                seti(dflt("water_cauldron"), "level", 1),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
            cx.out.level_events.push((1047, pos, 0));
        } else if f.kind == fluids::LAVA {
            set_block(w, cx, pos, dflt("lava_cauldron"), UPDATE_ALL, UPDATE_LIMIT);
            cx.out.level_events.push((1046, pos, 0));
        }
    } else if is(st, "water_cauldron") && f.kind == fluids::WATER && int(st, "level") < 3 {
        set_block(
            w,
            cx,
            pos,
            seti(st, "level", int(st, "level") + 1),
            UPDATE_ALL,
            UPDATE_LIMIT,
        );
        cx.out.level_events.push((1047, pos, 0));
    }
}

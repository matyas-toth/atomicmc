//! Block placement: `BlockPlaceContext`, `canBeReplaced`, `getStateForPlacement` for every
//! block class, `BlockItem.place` (including standing/wall and two-block items) and
//! `setPlacedBy`.

use atomic_data::{BlockClass as C, block_class, is_instance, state_bits};
use atomic_protocol::types::BlockPos;

use crate::behavior::{self, can_survive, is};
use crate::blocks;
use crate::fluids::{self, Fluid};
use crate::overlay::TenantWorld;
use crate::shapes;
use crate::vredstone::{
    self as eng, Cx, Dir, UPDATE_ALL, UPDATE_LIMIT, bid, bname, face_sturdy, facing, flag,
    has_neighbor_signal, int, prio, prop, rel, schedule_tick, set, set_block, setb, seti, tagged,
};

/// `Mth.sin` (65536-entry table).
pub(crate) fn mth_sin(v: f32) -> f32 {
    let i = (v * 10_430.378f32) as i32 & 65_535;
    ((i as f64 * std::f64::consts::PI * 2.0 / 65_536.0).sin()) as f32
}

pub(crate) fn mth_cos(v: f32) -> f32 {
    let i = (v * 10_430.378f32 + 16_384.0f32) as i32 & 65_535;
    ((i as f64 * std::f64::consts::PI * 2.0 / 65_536.0).sin()) as f32
}

/// `Direction.orderedByNearest(entity)`.
pub fn ordered_by_nearest(yaw: f32, pitch: f32) -> [Dir; 6] {
    const RAD: f32 = (std::f64::consts::PI / 180.0) as f32;
    let (f, f1) = (pitch * RAD, -yaw * RAD);
    let (sin, cos, sin1, cos1) = (mth_sin(f), mth_cos(f), mth_sin(f1), mth_cos(f1));
    let (east, up, south) = (sin1 > 0.0, sin < 0.0, cos1 > 0.0);
    let f2 = if east { sin1 } else { -sin1 };
    let f3 = if up { -sin } else { sin };
    let f4 = if south { cos1 } else { -cos1 };
    let (f5, f6) = (f2 * cos, f4 * cos);
    let x = if east { Dir::East } else { Dir::West };
    let y = if up { Dir::Up } else { Dir::Down };
    let z = if south { Dir::South } else { Dir::North };
    let mk = |a: Dir, b: Dir, c: Dir| [a, b, c, c.opposite(), b.opposite(), a.opposite()];
    if f2 > f4 {
        if f3 > f5 {
            mk(y, x, z)
        } else if f6 > f3 {
            mk(x, z, y)
        } else {
            mk(x, y, z)
        }
    } else if f3 > f6 {
        mk(y, z, x)
    } else if f5 > f3 {
        mk(z, x, y)
    } else {
        mk(z, y, x)
    }
}

/// `Direction.fromYRot`.
pub fn dir_from_yaw(yaw: f32) -> Dir {
    match ((yaw as f64 / 90.0 + 0.5).floor() as i32) & 3 {
        0 => Dir::South,
        1 => Dir::West,
        2 => Dir::North,
        _ => Dir::East,
    }
}

/// `RotationSegment.convertToSegment(degrees)` (16 segments).
pub fn rotation_segment(deg: f32) -> u8 {
    let v = deg * (16.0f32 / 360.0f32);
    // Math.round(float): floor(v + 0.5)
    (((v as f64 + 0.5).floor()) as i32 & 15) as u8
}

fn segment_of_dir(d: Dir) -> u8 {
    match d {
        Dir::South => 0,
        Dir::West => 4,
        Dir::North => 8,
        _ => 12,
    }
}

/// `BlockPlaceContext`.
#[derive(Debug, Clone, Copy)]
pub struct PlaceCtx {
    /// `getClickedPos()`: the block being replaced.
    pub pos: BlockPos,
    /// `getClickedFace()`
    pub face: Dir,
    /// `getClickLocation()` (absolute)
    pub click: [f64; 3],
    pub inside: bool,
    /// `replacingClickedOnBlock()`
    pub replacing_clicked: bool,
    pub yaw: f32,
    pub pitch: f32,
    /// `isSecondaryUseActive()`
    pub sneaking: bool,
    /// Path of the item in hand.
    pub item: &'static str,
}

impl PlaceCtx {
    /// `new BlockPlaceContext(player, hand, stack, hit)`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        w: &TenantWorld,
        clicked: BlockPos,
        face: Dir,
        click: [f64; 3],
        inside: bool,
        yaw: f32,
        pitch: f32,
        sneaking: bool,
        item: &'static str,
    ) -> Self {
        let mut c = PlaceCtx {
            pos: clicked,
            face,
            click,
            inside,
            replacing_clicked: true,
            yaw,
            pitch,
            sneaking,
            item,
        };
        c.replacing_clicked = can_be_replaced(w.get_block(clicked), &c);
        if !c.replacing_clicked {
            c.pos = rel(clicked, face);
        }
        c
    }

    /// `BlockPlaceContext.at(context, pos, direction)`.
    fn at(&self, w: &TenantWorld, pos: BlockPos, d: Dir) -> Self {
        let (dx, dy, dz) = d.offset();
        let click = [
            pos.x as f64 + 0.5 + dx as f64 * 0.5,
            pos.y as f64 + 0.5 + dy as f64 * 0.5,
            pos.z as f64 + 0.5 + dz as f64 * 0.5,
        ];
        PlaceCtx::new(
            w,
            pos,
            d,
            click,
            false,
            self.yaw,
            self.pitch,
            self.sneaking,
            self.item,
        )
    }

    pub fn can_place(&self, w: &TenantWorld) -> bool {
        self.replacing_clicked || can_be_replaced(w.get_block(self.pos), self)
    }

    pub fn horizontal(&self) -> Dir {
        dir_from_yaw(self.yaw)
    }

    /// `getNearestLookingDirections()`.
    pub fn nearest(&self) -> [Dir; 6] {
        let mut d = ordered_by_nearest(self.yaw, self.pitch);
        if !self.replacing_clicked {
            let o = self.face.opposite();
            if let Some(i) = d.iter().position(|&x| x == o) {
                if i > 0 {
                    d.copy_within(0..i, 1);
                    d[0] = o;
                }
            }
        }
        d
    }

    fn nearest_one(&self) -> Dir {
        ordered_by_nearest(self.yaw, self.pitch)[0]
    }

    fn click_y(&self) -> f64 {
        self.click[1] - self.pos.y as f64
    }
}

/// `BlockState.canBeReplaced(BlockPlaceContext)`.
pub fn can_be_replaced(st: u16, c: &PlaceCtx) -> bool {
    let same = bname(st) == c.item;
    let stack = |p: &str| !c.sneaking && same && int(st, p) < 4;
    // BlockBehaviour: canBeReplaced() && (item empty || item is not this block's item)
    let base = state_bits::replaceable(st) && !same;
    match block_class(st) {
        C::CandleBlock => stack("candles") || base,
        C::FlowerBedBlock => stack("flower_amount") || base,
        C::LeafLitterBlock => stack("segment_amount") || base,
        C::SeaPickleBlock => stack("pickles") || base,
        C::TurtleEggBlock => stack("eggs") || base,
        C::MultifaceBlock
        | C::GlowLichenBlock
        | C::SculkVeinBlock
        | C::MultifaceSpreadeableBlock => !same || Dir::ALL.iter().any(|d| !flag(st, d.name())),
        C::PitcherCropBlock => false,
        C::ScaffoldingBlock => same,
        C::SnowLayerBlock => {
            let l = int(st, "layers");
            if same && l < 8 {
                !c.replacing_clicked || c.face == Dir::Up
            } else {
                l == 1
            }
        }
        C::VineBlock => ["up", "north", "east", "south", "west"]
            .iter()
            .any(|n| !flag(st, n)),
        _ if is_instance(st, C::GrowingPlantBodyBlock) => {
            let head = bname(st).trim_end_matches("_plant");
            base && !(c.item == head || (head == "cave_vines" && c.item == "glow_berries"))
        }
        _ if is_instance(st, C::SlabBlock) => {
            let t = prop(st, "type");
            if t == Some("double") || !same {
                return false;
            }
            if !c.replacing_clicked {
                return true;
            }
            let upper = c.click_y() > 0.5;
            let side = c.face.axis() != 1;
            if t == Some("bottom") {
                c.face == Dir::Up || (upper && side)
            } else {
                c.face == Dir::Down || (!upper && side)
            }
        }
        _ => base,
    }
}

fn fluid(w: &TenantWorld, p: BlockPos) -> Fluid {
    Fluid::of(w.get_block(p))
}

fn source_water(w: &TenantWorld, p: BlockPos) -> bool {
    let f = fluid(w, p);
    f.kind == fluids::WATER && f.source
}

fn full_water(w: &TenantWorld, p: BlockPos) -> bool {
    let f = fluid(w, p);
    f.kind == fluids::WATER && f.amount == 8
}

fn door_hinge(w: &TenantWorld, c: &PlaceCtx) -> &'static str {
    let (pos, above) = (c.pos, rel(c.pos, Dir::Up));
    let d = c.horizontal();
    let (l, r) = (d.ccw(), d.cw());
    let full = |p: BlockPos| atomic_data::state_props::full_block(w.get_block(p));
    let (ls, rs) = (w.get_block(rel(pos, l)), w.get_block(rel(pos, r)));
    let i = -(full(rel(pos, l)) as i32) - full(rel(above, l)) as i32
        + full(rel(pos, r)) as i32
        + full(rel(above, r)) as i32;
    let door = |s: u16| is_instance(s, C::DoorBlock) && prop(s, "half") == Some("lower");
    let (ld, rd) = (door(ls), door(rs));
    if (!ld || rd) && i <= 0 {
        if (!rd || ld) && i >= 0 {
            let (sx, _, sz) = d.offset();
            let (dx, dz) = (c.click[0] - pos.x as f64, c.click[2] - pos.z as f64);
            if (sx < 0 && dz < 0.5)
                || (sx > 0 && dz > 0.5)
                || (sz < 0 && dx > 0.5)
                || (sz > 0 && dx < 0.5)
            {
                "right"
            } else {
                "left"
            }
        } else {
            "left"
        }
    } else {
        "right"
    }
}

fn connections(w: &TenantWorld, pos: BlockPos, st: u16) -> u16 {
    let mut s = st;
    for d in Dir::HORIZONTAL {
        s = setb(
            s,
            d.name(),
            behavior::connects_to(st, w.get_block(rel(pos, d)), d),
        );
    }
    s
}

/// `Block.getStateForPlacement(context)` for the block whose default state is `d`.
pub fn state_for_placement(w: &mut TenantWorld, cx: &Cx, c: &PlaceCtx, d: u16) -> Option<u16> {
    let pos = c.pos;
    let here = w.get_block(pos);
    let below = w.get_block(rel(pos, Dir::Down));
    let water = source_water(w, pos);
    let wl = |s: u16| setb(s, "waterlogged", water);
    let hd = c.horizontal();
    let f = |s: u16, d: Dir| set(s, "facing", d.name());
    let axis_name = ["x", "y", "z"][c.face.axis() as usize];
    let same_here = bid(here) == bid(d);
    // first horizontal looking direction whose opposite-facing state survives
    let wall = |w: &TenantWorld| {
        c.nearest()
            .into_iter()
            .filter(|n| n.axis() != 1)
            .map(|n| f(d, n.opposite()))
            .find(|&s| can_survive(w, pos, s))
    };
    let class = block_class(d);
    Some(match class {
        C::FurnaceBlock
        | C::BlastFurnaceBlock
        | C::SmokerBlock
        | C::BeehiveBlock
        | C::CarvedPumpkinBlock
        | C::ChiseledBookShelfBlock
        | C::ComparatorBlock
        | C::EndPortalFrameBlock
        | C::GlazedTerracottaBlock
        | C::LecternBlock
        | C::LoomBlock
        | C::StonecutterBlock
        | C::VaultBlock => f(d, hd.opposite()),
        C::EnderChestBlock | C::DriedGhastBlock => wl(f(d, hd.opposite())),
        C::RepeaterBlock => {
            let s = f(d, hd.opposite());
            setb(s, "locked", eng::repeater_locked(w, cx, pos, s))
        }
        C::AnvilBlock => f(d, hd.cw()),
        C::DecoratedPotBlock | C::CalibratedSculkSensorBlock => wl(f(d, hd)),
        C::CampfireBlock => setb(
            setb(wl(f(d, hd)), "signal_fire", is(below, "hay_block")),
            "lit",
            !water,
        ),
        C::BarrelBlock
        | C::CommandBlock
        | C::DispenserBlock
        | C::DropperBlock
        | C::PistonBaseBlock => f(d, c.nearest_one().opposite()),
        C::ObserverBlock => f(d, c.nearest_one()),
        C::AmethystClusterBlock | C::LightningRodBlock => wl(f(d, c.face)),
        C::ShulkerBoxBlock => f(d, c.face),
        C::EndRodBlock => {
            let b = w.get_block(rel(pos, c.face.opposite()));
            f(
                d,
                if bid(b) == bid(d) && facing(b) == c.face {
                    c.face.opposite()
                } else {
                    c.face
                },
            )
        }
        C::HopperBlock => {
            let o = c.face.opposite();
            setb(
                f(d, if o.axis() == 1 { Dir::Down } else { o }),
                "enabled",
                true,
            )
        }
        C::RotatedPillarBlock | C::HayBlock | C::InfestedRotatedPillarBlock => {
            set(d, "axis", axis_name)
        }
        C::ChainBlock => wl(set(d, "axis", axis_name)),
        C::CreakingHeartBlock => set(d, "axis", axis_name),
        C::SkullBlock | C::PlayerHeadBlock | C::WitherSkullBlock => {
            let s = setb(d, "powered", has_neighbor_signal(w, cx, pos));
            seti(s, "rotation", rotation_segment(c.yaw))
        }
        C::WallSkullBlock
        | C::PlayerWallHeadBlock
        | C::WitherWallSkullBlock
        | C::PiglinWallSkullBlock => {
            let s = setb(d, "powered", has_neighbor_signal(w, cx, pos));
            let n = c
                .nearest()
                .into_iter()
                .filter(|n| n.axis() != 1)
                .find(|&n| !can_be_replaced(w.get_block(rel(pos, n)), c))?;
            f(s, n.opposite())
        }
        C::BambooStalkBlock => {
            if !fluid(w, pos).is_empty() || !tagged(below, "bamboo_plantable_on") {
                return None;
            }
            if is(below, "bamboo_sapling") {
                seti(d, "age", 0)
            } else if is(below, "bamboo") {
                seti(d, "age", (int(below, "age") > 0) as u8)
            } else {
                let a = w.get_block(rel(pos, Dir::Up));
                if is(a, "bamboo") {
                    seti(d, "age", int(a, "age"))
                } else {
                    atomic_data::default_state_by_name("bamboo_sapling")?
                }
            }
        }
        C::BannerBlock => seti(d, "rotation", rotation_segment(c.yaw + 180.0)),
        C::StandingSignBlock => wl(seti(d, "rotation", rotation_segment(c.yaw + 180.0))),
        C::BaseCoralPlantTypeBlock
        | C::BaseCoralPlantBlock
        | C::BaseCoralFanBlock
        | C::CoralPlantBlock
        | C::CoralFanBlock
        | C::ConduitBlock => setb(d, "waterlogged", full_water(w, pos)),
        C::BaseCoralWallFanBlock | C::CoralWallFanBlock => {
            setb(wall(w)?, "waterlogged", full_water(w, pos))
        }
        C::FireBlock | C::SoulFireBlock => behavior::fire_state(w, pos),
        C::RailBlock | C::PoweredRailBlock | C::DetectorRailBlock => wl(set(
            d,
            "shape",
            if hd.axis() == 0 {
                "east_west"
            } else {
                "north_south"
            },
        )),
        C::BedBlock => {
            if !can_be_replaced(w.get_block(rel(pos, hd)), c) {
                return None;
            }
            f(d, hd)
        }
        C::BellBlock => {
            let cf = c.face;
            if cf.axis() == 1 {
                let s = f(
                    set(
                        d,
                        "attachment",
                        if cf == Dir::Down { "ceiling" } else { "floor" },
                    ),
                    hd,
                );
                return can_survive(w, pos, s).then_some(s);
            }
            let sturdy = |s: Dir| face_sturdy(w.get_block(rel(pos, s)), s.opposite());
            let double = sturdy(cf) && sturdy(cf.opposite());
            let s = set(
                f(d, cf.opposite()),
                "attachment",
                if double { "double_wall" } else { "single_wall" },
            );
            if can_survive(w, pos, s) {
                return Some(s);
            }
            let s = set(
                s,
                "attachment",
                if face_sturdy(below, Dir::Up) {
                    "floor"
                } else {
                    "ceiling"
                },
            );
            return can_survive(w, pos, s).then_some(s);
        }
        C::BigDripleafBlock => {
            let stem = is(below, "big_dripleaf") || is(below, "big_dripleaf_stem");
            wl(f(d, if stem { facing(below) } else { hd.opposite() }))
        }
        C::CandleBlock => {
            if same_here {
                seti(here, "candles", (int(here, "candles") % 4) + 1)
            } else {
                wl(d)
            }
        }
        C::CeilingHangingSignBlock => {
            let a = w.get_block(rel(pos, Dir::Up));
            let looking = dir_from_yaw(c.yaw);
            let mut attached = !shapes::collision_face_full(a, Dir::Down) || c.sneaking;
            if tagged(a, "all_hanging_signs") && !c.sneaking {
                if prop(a, "facing").is_some() {
                    if facing(a).axis() == looking.axis() {
                        attached = false;
                    }
                } else if let Some(r) = prop(a, "rotation").and_then(|r| r.parse::<u8>().ok()) {
                    // RotationSegment.convertToDirection
                    let ax = match r {
                        0 | 8 => Some(2),
                        4 | 12 => Some(0),
                        _ => None,
                    };
                    if ax == Some(looking.axis()) {
                        attached = false;
                    }
                }
            }
            let r = if attached {
                rotation_segment(c.yaw + 180.0)
            } else {
                segment_of_dir(looking.opposite())
            };
            wl(seti(setb(d, "attached", attached), "rotation", r))
        }
        C::ChestBlock | C::TrappedChestBlock => {
            let partner = |dir: Dir| {
                let s = w.get_block(rel(pos, dir));
                (bid(s) == bid(d) && prop(s, "type") == Some("single")).then(|| facing(s))
            };
            let mut o = hd.opposite();
            let mut t = "single";
            if c.face.axis() != 1 && c.sneaking {
                if let Some(p) = partner(c.face.opposite()) {
                    if p.axis() != c.face.axis() {
                        o = p;
                        t = if p.ccw() == c.face.opposite() {
                            "right"
                        } else {
                            "left"
                        };
                    }
                }
            }
            if t == "single" && !c.sneaking {
                if partner(o.cw()) == Some(o) {
                    t = "left";
                } else if partner(o.ccw()) == Some(o) {
                    t = "right";
                }
            }
            wl(set(f(d, o), "type", t))
        }
        C::ChorusPlantBlock => crate::random_tick::chorus_plant_state(w, pos),
        C::CocoaBlock => c
            .nearest()
            .into_iter()
            .filter(|n| n.axis() != 1)
            .map(|n| f(d, n))
            .find(|&s| can_survive(w, pos, s))?,
        C::ConcretePowderBlock => {
            // shouldSolidify: the replaced block is water, or water touches the position
            if fluid(w, pos).kind == fluids::WATER || behavior::concrete_touches_liquid(w, pos) {
                behavior::concrete_of(d)
            } else {
                d
            }
        }
        C::CoralBlock => {
            if !Dir::ALL
                .iter()
                .any(|&n| fluid(w, rel(pos, n)).kind == fluids::WATER)
            {
                let t = 60 + w.rand_int(40) as u64;
                schedule_tick(w, cx, pos, bid(d), t, prio::NORMAL);
            }
            d
        }
        C::CrafterBlock => {
            let front = c.nearest_one().opposite();
            let top = match front {
                Dir::Down => hd.opposite(),
                Dir::Up => hd,
                _ => Dir::Up,
            };
            let s = set(
                d,
                "orientation",
                &format!("{}_{}", front.name(), top.name()),
            );
            setb(s, "triggered", has_neighbor_signal(w, cx, pos))
        }
        C::DirtPathBlock => {
            if can_survive(w, pos, d) {
                d
            } else {
                blocks::DIRT
            }
        }
        C::FarmBlock => {
            if can_survive(w, pos, d) {
                d
            } else {
                blocks::DIRT
            }
        }
        C::DoorBlock | C::WeatheringCopperDoorBlock => {
            let above = rel(pos, Dir::Up);
            if pos.y >= w.dimension.max_y() || !can_be_replaced(w.get_block(above), c) {
                return None;
            }
            let p = has_neighbor_signal(w, cx, pos) || has_neighbor_signal(w, cx, above);
            let s = set(f(d, hd), "hinge", door_hinge(w, c));
            set(setb(setb(s, "powered", p), "open", p), "half", "lower")
        }
        C::PitcherCropBlock => d,
        C::DoublePlantBlock | C::TallFlowerBlock | C::SmallDripleafBlock | C::TallSeagrassBlock => {
            let above = rel(pos, Dir::Up);
            if pos.y >= w.dimension.max_y() || !can_be_replaced(w.get_block(above), c) {
                return None;
            }
            match class {
                C::SmallDripleafBlock => setb(
                    f(d, hd.opposite()),
                    "waterlogged",
                    fluid(w, pos).kind == fluids::WATER,
                ),
                C::TallSeagrassBlock => {
                    if !full_water(w, above) {
                        return None;
                    }
                    d
                }
                _ => d,
            }
        }
        C::ButtonBlock | C::LeverBlock | C::GrindstoneBlock => {
            let mut found = None;
            for n in c.nearest() {
                let s = if n.axis() == 1 {
                    f(
                        set(d, "face", if n == Dir::Up { "ceiling" } else { "floor" }),
                        hd,
                    )
                } else {
                    f(set(d, "face", "wall"), n.opposite())
                };
                if can_survive(w, pos, s) {
                    found = Some(s);
                    break;
                }
            }
            found?
        }
        C::FenceBlock | C::IronBarsBlock | C::StainedGlassPaneBlock => wl(connections(w, pos, d)),
        C::WallBlock => behavior::wall_placement(w, pos, wl(d)),
        C::FenceGateBlock => {
            let p = has_neighbor_signal(w, cx, pos);
            let sides = if hd.axis() == 2 {
                [Dir::West, Dir::East]
            } else {
                [Dir::North, Dir::South]
            };
            let in_wall = sides
                .iter()
                .any(|&s| tagged(w.get_block(rel(pos, s)), "walls"));
            setb(
                setb(setb(f(d, hd), "open", p), "powered", p),
                "in_wall",
                in_wall,
            )
        }
        C::FlowerBedBlock | C::LeafLitterBlock => {
            let amount = if class == C::FlowerBedBlock {
                "flower_amount"
            } else {
                "segment_amount"
            };
            if same_here {
                seti(here, amount, (int(here, amount) + 1).min(4))
            } else {
                f(d, hd.opposite())
            }
        }
        C::CaveVinesBlock | C::WeepingVinesBlock | C::TwistingVinesBlock | C::KelpBlock => {
            if class == C::KelpBlock && !full_water(w, pos) {
                return None;
            }
            let growth = if class == C::TwistingVinesBlock || class == C::KelpBlock {
                Dir::Up
            } else {
                Dir::Down
            };
            let n = bname(w.get_block(rel(pos, growth)));
            let body = format!("{}_plant", bname(d));
            if n == bname(d) || n == body {
                atomic_data::default_state_by_name(&body)?
            } else {
                let age = w.rand_int(25) as u8;
                seti(d, "age", age)
            }
        }
        C::HangingRootsBlock
        | C::HeavyCoreBlock
        | C::MangroveRootsBlock
        | C::SculkSensorBlock
        | C::SculkShriekerBlock
        | C::BarrierBlock
        | C::LightBlock
        | C::WaterloggedTransparentBlock
        | C::WeatheringCopperGrateBlock => wl(d),
        C::HugeMushroomBlock => {
            let mut s = d;
            for n in Dir::ALL {
                s = setb(s, n.name(), bid(w.get_block(rel(pos, n))) != bid(d));
            }
            s
        }
        C::JigsawBlock => {
            let top = if c.face.axis() == 1 {
                hd.opposite()
            } else {
                Dir::Up
            };
            set(
                d,
                "orientation",
                &format!("{}_{}", c.face.name(), top.name()),
            )
        }
        C::LadderBlock => {
            if !c.replacing_clicked {
                let b = w.get_block(rel(pos, c.face.opposite()));
                if bid(b) == bid(d) && facing(b) == c.face {
                    return None;
                }
            }
            wl(wall(w)?)
        }
        C::LanternBlock => {
            let mut found = None;
            for n in c.nearest() {
                if n.axis() == 1 {
                    let s = setb(d, "hanging", n == Dir::Up);
                    if can_survive(w, pos, s) {
                        found = Some(wl(s));
                        break;
                    }
                }
            }
            found?
        }
        C::MangrovePropaguleBlock => seti(wl(d), "age", 4),
        C::MossyCarpetBlock => behavior::moss_carpet_updated(w, pos, d, true),
        C::MultifaceBlock
        | C::GlowLichenBlock
        | C::SculkVeinBlock
        | C::MultifaceSpreadeableBlock => {
            let base = if same_here { here } else { wl(d) };
            let n = c.nearest().into_iter().find(|&n| {
                !(same_here && flag(here, n.name())) && behavior::multiface_can_attach(w, pos, n)
            })?;
            setb(base, n.name(), true)
        }
        C::NoteBlock => eng::note_block_instrument(w, pos, d),
        C::PointedDripstoneBlock => {
            let want = if c.pitch < 0.0 { Dir::Down } else { Dir::Up };
            let dir = if behavior::dripstone_valid_placement(w, pos, want) {
                want
            } else if behavior::dripstone_valid_placement(w, pos, want.opposite()) {
                want.opposite()
            } else {
                return None;
            };
            let th = behavior::dripstone_thickness(w, pos, dir, !c.sneaking);
            wl(set(
                set(d, "vertical_direction", dir.name()),
                "thickness",
                th,
            ))
        }
        C::RedStoneWireBlock => eng::wire_connection_state(w, pos, eng::wire_cross(d)),
        C::RedstoneLampBlock => setb(d, "lit", has_neighbor_signal(w, cx, pos)),
        C::ScaffoldingBlock => {
            let dist = eng::scaffolding_distance(w, pos);
            setb(
                seti(wl(d), "distance", dist),
                "bottom",
                dist > 0 && !is(below, "scaffolding"),
            )
        }
        C::SeaPickleBlock => {
            if same_here {
                seti(here, "pickles", (int(here, "pickles") + 1).min(4))
            } else {
                wl(d)
            }
        }
        C::SeagrassBlock => {
            if !full_water(w, pos) {
                return None;
            }
            d
        }
        C::SnowLayerBlock => {
            if same_here {
                seti(here, "layers", (int(here, "layers") + 1).min(8))
            } else {
                d
            }
        }
        C::SnowyDirtBlock | C::GrassBlock | C::MyceliumBlock => {
            setb(d, "snowy", tagged(w.get_block(rel(pos, Dir::Up)), "snow"))
        }
        C::TripWireBlock => {
            let mut s = d;
            for n in Dir::HORIZONTAL {
                let ns = w.get_block(rel(pos, n));
                s = setb(
                    s,
                    n.name(),
                    if is(ns, "tripwire_hook") {
                        facing(ns) == n.opposite()
                    } else {
                        is(ns, "tripwire")
                    },
                );
            }
            s
        }
        C::TripWireHookBlock
        | C::WallBannerBlock
        | C::WallTorchBlock
        | C::RedstoneWallTorchBlock => wall(w)?,
        C::WallSignBlock => wl(wall(w)?),
        C::TurtleEggBlock => {
            if same_here {
                seti(here, "eggs", (int(here, "eggs") + 1).min(4))
            } else {
                d
            }
        }
        C::VineBlock => {
            let base = if same_here { here } else { d };
            for n in c.nearest() {
                if n != Dir::Down
                    && !(same_here && flag(here, n.name()))
                    && behavior::vine_can_support(w, pos, n)
                {
                    return Some(setb(base, n.name(), true));
                }
            }
            if same_here {
                base
            } else {
                return None;
            }
        }
        C::WallHangingSignBlock => {
            let s = c
                .nearest()
                .into_iter()
                .filter(|n| n.axis() != 1 && n.axis() != c.face.axis())
                .map(|n| f(d, n.opposite()))
                .find(|&s| wall_hanging_can_place(w, pos, s))?;
            wl(s)
        }
        _ if is_instance(d, C::SlabBlock) => {
            if same_here {
                setb(set(here, "type", "double"), "waterlogged", false)
            } else {
                let top = c.face == Dir::Down || (c.face != Dir::Up && c.click_y() > 0.5);
                wl(set(d, "type", if top { "top" } else { "bottom" }))
            }
        }
        _ if is_instance(d, C::StairBlock) => {
            let top = c.face == Dir::Down || (c.face != Dir::Up && c.click_y() > 0.5);
            let s = wl(set(f(d, hd), "half", if top { "top" } else { "bottom" }));
            set(s, "shape", eng::stairs_shape(w, pos, s))
        }
        _ if is_instance(d, C::TrapDoorBlock) => {
            let mut s = if !c.replacing_clicked && c.face.axis() != 1 {
                set(
                    f(d, c.face),
                    "half",
                    if c.click_y() > 0.5 { "top" } else { "bottom" },
                )
            } else {
                set(
                    f(d, hd.opposite()),
                    "half",
                    if c.face == Dir::Up { "bottom" } else { "top" },
                )
            };
            if has_neighbor_signal(w, cx, pos) {
                s = setb(setb(s, "open", true), "powered", true);
            }
            wl(s)
        }
        _ if is_instance(d, C::LeavesBlock) => {
            let s = wl(setb(d, "persistent", true));
            behavior::leaves_distance_state(w, pos, s)
        }
        _ => d,
    })
}

/// `WallHangingSignBlock.canPlace`.
fn wall_hanging_can_place(w: &TenantWorld, pos: BlockPos, st: u16) -> bool {
    let fa = facing(st);
    let attach = |side: Dir| {
        let s = w.get_block(rel(pos, side));
        if tagged(s, "wall_hanging_signs") {
            facing(s).axis() == fa.axis()
        } else {
            face_sturdy(s, side.opposite())
        }
    };
    attach(fa.cw()) || attach(fa.ccw())
}

/// Wall variant and attachment direction of `StandingAndWallBlockItem`s.
fn wall_variant(item: &str) -> Option<(String, Dir)> {
    Some(match item {
        "torch" => ("wall_torch".into(), Dir::Down),
        "soul_torch" => ("soul_wall_torch".into(), Dir::Down),
        "redstone_torch" => ("redstone_wall_torch".into(), Dir::Down),
        _ => {
            if let Some(n) = item.strip_suffix("_hanging_sign") {
                (format!("{n}_wall_hanging_sign"), Dir::Up)
            } else if let Some(n) = item.strip_suffix("_sign") {
                (format!("{n}_wall_sign"), Dir::Down)
            } else if let Some(n) = item.strip_suffix("_banner") {
                (format!("{n}_wall_banner"), Dir::Down)
            } else if let Some(n) = item.strip_suffix("_skull") {
                (format!("{n}_wall_skull"), Dir::Down)
            } else if let Some(n) = item.strip_suffix("_head").filter(|n| *n != "piston") {
                (format!("{n}_wall_head"), Dir::Down)
            } else if let Some(n) = item.strip_suffix("_coral_fan") {
                (format!("{n}_coral_wall_fan"), Dir::Down)
            } else {
                return None;
            }
        }
    })
}

/// `ScaffoldingBlockItem.updatePlacementContext`.
fn scaffolding_context(w: &TenantWorld, c: &PlaceCtx) -> Option<PlaceCtx> {
    if !is(w.get_block(c.pos), "scaffolding") {
        return (eng::scaffolding_distance(w, c.pos) != 7).then_some(*c);
    }
    let d = if c.sneaking {
        if c.inside { c.face.opposite() } else { c.face }
    } else if c.face == Dir::Up {
        c.horizontal()
    } else {
        Dir::Up
    };
    let mut p = rel(c.pos, d);
    let mut i = 0;
    while i < 7 {
        if p.y < w.dimension.min_y() || p.y > w.dimension.max_y() {
            return None;
        }
        let st = w.get_block(p);
        if !is(st, "scaffolding") {
            return can_be_replaced(st, c).then(|| c.at(w, p, d));
        }
        p = rel(p, d);
        if d.axis() != 1 {
            i += 1;
        }
    }
    None
}

/// `BlockItem.place(context)`: `default` is the default state of the item's block.
/// `unobstructed(pos, state)` answers `Level.isUnobstructed` against entities. Returns the
/// placed position and the state now there.
pub fn place(
    w: &mut TenantWorld,
    cx: &mut Cx,
    ctx: &PlaceCtx,
    default: u16,
    unobstructed: &dyn Fn(BlockPos, u16) -> bool,
) -> Option<(BlockPos, u16)> {
    if !ctx.can_place(w) {
        return None;
    }
    let c = if is(default, "scaffolding") {
        scaffolding_context(w, ctx)?
    } else {
        *ctx
    };
    let pos = c.pos;
    if pos.y < w.dimension.min_y() || pos.y > w.dimension.max_y() {
        return None;
    }
    let st = if let Some((wall, attach)) = wall_variant(c.item) {
        let wall_state = atomic_data::default_state_by_name(&wall)
            .and_then(|d| state_for_placement(w, cx, &c, d));
        let mut found = None;
        for n in c.nearest() {
            if n == attach.opposite() {
                continue;
            }
            let s = if n == attach {
                state_for_placement(w, cx, &c, default)
            } else {
                wall_state
            };
            if let Some(s) = s {
                if can_survive(w, pos, s)
                    && (block_class(s) != C::WallHangingSignBlock
                        || wall_hanging_can_place(w, pos, s))
                {
                    found = Some(s);
                    break;
                }
            }
        }
        found?
    } else {
        let s = state_for_placement(w, cx, &c, default)?;
        if !is(default, "scaffolding") && !can_survive(w, pos, s) {
            return None;
        }
        s
    };
    if !unobstructed(pos, st) {
        return None;
    }
    let class = block_class(st);
    let double = is_instance(st, C::DoorBlock)
        || matches!(
            class,
            C::DoublePlantBlock | C::TallFlowerBlock | C::SmallDripleafBlock
        );
    if double {
        let above = rel(pos, Dir::Up);
        let b = if fluid(w, above).kind == fluids::WATER {
            blocks::WATER
        } else {
            blocks::AIR
        };
        set_block(w, cx, above, b, 27, UPDATE_LIMIT);
    }
    let flags = if class == C::BedBlock { 26 } else { 11 };
    if !set_block(w, cx, pos, st, flags, UPDATE_LIMIT) {
        return None;
    }
    let now = w.get_block(pos);
    if bid(now) == bid(st) {
        placed_by(w, cx, pos, now);
    }
    Some((pos, w.get_block(pos)))
}

/// `Block.setPlacedBy`.
fn placed_by(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let above = rel(pos, Dir::Up);
    match block_class(st) {
        C::BedBlock => {
            let head = rel(pos, facing(st));
            set_block(
                w,
                cx,
                head,
                set(st, "part", "head"),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
            eng::update_neighbors_at(w, cx, pos, bid(blocks::AIR));
            eng::update_neighbour_shapes(w, cx, pos, st, 3, UPDATE_LIMIT);
        }
        C::RepeaterBlock | C::ComparatorBlock => {
            if eng::diode_should_turn_on(w, cx, pos, st) {
                schedule_tick(w, cx, pos, bid(st), 1, prio::NORMAL);
            }
        }
        C::DoorBlock | C::WeatheringCopperDoorBlock => {
            set_block(
                w,
                cx,
                above,
                set(st, "half", "upper"),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
        }
        C::DoublePlantBlock | C::TallFlowerBlock | C::TallSeagrassBlock => {
            set_block(
                w,
                cx,
                above,
                set(
                    atomic_data::block_def(bid(st)).default_state,
                    "half",
                    "upper",
                ),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
        }
        C::SmallDripleafBlock => {
            let s = set(set(st, "half", "upper"), "facing", facing(st).name());
            let water = fluid(w, above).kind == fluids::WATER;
            set_block(
                w,
                cx,
                above,
                setb(s, "waterlogged", water),
                UPDATE_ALL,
                UPDATE_LIMIT,
            );
        }
        C::CrafterBlock => {
            if flag(st, "triggered") {
                schedule_tick(w, cx, pos, bid(st), 4, prio::NORMAL);
            }
        }
        C::DriedGhastBlock => {
            let s = if flag(st, "waterlogged") {
                "block.dried_ghast.place_in_water"
            } else {
                "block.dried_ghast.place"
            };
            cx.out.sound(s, pos, 1.0, 1.0);
        }
        C::MossyCarpetBlock => {
            let bits = w.rand_u64();
            let mut i = 0;
            let t = behavior::moss_carpet_topper(w, pos, || {
                i += 1;
                bits >> i & 1 == 1
            });
            if t != blocks::AIR {
                set_block(w, cx, above, t, UPDATE_ALL, UPDATE_LIMIT);
            }
        }
        C::TripWireHookBlock => {
            behavior::tripwire_calculate(w, cx, pos, st, false, false, -1, None)
        }
        C::WitherSkullBlock | C::WitherWallSkullBlock => cx.out.golem_checks.push(pos),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_directions() {
        assert_eq!(ordered_by_nearest(0.0, 0.0)[0], Dir::South);
        assert_eq!(ordered_by_nearest(90.0, 0.0)[0], Dir::West);
        assert_eq!(ordered_by_nearest(0.0, 80.0)[0], Dir::Down);
        assert_eq!(dir_from_yaw(180.0), Dir::North);
        assert_eq!(rotation_segment(180.0), 8);
        assert_eq!(rotation_segment(-22.5), 15);
    }
}

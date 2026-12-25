//! Placed and configured features, parsed from the datapack once per dimension height range.

pub mod cave;
pub mod config;
pub mod decorator;
pub mod end;
pub mod ground;
pub mod nether;
pub mod ocean;
pub mod ore;
pub mod sculk;
pub mod tree;

use self::config::{Predicate, StateP};
use super::biome;
use super::data::{self, f32_of, f64_of, i32_of, strip};
use super::level::{HeightmapKind, Rand, WorldGenLevel, off};
use super::providers::{HeightP, IntP};
use crate::vredstone::{Dir, rel};
use crate::{Dimension, blocks};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

/// `PlacementModifier`.
enum Modifier {
    Count(IntP),
    NoiseCount {
        ratio: i32,
        factor: f64,
        offset: f64,
    },
    NoiseThreshold {
        level: f64,
        below: i32,
        above: i32,
    },
    EveryLayer(IntP),
    InSquare,
    Rarity(i32),
    Height(HeightP),
    Heightmap(HeightmapKind),
    Offset(IntP, IntP),
    Biome,
    Predicate(Predicate),
    WaterDepth(i32),
    SurfaceRelative {
        map: HeightmapKind,
        min: i64,
        max: i64,
    },
    Scan {
        dir: Dir,
        target: Predicate,
        allowed: Predicate,
        steps: i32,
    },
    Fixed(Vec<BlockPos>),
}

/// `PlacedFeature`.
pub struct Placed {
    pub name: &'static str,
    feature: Arc<Feature>,
    modifiers: Vec<Modifier>,
}

/// `ConfiguredFeature`.
pub enum Feature {
    NoOp,
    Tree(Box<tree::Tree>),
    FallenTree(Box<tree::FallenTree>),
    Ore(ore::Ore),
    ScatteredOre(ore::Ore),
    Spring(ground::Spring),
    Lake {
        fluid: StateP,
        barrier: StateP,
    },
    Disk(ground::Disk),
    RandomPatch {
        tries: i32,
        xz: i32,
        y: i32,
        feature: Arc<Placed>,
    },
    SimpleBlock {
        state: StateP,
        schedule: bool,
    },
    BlockColumn(ground::Column),
    BlockPile(StateP),
    BlockBlob(u16),
    BlueIce,
    IceSpike,
    Iceberg(u16),
    FreezeTopLayer,
    MonsterRoom,
    VegetationPatch(Box<cave::VegetationPatch>),
    Geode(Box<cave::Geode>),
    DripstoneCluster(Box<cave::DripstoneCluster>),
    LargeDripstone(Box<cave::LargeDripstone>),
    PointedDripstone([f32; 4]),
    HugeMushroom(Box<ground::HugeMushroom>),
    Bamboo(f32),
    Kelp,
    Seagrass(f32),
    SeaPickle(IntP),
    Coral(ocean::CoralKind),
    Vines,
    UnderwaterMagma {
        range: i32,
        radius: i32,
        chance: f32,
    },
    RootSystem(Box<cave::RootSystem>),
    Glowstone,
    BasaltColumns {
        reach: IntP,
        height: IntP,
    },
    BasaltPillar,
    Delta {
        contents: u16,
        rim: u16,
        size: IntP,
        rim_size: IntP,
    },
    ReplaceBlobs {
        target: u16,
        state: u16,
        radius: IntP,
    },
    NetherVegetation {
        state: StateP,
        width: i32,
        height: i32,
    },
    HugeFungus(Box<nether::HugeFungus>),
    WeepingVines,
    TwistingVines {
        width: i32,
        height: i32,
        max: i32,
    },
    ChorusPlant,
    EndSpike {
        invulnerable: bool,
    },
    EndIsland,
    EndPlatform,
    EndGateway {
        exit: Option<BlockPos>,
        exact: bool,
    },
    DesertWell,
    Fossil(Box<ground::Fossil>),
    MultifaceGrowth(Box<cave::MultifaceGrowth>),
    SculkPatch(sculk::SculkPatch),
    RandomSelector {
        features: Vec<(f32, Arc<Placed>)>,
        default: Arc<Placed>,
    },
    SimpleRandom(Vec<Arc<Placed>>),
    RandomBoolean(Arc<Placed>, Arc<Placed>),
    BonusChest,
    VoidStartPlatform,
}

/// Feature registry of one generation height range.
pub struct Registry {
    min_y: i32,
    height: i32,
    configured: RwLock<FxHashMap<&'static str, Arc<Feature>>>,
    placed: RwLock<FxHashMap<&'static str, Arc<Placed>>>,
}

impl Registry {
    /// Registry for a dimension's generator (`WorldGenerationContext` range).
    pub fn of(dim: Dimension) -> &'static Registry {
        static R: OnceLock<[Registry; 2]> = OnceLock::new();
        let r = R.get_or_init(|| {
            [(-64, 384), (0, 128)].map(|(min_y, height)| Registry {
                min_y,
                height,
                configured: RwLock::default(),
                placed: RwLock::default(),
            })
        });
        &r[(dim != Dimension::Overworld) as usize]
    }

    pub fn configured(&self, name: &'static str) -> Arc<Feature> {
        if let Some(f) = self.configured.read().get(name) {
            return f.clone();
        }
        let f = Arc::new(self.parse(data::require(&format!(
            "worldgen/configured_feature/{name}"
        ))));
        self.configured.write().insert(name, f.clone());
        f
    }

    pub fn placed(&self, name: &'static str) -> Arc<Placed> {
        if let Some(f) = self.placed.read().get(name) {
            return f.clone();
        }
        let f = Arc::new(self.parse_placed(
            name,
            data::require(&format!("worldgen/placed_feature/{name}")),
        ));
        self.placed.write().insert(name, f.clone());
        f
    }

    fn placed_ref(&self, v: &'static Value) -> Arc<Placed> {
        match v.as_str() {
            Some(s) => self.placed(strip(s)),
            None => Arc::new(self.parse_placed("", v)),
        }
    }

    fn feature_ref(&self, v: &'static Value) -> Arc<Feature> {
        match v.as_str() {
            Some(s) => self.configured(strip(s)),
            None => Arc::new(self.parse(v)),
        }
    }

    fn parse_placed(&self, name: &'static str, v: &'static Value) -> Placed {
        let map = |v: &Value| HeightmapKind::parse(v["heightmap"].as_str().unwrap());
        let modifiers = v["placement"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| match strip(m["type"].as_str().unwrap()) {
                "count" => Modifier::Count(IntP::parse(&m["count"])),
                "noise_based_count" => Modifier::NoiseCount {
                    ratio: i32_of(&m["noise_to_count_ratio"]),
                    factor: f64_of(&m["noise_factor"]),
                    offset: f64_of(&m["noise_offset"]),
                },
                "noise_threshold_count" => Modifier::NoiseThreshold {
                    level: f64_of(&m["noise_level"]),
                    below: i32_of(&m["below_noise"]),
                    above: i32_of(&m["above_noise"]),
                },
                "count_on_every_layer" => Modifier::EveryLayer(IntP::parse(&m["count"])),
                "in_square" => Modifier::InSquare,
                "rarity_filter" => Modifier::Rarity(i32_of(&m["chance"])),
                "height_range" => {
                    Modifier::Height(HeightP::parse(&m["height"], self.min_y, self.height))
                }
                "heightmap" => Modifier::Heightmap(map(m)),
                "random_offset" => {
                    Modifier::Offset(IntP::parse(&m["xz_spread"]), IntP::parse(&m["y_spread"]))
                }
                "biome" => Modifier::Biome,
                "block_predicate_filter" => Modifier::Predicate(Predicate::parse(&m["predicate"])),
                "surface_water_depth_filter" => Modifier::WaterDepth(i32_of(&m["max_water_depth"])),
                "surface_relative_threshold_filter" => Modifier::SurfaceRelative {
                    map: map(m),
                    min: m["min_inclusive"].as_i64().unwrap_or(i32::MIN as i64),
                    max: m["max_inclusive"].as_i64().unwrap_or(i32::MAX as i64),
                },
                "environment_scan" => Modifier::Scan {
                    dir: Dir::from_name(m["direction_of_search"].as_str().unwrap()).unwrap(),
                    target: Predicate::parse(&m["target_condition"]),
                    allowed: m
                        .get("allowed_search_condition")
                        .map_or(Predicate::True, Predicate::parse),
                    steps: i32_of(&m["max_steps"]),
                },
                "fixed_placement" => Modifier::Fixed(
                    m["positions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|p| BlockPos::new(i32_of(&p[0]), i32_of(&p[1]), i32_of(&p[2])))
                        .collect(),
                ),
                t => panic!("unknown placement modifier {t}"),
            })
            .collect();
        Placed {
            name,
            feature: self.feature_ref(&v["feature"]),
            modifiers,
        }
    }

    fn parse(&self, v: &'static Value) -> Feature {
        let c = &v["config"];
        let st = |k: &str| data::block_state(&c[k]);
        match strip(v["type"].as_str().unwrap()) {
            "no_op" => Feature::NoOp,
            "tree" => Feature::Tree(Box::new(tree::Tree::parse(c))),
            "fallen_tree" => Feature::FallenTree(Box::new(tree::FallenTree::parse(c))),
            "ore" => Feature::Ore(ore::Ore::parse(c)),
            "scattered_ore" => Feature::ScatteredOre(ore::Ore::parse(c)),
            "spring_feature" => Feature::Spring(ground::Spring::parse(c)),
            "lake" => Feature::Lake {
                fluid: StateP::parse(&c["fluid"]),
                barrier: StateP::parse(&c["barrier"]),
            },
            "disk" => Feature::Disk(ground::Disk::parse(c)),
            "random_patch" | "flower" | "no_bonemeal_flower" => Feature::RandomPatch {
                tries: c["tries"].as_i64().unwrap_or(128) as i32,
                xz: c["xz_spread"].as_i64().unwrap_or(7) as i32,
                y: c["y_spread"].as_i64().unwrap_or(3) as i32,
                feature: self.placed_ref(&c["feature"]),
            },
            "simple_block" => Feature::SimpleBlock {
                state: StateP::parse(&c["to_place"]),
                schedule: c["schedule_tick"] == true,
            },
            "block_column" => Feature::BlockColumn(ground::Column::parse(c)),
            "block_pile" => Feature::BlockPile(StateP::parse(&c["state_provider"])),
            "forest_rock" => Feature::BlockBlob(st("state")),
            "blue_ice" => Feature::BlueIce,
            "ice_spike" => Feature::IceSpike,
            "iceberg" => Feature::Iceberg(st("state")),
            "freeze_top_layer" => Feature::FreezeTopLayer,
            "monster_room" => Feature::MonsterRoom,
            t @ ("vegetation_patch" | "waterlogged_vegetation_patch") => {
                let f = self.placed_ref(&c["vegetation_feature"]);
                Feature::VegetationPatch(Box::new(cave::VegetationPatch::parse(
                    c,
                    f,
                    t != "vegetation_patch",
                )))
            }
            "geode" => Feature::Geode(Box::new(cave::Geode::parse(c))),
            "dripstone_cluster" => {
                Feature::DripstoneCluster(Box::new(cave::DripstoneCluster::parse(c)))
            }
            "large_dripstone" => Feature::LargeDripstone(Box::new(cave::LargeDripstone::parse(c))),
            "pointed_dripstone" => Feature::PointedDripstone(
                [
                    "chance_of_taller_dripstone",
                    "chance_of_directional_spread",
                    "chance_of_spread_radius2",
                    "chance_of_spread_radius3",
                ]
                .map(|k| f32_of(&c[k])),
            ),
            t @ ("huge_red_mushroom" | "huge_brown_mushroom") => Feature::HugeMushroom(Box::new(
                ground::HugeMushroom::parse(c, t == "huge_red_mushroom"),
            )),
            "bamboo" => Feature::Bamboo(f32_of(&c["probability"])),
            "kelp" => Feature::Kelp,
            "seagrass" => Feature::Seagrass(f32_of(&c["probability"])),
            "sea_pickle" => Feature::SeaPickle(IntP::parse(&c["count"])),
            "coral_tree" => Feature::Coral(ocean::CoralKind::Tree),
            "coral_claw" => Feature::Coral(ocean::CoralKind::Claw),
            "coral_mushroom" => Feature::Coral(ocean::CoralKind::Mushroom),
            "vines" => Feature::Vines,
            "underwater_magma" => Feature::UnderwaterMagma {
                range: i32_of(&c["floor_search_range"]),
                radius: i32_of(&c["placement_radius_around_floor"]),
                chance: f32_of(&c["placement_probability_per_valid_position"]),
            },
            "root_system" => Feature::RootSystem(Box::new(cave::RootSystem::parse(
                c,
                self.placed_ref(&c["feature"]),
            ))),
            "glowstone_blob" => Feature::Glowstone,
            "basalt_columns" => Feature::BasaltColumns {
                reach: IntP::parse(&c["reach"]),
                height: IntP::parse(&c["height"]),
            },
            "basalt_pillar" => Feature::BasaltPillar,
            "delta_feature" => Feature::Delta {
                contents: st("contents"),
                rim: st("rim"),
                size: IntP::parse(&c["size"]),
                rim_size: IntP::parse(&c["rim_size"]),
            },
            "netherrack_replace_blobs" => Feature::ReplaceBlobs {
                target: st("target"),
                state: st("state"),
                radius: IntP::parse(&c["radius"]),
            },
            "nether_forest_vegetation" => Feature::NetherVegetation {
                state: StateP::parse(&c["state_provider"]),
                width: i32_of(&c["spread_width"]),
                height: i32_of(&c["spread_height"]),
            },
            "huge_fungus" => Feature::HugeFungus(Box::new(nether::HugeFungus::parse(c))),
            "weeping_vines" => Feature::WeepingVines,
            "twisting_vines" => Feature::TwistingVines {
                width: i32_of(&c["spread_width"]),
                height: i32_of(&c["spread_height"]),
                max: i32_of(&c["max_height"]),
            },
            "chorus_plant" => Feature::ChorusPlant,
            "end_spike" => Feature::EndSpike {
                invulnerable: c["crystal_invulnerable"] == true,
            },
            "end_island" => Feature::EndIsland,
            "end_platform" => Feature::EndPlatform,
            "end_gateway" => Feature::EndGateway {
                exit: c["exit"]
                    .as_array()
                    .map(|a| BlockPos::new(i32_of(&a[0]), i32_of(&a[1]), i32_of(&a[2]))),
                exact: c["exact"] == true,
            },
            "desert_well" => Feature::DesertWell,
            "fossil" => Feature::Fossil(Box::new(ground::Fossil::parse(c))),
            "multiface_growth" => {
                Feature::MultifaceGrowth(Box::new(cave::MultifaceGrowth::parse(c)))
            }
            "sculk_patch" => Feature::SculkPatch(sculk::SculkPatch::parse(c)),
            "random_selector" => Feature::RandomSelector {
                features: c["features"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| (f32_of(&e["chance"]), self.placed_ref(&e["feature"])))
                    .collect(),
                default: self.placed_ref(&c["default"]),
            },
            "simple_random_selector" => Feature::SimpleRandom(match &c["features"] {
                Value::Array(a) => a.iter().map(|e| self.placed_ref(e)).collect(),
                v => data::holder_set("worldgen/placed_feature", v)
                    .into_iter()
                    .map(|n| self.placed(n))
                    .collect(),
            }),
            "random_boolean_selector" => Feature::RandomBoolean(
                self.placed_ref(&c["feature_true"]),
                self.placed_ref(&c["feature_false"]),
            ),
            "bonus_chest" => Feature::BonusChest,
            "void_start_platform" => Feature::VoidStartPlatform,
            t => panic!("unknown feature {t}"),
        }
    }
}

impl Placed {
    /// `placeWithBiomeCheck` when `check` is the top-level feature name, else `place`.
    pub fn place(
        &self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        p: BlockPos,
        check: Option<&str>,
    ) -> bool {
        self.run(l, r, p, 0, check)
    }

    /// Streams are lazy: every position runs through all remaining modifiers (and the feature)
    /// before the next one is produced.
    fn run(
        &self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        p: BlockPos,
        at: usize,
        check: Option<&str>,
    ) -> bool {
        let Some(m) = self.modifiers.get(at) else {
            return self.feature.place(l, r, p);
        };
        let next = at + 1;
        let repeat = |l: &mut dyn WorldGenLevel, r: Rand, n: i32| {
            let mut any = false;
            for _ in 0..n {
                any |= self.run(l, r, p, next, check);
            }
            any
        };
        let q = match m {
            Modifier::Count(c) => {
                let n = c.sample(r);
                return repeat(l, r, n);
            }
            Modifier::NoiseCount {
                ratio,
                factor,
                offset,
            } => {
                let v = biome::biome_info_noise(p.x as f64 / factor, p.z as f64 / factor);
                return repeat(l, r, ((v + offset) * *ratio as f64).ceil() as i32);
            }
            Modifier::NoiseThreshold {
                level,
                below,
                above,
            } => {
                let v = biome::biome_info_noise(p.x as f64 / 200.0, p.z as f64 / 200.0);
                return repeat(l, r, if v < *level { *below } else { *above });
            }
            Modifier::EveryLayer(c) => {
                let mut found = Vec::new();
                let mut layer = 0;
                loop {
                    let mut any = false;
                    let mut i = 0;
                    while i < c.sample(r) {
                        let x = r.next_int(16) + p.x;
                        let z = r.next_int(16) + p.z;
                        let top = l.height(HeightmapKind::MotionBlocking, x, z);
                        if let Some(y) = ground_layer(l, x, top, z, layer) {
                            found.push(BlockPos::new(x, y, z));
                            any = true;
                        }
                        i += 1;
                    }
                    layer += 1;
                    if !any {
                        break;
                    }
                }
                let mut any = false;
                for q in found {
                    any |= self.run(l, r, q, next, check);
                }
                return any;
            }
            Modifier::InSquare => {
                let x = r.next_int(16) + p.x;
                BlockPos::new(x, p.y, r.next_int(16) + p.z)
            }
            Modifier::Rarity(c) => {
                if r.next_f32() >= 1.0 / *c as f32 {
                    return false;
                }
                p
            }
            Modifier::Height(h) => BlockPos::new(p.x, h.sample(r), p.z),
            Modifier::Heightmap(k) => {
                let h = l.height(*k, p.x, p.z);
                if h <= l.min_y() {
                    return false;
                }
                BlockPos::new(p.x, h, p.z)
            }
            Modifier::Offset(xz, y) => {
                let dx = xz.sample(r);
                let dy = y.sample(r);
                off(p, dx, dy, xz.sample(r))
            }
            Modifier::Biome => {
                let b = l.biome(p);
                let ok =
                    check.is_some_and(|n| biome::info(b).features.iter().any(|s| s.contains(&n)));
                if !ok {
                    return false;
                }
                p
            }
            Modifier::Predicate(t) => {
                if !t.test(l, p) {
                    return false;
                }
                p
            }
            Modifier::WaterDepth(d) => {
                let floor = l.height(HeightmapKind::OceanFloor, p.x, p.z);
                if l.height(HeightmapKind::WorldSurface, p.x, p.z) - floor > *d {
                    return false;
                }
                p
            }
            Modifier::SurfaceRelative { map, min, max } => {
                let h = l.height(*map, p.x, p.z) as i64;
                if !(h + min <= p.y as i64 && p.y as i64 <= h + max) {
                    return false;
                }
                p
            }
            Modifier::Scan {
                dir,
                target,
                allowed,
                steps,
            } => {
                let mut q = p;
                if !allowed.test(l, q) {
                    return false;
                }
                let mut found = false;
                for _ in 0..*steps {
                    if target.test(l, q) {
                        found = true;
                        break;
                    }
                    q = rel(q, *dir);
                    if !(l.min_y()..=l.max_y()).contains(&q.y) {
                        return false;
                    }
                    if !allowed.test(l, q) {
                        break;
                    }
                }
                if !found && !target.test(l, q) {
                    return false;
                }
                q
            }
            Modifier::Fixed(list) => {
                let mut any = false;
                for q in list {
                    if q.x >> 4 == p.x >> 4 && q.z >> 4 == p.z >> 4 {
                        any |= self.run(l, r, *q, next, check);
                    }
                }
                return any;
            }
        };
        self.run(l, r, q, next, check)
    }
}

/// `CountOnEveryLayerPlacement.findOnGroundYPosition`.
fn ground_layer(l: &dyn WorldGenLevel, x: i32, y: i32, z: i32, count: i32) -> Option<i32> {
    let open = |s: u16| blocks::is_air(s) || matches!(crate::vredstone::bname(s), "water" | "lava");
    let mut i = 0;
    let mut st = l.get_block(BlockPos::new(x, y, z));
    for yy in (l.min_y() + 1..=y).rev() {
        let below = l.get_block(BlockPos::new(x, yy - 1, z));
        if !open(below) && open(st) && crate::vredstone::bname(below) != "bedrock" {
            if i == count {
                return Some(yy);
            }
            i += 1;
        }
        st = below;
    }
    None
}

impl Feature {
    /// `ConfiguredFeature.place`.
    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        if !l.can_write(p) {
            return false;
        }
        match self {
            Feature::NoOp => true,
            Feature::Tree(t) => t.place(l, r, p),
            Feature::FallenTree(t) => t.place(l, r, p),
            Feature::Ore(o) => o.place(l, r, p),
            Feature::ScatteredOre(o) => o.place_scattered(l, r, p),
            Feature::Spring(s) => s.place(l, p),
            Feature::Lake { fluid, barrier } => ground::lake(l, r, p, fluid, barrier),
            Feature::Disk(d) => d.place(l, r, p),
            Feature::RandomPatch {
                tries,
                xz,
                y,
                feature,
            } => {
                let mut n = 0;
                for _ in 0..*tries {
                    let dx = r.next_int(xz + 1) - r.next_int(xz + 1);
                    let dy = r.next_int(y + 1) - r.next_int(y + 1);
                    let dz = r.next_int(xz + 1) - r.next_int(xz + 1);
                    if feature.place(l, r, off(p, dx, dy, dz), None) {
                        n += 1;
                    }
                }
                n > 0
            }
            Feature::SimpleBlock { state, schedule } => {
                ground::simple_block(l, r, p, state, *schedule)
            }
            Feature::BlockColumn(c) => c.place(l, r, p),
            Feature::BlockPile(s) => ground::block_pile(l, r, p, s),
            Feature::BlockBlob(s) => ground::block_blob(l, r, p, *s),
            Feature::BlueIce => ocean::blue_ice(l, r, p),
            Feature::IceSpike => ocean::ice_spike(l, r, p),
            Feature::Iceberg(s) => ocean::iceberg(l, r, p, *s),
            Feature::FreezeTopLayer => ground::freeze_top_layer(l, p),
            Feature::MonsterRoom => cave::monster_room(l, r, p),
            Feature::VegetationPatch(v) => v.place(l, r, p),
            Feature::Geode(g) => g.place(l, r, p),
            Feature::DripstoneCluster(d) => d.place(l, r, p),
            Feature::LargeDripstone(d) => d.place(l, r, p),
            Feature::PointedDripstone(c) => cave::pointed_dripstone(l, r, p, c),
            Feature::HugeMushroom(m) => m.place(l, r, p),
            Feature::Bamboo(c) => ground::bamboo(l, r, p, *c),
            Feature::Kelp => ocean::kelp(l, r, p),
            Feature::Seagrass(c) => ocean::seagrass(l, r, p, *c),
            Feature::SeaPickle(c) => ocean::sea_pickle(l, r, p, c),
            Feature::Coral(k) => ocean::coral(l, r, p, *k),
            Feature::Vines => ground::vines(l, p),
            Feature::UnderwaterMagma {
                range,
                radius,
                chance,
            } => ocean::underwater_magma(l, r, p, *range, *radius, *chance),
            Feature::RootSystem(s) => s.place(l, r, p),
            Feature::Glowstone => nether::glowstone(l, r, p),
            Feature::BasaltColumns { reach, height } => {
                nether::basalt_columns(l, r, p, reach, height)
            }
            Feature::BasaltPillar => nether::basalt_pillar(l, r, p),
            Feature::Delta {
                contents,
                rim,
                size,
                rim_size,
            } => nether::delta(l, r, p, *contents, *rim, size, rim_size),
            Feature::ReplaceBlobs {
                target,
                state,
                radius,
            } => nether::replace_blobs(l, r, p, *target, *state, radius),
            Feature::NetherVegetation {
                state,
                width,
                height,
            } => nether::vegetation(l, r, p, state, *width, *height),
            Feature::HugeFungus(f) => f.place(l, r, p),
            Feature::WeepingVines => nether::weeping_vines(l, r, p),
            Feature::TwistingVines { width, height, max } => {
                nether::twisting_vines(l, r, p, *width, *height, *max)
            }
            Feature::ChorusPlant => end::chorus_plant(l, r, p),
            Feature::EndSpike { invulnerable } => end::spikes(l, r, p, *invulnerable),
            Feature::EndIsland => end::island(l, r, p),
            Feature::EndPlatform => end::platform(l, p),
            Feature::EndGateway { exit, exact } => end::gateway(l, p, *exit, *exact),
            Feature::DesertWell => ground::desert_well(l, r, p),
            Feature::Fossil(f) => f.place(l, r, p),
            Feature::MultifaceGrowth(m) => m.place(l, r, p),
            Feature::SculkPatch(s) => s.place(l, r, p),
            Feature::RandomSelector { features, default } => {
                for (c, f) in features {
                    if r.next_f32() < *c {
                        return f.place(l, r, p, None);
                    }
                }
                default.place(l, r, p, None)
            }
            Feature::SimpleRandom(v) => v[r.next_int(v.len() as i32) as usize].place(l, r, p, None),
            Feature::RandomBoolean(a, b) => if r.next_bool() { a } else { b }.place(l, r, p, None),
            Feature::BonusChest => ground::bonus_chest(l, r, p),
            Feature::VoidStartPlatform => end::void_start_platform(l, p),
        }
    }
}

/// `Feature.markAboveForPostProcessing`.
pub(crate) fn mark_above(l: &mut dyn WorldGenLevel, p: BlockPos) {
    for i in 1..=2 {
        let q = off(p, 0, i, 0);
        if blocks::is_air(l.get_block(q)) {
            return;
        }
        l.mark_post_process(q);
    }
}

#[inline]
pub(crate) fn st(name: &str) -> u16 {
    atomic_data::default_state_by_name(name).unwrap_or(0)
}

#[inline]
pub(crate) fn solid(s: u16) -> bool {
    state_bits::legacy_solid(s)
}

#[inline]
pub(crate) fn is_water(s: u16) -> bool {
    crate::vredstone::bname(s) == "water"
}

/// `StepFeatureData` per decoration step: placed feature names in global index order
/// (`FeatureSorter.buildFeaturesPerStep`).
pub fn features_per_step(biomes: &[u8]) -> Vec<Vec<&'static str>> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut ids: FxHashMap<&'static str, usize> = FxHashMap::default();
    let mut names: Vec<&'static str> = Vec::new();
    // (step, feature id) -> successors
    let mut graph: BTreeMap<(usize, usize), BTreeSet<(usize, usize)>> = BTreeMap::new();
    let mut steps = 0;
    for b in biomes {
        let f = &biome::info(*b).features;
        steps = steps.max(f.len());
        let mut list = Vec::new();
        for (step, l) in f.iter().enumerate() {
            for n in l {
                let id = *ids.entry(n).or_insert_with(|| {
                    names.push(n);
                    names.len() - 1
                });
                list.push((step, id));
            }
        }
        for (i, e) in list.iter().enumerate() {
            let s = graph.entry(*e).or_default();
            if let Some(n) = list.get(i + 1) {
                s.insert(*n);
            }
        }
    }
    fn dfs(
        g: &BTreeMap<(usize, usize), BTreeSet<(usize, usize)>>,
        done: &mut BTreeSet<(usize, usize)>,
        out: &mut Vec<(usize, usize)>,
        n: (usize, usize),
    ) {
        if !done.insert(n) {
            return;
        }
        for m in &g[&n] {
            dfs(g, done, out, *m);
        }
        out.push(n);
    }
    let mut done = BTreeSet::new();
    let mut out = Vec::new();
    for k in graph.keys() {
        dfs(&graph, &mut done, &mut out, *k);
    }
    out.reverse();
    (0..steps)
        .map(|s| {
            out.iter()
                .filter(|e| e.0 == s)
                .map(|e| names[e.1])
                .collect()
        })
        .collect()
}

//! `PathFinder` and the node evaluators: vanilla's A* over walkable, swimmable and flyable cells.

use atomic_data::{is_instance, state_bits, BlockClass as C};
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::vredstone::tagged;
use atomic_world::{blocks, ChunkPos};
use rustc_hash::FxHashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PathType {
    Blocked,
    Open,
    Walkable,
    WalkableDoor,
    Trapdoor,
    PowderSnow,
    DangerPowderSnow,
    Fence,
    Lava,
    Water,
    WaterBorder,
    Rail,
    UnpassableRail,
    DangerFire,
    DamageFire,
    DangerOther,
    DamageOther,
    DoorOpen,
    DoorWoodClosed,
    DoorIronClosed,
    Breach,
    Leaves,
    StickyHoney,
    Cocoa,
    DamageCautious,
    DangerTrapdoor,
}

pub const PATH_TYPES: usize = 26;
pub type Malus = [f32; PATH_TYPES];

/// `PathType.getMalus`.
pub const DEFAULT_MALUS: Malus = [
    -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, -1.0, -1.0, 8.0, 8.0, 0.0, -1.0, 8.0, 16.0, 8.0, -1.0, 0.0, -1.0, -1.0, 4.0, -1.0,
    8.0, 0.0, 0.0, 0.0,
];

impl PathType {
    fn from_index(i: u8) -> Self {
        use PathType::*;
        const ALL: [PathType; PATH_TYPES] = [
            Blocked, Open, Walkable, WalkableDoor, Trapdoor, PowderSnow, DangerPowderSnow, Fence, Lava, Water, WaterBorder,
            Rail, UnpassableRail, DangerFire, DamageFire, DangerOther, DamageOther, DoorOpen, DoorWoodClosed, DoorIronClosed,
            Breach, Leaves, StickyHoney, Cocoa, DamageCautious, DangerTrapdoor,
        ];
        ALL[i as usize]
    }
}

fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

/// `Block.isShapeFullBlock` of the collision shape.
fn full_collision(st: u16) -> bool {
    atomic_data::collision_boxes(st) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
}

/// `BlockState.isPathfindable(LAND)`.
fn land_pathfindable(st: u16) -> bool {
    let open = || prop(st, "open") == Some("true");
    if is_instance(st, C::DoorBlock) || is_instance(st, C::FenceGateBlock) || is_instance(st, C::TrapDoorBlock) {
        return open();
    }
    let name = atomic_data::block_def_for_state(st).name;
    if name == "powder_snow" || name == "water" {
        return true;
    }
    if name == "snow" {
        return prop(st, "layers").and_then(|v| v.parse::<u8>().ok()).unwrap_or(8) < 5;
    }
    let never = [
        C::AbstractCauldronBlock,
        C::AbstractSkullBlock,
        C::AnvilBlock,
        C::AzaleaBlock,
        C::BambooStalkBlock,
        C::BedBlock,
        C::BellBlock,
        C::BrewingStandBlock,
        C::CactusBlock,
        C::CakeBlock,
        C::CampfireBlock,
        C::CandleCakeBlock,
        C::ChainBlock,
        C::ChestBlock,
        C::ChorusPlantBlock,
        C::CocoaBlock,
        C::ComposterBlock,
        C::ConduitBlock,
        C::CrossCollisionBlock,
        C::DecoratedPotBlock,
        C::DirtPathBlock,
        C::DragonEggBlock,
        C::DriedGhastBlock,
        C::EnchantingTableBlock,
        C::EndPortalFrameBlock,
        C::EnderChestBlock,
        C::FarmBlock,
        C::FlowerPotBlock,
        C::GrindstoneBlock,
        C::HeavyCoreBlock,
        C::HopperBlock,
        C::LanternBlock,
        C::LecternBlock,
        C::LiquidBlock,
        C::MudBlock,
        C::PointedDripstoneBlock,
        C::RespawnAnchorBlock,
        C::RodBlock,
        C::SculkSensorBlock,
        C::SeaPickleBlock,
        C::SlabBlock,
        C::SnifferEggBlock,
        C::SoulSandBlock,
        C::StairBlock,
        C::StonecutterBlock,
        C::WallBlock,
        C::WallHangingSignBlock,
        C::MovingPistonBlock,
        C::PistonBaseBlock,
        C::PistonHeadBlock,
    ];
    !never.iter().any(|c| is_instance(st, *c)) && !full_collision(st)
}

/// `WalkNodeEvaluator.getPathTypeFromState`, tabulated for every block state.
pub fn state_type(st: u16) -> PathType {
    static T: OnceLock<Vec<u8>> = OnceLock::new();
    let t = T.get_or_init(|| (0..atomic_data::NUM_BLOCK_STATES as u16).map(|s| compute_type(s) as u8).collect());
    PathType::from_index(t.get(st as usize).copied().unwrap_or(0))
}

fn compute_type(st: u16) -> PathType {
    if blocks::is_air(st) {
        return PathType::Open;
    }
    let name = atomic_data::block_def_for_state(st).name;
    if tagged(st, "trapdoors") || matches!(name, "lily_pad" | "big_dripleaf") {
        return PathType::Trapdoor;
    }
    match name {
        "powder_snow" => return PathType::PowderSnow,
        "cactus" | "sweet_berry_bush" => return PathType::DamageOther,
        "honey_block" => return PathType::StickyHoney,
        "cocoa" => return PathType::Cocoa,
        "wither_rose" | "pointed_dripstone" => return PathType::DamageCautious,
        _ => {}
    }
    if state_bits::fluid_kind(st) == 2 {
        return PathType::Lava;
    }
    if is_burning(st) {
        return PathType::DamageFire;
    }
    if is_instance(st, C::DoorBlock) {
        return if prop(st, "open") == Some("true") {
            PathType::DoorOpen
        } else if name == "iron_door" {
            PathType::DoorIronClosed
        } else {
            PathType::DoorWoodClosed
        };
    }
    if is_instance(st, C::BaseRailBlock) {
        return PathType::Rail;
    }
    if is_instance(st, C::LeavesBlock) {
        return PathType::Leaves;
    }
    if tagged(st, "fences") || tagged(st, "walls") || is_instance(st, C::FenceGateBlock) && prop(st, "open") != Some("true") {
        return PathType::Fence;
    }
    if !land_pathfindable(st) {
        PathType::Blocked
    } else if state_bits::fluid_kind(st) == 1 {
        PathType::Water
    } else {
        PathType::Open
    }
}

/// `NodeEvaluator.isBurningBlock`.
pub fn is_burning(st: u16) -> bool {
    tagged(st, "fire")
        || matches!(atomic_data::block_def_for_state(st).name, "lava" | "magma_block" | "lava_cauldron")
        || is_instance(st, C::CampfireBlock) && prop(st, "lit") == Some("true")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evaluator {
    Walk,
    Fly,
    Swim { breach: bool },
    Amphibious { shallow: bool },
}

/// What the evaluator needs to know about the mob.
#[derive(Debug, Clone)]
pub struct Walker {
    pub eval: Evaluator,
    pub pos: [f64; 3],
    pub width: f32,
    pub height: f32,
    pub on_ground: bool,
    pub in_water: bool,
    pub step: f32,
    pub can_float: bool,
    pub open_doors: bool,
    pub pass_doors: bool,
    pub over_fences: bool,
    pub max_fall: i32,
    /// Striders walk on lava.
    pub on_lava: bool,
    pub malus: Malus,
    pub rng: u64,
    /// Creakings do not go far from their heart (`HomeNodeEvaluator`).
    pub home: Option<BlockPos>,
}

#[derive(Debug, Clone, Copy)]
struct Node {
    p: [i32; 3],
    heap: i32,
    g: f32,
    h: f32,
    f: f32,
    from: i32,
    closed: bool,
    walked: f32,
    malus: f32,
    ty: PathType,
}

/// One point of a finished path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathNode {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub ty: PathType,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub nodes: Vec<PathNode>,
    pub next: usize,
    pub target: BlockPos,
    pub reached: bool,
}

impl Path {
    pub fn done(&self) -> bool {
        self.next >= self.nodes.len()
    }

    /// `getEntityPosAtNode`.
    pub fn entity_pos(&self, i: usize, width: f32) -> [f64; 3] {
        let n = &self.nodes[i];
        let o = (width + 1.0) as i32 as f64 * 0.5;
        [n.x as f64 + o, n.y as f64, n.z as f64 + o]
    }

    pub fn same(&self, o: &Path) -> bool {
        self.nodes.len() == o.nodes.len() && self.nodes.iter().zip(&o.nodes).all(|(a, b)| (a.x, a.y, a.z) == (b.x, b.y, b.z))
    }
}

fn key(x: i32, y: i32, z: i32) -> i64 {
    (x as i64 & 0x3FF_FFFF) << 38 | (z as i64 & 0x3FF_FFFF) << 12 | (y as i64 & 0xFFF)
}

const HORIZONTAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

pub struct Finder<'a> {
    w: &'a TenantWorld,
    m: &'a Walker,
    nodes: Vec<Node>,
    index: FxHashMap<i64, u32>,
    types: FxHashMap<i64, PathType>,
    heap: Vec<u32>,
    ready: Vec<(ChunkPos, bool)>,
    dims: (i32, i32),
    block: [i32; 3],
}

fn floor(v: f64) -> i32 {
    v.floor() as i32
}

impl<'a> Finder<'a> {
    pub fn new(w: &'a TenantWorld, m: &'a Walker) -> Self {
        Finder {
            w,
            m,
            nodes: Vec::new(),
            index: FxHashMap::default(),
            types: FxHashMap::default(),
            heap: Vec::new(),
            ready: Vec::new(),
            dims: ((m.width + 1.0).floor() as i32, (m.height + 1.0).floor() as i32),
            block: [floor(m.pos[0]), floor(m.pos[1]), floor(m.pos[2])],
        }
    }

    /// Unloaded chunks look like void to a path region.
    fn state(&mut self, x: i32, y: i32, z: i32) -> Option<u16> {
        let c = ChunkPos::from_block(x, z);
        let ok = match self.ready.iter().find(|r| r.0 == c) {
            Some(r) => r.1,
            None => {
                let r = self.w.is_ready(c);
                self.ready.push((c, r));
                r
            }
        };
        ok.then(|| self.w.get_block(BlockPos::new(x, y, z)))
    }

    fn raw(&mut self, x: i32, y: i32, z: i32) -> PathType {
        self.state(x, y, z).map_or(PathType::Blocked, state_type)
    }

    fn malus(&self, t: PathType) -> f32 {
        self.m.malus[t as usize]
    }

    fn node(&mut self, x: i32, y: i32, z: i32) -> usize {
        let nodes = &mut self.nodes;
        *self.index.entry(key(x, y, z)).or_insert_with(|| {
            nodes.push(Node {
                p: [x, y, z],
                heap: -1,
                g: 0.0,
                h: 0.0,
                f: 0.0,
                from: -1,
                closed: false,
                walked: 0.0,
                malus: 0.0,
                ty: PathType::Blocked,
            });
            nodes.len() as u32 - 1
        }) as usize
    }

    fn amphibious(&self) -> bool {
        matches!(self.m.eval, Evaluator::Amphibious { .. })
    }

    /// `getPathTypeStatic`.
    fn ground_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let t = self.raw(x, y, z);
        if t != PathType::Open || y < self.w.dimension.min_y() + 1 {
            return t;
        }
        match self.raw(x, y - 1, z) {
            PathType::Open | PathType::Water | PathType::Lava | PathType::Walkable => PathType::Open,
            PathType::DamageFire => PathType::DamageFire,
            PathType::DamageOther => PathType::DamageOther,
            PathType::StickyHoney => PathType::StickyHoney,
            PathType::PowderSnow => PathType::DangerPowderSnow,
            PathType::DamageCautious => PathType::DamageCautious,
            PathType::Trapdoor => PathType::DangerTrapdoor,
            _ => self.check_neighbours(x, y, z, PathType::Walkable),
        }
    }

    fn check_neighbours(&mut self, x: i32, y: i32, z: i32, t: PathType) -> PathType {
        for i in -1..=1 {
            for j in -1..=1 {
                for k in -1..=1 {
                    if i == 0 && k == 0 {
                        continue;
                    }
                    match self.raw(x + i, y + j, z + k) {
                        PathType::DamageOther => return PathType::DangerOther,
                        PathType::DamageFire | PathType::Lava => return PathType::DangerFire,
                        PathType::Water => return PathType::WaterBorder,
                        PathType::DamageCautious => return PathType::DamageCautious,
                        _ => {}
                    }
                }
            }
        }
        t
    }

    /// `getPathType(context, x, y, z)` of the evaluator.
    fn block_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        if let Some(h) = self.m.home {
            let d2 = |x: i32, y: i32, z: i32| ((x - h.x) as i64).pow(2) + ((y - h.y) as i64).pow(2) + ((z - h.z) as i64).pow(2);
            let d = d2(x, y, z);
            if d > 1024 && d >= d2(self.block[0], self.block[1], self.block[2]) {
                return PathType::Blocked;
            }
        }
        match self.m.eval {
            Evaluator::Walk | Evaluator::Swim { .. } => self.ground_type(x, y, z),
            Evaluator::Amphibious { .. } => {
                if self.raw(x, y, z) != PathType::Water {
                    return self.ground_type(x, y, z);
                }
                let around = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
                if around.iter().any(|d| self.raw(x + d.0, y + d.1, z + d.2) == PathType::Blocked) {
                    PathType::WaterBorder
                } else {
                    PathType::Water
                }
            }
            Evaluator::Fly => {
                let mut t = self.raw(x, y, z);
                if t == PathType::Open && y >= self.w.dimension.min_y() + 1 {
                    t = match self.raw(x, y - 1, z) {
                        PathType::DamageFire | PathType::Lava => PathType::DamageFire,
                        PathType::DamageOther => PathType::DamageOther,
                        PathType::Cocoa => PathType::Cocoa,
                        PathType::Fence if [x, y - 1, z] != self.block => PathType::Fence,
                        PathType::Fence => t,
                        PathType::Walkable | PathType::Open | PathType::Water => PathType::Open,
                        _ => PathType::Walkable,
                    };
                }
                if matches!(t, PathType::Walkable | PathType::Open) {
                    t = self.check_neighbours(x, y, z, t);
                }
                t
            }
        }
    }

    /// `getPathTypeOfMob`, cached.
    fn mob_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        if let Some(t) = self.types.get(&key(x, y, z)) {
            return *t;
        }
        let t = self.mob_type_uncached(x, y, z);
        self.types.insert(key(x, y, z), t);
        t
    }

    fn mob_type_uncached(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let (w, h) = self.dims;
        let mut seen = 0u32;
        for i in 0..w {
            for j in 0..h {
                for k in 0..w {
                    let mut t = self.block_type(x + i, y + j, z + k);
                    if t == PathType::DoorWoodClosed && self.m.open_doors && self.m.pass_doors {
                        t = PathType::WalkableDoor;
                    }
                    if t == PathType::DoorOpen && !self.m.pass_doors {
                        t = PathType::Blocked;
                    }
                    if t == PathType::Rail {
                        let b = self.block;
                        if self.block_type(b[0], b[1], b[2]) != PathType::Rail
                            && self.block_type(b[0], b[1] - 1, b[2]) != PathType::Rail
                        {
                            t = PathType::UnpassableRail;
                        }
                    }
                    seen |= 1 << t as u32;
                }
            }
        }
        for t in [PathType::Fence, PathType::UnpassableRail] {
            if seen >> t as u32 & 1 != 0 {
                return t;
            }
        }
        let mut best = PathType::Blocked;
        for i in 0..PATH_TYPES as u8 {
            if seen >> i & 1 == 0 {
                continue;
            }
            let t = PathType::from_index(i);
            if self.malus(t) < 0.0 {
                return t;
            }
            if self.malus(t) >= self.malus(best) {
                best = t;
            }
        }
        if w <= 1 && best != PathType::Open && self.malus(best) == 0.0 && self.block_type(x, y, z) == PathType::Open {
            return PathType::Open;
        }
        best
    }

    /// `SwimNodeEvaluator.getPathTypeOfMob`.
    fn swim_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        if let Some(t) = self.types.get(&key(x, y, z)) {
            return *t;
        }
        let (w, h) = self.dims;
        let mut t = PathType::Water;
        'scan: for i in 0..w {
            for j in 0..h {
                for k in 0..w {
                    let st = self.state(x + i, y + j, z + k).unwrap_or(blocks::AIR);
                    if state_bits::fluid_kind(st) != 1 {
                        // Air is not pathfindable for WATER, so vanilla never reports a breach.
                        t = PathType::Blocked;
                        break 'scan;
                    }
                }
            }
        }
        self.types.insert(key(x, y, z), t);
        t
    }

    fn floor_level(&mut self, x: i32, y: i32, z: i32) -> f64 {
        if (self.m.can_float || self.amphibious()) && self.state(x, y, z).is_some_and(|s| state_bits::fluid_kind(s) == 1) {
            return y as f64 + 0.5;
        }
        let st = self.state(x, y - 1, z).unwrap_or(blocks::AIR);
        (y - 1) as f64 + atomic_data::collision_boxes(st).iter().map(|b| b[4]).fold(0.0, f64::max)
    }

    fn collides(&self, b: &Aabb) -> bool {
        !block_collisions(self.w, b).is_empty()
    }

    fn mob_box(&self) -> Aabb {
        Aabb::of_entity(self.m.pos[0], self.m.pos[1], self.m.pos[2], self.m.width as f64, self.m.height as f64)
    }

    fn start(&mut self) -> usize {
        let m = self.m;
        let [bx, mut y, bz] = self.block;
        let min_y = self.w.dimension.min_y();
        match m.eval {
            Evaluator::Swim { .. } => {
                let b = self.mob_box();
                return self.node(floor(b.min[0]), floor(b.min[1] + 0.5), floor(b.min[2]));
            }
            Evaluator::Fly => {
                if m.can_float && m.in_water {
                    while self.state(bx, y, bz).is_some_and(blocks::is_water) {
                        y += 1;
                    }
                } else {
                    y = floor(m.pos[1] + 0.5);
                }
                let t = self.mob_type(bx, y, bz);
                if self.malus(t) < 0.0 {
                    let b = self.mob_box();
                    let size = (b.max[0] - b.min[0] + b.max[1] - b.min[1] + b.max[2] - b.min[2]) / 3.0;
                    let mut tries = Vec::new();
                    if size < 1.0 {
                        let grow = |s: f64| (1.1f32 as f64 - s).max(0.0);
                        let (gx, gy) = (grow(b.max[0] - b.min[0]), grow(b.max[1] - b.min[1]));
                        let mut r = super::Rng(m.rng);
                        for _ in 0..10 {
                            let mut pick = |lo: f64, hi: f64| floor(lo) + r.int(floor(hi) - floor(lo) + 1);
                            let x = pick(b.min[0] - gx, b.max[0] + gx);
                            let yy = pick(b.min[1] - gy, b.max[1] + gy);
                            tries.push([x, yy, pick(b.min[2] - gx, b.max[2] + gx)]);
                        }
                    } else {
                        for (x, z) in [(b.min[0], b.min[2]), (b.min[0], b.max[2]), (b.max[0], b.min[2]), (b.max[0], b.max[2])] {
                            tries.push([floor(x), self.block[1], floor(z)]);
                        }
                    }
                    for p in tries {
                        let t = self.mob_type(p[0], p[1], p[2]);
                        if self.malus(t) >= 0.0 {
                            return self.start_node(p[0], p[1], p[2]);
                        }
                    }
                }
                return self.start_node(bx, y, bz);
            }
            Evaluator::Amphibious { .. } if m.in_water => {
                let b = self.mob_box();
                return self.start_node(floor(b.min[0]), floor(b.min[1] + 0.5), floor(b.min[2]));
            }
            _ => {}
        }
        let is_lava = |s: Option<u16>| s.is_some_and(|s| state_bits::fluid_kind(s) == 2);
        let mut st = self.state(bx, y, bz);
        if m.on_lava && is_lava(st) {
            while is_lava(st) {
                y += 1;
                st = self.state(bx, y, bz);
            }
            y -= 1;
        } else if m.can_float && m.in_water {
            while st.is_some_and(|s| blocks::is_water(s) || state_bits::fluid_kind(s) == 1 && state_bits::fluid_source(s)) {
                y += 1;
                st = self.state(bx, y, bz);
            }
            y -= 1;
        } else if m.on_ground {
            y = floor(m.pos[1] + 0.5);
        } else {
            let mut yy = floor(m.pos[1] + 1.0);
            while yy > min_y {
                y = yy;
                yy -= 1;
                let s = self.state(bx, yy, bz).unwrap_or(blocks::AIR);
                if !blocks::is_air(s) && !land_pathfindable(s) {
                    break;
                }
            }
        }
        if !self.can_start(bx, y, bz) {
            let b = self.mob_box();
            for (x, z) in [(b.min[0], b.min[2]), (b.min[0], b.max[2]), (b.max[0], b.min[2]), (b.max[0], b.max[2])] {
                if self.can_start(floor(x), y, floor(z)) {
                    return self.start_node(floor(x), y, floor(z));
                }
            }
        }
        self.start_node(bx, y, bz)
    }

    fn can_start(&mut self, x: i32, y: i32, z: i32) -> bool {
        let t = self.mob_type(x, y, z);
        t != PathType::Open && self.malus(t) >= 0.0
    }

    fn start_node(&mut self, x: i32, y: i32, z: i32) -> usize {
        let t = self.mob_type(x, y, z);
        let n = self.node(x, y, z);
        self.nodes[n].ty = t;
        self.nodes[n].malus = self.malus(t);
        n
    }

    fn update_node(&mut self, x: i32, y: i32, z: i32, t: PathType, malus: f32) -> usize {
        let n = self.node(x, y, z);
        self.nodes[n].ty = t;
        self.nodes[n].malus = self.nodes[n].malus.max(malus);
        n
    }

    fn blocked_node(&mut self, x: i32, y: i32, z: i32) -> usize {
        let n = self.node(x, y, z);
        self.nodes[n].ty = PathType::Blocked;
        self.nodes[n].malus = -1.0;
        n
    }

    fn partial(t: PathType) -> bool {
        matches!(t, PathType::Fence | PathType::DoorWoodClosed | PathType::DoorIronClosed)
    }

    /// `WalkNodeEvaluator.findAcceptedNode`.
    #[allow(clippy::too_many_arguments)]
    fn accept(&mut self, x: i32, y: i32, z: i32, up: i32, from_floor: f64, dir: (i32, i32), from: PathType) -> Option<usize> {
        let fl = self.floor_level(x, y, z);
        if fl - from_floor > (self.m.step as f64).max(1.125) {
            return None;
        }
        let t = self.mob_type(x, y, z);
        let malus = self.malus(t);
        let mut node = (malus >= 0.0).then(|| self.update_node(x, y, z, t, malus));
        if let Some(n) = node {
            if Self::partial(from) && self.nodes[n].malus >= 0.0 && !self.reachable(n) {
                node = None;
            }
        }
        if t == PathType::Walkable || self.amphibious() && t == PathType::Water {
            return node;
        }
        let bad = node.is_none_or(|n| self.nodes[n].malus < 0.0);
        if bad
            && up > 0
            && (t != PathType::Fence || self.m.over_fences)
            && !matches!(t, PathType::UnpassableRail | PathType::Trapdoor | PathType::PowderSnow)
        {
            self.jump_on(x, y, z, up, from_floor, dir, from)
        } else if !self.amphibious() && t == PathType::Water && !self.m.can_float {
            // tryFindFirstNonWaterBelow
            let mut yy = y - 1;
            while yy > self.w.dimension.min_y() {
                let t = self.mob_type(x, yy, z);
                if t != PathType::Water {
                    return node;
                }
                node = Some(self.update_node(x, yy, z, t, self.malus(t)));
                yy -= 1;
            }
            node
        } else if t == PathType::Open {
            // tryFindFirstGroundNodeBelow
            for yy in (self.w.dimension.min_y()..y).rev() {
                if y - yy > self.m.max_fall {
                    return Some(self.blocked_node(x, yy, z));
                }
                let t = self.mob_type(x, yy, z);
                if t != PathType::Open {
                    let malus = self.malus(t);
                    return Some(if malus >= 0.0 { self.update_node(x, yy, z, t, malus) } else { self.blocked_node(x, yy, z) });
                }
            }
            Some(self.blocked_node(x, y, z))
        } else if Self::partial(t) && node.is_none() {
            let n = self.node(x, y, z);
            self.nodes[n].closed = true;
            self.nodes[n].ty = t;
            self.nodes[n].malus = DEFAULT_MALUS[t as usize];
            Some(n)
        } else {
            node
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn jump_on(&mut self, x: i32, y: i32, z: i32, up: i32, from_floor: f64, dir: (i32, i32), from: PathType) -> Option<usize> {
        let n = self.accept(x, y + 1, z, up - 1, from_floor, dir, from)?;
        if self.m.width >= 1.0 || !matches!(self.nodes[n].ty, PathType::Open | PathType::Walkable) {
            return Some(n);
        }
        let (cx, cz) = ((x - dir.0) as f64 + 0.5, (z - dir.1) as f64 + 0.5);
        let half = self.m.width as f64 / 2.0;
        let p = self.nodes[n].p;
        let b = Aabb {
            min: [cx - half, self.floor_level(floor(cx), y + 1, floor(cz)) + 0.001, cz - half],
            max: [cx + half, self.m.height as f64 + self.floor_level(p[0], p[1], p[2]) - 0.002, cz + half],
        };
        (!self.collides(&b)).then_some(n)
    }

    /// `canReachWithoutCollision`.
    fn reachable(&self, n: usize) -> bool {
        let p = self.nodes[n].p;
        let mut b = self.mob_box();
        let (sx, sy, sz) = (b.max[0] - b.min[0], b.max[1] - b.min[1], b.max[2] - b.min[2]);
        let v = [
            p[0] as f64 - self.m.pos[0] + sx / 2.0,
            p[1] as f64 - self.m.pos[1] + sy / 2.0,
            p[2] as f64 - self.m.pos[2] + sz / 2.0,
        ];
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let steps = (len / ((sx + sy + sz) / 3.0)).ceil() as i32;
        let f = 1.0 / steps as f32 as f64;
        for _ in 0..steps {
            b = b.moved([v[0] * f, v[1] * f, v[2] * f]);
            if self.collides(&b) {
                return false;
            }
        }
        true
    }

    fn valid_neighbour(&self, n: Option<usize>, from: usize) -> bool {
        n.is_some_and(|n| !self.nodes[n].closed && (self.nodes[n].malus >= 0.0 || self.nodes[from].malus < 0.0))
    }

    fn walk_neighbours(&mut self, from: usize, out: &mut Vec<usize>) {
        let p = self.nodes[from].p;
        let above = self.mob_type(p[0], p[1] + 1, p[2]);
        let here = self.mob_type(p[0], p[1], p[2]);
        let up = if self.malus(above) >= 0.0 && here != PathType::StickyHoney { self.m.step.max(1.0).floor() as i32 } else { 0 };
        let fl = self.floor_level(p[0], p[1], p[2]);
        let mut side = [None; 4];
        for (i, d) in HORIZONTAL.into_iter().enumerate() {
            side[i] = self.accept(p[0] + d.0, p[1], p[2] + d.1, up, fl, d, here);
            if self.valid_neighbour(side[i], from) {
                out.push(side[i].unwrap());
            }
        }
        for (i, d) in HORIZONTAL.into_iter().enumerate() {
            let cw = HORIZONTAL[(i + 1) % 4];
            let (Some(a), Some(b)) = (side[i], side[(i + 1) % 4]) else { continue };
            let (a, b) = (self.nodes[a], self.nodes[b]);
            if a.p[1] > p[1] || b.p[1] > p[1] || a.ty == PathType::WalkableDoor || b.ty == PathType::WalkableDoor {
                continue;
            }
            let posts = a.ty == PathType::Fence && b.ty == PathType::Fence && self.m.width < 0.5;
            if !((b.p[1] < p[1] || b.malus >= 0.0 || posts) && (a.p[1] < p[1] || a.malus >= 0.0 || posts)) {
                continue;
            }
            if let Some(n) = self.accept(p[0] + d.0 + cw.0, p[1], p[2] + d.1 + cw.1, up, fl, d, here) {
                let c = &self.nodes[n];
                if !c.closed && c.ty != PathType::WalkableDoor && c.malus >= 0.0 {
                    out.push(n);
                }
            }
        }
        if let Evaluator::Amphibious { shallow } = self.m.eval {
            let a = self.accept(p[0], p[1] + 1, p[2], (up - 1).max(0), fl, (0, 0), here);
            let b = self.accept(p[0], p[1] - 1, p[2], up, fl, (0, 0), here);
            let water = |s: &Self, n: Option<usize>| s.valid_neighbour(n, from) && s.nodes[n.unwrap()].ty == PathType::Water;
            if water(self, a) {
                out.push(a.unwrap());
            }
            if water(self, b) && here != PathType::Trapdoor {
                out.push(b.unwrap());
            }
            if shallow {
                for n in out.iter() {
                    if self.nodes[*n].ty == PathType::Water && self.nodes[*n].p[1] < 63 - 10 {
                        self.nodes[*n].malus += 1.0;
                    }
                }
            }
        }
    }

    fn swim_neighbours(&mut self, from: usize, out: &mut Vec<usize>) {
        let Evaluator::Swim { breach } = self.m.eval else { return };
        let p = self.nodes[from].p;
        let accept = |s: &mut Self, x: i32, y: i32, z: i32| -> Option<usize> {
            let t = s.swim_type(x, y, z);
            if !(breach && t == PathType::Breach || t == PathType::Water) || s.malus(t) < 0.0 {
                return None;
            }
            let n = s.update_node(x, y, z, t, s.malus(t));
            if s.state(x, y, z).is_none_or(|st| state_bits::fluid_kind(st) == 0) {
                s.nodes[n].malus += 8.0;
            }
            Some(n)
        };
        let mut side = [None; 4];
        for (dx, dy, dz) in [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)] {
            let n = accept(self, p[0] + dx, p[1] + dy, p[2] + dz);
            if let Some(i) = HORIZONTAL.iter().position(|h| dy == 0 && *h == (dx, dz)) {
                side[i] = n;
            }
            if n.is_some_and(|n| !self.nodes[n].closed) {
                out.push(n.unwrap());
            }
        }
        for (i, d) in HORIZONTAL.into_iter().enumerate() {
            let cw = HORIZONTAL[(i + 1) % 4];
            let ok = |s: &Self, n: Option<usize>| n.is_some_and(|n| s.nodes[n].malus >= 0.0);
            if ok(self, side[i]) && ok(self, side[(i + 1) % 4]) {
                let n = accept(self, p[0] + d.0 + cw.0, p[1], p[2] + d.1 + cw.1);
                if n.is_some_and(|n| !self.nodes[n].closed) {
                    out.push(n.unwrap());
                }
            }
        }
    }

    fn fly_neighbours(&mut self, from: usize, out: &mut Vec<usize>) {
        let p = self.nodes[from].p;
        // In vanilla order; each diagonal needs all straight parts of it to be passable.
        const D: [(i32, i32, i32); 26] = [
            (0, 0, 1), (-1, 0, 0), (1, 0, 0), (0, 0, -1), (0, 1, 0), (0, -1, 0), (0, 1, 1), (-1, 1, 0), (1, 1, 0), (0, 1, -1),
            (0, -1, 1), (-1, -1, 0), (1, -1, 0), (0, -1, -1), (1, 0, -1), (1, 0, 1), (-1, 0, -1), (-1, 0, 1), (1, 1, -1),
            (1, 1, 1), (-1, 1, -1), (-1, 1, 1), (1, -1, -1), (1, -1, 1), (-1, -1, -1), (-1, -1, 1),
        ];
        let mut got = [None; 26];
        for (i, d) in D.iter().enumerate() {
            let (x, y, z) = (p[0] + d.0, p[1] + d.1, p[2] + d.2);
            let t = self.mob_type(x, y, z);
            if self.malus(t) >= 0.0 {
                let n = self.update_node(x, y, z, t, self.malus(t));
                if t == PathType::Walkable {
                    self.nodes[n].malus += 1.0;
                }
                got[i] = Some(n);
            }
            let Some(n) = got[i] else { continue };
            if self.nodes[n].closed {
                continue;
            }
            let has = |a: (i32, i32, i32)| {
                D.iter().position(|e| *e == a).and_then(|k| got[k]).is_some_and(|n| self.nodes[n].malus >= 0.0)
            };
            let parts = [(d.0, 0, 0), (0, d.1, 0), (0, 0, d.2), (d.0, 0, d.2), (d.0, d.1, 0), (0, d.1, d.2)];
            if parts.iter().all(|a| *a == (0, 0, 0) || a == d || has(*a)) {
                out.push(n);
            }
        }
    }

    fn heap_up(&mut self, mut i: usize) {
        let n = self.heap[i];
        let f = self.nodes[n as usize].f;
        while i > 0 {
            let p = (i - 1) >> 1;
            let q = self.heap[p];
            if f >= self.nodes[q as usize].f {
                break;
            }
            self.heap[i] = q;
            self.nodes[q as usize].heap = i as i32;
            i = p;
        }
        self.heap[i] = n;
        self.nodes[n as usize].heap = i as i32;
    }

    fn heap_down(&mut self, mut i: usize) {
        let n = self.heap[i];
        let f = self.nodes[n as usize].f;
        loop {
            let a = 1 + (i << 1);
            if a >= self.heap.len() {
                break;
            }
            let fa = self.nodes[self.heap[a] as usize].f;
            let fb = self.heap.get(a + 1).map_or(f32::INFINITY, |b| self.nodes[*b as usize].f);
            let (c, fc) = if fa < fb { (a, fa) } else { (a + 1, fb) };
            if fc >= f {
                break;
            }
            let q = self.heap[c];
            self.heap[i] = q;
            self.nodes[q as usize].heap = i as i32;
            i = c;
        }
        self.heap[i] = n;
        self.nodes[n as usize].heap = i as i32;
    }

    fn heap_pop(&mut self) -> usize {
        let n = self.heap[0];
        let last = self.heap.pop().unwrap();
        if !self.heap.is_empty() {
            self.heap[0] = last;
            self.heap_down(0);
        }
        self.nodes[n as usize].heap = -1;
        n as usize
    }

    fn dist(a: [i32; 3], b: [i32; 3]) -> f32 {
        let (x, y, z) = ((b[0] - a[0]) as f32, (b[1] - a[1]) as f32, (b[2] - a[2]) as f32);
        (x * x + y * y + z * z).sqrt()
    }

    /// `PathFinder.findPath`; `max_nodes` is the follow range times 16.
    pub fn find(mut self, targets: &[BlockPos], range: f32, accuracy: i32, max_nodes: i32) -> Option<Path> {
        let start = self.start();
        // (cell, position, best heuristic, best node)
        let mut goals: Vec<([i32; 3], BlockPos, f32, usize)> = targets
            .iter()
            .map(|p| {
                let y = if self.amphibious() { floor(p.y as f64 + 0.5) } else { p.y };
                ([p.x, y, p.z], *p, f32::MAX, start)
            })
            .collect();
        fn best_h(nodes: &[Node], n: usize, goals: &mut [([i32; 3], BlockPos, f32, usize)]) -> f32 {
            let mut f = f32::MAX;
            for g in goals {
                let d = Finder::dist(nodes[n].p, g.0);
                if d < g.2 {
                    g.2 = d;
                    g.3 = n;
                }
                f = f.min(d);
            }
            f
        }
        self.nodes[start].h = best_h(&self.nodes, start, &mut goals);
        self.nodes[start].f = self.nodes[start].h;
        self.heap.push(start as u32);
        self.nodes[start].heap = 0;
        let mut visited = 0;
        let mut reached: Vec<usize> = Vec::new();
        let mut near = Vec::with_capacity(32);
        while !self.heap.is_empty() {
            visited += 1;
            if visited >= max_nodes {
                break;
            }
            let n = self.heap_pop();
            self.nodes[n].closed = true;
            let p = self.nodes[n].p;
            for (i, g) in goals.iter().enumerate() {
                if (g.0[0] - p[0]).abs() + (g.0[1] - p[1]).abs() + (g.0[2] - p[2]).abs() <= accuracy {
                    reached.push(i);
                }
            }
            if !reached.is_empty() {
                break;
            }
            if Self::dist(p, self.nodes[start].p) >= range {
                continue;
            }
            near.clear();
            match self.m.eval {
                Evaluator::Walk | Evaluator::Amphibious { .. } => self.walk_neighbours(n, &mut near),
                Evaluator::Swim { .. } => self.swim_neighbours(n, &mut near),
                Evaluator::Fly => self.fly_neighbours(n, &mut near),
            }
            for &q in &near {
                let d = Self::dist(p, self.nodes[q].p);
                let walked = self.nodes[n].walked + d;
                self.nodes[q].walked = walked;
                let g = self.nodes[n].g + d + self.nodes[q].malus;
                let open = self.nodes[q].heap >= 0;
                if walked < range && (!open || g < self.nodes[q].g) {
                    let h = best_h(&self.nodes, q, &mut goals) * 1.5;
                    let node = &mut self.nodes[q];
                    node.from = n as i32;
                    node.g = g;
                    node.h = h;
                    let old = std::mem::replace(&mut node.f, g + h);
                    if open {
                        let i = node.heap as usize;
                        if g + h < old {
                            self.heap_up(i);
                        } else {
                            self.heap_down(i);
                        }
                    } else {
                        self.heap.push(q as u32);
                        let i = self.heap.len() - 1;
                        self.heap_up(i);
                    }
                }
            }
        }
        let ok = !reached.is_empty();
        let list: Vec<usize> = if ok { reached } else { (0..goals.len()).collect() };
        let mut best: Option<(Path, f32)> = None;
        for i in list {
            let (_, target, _, end) = goals[i];
            let mut nodes = Vec::new();
            let mut n = end as i32;
            while n >= 0 {
                let c = &self.nodes[n as usize];
                nodes.push(PathNode { x: c.p[0], y: c.p[1], z: c.p[2], ty: c.ty });
                n = c.from;
            }
            nodes.reverse();
            let e = nodes[nodes.len() - 1];
            let left = ((e.x - target.x).abs() + (e.y - target.y).abs() + (e.z - target.z).abs()) as f32;
            let better = match &best {
                None => true,
                Some((b, _)) if !ok => nodes.len() < b.nodes.len(),
                Some((b, d)) => left < *d || left == *d && nodes.len() < b.nodes.len(),
            };
            if better {
                best = Some((Path { nodes, next: 0, target, reached: ok }, left));
            }
        }
        best.map(|b| b.0)
    }
}

/// `WalkNodeEvaluator.getPathTypeStatic(mob, pos)`.
pub fn static_type(w: &TenantWorld, p: BlockPos) -> PathType {
    let m = Walker {
        eval: Evaluator::Walk,
        pos: [p.x as f64, p.y as f64, p.z as f64],
        width: 0.6,
        height: 1.0,
        on_ground: true,
        in_water: false,
        step: 0.6,
        can_float: false,
        open_doors: false,
        pass_doors: true,
        over_fences: false,
        max_fall: 3,
        on_lava: false,
        malus: DEFAULT_MALUS,
        rng: 0, home: None,
    };
    Finder::new(w, &m).ground_type(p.x, p.y, p.z)
}

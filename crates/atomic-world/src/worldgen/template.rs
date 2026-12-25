//! `StructureTemplate`, structure processors, rotations and mirrors.

use super::data::{self, f32_of, i32_of, strip};
use super::feature::config::{BlockSet, RuleTest};
use super::feature::tree::{Shape, update_shape_at_edge};
use super::level::{HeightmapKind, Rand, WorldGenLevel, manhattan, off, shuffle};
use super::providers::IntP;
use super::random::{LegacyRandom, RandomSource, position_seed};
use crate::blocks;
use crate::vredstone::{Dir, bid, bname, prop, rel, set, setb, tagged};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

static TEMPLATES: &[u8] = include_bytes!("data/structures.bin");
static TRANSFORMS: &[u8] = include_bytes!("data/transforms.bin");

/// `Rotation` in `values()` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Rotation {
    #[default]
    None,
    Cw90,
    Cw180,
    Ccw90,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mirror {
    #[default]
    None,
    LeftRight,
    FrontBack,
}

impl Rotation {
    pub const ALL: [Rotation; 4] = [
        Rotation::None,
        Rotation::Cw90,
        Rotation::Cw180,
        Rotation::Ccw90,
    ];

    pub fn random(r: Rand) -> Self {
        Self::ALL[r.next_int(4) as usize]
    }

    pub fn shuffled(r: Rand) -> [Rotation; 4] {
        let mut v = Self::ALL;
        shuffle(&mut v, r);
        v
    }

    pub fn then(self, o: Rotation) -> Rotation {
        Self::ALL[(self as usize + o as usize) % 4]
    }

    pub fn dir(self, d: Dir) -> Dir {
        match self {
            Rotation::None => d,
            Rotation::Cw90 => d.cw(),
            Rotation::Cw180 if d.axis() != 1 => d.opposite(),
            Rotation::Cw180 => d,
            Rotation::Ccw90 => d.ccw(),
        }
    }

    pub fn state(self, mut s: u16) -> u16 {
        for _ in 0..self as usize {
            s = transform_state(0, s);
        }
        s
    }

    /// `Entity.rotate(rotation)`.
    fn yaw(self, yaw: f32) -> f32 {
        let f = (yaw + 180.0).rem_euclid(360.0) - 180.0;
        match self {
            Rotation::None => f,
            Rotation::Cw90 => f + 90.0,
            Rotation::Cw180 => f + 180.0,
            Rotation::Ccw90 => f + 270.0,
        }
    }
}

impl Mirror {
    pub fn state(self, s: u16) -> u16 {
        match self {
            Mirror::None => s,
            Mirror::LeftRight => transform_state(1, s),
            Mirror::FrontBack => transform_state(2, s),
        }
    }

    pub fn dir(self, d: Dir) -> Dir {
        match self {
            Mirror::FrontBack if d.axis() == 0 => d.opposite(),
            Mirror::LeftRight if d.axis() == 2 => d.opposite(),
            _ => d,
        }
    }

    /// `Mirror.getRotation(facing)`.
    pub fn rotation(self, d: Dir) -> Rotation {
        if self.dir(d) == d {
            Rotation::None
        } else {
            Rotation::Cw180
        }
    }

    fn yaw(self, yaw: f32) -> f32 {
        let f = (yaw + 180.0).rem_euclid(360.0) - 180.0;
        match self {
            Mirror::None => f,
            Mirror::FrontBack => -f,
            Mirror::LeftRight => 180.0 - f,
        }
    }
}

/// Table lookup: 0 rotate clockwise, 1 mirror left/right, 2 mirror front/back.
fn transform_state(kind: usize, s: u16) -> u16 {
    static T: OnceLock<Vec<i16>> = OnceLock::new();
    let t = T.get_or_init(|| {
        data::inflate(TRANSFORMS)
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect()
    });
    let n = t.len() / 3;
    s.wrapping_add_signed(t[kind * n + s as usize])
}

/// `BoundingBox` (inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundingBox {
    pub min: BlockPos,
    pub max: BlockPos,
}

impl BoundingBox {
    pub fn new(x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) -> Self {
        BoundingBox {
            min: BlockPos::new(x0, y0, z0),
            max: BlockPos::new(x1, y1, z1),
        }
    }

    pub fn from_corners(a: BlockPos, b: BlockPos) -> Self {
        Self::new(
            a.x.min(b.x),
            a.y.min(b.y),
            a.z.min(b.z),
            a.x.max(b.x),
            a.y.max(b.y),
            a.z.max(b.z),
        )
    }

    pub fn contains(&self, p: BlockPos) -> bool {
        (self.min.x..=self.max.x).contains(&p.x)
            && (self.min.y..=self.max.y).contains(&p.y)
            && (self.min.z..=self.max.z).contains(&p.z)
    }

    pub fn intersects(&self, o: &BoundingBox) -> bool {
        self.max.x >= o.min.x
            && self.min.x <= o.max.x
            && self.max.z >= o.min.z
            && self.min.z <= o.max.z
            && self.max.y >= o.min.y
            && self.min.y <= o.max.y
    }

    pub fn intersects_xz(&self, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
        self.max.x >= x0 && self.min.x <= x1 && self.max.z >= z0 && self.min.z <= z1
    }

    pub fn moved(&self, x: i32, y: i32, z: i32) -> Self {
        BoundingBox {
            min: off(self.min, x, y, z),
            max: off(self.max, x, y, z),
        }
    }

    pub fn encapsulate(&self, o: &BoundingBox) -> Self {
        Self::new(
            self.min.x.min(o.min.x),
            self.min.y.min(o.min.y),
            self.min.z.min(o.min.z),
            self.max.x.max(o.max.x),
            self.max.y.max(o.max.y),
            self.max.z.max(o.max.z),
        )
    }

    pub fn include(&self, p: BlockPos) -> Self {
        self.encapsulate(&BoundingBox { min: p, max: p })
    }

    pub fn inflated(&self, x: i32, y: i32, z: i32) -> Self {
        BoundingBox {
            min: off(self.min, -x, -y, -z),
            max: off(self.max, x, y, z),
        }
    }

    /// Union of several boxes.
    pub fn union<'a>(it: impl IntoIterator<Item = &'a BoundingBox>) -> Option<BoundingBox> {
        it.into_iter().fold(None, |a, b| {
            Some(a.map_or(*b, |a: BoundingBox| a.encapsulate(b)))
        })
    }

    pub fn span(&self) -> [i32; 3] {
        [
            self.max.x - self.min.x + 1,
            self.max.y - self.min.y + 1,
            self.max.z - self.min.z + 1,
        ]
    }

    /// `getCenter`.
    pub fn center(&self) -> BlockPos {
        let s = self.span();
        off(self.min, s[0] / 2, s[1] / 2, s[2] / 2)
    }

    pub fn corners(&self) -> [BlockPos; 8] {
        let (a, b) = (self.min, self.max);
        std::array::from_fn(|i| {
            BlockPos::new(
                if i & 1 == 0 { b.x } else { a.x },
                if i & 2 == 0 { b.y } else { a.y },
                if i & 4 == 0 { b.z } else { a.z },
            )
        })
    }
}

/// Block entity data of a template block.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockNbt {
    pub id: String,
    /// SNBT; jigsaws use NUL separated fields, structure blocks their metadata string.
    pub body: String,
}

/// `StructureBlockInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockInfo {
    pub pos: BlockPos,
    pub state: u16,
    pub nbt: Option<Arc<BlockNbt>>,
}

struct EntityInfo {
    pos: [f64; 3],
    block: BlockPos,
    id: String,
    nbt: String,
}

/// `JigsawBlockInfo`.
#[derive(Debug, Clone)]
pub struct Jigsaw {
    pub pos: BlockPos,
    pub state: u16,
    pub name: String,
    pub pool: String,
    pub target: String,
    pub rollable: bool,
    pub placement: i32,
    pub selection: i32,
}

impl Jigsaw {
    fn parse(b: &BlockInfo) -> Option<Self> {
        let f: Vec<&str> = b.nbt.as_ref()?.body.split('\0').collect();
        let (front, _) = orientation(b.state);
        Some(Jigsaw {
            pos: b.pos,
            state: b.state,
            name: f[0].into(),
            pool: f[1].into(),
            target: f[2].into(),
            rollable: if f[3].is_empty() {
                front.axis() == 1
            } else {
                f[3] == "rollable"
            },
            placement: f[5].parse().unwrap_or(0),
            selection: f[6].parse().unwrap_or(0),
        })
    }

    pub fn front(&self) -> Dir {
        orientation(self.state).0
    }

    pub fn top(&self) -> Dir {
        orientation(self.state).1
    }

    /// `JigsawBlock.canAttach(this, other)`.
    pub fn can_attach(&self, o: &Jigsaw) -> bool {
        self.front() == o.front().opposite()
            && (self.rollable || self.top() == o.top())
            && self.target == o.name
    }
}

/// `FrontAndTop` of a jigsaw state.
fn orientation(s: u16) -> (Dir, Dir) {
    let (a, b) = prop(s, "orientation")
        .and_then(|o| o.split_once('_'))
        .unwrap_or(("north", "up"));
    (
        Dir::from_name(a).unwrap_or(Dir::North),
        Dir::from_name(b).unwrap_or(Dir::Up),
    )
}

/// `"name[key=value,..]"`.
pub fn state_from_str(s: &str) -> u16 {
    let (name, props) = s.split_once('[').unwrap_or((s, ""));
    let mut st = atomic_data::default_state_by_name(strip(name)).unwrap_or(0);
    for kv in props.trim_end_matches(']').split(',') {
        if let Some((k, v)) = kv.split_once('=') {
            st = set(st, k.trim(), v.trim());
        }
    }
    st
}

/// `StructurePlaceSettings`.
#[derive(Clone, Default)]
pub struct Settings {
    pub rotation: Rotation,
    pub mirror: Mirror,
    pub pivot: BlockPos,
    pub bounds: Option<BoundingBox>,
    pub ignore_entities: bool,
    pub ignore_waterlogging: bool,
    pub known_shape: bool,
    /// `setRandom(random)` was called: processors and palettes draw from the feature random.
    pub shared_random: bool,
    pub processors: Vec<Arc<Processor>>,
}

impl Settings {
    pub fn new(rotation: Rotation, mirror: Mirror) -> Self {
        Settings {
            rotation,
            mirror,
            ..Default::default()
        }
    }

    pub fn transform(&self, p: BlockPos) -> BlockPos {
        transform(p, self.mirror, self.rotation, self.pivot)
    }
}

/// `StructureTemplate.transform`.
pub fn transform(p: BlockPos, m: Mirror, r: Rotation, pivot: BlockPos) -> BlockPos {
    let x = if m == Mirror::FrontBack { -p.x } else { p.x };
    let z = if m == Mirror::LeftRight { -p.z } else { p.z };
    let (px, pz) = (pivot.x, pivot.z);
    match r {
        Rotation::None => BlockPos::new(x, p.y, z),
        Rotation::Ccw90 => BlockPos::new(px - pz + z, p.y, px + pz - x),
        Rotation::Cw90 => BlockPos::new(px + pz - z, p.y, pz - px + x),
        Rotation::Cw180 => BlockPos::new(px + px - x, p.y, pz + pz - z),
    }
}

fn transform_f(p: [f64; 3], m: Mirror, r: Rotation, pivot: BlockPos) -> [f64; 3] {
    let x = if m == Mirror::FrontBack {
        1.0 - p[0]
    } else {
        p[0]
    };
    let z = if m == Mirror::LeftRight {
        1.0 - p[2]
    } else {
        p[2]
    };
    let (px, pz) = (pivot.x as f64, pivot.z as f64);
    match r {
        Rotation::None => [x, p[1], z],
        Rotation::Ccw90 => [px - pz + z, p[1], px + pz + 1.0 - x],
        Rotation::Cw90 => [px + pz + 1.0 - z, p[1], pz - px + x],
        Rotation::Cw180 => [px + px + 1.0 - x, p[1], pz + pz + 1.0 - z],
    }
}

/// Append a field to an SNBT compound (later duplicates win).
pub fn nbt_put(body: &str, field: &str) -> String {
    let b = body.trim_end().trim_end_matches('}');
    let sep = if b.trim_end().ends_with('{') || b.is_empty() {
        ""
    } else {
        ","
    };
    let open = if b.is_empty() { "{" } else { "" };
    format!("{open}{b}{sep}{field}}}")
}

/// Block entity ids implementing `RandomizableContainer`.
fn randomizable(id: &str) -> bool {
    matches!(
        strip(id),
        "chest"
            | "trapped_chest"
            | "barrel"
            | "dispenser"
            | "dropper"
            | "hopper"
            | "shulker_box"
            | "crafter"
            | "decorated_pot"
    )
}

pub struct Template {
    pub size: [i32; 3],
    palettes: Vec<Vec<BlockInfo>>,
    entities: Vec<EntityInfo>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn str(&mut self) -> String {
        let n = self.u32() as usize;
        String::from_utf8_lossy(self.take(n)).into_owned()
    }
}

/// `StructureTemplateManager.getOrCreate` (templates are shared and never unloaded).
pub fn template(name: &str) -> Arc<Template> {
    static INDEX: OnceLock<FxHashMap<&'static str, &'static [u8]>> = OnceLock::new();
    static CACHE: OnceLock<RwLock<FxHashMap<String, Arc<Template>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(RwLock::default);
    if let Some(t) = cache.read().get(name) {
        return t.clone();
    }
    let index = INDEX.get_or_init(|| data::unpack(TEMPLATES).into_iter().collect());
    let t = Arc::new(match index.get(name) {
        Some(b) => Template::load(&data::inflate(b)),
        None => Template {
            size: [0; 3],
            palettes: Vec::new(),
            entities: Vec::new(),
        },
    });
    cache.write().insert(name.to_string(), t.clone());
    t
}

impl Template {
    fn load(raw: &[u8]) -> Self {
        let mut r = Reader(raw);
        let size = [r.u16() as i32, r.u16() as i32, r.u16() as i32];
        let (np, ns) = (r.u16() as usize, r.u16() as usize);
        let palettes: Vec<Vec<u16>> = (0..np)
            .map(|_| (0..ns).map(|_| state_from_str(&r.str())).collect())
            .collect();
        let n = r.u32() as usize;
        let (xs, ys, zs) = (r.take(n), r.take(n), r.take(n));
        let states: Vec<usize> = (0..n).map(|_| r.u16() as usize).collect();
        let mut nbt: FxHashMap<usize, Arc<BlockNbt>> = FxHashMap::default();
        for _ in 0..r.u32() {
            let i = r.u32() as usize;
            let id = r.str();
            nbt.insert(i, Arc::new(BlockNbt { id, body: r.str() }));
        }
        let entities = (0..r.u32())
            .map(|_| {
                let pos = [r.f64(), r.f64(), r.f64()];
                let block = BlockPos::new(r.u32() as i32, r.u32() as i32, r.u32() as i32);
                let id = r.str();
                EntityInfo {
                    pos,
                    block,
                    id,
                    nbt: r.str(),
                }
            })
            .collect();
        let palettes = palettes
            .iter()
            .map(|p| {
                let mut v: Vec<(u8, BlockInfo)> = (0..n)
                    .map(|i| {
                        let state = p[states[i]];
                        let nbt = nbt.get(&i).cloned();
                        // buildInfoList: full blocks, special shapes, then blocks with data
                        let group = if nbt.is_some() {
                            2
                        } else if !dynamic_shape(state)
                            && atomic_data::state_props::full_block(state)
                        {
                            0
                        } else {
                            1
                        };
                        (
                            group,
                            BlockInfo {
                                pos: BlockPos::new(xs[i] as i32, ys[i] as i32, zs[i] as i32),
                                state,
                                nbt,
                            },
                        )
                    })
                    .collect();
                v.sort_by_key(|(g, b)| (*g, b.pos.y, b.pos.x, b.pos.z));
                v.into_iter().map(|e| e.1).collect()
            })
            .collect();
        Template {
            size,
            palettes,
            entities,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.palettes.is_empty()
    }

    /// `getSize(rotation)`.
    pub fn size(&self, r: Rotation) -> [i32; 3] {
        match r {
            Rotation::Cw90 | Rotation::Ccw90 => [self.size[2], self.size[1], self.size[0]],
            _ => self.size,
        }
    }

    fn palette(&self, s: &Settings, p: BlockPos, r: Rand) -> &[BlockInfo] {
        let n = self.palettes.len() as i32;
        let i = if s.shared_random {
            r.next_int(n)
        } else {
            LegacyRandom::new(position_seed(p.x, p.y, p.z)).next_int(n)
        };
        &self.palettes[i as usize]
    }

    /// `getJigsaws(pos, rotation)`.
    pub fn jigsaws(&self, p: BlockPos, rot: Rotation) -> Vec<Jigsaw> {
        if self.palettes.is_empty() {
            return Vec::new();
        }
        let s = Settings::new(rot, Mirror::None);
        let n = self.palettes.len() as i32;
        let i = LegacyRandom::new(position_seed(p.x, p.y, p.z)).next_int(n) as usize;
        self.palettes[i]
            .iter()
            .filter(|b| bname(b.state) == "jigsaw")
            .filter_map(Jigsaw::parse)
            .map(|mut j| {
                let q = s.transform(j.pos);
                j.pos = off(q, p.x, p.y, p.z);
                j.state = rot.state(j.state);
                j
            })
            .collect()
    }

    /// `filterBlocks(pos, settings, block)` for structure block markers: `(pos, metadata)`.
    pub fn markers(&self, p: BlockPos, s: &Settings) -> Vec<(BlockPos, String)> {
        let Some(first) = self.palettes.first() else {
            return Vec::new();
        };
        first
            .iter()
            .filter(|b| bname(b.state) == "structure_block")
            .filter_map(|b| {
                let q = s.transform(b.pos);
                let q = off(q, p.x, p.y, p.z);
                let meta = b.nbt.as_ref()?.body.clone();
                s.bounds
                    .is_none_or(|bb| bb.contains(q))
                    .then_some((q, meta))
            })
            .collect()
    }

    /// `getZeroPositionWithTransform`.
    pub fn zero_position(&self, p: BlockPos, m: Mirror, r: Rotation) -> BlockPos {
        let (sx, sz) = (self.size[0] - 1, self.size[2] - 1);
        let i = if m == Mirror::FrontBack { sx } else { 0 };
        let k = if m == Mirror::LeftRight { sz } else { 0 };
        match r {
            Rotation::Ccw90 => off(p, k, 0, sx - i),
            Rotation::Cw90 => off(p, sz - k, 0, i),
            Rotation::Cw180 => off(p, sx - i, 0, sz - k),
            Rotation::None => off(p, i, 0, k),
        }
    }

    pub fn bounding_box(&self, s: &Settings, p: BlockPos) -> BoundingBox {
        let a = s.transform(BlockPos::new(0, 0, 0));
        let b = s.transform(BlockPos::new(
            self.size[0] - 1,
            self.size[1] - 1,
            self.size[2] - 1,
        ));
        BoundingBox::from_corners(a, b).moved(p.x, p.y, p.z)
    }

    /// `processBlockInfos`.
    fn process(
        &self,
        l: &dyn WorldGenLevel,
        at: BlockPos,
        pivot: BlockPos,
        s: &Settings,
        list: &[BlockInfo],
        r: Rand,
    ) -> Vec<BlockInfo> {
        let mut out = Vec::with_capacity(list.len());
        let mut original = Vec::new();
        let capped = s
            .processors
            .iter()
            .any(|p| matches!(**p, Processor::Capped { .. }));
        for b in list {
            let q = s.transform(b.pos);
            let mut cur = Some(BlockInfo {
                pos: off(q, at.x, at.y, at.z),
                state: b.state,
                nbt: b.nbt.clone(),
            });
            for p in &s.processors {
                let Some(c) = cur.take() else { break };
                cur = p.process(l, pivot, b, c, s, r);
            }
            if let Some(c) = cur {
                out.push(c);
                if capped {
                    original.push(b);
                }
            }
        }
        for p in &s.processors {
            if let Processor::Capped { delegate, limit } = &**p {
                if limit.max() == 0 || out.is_empty() {
                    continue;
                }
                let mut rr = LegacyRandom::new(l.seed())
                    .fork_positional()
                    .at(at.x, at.y, at.z);
                let n = limit.sample(&mut rr).min(out.len() as i32);
                if n < 1 {
                    continue;
                }
                let mut order: Vec<usize> = (0..out.len()).collect();
                shuffle(&mut order, &mut rr);
                let mut done = 0;
                for i in order {
                    if done >= n {
                        break;
                    }
                    if let Some(new) = delegate.process(l, pivot, original[i], out[i].clone(), s, r)
                        && new != out[i]
                    {
                        done += 1;
                        out[i] = new;
                    }
                }
            }
        }
        out
    }

    /// `placeInWorld(level, offset, pos, settings, random, flags)`.
    pub fn place(
        &self,
        l: &mut dyn WorldGenLevel,
        at: BlockPos,
        pivot: BlockPos,
        s: &Settings,
        r: Rand,
        flags: u32,
    ) -> bool {
        if self.palettes.is_empty() {
            return false;
        }
        let list = self.palette(s, at, r);
        if list.is_empty() && (s.ignore_entities || self.entities.is_empty())
            || self.size.iter().any(|v| *v < 1)
        {
            return false;
        }
        let list = self.process(l, at, pivot, s, list, r);
        let inside = |p: BlockPos| s.bounds.is_none_or(|b| b.contains(p));
        let mut placed: Vec<BlockPos> = Vec::with_capacity(list.len());
        let mut dry: Vec<BlockPos> = Vec::new();
        let mut sources: Vec<BlockPos> = Vec::new();
        for b in &list {
            let p = b.pos;
            if !inside(p) {
                continue;
            }
            let water = (!s.ignore_waterlogging).then(|| l.get_block(p));
            let state = s.rotation.state(s.mirror.state(b.state));
            if b.nbt.is_some() {
                l.set_block(p, blocks_barrier(), 820);
            }
            if !l.set_block(p, state, flags) {
                continue;
            }
            placed.push(p);
            if let Some(n) = &b.nbt
                && has_block_entity(state)
            {
                let mut body = n.body.clone();
                if randomizable(&n.id) {
                    body = nbt_put(&body, &format!("LootTableSeed:{}L", r.next_i64()));
                }
                l.set_block_entity(p, &n.id, body);
            }
            if let Some(w) = water {
                if state_bits::fluid_source(state) {
                    sources.push(p);
                } else if crate::fluids::is_container(state) {
                    place_liquid(l, p, state, w);
                    if !state_bits::fluid_source(w) {
                        dry.push(p);
                    }
                }
            }
        }
        // Waterlog blocks next to water sources until nothing changes.
        let mut again = true;
        while again && !dry.is_empty() {
            again = false;
            let mut rest = Vec::new();
            for p in dry {
                let mut f = l.get_block(p);
                for d in [Dir::Up, Dir::North, Dir::East, Dir::South, Dir::West] {
                    if state_bits::fluid_source(f) {
                        break;
                    }
                    let q = rel(p, d);
                    let g = l.get_block(q);
                    if state_bits::fluid_source(g) && !sources.contains(&q) {
                        f = g;
                    }
                }
                if state_bits::fluid_source(f) {
                    let st = l.get_block(p);
                    if crate::fluids::is_container(st) {
                        place_liquid(l, p, st, f);
                        again = true;
                        continue;
                    }
                }
                rest.push(p);
            }
            dry = rest;
        }
        if !placed.is_empty() && !s.known_shape {
            let (mut lo, mut hi) = (placed[0], placed[0]);
            for p in &placed {
                lo = BlockPos::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = BlockPos::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
            let mut shape = Shape::new(lo, hi);
            for p in &placed {
                shape.fill(*p);
            }
            update_shape_at_edge(l, flags, &shape);
            for p in &placed {
                let st = l.get_block(*p);
                let new = update_from_neighbours(l, *p, st);
                if new != st {
                    l.set_block(*p, new, flags & !1 | 16);
                }
            }
        }
        if !s.ignore_entities {
            for e in &self.entities {
                let b = transform(e.block, s.mirror, s.rotation, s.pivot);
                if !inside(off(b, at.x, at.y, at.z)) {
                    continue;
                }
                let v = transform_f(e.pos, s.mirror, s.rotation, s.pivot);
                let (yaw, pitch) = entity_rotation(&e.nbt);
                let y = s.rotation.yaw(yaw) + s.mirror.yaw(yaw) - yaw;
                let nbt = nbt_put(&e.nbt, &format!("Rotation:[{y:?}f,{pitch:?}f]"));
                l.add_entity(
                    &e.id,
                    [v[0] + at.x as f64, v[1] + at.y as f64, v[2] + at.z as f64],
                    nbt,
                );
            }
        }
        true
    }
}

fn blocks_barrier() -> u16 {
    static B: OnceLock<u16> = OnceLock::new();
    *B.get_or_init(|| atomic_data::default_state_by_name("barrier").unwrap())
}

/// `Rotation:[yaw f, pitch f]` of an entity compound.
fn entity_rotation(nbt: &str) -> (f32, f32) {
    let parse = || {
        let i = nbt.find("Rotation:[")? + 10;
        let (a, b) = nbt[i..].split_once(']')?.0.split_once(',')?;
        Some((
            a.trim_end_matches('f').parse().ok()?,
            b.trim_end_matches('f').parse().ok()?,
        ))
    };
    parse().unwrap_or((0.0, 0.0))
}

fn has_block_entity(s: u16) -> bool {
    atomic_data::state_props::has_block_entity(s)
}

/// `BlockState.hasDynamicShape`.
fn dynamic_shape(s: u16) -> bool {
    let n = bname(s);
    matches!(
        n,
        "moving_piston" | "bamboo" | "scaffolding" | "powder_snow" | "pointed_dripstone"
    ) || n.ends_with("shulker_box")
}

/// `LiquidBlockContainer.placeLiquid` with the fluid that was there before.
fn place_liquid(l: &mut dyn WorldGenLevel, p: BlockPos, s: u16, fluid: u16) {
    if state_bits::fluid_kind(fluid) == 1
        && state_bits::fluid_source(fluid)
        && prop(s, "waterlogged") == Some("false")
    {
        let mut n = setb(s, "waterlogged", true);
        if prop(n, "lit").is_some()
            && (bname(n).contains("campfire") || bname(n).contains("candle"))
        {
            n = setb(n, "lit", false);
        }
        l.set_block(p, n, 3);
        l.schedule_fluid(p, crate::fluids::WATER_SOURCE, 5);
    }
}

/// `Block.updateFromNeighbourShapes`.
pub fn update_from_neighbours(l: &mut dyn WorldGenLevel, p: BlockPos, s: u16) -> u16 {
    let mut s = s;
    for d in Dir::SHAPE_ORDER {
        let q = rel(p, d);
        let n = l.get_block(q);
        s = crate::vredstone::update_shape(l, p, s, d, q, n);
    }
    s
}

struct Rule {
    input: RuleTest,
    location: RuleTest,
    position: PosTest,
    output: u16,
    modifier: Modifier,
}

enum PosTest {
    True,
    Linear {
        min: f32,
        max: f32,
        near: i32,
        far: i32,
    },
    Axis {
        min: f32,
        max: f32,
        near: i32,
        far: i32,
        axis: u8,
    },
}

enum Modifier {
    Keep,
    AppendLoot(String),
    Clear,
}

/// `StructureProcessor`.
pub enum Processor {
    IgnoreBlocks(BlockSet),
    Rot {
        integrity: f32,
        blocks: Option<BlockSet>,
    },
    Rules(Vec<Rule_>),
    Protected(BlockSet),
    Capped {
        delegate: Box<Processor>,
        limit: IntP,
    },
    Gravity {
        map: HeightmapKind,
        offset: i32,
    },
    JigsawReplacement,
    BlockAge(f32),
    BlackstoneReplace,
    LavaSubmerged,
}

/// Opaque rule wrapper (keeps the rule layout private).
pub struct Rule_(Rule);

fn chance(r: &mut LegacyRandom, d: i32, min: f32, max: f32, near: i32, far: i32) -> bool {
    let f = r.next_f32();
    let t = (d as f32 - near as f32) / (far as f32 - near as f32);
    let c = if t < 0.0 {
        min
    } else if t > 1.0 {
        max
    } else {
        min + t * (max - min)
    };
    f <= c
}

impl Processor {
    /// `BlockIgnoreProcessor.STRUCTURE_BLOCK`.
    pub fn ignore_structure_blocks() -> Self {
        Processor::IgnoreBlocks(BlockSet::from_names(["structure_block"]))
    }

    /// `BlockIgnoreProcessor.STRUCTURE_AND_AIR`.
    pub fn ignore_structure_and_air() -> Self {
        Processor::IgnoreBlocks(BlockSet::from_names(["air", "structure_block"]))
    }

    pub fn parse(v: &'static Value) -> Self {
        match strip(v["processor_type"].as_str().unwrap()) {
            "block_ignore" => Processor::IgnoreBlocks(BlockSet::from_names(
                v["blocks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| strip(b["Name"].as_str().unwrap())),
            )),
            "block_rot" => Processor::Rot {
                integrity: f32_of(&v["integrity"]),
                blocks: v.get("rottable_blocks").map(BlockSet::parse),
            },
            "rule" => Processor::Rules(
                v["rules"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| {
                        let p = &r["position_predicate"];
                        let f = |k: &str| f32_of(&p[k]);
                        let i = |k: &str| i32_of(&p[k]);
                        let position =
                            match strip(p["predicate_type"].as_str().unwrap_or("always_true")) {
                                "linear_pos" => PosTest::Linear {
                                    min: f("min_chance"),
                                    max: f("max_chance"),
                                    near: i("min_dist"),
                                    far: i("max_dist"),
                                },
                                "axis_aligned_linear_pos" => PosTest::Axis {
                                    min: f("min_chance"),
                                    max: f("max_chance"),
                                    near: i("min_dist"),
                                    far: i("max_dist"),
                                    axis: match p["axis"].as_str() {
                                        Some("x") => 0,
                                        Some("z") => 2,
                                        _ => 1,
                                    },
                                },
                                _ => PosTest::True,
                            };
                        let m = &r["block_entity_modifier"];
                        let modifier = match strip(m["type"].as_str().unwrap_or("passthrough")) {
                            "append_loot" => Modifier::AppendLoot(format!(
                                "minecraft:{}",
                                strip(m["loot_table"].as_str().unwrap())
                            )),
                            "clear" => Modifier::Clear,
                            _ => Modifier::Keep,
                        };
                        Rule_(Rule {
                            input: RuleTest::parse(&r["input_predicate"]),
                            location: RuleTest::parse(&r["location_predicate"]),
                            position,
                            output: data::block_state(&r["output_state"]),
                            modifier,
                        })
                    })
                    .collect(),
            ),
            "protected_blocks" => Processor::Protected(BlockSet::tag(
                v["value"].as_str().unwrap().trim_start_matches('#'),
            )),
            "capped" => Processor::Capped {
                delegate: Box::new(Processor::parse(&v["delegate"])),
                limit: IntP::parse(&v["limit"]),
            },
            "gravity" => Processor::Gravity {
                map: HeightmapKind::parse(v["heightmap"].as_str().unwrap_or("WORLD_SURFACE_WG")),
                offset: i32_of(&v["offset"]),
            },
            "jigsaw_replacement" => Processor::JigsawReplacement,
            "block_age" => Processor::BlockAge(f32_of(&v["mossiness"])),
            "blackstone_replace" => Processor::BlackstoneReplace,
            "lava_submerged_block" => Processor::LavaSubmerged,
            t => panic!("unknown structure processor {t}"),
        }
    }

    fn process(
        &self,
        l: &dyn WorldGenLevel,
        pivot: BlockPos,
        orig: &BlockInfo,
        b: BlockInfo,
        s: &Settings,
        r: Rand,
    ) -> Option<BlockInfo> {
        let p = b.pos;
        match self {
            Processor::IgnoreBlocks(set) => (!set.has(b.state)).then_some(b),
            Processor::Rot { integrity, blocks } => {
                if blocks.as_ref().is_some_and(|x| !x.has(orig.state)) {
                    return Some(b);
                }
                let f = if s.shared_random {
                    r.next_f32()
                } else {
                    LegacyRandom::new(position_seed(p.x, p.y, p.z)).next_f32()
                };
                (f <= *integrity).then_some(b)
            }
            Processor::Rules(rules) => {
                let mut rr = LegacyRandom::new(position_seed(p.x, p.y, p.z));
                let there = l.get_block(p);
                for Rule_(rule) in rules {
                    if !rule.input.test(b.state, &mut rr) || !rule.location.test(there, &mut rr) {
                        continue;
                    }
                    let ok = match rule.position {
                        PosTest::True => true,
                        PosTest::Linear {
                            min,
                            max,
                            near,
                            far,
                        } => chance(&mut rr, manhattan(p, pivot), min, max, near, far),
                        PosTest::Axis {
                            min,
                            max,
                            near,
                            far,
                            axis,
                        } => {
                            let d =
                                [p.x - pivot.x, p.y - pivot.y, p.z - pivot.z][axis as usize].abs();
                            chance(&mut rr, d, min, max, near, far)
                        }
                    };
                    if ok {
                        let nbt = match &rule.modifier {
                            Modifier::Keep => b.nbt,
                            Modifier::Clear => Some(Arc::new(BlockNbt {
                                id: block_entity_id(rule.output),
                                body: "{}".into(),
                            })),
                            Modifier::AppendLoot(t) => {
                                let body = b.nbt.as_ref().map_or("{}", |n| n.body.as_str());
                                let body = nbt_put(
                                    body,
                                    &format!("LootTable:\"{t}\",LootTableSeed:{}L", rr.next_i64()),
                                );
                                Some(Arc::new(BlockNbt {
                                    id: block_entity_id(rule.output),
                                    body,
                                }))
                            }
                        };
                        return Some(BlockInfo {
                            pos: p,
                            state: rule.output,
                            nbt,
                        });
                    }
                }
                Some(b)
            }
            Processor::Protected(set) => (!set.has(l.get_block(p))).then_some(b),
            // `processBlock` of the capped processor is the identity.
            Processor::Capped { .. } => Some(b),
            Processor::Gravity { map, offset } => {
                let y = l.height(*map, p.x, p.z) + offset + orig.pos.y;
                Some(BlockInfo {
                    pos: BlockPos::new(p.x, y, p.z),
                    ..b
                })
            }
            Processor::JigsawReplacement => {
                if bname(b.state) != "jigsaw" {
                    return Some(b);
                }
                let Some(n) = &b.nbt else { return Some(b) };
                let st = state_from_str(n.body.split('\0').nth(4).unwrap_or("air"));
                (bname(st) != "structure_void").then_some(BlockInfo {
                    pos: p,
                    state: st,
                    nbt: None,
                })
            }
            Processor::BlockAge(moss) => {
                let mut own = LegacyRandom::new(position_seed(p.x, p.y, p.z));
                let rr: Rand = if s.shared_random { r } else { &mut own };
                Some(match age_block(b.state, *moss, rr) {
                    Some(st) => BlockInfo { state: st, ..b },
                    None => b,
                })
            }
            Processor::BlackstoneReplace => Some(match blackstone(bname(b.state)) {
                Some(n) => {
                    let mut st = atomic_data::default_state_by_name(n).unwrap();
                    for k in ["facing", "half", "type"] {
                        if let Some(v) = prop(b.state, k) {
                            st = set(st, k, v);
                        }
                    }
                    BlockInfo { state: st, ..b }
                }
                None => b,
            }),
            Processor::LavaSubmerged => {
                let full = {
                    let o = atomic_data::outline_boxes(b.state);
                    o.len() == 1 && o[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
                };
                if bname(l.get_block(p)) == "lava" && !full {
                    Some(BlockInfo {
                        state: atomic_data::default_state_by_name("lava").unwrap(),
                        ..b
                    })
                } else {
                    Some(b)
                }
            }
        }
    }
}

/// Block entity type id of a block placed by a processor rule.
fn block_entity_id(s: u16) -> String {
    let n = bname(s);
    let id = match n {
        "suspicious_sand" | "suspicious_gravel" => "brushable_block",
        n => n,
    };
    format!("minecraft:{id}")
}

fn age_block(s: u16, moss: f32, r: Rand) -> Option<u16> {
    let d = |n: &str| atomic_data::default_state_by_name(n).unwrap();
    let stairs = |r: Rand, n: &str| {
        let f = Dir::HORIZONTAL[r.next_int(4) as usize];
        // Half.values(): TOP, BOTTOM
        let h = ["top", "bottom"][r.next_int(2) as usize];
        set(set(d(n), "facing", f.name()), "half", h)
    };
    let pick = |r: Rand, normal: [u16; 2], mossy: [u16; 2]| {
        let set = if r.next_f32() < moss { mossy } else { normal };
        set[r.next_int(2) as usize]
    };
    match bname(s) {
        "stone_bricks" | "stone" | "chiseled_stone_bricks" => {
            if r.next_f32() >= 0.5 {
                return None;
            }
            let a = [d("cracked_stone_bricks"), stairs(r, "stone_brick_stairs")];
            let b = [
                d("mossy_stone_bricks"),
                stairs(r, "mossy_stone_brick_stairs"),
            ];
            Some(pick(r, a, b))
        }
        "obsidian" => (r.next_f32() < 0.15).then(|| d("crying_obsidian")),
        _ if tagged(s, "stairs") => {
            if r.next_f32() >= 0.5 {
                return None;
            }
            let mut m = d("mossy_stone_brick_stairs");
            for k in ["facing", "half"] {
                m = set(m, k, prop(s, k).unwrap_or(""));
            }
            Some(pick(
                r,
                [d("stone_slab"), d("stone_brick_slab")],
                [m, d("mossy_stone_brick_slab")],
            ))
        }
        _ if tagged(s, "slabs") => (r.next_f32() < moss).then(|| d("mossy_stone_brick_slab")),
        _ if tagged(s, "walls") => (r.next_f32() < moss).then(|| d("mossy_stone_brick_wall")),
        _ => None,
    }
}

fn blackstone(n: &str) -> Option<&'static str> {
    Some(match n {
        "cobblestone" | "mossy_cobblestone" => "blackstone",
        "stone" => "polished_blackstone",
        "stone_bricks" | "mossy_stone_bricks" => "polished_blackstone_bricks",
        "cobblestone_stairs" | "mossy_cobblestone_stairs" => "blackstone_stairs",
        "stone_stairs" => "polished_blackstone_stairs",
        "stone_brick_stairs" | "mossy_stone_brick_stairs" => "polished_blackstone_brick_stairs",
        "cobblestone_slab" | "mossy_cobblestone_slab" => "blackstone_slab",
        "smooth_stone_slab" | "stone_slab" => "polished_blackstone_slab",
        "stone_brick_slab" | "mossy_stone_brick_slab" => "polished_blackstone_brick_slab",
        "stone_brick_wall" | "mossy_stone_brick_wall" => "polished_blackstone_brick_wall",
        "cobblestone_wall" | "mossy_cobblestone_wall" => "blackstone_wall",
        "chiseled_stone_bricks" => "chiseled_polished_blackstone",
        "cracked_stone_bricks" => "cracked_polished_blackstone_bricks",
        "iron_bars" => "chain",
        _ => return None,
    })
}

/// A processor list by registry name.
pub fn processors(name: &'static str) -> Vec<Arc<Processor>> {
    static C: OnceLock<RwLock<FxHashMap<&'static str, Vec<Arc<Processor>>>>> = OnceLock::new();
    let c = C.get_or_init(RwLock::default);
    if let Some(p) = c.read().get(name) {
        return p.clone();
    }
    let v = data::require(&format!("worldgen/processor_list/{name}"));
    let p = processors_of(v);
    c.write().insert(name, p.clone());
    p
}

/// An inline processor list or `{processors: [..]}`.
pub fn processors_of(v: &'static Value) -> Vec<Arc<Processor>> {
    let list = v.get("processors").unwrap_or(v);
    list.as_array()
        .map(|a| a.iter().map(|p| Arc::new(Processor::parse(p))).collect())
        .unwrap_or_default()
}

/// Whether two states are the same block (exported for piece code).
pub fn same_block(a: u16, b: u16) -> bool {
    bid(a) == bid(b)
}

/// Air check exported for piece code.
pub fn is_air(s: u16) -> bool {
    blocks::is_air(s)
}

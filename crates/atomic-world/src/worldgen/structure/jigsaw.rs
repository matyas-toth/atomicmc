//! Jigsaw structures: template pools, `JigsawPlacement`, pool aliases.

use super::super::data::{self, i32_of, str_of};
use super::super::feature::Registry;
use super::super::level::{HeightmapKind, Rand, off, shuffle};
use super::super::providers::{HeightP, Weighted};
use super::super::random::{LegacyRandom, RandomSource};
use super::super::template::{
    BoundingBox, Jigsaw, Mirror, Processor, Rotation, Settings, Template, processors,
    processors_of, template,
};
use super::{Body, Ctx, Piece, Placing, Shape, Stub};
use crate::vredstone::rel;
use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

const ORIGIN: BlockPos = BlockPos { x: 0, y: 0, z: 0 };

/// `StructurePoolElement`.
pub enum Element {
    Empty,
    Single {
        name: &'static str,
        processors: Vec<Arc<Processor>>,
        /// Overrides the structure's `liquid_settings`; true ignores waterlogging.
        ignore_water: Option<bool>,
        rigid: bool,
    },
    List {
        elements: Vec<Element>,
        rigid: bool,
    },
    Feature {
        name: &'static str,
        rigid: bool,
    },
}

impl Element {
    fn parse(v: &'static Value, projection: Option<bool>) -> Element {
        let rigid = projection.unwrap_or(str_of(&v["projection"]) == "rigid");
        match str_of(&v["element_type"]) {
            "empty_pool_element" => Element::Empty,
            "feature_pool_element" => Element::Feature {
                name: str_of(&v["feature"]),
                rigid,
            },
            "list_pool_element" => Element::List {
                elements: v["elements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| Element::parse(e, Some(rigid)))
                    .collect(),
                rigid,
            },
            t => {
                let list = match &v["processors"] {
                    Value::String(_) => processors(str_of(&v["processors"])),
                    p => processors_of(p),
                };
                let legacy = t == "legacy_single_pool_element";
                Element::Single {
                    name: str_of(&v["location"]),
                    processors: single_processors(list, legacy, rigid),
                    ignore_water: v
                        .get("override_liquid_settings")
                        .map(|l| str_of(l) == "ignore_waterlogging"),
                    rigid,
                }
            }
        }
    }

    pub fn rigid(&self) -> bool {
        match self {
            Element::Empty => false,
            Element::Single { rigid, .. }
            | Element::List { rigid, .. }
            | Element::Feature { rigid, .. } => *rigid,
        }
    }

    fn template(&self) -> Arc<Template> {
        match self {
            Element::Single { name, .. } => template(name),
            _ => unreachable!(),
        }
    }

    /// `getShuffledJigsawBlocks`.
    fn jigsaws(&self, p: BlockPos, rot: Rotation, r: Rand) -> Vec<Jigsaw> {
        match self {
            Element::Empty => Vec::new(),
            Element::Single { .. } => {
                let mut v = self.template().jigsaws(p, rot);
                shuffle(&mut v, r);
                v.sort_by_key(|j| std::cmp::Reverse(j.selection));
                v
            }
            Element::List { elements, .. } => elements[0].jigsaws(p, rot, r),
            Element::Feature { .. } => {
                let s = atomic_data::default_state_by_name("jigsaw").unwrap();
                vec![Jigsaw {
                    pos: p,
                    state: atomic_data::block_state::with_property(s, "orientation", "down_south")
                        .unwrap(),
                    name: "bottom".into(),
                    pool: "empty".into(),
                    target: "empty".into(),
                    rollable: true,
                    placement: 0,
                    selection: 0,
                }]
            }
        }
    }

    pub fn bounding_box(&self, p: BlockPos, rot: Rotation) -> BoundingBox {
        match self {
            Element::Empty | Element::Feature { .. } => BoundingBox { min: p, max: p },
            Element::Single { .. } => self
                .template()
                .bounding_box(&Settings::new(rot, Mirror::None), p),
            Element::List { elements, .. } => {
                let b: Vec<BoundingBox> = elements
                    .iter()
                    .filter(|e| !matches!(e, Element::Empty))
                    .map(|e| e.bounding_box(p, rot))
                    .collect();
                BoundingBox::union(&b).unwrap_or(BoundingBox { min: p, max: p })
            }
        }
    }

    fn place(&self, at: BlockPos, rot: Rotation, ignore_water: bool, p: &mut Placing) -> bool {
        match self {
            Element::Empty => true,
            Element::Single {
                name,
                processors,
                ignore_water: over,
                ..
            } => {
                let mut s = Settings::new(rot, Mirror::None);
                s.bounds = Some(p.area);
                s.known_shape = true;
                s.ignore_waterlogging = over.unwrap_or(ignore_water);
                s.processors = processors.clone();
                template(name).place(p.l, at, p.pivot, &s, p.r, 18)
            }
            Element::List { elements, .. } => {
                elements.iter().all(|e| e.place(at, rot, ignore_water, p))
            }
            Element::Feature { name, .. } => {
                Registry::of(p.source.noise.dim)
                    .placed(name)
                    .place(p.l, p.r, at, None);
                true
            }
        }
    }
}

/// `SinglePoolElement.getSettings` / `LegacySinglePoolElement.getSettings`.
fn single_processors(list: Vec<Arc<Processor>>, legacy: bool, rigid: bool) -> Vec<Arc<Processor>> {
    let mut v = Vec::with_capacity(list.len() + 3);
    if !legacy {
        v.push(Arc::new(Processor::ignore_structure_blocks()));
    }
    v.push(Arc::new(Processor::JigsawReplacement));
    v.extend(list);
    if !rigid {
        v.push(Arc::new(Processor::Gravity {
            map: HeightmapKind::WorldSurfaceWg,
            offset: -1,
        }));
    }
    if legacy {
        v.push(Arc::new(Processor::ignore_structure_and_air()));
    }
    v
}

/// `StructureTemplatePool`.
pub struct Pool {
    /// Elements repeated by weight.
    templates: Vec<Arc<Element>>,
    fallback: &'static str,
    max_size: OnceLock<i32>,
}

impl Pool {
    fn max_size(&self) -> i32 {
        *self.max_size.get_or_init(|| {
            self.templates
                .iter()
                .filter(|e| !matches!(***e, Element::Empty))
                .map(|e| e.bounding_box(ORIGIN, Rotation::None).span()[1])
                .max()
                .unwrap_or(0)
        })
    }

    fn shuffled(&self, r: Rand) -> Vec<Arc<Element>> {
        let mut v = self.templates.clone();
        shuffle(&mut v, r);
        v
    }
}

/// Template pool by registry name.
pub fn pool(name: &str) -> Option<&'static Pool> {
    static P: OnceLock<FxHashMap<&'static str, Pool>> = OnceLock::new();
    P.get_or_init(|| {
        data::list("worldgen/template_pool")
            .into_iter()
            .map(|(name, v)| {
                let mut templates = Vec::new();
                for e in v["elements"].as_array().unwrap() {
                    let el = Arc::new(Element::parse(&e["element"], None));
                    templates.extend(std::iter::repeat_n(el, i32_of(&e["weight"]) as usize));
                }
                (
                    name,
                    Pool {
                        templates,
                        fallback: str_of(&v["fallback"]),
                        max_size: OnceLock::new(),
                    },
                )
            })
            .collect()
    })
    .get(name)
}

/// `PoolAliasBinding`.
enum Alias {
    Direct(&'static str, &'static str),
    Random(&'static str, Weighted<&'static str>),
    Group(Weighted<Vec<Alias>>),
}

impl Alias {
    fn parse(v: &'static Value) -> Alias {
        match str_of(&v["type"]) {
            "random" => Alias::Random(str_of(&v["alias"]), Weighted::parse(&v["targets"], str_of)),
            "random_group" => Alias::Group(Weighted::parse(&v["groups"], |g| {
                g.as_array().unwrap().iter().map(Alias::parse).collect()
            })),
            _ => Alias::Direct(str_of(&v["alias"]), str_of(&v["target"])),
        }
    }

    fn resolve(&self, r: Rand, out: &mut FxHashMap<&'static str, &'static str>) {
        match self {
            Alias::Direct(a, t) => {
                out.insert(a, t);
            }
            Alias::Random(a, w) => {
                if let Some(t) = w.pick(r) {
                    out.insert(a, t);
                }
            }
            Alias::Group(w) => {
                for a in w.pick(r).into_iter().flatten() {
                    a.resolve(r, out);
                }
            }
        }
    }
}

/// `JigsawJunction` (the parts terrain adaptation uses).
#[derive(Debug, Clone, Copy)]
pub struct Junction {
    pub x: i32,
    pub ground_y: i32,
    pub z: i32,
}

/// `PoolElementStructurePiece`.
pub struct PoolPiece {
    pub element: Arc<Element>,
    pub pos: BlockPos,
    pub rotation: Rotation,
    pub ground_delta: i32,
    pub junctions: Vec<Junction>,
    ignore_water: bool,
}

impl Body for PoolPiece {
    fn place(&self, _bb: &BoundingBox, p: &mut Placing) {
        self.element
            .place(self.pos, self.rotation, self.ignore_water, p);
    }
    fn pool(&self) -> Option<&PoolPiece> {
        Some(self)
    }
}

/// `JigsawStructure`.
pub struct Jigsaws {
    start_pool: &'static str,
    start_jigsaw: Option<&'static str>,
    depth: i32,
    start_height: &'static Value,
    expansion_hack: bool,
    project: Option<HeightmapKind>,
    max_distance: i32,
    aliases: Vec<Alias>,
    /// (bottom, top)
    padding: (i32, i32),
    ignore_water: bool,
}

impl Jigsaws {
    pub fn parse(v: &'static Value) -> Self {
        let padding = match v.get("dimension_padding") {
            None => (0, 0),
            Some(Value::Object(o)) => (
                o.get("bottom").map_or(0, i32_of),
                o.get("top").map_or(0, i32_of),
            ),
            Some(n) => (i32_of(n), i32_of(n)),
        };
        Jigsaws {
            start_pool: str_of(&v["start_pool"]),
            start_jigsaw: v.get("start_jigsaw_name").map(str_of),
            depth: i32_of(&v["size"]),
            start_height: &v["start_height"],
            expansion_hack: v["use_expansion_hack"].as_bool().unwrap_or(false),
            project: v["project_start_to_heightmap"]
                .as_str()
                .map(HeightmapKind::parse),
            max_distance: i32_of(&v["max_distance_from_center"]),
            aliases: v["pool_aliases"]
                .as_array()
                .map(|a| a.iter().map(Alias::parse).collect())
                .unwrap_or_default(),
            padding,
            ignore_water: str_of(&v["liquid_settings"]) == "ignore_waterlogging",
        }
    }
}

/// Free space for further pieces: a box minus the boxes already used.
struct Free {
    /// Bounds as `[min, max)`.
    lo: BlockPos,
    hi: BlockPos,
    used: Vec<BoundingBox>,
}

impl Free {
    fn fits(&self, b: &BoundingBox) -> bool {
        b.min.x >= self.lo.x
            && b.min.y >= self.lo.y
            && b.min.z >= self.lo.z
            && b.max.x < self.hi.x
            && b.max.y < self.hi.y
            && b.max.z < self.hi.z
            && !self.used.iter().any(|u| u.intersects(b))
    }
}

struct Part {
    bb: BoundingBox,
    piece: PoolPiece,
}

struct Queued {
    piece: usize,
    free: usize,
    depth: i32,
}

struct Placer<'c, 'g> {
    c: &'c mut Ctx<'g>,
    max_depth: i32,
    expansion_hack: bool,
    ignore_water: bool,
    aliases: FxHashMap<&'static str, &'static str>,
    parts: Vec<Part>,
    free: Vec<Free>,
    /// `SequencedPriorityIterator`: first in, first out within the highest priority.
    queue: BTreeMap<i32, VecDeque<Queued>>,
}

impl Placer<'_, '_> {
    fn pool(&self, name: &str) -> Option<&'static Pool> {
        pool(self.aliases.get(name).copied().unwrap_or(name))
    }

    fn first_free(&mut self, p: BlockPos) -> i32 {
        self.c.first_free(p.x, p.z, HeightmapKind::WorldSurfaceWg)
    }

    /// `tryPlacingChildren`.
    fn children(&mut self, index: usize, outer: usize, depth: i32) {
        let part = &self.parts[index];
        let (element, position, rotation) = (
            part.piece.element.clone(),
            part.piece.pos,
            part.piece.rotation,
        );
        let (bb, delta) = (part.bb, part.piece.ground_delta);
        let rigid = element.rigid();
        let min_y = bb.min.y;
        let mut inner: Option<usize> = None;
        'jigsaw: for j in element.jigsaws(position, rotation, &mut self.c.r) {
            let front = j.front();
            let target = rel(j.pos, front);
            let dy = j.pos.y - min_y;
            let mut surface: Option<i32> = None;
            let name = self
                .aliases
                .get(j.pool.as_str())
                .copied()
                .unwrap_or(j.pool.as_str());
            let Some(children) = pool(name) else { continue };
            if children.templates.is_empty() && name != "empty" {
                continue;
            }
            let Some(fallback) = pool(children.fallback) else {
                continue;
            };
            if fallback.templates.is_empty() && children.fallback != "empty" {
                continue;
            }
            let space = if bb.contains(target) {
                *inner.get_or_insert_with(|| {
                    self.free.push(Free {
                        lo: bb.min,
                        hi: off(bb.max, 1, 1, 1),
                        used: Vec::new(),
                    });
                    self.free.len() - 1
                })
            } else {
                outer
            };
            let mut list = Vec::new();
            if depth != self.max_depth {
                list.extend(children.shuffled(&mut self.c.r));
            }
            list.extend(fallback.shuffled(&mut self.c.r));
            for el in list {
                if matches!(*el, Element::Empty) {
                    break;
                }
                for rot in Rotation::shuffled(&mut self.c.r) {
                    let candidates = el.jigsaws(ORIGIN, rot, &mut self.c.r);
                    let bb1 = el.bounding_box(ORIGIN, rot);
                    let expand = if self.expansion_hack && bb1.span()[1] <= 16 {
                        candidates
                            .iter()
                            .map(|k| {
                                if !bb1.contains(rel(k.pos, k.front())) {
                                    return 0;
                                }
                                let Some(p) = self.pool(&k.pool) else {
                                    return 0;
                                };
                                p.max_size().max(pool(p.fallback).map_or(0, Pool::max_size))
                            })
                            .max()
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    for k in &candidates {
                        if !j.can_attach(k) {
                            continue;
                        }
                        let at = off(target, -k.pos.x, -k.pos.y, -k.pos.z);
                        let bb2 = el.bounding_box(at, rot);
                        let rigid1 = el.rigid();
                        let ky = k.pos.y;
                        let step = dy - ky + front.offset().1;
                        let y = if rigid && rigid1 {
                            min_y + step
                        } else {
                            let s = match surface {
                                Some(s) => s,
                                None => *surface.insert(self.first_free(j.pos)),
                            };
                            s - ky
                        };
                        let shift = y - bb2.min.y;
                        let mut bb3 = bb2.moved(0, shift, 0);
                        if expand > 0 {
                            let max = (expand + 1).max(bb3.max.y - bb3.min.y);
                            bb3 = bb3.include(BlockPos::new(bb3.min.x, bb3.min.y + max, bb3.min.z));
                        }
                        if !self.free[space].fits(&bb3) {
                            continue;
                        }
                        self.free[space].used.push(bb3);
                        let delta1 = if rigid1 { delta - step } else { 1 };
                        let ground = if rigid {
                            min_y + dy
                        } else if rigid1 {
                            y + ky
                        } else {
                            let s = match surface {
                                Some(s) => s,
                                None => *surface.insert(self.first_free(j.pos)),
                            };
                            s + step / 2
                        };
                        self.parts[index].piece.junctions.push(Junction {
                            x: target.x,
                            ground_y: ground - dy + delta,
                            z: target.z,
                        });
                        self.parts.push(Part {
                            bb: bb3,
                            piece: PoolPiece {
                                element: el.clone(),
                                pos: off(at, 0, shift, 0),
                                rotation: rot,
                                ground_delta: delta1,
                                junctions: vec![Junction {
                                    x: j.pos.x,
                                    ground_y: ground - ky + delta1,
                                    z: j.pos.z,
                                }],
                                ignore_water: self.ignore_water,
                            },
                        });
                        if depth < self.max_depth {
                            self.queue
                                .entry(j.placement)
                                .or_default()
                                .push_back(Queued {
                                    piece: self.parts.len() - 1,
                                    free: space,
                                    depth: depth + 1,
                                });
                        }
                        continue 'jigsaw;
                    }
                }
            }
        }
    }

    fn next(&mut self) -> Option<Queued> {
        let mut e = self.queue.last_entry()?;
        let q = e.get_mut().pop_front();
        if e.get().is_empty() {
            e.remove();
        }
        q
    }
}

impl Shape for Jigsaws {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let st = c.noise();
        let y = HeightP::parse(self.start_height, st.min_y, st.height).sample(&mut c.r);
        let pos = BlockPos::new(c.cx * 16, y, c.cz * 16);
        let mut aliases = FxHashMap::default();
        if !self.aliases.is_empty() {
            let mut r = LegacyRandom::new(st.seed)
                .fork_positional()
                .at(pos.x, pos.y, pos.z);
            for a in &self.aliases {
                a.resolve(&mut r, &mut aliases);
            }
        }
        // JigsawPlacement.addPieces
        let rotation = Rotation::random(&mut c.r);
        let start = pool(
            aliases
                .get(self.start_pool)
                .copied()
                .unwrap_or(self.start_pool),
        )?;
        if start.templates.is_empty() {
            return None;
        }
        let element = start.templates[c.r.next_int(start.templates.len() as i32) as usize].clone();
        if matches!(*element, Element::Empty) {
            return None;
        }
        let anchor = match self.start_jigsaw {
            Some(n) => {
                element
                    .jigsaws(pos, rotation, &mut c.r)
                    .into_iter()
                    .find(|j| j.name == n)?
                    .pos
            }
            None => pos,
        };
        let d = off(anchor, -pos.x, -pos.y, -pos.z);
        let at = off(pos, -d.x, -d.y, -d.z);
        let bb = element.bounding_box(at, rotation);
        let (x, z) = ((bb.max.x + bb.min.x) / 2, (bb.max.z + bb.min.z) / 2);
        let y = match self.project {
            None => at.y,
            Some(k) => pos.y + c.first_free(x, z, k),
        };
        let shift = y - (bb.min.y + 1);
        let bb = bb.moved(0, shift, 0);
        let (lo, hi) = (c.min_y() + self.padding.0, c.max_y() - self.padding.1);
        if self.padding != (0, 0) && (bb.min.y < lo || bb.max.y > hi) {
            return None;
        }
        let centre_y = y + d.y;
        let first = Part {
            bb,
            piece: PoolPiece {
                element,
                pos: off(at, 0, shift, 0),
                rotation,
                ground_delta: 1,
                junctions: Vec::new(),
                ignore_water: self.ignore_water,
            },
        };
        let build = move |c: &mut Ctx| {
            let m = self.max_distance;
            let free = Free {
                lo: BlockPos::new(x - m, (centre_y - m).max(lo), z - m),
                hi: BlockPos::new(x + m + 1, (centre_y + m + 1).min(hi + 1), z + m + 1),
                used: vec![bb],
            };
            let mut p = Placer {
                c,
                max_depth: self.depth,
                expansion_hack: self.expansion_hack,
                ignore_water: self.ignore_water,
                aliases,
                parts: vec![first],
                free: vec![free],
                queue: BTreeMap::new(),
            };
            if self.depth > 0 {
                p.children(0, 0, 0);
                while let Some(q) = p.next() {
                    p.children(q.piece, q.free, q.depth);
                }
            }
            p.parts
                .into_iter()
                .map(|p| Piece {
                    bb: p.bb,
                    body: Box::new(p.piece) as Box<dyn Body>,
                })
                .collect()
        };
        Some((BlockPos::new(x, centre_y, z), Box::new(build)))
    }
}

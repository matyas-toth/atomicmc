//! `TreeFeature`, `FallenTreeFeature`, trunk, foliage and root placers.

use super::super::data::{f32_of, i32_of, strip};
use super::super::level::{PosSet, Rand, WorldGenLevel, manhattan, off, up};
use super::super::noise::floor;
use super::super::providers::IntP;
use super::config::{BlockSet, StateP};
use super::decorator::{Context, Decorator};
use super::mark_above;
use crate::blocks;
use crate::placement::{mth_cos, mth_sin};
use crate::vredstone::{Dir, face_sturdy, flag, prop, rel, set, setb, seti};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use serde_json::Value;
use std::f64::consts::PI;
use std::sync::OnceLock;

struct Tags {
    replaceable: BlockSet,
    leaves: BlockSet,
    logs: BlockSet,
    dirt: BlockSet,
    grass: BlockSet,
    vine: BlockSet,
}

fn tags() -> &'static Tags {
    static T: OnceLock<Tags> = OnceLock::new();
    T.get_or_init(|| Tags {
        replaceable: BlockSet::tag("replaceable_by_trees"),
        leaves: BlockSet::tag("leaves"),
        logs: BlockSet::tag("logs"),
        dirt: BlockSet::tag("dirt"),
        grass: BlockSet::from_names(["grass_block", "mycelium"]),
        vine: BlockSet::from_names(["vine"]),
    })
}

/// `TreeFeature.validTreePos`.
pub fn valid_tree_pos(l: &dyn WorldGenLevel, p: BlockPos) -> bool {
    let s = l.get_block(p);
    blocks::is_air(s) || tags().replaceable.has(s)
}

pub fn is_log(s: u16) -> bool {
    tags().logs.has(s)
}

/// `Feature.isDirt`.
pub fn is_dirt(s: u16) -> bool {
    tags().dirt.has(s)
}

pub fn random_horizontal(r: Rand) -> Dir {
    Dir::HORIZONTAL[r.next_int(4) as usize]
}

fn axis_name(d: Dir) -> &'static str {
    ["x", "y", "z"][d.axis() as usize]
}

fn with_axis(s: u16, axis: &str) -> u16 {
    if prop(s, "axis").is_some() {
        set(s, "axis", axis)
    } else {
        s
    }
}

#[derive(Debug, Clone, Copy)]
struct Attachment {
    pos: BlockPos,
    radius: i32,
    double: bool,
}

fn attach(pos: BlockPos, radius: i32, double: bool) -> Attachment {
    Attachment {
        pos,
        radius,
        double,
    }
}

enum TrunkKind {
    Straight,
    Forking,
    Giant,
    MegaJungle,
    DarkOak,
    Fancy,
    Bending {
        min_leaves: i32,
        bend: IntP,
    },
    Upwards {
        steps: IntP,
        chance: f32,
        length: IntP,
        through: BlockSet,
    },
    Cherry {
        count: IntP,
        length: IntP,
        start: (i32, i32),
        end: IntP,
    },
}

struct Trunk {
    base: i32,
    a: i32,
    b: i32,
    kind: TrunkKind,
}

enum FoliageKind {
    Blob(i32),
    Bush(i32),
    Fancy(i32),
    MegaJungle(i32),
    Acacia,
    DarkOak,
    MegaPine(IntP),
    Pine(IntP),
    Spruce(IntP),
    RandomSpread {
        height: IntP,
        attempts: i32,
    },
    Cherry {
        height: IntP,
        wide: f32,
        corner: f32,
        hanging: f32,
        extension: f32,
    },
}

struct Foliage {
    radius: IntP,
    offset: IntP,
    kind: FoliageKind,
}

enum Size {
    Two {
        limit: i32,
        lower: i32,
        upper: i32,
    },
    Three {
        limit: i32,
        upper_limit: i32,
        lower: i32,
        middle: i32,
        upper: i32,
    },
}

struct Roots {
    offset: IntP,
    provider: StateP,
    above: Option<(StateP, f32)>,
    through: BlockSet,
    muddy_in: BlockSet,
    muddy: StateP,
    max_width: i32,
    max_length: i32,
    skew: f32,
}

/// `TreeConfiguration`.
pub struct Tree {
    trunk: Trunk,
    trunk_provider: StateP,
    dirt: StateP,
    foliage: Foliage,
    foliage_provider: StateP,
    size: Size,
    min_clipped: Option<i32>,
    roots: Option<Roots>,
    decorators: Vec<Decorator>,
    ignore_vines: bool,
    force_dirt: bool,
}

/// Placed positions of one tree.
struct Build<'a> {
    l: &'a mut dyn WorldGenLevel,
    logs: PosSet,
    leaves: PosSet,
    roots: PosSet,
}

impl Build<'_> {
    fn log(&mut self, p: BlockPos, s: u16) {
        self.logs.insert(p);
        self.l.set_block(p, s, 19);
    }
    fn leaf(&mut self, p: BlockPos, s: u16) {
        self.leaves.insert(p);
        self.l.set_block(p, s, 19);
    }
    fn root(&mut self, p: BlockPos, s: u16) {
        self.roots.insert(p);
        self.l.set_block(p, s, 19);
    }
}

fn waterlog(l: &dyn WorldGenLevel, p: BlockPos, s: u16) -> u16 {
    if prop(s, "waterlogged").is_some() {
        setb(
            s,
            "waterlogged",
            state_bits::fluid_kind(l.get_block(p)) == 1,
        )
    } else {
        s
    }
}

impl Tree {
    pub fn parse(c: &'static Value) -> Self {
        let t = &c["trunk_placer"];
        let range = |v: &Value| (i32_of(&v["min_inclusive"]), i32_of(&v["max_inclusive"]));
        let kind = match strip(t["type"].as_str().unwrap()) {
            "straight_trunk_placer" => TrunkKind::Straight,
            "forking_trunk_placer" => TrunkKind::Forking,
            "giant_trunk_placer" => TrunkKind::Giant,
            "mega_jungle_trunk_placer" => TrunkKind::MegaJungle,
            "dark_oak_trunk_placer" => TrunkKind::DarkOak,
            "fancy_trunk_placer" => TrunkKind::Fancy,
            "bending_trunk_placer" => TrunkKind::Bending {
                min_leaves: t["min_height_for_leaves"].as_i64().unwrap_or(1) as i32,
                bend: IntP::parse(&t["bend_length"]),
            },
            "upwards_branching_trunk_placer" => TrunkKind::Upwards {
                steps: IntP::parse(&t["extra_branch_steps"]),
                chance: f32_of(&t["place_branch_per_log_probability"]),
                length: IntP::parse(&t["extra_branch_length"]),
                through: BlockSet::parse(&t["can_grow_through"]),
            },
            "cherry_trunk_placer" => TrunkKind::Cherry {
                count: IntP::parse(&t["branch_count"]),
                length: IntP::parse(&t["branch_horizontal_length"]),
                start: range(&t["branch_start_offset_from_top"]),
                end: IntP::parse(&t["branch_end_offset_from_top"]),
            },
            k => panic!("unknown trunk placer {k}"),
        };
        let trunk = Trunk {
            base: i32_of(&t["base_height"]),
            a: i32_of(&t["height_rand_a"]),
            b: i32_of(&t["height_rand_b"]),
            kind,
        };
        let f = &c["foliage_placer"];
        let h = || i32_of(&f["height"]);
        let kind = match strip(f["type"].as_str().unwrap()) {
            "blob_foliage_placer" => FoliageKind::Blob(h()),
            "bush_foliage_placer" => FoliageKind::Bush(h()),
            "fancy_foliage_placer" => FoliageKind::Fancy(h()),
            "jungle_foliage_placer" => FoliageKind::MegaJungle(h()),
            "acacia_foliage_placer" => FoliageKind::Acacia,
            "dark_oak_foliage_placer" => FoliageKind::DarkOak,
            "mega_pine_foliage_placer" => FoliageKind::MegaPine(IntP::parse(&f["crown_height"])),
            "pine_foliage_placer" => FoliageKind::Pine(IntP::parse(&f["height"])),
            "spruce_foliage_placer" => FoliageKind::Spruce(IntP::parse(&f["trunk_height"])),
            "random_spread_foliage_placer" => FoliageKind::RandomSpread {
                height: IntP::parse(&f["foliage_height"]),
                attempts: i32_of(&f["leaf_placement_attempts"]),
            },
            "cherry_foliage_placer" => FoliageKind::Cherry {
                height: IntP::parse(&f["height"]),
                wide: f32_of(&f["wide_bottom_layer_hole_chance"]),
                corner: f32_of(&f["corner_hole_chance"]),
                hanging: f32_of(&f["hanging_leaves_chance"]),
                extension: f32_of(&f["hanging_leaves_extension_chance"]),
            },
            k => panic!("unknown foliage placer {k}"),
        };
        let foliage = Foliage {
            radius: IntP::parse(&f["radius"]),
            offset: IntP::parse(&f["offset"]),
            kind,
        };
        let s = &c["minimum_size"];
        let n = |k: &str, d: i32| s[k].as_i64().map_or(d, |v| v as i32);
        let size = if strip(s["type"].as_str().unwrap()) == "two_layers_feature_size" {
            Size::Two {
                limit: n("limit", 1),
                lower: n("lower_size", 0),
                upper: n("upper_size", 1),
            }
        } else {
            Size::Three {
                limit: n("limit", 1),
                upper_limit: n("upper_limit", 1),
                lower: n("lower_size", 0),
                middle: n("middle_size", 1),
                upper: n("upper_size", 1),
            }
        };
        let roots = c.get("root_placer").map(|v| {
            let m = &v["mangrove_root_placement"];
            Roots {
                offset: IntP::parse(&v["trunk_offset_y"]),
                provider: StateP::parse(&v["root_provider"]),
                above: v.get("above_root_placement").map(|a| {
                    (
                        StateP::parse(&a["above_root_provider"]),
                        f32_of(&a["above_root_placement_chance"]),
                    )
                }),
                through: BlockSet::parse(&m["can_grow_through"]),
                muddy_in: BlockSet::parse(&m["muddy_roots_in"]),
                muddy: StateP::parse(&m["muddy_roots_provider"]),
                max_width: i32_of(&m["max_root_width"]),
                max_length: i32_of(&m["max_root_length"]),
                skew: f32_of(&m["random_skew_chance"]),
            }
        });
        Tree {
            trunk,
            trunk_provider: StateP::parse(&c["trunk_provider"]),
            dirt: StateP::parse(&c["dirt_provider"]),
            foliage,
            foliage_provider: StateP::parse(&c["foliage_provider"]),
            size,
            min_clipped: s["min_clipped_height"].as_i64().map(|v| v as i32),
            roots,
            decorators: c["decorators"]
                .as_array()
                .unwrap()
                .iter()
                .map(Decorator::parse)
                .collect(),
            ignore_vines: c["ignore_vines"] == true,
            force_dirt: c["force_dirt"] == true,
        }
    }

    fn size_at(&self, height: i32, y: i32) -> i32 {
        match self.size {
            Size::Two {
                limit,
                lower,
                upper,
            } => {
                if y < limit {
                    lower
                } else {
                    upper
                }
            }
            Size::Three {
                limit,
                upper_limit,
                lower,
                middle,
                upper,
            } => {
                if y < limit {
                    lower
                } else if y >= height - upper_limit {
                    upper
                } else {
                    middle
                }
            }
        }
    }

    /// Trunk placer `validTreePos`.
    fn valid(&self, l: &dyn WorldGenLevel, p: BlockPos) -> bool {
        valid_tree_pos(l, p)
            || matches!(&self.trunk.kind, TrunkKind::Upwards { through, .. } if through.has(l.get_block(p)))
    }

    fn free(&self, l: &dyn WorldGenLevel, p: BlockPos) -> bool {
        self.valid(l, p) || is_log(l.get_block(p))
    }

    fn max_free_height(&self, l: &dyn WorldGenLevel, height: i32, p: BlockPos) -> i32 {
        for y in 0..=height + 1 {
            let s = self.size_at(height, y);
            for x in -s..=s {
                for z in -s..=s {
                    let q = off(p, x, y, z);
                    if !self.free(l, q) || (!self.ignore_vines && tags().vine.has(l.get_block(q))) {
                        return y - 2;
                    }
                }
            }
        }
        height
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let mut b = Build {
            l,
            logs: PosSet::default(),
            leaves: PosSet::default(),
            roots: PosSet::default(),
        };
        if !self.build(&mut b, r, p) || (b.logs.is_empty() && b.leaves.is_empty()) {
            return false;
        }
        let Build {
            l,
            logs,
            leaves,
            roots,
        } = b;
        let mut decorations = Vec::new();
        if !self.decorators.is_empty() {
            let mut c = Context::new(l, r, &logs, &leaves, &roots);
            for d in &self.decorators {
                d.place(&mut c);
            }
            decorations = c.placed;
        }
        let all = || {
            roots
                .iter()
                .chain(logs.iter())
                .chain(leaves.iter())
                .chain(decorations.iter())
        };
        let Some(first) = all().next() else {
            return false;
        };
        let (mut lo, mut hi) = (*first, *first);
        for q in all() {
            lo = BlockPos::new(lo.x.min(q.x), lo.y.min(q.y), lo.z.min(q.z));
            hi = BlockPos::new(hi.x.max(q.x), hi.y.max(q.y), hi.z.max(q.z));
        }
        update_leaves(l, lo, hi, &logs, &decorations, &roots);
        true
    }

    fn build(&self, b: &mut Build, r: Rand, p: BlockPos) -> bool {
        let t = &self.trunk;
        let height = t.base + r.next_int(t.a + 1) + r.next_int(t.b + 1);
        let fh = self.foliage_height(r, height);
        let radius = {
            let v = self.foliage.radius.sample(r);
            if matches!(self.foliage.kind, FoliageKind::Pine(_)) {
                v + r.next_int((height - fh + 1).max(1))
            } else {
                v
            }
        };
        let origin = match &self.roots {
            Some(rt) => up(p, rt.offset.sample(r)),
            None => p,
        };
        let lo = p.y.min(origin.y);
        let hi = p.y.max(origin.y) + height + 1;
        if lo < b.l.min_y() + 1 || hi > b.l.max_y() + 1 {
            return false;
        }
        let free = self.max_free_height(b.l, height, origin);
        if free < height && self.min_clipped.is_none_or(|m| free < m) {
            return false;
        }
        if let Some(rt) = &self.roots
            && !self.place_roots(b, r, p, origin, rt)
        {
            return false;
        }
        let list = self.place_trunk(b, r, free, origin);
        for a in list {
            let o = self.foliage.offset.sample(r);
            self.create_foliage(b, r, a, fh, radius, o);
        }
        true
    }

    // -- trunks ---------------------------------------------------------------------------------

    fn log_with(&self, b: &mut Build, r: Rand, p: BlockPos, f: impl Fn(u16) -> u16) -> bool {
        if self.valid(b.l, p) {
            let s = f(self.trunk_provider.state(r, p));
            b.log(p, s);
            true
        } else {
            false
        }
    }

    fn log(&self, b: &mut Build, r: Rand, p: BlockPos) -> bool {
        self.log_with(b, r, p, |s| s)
    }

    fn set_dirt(&self, b: &mut Build, r: Rand, p: BlockPos) {
        let s = b.l.get_block(p);
        if self.force_dirt || !(is_dirt(s) && !tags().grass.has(s)) {
            let s = self.dirt.state(r, p);
            b.log(p, s);
        }
    }

    fn place_trunk(&self, b: &mut Build, r: Rand, h: i32, p: BlockPos) -> Vec<Attachment> {
        let below = up(p, -1);
        let mut out = Vec::new();
        match &self.trunk.kind {
            TrunkKind::Straight => {
                self.set_dirt(b, r, below);
                for i in 0..h {
                    self.log(b, r, up(p, i));
                }
                out.push(attach(up(p, h), 0, false));
            }
            TrunkKind::Giant | TrunkKind::MegaJungle => {
                for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    self.set_dirt(b, r, off(below, x, 0, z));
                }
                for i in 0..h {
                    let mut one = |x, z| {
                        let q = off(p, x, i, z);
                        if self.free(b.l, q) {
                            self.log(b, r, q);
                        }
                    };
                    one(0, 0);
                    if i < h - 1 {
                        one(1, 0);
                        one(1, 1);
                        one(0, 1);
                    }
                }
                out.push(attach(up(p, h), 0, true));
                if matches!(self.trunk.kind, TrunkKind::MegaJungle) {
                    let mut i = h - 2 - r.next_int(4);
                    while i > h / 2 {
                        let f = r.next_f32() * (std::f32::consts::PI * 2.0);
                        let (mut x, mut z) = (0, 0);
                        for k in 0..5 {
                            x = (1.5 + mth_cos(f) * k as f32) as i32;
                            z = (1.5 + mth_sin(f) * k as f32) as i32;
                            self.log(b, r, off(p, x, i - 3 + k / 2, z));
                        }
                        out.push(attach(off(p, x, i, z), -2, false));
                        i -= 2 + r.next_int(4);
                    }
                }
            }
            TrunkKind::Forking => {
                self.set_dirt(b, r, below);
                let d = random_horizontal(r);
                let bend = h - r.next_int(4) - 1;
                let mut left = 3 - r.next_int(3);
                let (mut x, mut z) = (p.x, p.z);
                let (dx, _, dz) = d.offset();
                let mut top = None;
                for i in 0..h {
                    if i >= bend && left > 0 {
                        x += dx;
                        z += dz;
                        left -= 1;
                    }
                    if self.log(b, r, BlockPos::new(x, p.y + i, z)) {
                        top = Some(p.y + i + 1);
                    }
                }
                if let Some(y) = top {
                    out.push(attach(BlockPos::new(x, y, z), 1, false));
                }
                (x, z) = (p.x, p.z);
                let d1 = random_horizontal(r);
                if d1 != d {
                    let start = bend - r.next_int(2) - 1;
                    let mut left = 1 + r.next_int(3);
                    let (dx, _, dz) = d1.offset();
                    top = None;
                    let mut i = start;
                    while i < h && left > 0 {
                        if i >= 1 {
                            x += dx;
                            z += dz;
                            if self.log(b, r, BlockPos::new(x, p.y + i, z)) {
                                top = Some(p.y + i + 1);
                            }
                        }
                        i += 1;
                        left -= 1;
                    }
                    if let Some(y) = top {
                        out.push(attach(BlockPos::new(x, y, z), 0, false));
                    }
                }
            }
            TrunkKind::DarkOak => {
                for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    self.set_dirt(b, r, off(below, x, 0, z));
                }
                let d = random_horizontal(r);
                let bend = h - r.next_int(4);
                let mut left = 2 - r.next_int(3);
                let (mut x, mut z) = (p.x, p.z);
                let (dx, _, dz) = d.offset();
                let top = p.y + h - 1;
                for i in 0..h {
                    if i >= bend && left > 0 {
                        x += dx;
                        z += dz;
                        left -= 1;
                    }
                    let q = BlockPos::new(x, p.y + i, z);
                    let s = b.l.get_block(q);
                    if blocks::is_air(s) || tags().leaves.has(s) {
                        self.log(b, r, q);
                        self.log(b, r, off(q, 1, 0, 0));
                        self.log(b, r, off(q, 0, 0, 1));
                        self.log(b, r, off(q, 1, 0, 1));
                    }
                }
                out.push(attach(BlockPos::new(x, top, z), 0, true));
                for i in -1..=2 {
                    for k in -1..=2 {
                        if !(0..=1).contains(&i) || !(0..=1).contains(&k) {
                            if r.next_int(3) > 0 {
                                continue;
                            }
                            let n = r.next_int(3) + 2;
                            for m in 0..n {
                                self.log(b, r, BlockPos::new(p.x + i, top - m - 1, p.z + k));
                            }
                            out.push(attach(BlockPos::new(p.x + i, top, p.z + k), 0, false));
                        }
                    }
                }
            }
            TrunkKind::Fancy => self.fancy_trunk(b, r, h, p, &mut out),
            TrunkKind::Bending { min_leaves, bend } => {
                let d = random_horizontal(r);
                let n = h - 1;
                let mut q = p;
                self.set_dirt(b, r, below);
                for i in 0..=n {
                    if i + 1 >= n + r.next_int(2) {
                        q = rel(q, d);
                    }
                    if valid_tree_pos(b.l, q) {
                        self.log(b, r, q);
                    }
                    if i >= *min_leaves {
                        out.push(attach(q, 0, false));
                    }
                    q = up(q, 1);
                }
                let n = bend.sample(r);
                for _ in 0..=n {
                    if valid_tree_pos(b.l, q) {
                        self.log(b, r, q);
                    }
                    out.push(attach(q, 0, false));
                    q = rel(q, d);
                }
            }
            TrunkKind::Upwards {
                steps,
                chance,
                length,
                ..
            } => {
                for i in 0..h {
                    let y = p.y + i;
                    let q = BlockPos::new(p.x, y, p.z);
                    if self.log(b, r, q) && i < h - 1 && r.next_f32() < *chance {
                        let d = random_horizontal(r);
                        let a = length.sample(r);
                        let start = (a - length.sample(r) - 1).max(0);
                        let mut left = steps.sample(r);
                        // placeBranch
                        let mut top = y + start;
                        let (mut x, mut z) = (q.x, q.z);
                        let (dx, _, dz) = d.offset();
                        let mut j = start;
                        while j < h && left > 0 {
                            if j >= 1 {
                                let yy = y + j;
                                x += dx;
                                z += dz;
                                top = yy;
                                let c = BlockPos::new(x, yy, z);
                                if self.log(b, r, c) {
                                    top = yy + 1;
                                }
                                out.push(attach(c, 0, false));
                            }
                            j += 1;
                            left -= 1;
                        }
                        if top - y > 1 {
                            let c = BlockPos::new(x, top, z);
                            out.push(attach(c, 0, false));
                            out.push(attach(up(c, -2), 0, false));
                        }
                    }
                    if i == h - 1 {
                        out.push(attach(BlockPos::new(p.x, y + 1, p.z), 0, false));
                    }
                }
            }
            TrunkKind::Cherry {
                count,
                length,
                start,
                end,
            } => {
                self.set_dirt(b, r, below);
                let a = (h - 1 + r.next_between(start.0, start.1)).max(0);
                let mut a1 = (h - 1 + r.next_between(start.0, start.1 - 1)).max(0);
                if a1 >= a {
                    a1 += 1;
                }
                let n = count.sample(r);
                let trunk = match n {
                    3 => h,
                    2.. => a.max(a1) + 1,
                    _ => a + 1,
                };
                for i in 0..trunk {
                    self.log(b, r, up(p, i));
                }
                if n == 3 {
                    out.push(attach(up(p, trunk), 0, false));
                }
                let d = random_horizontal(r);
                let branch = |b: &mut Build, r: Rand, d: Dir, from: i32| {
                    let double = from < trunk - 1;
                    let mut q = up(p, from);
                    let e = h - 1 + end.sample(r);
                    let far = double || e < from;
                    let len = length.sample(r) + far as i32;
                    let (dx, _, dz) = d.offset();
                    let goal = off(p, dx * len, e, dz * len);
                    let side = |s: u16| with_axis(s, axis_name(d));
                    for _ in 0..if far { 2 } else { 1 } {
                        q = rel(q, d);
                        self.log_with(b, r, q, side);
                    }
                    let v = if goal.y > q.y { Dir::Up } else { Dir::Down };
                    loop {
                        let dist = manhattan(q, goal);
                        if dist == 0 {
                            return attach(up(goal, 1), 0, false);
                        }
                        let f = (goal.y - q.y).abs() as f32 / dist as f32;
                        let vertical = r.next_f32() < f;
                        q = rel(q, if vertical { v } else { d });
                        if vertical {
                            self.log(b, r, q);
                        } else {
                            self.log_with(b, r, q, side);
                        }
                    }
                };
                out.push(branch(b, r, d, a));
                if n >= 2 {
                    out.push(branch(b, r, d.opposite(), a1));
                }
            }
        }
        out
    }

    fn fancy_trunk(
        &self,
        b: &mut Build,
        r: Rand,
        free: i32,
        p: BlockPos,
        out: &mut Vec<Attachment>,
    ) {
        let h = free + 2;
        let trunk = floor(h as f64 * 0.618);
        self.set_dirt(b, r, up(p, -1));
        let clusters = floor(1.382 + (h as f64 / 13.0).powi(2)).min(1);
        let trunk_top = p.y + trunk;
        let mut y = h - 5;
        let mut coords = vec![(up(p, y), trunk_top)];
        while y >= 0 {
            let f = tree_shape(h, y);
            if f >= 0.0 {
                for _ in 0..clusters {
                    let d2 = f as f64 * (r.next_f32() as f64 + 0.328);
                    let d3 = (r.next_f32() * 2.0) as f64 * PI;
                    let q = off(
                        p,
                        floor(d2 * d3.sin() + 0.5),
                        y - 1,
                        floor(d2 * d3.cos() + 0.5),
                    );
                    if self.limb(b, r, q, up(q, 5), false) {
                        let (dx, dz) = (p.x - q.x, p.z - q.z);
                        let d6 = q.y as f64 - ((dx * dx + dz * dz) as f64).sqrt() * 0.381;
                        let base = if d6 > trunk_top as f64 {
                            trunk_top
                        } else {
                            d6 as i32
                        };
                        if self.limb(b, r, BlockPos::new(p.x, base, p.z), q, false) {
                            coords.push((q, base));
                        }
                    }
                }
            }
            y -= 1;
        }
        self.limb(b, r, p, up(p, trunk), true);
        let trim = |y: i32| y as f64 >= h as f64 * 0.2;
        for (q, base) in &coords {
            let from = BlockPos::new(p.x, *base, p.z);
            if from != *q && trim(base - p.y) {
                self.limb(b, r, from, *q, true);
            }
        }
        for (q, base) in coords {
            if trim(base - p.y) {
                out.push(attach(q, 0, false));
            }
        }
    }

    fn limb(&self, b: &mut Build, r: Rand, from: BlockPos, to: BlockPos, modify: bool) -> bool {
        if !modify && from == to {
            return true;
        }
        let (dx, dy, dz) = (to.x - from.x, to.y - from.y, to.z - from.z);
        let steps = dx.abs().max(dy.abs()).max(dz.abs());
        let (fx, fy, fz) = (
            dx as f32 / steps as f32,
            dy as f32 / steps as f32,
            dz as f32 / steps as f32,
        );
        for i in 0..=steps {
            let c = |f: f32| (0.5 + i as f32 * f).floor() as i32;
            let q = off(from, c(fx), c(fy), c(fz));
            if modify {
                let (ax, az) = ((q.x - from.x).abs(), (q.z - from.z).abs());
                let m = ax.max(az);
                let axis = if m == 0 {
                    "y"
                } else if ax == m {
                    "x"
                } else {
                    "z"
                };
                self.log_with(b, r, q, |s| with_axis(s, axis));
            } else if !self.free(b.l, q) {
                return false;
            }
        }
        true
    }

    // -- foliage --------------------------------------------------------------------------------

    fn foliage_height(&self, r: Rand, height: i32) -> i32 {
        match &self.foliage.kind {
            FoliageKind::Blob(h)
            | FoliageKind::Bush(h)
            | FoliageKind::Fancy(h)
            | FoliageKind::MegaJungle(h) => *h,
            FoliageKind::Acacia => 0,
            FoliageKind::DarkOak => 4,
            FoliageKind::MegaPine(h) | FoliageKind::Pine(h) => h.sample(r),
            FoliageKind::Spruce(h) => (height - h.sample(r)).max(4),
            FoliageKind::RandomSpread { height, .. } | FoliageKind::Cherry { height, .. } => {
                height.sample(r)
            }
        }
    }

    fn try_leaf(&self, b: &mut Build, r: Rand, p: BlockPos) -> bool {
        if flag(b.l.get_block(p), "persistent") || !valid_tree_pos(b.l, p) {
            return false;
        }
        let mut s = self.foliage_provider.state(r, p);
        if prop(s, "waterlogged").is_some() {
            let c = b.l.get_block(p);
            s = setb(
                s,
                "waterlogged",
                state_bits::fluid_kind(c) == 1 && state_bits::fluid_source(c),
            );
        }
        b.leaf(p, s);
        true
    }

    /// `shouldSkipLocation` (coordinates are already folded).
    fn skip(&self, r: Rand, x: i32, y: i32, z: i32, range: i32, large: bool) -> bool {
        let corner = x == range && z == range;
        match &self.foliage.kind {
            FoliageKind::Blob(_) => corner && (r.next_int(2) == 0 || y == 0),
            FoliageKind::Bush(_) => corner && r.next_int(2) == 0,
            FoliageKind::Fancy(_) => {
                let q = |v: i32| (v as f32 + 0.5) * (v as f32 + 0.5);
                q(x) + q(z) > (range * range) as f32
            }
            FoliageKind::MegaJungle(_) | FoliageKind::MegaPine(_) => {
                x + z >= 7 || x * x + z * z > range * range
            }
            FoliageKind::Acacia => {
                if y == 0 {
                    (x > 1 || z > 1) && x != 0 && z != 0
                } else {
                    corner && range > 0
                }
            }
            FoliageKind::DarkOak => {
                if y == -1 && !large {
                    corner
                } else {
                    y == 1 && x + z > range * 2 - 2
                }
            }
            FoliageKind::Pine(_) | FoliageKind::Spruce(_) => corner && range > 0,
            FoliageKind::RandomSpread { .. } => false,
            FoliageKind::Cherry {
                wide, corner: hole, ..
            } => {
                if y == -1 && (x == range || z == range) && r.next_f32() < *wide {
                    return true;
                }
                if range > 2 {
                    corner || x + z > range * 2 - 2 && r.next_f32() < *hole
                } else {
                    corner && r.next_f32() < *hole
                }
            }
        }
    }

    fn row(&self, b: &mut Build, r: Rand, p: BlockPos, range: i32, y: i32, large: bool) {
        let e = large as i32;
        for x in -range..=range + e {
            for z in -range..=range + e {
                let skip = if matches!(self.foliage.kind, FoliageKind::DarkOak)
                    && y == 0
                    && large
                    && (x == -range || x >= range)
                    && (z == -range || z >= range)
                {
                    true
                } else {
                    let (ax, az) = if large {
                        (x.abs().min((x - 1).abs()), z.abs().min((z - 1).abs()))
                    } else {
                        (x.abs(), z.abs())
                    };
                    self.skip(r, ax, y, az, range, large)
                };
                if !skip {
                    self.try_leaf(b, r, off(p, x, y, z));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn hanging_row(
        &self,
        b: &mut Build,
        r: Rand,
        p: BlockPos,
        range: i32,
        y: i32,
        large: bool,
        chance: f32,
        extension: f32,
    ) {
        self.row(b, r, p, range, y, large);
        let e = large as i32;
        let log = up(p, -1);
        for d in Dir::HORIZONTAL {
            let cw = d.cw();
            let positive = matches!(cw, Dir::East | Dir::South);
            let n = if positive { range + e } else { range };
            let (cx, _, cz) = cw.offset();
            let (dx, _, dz) = d.offset();
            let mut q = off(p, cx * n - dx * range, y - 1, cz * n - dz * range);
            let mut i = -range;
            while i < range + e {
                if b.leaves.contains(&up(q, 1)) && self.extend(b, r, q, log, chance) {
                    self.extend(b, r, up(q, -1), log, extension);
                }
                i += 1;
                q = rel(q, d);
            }
        }
    }

    fn extend(&self, b: &mut Build, r: Rand, p: BlockPos, log: BlockPos, chance: f32) -> bool {
        manhattan(p, log) < 7 && r.next_f32() <= chance && self.try_leaf(b, r, p)
    }

    fn create_foliage(
        &self,
        b: &mut Build,
        r: Rand,
        a: Attachment,
        fh: i32,
        radius: i32,
        offset: i32,
    ) {
        let p = a.pos;
        let d = a.double;
        match &self.foliage.kind {
            FoliageKind::Blob(_) => {
                for y in (offset - fh..=offset).rev() {
                    self.row(b, r, p, (radius + a.radius - 1 - y / 2).max(0), y, d);
                }
            }
            FoliageKind::Bush(_) => {
                for y in (offset - fh..=offset).rev() {
                    self.row(b, r, p, radius + a.radius - 1 - y, y, d);
                }
            }
            FoliageKind::Fancy(_) => {
                for y in (offset - fh..=offset).rev() {
                    self.row(
                        b,
                        r,
                        p,
                        radius + (y != offset && y != offset - fh) as i32,
                        y,
                        d,
                    );
                }
            }
            FoliageKind::MegaJungle(_) => {
                let n = if d { fh } else { 1 + r.next_int(2) };
                for y in (offset - n..=offset).rev() {
                    self.row(b, r, p, radius + a.radius + 1 - y, y, d);
                }
            }
            FoliageKind::Acacia => {
                let q = up(p, offset);
                self.row(b, r, q, radius + a.radius, -1 - fh, d);
                self.row(b, r, q, radius - 1, -fh, d);
                self.row(b, r, q, radius + a.radius - 1, 0, d);
            }
            FoliageKind::DarkOak => {
                let q = up(p, offset);
                if d {
                    self.row(b, r, q, radius + 2, -1, d);
                    self.row(b, r, q, radius + 3, 0, d);
                    self.row(b, r, q, radius + 2, 1, d);
                    if r.next_bool() {
                        self.row(b, r, q, radius, 2, d);
                    }
                } else {
                    self.row(b, r, q, radius + 2, -1, d);
                    self.row(b, r, q, radius + 1, 0, d);
                }
            }
            FoliageKind::MegaPine(_) => {
                let mut last = 0;
                for y in p.y - fh + offset..=p.y + offset {
                    let n = p.y - y;
                    let w = radius + a.radius + (n as f32 / fh as f32 * 3.5).floor() as i32;
                    let w1 = if n > 0 && w == last && (y & 1) == 0 {
                        w + 1
                    } else {
                        w
                    };
                    self.row(b, r, BlockPos::new(p.x, y, p.z), w1, 0, d);
                    last = w;
                }
            }
            FoliageKind::Pine(_) => {
                let mut w = 0;
                for y in (offset - fh..=offset).rev() {
                    self.row(b, r, p, w, y, d);
                    if w >= 1 && y == offset - fh + 1 {
                        w -= 1;
                    } else if w < radius + a.radius {
                        w += 1;
                    }
                }
            }
            FoliageKind::Spruce(_) => {
                let mut w = r.next_int(2);
                let (mut max, mut min) = (1, 0);
                for y in (-fh..=offset).rev() {
                    self.row(b, r, p, w, y, d);
                    if w >= max {
                        w = min;
                        min = 1;
                        max = (max + 1).min(radius + a.radius);
                    } else {
                        w += 1;
                    }
                }
            }
            FoliageKind::RandomSpread { attempts, .. } => {
                for _ in 0..*attempts {
                    let x = r.next_int(radius) - r.next_int(radius);
                    let y = r.next_int(fh) - r.next_int(fh);
                    let z = r.next_int(radius) - r.next_int(radius);
                    self.try_leaf(b, r, off(p, x, y, z));
                }
            }
            FoliageKind::Cherry {
                hanging, extension, ..
            } => {
                let q = up(p, offset);
                let w = radius + a.radius - 1;
                self.row(b, r, q, w - 2, fh - 3, d);
                self.row(b, r, q, w - 1, fh - 4, d);
                for y in (0..=fh - 5).rev() {
                    self.row(b, r, q, w, y, d);
                }
                self.hanging_row(b, r, q, w, -1, d, *hanging, *extension);
                self.hanging_row(b, r, q, w - 1, -2, d, *hanging, *extension);
            }
        }
    }

    // -- roots ----------------------------------------------------------------------------------

    fn can_root(&self, l: &dyn WorldGenLevel, rt: &Roots, p: BlockPos) -> bool {
        valid_tree_pos(l, p) || rt.through.has(l.get_block(p))
    }

    fn place_roots(
        &self,
        b: &mut Build,
        r: Rand,
        p: BlockPos,
        origin: BlockPos,
        rt: &Roots,
    ) -> bool {
        let mut q = p;
        while q.y < origin.y {
            if !self.can_root(b.l, rt, q) {
                return false;
            }
            q = up(q, 1);
        }
        let mut list = vec![up(origin, -1)];
        for d in Dir::HORIZONTAL {
            let q = rel(origin, d);
            let mut roots = Vec::new();
            if !self.simulate_roots(b.l, r, rt, q, d, origin, &mut roots, 0) {
                return false;
            }
            list.extend(roots);
            list.push(q);
        }
        for q in list {
            if rt.muddy_in.has(b.l.get_block(q)) {
                let s = rt.muddy.state(r, q);
                let s = waterlog(b.l, q, s);
                b.root(q, s);
            } else if self.can_root(b.l, rt, q) {
                let s = rt.provider.state(r, q);
                let s = waterlog(b.l, q, s);
                b.root(q, s);
                if let Some((above, chance)) = &rt.above {
                    let a = up(q, 1);
                    if r.next_f32() < *chance && blocks::is_air(b.l.get_block(a)) {
                        let s = above.state(r, a);
                        let s = waterlog(b.l, a, s);
                        b.root(a, s);
                    }
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn simulate_roots(
        &self,
        l: &dyn WorldGenLevel,
        r: Rand,
        rt: &Roots,
        p: BlockPos,
        d: Dir,
        origin: BlockPos,
        roots: &mut Vec<BlockPos>,
        len: i32,
    ) -> bool {
        if len == rt.max_length || roots.len() as i32 > rt.max_length {
            return false;
        }
        let below = up(p, -1);
        let side = rel(p, d);
        let dist = manhattan(p, origin);
        let w = rt.max_width;
        let next: Vec<BlockPos> = if dist > w - 3 && dist <= w {
            if r.next_f32() < rt.skew {
                vec![below, up(side, -1)]
            } else {
                vec![below]
            }
        } else if dist > w || r.next_f32() < rt.skew {
            vec![below]
        } else if r.next_bool() {
            vec![side]
        } else {
            vec![below]
        };
        for q in next {
            if self.can_root(l, rt, q) {
                roots.push(q);
                if !self.simulate_roots(l, r, rt, q, d, origin, roots, len + 1) {
                    return false;
                }
            }
        }
        true
    }
}

fn tree_shape(h: i32, y: i32) -> f32 {
    if (y as f32) < h as f32 * 0.3 {
        return -1.0;
    }
    let f = h as f32 / 2.0;
    let f1 = f - y as f32;
    let mut s = (f * f - f1 * f1).sqrt();
    if f1 == 0.0 {
        s = f;
    } else if f1.abs() >= f {
        return 0.0;
    }
    s * 0.5
}

/// `TreeFeature.updateLeaves` + `StructureTemplate.updateShapeAtEdge`.
fn update_leaves(
    l: &mut dyn WorldGenLevel,
    lo: BlockPos,
    hi: BlockPos,
    logs: &PosSet,
    deco: &[BlockPos],
    roots: &PosSet,
) {
    let inside = |p: &BlockPos| {
        (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y) && (lo.z..=hi.z).contains(&p.z)
    };
    let mut shape = Shape::new(lo, hi);
    for p in deco.iter().chain(roots.iter()) {
        shape.fill(*p);
    }
    // A position may wait in several sets; it is then written once per set, so the larger
    // distance wins. That quirk depends on the hash iteration order.
    let mut queues: [PosSet; 7] = Default::default();
    for p in logs.iter() {
        queues[0].insert(*p);
    }
    let mut i = 0;
    while i < 7 {
        let Some(p) = queues[i].pop_first() else {
            i += 1;
            continue;
        };
        if !inside(&p) {
            continue;
        }
        if i != 0 {
            let s = l.get_block(p);
            l.set_block(p, seti(s, "distance", i as u8), 19);
        }
        shape.fill(p);
        for d in Dir::ALL {
            let q = rel(p, d);
            if inside(&q) && !shape.full(q) {
                let s = l.get_block(q);
                let dist = if is_log(s) {
                    0
                } else if let Some(v) = prop(s, "distance").and_then(|v| v.parse::<usize>().ok()) {
                    v
                } else {
                    continue;
                };
                let m = dist.min(i + 1);
                if m < 7 {
                    queues[m].insert(q);
                    i = i.min(m);
                }
            }
        }
    }
    update_shape_at_edge(l, 3, &shape);
}

/// `BitSetDiscreteVoxelShape` over a block box.
pub struct Shape {
    lo: BlockPos,
    size: [i32; 3],
    bits: Vec<bool>,
}

impl Shape {
    pub fn new(lo: BlockPos, hi: BlockPos) -> Self {
        let size = [hi.x - lo.x + 1, hi.y - lo.y + 1, hi.z - lo.z + 1];
        Shape {
            lo,
            size,
            bits: vec![false; (size[0] * size[1] * size[2]) as usize],
        }
    }

    fn at(&self, x: i32, y: i32, z: i32) -> usize {
        ((x * self.size[1] + y) * self.size[2] + z) as usize
    }

    pub fn fill(&mut self, p: BlockPos) {
        let (x, y, z) = (p.x - self.lo.x, p.y - self.lo.y, p.z - self.lo.z);
        if (0..self.size[0]).contains(&x)
            && (0..self.size[1]).contains(&y)
            && (0..self.size[2]).contains(&z)
        {
            let i = self.at(x, y, z);
            self.bits[i] = true;
        }
    }

    pub fn full(&self, p: BlockPos) -> bool {
        self.bits[self.at(p.x - self.lo.x, p.y - self.lo.y, p.z - self.lo.z)]
    }

    /// `forAllFaces`: per axis Z, Y, X (`AxisCycle` NONE, FORWARD, BACKWARD).
    pub fn faces(&self) -> Vec<(Dir, BlockPos)> {
        let mut out = Vec::new();
        // (scan axis, outer axis, middle axis, negative face, positive face)
        for (axis, a, b, neg, pos) in [
            (2usize, 0usize, 1usize, Dir::North, Dir::South),
            (1, 2, 0, Dir::Down, Dir::Up),
            (0, 1, 2, Dir::West, Dir::East),
        ] {
            for i in 0..self.size[a] {
                for j in 0..self.size[b] {
                    let mut inside = false;
                    for k in 0..=self.size[axis] {
                        let cell = |k: i32| {
                            let mut c = [0; 3];
                            c[a] = i;
                            c[b] = j;
                            c[axis] = k;
                            c
                        };
                        let c = cell(k);
                        let full = k != self.size[axis] && self.bits[self.at(c[0], c[1], c[2])];
                        if !inside && full {
                            out.push((neg, off(self.lo, c[0], c[1], c[2])));
                        }
                        if inside && !full {
                            let c = cell(k - 1);
                            out.push((pos, off(self.lo, c[0], c[1], c[2])));
                        }
                        inside = full;
                    }
                }
            }
        }
        out
    }
}

/// `StructureTemplate.updateShapeAtEdge`.
pub fn update_shape_at_edge(l: &mut dyn WorldGenLevel, flags: u32, shape: &Shape) {
    for (d, p) in shape.faces() {
        let q = rel(p, d);
        let s = l.get_block(p);
        let n = l.get_block(q);
        let s1 = crate::vredstone::update_shape(l, p, s, d, q, n);
        if s1 != s {
            l.set_block(p, s1, flags & !1);
        }
        let n1 = crate::vredstone::update_shape(l, q, n, d.opposite(), p, s1);
        if n1 != n {
            l.set_block(q, n1, flags & !1);
        }
    }
}

/// `FallenTreeConfiguration`.
pub struct FallenTree {
    trunk: StateP,
    length: IntP,
    stump: Vec<Decorator>,
    log: Vec<Decorator>,
}

impl FallenTree {
    pub fn parse(c: &'static Value) -> Self {
        let d = |k: &str| {
            c[k].as_array()
                .unwrap()
                .iter()
                .map(Decorator::parse)
                .collect()
        };
        FallenTree {
            trunk: StateP::parse(&c["trunk_provider"]),
            length: IntP::parse(&c["log_length"]),
            stump: d("stump_decorators"),
            log: d("log_decorators"),
        }
    }

    fn put(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, f: impl Fn(u16) -> u16) {
        let s = f(self.trunk.state(r, p));
        l.set_block(p, s, 3);
        mark_above(l, p);
    }

    fn decorate(l: &mut dyn WorldGenLevel, r: Rand, logs: &PosSet, list: &[Decorator]) {
        if !list.is_empty() {
            let none = PosSet::default();
            let mut c = Context::new(l, r, logs, &none, &none);
            for d in list {
                d.place(&mut c);
            }
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        self.put(l, r, p, |s| s);
        let mut set = PosSet::default();
        set.insert(p);
        Self::decorate(l, r, &set, &self.stump);
        let d = random_horizontal(r);
        let len = self.length.sample(r) - 2;
        let (dx, _, dz) = d.offset();
        let n = 2 + r.next_int(2);
        let mut q = off(p, dx * n, 1, dz * n);
        let ground =
            |l: &dyn WorldGenLevel, q: BlockPos| face_sturdy(l.get_block(up(q, -1)), Dir::Up);
        for _ in 0..6 {
            if valid_tree_pos(l, q) && ground(l, q) {
                break;
            }
            q = up(q, -1);
        }
        let mut gap = 0;
        for i in 0..len {
            let c = off(q, dx * i, 0, dz * i);
            if !valid_tree_pos(l, c) {
                return true;
            }
            if !ground(l, c) {
                gap += 1;
                if gap > 2 {
                    return true;
                }
            } else {
                gap = 0;
            }
        }
        let mut set = PosSet::default();
        for i in 0..len {
            let c = off(q, dx * i, 0, dz * i);
            self.put(l, r, c, |s| with_axis(s, axis_name(d)));
            set.insert(c);
        }
        Self::decorate(l, r, &set, &self.log);
        true
    }
}

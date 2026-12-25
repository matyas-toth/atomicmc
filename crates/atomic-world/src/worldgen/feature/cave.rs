//! Underground features: vegetation patches, geodes, dripstone, root systems, multiface growth
//! and monster rooms.

use super::super::data::{block_state, f32_of, f64_of, i32_of, strip};
use super::super::level::{
    HeightmapKind, PosSet, Rand, WorldGenLevel, between, empty, off, shuffle, up,
};
use super::super::noise::{NormalNoise, clamped_map, floor};
use super::super::providers::{FloatP, IntP};
use super::super::random::WorldgenRandom;
use super::config::{BlockSet, Predicate, StateP};
use super::{Placed, is_water, solid, st};
use crate::behavior::{self, can_survive};
use crate::blocks;
use crate::placement::{mth_cos, mth_sin};
use crate::vredstone::{Dir, bname, face_sturdy, flag, prop, rel, set, setb};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use serde_json::Value;
use std::sync::Arc;

/// `VegetationPatchConfiguration`.
pub struct VegetationPatch {
    replaceable: BlockSet,
    ground: StateP,
    feature: Arc<Placed>,
    ceiling: bool,
    depth: IntP,
    extra_bottom: f32,
    range: i32,
    chance: f32,
    radius: IntP,
    extra_edge: f32,
    waterlogged: bool,
}

impl VegetationPatch {
    pub fn parse(c: &'static Value, feature: Arc<Placed>, waterlogged: bool) -> Self {
        VegetationPatch {
            replaceable: BlockSet::parse(&c["replaceable"]),
            ground: StateP::parse(&c["ground_state"]),
            feature,
            ceiling: c["surface"] == "ceiling",
            depth: IntP::parse(&c["depth"]),
            extra_bottom: f32_of(&c["extra_bottom_block_chance"]),
            range: i32_of(&c["vertical_range"]),
            chance: f32_of(&c["vegetation_chance"]),
            radius: IntP::parse(&c["xz_radius"]),
            extra_edge: f32_of(&c["extra_edge_column_chance"]),
            waterlogged,
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let dir = if self.ceiling { Dir::Up } else { Dir::Down };
        let rx = self.radius.sample(r) + 1;
        let rz = self.radius.sample(r) + 1;
        let mut set = PosSet::default();
        for x in -rx..=rx {
            let ex = x.abs() == rx;
            for z in -rz..=rz {
                let ez = z.abs() == rz;
                if ex && ez
                    || (ex || ez) && (self.extra_edge == 0.0 || r.next_f32() > self.extra_edge)
                {
                    continue;
                }
                let mut q = off(p, x, 0, z);
                let mut i = 0;
                while empty(l, q) && i < self.range {
                    q = rel(q, dir);
                    i += 1;
                }
                i = 0;
                while !empty(l, q) && i < self.range {
                    q = rel(q, dir.opposite());
                    i += 1;
                }
                let g = rel(q, dir);
                if empty(l, q) && face_sturdy(l.get_block(g), dir.opposite()) {
                    let d = self.depth.sample(r);
                    let extra = self.extra_bottom > 0.0 && r.next_f32() < self.extra_bottom;
                    if self.place_ground(l, r, g, d + extra as i32, dir) {
                        set.insert(g);
                    }
                }
            }
        }
        if self.waterlogged {
            let mut inner = PosSet::default();
            for q in set.iter_order() {
                let exposed = [Dir::North, Dir::East, Dir::South, Dir::West, Dir::Down]
                    .iter()
                    .any(|d| !face_sturdy(l.get_block(rel(q, *d)), d.opposite()));
                if !exposed {
                    inner.insert(q);
                }
            }
            for q in inner.iter_order() {
                l.set_block(q, st("water"), 2);
            }
            set = inner;
        }
        for q in set.iter_order() {
            if self.chance > 0.0 && r.next_f32() < self.chance {
                // The waterlogged variant passes `pos.below()`, i.e. plants grow in the water block.
                let at = if self.waterlogged {
                    q
                } else {
                    rel(q, dir.opposite())
                };
                if self.feature.place(l, r, at, None) && self.waterlogged {
                    let s = l.get_block(q);
                    if prop(s, "waterlogged") == Some("false") {
                        l.set_block(q, setb(s, "waterlogged", true), 2);
                    }
                }
            }
        }
        !set.is_empty()
    }

    fn place_ground(
        &self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        mut p: BlockPos,
        depth: i32,
        dir: Dir,
    ) -> bool {
        for i in 0..depth {
            let s = self.ground.state(r, p);
            let c = l.get_block(p);
            if atomic_data::state_to_block_id(s) != atomic_data::state_to_block_id(c) {
                if !self.replaceable.has(c) {
                    return i != 0;
                }
                l.set_block(p, s, 2);
                p = rel(p, dir);
            }
        }
        true
    }
}

/// `GeodeConfiguration`.
pub struct Geode {
    filling: StateP,
    inner: StateP,
    alternate: StateP,
    middle: StateP,
    outer: StateP,
    placements: Vec<u16>,
    cannot_replace: BlockSet,
    invalid: BlockSet,
    layers: [f64; 4],
    crack_chance: f64,
    crack_size: f64,
    crack_offset: i32,
    potential: f64,
    alternate_chance: f64,
    require_alternate: bool,
    wall: IntP,
    points: IntP,
    point_offset: IntP,
    min: i32,
    max: i32,
    noise: f64,
    invalid_threshold: i32,
}

impl Geode {
    pub fn parse(c: &'static Value) -> Self {
        let b = &c["blocks"];
        let p = |k: &str| StateP::parse(&b[k]);
        let k = &c["crack"];
        Geode {
            filling: p("filling_provider"),
            inner: p("inner_layer_provider"),
            alternate: p("alternate_inner_layer_provider"),
            middle: p("middle_layer_provider"),
            outer: p("outer_layer_provider"),
            placements: b["inner_placements"]
                .as_array()
                .unwrap()
                .iter()
                .map(block_state)
                .collect(),
            cannot_replace: BlockSet::parse(&b["cannot_replace"]),
            invalid: BlockSet::parse(&b["invalid_blocks"]),
            layers: ["filling", "inner_layer", "middle_layer", "outer_layer"]
                .map(|n| f64_of(&c["layers"][n])),
            crack_chance: f64_of(&k["generate_crack_chance"]),
            crack_size: f64_of(&k["base_crack_size"]),
            crack_offset: i32_of(&k["crack_point_offset"]),
            potential: f64_of(&c["use_potential_placements_chance"]),
            alternate_chance: f64_of(&c["use_alternate_layer0_chance"]),
            require_alternate: c["placements_require_layer0_alternate"] == true,
            wall: IntP::parse(&c["outer_wall_distance"]),
            points: IntP::parse(&c["distribution_points"]),
            point_offset: IntP::parse(&c["point_offset"]),
            min: i32_of(&c["min_gen_offset"]),
            max: i32_of(&c["max_gen_offset"]),
            noise: f64_of(&c["noise_multiplier"]),
            invalid_threshold: i32_of(&c["invalid_blocks_threshold"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let n = self.points.sample(r);
        let noise = NormalNoise::new(&mut WorldgenRandom::legacy(l.seed()), -4, &[1.0]);
        let d = n as f64 / self.wall.max() as f64;
        let inv = |v: f64| 1.0 / v.sqrt();
        let fill = inv(self.layers[0]);
        let inner = inv(self.layers[1] + d);
        let middle = inv(self.layers[2] + d);
        let outer = inv(self.layers[3] + d);
        let crack = inv(self.crack_size + r.next_f64() / 2.0 + if n > 3 { d } else { 0.0 });
        let cracked = (r.next_f32() as f64) < self.crack_chance;
        let mut points = Vec::new();
        let mut bad = 0;
        for _ in 0..n {
            let (a, b, c) = (
                self.wall.sample(r),
                self.wall.sample(r),
                self.wall.sample(r),
            );
            let q = off(p, a, b, c);
            let s = l.get_block(q);
            if blocks::is_air(s) || self.invalid.has(s) {
                bad += 1;
                if bad > self.invalid_threshold {
                    return false;
                }
            }
            points.push((q, self.point_offset.sample(r)));
        }
        let mut cracks = Vec::new();
        if cracked {
            let side = r.next_int(4);
            let w = n * 2 + 1;
            let (x, z) = match side {
                0 => (w, 0),
                1 => (0, w),
                2 => (w, w),
                _ => (0, 0),
            };
            for y in [7, 5, 1] {
                cracks.push(off(p, x, y, z));
            }
        }
        let dist = |a: BlockPos, b: BlockPos| {
            let (x, y, z) = ((a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64);
            x * x + y * y + z * z
        };
        let mut spots = Vec::new();
        for q in between(
            off(p, self.min, self.min, self.min),
            off(p, self.max, self.max, self.max),
        ) {
            let v = noise.get(q.x as f64, q.y as f64, q.z as f64) * self.noise;
            let mut shell = 0.0;
            for (c, o) in &points {
                shell += 1.0 / (dist(q, *c) + *o as f64).sqrt() + v;
            }
            let mut gap = 0.0;
            for c in &cracks {
                gap += 1.0 / (dist(q, *c) + self.crack_offset as f64).sqrt() + v;
            }
            if shell < outer {
                continue;
            }
            if cracked && gap >= crack && shell < fill {
                self.safe_set(l, q, 0);
                for e in Dir::ALL {
                    let a = rel(q, e);
                    let f = crate::fluids::Fluid::of(l.get_block(a));
                    if !f.is_empty() {
                        l.schedule_fluid(a, f.type_id(), 0);
                    }
                }
            } else if shell >= fill {
                let s = self.filling.state(r, q);
                self.safe_set(l, q, s);
            } else if shell >= inner {
                let alt = (r.next_f32() as f64) < self.alternate_chance;
                let s = if alt {
                    self.alternate.state(r, q)
                } else {
                    self.inner.state(r, q)
                };
                self.safe_set(l, q, s);
                if (!self.require_alternate || alt) && (r.next_f32() as f64) < self.potential {
                    spots.push(q);
                }
            } else if shell >= middle {
                let s = self.middle.state(r, q);
                self.safe_set(l, q, s);
            } else {
                let s = self.outer.state(r, q);
                self.safe_set(l, q, s);
            }
        }
        for q in spots {
            let mut s = self.placements[r.next_int(self.placements.len() as i32) as usize];
            for d in Dir::ALL {
                if prop(s, "facing").is_some() {
                    s = set(s, "facing", d.name());
                }
                let a = rel(q, d);
                let c = l.get_block(a);
                if prop(s, "waterlogged").is_some() {
                    s = setb(s, "waterlogged", state_bits::fluid_source(c));
                }
                if blocks::is_air(c) || is_water(c) && state_bits::fluid_amount(c) == 8 {
                    self.safe_set(l, a, s);
                    break;
                }
            }
        }
        true
    }

    fn safe_set(&self, l: &mut dyn WorldGenLevel, p: BlockPos, s: u16) {
        if !self.cannot_replace.has(l.get_block(p)) {
            l.set_block(p, s, 2);
        }
    }
}

// -- dripstone ----------------------------------------------------------------------------------

struct DripTags {
    replaceable: BlockSet,
    stone: BlockSet,
}

fn drip_tags() -> &'static DripTags {
    static T: std::sync::OnceLock<DripTags> = std::sync::OnceLock::new();
    T.get_or_init(|| DripTags {
        replaceable: BlockSet::tag("dripstone_replaceable_blocks"),
        stone: BlockSet::tag("base_stone_overworld"),
    })
}

fn open_or_water(s: u16) -> bool {
    blocks::is_air(s) || is_water(s)
}

fn is_lava(s: u16) -> bool {
    bname(s) == "lava"
}

fn drip_base(s: u16) -> bool {
    bname(s) == "dripstone_block" || drip_tags().replaceable.has(s)
}

fn drip_block(l: &mut dyn WorldGenLevel, p: BlockPos) -> bool {
    if drip_tags().replaceable.has(l.get_block(p)) {
        l.set_block(p, st("dripstone_block"), 2);
        true
    } else {
        false
    }
}

/// `DripstoneUtils.growPointedDripstone`.
fn grow(l: &mut dyn WorldGenLevel, p: BlockPos, d: Dir, h: i32, merge: bool) {
    if !drip_base(l.get_block(rel(p, d.opposite()))) {
        return;
    }
    let mut parts = Vec::new();
    if h >= 3 {
        parts.push("base");
        parts.extend(std::iter::repeat_n("middle", (h - 3) as usize));
    }
    if h >= 2 {
        parts.push("frustum");
    }
    if h >= 1 {
        parts.push(if merge { "tip_merge" } else { "tip" });
    }
    let mut q = p;
    for t in parts {
        let s = set(
            set(st("pointed_dripstone"), "vertical_direction", d.name()),
            "thickness",
            t,
        );
        let wet = state_bits::fluid_kind(l.get_block(q)) == 1;
        l.set_block(q, setb(s, "waterlogged", wet), 2);
        q = rel(q, d);
    }
}

/// `Column.scan`: `(floor, ceiling)`.
fn scan(
    l: &dyn WorldGenLevel,
    p: BlockPos,
    max: i32,
    inside: impl Fn(u16) -> bool,
    tip: impl Fn(u16) -> bool,
) -> Option<(Option<i32>, Option<i32>)> {
    if !inside(l.get_block(p)) {
        return None;
    }
    let go = |d: i32| {
        let mut q = p;
        let mut i = 1;
        while i < max && inside(l.get_block(q)) {
            q = up(q, d);
            i += 1;
        }
        tip(l.get_block(q)).then_some(q.y)
    };
    let ceiling = go(1);
    Some((go(-1), ceiling))
}

/// `DripstoneClusterConfiguration`.
pub struct DripstoneCluster {
    range: i32,
    height: IntP,
    radius: IntP,
    max_diff: i32,
    deviation: i32,
    thickness: IntP,
    density: FloatP,
    wetness: FloatP,
    column_chance: f32,
    edge: i32,
    center: i32,
}

impl DripstoneCluster {
    pub fn parse(c: &'static Value) -> Self {
        DripstoneCluster {
            range: i32_of(&c["floor_to_ceiling_search_range"]),
            height: IntP::parse(&c["height"]),
            radius: IntP::parse(&c["radius"]),
            max_diff: i32_of(&c["max_stalagmite_stalactite_height_diff"]),
            deviation: i32_of(&c["height_deviation"]),
            thickness: IntP::parse(&c["dripstone_block_layer_thickness"]),
            density: FloatP::parse(&c["density"]),
            wetness: FloatP::parse(&c["wetness"]),
            column_chance: f32_of(&c["chance_of_dripstone_column_at_max_distance_from_center"]),
            edge: i32_of(&c["max_distance_from_edge_affecting_chance_of_dripstone_column"]),
            center: i32_of(&c["max_distance_from_center_affecting_height_bias"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        if !open_or_water(l.get_block(p)) {
            return false;
        }
        let h = self.height.sample(r);
        let wet = self.wetness.sample(r);
        let density = self.density.sample(r);
        let rx = self.radius.sample(r);
        let rz = self.radius.sample(r);
        for x in -rx..=rx {
            for z in -rz..=rz {
                let m = (rx - x.abs()).min(rz - z.abs()) as f32;
                // Mth.clampedMap(float...)
                let t = (m - 0.0) / (self.edge as f32 - 0.0);
                let chance = if t < 0.0 {
                    self.column_chance
                } else if t > 1.0 {
                    1.0
                } else {
                    self.column_chance + t * (1.0 - self.column_chance)
                };
                self.column(l, r, off(p, x, 0, z), x, z, wet, chance as f64, h, density);
            }
        }
        true
    }

    fn drip_height(&self, r: Rand, x: i32, z: i32, density: f32, h: i32) -> i32 {
        if r.next_f32() > density {
            return 0;
        }
        let i = x.abs() + z.abs();
        let mean = clamped_map(i as f64, 0.0, self.center as f64, h as f64 / 2.0, 0.0) as f32;
        (mean + r.next_gaussian() as f32 * self.deviation as f32).clamp(0.0, h as f32) as i32
    }

    #[allow(clippy::too_many_arguments)]
    fn column(
        &self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        p: BlockPos,
        x: i32,
        z: i32,
        wet: f32,
        chance: f64,
        h: i32,
        density: f32,
    ) {
        let Some((mut fl, ceil)) = scan(l, p, self.range, open_or_water, |s| !open_or_water(s))
        else {
            return;
        };
        if fl.is_none() && ceil.is_none() {
            return;
        }
        let at = |y: i32| BlockPos::new(p.x, y, p.z);
        let pool = r.next_f32() < wet;
        if pool
            && let Some(y) = fl
            && self.can_pool(l, at(y))
        {
            fl = Some(y - 1);
            l.set_block(at(y), st("water"), 2);
        }
        let top = r.next_f64() < chance;
        let mut down = 0;
        if let Some(c) = ceil
            && top
            && !is_lava(l.get_block(at(c)))
        {
            let n = self.thickness.sample(r);
            replace_column(l, at(c), n, Dir::Up);
            let m = fl.map_or(h, |f| h.min(c - f));
            down = self.drip_height(r, x, z, density, m);
        }
        let bottom = r.next_f64() < chance;
        let mut upward = 0;
        if let Some(f) = fl
            && bottom
            && !is_lava(l.get_block(at(f)))
        {
            let n = self.thickness.sample(r);
            replace_column(l, at(f), n, Dir::Down);
            upward = if ceil.is_some() {
                (down + r.next_between(-self.max_diff, self.max_diff)).max(0)
            } else {
                self.drip_height(r, x, z, density, h)
            };
        }
        if let (Some(c), Some(f)) = (ceil, fl)
            && c - down <= f + upward
        {
            let hi = (c - down).max(f + 1);
            let lo = (f + upward).min(c - 1);
            let m = r.next_between(hi, lo + 1);
            down = c - m;
            upward = m - 1 - f;
        }
        let height = match (ceil, fl) {
            (Some(c), Some(f)) => Some(c - f - 1),
            _ => None,
        };
        let merge = r.next_bool() && down > 0 && upward > 0 && height == Some(down + upward);
        if let Some(c) = ceil {
            grow(l, at(c - 1), Dir::Down, down, merge);
        }
        if let Some(f) = fl {
            grow(l, at(f + 1), Dir::Up, upward, merge);
        }
    }

    fn can_pool(&self, l: &dyn WorldGenLevel, p: BlockPos) -> bool {
        if matches!(
            bname(l.get_block(p)),
            "water" | "dripstone_block" | "pointed_dripstone"
        ) || state_bits::fluid_kind(l.get_block(up(p, 1))) == 1
        {
            return false;
        }
        let ok = |q: BlockPos| {
            let s = l.get_block(q);
            drip_tags().stone.has(s) || state_bits::fluid_kind(s) == 1
        };
        Dir::HORIZONTAL.iter().all(|d| ok(rel(p, *d))) && ok(up(p, -1))
    }
}

fn replace_column(l: &mut dyn WorldGenLevel, p: BlockPos, n: i32, d: Dir) {
    let mut q = p;
    for _ in 0..n {
        if !drip_block(l, q) {
            return;
        }
        q = rel(q, d);
    }
}

/// `PointedDripstoneFeature`; chances: taller, directional, radius 2, radius 3.
pub fn pointed_dripstone(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, c: &[f32; 4]) -> bool {
    let above = drip_base(l.get_block(up(p, 1)));
    let below = drip_base(l.get_block(up(p, -1)));
    let tip = match (above, below) {
        (true, true) => {
            if r.next_bool() {
                Dir::Down
            } else {
                Dir::Up
            }
        }
        (true, false) => Dir::Down,
        (false, true) => Dir::Up,
        _ => return false,
    };
    let base = rel(p, tip.opposite());
    drip_block(l, base);
    for d in Dir::HORIZONTAL {
        if r.next_f32() <= c[1] {
            let a = rel(base, d);
            drip_block(l, a);
            if r.next_f32() <= c[2] {
                let b = rel(a, Dir::ALL[r.next_int(6) as usize]);
                drip_block(l, b);
                if r.next_f32() <= c[3] {
                    let e = rel(b, Dir::ALL[r.next_int(6) as usize]);
                    drip_block(l, e);
                }
            }
        }
    }
    let tall = r.next_f32() < c[0] && open_or_water(l.get_block(rel(p, tip)));
    grow(l, p, tip, if tall { 2 } else { 1 }, false);
    true
}

/// `LargeDripstoneConfiguration`.
pub struct LargeDripstone {
    range: i32,
    radius: (i32, i32),
    scale: FloatP,
    ratio: f32,
    down_blunt: FloatP,
    up_blunt: FloatP,
    wind: FloatP,
    min_wind_radius: i32,
    min_wind_blunt: f32,
}

struct Spike {
    root: BlockPos,
    up: bool,
    radius: i32,
    blunt: f64,
    scale: f64,
}

type Wind = Option<(i32, f64, f64)>;

fn windy(w: &Wind, p: BlockPos) -> BlockPos {
    match w {
        None => p,
        Some((y, x, z)) => {
            let i = (y - p.y) as f64;
            off(p, floor(x * i), 0, floor(z * i))
        }
    }
}

impl Spike {
    fn height(&self, radius: f32) -> i32 {
        let r = (radius as f64).max(self.blunt);
        let d1 = r / self.radius as f64 * 0.384;
        let d2 = 0.75 * d1.powf(1.333_333_333_333_333_3);
        let d3 = d1.powf(0.666_666_666_666_666_6);
        let d4 = 0.333_333_333_333_333_3 * d1.ln();
        let d5 = (self.scale * (d2 - d3 - d4)).max(0.0);
        (d5 / 0.384 * self.radius as f64) as i32
    }

    fn embed(&mut self, l: &dyn WorldGenLevel, w: &Wind) -> bool {
        while self.radius > 1 {
            let mut q = self.root;
            let n = self.height(0.0).min(10);
            for _ in 0..n {
                if is_lava(l.get_block(q)) {
                    return false;
                }
                if embedded(l, windy(w, q), self.radius) {
                    self.root = q;
                    return true;
                }
                q = up(q, if self.up { -1 } else { 1 });
            }
            self.radius /= 2;
        }
        false
    }

    fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, w: &Wind) {
        let block = st("dripstone_block");
        for x in -self.radius..=self.radius {
            for z in -self.radius..=self.radius {
                let d = ((x * x + z * z) as f32).sqrt();
                if d > self.radius as f32 {
                    continue;
                }
                let mut h = self.height(d);
                if h <= 0 {
                    continue;
                }
                if (r.next_f32() as f64) < 0.2 {
                    h = (h as f32 * (r.next_f32() * (1.0 - 0.8) + 0.8)) as i32;
                }
                let mut q = off(self.root, x, 0, z);
                let mut open = false;
                let top = if self.up {
                    l.height(HeightmapKind::WorldSurfaceWg, q.x, q.z)
                } else {
                    i32::MAX
                };
                let mut i = 0;
                while i < h && q.y < top {
                    let c = windy(w, q);
                    let s = l.get_block(c);
                    if open_or_water(s) || is_lava(s) {
                        open = true;
                        l.set_block(c, block, 2);
                    } else if open && drip_tags().stone.has(s) {
                        break;
                    }
                    q = up(q, if self.up { 1 } else { -1 });
                    i += 1;
                }
            }
        }
    }
}

fn embedded(l: &dyn WorldGenLevel, p: BlockPos, radius: i32) -> bool {
    let open = |q: BlockPos| {
        let s = l.get_block(q);
        open_or_water(s) || is_lava(s)
    };
    if open(p) {
        return false;
    }
    let step = 6.0 / radius as f32;
    let mut f = 0.0f32;
    while f < std::f32::consts::PI * 2.0 {
        if open(off(
            p,
            (mth_cos(f) * radius as f32) as i32,
            0,
            (mth_sin(f) * radius as f32) as i32,
        )) {
            return false;
        }
        f += step;
    }
    true
}

impl LargeDripstone {
    pub fn parse(c: &'static Value) -> Self {
        let r = &c["column_radius"];
        LargeDripstone {
            range: i32_of(&c["floor_to_ceiling_search_range"]),
            radius: (i32_of(&r["min_inclusive"]), i32_of(&r["max_inclusive"])),
            scale: FloatP::parse(&c["height_scale"]),
            ratio: f32_of(&c["max_column_radius_to_cave_height_ratio"]),
            down_blunt: FloatP::parse(&c["stalactite_bluntness"]),
            up_blunt: FloatP::parse(&c["stalagmite_bluntness"]),
            wind: FloatP::parse(&c["wind_speed"]),
            min_wind_radius: i32_of(&c["min_radius_for_wind"]),
            min_wind_blunt: f32_of(&c["min_bluntness_for_wind"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let Some((Some(fl), Some(ceil))) = scan(l, p, self.range, open_or_water, |s| {
            drip_base(s) || is_lava(s)
        }) else {
            return false;
        };
        let height = ceil - fl - 1;
        if height < 4 {
            return false;
        }
        let max = ((height as f32 * self.ratio) as i32).clamp(self.radius.0, self.radius.1);
        let radius = r.next_between(self.radius.0, max);
        let mut make = |y: i32, up: bool, blunt: &FloatP| {
            let b = blunt.sample(r) as f64;
            Spike {
                root: BlockPos::new(p.x, y, p.z),
                up,
                radius,
                blunt: b,
                scale: self.scale.sample(r) as f64,
            }
        };
        let mut down = make(ceil - 1, false, &self.down_blunt);
        let mut upward = make(fl + 1, true, &self.up_blunt);
        let ok =
            |s: &Spike| s.radius >= self.min_wind_radius && s.blunt >= self.min_wind_blunt as f64;
        let wind = if ok(&down) && ok(&upward) {
            let f = self.wind.sample(r);
            let a = r.next_f32() * (std::f32::consts::PI - 0.0) + 0.0;
            Some((p.y, (mth_cos(a) * f) as f64, (mth_sin(a) * f) as f64))
        } else {
            None
        };
        let a = down.embed(l, &wind);
        let b = upward.embed(l, &wind);
        if a {
            down.place(l, r, &wind);
        }
        if b {
            upward.place(l, r, &wind);
        }
        true
    }
}

/// `RootSystemConfiguration`.
pub struct RootSystem {
    tree: Arc<Placed>,
    space: i32,
    radius: i32,
    replaceable: BlockSet,
    root: StateP,
    attempts: i32,
    max_height: i32,
    hang_radius: i32,
    hang_span: i32,
    hang: StateP,
    hang_attempts: i32,
    water: i32,
    allowed: Predicate,
}

impl RootSystem {
    pub fn parse(c: &'static Value, tree: Arc<Placed>) -> Self {
        RootSystem {
            tree,
            space: i32_of(&c["required_vertical_space_for_tree"]),
            radius: i32_of(&c["root_radius"]),
            replaceable: BlockSet::parse(&c["root_replaceable"]),
            root: StateP::parse(&c["root_state_provider"]),
            attempts: i32_of(&c["root_placement_attempts"]),
            max_height: i32_of(&c["root_column_max_height"]),
            hang_radius: i32_of(&c["hanging_root_radius"]),
            hang_span: i32_of(&c["hanging_roots_vertical_span"]),
            hang: StateP::parse(&c["hanging_root_state_provider"]),
            hang_attempts: i32_of(&c["hanging_root_placement_attempts"]),
            water: i32_of(&c["allowed_vertical_water_for_tree"]),
            allowed: Predicate::parse(&c["allowed_tree_position"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        if !empty(l, p) {
            return false;
        }
        let mut found = false;
        for i in 0..self.max_height {
            let q = up(p, i + 1);
            let space = |l: &dyn WorldGenLevel| {
                (1..=self.space).all(|k| {
                    let s = l.get_block(up(q, k));
                    blocks::is_air(s) || k < self.water && state_bits::fluid_kind(s) == 1
                })
            };
            if self.allowed.test(l, q) && space(l) {
                let b = l.get_block(up(q, -1));
                if state_bits::fluid_kind(b) == 2 || !solid(b) {
                    break;
                }
                if self.tree.place(l, r, q, None) {
                    for y in p.y..p.y + i {
                        for _ in 0..self.attempts {
                            let x = r.next_int(self.radius) - r.next_int(self.radius);
                            let z = r.next_int(self.radius) - r.next_int(self.radius);
                            let c = BlockPos::new(p.x + x, y, p.z + z);
                            if self.replaceable.has(l.get_block(c)) {
                                let s = self.root.state(r, c);
                                l.set_block(c, s, 2);
                            }
                        }
                    }
                    found = true;
                    break;
                }
            }
        }
        if found {
            let (a, b) = (self.hang_radius, self.hang_span);
            for _ in 0..self.hang_attempts {
                let x = r.next_int(a) - r.next_int(a);
                let y = r.next_int(b) - r.next_int(b);
                let z = r.next_int(a) - r.next_int(a);
                let q = off(p, x, y, z);
                if empty(l, q) {
                    let s = self.hang.state(r, q);
                    if can_survive(l, q, s) && face_sturdy(l.get_block(up(q, 1)), Dir::Down) {
                        l.set_block(q, s, 2);
                    }
                }
            }
        }
        true
    }
}

/// `MultifaceGrowthConfiguration`.
pub struct MultifaceGrowth {
    block: &'static str,
    range: i32,
    dirs: Vec<Dir>,
    spread: f32,
    on: BlockSet,
}

/// `MultifaceBlock.getStateForPlacement(current, level, pos, face)`.
pub(crate) fn multiface_state(
    l: &dyn WorldGenLevel,
    block: &str,
    cur: u16,
    p: BlockPos,
    d: Dir,
) -> Option<u16> {
    let same = bname(cur) == block;
    if same && flag(cur, d.name()) || !behavior::multiface_can_attach(l, p, d) {
        return None;
    }
    let s = if same {
        cur
    } else if state_bits::fluid_kind(cur) == 1 && state_bits::fluid_source(cur) {
        setb(st(block), "waterlogged", true)
    } else {
        st(block)
    };
    Some(setb(s, d.name(), true))
}

impl MultifaceGrowth {
    pub fn parse(c: &'static Value) -> Self {
        let mut dirs = Vec::new();
        if c["can_place_on_ceiling"] == true {
            dirs.push(Dir::Up);
        }
        if c["can_place_on_floor"] == true {
            dirs.push(Dir::Down);
        }
        if c["can_place_on_wall"] == true {
            dirs.extend(Dir::HORIZONTAL);
        }
        MultifaceGrowth {
            block: c
                .get("block")
                .map_or("glow_lichen", |v| strip(v.as_str().unwrap())),
            range: c["search_range"].as_i64().unwrap_or(10) as i32,
            dirs,
            spread: c["chance_of_spreading"].as_f64().unwrap_or(0.5) as f32,
            on: BlockSet::parse(&c["can_be_placed_on"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let s = l.get_block(p);
        if !open_or_water(s) {
            return false;
        }
        let mut dirs = self.dirs.clone();
        shuffle(&mut dirs, r);
        if self.grow(l, r, p, s, &dirs) {
            return true;
        }
        for d in dirs {
            let mut rest: Vec<Dir> = self
                .dirs
                .iter()
                .copied()
                .filter(|e| *e != d.opposite())
                .collect();
            shuffle(&mut rest, r);
            // `setWithOffset(origin, direction)` never moves further than one block.
            let q = rel(p, d);
            for _ in 0..self.range {
                let s = l.get_block(q);
                if !open_or_water(s) && bname(s) != self.block {
                    break;
                }
                if self.grow(l, r, q, s, &rest) {
                    return true;
                }
            }
        }
        false
    }

    fn grow(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, s: u16, dirs: &[Dir]) -> bool {
        for d in dirs {
            if self.on.has(l.get_block(rel(p, *d))) {
                let Some(n) = multiface_state(l, self.block, s, p, *d) else {
                    return false;
                };
                l.set_block(p, n, 3);
                l.mark_post_process(p);
                if r.next_f32() < self.spread {
                    let mut faces = Dir::ALL;
                    shuffle(&mut faces, r);
                    for f in faces {
                        if self.spread_toward(l, p, n, *d, f) {
                            break;
                        }
                    }
                }
                return true;
            }
        }
        false
    }

    /// `MultifaceSpreader.spreadFromFaceTowardDirection` with the default configuration.
    fn spread_toward(
        &self,
        l: &mut dyn WorldGenLevel,
        p: BlockPos,
        s: u16,
        from: Dir,
        face: Dir,
    ) -> bool {
        if face.axis() == from.axis() || !flag(s, from.name()) || flag(s, face.name()) {
            return false;
        }
        for (q, f) in [
            (p, face),
            (rel(p, face), from),
            (rel(rel(p, face), from), face.opposite()),
        ] {
            let c = l.get_block(q);
            let ok = blocks::is_air(c)
                || bname(c) == self.block
                || is_water(c) && state_bits::fluid_source(c);
            if ok && let Some(n) = multiface_state(l, self.block, c, q, f) {
                l.mark_post_process(q);
                l.set_block(q, n, 2);
                return true;
            }
        }
        false
    }
}

/// `StructurePiece.reorient` for chests.
pub fn reorient(l: &dyn WorldGenLevel, p: BlockPos, s: u16) -> u16 {
    let full = |d: Dir| state_bits::solid_render(l.get_block(rel(p, d)));
    let mut found = None;
    for d in Dir::HORIZONTAL {
        if bname(l.get_block(rel(p, d))) == "chest" {
            return s;
        }
        if full(d) {
            if found.is_some() {
                found = None;
                break;
            }
            found = Some(d);
        }
    }
    if let Some(d) = found {
        return set(s, "facing", d.opposite().name());
    }
    let mut d = crate::vredstone::facing(s);
    if full(d) {
        d = d.opposite();
    }
    if full(d) {
        d = d.cw();
    }
    if full(d) {
        d = d.opposite();
    }
    set(s, "facing", d.name())
}

/// `MonsterRoomFeature`.
pub fn monster_room(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    let rx = r.next_int(2) + 2;
    let rz = r.next_int(2) + 2;
    let (x0, x1, z0, z1) = (-rx - 1, rx + 1, -rz - 1, rz + 1);
    let edge = |x: i32, z: i32| x == x0 || x == x1 || z == z0 || z == z1;
    let mut doors = 0;
    for x in x0..=x1 {
        for y in -1..=4 {
            for z in z0..=z1 {
                let q = off(p, x, y, z);
                let s = solid(l.get_block(q));
                if (y == -1 || y == 4) && !s {
                    return false;
                }
                if edge(x, z) && y == 0 && empty(l, q) && empty(l, up(q, 1)) {
                    doors += 1;
                }
            }
        }
    }
    if !(1..=5).contains(&doors) {
        return false;
    }
    let keep = BlockSet::tag("features_cannot_replace");
    let safe = |l: &mut dyn WorldGenLevel, q: BlockPos, s: u16| {
        if !keep.has(l.get_block(q)) {
            l.set_block(q, s, 2);
        }
    };
    let air = st("cave_air");
    for x in x0..=x1 {
        for y in (-1..=3).rev() {
            for z in z0..=z1 {
                let q = off(p, x, y, z);
                let s = l.get_block(q);
                if edge(x, z) || y == -1 {
                    if q.y >= l.min_y() && !solid(l.get_block(up(q, -1))) {
                        l.set_block(q, air, 2);
                    } else if solid(s) && bname(s) != "chest" {
                        let mossy = y == -1 && r.next_int(4) != 0;
                        safe(
                            l,
                            q,
                            st(if mossy {
                                "mossy_cobblestone"
                            } else {
                                "cobblestone"
                            }),
                        );
                    }
                } else if !matches!(bname(s), "chest" | "spawner") {
                    safe(l, q, air);
                }
            }
        }
    }
    for _ in 0..2 {
        for _ in 0..3 {
            let x = p.x + r.next_int(rx * 2 + 1) - rx;
            let z = p.z + r.next_int(rz * 2 + 1) - rz;
            let q = BlockPos::new(x, p.y, z);
            if empty(l, q)
                && Dir::HORIZONTAL
                    .iter()
                    .filter(|d| solid(l.get_block(rel(q, **d))))
                    .count()
                    == 1
            {
                let s = reorient(l, q, st("chest"));
                safe(l, q, s);
                let seed = r.next_i64();
                l.set_block_entity(
                    q,
                    "minecraft:chest",
                    format!(
                        "{{LootTable:\"minecraft:chests/simple_dungeon\",LootTableSeed:{seed}L}}"
                    ),
                );
                break;
            }
        }
    }
    safe(l, p, st("spawner"));
    let mob = ["skeleton", "zombie", "zombie", "spider"][r.next_int(4) as usize];
    l.set_block_entity(p, "minecraft:mob_spawner", spawner_nbt(mob));
    true
}

/// `SpawnerBlockEntity` data for one mob type.
pub fn spawner_nbt(mob: &str) -> String {
    format!(
        "{{Delay:20s,MaxNearbyEntities:6s,MaxSpawnDelay:800s,MinSpawnDelay:200s,RequiredPlayerRange:16s,SpawnCount:4s,\
         SpawnData:{{entity:{{id:\"minecraft:{mob}\"}}}},SpawnPotentials:[],SpawnRange:4s}}"
    )
}

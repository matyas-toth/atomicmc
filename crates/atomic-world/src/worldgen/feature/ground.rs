//! Surface features: springs, lakes, disks, simple blocks, columns, piles, mushrooms, bamboo,
//! snow, desert wells and fossils.

use super::super::biome::{self, info};
use super::super::data::{i32_of, strip};
use super::super::level::{HeightmapKind, Rand, WorldGenLevel, between, empty, off, shuffle, up};
use super::super::noise::floor;
use super::super::providers::IntP;
use super::config::{BlockSet, Predicate, StateP};
use super::tree::is_dirt;
use super::{is_water, mark_above, solid, st};
use crate::behavior::{self, can_survive};
use crate::blocks;
use crate::vredstone::{Dir, bname, face_sturdy, prop, rel, set, setb, seti};
use atomic_data::{BlockClass as C, is_instance, state_bits};
use atomic_protocol::types::BlockPos;
use serde_json::Value;

/// `SpringConfiguration`.
pub struct Spring {
    state: u16,
    fluid: u16,
    below: bool,
    rocks: i32,
    holes: i32,
    valid: BlockSet,
}

impl Spring {
    pub fn parse(c: &'static Value) -> Self {
        // `FluidState.createLegacyBlock`: springs are falling sources, so the block is level 0/8.
        let lava = strip(c["state"]["Name"].as_str().unwrap()) == "lava";
        let state = st(if lava { "lava" } else { "water" });
        let falling = c["state"]["Properties"]["falling"] == "true";
        let state = if falling {
            seti(state, "level", 0)
        } else {
            state
        };
        let or = |k: &str, d: i32| c[k].as_i64().map_or(d, |v| v as i32);
        Spring {
            state,
            fluid: crate::fluids::Fluid::of(state).type_id(),
            below: c["requires_block_below"].as_bool().unwrap_or(true),
            rocks: or("rock_count", 4),
            holes: or("hole_count", 1),
            valid: BlockSet::parse(&c["valid_blocks"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, p: BlockPos) -> bool {
        let at = |d: Dir| l.get_block(rel(p, d));
        if !self.valid.has(at(Dir::Up)) || (self.below && !self.valid.has(at(Dir::Down))) {
            return false;
        }
        let s = l.get_block(p);
        if !blocks::is_air(s) && !self.valid.has(s) {
            return false;
        }
        let sides = [Dir::West, Dir::East, Dir::North, Dir::South, Dir::Down].map(at);
        let rocks = sides.iter().filter(|s| self.valid.has(**s)).count() as i32;
        let holes = sides.iter().filter(|s| blocks::is_air(**s)).count() as i32;
        if rocks != self.rocks || holes != self.holes {
            return false;
        }
        l.set_block(p, self.state, 2);
        l.schedule_fluid(p, self.fluid, 0);
        true
    }
}

/// `LakeFeature`.
pub fn lake(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    fluid: &StateP,
    barrier: &StateP,
) -> bool {
    if p.y <= l.min_y() + 4 {
        return false;
    }
    let keep = BlockSet::tag("features_cannot_replace");
    let p = up(p, -4);
    let mut f = [false; 2048];
    let at = |x: usize, z: usize, y: usize| (x * 16 + z) * 8 + y;
    for _ in 0..r.next_int(4) + 4 {
        let a = r.next_f64() * 6.0 + 3.0;
        let b = r.next_f64() * 4.0 + 2.0;
        let c = r.next_f64() * 6.0 + 3.0;
        let x0 = r.next_f64() * (16.0 - a - 2.0) + 1.0 + a / 2.0;
        let y0 = r.next_f64() * (8.0 - b - 4.0) + 2.0 + b / 2.0;
        let z0 = r.next_f64() * (16.0 - c - 2.0) + 1.0 + c / 2.0;
        for x in 1..15 {
            for z in 1..15 {
                for y in 1..7 {
                    let dx = (x as f64 - x0) / (a / 2.0);
                    let dy = (y as f64 - y0) / (b / 2.0);
                    let dz = (z as f64 - z0) / (c / 2.0);
                    if dx * dx + dy * dy + dz * dz < 1.0 {
                        f[at(x, z, y)] = true;
                    }
                }
            }
        }
    }
    let edge = |f: &[bool; 2048], x: usize, z: usize, y: usize| {
        !f[at(x, z, y)]
            && (x < 15 && f[at(x + 1, z, y)]
                || x > 0 && f[at(x - 1, z, y)]
                || z < 15 && f[at(x, z + 1, y)]
                || z > 0 && f[at(x, z - 1, y)]
                || y < 7 && f[at(x, z, y + 1)]
                || y > 0 && f[at(x, z, y - 1)])
    };
    let q = |x: usize, y: usize, z: usize| off(p, x as i32, y as i32, z as i32);
    let state = fluid.state(r, p);
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..8 {
                if edge(&f, x, z, y) {
                    let s = l.get_block(q(x, y, z));
                    let liquid = matches!(bname(s), "water" | "lava" | "bubble_column");
                    if y >= 4 && liquid || y < 4 && !solid(s) && s != state {
                        return false;
                    }
                }
            }
        }
    }
    let air = st("cave_air");
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..8 {
                if f[at(x, z, y)] && !keep.has(l.get_block(q(x, y, z))) {
                    l.set_block(q(x, y, z), if y >= 4 { air } else { state }, 2);
                    if y >= 4 {
                        l.schedule(q(x, y, z), atomic_data::state_to_block_id(air), 0, 0);
                        mark_above(l, q(x, y, z));
                    }
                }
            }
        }
    }
    let wall = barrier.state(r, p);
    if !blocks::is_air(wall) {
        let no_stone = BlockSet::tag("lava_pool_stone_cannot_replace");
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..8 {
                    if edge(&f, x, z, y) && (y < 4 || r.next_int(2) != 0) {
                        let s = l.get_block(q(x, y, z));
                        if solid(s) && !no_stone.has(s) {
                            l.set_block(q(x, y, z), wall, 2);
                            mark_above(l, q(x, y, z));
                        }
                    }
                }
            }
        }
    }
    if state_bits::fluid_kind(state) == 1 {
        for x in 0..16 {
            for z in 0..16 {
                let c = q(x, 4, z);
                let b = l.biome(c);
                if should_freeze(l, b, c) && !keep.has(l.get_block(c)) {
                    l.set_block(c, st("ice"), 2);
                }
            }
        }
    }
    true
}

/// `Biome.shouldFreeze(level, pos, false)` during generation (no block light yet).
fn should_freeze(l: &dyn WorldGenLevel, b: u8, p: BlockPos) -> bool {
    if biome::warm_enough_to_rain(b, p, l.sea_level()) || !(l.min_y()..=l.max_y()).contains(&p.y) {
        return false;
    }
    let s = l.get_block(p);
    state_bits::fluid_kind(s) == 1 && state_bits::fluid_source(s) && is_instance(s, C::LiquidBlock)
}

/// `SnowAndFreezeFeature`.
pub fn freeze_top_layer(l: &mut dyn WorldGenLevel, p: BlockPos) -> bool {
    let snow = st("snow");
    for x in 0..16 {
        for z in 0..16 {
            let h = l.height(HeightmapKind::MotionBlocking, p.x + x, p.z + z);
            let top = BlockPos::new(p.x + x, h, p.z + z);
            let below = up(top, -1);
            let b = l.biome(top);
            if should_freeze(l, b, below) {
                l.set_block(below, st("ice"), 2);
            }
            let snows =
                info(b).has_precipitation && !biome::warm_enough_to_rain(b, top, l.sea_level());
            if snows && (l.min_y()..=l.max_y()).contains(&top.y) {
                let s = l.get_block(top);
                if (blocks::is_air(s) || bname(s) == "snow") && can_survive(l, top, snow) {
                    l.set_block(top, snow, 2);
                    let s = l.get_block(below);
                    if prop(s, "snowy").is_some() {
                        l.set_block(below, setb(s, "snowy", true), 2);
                    }
                }
            }
        }
    }
    true
}

/// `DiskConfiguration`.
pub struct Disk {
    rules: Vec<(Predicate, StateP)>,
    fallback: StateP,
    target: Predicate,
    radius: IntP,
    half_height: i32,
}

impl Disk {
    pub fn parse(c: &'static Value) -> Self {
        let s = &c["state_provider"];
        Disk {
            rules: s["rules"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| (Predicate::parse(&e["if_true"]), StateP::parse(&e["then"])))
                .collect(),
            fallback: StateP::parse(&s["fallback"]),
            target: Predicate::parse(&c["target"]),
            radius: IntP::parse(&c["radius"]),
            half_height: i32_of(&c["half_height"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let n = self.radius.sample(r);
        let mut any = false;
        for z in -n..=n {
            for x in -n..=n {
                if x * x + z * z > n * n {
                    continue;
                }
                let mut above = false;
                for y in (p.y - self.half_height..=p.y + self.half_height).rev() {
                    let q = BlockPos::new(p.x + x, y, p.z + z);
                    if self.target.test(l, q) {
                        let s = match self.rules.iter().find(|e| e.0.test(l, q)) {
                            Some(e) => e.1.state(r, q),
                            None => self.fallback.state(r, q),
                        };
                        l.set_block(q, s, 2);
                        if !above {
                            mark_above(l, q);
                        }
                        any = true;
                        above = true;
                    } else {
                        above = false;
                    }
                }
            }
        }
        any
    }
}

/// `SimpleBlockFeature`.
pub fn simple_block(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    state: &StateP,
    schedule: bool,
) -> bool {
    let s = state.state(r, p);
    if !can_survive(l, p, s) {
        return false;
    }
    if is_instance(s, C::DoublePlantBlock) {
        let a = up(p, 1);
        if !empty(l, a) {
            return false;
        }
        for (q, half) in [(p, "lower"), (a, "upper")] {
            let mut t = set(s, "half", half);
            if prop(t, "waterlogged").is_some() {
                t = setb(
                    t,
                    "waterlogged",
                    state_bits::fluid_kind(l.get_block(q)) == 1,
                );
            }
            l.set_block(q, t, 2);
        }
    } else if is_instance(s, C::MossyCarpetBlock) {
        moss_carpet(l, p);
    } else {
        l.set_block(p, s, 2);
    }
    if schedule {
        let b = atomic_data::state_to_block_id(l.get_block(p));
        l.schedule(p, b, 1, 0);
    }
    true
}

/// `MossyCarpetBlock.placeAt`.
fn moss_carpet(l: &mut dyn WorldGenLevel, p: BlockPos) {
    let s = behavior::moss_carpet_updated(l, p, st("pale_moss_carpet"), true);
    l.set_block(p, s, 2);
    // `random::nextBoolean` is drawn per attached side; draw up front in the same order.
    let mut draws = Vec::new();
    let probe = behavior::moss_carpet_topper(l, p, || {
        draws.push(());
        true
    });
    let _ = probe;
    let bits: Vec<bool> = draws.iter().map(|_| l.level_random().next_bool()).collect();
    let mut i = 0;
    let top = behavior::moss_carpet_topper(l, p, || {
        i += 1;
        bits[i - 1]
    });
    if !blocks::is_air(top) {
        l.set_block(up(p, 1), top, 2);
        let s1 = behavior::moss_carpet_updated(l, p, s, true);
        l.set_block(p, s1, 2);
    }
}

/// `BlockColumnConfiguration`.
pub struct Column {
    layers: Vec<(IntP, StateP)>,
    dir: Dir,
    allowed: Predicate,
    tip: bool,
}

impl Column {
    pub fn parse(c: &'static Value) -> Self {
        Column {
            layers: c["layers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| (IntP::parse(&e["height"]), StateP::parse(&e["provider"])))
                .collect(),
            dir: Dir::from_name(c["direction"].as_str().unwrap()).unwrap(),
            allowed: Predicate::parse(&c["allowed_placement"]),
            tip: c["prioritize_tip"] == true,
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let mut heights: Vec<i32> = self.layers.iter().map(|e| e.0.sample(r)).collect();
        let total: i32 = heights.iter().sum();
        if total == 0 {
            return false;
        }
        let mut q = rel(p, self.dir);
        for i in 0..total {
            if !self.allowed.test(l, q) {
                let mut cut = total - i;
                let n = heights.len();
                for k in 0..n {
                    let k = if self.tip { k } else { n - 1 - k };
                    let m = heights[k].min(cut);
                    cut -= m;
                    heights[k] -= m;
                }
                break;
            }
            q = rel(q, self.dir);
        }
        let mut q = p;
        for (h, (_, s)) in heights.iter().zip(&self.layers) {
            for _ in 0..*h {
                let s = s.state(r, q);
                l.set_block(q, s, 2);
                q = rel(q, self.dir);
            }
        }
        true
    }
}

/// `BlockPileFeature`.
pub fn block_pile(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, state: &StateP) -> bool {
    if p.y < l.min_y() + 5 {
        return false;
    }
    let a = 2 + r.next_int(2);
    let b = 2 + r.next_int(2);
    for q in between(off(p, -a, 0, -b), off(p, a, 1, b)) {
        let (dx, dz) = (p.x - q.x, p.z - q.z);
        let limit = r.next_f32() * 10.0;
        let limit = limit - r.next_f32() * 6.0;
        if ((dx * dx + dz * dz) as f32) <= limit || (r.next_f32() as f64) < 0.031 {
            if empty(l, q) {
                let below = l.get_block(up(q, -1));
                let ok = if bname(below) == "dirt_path" {
                    r.next_bool()
                } else {
                    face_sturdy(below, Dir::Up)
                };
                if ok {
                    let s = state.state(r, q);
                    l.set_block(q, s, 260);
                }
            }
        }
    }
    true
}

/// `BlockBlobFeature` (forest rocks).
pub fn block_blob(l: &mut dyn WorldGenLevel, r: Rand, mut p: BlockPos, state: u16) -> bool {
    let stone = BlockSet::tag("base_stone_overworld");
    while p.y > l.min_y() + 3 {
        let b = l.get_block(up(p, -1));
        if !blocks::is_air(b) && (is_dirt(b) || stone.has(b)) {
            break;
        }
        p = up(p, -1);
    }
    if p.y <= l.min_y() + 3 {
        return false;
    }
    for _ in 0..3 {
        let (a, b, c) = (r.next_int(2), r.next_int(2), r.next_int(2));
        let f = (a + b + c) as f32 * 0.333 + 0.5;
        for q in between(off(p, -a, -b, -c), off(p, a, b, c)) {
            let (x, y, z) = (q.x - p.x, q.y - p.y, q.z - p.z);
            if (x * x + y * y + z * z) as f64 <= (f * f) as f64 {
                l.set_block(q, state, 3);
            }
        }
        let dx = -1 + r.next_int(2);
        let dy = -r.next_int(2);
        p = off(p, dx, dy, -1 + r.next_int(2));
    }
    true
}

/// `HugeMushroomFeatureConfiguration`.
pub struct HugeMushroom {
    cap: StateP,
    stem: StateP,
    radius: i32,
    red: bool,
}

impl HugeMushroom {
    pub fn parse(c: &'static Value, red: bool) -> Self {
        HugeMushroom {
            cap: StateP::parse(&c["cap_provider"]),
            stem: StateP::parse(&c["stem_provider"]),
            radius: c["foliage_radius"].as_i64().unwrap_or(2) as i32,
            red,
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let mut h = r.next_int(3) + 4;
        if r.next_int(12) == 0 {
            h *= 2;
        }
        if p.y < l.min_y() + 1 || p.y + h + 1 > l.max_y() {
            return false;
        }
        let below = l.get_block(up(p, -1));
        if !is_dirt(below) && !BlockSet::tag("mushroom_grow_block").has(below) {
            return false;
        }
        let leaves = BlockSet::tag("leaves");
        for y in 0..=h {
            // `getTreeRadiusForHeight(-1, -1, foliageRadius, y)`
            let n = if self.red || y <= 3 { 0 } else { self.radius };
            for x in -n..=n {
                for z in -n..=n {
                    let s = l.get_block(off(p, x, y, z));
                    if !blocks::is_air(s) && !leaves.has(s) {
                        return false;
                    }
                }
            }
        }
        let replaceable = BlockSet::tag("replaceable_by_mushrooms");
        let put = |l: &mut dyn WorldGenLevel, q: BlockPos, s: u16| {
            let c = l.get_block(q);
            if blocks::is_air(c) || replaceable.has(c) {
                l.set_block(q, s, 3);
            }
        };
        let faces = |mut s: u16, list: &[(&str, bool)]| {
            for (k, v) in list {
                s = setb(s, k, *v);
            }
            s
        };
        if self.red {
            for y in h - 3..=h {
                let n = if y < h { self.radius } else { self.radius - 1 };
                let m = self.radius - 2;
                for x in -n..=n {
                    for z in -n..=n {
                        let (ex, ez) = (x.abs() == n, z.abs() == n);
                        if y >= h || ex != ez {
                            let s = faces(
                                self.cap.state(r, p),
                                &[
                                    ("up", y >= h - 1),
                                    ("west", x < -m),
                                    ("east", x > m),
                                    ("north", z < -m),
                                    ("south", z > m),
                                ],
                            );
                            put(l, off(p, x, y, z), s);
                        }
                    }
                }
            }
        } else {
            let n = self.radius;
            for x in -n..=n {
                for z in -n..=n {
                    let (ex, ez) = (x.abs() == n, z.abs() == n);
                    if ex && ez {
                        continue;
                    }
                    let s = faces(
                        self.cap.state(r, p),
                        &[
                            ("west", x == -n || ez && x == 1 - n),
                            ("east", x == n || ez && x == n - 1),
                            ("north", z == -n || ex && z == 1 - n),
                            ("south", z == n || ex && z == n - 1),
                        ],
                    );
                    put(l, off(p, x, h, z), s);
                }
            }
        }
        for y in 0..h {
            let s = self.stem.state(r, p);
            put(l, up(p, y), s);
        }
        true
    }
}

/// `BambooFeature`.
pub fn bamboo(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, podzol: f32) -> bool {
    if !empty(l, p) {
        return false;
    }
    let trunk = set(seti(st("bamboo"), "age", 1), "leaves", "none");
    if can_survive(l, p, st("bamboo")) {
        let h = r.next_int(12) + 5;
        if r.next_f32() < podzol {
            let n = r.next_int(4) + 1;
            for x in -n..=n {
                for z in -n..=n {
                    if x * x + z * z <= n * n {
                        let y = l.height(HeightmapKind::WorldSurface, p.x + x, p.z + z) - 1;
                        let q = BlockPos::new(p.x + x, y, p.z + z);
                        if is_dirt(l.get_block(q)) {
                            l.set_block(q, st("podzol"), 2);
                        }
                    }
                }
            }
        }
        let mut q = p;
        let mut i = 0;
        while i < h && empty(l, q) {
            l.set_block(q, trunk, 2);
            q = up(q, 1);
            i += 1;
        }
        if q.y - p.y >= 3 {
            let large = set(trunk, "leaves", "large");
            l.set_block(q, seti(large, "stage", 1), 2);
            l.set_block(up(q, -1), large, 2);
            l.set_block(up(q, -2), set(trunk, "leaves", "small"), 2);
        }
    }
    true
}

/// `VinesFeature`.
pub fn vines(l: &mut dyn WorldGenLevel, p: BlockPos) -> bool {
    if !empty(l, p) {
        return false;
    }
    for d in Dir::ALL {
        if d != Dir::Down && behavior::multiface_can_attach(l, p, d) {
            l.set_block(p, setb(st("vine"), d.name(), true), 2);
            return true;
        }
    }
    false
}

/// `DesertWellFeature`.
pub fn desert_well(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    let mut p = up(p, 1);
    while empty(l, p) && p.y > l.min_y() + 2 {
        p = up(p, -1);
    }
    if bname(l.get_block(p)) != "sand" {
        return false;
    }
    for x in -2..=2 {
        for z in -2..=2 {
            if empty(l, off(p, x, -1, z)) && empty(l, off(p, x, -2, z)) {
                return false;
            }
        }
    }
    let (sand, slab, stone, water) = (
        st("sand"),
        st("sandstone_slab"),
        st("sandstone"),
        st("water"),
    );
    for y in -2..=0 {
        for x in -2..=2 {
            for z in -2..=2 {
                l.set_block(off(p, x, y, z), stone, 2);
            }
        }
    }
    l.set_block(p, water, 2);
    for d in Dir::HORIZONTAL {
        l.set_block(rel(p, d), water, 2);
    }
    let b = up(p, -1);
    l.set_block(b, sand, 2);
    for d in Dir::HORIZONTAL {
        l.set_block(rel(b, d), sand, 2);
    }
    for x in -2..=2i32 {
        for z in -2..=2i32 {
            if x.abs() == 2 || z.abs() == 2 {
                l.set_block(off(p, x, 1, z), stone, 2);
            }
        }
    }
    for (x, z) in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
        l.set_block(off(p, x, 1, z), slab, 2);
    }
    for x in -1..=1 {
        for z in -1..=1 {
            l.set_block(
                off(p, x, 4, z),
                if x == 0 && z == 0 { stone } else { slab },
                2,
            );
        }
    }
    for y in 1..=3 {
        for (x, z) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
            l.set_block(off(p, x, y, z), stone, 2);
        }
    }
    let spots = [
        p,
        rel(p, Dir::East),
        rel(p, Dir::South),
        rel(p, Dir::West),
        rel(p, Dir::North),
    ];
    for y in 1..=2 {
        let q = up(spots[r.next_int(5) as usize], -y);
        l.set_block(q, st("suspicious_sand"), 3);
        l.set_block_entity(
            q,
            "minecraft:brushable_block",
            format!(
                "{{LootTable:\"minecraft:archaeology/desert_well\",LootTableSeed:{}L}}",
                block_pos_long(q)
            ),
        );
    }
    true
}

/// `BlockPos.asLong`.
pub fn block_pos_long(p: BlockPos) -> i64 {
    ((p.x as i64 & 0x3FF_FFFF) << 38) | (p.y as i64 & 0xFFF) | ((p.z as i64 & 0x3FF_FFFF) << 12)
}

/// `BonusChestFeature`.
pub fn bonus_chest(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    let (cx, cz) = (p.x >> 4 << 4, p.z >> 4 << 4);
    let mut xs: Vec<i32> = (cx..cx + 16).collect();
    let mut zs: Vec<i32> = (cz..cz + 16).collect();
    shuffle(&mut xs, r);
    shuffle(&mut zs, r);
    for x in xs {
        for z in &zs {
            let q = BlockPos::new(
                x,
                l.height(HeightmapKind::MotionBlockingNoLeaves, x, *z),
                *z,
            );
            if empty(l, q) || atomic_data::collision_boxes(l.get_block(q)).is_empty() {
                l.set_block(q, st("chest"), 2);
                let seed = r.next_i64();
                l.set_block_entity(
                    q,
                    "minecraft:chest",
                    format!(
                        "{{LootTable:\"minecraft:chests/spawn_bonus_chest\",LootTableSeed:{seed}L}}"
                    ),
                );
                let torch = st("torch");
                for d in Dir::HORIZONTAL {
                    let t = rel(q, d);
                    if can_survive(l, t, torch) {
                        l.set_block(t, torch, 2);
                    }
                }
                return true;
            }
        }
    }
    false
}

/// `FossilFeatureConfiguration`.
pub struct Fossil {
    bones: Vec<&'static str>,
    overlays: Vec<&'static str>,
    bone_processors: &'static str,
    overlay_processors: &'static str,
    max_empty: i32,
}

impl Fossil {
    pub fn parse(c: &'static Value) -> Self {
        let list = |k: &str| {
            c[k].as_array()
                .unwrap()
                .iter()
                .map(super::super::data::str_of)
                .collect()
        };
        Fossil {
            bones: list("fossil_structures"),
            overlays: list("overlay_structures"),
            bone_processors: super::super::data::str_of(&c["fossil_processors"]),
            overlay_processors: super::super::data::str_of(&c["overlay_processors"]),
            max_empty: i32_of(&c["max_empty_corners_allowed"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        use super::super::template::{
            BoundingBox, Mirror, Rotation, Settings, processors, template,
        };
        let rot = Rotation::random(r);
        let i = r.next_int(self.bones.len() as i32) as usize;
        let (bone, overlay) = (template(self.bones[i]), template(self.overlays[i]));
        let (cx, cz) = (p.x >> 4 << 4, p.z >> 4 << 4);
        let area = BoundingBox::new(cx - 16, l.min_y(), cz - 16, cx + 31, l.max_y(), cz + 31);
        let size = bone.size(rot);
        let q = off(p, -size[0] / 2, 0, -size[2] / 2);
        let mut y = p.y;
        for x in 0..size[0] {
            for z in 0..size[2] {
                y = y.min(l.height(HeightmapKind::OceanFloorWg, q.x + x, q.z + z));
            }
        }
        let y = (y - 15 - r.next_int(10)).max(l.min_y() + 10);
        let origin = bone.zero_position(BlockPos::new(q.x, y, q.z), Mirror::None, rot);
        let mut settings = Settings::new(rot, Mirror::None);
        settings.shared_random = true;
        settings.bounds = Some(area);
        let b = bone.bounding_box(&settings, origin);
        let corners = b.corners().into_iter().filter(|c| {
            let s = l.get_block(*c);
            blocks::is_air(s) || matches!(bname(s), "lava") || is_water(s)
        });
        if corners.count() as i32 > self.max_empty {
            return false;
        }
        settings.processors = processors(self.bone_processors);
        bone.place(l, origin, origin, &settings, r, 260);
        settings.processors = processors(self.overlay_processors);
        overlay.place(l, origin, origin, &settings, r, 260);
        true
    }
}

/// `Mth.floor` over a float expression.
#[inline]
pub(crate) fn floor_f(v: f32) -> i32 {
    floor(v as f64)
}

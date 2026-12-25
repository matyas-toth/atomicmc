//! Nether features.

use super::super::data::block_state;
use super::super::level::{Rand, WorldGenLevel, empty, manhattan, off, up, within_manhattan};
use super::super::providers::{IntP, next_int_inclusive};
use super::config::{Predicate, StateP};
use super::st;
use crate::behavior::can_survive;
use crate::blocks;
use crate::vredstone::{Dir, bid, bname, rel, seti, tagged};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use serde_json::Value;

/// `GlowstoneFeature`.
pub fn glowstone(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    if !empty(l, p)
        || !matches!(
            bname(l.get_block(up(p, 1))),
            "netherrack" | "basalt" | "blackstone"
        )
    {
        return false;
    }
    let g = st("glowstone");
    l.set_block(p, g, 2);
    for _ in 0..1500 {
        let x = r.next_int(8) - r.next_int(8);
        let y = -r.next_int(12);
        let q = off(p, x, y, r.next_int(8) - r.next_int(8));
        if empty(l, q)
            && Dir::ALL
                .iter()
                .filter(|d| l.get_block(rel(q, **d)) == g)
                .count()
                == 1
        {
            l.set_block(q, g, 2);
        }
    }
    true
}

fn air_or_lava_ocean(l: &dyn WorldGenLevel, p: BlockPos) -> bool {
    let s = l.get_block(p);
    blocks::is_air(s) || bname(s) == "lava" && p.y <= l.sea_level()
}

fn no_basalt_on(s: u16) -> bool {
    matches!(
        bname(s),
        "lava"
            | "bedrock"
            | "magma_block"
            | "soul_sand"
            | "nether_bricks"
            | "nether_brick_fence"
            | "nether_brick_stairs"
            | "nether_wart"
            | "chest"
            | "spawner"
    )
}

fn basalt_at(l: &dyn WorldGenLevel, p: BlockPos) -> bool {
    if !air_or_lava_ocean(l, p) {
        return false;
    }
    let b = l.get_block(up(p, -1));
    !blocks::is_air(b) && !no_basalt_on(b)
}

/// `BasaltColumnsFeature`.
pub fn basalt_columns(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    reach: &IntP,
    height: &IntP,
) -> bool {
    if !basalt_at(l, p) {
        return false;
    }
    let h = height.sample(r);
    let clustered = r.next_f32() < 0.9;
    let w = h.min(if clustered { 5 } else { 8 });
    let mut any = false;
    for _ in 0..if clustered { 50 } else { 15 } {
        let x = p.x - w + r.next_int(w * 2 + 1);
        let y = p.y + r.next_int(1);
        let q = BlockPos::new(x, y, p.z - w + r.next_int(w * 2 + 1));
        let left = h - manhattan(q, p);
        if left >= 0 {
            let n = reach.sample(r);
            any |= basalt_column(l, q, left, n);
        }
    }
    any
}

fn basalt_column(l: &mut dyn WorldGenLevel, p: BlockPos, dist: i32, reach: i32) -> bool {
    let basalt = st("basalt");
    let mut any = false;
    for z in -reach..=reach {
        for x in -reach..=reach {
            let q = off(p, x, 0, z);
            let i = manhattan(q, p);
            let mut c = q;
            let mut left = i;
            let mut found = None;
            if air_or_lava_ocean(l, q) {
                while c.y > l.min_y() + 1 && left > 0 {
                    left -= 1;
                    if basalt_at(l, c) {
                        found = Some(c);
                        break;
                    }
                    c = up(c, -1);
                }
            } else {
                while c.y <= l.max_y() && left > 0 {
                    left -= 1;
                    let s = l.get_block(c);
                    if no_basalt_on(s) {
                        break;
                    }
                    if blocks::is_air(s) {
                        found = Some(c);
                        break;
                    }
                    c = up(c, 1);
                }
            }
            if let Some(mut c) = found {
                let mut n = dist - i / 2;
                while n >= 0 {
                    if air_or_lava_ocean(l, c) {
                        l.set_block(c, basalt, 3);
                        any = true;
                    } else if bname(l.get_block(c)) != "basalt" {
                        break;
                    }
                    c = up(c, 1);
                    n -= 1;
                }
            }
        }
    }
    any
}

/// `BasaltPillarFeature`.
pub fn basalt_pillar(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    if !empty(l, p) || empty(l, up(p, 1)) {
        return false;
    }
    let basalt = st("basalt");
    let sides = [Dir::North, Dir::South, Dir::West, Dir::East];
    let mut on = [true; 4];
    let mut q = p;
    while empty(l, q) {
        if !(l.min_y()..=l.max_y()).contains(&q.y) {
            return true;
        }
        l.set_block(q, basalt, 2);
        for (d, on) in sides.iter().zip(&mut on) {
            if *on {
                *on = r.next_int(10) != 0;
                if *on {
                    l.set_block(rel(q, *d), basalt, 2);
                }
            }
        }
        q = up(q, -1);
    }
    q = up(q, 1);
    for d in sides {
        if r.next_bool() {
            l.set_block(rel(q, d), basalt, 2);
        }
    }
    q = up(q, -1);
    for x in -3..4i32 {
        for z in -3..4i32 {
            if r.next_int(10) < 10 - x.abs() * z.abs() {
                let mut c = off(q, x, 0, z);
                let mut left = 3;
                while empty(l, up(c, -1)) {
                    c = up(c, -1);
                    left -= 1;
                    if left <= 0 {
                        break;
                    }
                }
                if !empty(l, up(c, -1)) {
                    l.set_block(c, basalt, 2);
                }
            }
        }
    }
    true
}

/// `DeltaFeature`.
pub fn delta(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    contents: u16,
    rim: u16,
    size: &IntP,
    rim_size: &IntP,
) -> bool {
    let has_rim = r.next_f64() < 0.9;
    let a = if has_rim { rim_size.sample(r) } else { 0 };
    let b = if has_rim { rim_size.sample(r) } else { 0 };
    let has_rim = has_rim && a != 0 && b != 0;
    let sx = size.sample(r);
    let sz = size.sample(r);
    let clear = |l: &dyn WorldGenLevel, q: BlockPos| {
        let s = l.get_block(q);
        if bid(s) == bid(contents)
            || matches!(
                bname(s),
                "bedrock"
                    | "nether_bricks"
                    | "nether_brick_fence"
                    | "nether_brick_stairs"
                    | "nether_wart"
                    | "chest"
                    | "spawner"
            )
        {
            return false;
        }
        Dir::ALL
            .iter()
            .all(|d| empty(l, rel(q, *d)) == (*d == Dir::Up))
    };
    let mut any = false;
    for q in within_manhattan(p, sx, 0, sz) {
        if manhattan(q, p) > sx.max(sz) {
            break;
        }
        if clear(l, q) {
            if has_rim {
                any = true;
                l.set_block(q, rim, 3);
            }
            let c = off(q, a, 0, b);
            if clear(l, c) {
                any = true;
                l.set_block(c, contents, 3);
            }
        }
    }
    any
}

/// `ReplaceBlobsFeature`.
pub fn replace_blobs(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    target: u16,
    state: u16,
    radius: &IntP,
) -> bool {
    let t = bid(target);
    let mut q = BlockPos::new(p.x, p.y.clamp(l.min_y() + 1, l.max_y()), p.z);
    loop {
        if q.y <= l.min_y() + 1 {
            return false;
        }
        if bid(l.get_block(q)) == t {
            break;
        }
        q = up(q, -1);
    }
    let (a, b, c) = (radius.sample(r), radius.sample(r), radius.sample(r));
    let max = a.max(b).max(c);
    let mut any = false;
    for e in within_manhattan(q, a, b, c) {
        if manhattan(e, q) > max {
            break;
        }
        if bid(l.get_block(e)) == t {
            l.set_block(e, state, 3);
            any = true;
        }
    }
    any
}

/// `NetherForestVegetationFeature`.
pub fn vegetation(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    state: &StateP,
    w: i32,
    h: i32,
) -> bool {
    if !tagged(l.get_block(up(p, -1)), "nylium") || p.y < l.min_y() + 1 || p.y + 1 > l.max_y() {
        return false;
    }
    let mut any = false;
    for _ in 0..w * w {
        let x = r.next_int(w) - r.next_int(w);
        let y = r.next_int(h) - r.next_int(h);
        let q = off(p, x, y, r.next_int(w) - r.next_int(w));
        let s = state.state(r, q);
        if empty(l, q) && q.y > l.min_y() && can_survive(l, q, s) {
            l.set_block(q, s, 2);
            any = true;
        }
    }
    any
}

/// `HugeFungusConfiguration`.
pub struct HugeFungus {
    base: u16,
    stem: u16,
    hat: u16,
    decor: u16,
    replaceable: Predicate,
    planted: bool,
}

impl HugeFungus {
    pub fn parse(c: &'static Value) -> Self {
        HugeFungus {
            base: block_state(&c["valid_base_block"]),
            stem: block_state(&c["stem_state"]),
            hat: block_state(&c["hat_state"]),
            decor: block_state(&c["decor_state"]),
            replaceable: Predicate::parse(&c["replaceable_blocks"]),
            planted: c["planted"] == true,
        }
    }

    fn can_replace(&self, l: &dyn WorldGenLevel, p: BlockPos, config: bool) -> bool {
        state_bits::replaceable(l.get_block(p)) || config && self.replaceable.test(l, p)
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        if bid(l.get_block(up(p, -1))) != bid(self.base) {
            return false;
        }
        let mut h = next_int_inclusive(r, 4, 13);
        if r.next_int(12) == 0 {
            h *= 2;
        }
        // `getGenDepth()` of the Nether generator.
        if !self.planted && p.y + h + 1 >= 128 {
            return false;
        }
        let huge = !self.planted && r.next_f32() < 0.06;
        l.set_block(p, 0, 260);
        let i = huge as i32;
        for x in -i..=i {
            for z in -i..=i {
                let corner = huge && x.abs() == i && z.abs() == i;
                for y in 0..h {
                    let q = off(p, x, y, z);
                    if self.can_replace(l, q, true) {
                        if self.planted {
                            if !empty(l, up(q, -1)) {
                                l.destroy_block(q, true);
                            }
                            l.set_block(q, self.stem, 3);
                        } else if !corner || r.next_f32() < 0.1 {
                            l.set_block(q, self.stem, 3);
                        }
                    }
                }
            }
        }
        self.hat(l, r, p, h, huge);
        true
    }

    fn hat(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, h: i32, huge: bool) {
        let wart = bname(self.hat) == "nether_wart_block";
        let m = (r.next_int(1 + h / 3) + 5).min(h);
        let bottom = h - m;
        for y in bottom..=h {
            let mut w = if y < h - r.next_int(3) { 2 } else { 1 };
            if m > 8 && y < bottom + 4 {
                w = 3;
            }
            w += huge as i32;
            for x in -w..=w {
                for z in -w..=w {
                    let (ex, ez) = (x.abs() == w, z.abs() == w);
                    let inner = !ex && !ez && y != h;
                    let q = off(p, x, y, z);
                    if !self.can_replace(l, q, false) {
                        continue;
                    }
                    if self.planted && !empty(l, up(q, -1)) {
                        l.destroy_block(q, true);
                    }
                    if y < bottom + 3 {
                        if !inner {
                            // placeHatDropBlock
                            if bid(l.get_block(up(q, -1))) == bid(self.hat) {
                                l.set_block(q, self.hat, 3);
                            } else if (r.next_f32() as f64) < 0.15 {
                                l.set_block(q, self.hat, 3);
                                if wart && r.next_int(11) == 0 {
                                    self.vines(l, r, q);
                                }
                            }
                        }
                    } else {
                        let (decor, hat, vine) = if inner {
                            (0.1, 0.2, if wart { 0.1 } else { 0.0 })
                        } else if ex && ez {
                            (0.01, 0.7, if wart { 0.083 } else { 0.0 })
                        } else {
                            (5.0e-4, 0.98, if wart { 0.07 } else { 0.0 })
                        };
                        if r.next_f32() < decor {
                            l.set_block(q, self.decor, 3);
                        } else if r.next_f32() < hat {
                            l.set_block(q, self.hat, 3);
                            if r.next_f32() < vine {
                                self.vines(l, r, q);
                            }
                        }
                    }
                }
            }
        }
    }

    fn vines(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) {
        let q = up(p, -1);
        if empty(l, q) {
            let mut n = next_int_inclusive(r, 1, 5);
            if r.next_int(7) == 0 {
                n *= 2;
            }
            weeping_column(l, r, q, n, 23, 25);
        }
    }
}

fn weeping_column(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, h: i32, min: i32, max: i32) {
    let mut q = p;
    for i in 0..=h {
        if empty(l, q) {
            if i == h || !empty(l, up(q, -1)) {
                let age = next_int_inclusive(r, min, max) as u8;
                l.set_block(q, seti(st("weeping_vines"), "age", age), 2);
                break;
            }
            l.set_block(q, st("weeping_vines_plant"), 2);
        }
        q = up(q, -1);
    }
}

fn wart_support(s: u16) -> bool {
    matches!(bname(s), "netherrack" | "nether_wart_block")
}

/// `WeepingVinesFeature`.
pub fn weeping_vines(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    if !empty(l, p) || !wart_support(l.get_block(up(p, 1))) {
        return false;
    }
    let wart = st("nether_wart_block");
    l.set_block(p, wart, 2);
    for _ in 0..200 {
        let x = r.next_int(6) - r.next_int(6);
        let y = r.next_int(2) - r.next_int(5);
        let q = off(p, x, y, r.next_int(6) - r.next_int(6));
        if empty(l, q)
            && Dir::ALL
                .iter()
                .filter(|d| wart_support(l.get_block(rel(q, **d))))
                .count()
                == 1
        {
            l.set_block(q, wart, 2);
        }
    }
    for _ in 0..100 {
        let x = r.next_int(8) - r.next_int(8);
        let y = r.next_int(2) - r.next_int(7);
        let q = off(p, x, y, r.next_int(8) - r.next_int(8));
        if empty(l, q) && wart_support(l.get_block(up(q, 1))) {
            let mut n = next_int_inclusive(r, 1, 8);
            if r.next_int(6) == 0 {
                n *= 2;
            }
            if r.next_int(5) == 0 {
                n = 1;
            }
            weeping_column(l, r, q, n, 17, 25);
        }
    }
    true
}

fn bad_twisting_spot(l: &dyn WorldGenLevel, p: BlockPos) -> bool {
    !empty(l, p)
        || !matches!(
            bname(l.get_block(up(p, -1))),
            "netherrack" | "warped_nylium" | "warped_wart_block"
        )
}

/// `TwistingVinesFeature`.
pub fn twisting_vines(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    w: i32,
    h: i32,
    max: i32,
) -> bool {
    if bad_twisting_spot(l, p) {
        return false;
    }
    for _ in 0..w * w {
        let x = next_int_inclusive(r, -w, w);
        let y = next_int_inclusive(r, -h, h);
        let mut q = off(p, x, y, next_int_inclusive(r, -w, w));
        let mut outside = false;
        loop {
            q = up(q, -1);
            if !(l.min_y()..=l.max_y()).contains(&q.y) {
                outside = true;
                break;
            }
            if !empty(l, q) {
                break;
            }
        }
        if outside {
            continue;
        }
        q = up(q, 1);
        if bad_twisting_spot(l, q) {
            continue;
        }
        let mut n = next_int_inclusive(r, 1, max);
        if r.next_int(6) == 0 {
            n *= 2;
        }
        if r.next_int(5) == 0 {
            n = 1;
        }
        for i in 1..=n {
            if empty(l, q) {
                if i == n || !empty(l, up(q, 1)) {
                    let age = next_int_inclusive(r, 17, 25) as u8;
                    l.set_block(q, seti(st("twisting_vines"), "age", age), 2);
                    break;
                }
                l.set_block(q, st("twisting_vines_plant"), 2);
            }
            q = up(q, 1);
        }
    }
    true
}

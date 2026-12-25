//! Ocean and ice features.

use super::super::data;
use super::super::level::{
    HeightmapKind, Rand, WorldGenLevel, between, manhattan, off, shuffle, up,
};
use super::super::providers::IntP;
use super::ground::floor_f;
use super::tree::{is_dirt, random_horizontal};
use super::{is_water, st};
use crate::behavior::can_survive;
use crate::blocks;
use crate::vredstone::{Dir, bname, prop, rel, set, seti};
use atomic_protocol::types::BlockPos;
use std::f64::consts::PI;

fn is(s: u16, n: &str) -> bool {
    bname(s) == n
}

/// `KelpFeature`.
pub fn kelp(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    let mut q = BlockPos::new(p.x, l.height(HeightmapKind::OceanFloor, p.x, p.z), p.z);
    if !is_water(l.get_block(q)) {
        return false;
    }
    let (head, body) = (st("kelp"), st("kelp_plant"));
    let h = 1 + r.next_int(10);
    let mut placed = false;
    for i in 0..=h {
        if is_water(l.get_block(q)) && is_water(l.get_block(up(q, 1))) && can_survive(l, q, body) {
            if i == h {
                let age = r.next_int(4) as u8 + 20;
                l.set_block(q, seti(head, "age", age), 2);
                placed = true;
            } else {
                l.set_block(q, body, 2);
            }
        } else if i > 0 {
            let b = up(q, -1);
            if can_survive(l, b, head) && !is(l.get_block(up(b, -1)), "kelp") {
                let age = r.next_int(4) as u8 + 20;
                l.set_block(b, seti(head, "age", age), 2);
                placed = true;
            }
            break;
        }
        q = up(q, 1);
    }
    placed
}

/// `SeagrassFeature`.
pub fn seagrass(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, tall_chance: f32) -> bool {
    let x = p.x + r.next_int(8) - r.next_int(8);
    let z = p.z + r.next_int(8) - r.next_int(8);
    let q = BlockPos::new(x, l.height(HeightmapKind::OceanFloor, x, z), z);
    if !is_water(l.get_block(q)) {
        return false;
    }
    let tall = r.next_f64() < tall_chance as f64;
    let s = st(if tall { "tall_seagrass" } else { "seagrass" });
    if !can_survive(l, q, s) {
        return false;
    }
    if tall {
        let a = up(q, 1);
        if is_water(l.get_block(a)) {
            l.set_block(q, s, 2);
            l.set_block(a, set(s, "half", "upper"), 2);
        }
    } else {
        l.set_block(q, s, 2);
    }
    true
}

/// `SeaPickleFeature`.
pub fn sea_pickle(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, count: &IntP) -> bool {
    let mut placed = false;
    for _ in 0..count.sample(r) {
        let x = p.x + r.next_int(8) - r.next_int(8);
        let z = p.z + r.next_int(8) - r.next_int(8);
        let q = BlockPos::new(x, l.height(HeightmapKind::OceanFloor, x, z), z);
        let s = seti(st("sea_pickle"), "pickles", r.next_int(4) as u8 + 1);
        if is_water(l.get_block(q)) && can_survive(l, q, s) {
            l.set_block(q, s, 2);
            placed = true;
        }
    }
    placed
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoralKind {
    Tree,
    Claw,
    Mushroom,
}

fn random_of_tag(r: Rand, tag: &str) -> Option<&'static str> {
    let v = data::tag_entries("block", tag);
    if v.is_empty() {
        None
    } else {
        Some(v[r.next_int(v.len() as i32) as usize])
    }
}

fn coral_block(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, s: u16) -> bool {
    let a = up(p, 1);
    let c = l.get_block(p);
    if !(is_water(c) || crate::vredstone::tagged(c, "corals")) || !is_water(l.get_block(a)) {
        return false;
    }
    l.set_block(p, s, 3);
    if r.next_f32() < 0.25 {
        if let Some(n) = random_of_tag(r, "corals") {
            l.set_block(a, st(n), 2);
        }
    } else if r.next_f32() < 0.05 {
        let n = r.next_int(4) as u8 + 1;
        l.set_block(a, seti(st("sea_pickle"), "pickles", n), 2);
    }
    for d in Dir::HORIZONTAL {
        if r.next_f32() < 0.2 {
            let q = rel(p, d);
            if is_water(l.get_block(q))
                && let Some(n) = random_of_tag(r, "wall_corals")
            {
                let mut s = st(n);
                if prop(s, "facing").is_some() {
                    s = set(s, "facing", d.name());
                }
                l.set_block(q, s, 2);
            }
        }
    }
    true
}

/// `CoralFeature`s.
pub fn coral(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, kind: CoralKind) -> bool {
    let Some(n) = random_of_tag(r, "coral_blocks") else {
        return false;
    };
    let s = st(n);
    match kind {
        CoralKind::Tree => {
            let mut q = p;
            for _ in 0..r.next_int(3) + 1 {
                if !coral_block(l, r, q, s) {
                    return true;
                }
                q = up(q, 1);
            }
            let n = r.next_int(3) + 2;
            let mut dirs = Dir::HORIZONTAL;
            shuffle(&mut dirs, r);
            for d in &dirs[..n as usize] {
                let mut c = rel(q, *d);
                let len = r.next_int(5) + 2;
                let mut run = 0;
                let mut i = 0;
                while i < len && coral_block(l, r, c, s) {
                    run += 1;
                    c = up(c, 1);
                    if i == 0 || run >= 2 && r.next_f32() < 0.25 {
                        c = rel(c, *d);
                        run = 0;
                    }
                    i += 1;
                }
            }
            true
        }
        CoralKind::Claw => {
            if !coral_block(l, r, p, s) {
                return false;
            }
            let d = random_horizontal(r);
            let n = r.next_int(2) + 2;
            let mut dirs = [d, d.cw(), d.ccw()];
            shuffle(&mut dirs, r);
            for e in &dirs[..n as usize] {
                let mut q = p;
                let first = r.next_int(2) + 1;
                q = rel(q, *e);
                let (grow, len) = if *e == d {
                    (d, r.next_int(3) + 2)
                } else {
                    q = up(q, 1);
                    let g = [*e, Dir::Up][r.next_int(2) as usize];
                    (g, r.next_int(3) + 3)
                };
                let mut i = 0;
                while i < first && coral_block(l, r, q, s) {
                    q = rel(q, grow);
                    i += 1;
                }
                q = up(rel(q, grow.opposite()), 1);
                for _ in 0..len {
                    q = rel(q, d);
                    if !coral_block(l, r, q, s) {
                        break;
                    }
                    if r.next_f32() < 0.25 {
                        q = up(q, 1);
                    }
                }
            }
            true
        }
        CoralKind::Mushroom => {
            let h = r.next_int(3) + 3;
            let w = r.next_int(3) + 3;
            let d = r.next_int(3) + 3;
            let sink = r.next_int(3) + 1;
            for x in 0..=w {
                for y in 0..=h {
                    for z in 0..=d {
                        let q = off(p, x, y - sink, z);
                        let (ex, ey, ez) = (x == 0 || x == w, y == 0 || y == h, z == 0 || z == d);
                        if !(ex && ey)
                            && !(ez && ey)
                            && !(ex && ez)
                            && (ex || ey || ez)
                            && r.next_f32() >= 0.1
                        {
                            coral_block(l, r, q, s);
                        }
                    }
                }
            }
            true
        }
    }
}

/// `UnderwaterMagmaFeature`.
pub fn underwater_magma(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    p: BlockPos,
    range: i32,
    radius: i32,
    chance: f32,
) -> bool {
    if !is_water(l.get_block(p)) {
        return false;
    }
    let mut q = p;
    let mut i = 1;
    while i < range && is_water(l.get_block(q)) {
        q = up(q, -1);
        i += 1;
    }
    if is_water(l.get_block(q)) {
        return false;
    }
    let open = |l: &dyn WorldGenLevel, p: BlockPos| {
        let s = l.get_block(p);
        is_water(s) || blocks::is_air(s)
    };
    let mut any = false;
    for c in between(
        off(q, -radius, -radius, -radius),
        off(q, radius, radius, radius),
    ) {
        if r.next_f32() < chance
            && !open(l, c)
            && !open(l, up(c, -1))
            && !Dir::HORIZONTAL.iter().any(|d| open(l, rel(c, *d)))
        {
            l.set_block(c, st("magma_block"), 2);
            any = true;
        }
    }
    any
}

/// `BlueIceFeature`.
pub fn blue_ice(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    if p.y > l.sea_level() - 1 || (!is_water(l.get_block(p)) && !is_water(l.get_block(up(p, -1)))) {
        return false;
    }
    if !Dir::ALL
        .iter()
        .any(|d| *d != Dir::Down && is(l.get_block(rel(p, *d)), "packed_ice"))
    {
        return false;
    }
    let ice = st("blue_ice");
    l.set_block(p, ice, 2);
    for _ in 0..200 {
        let y = r.next_int(5) - r.next_int(6);
        let mut w = 3;
        if y < 2 {
            w += y / 2;
        }
        if w >= 1 {
            let x = r.next_int(w) - r.next_int(w);
            let q = off(p, x, y, r.next_int(w) - r.next_int(w));
            let s = l.get_block(q);
            if (blocks::is_air(s) || matches!(bname(s), "water" | "packed_ice" | "ice"))
                && Dir::ALL
                    .iter()
                    .any(|d| is(l.get_block(rel(q, *d)), "blue_ice"))
            {
                l.set_block(q, ice, 2);
            }
        }
    }
    true
}

/// `IceSpikeFeature`.
pub fn ice_spike(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    let mut p = p;
    while blocks::is_air(l.get_block(p)) && p.y > l.min_y() + 2 {
        p = up(p, -1);
    }
    if !is(l.get_block(p), "snow_block") {
        return false;
    }
    p = up(p, r.next_int(4));
    let h = r.next_int(4) + 7;
    let w = h / 4 + r.next_int(2);
    if w > 1 && r.next_int(60) == 0 {
        p = up(p, 10 + r.next_int(30));
    }
    let ice = st("packed_ice");
    let soft = |s: u16| blocks::is_air(s) || is_dirt(s) || matches!(bname(s), "snow_block" | "ice");
    for y in 0..h {
        let f = (1.0 - y as f32 / h as f32) * w as f32;
        let c = f.ceil() as i32;
        for x in -c..=c {
            let f1 = x.abs() as f32 - 0.25;
            for z in -c..=c {
                let f2 = z.abs() as f32 - 0.25;
                if (x == 0 && z == 0 || f1 * f1 + f2 * f2 <= f * f)
                    && (x != -c && x != c && z != -c && z != c || r.next_f32() <= 0.75)
                {
                    let q = off(p, x, y, z);
                    if soft(l.get_block(q)) {
                        l.set_block(q, ice, 3);
                    }
                    if y != 0 && c > 1 {
                        let q = off(p, x, -y, z);
                        if soft(l.get_block(q)) {
                            l.set_block(q, ice, 3);
                        }
                    }
                }
            }
        }
    }
    let n = (w - 1).clamp(0, 1);
    for x in -n..=n {
        for z in -n..=n {
            let mut q = off(p, x, -1, z);
            let mut left = 50;
            if x.abs() == 1 && z.abs() == 1 {
                left = r.next_int(5);
            }
            while q.y > 50 {
                let s = l.get_block(q);
                if !soft(s) && !is(s, "packed_ice") {
                    break;
                }
                l.set_block(q, ice, 3);
                q = up(q, -1);
                left -= 1;
                if left <= 0 {
                    q = up(q, -(r.next_int(5) + 1));
                    left = r.next_int(5);
                }
            }
        }
    }
    true
}

fn iceberg_state(s: u16) -> bool {
    matches!(bname(s), "packed_ice" | "snow_block" | "blue_ice")
}

fn radius_round(r: Rand, y: i32, h: i32, major: i32) -> i32 {
    let f = 3.5 - r.next_f32();
    let mut f1 = (1.0 - (y as f64).powi(2) as f32 / (h as f32 * f)) * major as f32;
    if h > 15 + r.next_int(5) {
        let i = if y < 3 + r.next_int(6) { y / 2 } else { y };
        f1 = (1.0 - i as f32 / (h as f32 * f * 0.4)) * major as f32;
    }
    (f1 / 2.0).ceil() as i32
}

fn radius_ellipse(y: i32, h: i32, max: i32) -> i32 {
    ((1.0 - (y as f64).powi(2) as f32 / (h as f32 * 1.0)) * max as f32 / 2.0).ceil() as i32
}

fn radius_steep(r: Rand, y: i32, h: i32, max: i32) -> i32 {
    let f = 1.0 + r.next_f32() / 2.0;
    ((1.0 - y as f32 / (h as f32 * f)) * max as f32 / 2.0).ceil() as i32
}

fn ellipse(x: i32, z: i32, c: (i32, i32), major: i32, minor: i32, angle: f64) -> f64 {
    let (dx, dz) = ((x - c.0) as f64, (z - c.1) as f64);
    ((dx * angle.cos() - dz * angle.sin()) / major as f64).powi(2)
        + ((dx * angle.sin() + dz * angle.cos()) / minor as f64).powi(2)
        - 1.0
}

/// `IcebergFeature`.
pub fn iceberg(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, state: u16) -> bool {
    let p = BlockPos::new(p.x, l.sea_level(), p.z);
    let snow = r.next_f64() > 0.7;
    let angle = r.next_f64() * 2.0 * PI;
    let ellipse_radius = 11 - r.next_int(5);
    let minor = 3 + r.next_int(3);
    let elliptical = r.next_f64() > 0.7;
    let mut height = if elliptical {
        r.next_int(6) + 6
    } else {
        r.next_int(15) + 3
    };
    if !elliptical && r.next_f64() > 0.9 {
        height += r.next_int(19) + 7;
    }
    let depth = (height + r.next_int(11)).min(18);
    let major = (height + r.next_int(7) - r.next_int(5)).min(11);
    let w = if elliptical { ellipse_radius } else { 11 };
    let block = |l: &mut dyn WorldGenLevel,
                 r: Rand,
                 h: i32,
                 (x, y, z): (i32, i32, i32),
                 radius: i32,
                 maj: i32| {
        let d = if elliptical {
            let mut c = minor;
            if y > 0 && h - y <= 3 {
                c = minor - (4 - (h - y));
            }
            ellipse(x, z, (0, 0), maj, c, angle)
        } else {
            let f = 10.0 * r.next_f32().clamp(0.2, 0.8) / radius as f32;
            f as f64 + (x as f64).powi(2) + (z as f64).powi(2) - (radius as f64).powi(2)
        };
        if d >= 0.0 {
            return;
        }
        let d1 = if elliptical {
            -0.5
        } else {
            (-6 - r.next_int(3)) as f64
        };
        if d > d1 && r.next_f64() > 0.9 {
            return;
        }
        // setIcebergBlock
        let q = off(p, x, y, z);
        let s = l.get_block(q);
        if blocks::is_air(s) || matches!(bname(s), "snow_block" | "ice" | "water") {
            let thick = !elliptical || r.next_f64() > 0.05;
            let i = if elliptical { 3 } else { 2 };
            let left = h - y;
            if snow
                && !is_water(s)
                && left as f64 <= r.next_int((h / i).max(1)) as f64 + h as f64 * 0.6
                && thick
            {
                l.set_block(q, st("snow_block"), 3);
            } else {
                l.set_block(q, state, 3);
            }
        }
    };
    for x in -w..w {
        for z in -w..w {
            for y in 0..height {
                let rad = if elliptical {
                    radius_ellipse(y, height, major)
                } else {
                    radius_round(r, y, height, major)
                };
                if elliptical || x < rad {
                    block(l, r, height, (x, y, z), rad, w);
                }
            }
        }
    }
    smooth(l, p, major, height, elliptical, ellipse_radius);
    for x in -w..w {
        for z in -w..w {
            for y in (-depth + 1..=-1).rev() {
                let maj = if elliptical {
                    (w as f32 * (1.0 - (y as f64).powi(2) as f32 / (depth as f32 * 8.0))).ceil()
                        as i32
                } else {
                    w
                };
                let rad = radius_steep(r, -y, depth, major);
                if x < rad {
                    block(l, r, depth, (x, y, z), rad, maj);
                }
            }
        }
    }
    let cut = if elliptical {
        r.next_f64() > 0.1
    } else {
        r.next_f64() > 0.7
    };
    if cut {
        cut_out(
            l,
            r,
            major,
            height,
            p,
            elliptical,
            ellipse_radius,
            angle,
            minor,
        );
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn cut_out(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    major: i32,
    h: i32,
    p: BlockPos,
    elliptical: bool,
    er: i32,
    angle: f64,
    minor: i32,
) {
    let sx = if r.next_bool() { -1 } else { 1 };
    let sz = if r.next_bool() { -1 } else { 1 };
    let side = |r: Rand| {
        let mut v = r.next_int((major / 2 - 2).max(1));
        if r.next_bool() {
            v = major / 2 + 1 - r.next_int((major - major / 2 - 1).max(1));
        }
        v
    };
    let mut a = side(r);
    let mut b = side(r);
    if elliptical {
        a = r.next_int((er - 5).max(1));
        b = a;
    }
    let c = (sx * a, sz * b);
    let d = if elliptical {
        angle + PI / 2.0
    } else {
        r.next_f64() * 2.0 * PI
    };
    for y in 0..h - 3 {
        let rad = radius_round(r, y, h, major);
        carve(l, rad, y, p, false, d, c, er, minor);
    }
    let mut y = -1;
    while y > -h + r.next_int(5) {
        let rad = radius_steep(r, -y, h, major);
        carve(l, rad, y, p, true, d, c, er, minor);
        y -= 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn carve(
    l: &mut dyn WorldGenLevel,
    rad: i32,
    y: i32,
    p: BlockPos,
    water: bool,
    d: f64,
    c: (i32, i32),
    major: i32,
    minor: i32,
) {
    let i = rad + 1 + major / 3;
    let i1 = (rad - 3).min(3) + minor / 2 - 1;
    for x in -i..i {
        for z in -i..i {
            if ellipse(x, z, c, i, i1, d) < 0.0 {
                let q = off(p, x, y, z);
                if iceberg_state(l.get_block(q)) {
                    if water {
                        l.set_block(q, st("water"), 3);
                    } else {
                        l.set_block(q, 0, 3);
                        if is(l.get_block(up(q, 1)), "snow") {
                            l.set_block(up(q, 1), 0, 3);
                        }
                    }
                }
            }
        }
    }
}

fn smooth(
    l: &mut dyn WorldGenLevel,
    p: BlockPos,
    major: i32,
    h: i32,
    elliptical: bool,
    minor: i32,
) {
    let i = if elliptical { minor } else { major / 2 };
    for x in -i..=i {
        for z in -i..=i {
            for y in 0..=h {
                let q = off(p, x, y, z);
                let s = l.get_block(q);
                if iceberg_state(s) || is(s, "snow") {
                    if blocks::is_air(l.get_block(up(q, -1))) {
                        l.set_block(q, 0, 3);
                        l.set_block(up(q, 1), 0, 3);
                    } else if iceberg_state(s) {
                        let open = Dir::HORIZONTAL
                            .iter()
                            .filter(|d| !iceberg_state(l.get_block(rel(q, **d))))
                            .count();
                        if open >= 3 {
                            l.set_block(q, 0, 3);
                        }
                    }
                }
            }
        }
    }
}

/// Distance helper re-exported for tests of the coral shapes.
pub fn reach(a: BlockPos, b: BlockPos) -> i32 {
    manhattan(a, b).max(floor_f(0.0))
}

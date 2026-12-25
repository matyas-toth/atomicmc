//! `SculkPatchFeature` with the worldgen `SculkSpreader`.

use super::super::data::{f32_of, i32_of};
use super::super::level::{Rand, WorldGenLevel, between, manhattan, off, shuffle, up};
use super::super::providers::IntP;
use super::cave::multiface_state;
use super::config::BlockSet;
use super::st;
use crate::behavior;
use crate::blocks;
use crate::vredstone::{Dir, bname, face_sturdy, flag, prop, rel, setb, tagged};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;
use serde_json::Value;

/// `SculkPatchConfiguration`.
pub struct SculkPatch {
    charges: i32,
    amount: i32,
    attempts: i32,
    growth_rounds: i32,
    spread_rounds: i32,
    rare: IntP,
    catalyst: f32,
}

struct Cursor {
    pos: BlockPos,
    charge: i32,
    decay: i32,
    delay: i32,
    /// `None` until the cursor has moved over a sculk block.
    faces: Option<Vec<Dir>>,
}

/// `state.getBlock() instanceof SculkBehaviour`.
fn is_sculk(s: u16) -> bool {
    matches!(bname(s), "sculk" | "sculk_vein")
}

fn full(s: u16) -> bool {
    atomic_data::state_props::full_block(s)
}

impl SculkPatch {
    pub fn parse(c: &'static Value) -> Self {
        SculkPatch {
            charges: i32_of(&c["charge_count"]),
            amount: i32_of(&c["amount_per_charge"]),
            attempts: i32_of(&c["spread_attempts"]),
            growth_rounds: i32_of(&c["growth_rounds"]),
            spread_rounds: i32_of(&c["spread_rounds"]),
            rare: IntP::parse(&c["extra_rare_growths"]),
            catalyst: f32_of(&c["catalyst_chance"]),
        }
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let s = l.get_block(p);
        let source = bname(s) == "water" && state_bits::fluid_source(s);
        let can = is_sculk(s)
            || (blocks::is_air(s) || source)
                && Dir::ALL.iter().any(|d| full(l.get_block(rel(p, *d))));
        if !can {
            return false;
        }
        let replaceable = BlockSet::tag("sculk_replaceable_world_gen");
        for round in 0..self.spread_rounds + self.growth_rounds {
            let mut cursors: Vec<Cursor> = Vec::new();
            for _ in 0..self.charges {
                let mut charge = self.amount;
                while charge > 0 {
                    let m = charge.min(1000);
                    if cursors.len() < 32 {
                        cursors.push(Cursor {
                            pos: p,
                            charge: m,
                            decay: 1,
                            delay: 0,
                            faces: None,
                        });
                    }
                    charge -= m;
                }
            }
            let convert = round < self.spread_rounds;
            for _ in 0..self.attempts {
                update_cursors(l, r, p, &mut cursors, convert, &replaceable);
            }
        }
        let below = up(p, -1);
        if r.next_f32() <= self.catalyst && full(l.get_block(below)) {
            l.set_block(p, st("sculk_catalyst"), 3);
        }
        for _ in 0..self.rare.sample(r) {
            let x = r.next_int(5) - 2;
            let q = off(p, x, 0, r.next_int(5) - 2);
            if blocks::is_air(l.get_block(q)) && face_sturdy(l.get_block(up(q, -1)), Dir::Up) {
                l.set_block(q, setb(st("sculk_shrieker"), "can_summon", true), 3);
            }
        }
        true
    }
}

fn update_cursors(
    l: &mut dyn WorldGenLevel,
    r: Rand,
    origin: BlockPos,
    cursors: &mut Vec<Cursor>,
    convert: bool,
    rep: &BlockSet,
) {
    if cursors.is_empty() {
        return;
    }
    let mut keep: Vec<Cursor> = Vec::new();
    let mut at: FxHashMap<BlockPos, i32> = FxHashMap::default();
    for mut c in cursors.drain(..) {
        let far = (c.pos.x - origin.x)
            .abs()
            .max((c.pos.y - origin.y).abs())
            .max((c.pos.z - origin.z).abs());
        if far > 1024 {
            continue;
        }
        c.update(l, r, origin, convert, rep);
        if c.charge > 0 {
            // Worldgen spreaders never merge cursors; the map only drives particles.
            at.insert(c.pos, c.charge);
            keep.push(c);
        }
    }
    *cursors = keep;
}

impl Cursor {
    fn update(
        &mut self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        origin: BlockPos,
        convert: bool,
        rep: &BlockSet,
    ) {
        if self.charge <= 0 {
            return;
        }
        if self.delay > 0 {
            self.delay -= 1;
            return;
        }
        let mut s = l.get_block(self.pos);
        if convert && spread_vein(l, self.pos, s, &self.faces) && bname(s) != "sculk" {
            // `canChangeBlockStateOnSpread`
            s = l.get_block(self.pos);
        }
        self.charge = self.use_charge(l, r, s, origin, convert, rep);
        if self.charge <= 0 {
            discharged(l, s, self.pos);
            return;
        }
        if let Some(next) = next_pos(l, r, self.pos) {
            discharged(l, s, self.pos);
            self.pos = next;
            let (dx, dz) = ((next.x - origin.x) as f64, (next.z - origin.z) as f64);
            if dx * dx + dz * dz >= 225.0 {
                self.charge = 0;
                return;
            }
            s = l.get_block(next);
        }
        if is_sculk(s) {
            self.faces = Some(available_faces(s));
        }
        self.decay = if is_sculk(s) {
            1
        } else {
            (self.decay - 1).max(0)
        };
        self.delay = 1;
    }

    fn use_charge(
        &self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        s: u16,
        origin: BlockPos,
        convert: bool,
        rep: &BlockSet,
    ) -> i32 {
        let charge = self.charge;
        match bname(s) {
            "sculk" => {
                if charge == 0 || r.next_int(5) != 0 {
                    return charge;
                }
                let p = self.pos;
                let (dx, dy, dz) = (
                    (p.x - origin.x) as f64,
                    (p.y - origin.y) as f64,
                    (p.z - origin.z) as f64,
                );
                let dist = dx * dx + dy * dy + dz * dz;
                let near = dist < 1.0;
                if !near && can_grow(l, p) {
                    if r.next_int(50) < charge {
                        let a = up(p, 1);
                        let mut g = if r.next_int(11) == 0 {
                            setb(st("sculk_shrieker"), "can_summon", true)
                        } else {
                            st("sculk_sensor")
                        };
                        if state_bits::fluid_kind(l.get_block(a)) != 0 {
                            g = setb(g, "waterlogged", true);
                        }
                        l.set_block(a, g, 3);
                    }
                    (charge - 50).max(0)
                } else if r.next_int(10) != 0 {
                    charge
                } else {
                    let penalty = if near {
                        1
                    } else {
                        let f = dist.sqrt() as f32 - 1.0;
                        let m = (f * f / (23 * 23) as f32).min(1.0);
                        ((charge as f32 * m * 0.5) as i32).max(1)
                    };
                    charge - penalty
                }
            }
            "sculk_vein" => {
                if convert && place_sculk(l, r, self.pos, rep) {
                    charge - 1
                } else if r.next_int(5) == 0 {
                    (charge as f32 * 0.5).floor() as i32
                } else {
                    charge
                }
            }
            _ => {
                if self.decay > 0 {
                    charge
                } else {
                    0
                }
            }
        }
    }
}

/// `MultifaceBlock.availableFaces` (empty for sculk itself).
fn available_faces(s: u16) -> Vec<Dir> {
    if bname(s) != "sculk_vein" {
        return Vec::new();
    }
    Dir::ALL.into_iter().filter(|d| flag(s, d.name())).collect()
}

fn can_grow(l: &dyn WorldGenLevel, p: BlockPos) -> bool {
    let a = l.get_block(up(p, 1));
    if !(blocks::is_air(a) || bname(a) == "water" && state_bits::fluid_source(a)) {
        return false;
    }
    let mut n = 0;
    for q in between(off(p, -4, 0, -4), off(p, 4, 2, 4)) {
        if matches!(bname(l.get_block(q)), "sculk_sensor" | "sculk_shrieker") {
            n += 1;
        }
        if n > 2 {
            return false;
        }
    }
    true
}

/// `SculkVeinBlock.attemptPlaceSculk`.
fn place_sculk(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, rep: &BlockSet) -> bool {
    let s = l.get_block(p);
    let mut dirs = Dir::ALL;
    shuffle(&mut dirs, r);
    for d in dirs {
        if flag(s, d.name()) {
            let q = rel(p, d);
            if rep.has(l.get_block(q)) {
                let sculk = st("sculk");
                l.set_block(q, sculk, 3);
                spread_all(l, q, sculk, false);
                for e in Dir::ALL {
                    if e != d.opposite() {
                        let a = rel(q, e);
                        let c = l.get_block(a);
                        if bname(c) == "sculk_vein" {
                            discharged(l, c, a);
                        }
                    }
                }
                return true;
            }
        }
    }
    false
}

/// `SculkVeinBlock.onDischarged`; other blocks do nothing.
fn discharged(l: &mut dyn WorldGenLevel, s: u16, p: BlockPos) {
    if bname(s) != "sculk_vein" {
        return;
    }
    let mut s = s;
    for d in Dir::ALL {
        if flag(s, d.name()) && bname(l.get_block(rel(p, d))) == "sculk" {
            s = setb(s, d.name(), false);
        }
    }
    if !Dir::ALL.iter().any(|d| flag(s, d.name())) {
        s = if state_bits::fluid_kind(l.get_block(p)) == 0 {
            0
        } else {
            st("water")
        };
    }
    l.set_block(p, s, 3);
}

/// `SculkBehaviour.attemptSpreadVein`.
fn spread_vein(l: &mut dyn WorldGenLevel, p: BlockPos, s: u16, faces: &Option<Vec<Dir>>) -> bool {
    if is_sculk(s) {
        return spread_all(l, p, s, false);
    }
    match faces {
        None => {
            let s = l.get_block(p);
            spread_all(l, p, s, true)
        }
        Some(f) if !f.is_empty() => {
            if !(blocks::is_air(s) || state_bits::fluid_kind(s) == 1 && state_bits::fluid_source(s))
            {
                return false;
            }
            // SculkVeinBlock.regrow
            let mut v = st("sculk_vein");
            let mut any = false;
            for d in f {
                if behavior::multiface_can_attach(l, p, *d) {
                    v = setb(v, d.name(), true);
                    any = true;
                }
            }
            if !any {
                return false;
            }
            if state_bits::fluid_kind(s) != 0 {
                v = setb(v, "waterlogged", true);
            }
            l.set_block(p, v, 3);
            true
        }
        _ => spread_all(l, p, s, false),
    }
}

/// `MultifaceSpreader.spreadAll` with the sculk vein configuration.
fn spread_all(l: &mut dyn WorldGenLevel, p: BlockPos, s: u16, same_space: bool) -> bool {
    let other = bname(s) != "sculk_vein";
    let mut n = 0;
    for from in Dir::ALL {
        if !(other || flag(s, from.name())) {
            continue;
        }
        for face in Dir::ALL {
            if face.axis() == from.axis()
                || !(other || flag(s, from.name()) && !flag(s, face.name()))
            {
                continue;
            }
            let kinds = [
                (p, face),
                (rel(p, face), from),
                (rel(rel(p, face), from), face.opposite()),
            ];
            for (q, f) in kinds.into_iter().take(if same_space { 1 } else { 3 }) {
                let c = l.get_block(q);
                if !vein_replaceable(l, p, q, f, c) || bname(c) == "sculk_vein" && flag(c, f.name())
                {
                    continue;
                }
                if !behavior::multiface_can_attach(l, q, f) {
                    continue;
                }
                if let Some(v) = multiface_state(l, "sculk_vein", c, q, f) {
                    l.mark_post_process(q);
                    l.set_block(q, v, 2);
                    n += 1;
                }
                break;
            }
        }
    }
    n > 0
}

/// `SculkVeinSpreaderConfig.stateCanBeReplaced`.
fn vein_replaceable(l: &dyn WorldGenLevel, p: BlockPos, q: BlockPos, f: Dir, c: u16) -> bool {
    if matches!(
        bname(l.get_block(rel(q, f))),
        "sculk" | "sculk_catalyst" | "moving_piston"
    ) {
        return false;
    }
    if manhattan(p, q) == 2 && face_sturdy(l.get_block(rel(p, f.opposite())), f) {
        return false;
    }
    let k = state_bits::fluid_kind(c);
    (k == 0 || k == 1 && state_bits::fluid_source(c))
        && !tagged(c, "fire")
        && (state_bits::replaceable(c) || bname(c) == "sculk_vein")
}

/// `ChargeCursor.getValidMovementPos`.
fn next_pos(l: &dyn WorldGenLevel, r: Rand, p: BlockPos) -> Option<BlockPos> {
    let mut offs: Vec<BlockPos> = between(BlockPos::new(-1, -1, -1), BlockPos::new(1, 1, 1))
        .filter(|o| (o.x == 0 || o.y == 0 || o.z == 0) && (o.x, o.y, o.z) != (0, 0, 0))
        .collect();
    shuffle(&mut offs, r);
    let mut found = None;
    for o in offs {
        let q = off(p, o.x, o.y, o.z);
        let s = l.get_block(q);
        if is_sculk(s) && unobstructed(l, p, q) {
            found = Some(q);
            let substrate = bname(s) == "sculk_vein"
                && Dir::ALL.iter().any(|d| {
                    flag(s, d.name()) && tagged(l.get_block(rel(q, *d)), "sculk_replaceable")
                });
            if substrate {
                break;
            }
        }
    }
    found
}

fn unobstructed(l: &dyn WorldGenLevel, a: BlockPos, b: BlockPos) -> bool {
    if manhattan(a, b) == 1 {
        return true;
    }
    let (x, y, z) = (b.x - a.x, b.y - a.y, b.z - a.z);
    let dx = if x < 0 { Dir::West } else { Dir::East };
    let dy = if y < 0 { Dir::Down } else { Dir::Up };
    let dz = if z < 0 { Dir::North } else { Dir::South };
    let ok = |d: Dir| !face_sturdy(l.get_block(rel(a, d)), d.opposite());
    if x == 0 {
        ok(dy) || ok(dz)
    } else if y == 0 {
        ok(dx) || ok(dz)
    } else {
        ok(dx) || ok(dy)
    }
}

/// Whether a block carries a waterlogged property (kept for the vein placement tests).
pub fn waterloggable(s: u16) -> bool {
    prop(s, "waterlogged").is_some()
}

//! Desert pyramids, jungle temples and swamp huts (`ScatteredFeaturePiece`).

use super::super::feature::tree::random_horizontal;
use super::super::level::{HeightmapKind, Rand};
use super::super::random::{LegacyRandom, RandomSource, WorldgenRandom};
use super::super::template::{BoundingBox, Rotation};
use super::piece::{Draw, With, make_box, persistent_mob, st};
use super::templates::on_top;
use super::{Body, Ctx, Piece, Placing, Shape, Start, Stub};
use crate::vredstone::Dir;
use atomic_protocol::types::BlockPos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scattered {
    DesertPyramid,
    JungleTemple,
    SwampHut,
}

struct ScatteredPiece {
    kind: Scattered,
    facing: Dir,
}

impl Scattered {
    fn size(self) -> (i32, i32, i32) {
        match self {
            Scattered::DesertPyramid => (21, 15, 21),
            Scattered::JungleTemple => (12, 10, 15),
            Scattered::SwampHut => (7, 7, 9),
        }
    }
}

impl Shape for Scattered {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let (w, h, l) = self.size();
        if *self != Scattered::SwampHut && c.lowest_y(c.cx * 16, c.cz * 16, w, l) < c.sea_level() {
            return None;
        }
        on_top(c, HeightmapKind::WorldSurfaceWg, move |c| {
            let facing = random_horizontal(&mut c.r);
            let bb = make_box(c.cx * 16, 64, c.cz * 16, facing, w, h, l);
            vec![Piece {
                bb,
                body: Box::new(ScatteredPiece {
                    kind: *self,
                    facing,
                }),
            }]
        })
    }

    fn after_place(&self, p: &mut Placing, start: &Start) {
        if *self == Scattered::DesertPyramid {
            let piece = &start.pieces[0];
            let facing = if let Some(f) = piece.body.facing() {
                f
            } else {
                return;
            };
            let bb = settle(Scattered::DesertPyramid, piece.bb, p);
            suspicious_sand(p, bb, facing);
        }
    }
}

/// Height the piece moves to. The original stores what the first decorated chunk saw; the start
/// chunk is that chunk here, whatever the order.
fn settle(kind: Scattered, bb: BoundingBox, p: &Placing) -> BoundingBox {
    let map = HeightmapKind::MotionBlockingNoLeaves;
    let to = match kind {
        Scattered::DesertPyramid => {
            // updateHeightPositionToLowestGroundHeight(level, -random.nextInt(3))
            let mut y = p.l.max_y() + 1;
            for z in bb.min.z..=bb.max.z {
                for x in bb.min.x..=bb.max.x {
                    y = y.min(p.l.height(map, x, z));
                }
            }
            let mut r = WorldgenRandom::xoroshiro(0);
            let seed = r.set_decoration_seed(p.l.seed(), p.start.0 * 16, p.start.1 * 16);
            r.set_feature_seed(seed, p.def.index, p.def.step as i32);
            y - r.next_int(3)
        }
        _ => {
            // updateAverageGroundHeight(level, box, 0)
            let (x0, z0) = (p.start.0 * 16, p.start.1 * 16);
            let (mut sum, mut n) = (0, 0);
            for z in bb.min.z.max(z0)..=bb.max.z.min(z0 + 15) {
                for x in bb.min.x.max(x0)..=bb.max.x.min(x0 + 15) {
                    sum += p.l.height(map, x, z);
                    n += 1;
                }
            }
            sum / n.max(1)
        }
    };
    bb.moved(0, to - bb.min.y, 0)
}

impl Body for ScatteredPiece {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let bb = settle(self.kind, *bb, p);
        if self.kind == Scattered::DesertPyramid {
            // The height offset draws from the random in every chunk.
            p.r.next_int(3);
        }
        let mut d = Draw::new(p, bb, Some(self.facing));
        match self.kind {
            Scattered::DesertPyramid => desert_pyramid(&mut d),
            Scattered::JungleTemple => jungle_temple(&mut d),
            Scattered::SwampHut => swamp_hut(&mut d),
        }
    }

    fn facing(&self) -> Option<Dir> {
        Some(self.facing)
    }
}

fn desert_pyramid(d: &mut Draw) {
    const W: i32 = 21;
    const L: i32 = 21;
    d.fill(
        0,
        -4,
        0,
        W - 1,
        0,
        L - 1,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    for i in 1..=9 {
        d.fill(
            i,
            i,
            i,
            W - 1 - i,
            i,
            L - 1 - i,
            st("sandstone"),
            st("sandstone"),
            false,
        );
        d.fill(
            i + 1,
            i,
            i + 1,
            W - 2 - i,
            i,
            L - 2 - i,
            st("air"),
            st("air"),
            false,
        );
    }
    for i in 0..W {
        for i1 in 0..L {
            d.down(st("sandstone"), i, -5, i1);
        }
    }
    let state = st("sandstone_stairs").with("facing", "north");
    let state1 = st("sandstone_stairs").with("facing", "south");
    let state2 = st("sandstone_stairs").with("facing", "east");
    let state3 = st("sandstone_stairs").with("facing", "west");
    d.fill(0, 0, 0, 4, 9, 4, st("sandstone"), st("air"), false);
    d.fill(1, 10, 1, 3, 10, 3, st("sandstone"), st("sandstone"), false);
    d.put(state, 2, 10, 0);
    d.put(state1, 2, 10, 4);
    d.put(state2, 0, 10, 2);
    d.put(state3, 4, 10, 2);
    d.fill(W - 5, 0, 0, W - 1, 9, 4, st("sandstone"), st("air"), false);
    d.fill(
        W - 4,
        10,
        1,
        W - 2,
        10,
        3,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.put(state, W - 3, 10, 0);
    d.put(state1, W - 3, 10, 4);
    d.put(state2, W - 5, 10, 2);
    d.put(state3, W - 1, 10, 2);
    d.fill(8, 0, 0, 12, 4, 4, st("sandstone"), st("air"), false);
    d.fill(9, 1, 0, 11, 3, 4, st("air"), st("air"), false);
    d.put(st("cut_sandstone"), 9, 1, 1);
    d.put(st("cut_sandstone"), 9, 2, 1);
    d.put(st("cut_sandstone"), 9, 3, 1);
    d.put(st("cut_sandstone"), 10, 3, 1);
    d.put(st("cut_sandstone"), 11, 3, 1);
    d.put(st("cut_sandstone"), 11, 2, 1);
    d.put(st("cut_sandstone"), 11, 1, 1);
    d.fill(4, 1, 1, 8, 3, 3, st("sandstone"), st("air"), false);
    d.fill(4, 1, 2, 8, 2, 2, st("air"), st("air"), false);
    d.fill(12, 1, 1, 16, 3, 3, st("sandstone"), st("air"), false);
    d.fill(12, 1, 2, 16, 2, 2, st("air"), st("air"), false);
    d.fill(
        5,
        4,
        5,
        W - 6,
        4,
        L - 6,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.fill(9, 4, 9, 11, 4, 11, st("air"), st("air"), false);
    d.fill(
        8,
        1,
        8,
        8,
        3,
        8,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(
        12,
        1,
        8,
        12,
        3,
        8,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(
        8,
        1,
        12,
        8,
        3,
        12,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(
        12,
        1,
        12,
        12,
        3,
        12,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(1, 1, 5, 4, 4, 11, st("sandstone"), st("sandstone"), false);
    d.fill(
        W - 5,
        1,
        5,
        W - 2,
        4,
        11,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.fill(6, 7, 9, 6, 7, 11, st("sandstone"), st("sandstone"), false);
    d.fill(
        W - 7,
        7,
        9,
        W - 7,
        7,
        11,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.fill(
        5,
        5,
        9,
        5,
        7,
        11,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(
        W - 6,
        5,
        9,
        W - 6,
        7,
        11,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.put(st("air"), 5, 5, 10);
    d.put(st("air"), 5, 6, 10);
    d.put(st("air"), 6, 6, 10);
    d.put(st("air"), W - 6, 5, 10);
    d.put(st("air"), W - 6, 6, 10);
    d.put(st("air"), W - 7, 6, 10);
    d.fill(2, 4, 4, 2, 6, 4, st("air"), st("air"), false);
    d.fill(W - 3, 4, 4, W - 3, 6, 4, st("air"), st("air"), false);
    d.put(state, 2, 4, 5);
    d.put(state, 2, 3, 4);
    d.put(state, W - 3, 4, 5);
    d.put(state, W - 3, 3, 4);
    d.fill(1, 1, 3, 2, 2, 3, st("sandstone"), st("sandstone"), false);
    d.fill(
        W - 3,
        1,
        3,
        W - 2,
        2,
        3,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.put(st("sandstone"), 1, 1, 2);
    d.put(st("sandstone"), W - 2, 1, 2);
    d.put(st("sandstone_slab"), 1, 2, 2);
    d.put(st("sandstone_slab"), W - 2, 2, 2);
    d.put(state3, 2, 1, 2);
    d.put(state2, W - 3, 1, 2);
    d.fill(4, 3, 5, 4, 3, 17, st("sandstone"), st("sandstone"), false);
    d.fill(
        W - 5,
        3,
        5,
        W - 5,
        3,
        17,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.fill(3, 1, 5, 4, 2, 16, st("air"), st("air"), false);
    d.fill(W - 6, 1, 5, W - 5, 2, 16, st("air"), st("air"), false);
    for i3 in (5..=17).step_by(2) {
        d.put(st("cut_sandstone"), 4, 1, i3);
        d.put(st("chiseled_sandstone"), 4, 2, i3);
        d.put(st("cut_sandstone"), W - 5, 1, i3);
        d.put(st("chiseled_sandstone"), W - 5, 2, i3);
    }
    d.put(st("orange_terracotta"), 10, 0, 7);
    d.put(st("orange_terracotta"), 10, 0, 8);
    d.put(st("orange_terracotta"), 9, 0, 9);
    d.put(st("orange_terracotta"), 11, 0, 9);
    d.put(st("orange_terracotta"), 8, 0, 10);
    d.put(st("orange_terracotta"), 12, 0, 10);
    d.put(st("orange_terracotta"), 7, 0, 10);
    d.put(st("orange_terracotta"), 13, 0, 10);
    d.put(st("orange_terracotta"), 9, 0, 11);
    d.put(st("orange_terracotta"), 11, 0, 11);
    d.put(st("orange_terracotta"), 10, 0, 12);
    d.put(st("orange_terracotta"), 10, 0, 13);
    d.put(st("blue_terracotta"), 10, 0, 10);
    for i3 in (0..=W - 1).step_by(20) {
        d.put(st("cut_sandstone"), i3, 2, 1);
        d.put(st("orange_terracotta"), i3, 2, 2);
        d.put(st("cut_sandstone"), i3, 2, 3);
        d.put(st("cut_sandstone"), i3, 3, 1);
        d.put(st("orange_terracotta"), i3, 3, 2);
        d.put(st("cut_sandstone"), i3, 3, 3);
        d.put(st("orange_terracotta"), i3, 4, 1);
        d.put(st("chiseled_sandstone"), i3, 4, 2);
        d.put(st("orange_terracotta"), i3, 4, 3);
        d.put(st("cut_sandstone"), i3, 5, 1);
        d.put(st("orange_terracotta"), i3, 5, 2);
        d.put(st("cut_sandstone"), i3, 5, 3);
        d.put(st("orange_terracotta"), i3, 6, 1);
        d.put(st("chiseled_sandstone"), i3, 6, 2);
        d.put(st("orange_terracotta"), i3, 6, 3);
        d.put(st("orange_terracotta"), i3, 7, 1);
        d.put(st("orange_terracotta"), i3, 7, 2);
        d.put(st("orange_terracotta"), i3, 7, 3);
        d.put(st("cut_sandstone"), i3, 8, 1);
        d.put(st("cut_sandstone"), i3, 8, 2);
        d.put(st("cut_sandstone"), i3, 8, 3);
    }
    for i3 in (2..=W - 3).step_by(16) {
        d.put(st("cut_sandstone"), i3 - 1, 2, 0);
        d.put(st("orange_terracotta"), i3, 2, 0);
        d.put(st("cut_sandstone"), i3 + 1, 2, 0);
        d.put(st("cut_sandstone"), i3 - 1, 3, 0);
        d.put(st("orange_terracotta"), i3, 3, 0);
        d.put(st("cut_sandstone"), i3 + 1, 3, 0);
        d.put(st("orange_terracotta"), i3 - 1, 4, 0);
        d.put(st("chiseled_sandstone"), i3, 4, 0);
        d.put(st("orange_terracotta"), i3 + 1, 4, 0);
        d.put(st("cut_sandstone"), i3 - 1, 5, 0);
        d.put(st("orange_terracotta"), i3, 5, 0);
        d.put(st("cut_sandstone"), i3 + 1, 5, 0);
        d.put(st("orange_terracotta"), i3 - 1, 6, 0);
        d.put(st("chiseled_sandstone"), i3, 6, 0);
        d.put(st("orange_terracotta"), i3 + 1, 6, 0);
        d.put(st("orange_terracotta"), i3 - 1, 7, 0);
        d.put(st("orange_terracotta"), i3, 7, 0);
        d.put(st("orange_terracotta"), i3 + 1, 7, 0);
        d.put(st("cut_sandstone"), i3 - 1, 8, 0);
        d.put(st("cut_sandstone"), i3, 8, 0);
        d.put(st("cut_sandstone"), i3 + 1, 8, 0);
    }
    d.fill(
        8,
        4,
        0,
        12,
        6,
        0,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.put(st("air"), 8, 6, 0);
    d.put(st("air"), 12, 6, 0);
    d.put(st("orange_terracotta"), 9, 5, 0);
    d.put(st("chiseled_sandstone"), 10, 5, 0);
    d.put(st("orange_terracotta"), 11, 5, 0);
    d.fill(
        8,
        -14,
        8,
        12,
        -11,
        12,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(
        8,
        -10,
        8,
        12,
        -10,
        12,
        st("chiseled_sandstone"),
        st("chiseled_sandstone"),
        false,
    );
    d.fill(
        8,
        -9,
        8,
        12,
        -9,
        12,
        st("cut_sandstone"),
        st("cut_sandstone"),
        false,
    );
    d.fill(
        8,
        -8,
        8,
        12,
        -1,
        12,
        st("sandstone"),
        st("sandstone"),
        false,
    );
    d.fill(9, -11, 9, 11, -1, 11, st("air"), st("air"), false);
    d.put(st("stone_pressure_plate"), 10, -11, 10);
    d.fill(9, -13, 9, 11, -13, 11, st("tnt"), st("air"), false);
    d.put(st("air"), 8, -11, 10);
    d.put(st("air"), 8, -10, 10);
    d.put(st("chiseled_sandstone"), 7, -10, 10);
    d.put(st("cut_sandstone"), 7, -11, 10);
    d.put(st("air"), 12, -11, 10);
    d.put(st("air"), 12, -10, 10);
    d.put(st("chiseled_sandstone"), 13, -10, 10);
    d.put(st("cut_sandstone"), 13, -11, 10);
    d.put(st("air"), 10, -11, 8);
    d.put(st("air"), 10, -10, 8);
    d.put(st("chiseled_sandstone"), 10, -10, 7);
    d.put(st("cut_sandstone"), 10, -11, 7);
    d.put(st("air"), 10, -11, 12);
    d.put(st("air"), 10, -10, 12);
    d.put(st("chiseled_sandstone"), 10, -10, 13);
    d.put(st("cut_sandstone"), 10, -11, 13);
    for f in Dir::HORIZONTAL {
        let (x, _, z) = f.offset();
        d.chest(10 + x * 2, -11, 10 + z * 2, "desert_pyramid");
    }
    cellar_stairs(d);
    cellar_room(d);
}

/// Cellar origin in piece coordinates.
const CELLAR: (i32, i32, i32) = (16, -4, 13);

fn cellar_stairs(d: &mut Draw) {
    let (x, y, z) = CELLAR;
    let state = st("sandstone_stairs");
    d.put(Rotation::Ccw90.state(state), 13, -1, 17);
    d.put(Rotation::Ccw90.state(state), 14, -2, 17);
    d.put(Rotation::Ccw90.state(state), 15, -3, 17);
    let state1 = st("sand");
    let state2 = st("sandstone");
    let random_boolean = d.p.l.level_random().next_bool();
    d.put(state1, x - 4, y + 4, z + 4);
    d.put(state1, x - 3, y + 4, z + 4);
    d.put(state1, x - 2, y + 4, z + 4);
    d.put(state1, x - 1, y + 4, z + 4);
    d.put(state1, x, y + 4, z + 4);
    d.put(state1, x - 2, y + 3, z + 4);
    d.put(
        if random_boolean { state1 } else { state2 },
        x - 1,
        y + 3,
        z + 4,
    );
    d.put(
        if random_boolean { state2 } else { state1 },
        x,
        y + 3,
        z + 4,
    );
    d.put(state1, x - 1, y + 2, z + 4);
    d.put(state2, x, y + 2, z + 4);
    d.put(state1, x, y + 1, z + 4);
}

fn cellar_room(d: &mut Draw) {
    let (x, y, z) = CELLAR;
    let state = st("cut_sandstone");
    let state1 = st("chiseled_sandstone");
    d.fill(x - 3, y + 1, z - 3, x - 3, y + 1, z + 2, state, state, true);
    d.fill(x + 3, y + 1, z - 3, x + 3, y + 1, z + 2, state, state, true);
    d.fill(x - 3, y + 1, z - 3, x + 3, y + 1, z - 2, state, state, true);
    d.fill(x - 3, y + 1, z + 3, x + 3, y + 1, z + 3, state, state, true);
    d.fill(
        x - 3,
        y + 2,
        z - 3,
        x - 3,
        y + 2,
        z + 2,
        state1,
        state1,
        true,
    );
    d.fill(
        x + 3,
        y + 2,
        z - 3,
        x + 3,
        y + 2,
        z + 2,
        state1,
        state1,
        true,
    );
    d.fill(
        x - 3,
        y + 2,
        z - 3,
        x + 3,
        y + 2,
        z - 2,
        state1,
        state1,
        true,
    );
    d.fill(
        x - 3,
        y + 2,
        z + 3,
        x + 3,
        y + 2,
        z + 3,
        state1,
        state1,
        true,
    );
    d.fill(x - 3, -1, z - 3, x - 3, -1, z + 2, state, state, true);
    d.fill(x + 3, -1, z - 3, x + 3, -1, z + 2, state, state, true);
    d.fill(x - 3, -1, z - 3, x + 3, -1, z - 2, state, state, true);
    d.fill(x - 3, -1, z + 3, x + 3, -1, z + 3, state, state, true);
    collapsed_roof(d, x - 2, y + 4, z - 2, x + 2, z + 2);
    let state2 = st("orange_terracotta");
    let state3 = st("blue_terracotta");
    d.put(state3, x, y, z);
    d.put(state2, x + 1, y, z - 1);
    d.put(state2, x + 1, y, z + 1);
    d.put(state2, x - 1, y, z - 1);
    d.put(state2, x - 1, y, z + 1);
    d.put(state2, x + 2, y, z);
    d.put(state2, x - 2, y, z);
    d.put(state2, x, y, z + 2);
    d.put(state2, x, y, z - 2);
    d.put(state2, x + 3, y, z);
    d.put(state, x + 4, y + 1, z);
    d.put(state1, x + 4, y + 2, z);
    d.put(state2, x - 3, y, z);
    d.put(state, x - 4, y + 1, z);
    d.put(state1, x - 4, y + 2, z);
    d.put(state2, x, y, z + 3);
    d.put(state2, x, y, z - 3);
    d.put(state, x, y + 1, z - 4);
    d.put(state1, x, -2, z - 4);
}

/// `placeCollapsedRoof`.
fn collapsed_roof(d: &mut Draw, x0: i32, y: i32, z0: i32, x1: i32, z1: i32) {
    for x in x0..=x1 {
        for z in z0..=z1 {
            let s = if d.p.l.level_random().next_f32() < 0.33 {
                "sandstone"
            } else {
                "sand"
            };
            d.put(st(s), x, y, z);
        }
    }
}

/// `DesertPyramidStructure.afterPlace`.
fn suspicious_sand(p: &mut Placing, bb: BoundingBox, facing: Dir) {
    let (x, y, z) = CELLAR;
    let seed = p.l.seed();
    let positional = LegacyRandom::new(seed).fork_positional();
    let d = Draw::new(p, bb, Some(facing));
    let mut v = Vec::new();
    for dy in y + 1..=y + 3 {
        for dx in x - 2..=x + 2 {
            for dz in z - 2..=z + 2 {
                v.push(d.pos(dx, dy, dz));
            }
        }
    }
    for (a, b, c) in [
        (x + 3, y + 1, z),
        (x + 3, y + 2, z),
        (x - 3, y + 1, z),
        (x - 3, y + 2, z),
        (x, y + 1, z + 3),
        (x, y + 2, z + 3),
        (x, y + 1, z - 3),
        (x, y + 2, z - 3),
    ] {
        v.push(d.pos(a, b, c));
    }
    let q = d.pos(x - 2, y + 4, z - 2);
    let mut r = positional.at(q.x, q.y, q.z);
    let (rx, rz) = (r.next_between(x - 2, x + 2), r.next_between(z - 2, z + 2));
    let roof = d.pos(rx, y + 4, rz);
    let bury = |p: &mut Placing, q: BlockPos| {
        if p.area.contains(q) {
            p.l.set_block(q, st("suspicious_sand"), 2);
            let nbt = format!(
                "{{LootTable:\"minecraft:archaeology/desert_pyramid\",LootTableSeed:{}L}}",
                q.to_packed()
            );
            p.l.set_block_entity(q, "minecraft:brushable_block", nbt);
        }
    };
    bury(p, roof);
    v.sort_by_key(|q| (q.y, q.z, q.x));
    v.dedup();
    let c = bb.center();
    let mut r = positional.at(c.x, c.y, c.z);
    super::super::level::shuffle(&mut v, &mut r);
    let n = (v.len() as i32).min(r.next_range(5, 8)) as usize;
    for (i, q) in v.into_iter().enumerate() {
        if i < n {
            bury(p, q);
        } else if p.area.contains(q) {
            p.l.set_block(q, st("sand"), 2);
        }
    }
}

/// `MossStoneSelector`.
fn stone(r: Rand, _wall: bool) -> u16 {
    st(if r.next_f32() < 0.4 {
        "cobblestone"
    } else {
        "mossy_cobblestone"
    })
}

fn jungle_temple(d: &mut Draw) {
    const W: i32 = 12;
    const L: i32 = 15;
    d.select(0, -4, 0, W - 1, 0, L - 1, false, stone);
    d.select(2, 1, 2, 9, 2, 2, false, stone);
    d.select(2, 1, 12, 9, 2, 12, false, stone);
    d.select(2, 1, 3, 2, 2, 11, false, stone);
    d.select(9, 1, 3, 9, 2, 11, false, stone);
    d.select(1, 3, 1, 10, 6, 1, false, stone);
    d.select(1, 3, 13, 10, 6, 13, false, stone);
    d.select(1, 3, 2, 1, 6, 12, false, stone);
    d.select(10, 3, 2, 10, 6, 12, false, stone);
    d.select(2, 3, 2, 9, 3, 12, false, stone);
    d.select(2, 6, 2, 9, 6, 12, false, stone);
    d.select(3, 7, 3, 8, 7, 11, false, stone);
    d.select(4, 8, 4, 7, 8, 10, false, stone);
    d.air(3, 1, 3, 8, 2, 11);
    d.air(4, 3, 6, 7, 3, 9);
    d.air(2, 4, 2, 9, 5, 12);
    d.air(4, 6, 5, 7, 6, 9);
    d.air(5, 7, 6, 6, 7, 8);
    d.air(5, 1, 2, 6, 2, 2);
    d.air(5, 2, 12, 6, 2, 12);
    d.air(5, 5, 1, 6, 5, 1);
    d.air(5, 5, 13, 6, 5, 13);
    d.put(st("air"), 1, 5, 5);
    d.put(st("air"), 10, 5, 5);
    d.put(st("air"), 1, 5, 9);
    d.put(st("air"), 10, 5, 9);
    for i in (0..=14).step_by(14) {
        d.select(2, 4, i, 2, 5, i, false, stone);
        d.select(4, 4, i, 4, 5, i, false, stone);
        d.select(7, 4, i, 7, 5, i, false, stone);
        d.select(9, 4, i, 9, 5, i, false, stone);
    }
    d.select(5, 6, 0, 6, 6, 0, false, stone);
    for i in (0..=11).step_by(11) {
        for i1 in (2..=12).step_by(2) {
            d.select(i, 4, i1, i, 5, i1, false, stone);
        }
        d.select(i, 6, 5, i, 6, 5, false, stone);
        d.select(i, 6, 9, i, 6, 9, false, stone);
    }
    d.select(2, 7, 2, 2, 9, 2, false, stone);
    d.select(9, 7, 2, 9, 9, 2, false, stone);
    d.select(2, 7, 12, 2, 9, 12, false, stone);
    d.select(9, 7, 12, 9, 9, 12, false, stone);
    d.select(4, 9, 4, 4, 9, 4, false, stone);
    d.select(7, 9, 4, 7, 9, 4, false, stone);
    d.select(4, 9, 10, 4, 9, 10, false, stone);
    d.select(7, 9, 10, 7, 9, 10, false, stone);
    d.select(5, 9, 7, 6, 9, 7, false, stone);
    let state = st("cobblestone_stairs").with("facing", "east");
    let state1 = st("cobblestone_stairs").with("facing", "west");
    let state2 = st("cobblestone_stairs").with("facing", "south");
    let state3 = st("cobblestone_stairs").with("facing", "north");
    d.put(state3, 5, 9, 6);
    d.put(state3, 6, 9, 6);
    d.put(state2, 5, 9, 8);
    d.put(state2, 6, 9, 8);
    d.put(state3, 4, 0, 0);
    d.put(state3, 5, 0, 0);
    d.put(state3, 6, 0, 0);
    d.put(state3, 7, 0, 0);
    d.put(state3, 4, 1, 8);
    d.put(state3, 4, 2, 9);
    d.put(state3, 4, 3, 10);
    d.put(state3, 7, 1, 8);
    d.put(state3, 7, 2, 9);
    d.put(state3, 7, 3, 10);
    d.select(4, 1, 9, 4, 1, 9, false, stone);
    d.select(7, 1, 9, 7, 1, 9, false, stone);
    d.select(4, 1, 10, 7, 2, 10, false, stone);
    d.select(5, 4, 5, 6, 4, 5, false, stone);
    d.put(state, 4, 4, 5);
    d.put(state1, 7, 4, 5);
    for i2 in 0..4 {
        d.put(state2, 5, 0 - i2, 6 + i2);
        d.put(state2, 6, 0 - i2, 6 + i2);
        d.air(5, 0 - i2, 7 + i2, 6, 0 - i2, 9 + i2);
    }
    d.air(1, -3, 12, 10, -1, 13);
    d.air(1, -3, 1, 3, -1, 13);
    d.air(1, -3, 1, 9, -1, 5);
    for i2 in (1..=13).step_by(2) {
        d.select(1, -3, i2, 1, -2, i2, false, stone);
    }
    for i2 in (2..=12).step_by(2) {
        d.select(1, -1, i2, 3, -1, i2, false, stone);
    }
    d.select(2, -2, 1, 5, -2, 1, false, stone);
    d.select(7, -2, 1, 9, -2, 1, false, stone);
    d.select(6, -3, 1, 6, -3, 1, false, stone);
    d.select(6, -1, 1, 6, -1, 1, false, stone);
    d.put(
        st("tripwire_hook")
            .with("facing", "east")
            .with("attached", "true"),
        1,
        -3,
        8,
    );
    d.put(
        st("tripwire_hook")
            .with("facing", "west")
            .with("attached", "true"),
        4,
        -3,
        8,
    );
    d.put(
        st("tripwire")
            .with("east", "true")
            .with("west", "true")
            .with("attached", "true"),
        2,
        -3,
        8,
    );
    d.put(
        st("tripwire")
            .with("east", "true")
            .with("west", "true")
            .with("attached", "true"),
        3,
        -3,
        8,
    );
    let state4 = st("redstone_wire")
        .with("north", "side")
        .with("south", "side");
    d.put(state4, 5, -3, 7);
    d.put(state4, 5, -3, 6);
    d.put(state4, 5, -3, 5);
    d.put(state4, 5, -3, 4);
    d.put(state4, 5, -3, 3);
    d.put(state4, 5, -3, 2);
    d.put(
        st("redstone_wire")
            .with("north", "side")
            .with("west", "side"),
        5,
        -3,
        1,
    );
    d.put(
        st("redstone_wire")
            .with("east", "side")
            .with("west", "side"),
        4,
        -3,
        1,
    );
    d.put(st("mossy_cobblestone"), 3, -3, 1);
    d.dispenser(3, -2, 1, Dir::North, "jungle_temple_dispenser");
    d.put(st("vine").with("south", "true"), 3, -2, 2);
    d.put(
        st("tripwire_hook")
            .with("facing", "north")
            .with("attached", "true"),
        7,
        -3,
        1,
    );
    d.put(
        st("tripwire_hook")
            .with("facing", "south")
            .with("attached", "true"),
        7,
        -3,
        5,
    );
    d.put(
        st("tripwire")
            .with("north", "true")
            .with("south", "true")
            .with("attached", "true"),
        7,
        -3,
        2,
    );
    d.put(
        st("tripwire")
            .with("north", "true")
            .with("south", "true")
            .with("attached", "true"),
        7,
        -3,
        3,
    );
    d.put(
        st("tripwire")
            .with("north", "true")
            .with("south", "true")
            .with("attached", "true"),
        7,
        -3,
        4,
    );
    d.put(
        st("redstone_wire")
            .with("east", "side")
            .with("west", "side"),
        8,
        -3,
        6,
    );
    d.put(
        st("redstone_wire")
            .with("west", "side")
            .with("south", "side"),
        9,
        -3,
        6,
    );
    d.put(
        st("redstone_wire")
            .with("north", "side")
            .with("south", "up"),
        9,
        -3,
        5,
    );
    d.put(st("mossy_cobblestone"), 9, -3, 4);
    d.put(state4, 9, -2, 4);
    d.dispenser(9, -2, 3, Dir::West, "jungle_temple_dispenser");
    d.put(st("vine").with("east", "true"), 8, -1, 3);
    d.put(st("vine").with("east", "true"), 8, -2, 3);
    d.chest(8, -3, 3, "jungle_temple");
    d.put(st("mossy_cobblestone"), 9, -3, 2);
    d.put(st("mossy_cobblestone"), 8, -3, 1);
    d.put(st("mossy_cobblestone"), 4, -3, 5);
    d.put(st("mossy_cobblestone"), 5, -2, 5);
    d.put(st("mossy_cobblestone"), 5, -1, 5);
    d.put(st("mossy_cobblestone"), 6, -3, 5);
    d.put(st("mossy_cobblestone"), 7, -2, 5);
    d.put(st("mossy_cobblestone"), 7, -1, 5);
    d.put(st("mossy_cobblestone"), 8, -3, 5);
    d.select(9, -1, 1, 9, -1, 5, false, stone);
    d.air(8, -3, 8, 10, -1, 10);
    d.put(st("chiseled_stone_bricks"), 8, -2, 11);
    d.put(st("chiseled_stone_bricks"), 9, -2, 11);
    d.put(st("chiseled_stone_bricks"), 10, -2, 11);
    let state5 = st("lever").with("facing", "north").with("face", "wall");
    d.put(state5, 8, -2, 12);
    d.put(state5, 9, -2, 12);
    d.put(state5, 10, -2, 12);
    d.select(8, -3, 8, 8, -3, 10, false, stone);
    d.select(10, -3, 8, 10, -3, 10, false, stone);
    d.put(st("mossy_cobblestone"), 10, -2, 9);
    d.put(state4, 8, -2, 9);
    d.put(state4, 8, -2, 10);
    d.put(
        st("redstone_wire")
            .with("north", "side")
            .with("south", "side")
            .with("east", "side")
            .with("west", "side"),
        10,
        -1,
        9,
    );
    d.put(st("sticky_piston").with("facing", "up"), 9, -2, 8);
    d.put(st("sticky_piston").with("facing", "west"), 10, -2, 8);
    d.put(st("sticky_piston").with("facing", "west"), 10, -1, 8);
    d.put(st("repeater").with("facing", "north"), 10, -2, 10);
    d.chest(9, -3, 10, "jungle_temple");
}

fn swamp_hut(d: &mut Draw) {
    d.fill(
        1,
        1,
        1,
        5,
        1,
        7,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(
        1,
        4,
        2,
        5,
        4,
        7,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(
        2,
        1,
        0,
        4,
        1,
        0,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(
        2,
        2,
        2,
        3,
        3,
        2,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(
        1,
        2,
        3,
        1,
        3,
        6,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(
        5,
        2,
        3,
        5,
        3,
        6,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(
        2,
        2,
        7,
        4,
        3,
        7,
        st("spruce_planks"),
        st("spruce_planks"),
        false,
    );
    d.fill(1, 0, 2, 1, 3, 2, st("oak_log"), st("oak_log"), false);
    d.fill(5, 0, 2, 5, 3, 2, st("oak_log"), st("oak_log"), false);
    d.fill(1, 0, 7, 1, 3, 7, st("oak_log"), st("oak_log"), false);
    d.fill(5, 0, 7, 5, 3, 7, st("oak_log"), st("oak_log"), false);
    d.put(st("oak_fence"), 2, 3, 2);
    d.put(st("oak_fence"), 3, 3, 7);
    d.put(st("air"), 1, 3, 4);
    d.put(st("air"), 5, 3, 4);
    d.put(st("air"), 5, 3, 5);
    d.put(st("potted_red_mushroom"), 1, 3, 5);
    d.put(st("crafting_table"), 3, 2, 6);
    d.put(st("cauldron"), 4, 2, 6);
    d.put(st("oak_fence"), 1, 2, 1);
    d.put(st("oak_fence"), 5, 2, 1);
    let state = st("spruce_stairs").with("facing", "north");
    let state1 = st("spruce_stairs").with("facing", "east");
    let state2 = st("spruce_stairs").with("facing", "west");
    let state3 = st("spruce_stairs").with("facing", "south");
    d.fill(0, 4, 1, 6, 4, 1, state, state, false);
    d.fill(0, 4, 2, 0, 4, 7, state1, state1, false);
    d.fill(6, 4, 2, 6, 4, 7, state2, state2, false);
    d.fill(0, 4, 8, 6, 4, 8, state3, state3, false);
    d.put(state.with("shape", "outer_right"), 0, 4, 1);
    d.put(state.with("shape", "outer_left"), 6, 4, 1);
    d.put(state3.with("shape", "outer_left"), 0, 4, 8);
    d.put(state3.with("shape", "outer_right"), 6, 4, 8);
    for i in (2..=7).step_by(5) {
        for i1 in (1..=5).step_by(4) {
            d.down(st("oak_log"), i1, -1, i);
        }
    }
    let q = d.pos(2, 2, 5);
    if d.inside(q) {
        let at = [q.x as f64 + 0.5, q.y as f64, q.z as f64 + 0.5];
        persistent_mob(d.p, "witch", at, "");
        persistent_mob(d.p, "cat", at, "");
    }
}

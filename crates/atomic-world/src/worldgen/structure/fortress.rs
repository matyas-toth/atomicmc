//! Nether fortresses (`NetherFortressPieces`).

use super::super::feature::tree::random_horizontal;
use super::super::level::Rand;
use super::super::random::{LegacyRandom, RandomSource};
use super::super::template::BoundingBox;
use super::maze::{Weight, collision, forward, inside_heights, left, right};
use super::piece::{Draw, With, make_box, orient_box, st};
use super::{Body, Ctx, Piece, Placing, Shape, Stub};
use crate::vredstone::Dir;
use atomic_protocol::types::BlockPos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    BridgeStraight,
    BridgeCrossing,
    RoomCrossing,
    StairsRoom,
    MonsterThrone,
    CastleEntrance,
    SmallCorridor,
    SmallCorridorCrossing,
    SmallCorridorRight,
    SmallCorridorLeft,
    CorridorStairs,
    CorridorBalcony,
    StalkRoom,
    EndFiller,
}

struct Room {
    kind: Kind,
    bb: BoundingBox,
    facing: Dir,
    depth: i32,
    needs_chest: bool,
    self_seed: i32,
}

const BRIDGE: [Weight<Kind>; 6] = [
    Weight::new(Kind::BridgeStraight, 30, 0).in_row(),
    Weight::new(Kind::BridgeCrossing, 10, 4),
    Weight::new(Kind::RoomCrossing, 10, 4),
    Weight::new(Kind::StairsRoom, 10, 3),
    Weight::new(Kind::MonsterThrone, 5, 2),
    Weight::new(Kind::CastleEntrance, 5, 1),
];
const CASTLE: [Weight<Kind>; 7] = [
    Weight::new(Kind::SmallCorridor, 25, 0).in_row(),
    Weight::new(Kind::SmallCorridorCrossing, 15, 5),
    Weight::new(Kind::SmallCorridorRight, 5, 10),
    Weight::new(Kind::SmallCorridorLeft, 5, 10),
    Weight::new(Kind::CorridorStairs, 10, 3).in_row(),
    Weight::new(Kind::CorridorBalcony, 7, 2),
    Weight::new(Kind::StalkRoom, 5, 2),
];

struct Builder {
    rooms: Vec<Room>,
    pending: Vec<usize>,
    /// Bridge and castle pieces still available.
    weights: [Vec<Weight<Kind>>; 2],
    previous: Option<Kind>,
}

type At = (i32, i32, i32);

impl Builder {
    /// `createPiece` of each room type.
    fn create(&self, r: Rand, kind: Kind, (x, y, z): At, d: Dir, depth: i32) -> Option<Room> {
        let (ox, oy, w, h, l) = match kind {
            Kind::BridgeStraight => (-1, -3, 5, 10, 19),
            Kind::BridgeCrossing => (-8, -3, 19, 10, 19),
            Kind::RoomCrossing => (-2, 0, 7, 9, 7),
            Kind::StairsRoom => (-2, 0, 7, 11, 7),
            Kind::MonsterThrone => (-2, 0, 7, 8, 9),
            Kind::CastleEntrance | Kind::StalkRoom => (-5, -3, 13, 14, 13),
            Kind::SmallCorridor
            | Kind::SmallCorridorCrossing
            | Kind::SmallCorridorRight
            | Kind::SmallCorridorLeft => (-1, 0, 5, 7, 5),
            Kind::CorridorStairs => (-1, -7, 5, 14, 10),
            Kind::CorridorBalcony => (-3, 0, 9, 7, 9),
            Kind::EndFiller => (-1, -3, 5, 10, 8),
        };
        let bb = orient_box(x, y, z, ox, oy, 0, w, h, l, d);
        if bb.min.y <= 10 || collision(self.rooms.iter().map(|r| &r.bb), &bb).is_some() {
            return None;
        }
        let mut p = Room {
            kind,
            bb,
            facing: d,
            depth,
            needs_chest: false,
            self_seed: 0,
        };
        match kind {
            Kind::SmallCorridorRight | Kind::SmallCorridorLeft => {
                p.needs_chest = r.next_int(3) == 0
            }
            Kind::EndFiller => p.self_seed = r.next_i32(),
            _ => {}
        }
        Some(p)
    }

    /// `generatePiece`.
    fn pick(&mut self, r: Rand, castle: bool, at: At, d: Dir, depth: i32) -> Option<Room> {
        let list = castle as usize;
        let total: i32 = self.weights[list].iter().map(|w| w.weight).sum();
        if self.weights[list].iter().any(Weight::limited) && total > 0 && depth <= 30 {
            for _ in 0..5 {
                let mut n = r.next_int(total);
                for i in 0..self.weights[list].len() {
                    let w = self.weights[list][i];
                    n -= w.weight;
                    if n >= 0 {
                        continue;
                    }
                    if !w.valid() || (self.previous == Some(w.kind) && !w.row) {
                        break;
                    }
                    if let Some(p) = self.create(r, w.kind, at, d, depth) {
                        let e = &mut self.weights[list][i];
                        e.placed += 1;
                        self.previous = Some(w.kind);
                        if !e.valid() {
                            self.weights[list].remove(i);
                        }
                        return Some(p);
                    }
                }
            }
        }
        self.create(r, Kind::EndFiller, at, d, depth)
    }

    /// `generateAndAddPiece`.
    fn add(&mut self, r: Rand, (at, d): (At, Dir), depth: i32, castle: bool) {
        let start = &self.rooms[0].bb;
        if (at.0 - start.min.x).abs() > 112 || (at.2 - start.min.z).abs() > 112 {
            // The filler is created (and draws its seed) but never added.
            self.create(r, Kind::EndFiller, at, d, depth);
            return;
        }
        if let Some(p) = self.pick(r, castle, at, d, depth + 1) {
            self.rooms.push(p);
            self.pending.push(self.rooms.len() - 1);
        }
    }

    /// `addChildren`.
    fn children(&mut self, r: Rand, i: usize) {
        let p = &self.rooms[i];
        let (bb, d, n) = (p.bb, p.facing, p.depth);
        let bb = &bb;
        match p.kind {
            Kind::BridgeCrossing => {
                self.add(r, forward(bb, d, 8, 3), n, false);
                self.add(r, left(bb, d, 8, 3), n, false);
                self.add(r, right(bb, d, 8, 3), n, false);
            }
            Kind::BridgeStraight => self.add(r, forward(bb, d, 1, 3), n, false),
            Kind::RoomCrossing => {
                self.add(r, forward(bb, d, 2, 0), n, false);
                self.add(r, left(bb, d, 2, 0), n, false);
                self.add(r, right(bb, d, 2, 0), n, false);
            }
            Kind::StairsRoom => self.add(r, right(bb, d, 2, 6), n, false),
            Kind::CastleEntrance => self.add(r, forward(bb, d, 5, 3), n, true),
            Kind::SmallCorridor | Kind::CorridorStairs => {
                self.add(r, forward(bb, d, 1, 0), n, true)
            }
            Kind::SmallCorridorCrossing => {
                self.add(r, forward(bb, d, 1, 0), n, true);
                self.add(r, left(bb, d, 1, 0), n, true);
                self.add(r, right(bb, d, 1, 0), n, true);
            }
            Kind::SmallCorridorLeft => self.add(r, left(bb, d, 1, 0), n, true),
            Kind::SmallCorridorRight => self.add(r, right(bb, d, 1, 0), n, true),
            Kind::CorridorBalcony => {
                let o = if matches!(d, Dir::West | Dir::North) {
                    5
                } else {
                    1
                };
                let c = r.next_int(8) > 0;
                self.add(r, left(bb, d, o, 0), n, c);
                let c = r.next_int(8) > 0;
                self.add(r, right(bb, d, o, 0), n, c);
            }
            Kind::StalkRoom => {
                self.add(r, forward(bb, d, 5, 3), n, true);
                self.add(r, forward(bb, d, 5, 11), n, true);
            }
            Kind::MonsterThrone | Kind::EndFiller => {}
        }
    }
}

pub struct Fortress;

impl Shape for Fortress {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let at = BlockPos::new(c.cx * 16, 64, c.cz * 16);
        Some((
            at,
            Box::new(|c| {
                let facing = random_horizontal(&mut c.r);
                let bb = make_box(c.cx * 16 + 2, 64, c.cz * 16 + 2, facing, 19, 10, 19);
                let first = Room {
                    kind: Kind::BridgeCrossing,
                    bb,
                    facing,
                    depth: 0,
                    needs_chest: false,
                    self_seed: 0,
                };
                let mut b = Builder {
                    rooms: vec![first],
                    pending: Vec::new(),
                    weights: [BRIDGE.to_vec(), CASTLE.to_vec()],
                    previous: None,
                };
                b.children(&mut c.r, 0);
                while !b.pending.is_empty() {
                    let k = c.r.next_int(b.pending.len() as i32) as usize;
                    let p = b.pending.remove(k);
                    b.children(&mut c.r, p);
                }
                let all = BoundingBox::union(b.rooms.iter().map(|r| &r.bb)).unwrap();
                let dy = inside_heights(&all, &mut c.r, 48, 70);
                b.rooms
                    .into_iter()
                    .map(|mut r| {
                        r.bb = r.bb.moved(0, dy, 0);
                        Piece {
                            bb: r.bb,
                            body: Box::new(r) as Box<dyn Body>,
                        }
                    })
                    .collect()
            }),
        ))
    }
}

impl Body for Room {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let mut d = Draw::new(p, *bb, Some(self.facing));
        let f = match self.kind {
            Kind::BridgeStraight => bridge_straight,
            Kind::BridgeCrossing => bridge_crossing,
            Kind::RoomCrossing => room_crossing,
            Kind::StairsRoom => stairs_room,
            Kind::MonsterThrone => monster_throne,
            Kind::CastleEntrance => castle_entrance,
            Kind::SmallCorridor => castle_small_corridor_piece,
            Kind::SmallCorridorCrossing => castle_small_corridor_crossing_piece,
            Kind::SmallCorridorRight => castle_small_corridor_right_turn_piece,
            Kind::SmallCorridorLeft => castle_small_corridor_left_turn_piece,
            Kind::CorridorStairs => castle_corridor_stairs_piece,
            Kind::CorridorBalcony => castle_corridor_tbalcony_piece,
            Kind::StalkRoom => castle_stalk_room,
            Kind::EndFiller => bridge_end_filler,
        };
        f(&mut d, self);
    }
}

fn bridge_crossing(d: &mut Draw, _s: &Room) {
    d.fill(
        7,
        3,
        0,
        11,
        4,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        3,
        7,
        18,
        4,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(8, 5, 0, 10, 7, 18, st("air"), st("air"), false);
    d.fill(0, 5, 8, 18, 7, 10, st("air"), st("air"), false);
    d.fill(
        7,
        5,
        0,
        7,
        5,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        7,
        5,
        11,
        7,
        5,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        11,
        5,
        0,
        11,
        5,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        11,
        5,
        11,
        11,
        5,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        5,
        7,
        7,
        5,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        11,
        5,
        7,
        18,
        5,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        5,
        11,
        7,
        5,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        11,
        5,
        11,
        18,
        5,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        7,
        2,
        0,
        11,
        2,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        7,
        2,
        13,
        11,
        2,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        7,
        0,
        0,
        11,
        1,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        7,
        0,
        15,
        11,
        1,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 7..=11 {
        for i1 in 0..=2 {
            d.down(st("nether_bricks"), i, -1, i1);
            d.down(st("nether_bricks"), i, -1, 18 - i1);
        }
    }
    d.fill(
        0,
        2,
        7,
        5,
        2,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        13,
        2,
        7,
        18,
        2,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        0,
        7,
        3,
        1,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        15,
        0,
        7,
        18,
        1,
        11,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 0..=2 {
        for i1 in 7..=11 {
            d.down(st("nether_bricks"), i, -1, i1);
            d.down(st("nether_bricks"), 18 - i, -1, i1);
        }
    }
}

fn bridge_end_filler(d: &mut Draw, s: &Room) {
    let mut random_source = LegacyRandom::new(s.self_seed as i64);
    for i in 0..=4 {
        for i1 in 3..=4 {
            let random_int = random_source.next_int(8);
            d.fill(
                i,
                i1,
                0,
                i,
                i1,
                random_int,
                st("nether_bricks"),
                st("nether_bricks"),
                false,
            );
        }
    }
    let mut i = random_source.next_int(8);
    d.fill(
        0,
        5,
        0,
        0,
        5,
        i,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    i = random_source.next_int(8);
    d.fill(
        4,
        5,
        0,
        4,
        5,
        i,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for ix in 0..=4 {
        let i1 = random_source.next_int(5);
        d.fill(
            ix,
            2,
            0,
            ix,
            2,
            i1,
            st("nether_bricks"),
            st("nether_bricks"),
            false,
        );
    }
    for ix in 0..=4 {
        for i1 in 0..=1 {
            let random_int = random_source.next_int(3);
            d.fill(
                ix,
                i1,
                0,
                ix,
                i1,
                random_int,
                st("nether_bricks"),
                st("nether_bricks"),
                false,
            );
        }
    }
}

fn bridge_straight(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        3,
        0,
        4,
        4,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(1, 5, 0, 3, 7, 18, st("air"), st("air"), false);
    d.fill(
        0,
        5,
        0,
        0,
        5,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        5,
        0,
        4,
        5,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        0,
        4,
        2,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        13,
        4,
        2,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        0,
        0,
        4,
        1,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        0,
        15,
        4,
        1,
        18,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 0..=4 {
        for i1 in 0..=2 {
            d.down(st("nether_bricks"), i, -1, i1);
            d.down(st("nether_bricks"), i, -1, 18 - i1);
        }
    }
    let state = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    let state1 = state.with("east", "true");
    let state2 = state.with("west", "true");
    d.fill(0, 1, 1, 0, 4, 1, state1, state1, false);
    d.fill(0, 3, 4, 0, 4, 4, state1, state1, false);
    d.fill(0, 3, 14, 0, 4, 14, state1, state1, false);
    d.fill(0, 1, 17, 0, 4, 17, state1, state1, false);
    d.fill(4, 1, 1, 4, 4, 1, state2, state2, false);
    d.fill(4, 3, 4, 4, 4, 4, state2, state2, false);
    d.fill(4, 3, 14, 4, 4, 14, state2, state2, false);
    d.fill(4, 1, 17, 4, 4, 17, state2, state2, false);
}

fn castle_corridor_stairs_piece(d: &mut Draw, _s: &Room) {
    let state = st("nether_brick_stairs").with("facing", "south");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    for i in 0..=9 {
        let max = (1).max(7 - i);
        let min = ((max + 5).max(14 - i)).min(13);
        let i1 = i;
        d.fill(
            0,
            0,
            i,
            4,
            max,
            i,
            st("nether_bricks"),
            st("nether_bricks"),
            false,
        );
        d.fill(1, max + 1, i, 3, min - 1, i, st("air"), st("air"), false);
        if i <= 6 {
            d.put(state, 1, max + 1, i);
            d.put(state, 2, max + 1, i);
            d.put(state, 3, max + 1, i);
        }
        d.fill(
            0,
            min,
            i,
            4,
            min,
            i,
            st("nether_bricks"),
            st("nether_bricks"),
            false,
        );
        d.fill(
            0,
            max + 1,
            i,
            0,
            min - 1,
            i,
            st("nether_bricks"),
            st("nether_bricks"),
            false,
        );
        d.fill(
            4,
            max + 1,
            i,
            4,
            min - 1,
            i,
            st("nether_bricks"),
            st("nether_bricks"),
            false,
        );
        if (i & 1) == 0 {
            d.fill(0, max + 2, i, 0, max + 3, i, state1, state1, false);
            d.fill(4, max + 2, i, 4, max + 3, i, state1, state1, false);
        }
        for i2 in 0..=4 {
            d.down(st("nether_bricks"), i2, -1, i1);
        }
    }
}

fn castle_corridor_tbalcony_piece(d: &mut Draw, _s: &Room) {
    let state = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    let state1 = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    d.fill(
        0,
        0,
        0,
        8,
        1,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 8, 5, 8, st("air"), st("air"), false);
    d.fill(
        0,
        6,
        0,
        8,
        6,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        0,
        2,
        5,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        6,
        2,
        0,
        8,
        5,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(1, 3, 0, 1, 4, 0, state1, state1, false);
    d.fill(7, 3, 0, 7, 4, 0, state1, state1, false);
    d.fill(
        0,
        2,
        4,
        8,
        2,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(1, 1, 4, 2, 2, 4, st("air"), st("air"), false);
    d.fill(6, 1, 4, 7, 2, 4, st("air"), st("air"), false);
    d.fill(1, 3, 8, 7, 3, 8, state1, state1, false);
    d.put(
        st("nether_brick_fence")
            .with("east", "true")
            .with("south", "true"),
        0,
        3,
        8,
    );
    d.put(
        st("nether_brick_fence")
            .with("west", "true")
            .with("south", "true"),
        8,
        3,
        8,
    );
    d.fill(0, 3, 6, 0, 3, 7, state, state, false);
    d.fill(8, 3, 6, 8, 3, 7, state, state, false);
    d.fill(
        0,
        3,
        4,
        0,
        5,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        8,
        3,
        4,
        8,
        5,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        3,
        5,
        2,
        5,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        6,
        3,
        5,
        7,
        5,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(1, 4, 5, 1, 5, 5, state1, state1, false);
    d.fill(7, 4, 5, 7, 5, 5, state1, state1, false);
    for i in 0..=5 {
        for i1 in 0..=8 {
            d.down(st("nether_bricks"), i1, -1, i);
        }
    }
}

fn castle_entrance(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        3,
        0,
        12,
        4,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 5, 0, 12, 13, 12, st("air"), st("air"), false);
    d.fill(
        0,
        5,
        0,
        1,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        11,
        5,
        0,
        12,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        5,
        11,
        4,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        8,
        5,
        11,
        10,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        9,
        11,
        7,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        5,
        0,
        4,
        12,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        8,
        5,
        0,
        10,
        12,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        9,
        0,
        7,
        12,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        11,
        2,
        10,
        12,
        10,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        8,
        0,
        7,
        8,
        0,
        st("nether_brick_fence"),
        st("nether_brick_fence"),
        false,
    );
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    for i in (1..=11).step_by(2) {
        d.fill(i, 10, 0, i, 11, 0, state, state, false);
        d.fill(i, 10, 12, i, 11, 12, state, state, false);
        d.fill(0, 10, i, 0, 11, i, state1, state1, false);
        d.fill(12, 10, i, 12, 11, i, state1, state1, false);
        d.put(st("nether_bricks"), i, 13, 0);
        d.put(st("nether_bricks"), i, 13, 12);
        d.put(st("nether_bricks"), 0, 13, i);
        d.put(st("nether_bricks"), 12, 13, i);
        if i != 11 {
            d.put(state, i + 1, 13, 0);
            d.put(state, i + 1, 13, 12);
            d.put(state1, 0, 13, i + 1);
            d.put(state1, 12, 13, i + 1);
        }
    }
    d.put(
        st("nether_brick_fence")
            .with("north", "true")
            .with("east", "true"),
        0,
        13,
        0,
    );
    d.put(
        st("nether_brick_fence")
            .with("south", "true")
            .with("east", "true"),
        0,
        13,
        12,
    );
    d.put(
        st("nether_brick_fence")
            .with("south", "true")
            .with("west", "true"),
        12,
        13,
        12,
    );
    d.put(
        st("nether_brick_fence")
            .with("north", "true")
            .with("west", "true"),
        12,
        13,
        0,
    );
    for ix in (3..=9).step_by(2) {
        d.fill(
            1,
            7,
            ix,
            1,
            8,
            ix,
            state1.with("west", "true"),
            state1.with("west", "true"),
            false,
        );
        d.fill(
            11,
            7,
            ix,
            11,
            8,
            ix,
            state1.with("east", "true"),
            state1.with("east", "true"),
            false,
        );
    }
    d.fill(
        4,
        2,
        0,
        8,
        2,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        4,
        12,
        2,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        0,
        0,
        8,
        1,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        0,
        9,
        8,
        1,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        0,
        4,
        3,
        1,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        9,
        0,
        4,
        12,
        1,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for ix in 4..=8 {
        for i1 in 0..=2 {
            d.down(st("nether_bricks"), ix, -1, i1);
            d.down(st("nether_bricks"), ix, -1, 12 - i1);
        }
    }
    for ix in 0..=2 {
        for i1 in 4..=8 {
            d.down(st("nether_bricks"), ix, -1, i1);
            d.down(st("nether_bricks"), 12 - ix, -1, i1);
        }
    }
    d.fill(
        5,
        5,
        5,
        7,
        5,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(6, 1, 6, 6, 4, 6, st("air"), st("air"), false);
    d.put(st("nether_bricks"), 6, 0, 6);
    d.put(st("lava"), 6, 5, 6);
    let q = d.pos(6, 5, 6);
    if d.inside(q) {
        d.p.l.schedule_fluid(q, st("lava"), 0);
    }
}

fn castle_small_corridor_crossing_piece(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        0,
        0,
        4,
        1,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    d.fill(
        0,
        2,
        0,
        0,
        5,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        2,
        0,
        4,
        5,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        4,
        0,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        2,
        4,
        4,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        6,
        0,
        4,
        6,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 0..=4 {
        for i1 in 0..=4 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

fn castle_small_corridor_left_turn_piece(d: &mut Draw, s: &Room) {
    d.fill(
        0,
        0,
        0,
        4,
        1,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    d.fill(
        4,
        2,
        0,
        4,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(4, 3, 1, 4, 4, 1, state1, state1, false);
    d.fill(4, 3, 3, 4, 4, 3, state1, state1, false);
    d.fill(
        0,
        2,
        0,
        0,
        5,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        4,
        3,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(1, 3, 4, 1, 4, 4, state, state, false);
    d.fill(3, 3, 4, 3, 4, 4, state, state, false);
    if s.needs_chest {
        d.chest(3, 2, 3, "nether_bridge");
    }
    d.fill(
        0,
        6,
        0,
        4,
        6,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 0..=4 {
        for i1 in 0..=4 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

fn castle_small_corridor_piece(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        0,
        0,
        4,
        1,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    let state = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    d.fill(
        0,
        2,
        0,
        0,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        2,
        0,
        4,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 3, 1, 0, 4, 1, state, state, false);
    d.fill(0, 3, 3, 0, 4, 3, state, state, false);
    d.fill(4, 3, 1, 4, 4, 1, state, state, false);
    d.fill(4, 3, 3, 4, 4, 3, state, state, false);
    d.fill(
        0,
        6,
        0,
        4,
        6,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 0..=4 {
        for i1 in 0..=4 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

fn castle_small_corridor_right_turn_piece(d: &mut Draw, s: &Room) {
    d.fill(
        0,
        0,
        0,
        4,
        1,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    d.fill(
        0,
        2,
        0,
        0,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 3, 1, 0, 4, 1, state1, state1, false);
    d.fill(0, 3, 3, 0, 4, 3, state1, state1, false);
    d.fill(
        4,
        2,
        0,
        4,
        5,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        2,
        4,
        4,
        5,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(1, 3, 4, 1, 4, 4, state, state, false);
    d.fill(3, 3, 4, 3, 4, 4, state, state, false);
    if s.needs_chest {
        d.chest(1, 2, 3, "nether_bridge");
    }
    d.fill(
        0,
        6,
        0,
        4,
        6,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i in 0..=4 {
        for i1 in 0..=4 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

fn castle_stalk_room(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        3,
        0,
        12,
        4,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 5, 0, 12, 13, 12, st("air"), st("air"), false);
    d.fill(
        0,
        5,
        0,
        1,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        11,
        5,
        0,
        12,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        5,
        11,
        4,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        8,
        5,
        11,
        10,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        9,
        11,
        7,
        12,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        5,
        0,
        4,
        12,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        8,
        5,
        0,
        10,
        12,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        9,
        0,
        7,
        12,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        11,
        2,
        10,
        12,
        10,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    let state2 = state1.with("west", "true");
    let state3 = state1.with("east", "true");
    for i in (1..=11).step_by(2) {
        d.fill(i, 10, 0, i, 11, 0, state, state, false);
        d.fill(i, 10, 12, i, 11, 12, state, state, false);
        d.fill(0, 10, i, 0, 11, i, state1, state1, false);
        d.fill(12, 10, i, 12, 11, i, state1, state1, false);
        d.put(st("nether_bricks"), i, 13, 0);
        d.put(st("nether_bricks"), i, 13, 12);
        d.put(st("nether_bricks"), 0, 13, i);
        d.put(st("nether_bricks"), 12, 13, i);
        if i != 11 {
            d.put(state, i + 1, 13, 0);
            d.put(state, i + 1, 13, 12);
            d.put(state1, 0, 13, i + 1);
            d.put(state1, 12, 13, i + 1);
        }
    }
    d.put(
        st("nether_brick_fence")
            .with("north", "true")
            .with("east", "true"),
        0,
        13,
        0,
    );
    d.put(
        st("nether_brick_fence")
            .with("south", "true")
            .with("east", "true"),
        0,
        13,
        12,
    );
    d.put(
        st("nether_brick_fence")
            .with("south", "true")
            .with("west", "true"),
        12,
        13,
        12,
    );
    d.put(
        st("nether_brick_fence")
            .with("north", "true")
            .with("west", "true"),
        12,
        13,
        0,
    );
    for ix in (3..=9).step_by(2) {
        d.fill(1, 7, ix, 1, 8, ix, state2, state2, false);
        d.fill(11, 7, ix, 11, 8, ix, state3, state3, false);
    }
    let state4 = st("nether_brick_stairs").with("facing", "north");
    for i1 in 0..=6 {
        let i2 = i1 + 4;
        for i3 in 5..=7 {
            d.put(state4, i3, 5 + i1, i2);
        }
        if i2 >= 5 && i2 <= 8 {
            d.fill(
                5,
                5,
                i2,
                7,
                i1 + 4,
                i2,
                st("nether_bricks"),
                st("nether_bricks"),
                false,
            );
        } else if i2 >= 9 && i2 <= 10 {
            d.fill(
                5,
                8,
                i2,
                7,
                i1 + 4,
                i2,
                st("nether_bricks"),
                st("nether_bricks"),
                false,
            );
        }
        if i1 >= 1 {
            d.fill(5, 6 + i1, i2, 7, 9 + i1, i2, st("air"), st("air"), false);
        }
    }
    for i1 in 5..=7 {
        d.put(state4, i1, 12, 11);
    }
    d.fill(5, 6, 7, 5, 7, 7, state3, state3, false);
    d.fill(7, 6, 7, 7, 7, 7, state2, state2, false);
    d.fill(5, 13, 12, 7, 13, 12, st("air"), st("air"), false);
    d.fill(
        2,
        5,
        2,
        3,
        5,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        5,
        9,
        3,
        5,
        10,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        5,
        4,
        2,
        5,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        9,
        5,
        2,
        10,
        5,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        9,
        5,
        9,
        10,
        5,
        10,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        10,
        5,
        4,
        10,
        5,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    let state5 = state4.with("facing", "east");
    let state6 = state4.with("facing", "west");
    d.put(state6, 4, 5, 2);
    d.put(state6, 4, 5, 3);
    d.put(state6, 4, 5, 9);
    d.put(state6, 4, 5, 10);
    d.put(state5, 8, 5, 2);
    d.put(state5, 8, 5, 3);
    d.put(state5, 8, 5, 9);
    d.put(state5, 8, 5, 10);
    d.fill(3, 4, 4, 4, 4, 8, st("soul_sand"), st("soul_sand"), false);
    d.fill(8, 4, 4, 9, 4, 8, st("soul_sand"), st("soul_sand"), false);
    d.fill(
        3,
        5,
        4,
        4,
        5,
        8,
        st("nether_wart"),
        st("nether_wart"),
        false,
    );
    d.fill(
        8,
        5,
        4,
        9,
        5,
        8,
        st("nether_wart"),
        st("nether_wart"),
        false,
    );
    d.fill(
        4,
        2,
        0,
        8,
        2,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        4,
        12,
        2,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        0,
        0,
        8,
        1,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        4,
        0,
        9,
        8,
        1,
        12,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        0,
        4,
        3,
        1,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        9,
        0,
        4,
        12,
        1,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    for i3 in 4..=8 {
        for i4 in 0..=2 {
            d.down(st("nether_bricks"), i3, -1, i4);
            d.down(st("nether_bricks"), i3, -1, 12 - i4);
        }
    }
    for i3 in 0..=2 {
        for i4 in 4..=8 {
            d.down(st("nether_bricks"), i3, -1, i4);
            d.down(st("nether_bricks"), 12 - i3, -1, i4);
        }
    }
}

fn monster_throne(d: &mut Draw, _s: &Room) {
    d.fill(0, 2, 0, 6, 7, 7, st("air"), st("air"), false);
    d.fill(
        1,
        0,
        0,
        5,
        1,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        2,
        1,
        5,
        2,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        3,
        2,
        5,
        3,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        4,
        3,
        5,
        4,
        7,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        2,
        0,
        1,
        4,
        2,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        2,
        0,
        5,
        4,
        2,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        5,
        2,
        1,
        5,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        5,
        2,
        5,
        5,
        3,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        5,
        3,
        0,
        5,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        6,
        5,
        3,
        6,
        5,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        5,
        8,
        5,
        5,
        8,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    d.put(st("nether_brick_fence").with("west", "true"), 1, 6, 3);
    d.put(st("nether_brick_fence").with("east", "true"), 5, 6, 3);
    d.put(
        st("nether_brick_fence")
            .with("east", "true")
            .with("north", "true"),
        0,
        6,
        3,
    );
    d.put(
        st("nether_brick_fence")
            .with("west", "true")
            .with("north", "true"),
        6,
        6,
        3,
    );
    d.fill(0, 6, 4, 0, 6, 7, state1, state1, false);
    d.fill(6, 6, 4, 6, 6, 7, state1, state1, false);
    d.put(
        st("nether_brick_fence")
            .with("east", "true")
            .with("south", "true"),
        0,
        6,
        8,
    );
    d.put(
        st("nether_brick_fence")
            .with("west", "true")
            .with("south", "true"),
        6,
        6,
        8,
    );
    d.fill(1, 6, 8, 5, 6, 8, state, state, false);
    d.put(st("nether_brick_fence").with("east", "true"), 1, 7, 8);
    d.fill(2, 7, 8, 4, 7, 8, state, state, false);
    d.put(st("nether_brick_fence").with("west", "true"), 5, 7, 8);
    d.put(st("nether_brick_fence").with("east", "true"), 2, 8, 8);
    d.put(state, 3, 8, 8);
    d.put(st("nether_brick_fence").with("west", "true"), 4, 8, 8);
    d.spawner(3, 5, 5, "blaze");
    for i in 0..=6 {
        for i1 in 0..=6 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

fn room_crossing(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        0,
        0,
        6,
        1,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 6, 7, 6, st("air"), st("air"), false);
    d.fill(
        0,
        2,
        0,
        1,
        6,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        6,
        1,
        6,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        2,
        0,
        6,
        6,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        2,
        6,
        6,
        6,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        0,
        0,
        6,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        5,
        0,
        6,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        6,
        2,
        0,
        6,
        6,
        1,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        6,
        2,
        5,
        6,
        6,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    d.fill(
        2,
        6,
        0,
        4,
        6,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(2, 5, 0, 4, 5, 0, state, state, false);
    d.fill(
        2,
        6,
        6,
        4,
        6,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(2, 5, 6, 4, 5, 6, state, state, false);
    d.fill(
        0,
        6,
        2,
        0,
        6,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 5, 2, 0, 5, 4, state1, state1, false);
    d.fill(
        6,
        6,
        2,
        6,
        6,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(6, 5, 2, 6, 5, 4, state1, state1, false);
    for i in 0..=6 {
        for i1 in 0..=6 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

fn stairs_room(d: &mut Draw, _s: &Room) {
    d.fill(
        0,
        0,
        0,
        6,
        1,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(0, 2, 0, 6, 10, 6, st("air"), st("air"), false);
    d.fill(
        0,
        2,
        0,
        1,
        8,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        5,
        2,
        0,
        6,
        8,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        0,
        2,
        1,
        0,
        8,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        6,
        2,
        1,
        6,
        8,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        2,
        6,
        5,
        8,
        6,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    let state = st("nether_brick_fence")
        .with("west", "true")
        .with("east", "true");
    let state1 = st("nether_brick_fence")
        .with("north", "true")
        .with("south", "true");
    d.fill(0, 3, 2, 0, 5, 4, state1, state1, false);
    d.fill(6, 3, 2, 6, 5, 2, state1, state1, false);
    d.fill(6, 3, 4, 6, 5, 4, state1, state1, false);
    d.put(st("nether_bricks"), 5, 2, 5);
    d.fill(
        4,
        2,
        5,
        4,
        3,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        3,
        2,
        5,
        3,
        4,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        2,
        2,
        5,
        2,
        5,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        2,
        5,
        1,
        6,
        5,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(
        1,
        7,
        1,
        5,
        7,
        4,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(6, 8, 2, 6, 8, 4, st("air"), st("air"), false);
    d.fill(
        2,
        6,
        0,
        4,
        8,
        0,
        st("nether_bricks"),
        st("nether_bricks"),
        false,
    );
    d.fill(2, 5, 0, 4, 5, 0, state, state, false);
    for i in 0..=6 {
        for i1 in 0..=6 {
            d.down(st("nether_bricks"), i, -1, i1);
        }
    }
}

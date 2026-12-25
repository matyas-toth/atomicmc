//! Strongholds (`StrongholdPieces`).

use super::super::feature::tree::random_horizontal;
use super::super::level::Rand;
use super::super::random::RandomSource;
use super::super::template::BoundingBox;
use super::maze::{Weight, below_sea_level, collision, forward, left, right};
use super::piece::{Draw, With, make_box, orient_box, st};
use super::{Body, Ctx, Piece, Placing, Shape, Stub};
use crate::vredstone::Dir;
use atomic_protocol::types::BlockPos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Straight,
    PrisonHall,
    LeftTurn,
    RightTurn,
    RoomCrossing,
    StraightStairsDown,
    StairsDown,
    FiveCrossing,
    ChestCorridor,
    Library,
    PortalRoom,
    Filler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Door {
    Opening,
    Wood,
    Grates,
    Iron,
}

#[derive(Clone)]
struct Room {
    kind: Kind,
    bb: BoundingBox,
    facing: Dir,
    depth: i32,
    door: Door,
    /// Start staircase.
    source: bool,
    left_low: bool,
    left_high: bool,
    right_low: bool,
    right_high: bool,
    left_child: bool,
    right_child: bool,
    is_tall: bool,
    steps: i32,
    /// Room crossing centre piece.
    centre: i32,
}

const WEIGHTS: [Weight<Kind>; 11] = [
    Weight::new(Kind::Straight, 40, 0),
    Weight::new(Kind::PrisonHall, 5, 5),
    Weight::new(Kind::LeftTurn, 20, 0),
    Weight::new(Kind::RightTurn, 20, 0),
    Weight::new(Kind::RoomCrossing, 10, 6),
    Weight::new(Kind::StraightStairsDown, 5, 5),
    Weight::new(Kind::StairsDown, 5, 5),
    Weight::new(Kind::FiveCrossing, 5, 4),
    Weight::new(Kind::ChestCorridor, 5, 4),
    Weight::new(Kind::Library, 10, 2),
    Weight::new(Kind::PortalRoom, 20, 1),
];

struct Builder {
    rooms: Vec<Room>,
    pending: Vec<usize>,
    weights: Vec<Weight<Kind>>,
    imposed: Option<Kind>,
    previous: Option<Kind>,
    portal: bool,
}

type At = (i32, i32, i32);

fn random_door(r: Rand) -> Door {
    match r.next_int(5) {
        2 => Door::Wood,
        3 => Door::Grates,
        4 => Door::Iron,
        _ => Door::Opening,
    }
}

impl Builder {
    fn free(&self, b: &BoundingBox) -> bool {
        b.min.y > 10 && collision(self.rooms.iter().map(|r| &r.bb), b).is_none()
    }

    /// `createPiece` of each room type.
    fn create(&self, r: Rand, kind: Kind, (x, y, z): At, d: Dir, depth: i32) -> Option<Room> {
        let (ox, oy, w, h, l) = match kind {
            Kind::Straight | Kind::ChestCorridor => (-1, -1, 5, 5, 7),
            Kind::PrisonHall => (-1, -1, 9, 5, 11),
            Kind::LeftTurn | Kind::RightTurn => (-1, -1, 5, 5, 5),
            Kind::RoomCrossing => (-4, -1, 11, 7, 11),
            Kind::StraightStairsDown => (-1, -7, 5, 11, 8),
            Kind::StairsDown => (-1, -7, 5, 11, 5),
            Kind::FiveCrossing => (-4, -3, 10, 9, 11),
            Kind::Library => (-4, -1, 14, 11, 15),
            Kind::PortalRoom => (-4, -1, 11, 8, 16),
            Kind::Filler => return None,
        };
        let mut bb = orient_box(x, y, z, ox, oy, 0, w, h, l, d);
        if !self.free(&bb) {
            if kind != Kind::Library {
                return None;
            }
            bb = orient_box(x, y, z, ox, oy, 0, w, 6, l, d);
            if !self.free(&bb) {
                return None;
            }
        }
        let mut p = Room::new(kind, bb, d, depth);
        if kind == Kind::PortalRoom {
            return Some(p);
        }
        p.door = random_door(r);
        match kind {
            Kind::Straight => {
                p.left_child = r.next_int(2) == 0;
                p.right_child = r.next_int(2) == 0;
            }
            Kind::FiveCrossing => {
                p.left_low = r.next_bool();
                p.left_high = r.next_bool();
                p.right_low = r.next_bool();
                p.right_high = r.next_int(3) > 0;
            }
            Kind::RoomCrossing => p.centre = r.next_int(5),
            Kind::Library => p.is_tall = bb.span()[1] > 6,
            _ => {}
        }
        Some(p)
    }

    /// `generatePieceFromSmallDoor`.
    fn pick(&mut self, r: Rand, at: At, d: Dir, depth: i32) -> Option<Room> {
        if !self.weights.iter().any(Weight::limited) {
            return None;
        }
        let total: i32 = self.weights.iter().map(|w| w.weight).sum();
        if let Some(k) = self.imposed.take()
            && let Some(p) = self.create(r, k, at, d, depth)
        {
            return Some(p);
        }
        for _ in 0..5 {
            let mut n = r.next_int(total);
            for i in 0..self.weights.len() {
                let w = self.weights[i];
                n -= w.weight;
                if n >= 0 {
                    continue;
                }
                let deep = match w.kind {
                    Kind::Library => depth > 4,
                    Kind::PortalRoom => depth > 5,
                    _ => true,
                };
                if !w.valid() || !deep || self.previous == Some(w.kind) {
                    break;
                }
                if let Some(p) = self.create(r, w.kind, at, d, depth) {
                    self.weights[i].placed += 1;
                    self.previous = Some(w.kind);
                    if !self.weights[i].valid() {
                        self.weights.remove(i);
                    }
                    return Some(p);
                }
            }
        }
        let bb = self.filler(at, d)?;
        (bb.min.y > 1).then(|| {
            let mut p = Room::new(Kind::Filler, bb, d, depth);
            let s = bb.span();
            p.steps = if d.axis() == 2 { s[2] } else { s[0] };
            p
        })
    }

    /// `FillerCorridor.findPieceBox`.
    fn filler(&self, (x, y, z): At, d: Dir) -> Option<BoundingBox> {
        let make = |l: i32| orient_box(x, y, z, -1, -1, 0, 5, 5, l, d);
        let bb = make(4);
        let hit = &self.rooms[collision(self.rooms.iter().map(|r| &r.bb), &bb)?].bb;
        if hit.min.y == bb.min.y {
            for l in [2, 1] {
                if !hit.intersects(&make(l)) {
                    return Some(make(l + 1));
                }
            }
        }
        None
    }

    /// `generateAndAddPiece`.
    fn add(&mut self, r: Rand, (at, d): (At, Dir), depth: i32) {
        let start = &self.rooms[0].bb;
        if depth > 50 || (at.0 - start.min.x).abs() > 112 || (at.2 - start.min.z).abs() > 112 {
            return;
        }
        if let Some(p) = self.pick(r, at, d, depth + 1) {
            self.rooms.push(p);
            self.pending.push(self.rooms.len() - 1);
        }
    }

    /// `addChildren`.
    fn children(&mut self, r: Rand, i: usize) {
        let p = self.rooms[i].clone();
        let (bb, d, n) = (&p.bb, p.facing, p.depth);
        match p.kind {
            Kind::Straight => {
                self.add(r, forward(bb, d, 1, 1), n);
                if p.left_child {
                    self.add(r, left(bb, d, 2, 1), n);
                }
                if p.right_child {
                    self.add(r, right(bb, d, 2, 1), n);
                }
            }
            Kind::PrisonHall | Kind::ChestCorridor | Kind::StraightStairsDown => {
                self.add(r, forward(bb, d, 1, 1), n)
            }
            Kind::StairsDown => {
                if p.source {
                    self.imposed = Some(Kind::FiveCrossing);
                }
                self.add(r, forward(bb, d, 1, 1), n);
            }
            Kind::LeftTurn | Kind::RightTurn => {
                let turned = d != Dir::North && d != Dir::East;
                if (p.kind == Kind::LeftTurn) == turned {
                    self.add(r, right(bb, d, 1, 1), n);
                } else {
                    self.add(r, left(bb, d, 1, 1), n);
                }
            }
            Kind::RoomCrossing => {
                self.add(r, forward(bb, d, 4, 1), n);
                self.add(r, left(bb, d, 4, 1), n);
                self.add(r, right(bb, d, 4, 1), n);
            }
            Kind::FiveCrossing => {
                let (a, b) = if matches!(d, Dir::West | Dir::North) {
                    (5, 3)
                } else {
                    (3, 5)
                };
                self.add(r, forward(bb, d, 5, 1), n);
                if p.left_low {
                    self.add(r, left(bb, d, 1, a), n);
                }
                if p.left_high {
                    self.add(r, left(bb, d, 7, b), n);
                }
                if p.right_low {
                    self.add(r, right(bb, d, 1, a), n);
                }
                if p.right_high {
                    self.add(r, right(bb, d, 7, b), n);
                }
            }
            Kind::PortalRoom => self.portal = true,
            Kind::Library | Kind::Filler => {}
        }
    }
}

impl Room {
    fn new(kind: Kind, bb: BoundingBox, facing: Dir, depth: i32) -> Self {
        Room {
            kind,
            bb,
            facing,
            depth,
            door: Door::Opening,
            source: false,
            left_low: false,
            left_high: false,
            right_low: false,
            right_high: false,
            left_child: false,
            right_child: false,
            is_tall: false,
            steps: 0,
            centre: 0,
        }
    }
}

pub struct Stronghold;

impl Shape for Stronghold {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let at = BlockPos::new(c.cx * 16, 0, c.cz * 16);
        Some((
            at,
            Box::new(|c| {
                let mut i = 0;
                loop {
                    c.r.set_large_feature_seed(c.noise().seed.wrapping_add(i), c.cx, c.cz);
                    i += 1;
                    let facing = random_horizontal(&mut c.r);
                    let bb = make_box(c.cx * 16 + 2, 64, c.cz * 16 + 2, facing, 5, 11, 5);
                    let mut first = Room::new(Kind::StairsDown, bb, facing, 0);
                    first.source = true;
                    let mut b = Builder {
                        rooms: vec![first],
                        pending: Vec::new(),
                        weights: WEIGHTS.to_vec(),
                        imposed: None,
                        previous: None,
                        portal: false,
                    };
                    b.children(&mut c.r, 0);
                    while !b.pending.is_empty() {
                        let k = c.r.next_int(b.pending.len() as i32) as usize;
                        let p = b.pending.remove(k);
                        b.children(&mut c.r, p);
                    }
                    let all = BoundingBox::union(b.rooms.iter().map(|r| &r.bb)).unwrap();
                    let dy = below_sea_level(&all, c, 10);
                    if b.portal {
                        return b
                            .rooms
                            .into_iter()
                            .map(|mut r| {
                                r.bb = r.bb.moved(0, dy, 0);
                                Piece {
                                    bb: r.bb,
                                    body: Box::new(r) as Box<dyn Body>,
                                }
                            })
                            .collect();
                    }
                }
            }),
        ))
    }
}

impl Body for Room {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let mut d = Draw::new(p, *bb, Some(self.facing));
        let f = match self.kind {
            Kind::Straight => straight,
            Kind::PrisonHall => prison_hall,
            Kind::LeftTurn => left_turn,
            Kind::RightTurn => right_turn,
            Kind::RoomCrossing => room_crossing,
            Kind::StraightStairsDown => straight_stairs_down,
            Kind::StairsDown => stairs_down,
            Kind::FiveCrossing => five_crossing,
            Kind::ChestCorridor => chest_corridor,
            Kind::Library => library,
            Kind::PortalRoom => portal_room,
            Kind::Filler => filler_corridor,
        };
        f(&mut d, self);
    }
}

/// `SmoothStoneSelector`.
fn bricks(r: Rand, wall: bool) -> u16 {
    if !wall {
        return st("cave_air");
    }
    let f = r.next_f32();
    st(if f < 0.2 {
        "cracked_stone_bricks"
    } else if f < 0.5 {
        "mossy_stone_bricks"
    } else if f < 0.55 {
        "infested_stone_bricks"
    } else {
        "stone_bricks"
    })
}

/// `generateSmallDoor`.
fn small_door(d: &mut Draw, door: Door, x: i32, y: i32, z: i32) {
    let frame = |d: &mut Draw| {
        for (dx, dy) in [(0, 0), (0, 1), (0, 2), (1, 2), (2, 2), (2, 1), (2, 0)] {
            d.put(st("stone_bricks"), x + dx, y + dy, z);
        }
    };
    match door {
        Door::Opening => d.fill(
            x,
            y,
            z,
            x + 2,
            y + 2,
            z,
            st("cave_air"),
            st("cave_air"),
            false,
        ),
        Door::Wood => {
            frame(d);
            d.put(st("oak_door"), x + 1, y, z);
            d.put(st("oak_door").with("half", "upper"), x + 1, y + 1, z);
        }
        Door::Grates => {
            d.put(st("cave_air"), x + 1, y, z);
            d.put(st("cave_air"), x + 1, y + 1, z);
            let bars = st("iron_bars");
            let (w, e) = (bars.with("west", "true"), bars.with("east", "true"));
            let both = w.with("east", "true");
            d.put(w, x, y, z);
            d.put(w, x, y + 1, z);
            for dx in 0..3 {
                d.put(both, x + dx, y + 2, z);
            }
            d.put(e, x + 2, y + 1, z);
            d.put(e, x + 2, y, z);
        }
        Door::Iron => {
            frame(d);
            d.put(st("iron_door"), x + 1, y, z);
            d.put(st("iron_door").with("half", "upper"), x + 1, y + 1, z);
            d.put(
                st("stone_button").with("facing", "north"),
                x + 2,
                y + 1,
                z + 1,
            );
            d.put(
                st("stone_button").with("facing", "south"),
                x + 2,
                y + 1,
                z - 1,
            );
        }
    }
}

fn chest_corridor(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 4, 4, 6, true, bricks);
    small_door(d, s.door, 1, 1, 0);
    small_door(d, Door::Opening, 1, 1, 6);
    d.fill(
        3,
        1,
        2,
        3,
        1,
        4,
        st("stone_bricks"),
        st("stone_bricks"),
        false,
    );
    d.put(st("stone_brick_slab"), 3, 1, 1);
    d.put(st("stone_brick_slab"), 3, 1, 5);
    d.put(st("stone_brick_slab"), 3, 2, 2);
    d.put(st("stone_brick_slab"), 3, 2, 4);
    for i in 2..=4 {
        d.put(st("stone_brick_slab"), 2, 1, i);
    }
    d.chest(3, 2, 3, "stronghold_corridor");
}

fn filler_corridor(d: &mut Draw, s: &Room) {
    for i in 0..s.steps {
        d.put(st("stone_bricks"), 0, 0, i);
        d.put(st("stone_bricks"), 1, 0, i);
        d.put(st("stone_bricks"), 2, 0, i);
        d.put(st("stone_bricks"), 3, 0, i);
        d.put(st("stone_bricks"), 4, 0, i);
        for i1 in 1..=3 {
            d.put(st("stone_bricks"), 0, i1, i);
            d.put(st("cave_air"), 1, i1, i);
            d.put(st("cave_air"), 2, i1, i);
            d.put(st("cave_air"), 3, i1, i);
            d.put(st("stone_bricks"), 4, i1, i);
        }
        d.put(st("stone_bricks"), 0, 4, i);
        d.put(st("stone_bricks"), 1, 4, i);
        d.put(st("stone_bricks"), 2, 4, i);
        d.put(st("stone_bricks"), 3, 4, i);
        d.put(st("stone_bricks"), 4, 4, i);
    }
}

fn five_crossing(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 9, 8, 10, true, bricks);
    small_door(d, s.door, 4, 3, 0);
    if s.left_low {
        d.fill(0, 3, 1, 0, 5, 3, st("cave_air"), st("cave_air"), false);
    }
    if s.right_low {
        d.fill(9, 3, 1, 9, 5, 3, st("cave_air"), st("cave_air"), false);
    }
    if s.left_high {
        d.fill(0, 5, 7, 0, 7, 9, st("cave_air"), st("cave_air"), false);
    }
    if s.right_high {
        d.fill(9, 5, 7, 9, 7, 9, st("cave_air"), st("cave_air"), false);
    }
    d.fill(5, 1, 10, 7, 3, 10, st("cave_air"), st("cave_air"), false);
    d.select(1, 2, 1, 8, 2, 6, false, bricks);
    d.select(4, 1, 5, 4, 4, 9, false, bricks);
    d.select(8, 1, 5, 8, 4, 9, false, bricks);
    d.select(1, 4, 7, 3, 4, 9, false, bricks);
    d.select(1, 3, 5, 3, 3, 6, false, bricks);
    d.fill(
        1,
        3,
        4,
        3,
        3,
        4,
        st("smooth_stone_slab"),
        st("smooth_stone_slab"),
        false,
    );
    d.fill(
        1,
        4,
        6,
        3,
        4,
        6,
        st("smooth_stone_slab"),
        st("smooth_stone_slab"),
        false,
    );
    d.select(5, 1, 7, 7, 1, 8, false, bricks);
    d.fill(
        5,
        1,
        9,
        7,
        1,
        9,
        st("smooth_stone_slab"),
        st("smooth_stone_slab"),
        false,
    );
    d.fill(
        5,
        2,
        7,
        7,
        2,
        7,
        st("smooth_stone_slab"),
        st("smooth_stone_slab"),
        false,
    );
    d.fill(
        4,
        5,
        7,
        4,
        5,
        9,
        st("smooth_stone_slab"),
        st("smooth_stone_slab"),
        false,
    );
    d.fill(
        8,
        5,
        7,
        8,
        5,
        9,
        st("smooth_stone_slab"),
        st("smooth_stone_slab"),
        false,
    );
    d.fill(
        5,
        5,
        7,
        7,
        5,
        9,
        st("smooth_stone_slab").with("type", "double"),
        st("smooth_stone_slab").with("type", "double"),
        false,
    );
    d.put(st("wall_torch").with("facing", "south"), 6, 5, 6);
}

fn left_turn(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 4, 4, 4, true, bricks);
    small_door(d, s.door, 1, 1, 0);
    let orientation = s.facing;
    if orientation != Dir::North && orientation != Dir::East {
        d.fill(4, 1, 1, 4, 3, 3, st("cave_air"), st("cave_air"), false);
    } else {
        d.fill(0, 1, 1, 0, 3, 3, st("cave_air"), st("cave_air"), false);
    }
}

fn library(d: &mut Draw, s: &Room) {
    let mut i = 11;
    if !s.is_tall {
        i = 6;
    }
    d.select(0, 0, 0, 13, i - 1, 14, true, bricks);
    small_door(d, s.door, 4, 1, 0);
    d.maybe_box(
        0.07,
        2,
        1,
        1,
        11,
        4,
        13,
        st("cobweb"),
        st("cobweb"),
        false,
        false,
    );
    for i3 in 1..=13 {
        if (i3 - 1) % 4 == 0 {
            d.fill(
                1,
                1,
                i3,
                1,
                4,
                i3,
                st("oak_planks"),
                st("oak_planks"),
                false,
            );
            d.fill(
                12,
                1,
                i3,
                12,
                4,
                i3,
                st("oak_planks"),
                st("oak_planks"),
                false,
            );
            d.put(st("wall_torch").with("facing", "east"), 2, 3, i3);
            d.put(st("wall_torch").with("facing", "west"), 11, 3, i3);
            if s.is_tall {
                d.fill(
                    1,
                    6,
                    i3,
                    1,
                    9,
                    i3,
                    st("oak_planks"),
                    st("oak_planks"),
                    false,
                );
                d.fill(
                    12,
                    6,
                    i3,
                    12,
                    9,
                    i3,
                    st("oak_planks"),
                    st("oak_planks"),
                    false,
                );
            }
        } else {
            d.fill(1, 1, i3, 1, 4, i3, st("bookshelf"), st("bookshelf"), false);
            d.fill(
                12,
                1,
                i3,
                12,
                4,
                i3,
                st("bookshelf"),
                st("bookshelf"),
                false,
            );
            if s.is_tall {
                d.fill(1, 6, i3, 1, 9, i3, st("bookshelf"), st("bookshelf"), false);
                d.fill(
                    12,
                    6,
                    i3,
                    12,
                    9,
                    i3,
                    st("bookshelf"),
                    st("bookshelf"),
                    false,
                );
            }
        }
    }
    for i3x in (3..12).step_by(2) {
        d.fill(
            3,
            1,
            i3x,
            4,
            3,
            i3x,
            st("bookshelf"),
            st("bookshelf"),
            false,
        );
        d.fill(
            6,
            1,
            i3x,
            7,
            3,
            i3x,
            st("bookshelf"),
            st("bookshelf"),
            false,
        );
        d.fill(
            9,
            1,
            i3x,
            10,
            3,
            i3x,
            st("bookshelf"),
            st("bookshelf"),
            false,
        );
    }
    if s.is_tall {
        d.fill(1, 5, 1, 3, 5, 13, st("oak_planks"), st("oak_planks"), false);
        d.fill(
            10,
            5,
            1,
            12,
            5,
            13,
            st("oak_planks"),
            st("oak_planks"),
            false,
        );
        d.fill(4, 5, 1, 9, 5, 2, st("oak_planks"), st("oak_planks"), false);
        d.fill(
            4,
            5,
            12,
            9,
            5,
            13,
            st("oak_planks"),
            st("oak_planks"),
            false,
        );
        d.put(st("oak_planks"), 9, 5, 11);
        d.put(st("oak_planks"), 8, 5, 11);
        d.put(st("oak_planks"), 9, 5, 10);
        let state = st("oak_fence").with("west", "true").with("east", "true");
        let state1 = st("oak_fence").with("north", "true").with("south", "true");
        d.fill(3, 6, 3, 3, 6, 11, state1, state1, false);
        d.fill(10, 6, 3, 10, 6, 9, state1, state1, false);
        d.fill(4, 6, 2, 9, 6, 2, state, state, false);
        d.fill(4, 6, 12, 7, 6, 12, state, state, false);
        d.put(
            st("oak_fence").with("north", "true").with("east", "true"),
            3,
            6,
            2,
        );
        d.put(
            st("oak_fence").with("south", "true").with("east", "true"),
            3,
            6,
            12,
        );
        d.put(
            st("oak_fence").with("north", "true").with("west", "true"),
            10,
            6,
            2,
        );
        for i4 in 0..=2 {
            d.put(
                st("oak_fence").with("south", "true").with("west", "true"),
                8 + i4,
                6,
                12 - i4,
            );
            if i4 != 2 {
                d.put(
                    st("oak_fence").with("north", "true").with("east", "true"),
                    8 + i4,
                    6,
                    11 - i4,
                );
            }
        }
        let state2 = st("ladder").with("facing", "south");
        d.put(state2, 10, 1, 13);
        d.put(state2, 10, 2, 13);
        d.put(state2, 10, 3, 13);
        d.put(state2, 10, 4, 13);
        d.put(state2, 10, 5, 13);
        d.put(state2, 10, 6, 13);
        d.put(state2, 10, 7, 13);
        let state3 = st("oak_fence").with("east", "true");
        d.put(state3, 6, 9, 7);
        let state4 = st("oak_fence").with("west", "true");
        d.put(state4, 7, 9, 7);
        d.put(state3, 6, 8, 7);
        d.put(state4, 7, 8, 7);
        let state5 = state1.with("west", "true").with("east", "true");
        d.put(state5, 6, 7, 7);
        d.put(state5, 7, 7, 7);
        d.put(state3, 5, 7, 7);
        d.put(state4, 8, 7, 7);
        d.put(state3.with("north", "true"), 6, 7, 6);
        d.put(state3.with("south", "true"), 6, 7, 8);
        d.put(state4.with("north", "true"), 7, 7, 6);
        d.put(state4.with("south", "true"), 7, 7, 8);
        let state6 = st("torch");
        d.put(state6, 5, 8, 7);
        d.put(state6, 8, 8, 7);
        d.put(state6, 6, 8, 6);
        d.put(state6, 6, 8, 8);
        d.put(state6, 7, 8, 6);
        d.put(state6, 7, 8, 8);
    }
    d.chest(3, 3, 5, "stronghold_library");
    if s.is_tall {
        d.put(st("cave_air"), 12, 9, 1);
        d.chest(12, 8, 1, "stronghold_library");
    }
}

fn portal_room(d: &mut Draw, _s: &Room) {
    d.select(0, 0, 0, 10, 7, 15, false, bricks);
    small_door(d, Door::Grates, 4, 1, 0);
    d.select(1, 6, 1, 1, 6, 14, false, bricks);
    d.select(9, 6, 1, 9, 6, 14, false, bricks);
    d.select(2, 6, 1, 8, 6, 2, false, bricks);
    d.select(2, 6, 14, 8, 6, 14, false, bricks);
    d.select(1, 1, 1, 2, 1, 4, false, bricks);
    d.select(8, 1, 1, 9, 1, 4, false, bricks);
    d.fill(1, 1, 1, 1, 1, 3, st("lava"), st("lava"), false);
    d.fill(9, 1, 1, 9, 1, 3, st("lava"), st("lava"), false);
    d.select(3, 1, 8, 7, 1, 12, false, bricks);
    d.fill(4, 1, 9, 6, 1, 11, st("lava"), st("lava"), false);
    let state = st("iron_bars").with("north", "true").with("south", "true");
    let state1 = st("iron_bars").with("west", "true").with("east", "true");
    for i1 in (3..14).step_by(2) {
        d.fill(0, 3, i1, 0, 4, i1, state, state, false);
        d.fill(10, 3, i1, 10, 4, i1, state, state, false);
    }
    for i1 in (2..9).step_by(2) {
        d.fill(i1, 3, 15, i1, 4, 15, state1, state1, false);
    }
    let state2 = st("stone_brick_stairs").with("facing", "north");
    d.select(4, 1, 5, 6, 1, 7, false, bricks);
    d.select(4, 2, 6, 6, 2, 7, false, bricks);
    d.select(4, 3, 7, 6, 3, 7, false, bricks);
    for i2 in 4..=6 {
        d.put(state2, i2, 1, 4);
        d.put(state2, i2, 2, 5);
        d.put(state2, i2, 3, 6);
    }
    let state3 = st("end_portal_frame").with("facing", "north");
    let state4 = st("end_portal_frame").with("facing", "south");
    let state5 = st("end_portal_frame").with("facing", "east");
    let state6 = st("end_portal_frame").with("facing", "west");
    let eyes: [bool; 12] = std::array::from_fn(|_| d.r().next_f32() > 0.9);
    let eye = |i: usize| if eyes[i] { "true" } else { "false" };
    d.put(state3.with("has_eye", eye(0)), 4, 3, 8);
    d.put(state3.with("has_eye", eye(1)), 5, 3, 8);
    d.put(state3.with("has_eye", eye(2)), 6, 3, 8);
    d.put(state4.with("has_eye", eye(3)), 4, 3, 12);
    d.put(state4.with("has_eye", eye(4)), 5, 3, 12);
    d.put(state4.with("has_eye", eye(5)), 6, 3, 12);
    d.put(state5.with("has_eye", eye(6)), 3, 3, 9);
    d.put(state5.with("has_eye", eye(7)), 3, 3, 10);
    d.put(state5.with("has_eye", eye(8)), 3, 3, 11);
    d.put(state6.with("has_eye", eye(9)), 7, 3, 9);
    d.put(state6.with("has_eye", eye(10)), 7, 3, 10);
    d.put(state6.with("has_eye", eye(11)), 7, 3, 11);
    if eyes.iter().all(|e| *e) {
        let state7 = st("end_portal");
        d.put(state7, 4, 3, 9);
        d.put(state7, 5, 3, 9);
        d.put(state7, 6, 3, 9);
        d.put(state7, 4, 3, 10);
        d.put(state7, 5, 3, 10);
        d.put(state7, 6, 3, 10);
        d.put(state7, 4, 3, 11);
        d.put(state7, 5, 3, 11);
        d.put(state7, 6, 3, 11);
    }
    d.spawner(5, 3, 6, "silverfish");
}

fn prison_hall(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 8, 4, 10, true, bricks);
    small_door(d, s.door, 1, 1, 0);
    d.fill(1, 1, 10, 3, 3, 10, st("cave_air"), st("cave_air"), false);
    d.select(4, 1, 1, 4, 3, 1, false, bricks);
    d.select(4, 1, 3, 4, 3, 3, false, bricks);
    d.select(4, 1, 7, 4, 3, 7, false, bricks);
    d.select(4, 1, 9, 4, 3, 9, false, bricks);
    for i in 1..=3 {
        d.put(
            st("iron_bars").with("north", "true").with("south", "true"),
            4,
            i,
            4,
        );
        d.put(
            st("iron_bars")
                .with("north", "true")
                .with("south", "true")
                .with("east", "true"),
            4,
            i,
            5,
        );
        d.put(
            st("iron_bars").with("north", "true").with("south", "true"),
            4,
            i,
            6,
        );
        d.put(
            st("iron_bars").with("west", "true").with("east", "true"),
            5,
            i,
            5,
        );
        d.put(
            st("iron_bars").with("west", "true").with("east", "true"),
            6,
            i,
            5,
        );
        d.put(
            st("iron_bars").with("west", "true").with("east", "true"),
            7,
            i,
            5,
        );
    }
    d.put(
        st("iron_bars").with("north", "true").with("south", "true"),
        4,
        3,
        2,
    );
    d.put(
        st("iron_bars").with("north", "true").with("south", "true"),
        4,
        3,
        8,
    );
    let state = st("iron_door").with("facing", "west");
    let state1 = st("iron_door").with("facing", "west").with("half", "upper");
    d.put(state, 4, 1, 2);
    d.put(state1, 4, 2, 2);
    d.put(state, 4, 1, 8);
    d.put(state1, 4, 2, 8);
}

fn right_turn(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 4, 4, 4, true, bricks);
    small_door(d, s.door, 1, 1, 0);
    let orientation = s.facing;
    if orientation != Dir::North && orientation != Dir::East {
        d.fill(0, 1, 1, 0, 3, 3, st("cave_air"), st("cave_air"), false);
    } else {
        d.fill(4, 1, 1, 4, 3, 3, st("cave_air"), st("cave_air"), false);
    }
}

fn room_crossing(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 10, 6, 10, true, bricks);
    small_door(d, s.door, 4, 1, 0);
    d.fill(4, 1, 10, 6, 3, 10, st("cave_air"), st("cave_air"), false);
    d.fill(0, 1, 4, 0, 3, 6, st("cave_air"), st("cave_air"), false);
    d.fill(10, 1, 4, 10, 3, 6, st("cave_air"), st("cave_air"), false);
    match s.centre {
        0 => {
            d.put(st("stone_bricks"), 5, 1, 5);
            d.put(st("stone_bricks"), 5, 2, 5);
            d.put(st("stone_bricks"), 5, 3, 5);
            d.put(st("wall_torch").with("facing", "west"), 4, 3, 5);
            d.put(st("wall_torch").with("facing", "east"), 6, 3, 5);
            d.put(st("wall_torch").with("facing", "south"), 5, 3, 4);
            d.put(st("wall_torch").with("facing", "north"), 5, 3, 6);
            d.put(st("smooth_stone_slab"), 4, 1, 4);
            d.put(st("smooth_stone_slab"), 4, 1, 5);
            d.put(st("smooth_stone_slab"), 4, 1, 6);
            d.put(st("smooth_stone_slab"), 6, 1, 4);
            d.put(st("smooth_stone_slab"), 6, 1, 5);
            d.put(st("smooth_stone_slab"), 6, 1, 6);
            d.put(st("smooth_stone_slab"), 5, 1, 4);
            d.put(st("smooth_stone_slab"), 5, 1, 6);
        }
        1 => {
            for i in 0..5 {
                d.put(st("stone_bricks"), 3, 1, 3 + i);
                d.put(st("stone_bricks"), 7, 1, 3 + i);
                d.put(st("stone_bricks"), 3 + i, 1, 3);
                d.put(st("stone_bricks"), 3 + i, 1, 7);
            }
            d.put(st("stone_bricks"), 5, 1, 5);
            d.put(st("stone_bricks"), 5, 2, 5);
            d.put(st("stone_bricks"), 5, 3, 5);
            d.put(st("water"), 5, 4, 5);
        }
        2 => {
            for i in 1..=9 {
                d.put(st("cobblestone"), 1, 3, i);
                d.put(st("cobblestone"), 9, 3, i);
            }
            for i in 1..=9 {
                d.put(st("cobblestone"), i, 3, 1);
                d.put(st("cobblestone"), i, 3, 9);
            }
            d.put(st("cobblestone"), 5, 1, 4);
            d.put(st("cobblestone"), 5, 1, 6);
            d.put(st("cobblestone"), 5, 3, 4);
            d.put(st("cobblestone"), 5, 3, 6);
            d.put(st("cobblestone"), 4, 1, 5);
            d.put(st("cobblestone"), 6, 1, 5);
            d.put(st("cobblestone"), 4, 3, 5);
            d.put(st("cobblestone"), 6, 3, 5);
            for i in 1..=3 {
                d.put(st("cobblestone"), 4, i, 4);
                d.put(st("cobblestone"), 6, i, 4);
                d.put(st("cobblestone"), 4, i, 6);
                d.put(st("cobblestone"), 6, i, 6);
            }
            d.put(st("wall_torch"), 5, 3, 5);
            for i in 2..=8 {
                d.put(st("oak_planks"), 2, 3, i);
                d.put(st("oak_planks"), 3, 3, i);
                if i <= 3 || i >= 7 {
                    d.put(st("oak_planks"), 4, 3, i);
                    d.put(st("oak_planks"), 5, 3, i);
                    d.put(st("oak_planks"), 6, 3, i);
                }
                d.put(st("oak_planks"), 7, 3, i);
                d.put(st("oak_planks"), 8, 3, i);
            }
            let state = st("ladder").with("facing", "west");
            d.put(state, 9, 1, 3);
            d.put(state, 9, 2, 3);
            d.put(state, 9, 3, 3);
            d.chest(3, 4, 8, "stronghold_crossing");
        }
        _ => {}
    }
}

fn stairs_down(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 4, 10, 4, true, bricks);
    small_door(d, s.door, 1, 7, 0);
    small_door(d, Door::Opening, 1, 1, 4);
    d.put(st("stone_bricks"), 2, 6, 1);
    d.put(st("stone_bricks"), 1, 5, 1);
    d.put(st("smooth_stone_slab"), 1, 6, 1);
    d.put(st("stone_bricks"), 1, 5, 2);
    d.put(st("stone_bricks"), 1, 4, 3);
    d.put(st("smooth_stone_slab"), 1, 5, 3);
    d.put(st("stone_bricks"), 2, 4, 3);
    d.put(st("stone_bricks"), 3, 3, 3);
    d.put(st("smooth_stone_slab"), 3, 4, 3);
    d.put(st("stone_bricks"), 3, 3, 2);
    d.put(st("stone_bricks"), 3, 2, 1);
    d.put(st("smooth_stone_slab"), 3, 3, 1);
    d.put(st("stone_bricks"), 2, 2, 1);
    d.put(st("stone_bricks"), 1, 1, 1);
    d.put(st("smooth_stone_slab"), 1, 2, 1);
    d.put(st("stone_bricks"), 1, 1, 2);
    d.put(st("smooth_stone_slab"), 1, 1, 3);
}

fn straight(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 4, 4, 6, true, bricks);
    small_door(d, s.door, 1, 1, 0);
    small_door(d, Door::Opening, 1, 1, 6);
    let state = st("wall_torch").with("facing", "east");
    let state1 = st("wall_torch").with("facing", "west");
    d.maybe(0.1, 1, 2, 1, state);
    d.maybe(0.1, 3, 2, 1, state1);
    d.maybe(0.1, 1, 2, 5, state);
    d.maybe(0.1, 3, 2, 5, state1);
    if s.left_child {
        d.fill(0, 1, 2, 0, 3, 4, st("cave_air"), st("cave_air"), false);
    }
    if s.right_child {
        d.fill(4, 1, 2, 4, 3, 4, st("cave_air"), st("cave_air"), false);
    }
}

fn straight_stairs_down(d: &mut Draw, s: &Room) {
    d.select(0, 0, 0, 4, 10, 7, true, bricks);
    small_door(d, s.door, 1, 7, 0);
    small_door(d, Door::Opening, 1, 1, 7);
    let state = st("cobblestone_stairs").with("facing", "south");
    for i in 0..6 {
        d.put(state, 1, 6 - i, 1 + i);
        d.put(state, 2, 6 - i, 1 + i);
        d.put(state, 3, 6 - i, 1 + i);
        if i < 5 {
            d.put(st("stone_bricks"), 1, 5 - i, 1 + i);
            d.put(st("stone_bricks"), 2, 5 - i, 1 + i);
            d.put(st("stone_bricks"), 3, 5 - i, 1 + i);
        }
    }
}

//! Woodland mansions (`WoodlandMansionPieces`).

use super::super::level::{off, shuffle, up};
use super::super::random::{RandomSource, WorldgenRandom};
use super::super::template::{template, transform, BoundingBox, Mirror, Processor, Rotation, Settings};
use super::piece::{persistent_mob, st, Draw, With};
use super::templates::{lowest_in_5x5, place_template};
use super::{Body, Ctx, Piece, Placing, Shape, Start, Stub};
use crate::vredstone::{bname, Dir};
use atomic_protocol::types::BlockPos;
use std::sync::Arc;

const SIZE: i32 = 11;

// Layout cells
const CLEAR: i32 = 0;
const CORRIDOR: i32 = 1;
const ROOM: i32 = 2;
const START: i32 = 3;
const BLOCKED: i32 = 5;
// Room flags; the low 16 bits hold the room id
const ROOM_1X1: i32 = 1 << 16;
const ROOM_1X2: i32 = 1 << 17;
const ROOM_2X2: i32 = 1 << 18;
const TYPE_MASK: i32 = 0xF0000;
const ID_MASK: i32 = 0xFFFF;
const ORIGIN: i32 = 1 << 20;
const DOOR: i32 = 1 << 21;
const STAIRS: i32 = 1 << 22;
const HALLWAY: i32 = 1 << 23;

/// `SimpleGrid`; cells outside read as blocked.
#[derive(Clone)]
struct Grid([[i32; SIZE as usize]; SIZE as usize]);

impl Grid {
    fn new() -> Self {
        Grid([[CLEAR; SIZE as usize]; SIZE as usize])
    }

    fn get(&self, x: i32, y: i32) -> i32 {
        if (0..SIZE).contains(&x) && (0..SIZE).contains(&y) { self.0[x as usize][y as usize] } else { BLOCKED }
    }

    fn set(&mut self, x: i32, y: i32, v: i32) {
        if (0..SIZE).contains(&x) && (0..SIZE).contains(&y) {
            self.0[x as usize][y as usize] = v;
        }
    }

    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, v: i32) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.set(x, y, v);
            }
        }
    }

    fn set_if(&mut self, x: i32, y: i32, old: i32, new: i32) {
        if self.get(x, y) == old {
            self.set(x, y, new);
        }
    }

    fn edges_to(&self, x: i32, y: i32, v: i32) -> bool {
        self.get(x - 1, y) == v || self.get(x + 1, y) == v || self.get(x, y + 1) == v || self.get(x, y - 1) == v
    }

    fn is_house(&self, x: i32, y: i32) -> bool {
        (1..=4).contains(&self.get(x, y))
    }
}

/// `MansionGrid`.
struct Layout {
    base: Grid,
    third: Grid,
    rooms: [Grid; 3],
}

fn step(d: Dir) -> (i32, i32) {
    let (x, _, z) = d.offset();
    (x, z)
}

fn corridor(r: &mut WorldgenRandom, g: &mut Grid, x: i32, y: i32, d: Dir, length: i32) {
    if length <= 0 {
        return;
    }
    let (dx, dy) = step(d);
    g.set(x, y, CORRIDOR);
    g.set_if(x + dx, y + dy, CLEAR, CORRIDOR);
    for _ in 0..8 {
        // Direction.from2DDataValue
        let n = [Dir::South, Dir::West, Dir::North, Dir::East][r.next_int(4) as usize];
        if n == d.opposite() || (n == Dir::East && r.next_bool()) {
            continue;
        }
        let (nx, ny) = step(n);
        let (ax, ay) = (x + dx, y + dy);
        if g.get(ax + nx, ay + ny) == CLEAR && g.get(ax + nx * 2, ay + ny * 2) == CLEAR {
            corridor(r, g, ax + nx, ay + ny, n, length - 1);
            break;
        }
    }
    let ((ax, ay), (bx, by)) = (step(d.cw()), step(d.ccw()));
    for (cx, cy) in [
        (ax, ay),
        (bx, by),
        (dx + ax, dy + ay),
        (dx + bx, dy + by),
        (dx * 2, dy * 2),
        (ax * 2, ay * 2),
        (bx * 2, by * 2),
    ] {
        g.set_if(x + cx, y + cy, CLEAR, ROOM);
    }
}

fn clean_edges(g: &mut Grid) -> bool {
    let mut changed = false;
    for y in 0..SIZE {
        for x in 0..SIZE {
            if g.get(x, y) != CLEAR {
                continue;
            }
            let count = |c: [(i32, i32); 4]| c.iter().filter(|(a, b)| g.is_house(x + a, y + b)).count();
            let n = count([(1, 0), (-1, 0), (0, 1), (0, -1)]);
            if n >= 3 || (n == 2 && count([(1, 1), (-1, 1), (1, -1), (-1, -1)]) <= 1) {
                g.set(x, y, ROOM);
                changed = true;
            }
        }
    }
    changed
}

fn identify_rooms(r: &mut WorldgenRandom, g: &Grid, rooms: &mut Grid) {
    let mut list = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            if g.get(x, y) == ROOM {
                list.push((x, y));
            }
        }
    }
    shuffle(&mut list, r);
    let mut id = 10;
    for (a, b) in list {
        if rooms.get(a, b) != CLEAR {
            continue;
        }
        let free = |rooms: &Grid, dx: i32, dy: i32| rooms.get(a + dx, b + dy) == CLEAR && g.get(a + dx, b + dy) == ROOM;
        let square = |rooms: &Grid, dx: i32, dy: i32| free(rooms, dx, 0) && free(rooms, 0, dy) && free(rooms, dx, dy);
        let (mut x0, mut x1, mut y0, mut y1, mut kind) = (a, a, b, b, ROOM_1X1);
        if square(rooms, 1, 1) {
            (x1, y1, kind) = (a + 1, b + 1, ROOM_2X2);
        } else if square(rooms, -1, 1) {
            (x0, y1, kind) = (a - 1, b + 1, ROOM_2X2);
        } else if square(rooms, -1, -1) {
            (x0, y0, kind) = (a - 1, b - 1, ROOM_2X2);
        } else if free(rooms, 1, 0) {
            (x1, kind) = (a + 1, ROOM_1X2);
        } else if free(rooms, 0, 1) {
            (y1, kind) = (b + 1, ROOM_1X2);
        } else if free(rooms, -1, 0) {
            (x0, kind) = (a - 1, ROOM_1X2);
        } else if free(rooms, 0, -1) {
            (y0, kind) = (b - 1, ROOM_1X2);
        }
        let mut x = if r.next_bool() { x0 } else { x1 };
        let mut y = if r.next_bool() { y0 } else { y1 };
        let mut door = DOOR;
        if !g.edges_to(x, y, CORRIDOR) {
            x = if x == x0 { x1 } else { x0 };
            y = if y == y0 { y1 } else { y0 };
            if !g.edges_to(x, y, CORRIDOR) {
                y = if y == y0 { y1 } else { y0 };
                if !g.edges_to(x, y, CORRIDOR) {
                    x = if x == x0 { x1 } else { x0 };
                    y = if y == y0 { y1 } else { y0 };
                    if !g.edges_to(x, y, CORRIDOR) {
                        (door, x, y) = (0, x0, y0);
                    }
                }
            }
        }
        for i in y0..=y1 {
            for j in x0..=x1 {
                let flags = if (j, i) == (x, y) { ORIGIN | door } else { 0 };
                rooms.set(j, i, flags | kind | id);
            }
        }
        id += 1;
    }
}

const ENTRANCE: (i32, i32) = (7, 4);

impl Layout {
    fn new(r: &mut WorldgenRandom) -> Self {
        let (ex, ey) = ENTRANCE;
        let mut g = Grid::new();
        g.fill(ex, ey, ex + 1, ey + 1, START);
        g.fill(ex - 1, ey, ex - 1, ey + 1, ROOM);
        g.fill(ex + 2, ey - 2, ex + 3, ey + 3, BLOCKED);
        g.fill(ex + 1, ey - 2, ex + 1, ey - 1, CORRIDOR);
        g.fill(ex + 1, ey + 2, ex + 1, ey + 3, CORRIDOR);
        g.set(ex - 1, ey - 1, CORRIDOR);
        g.set(ex - 1, ey + 2, CORRIDOR);
        g.fill(0, 0, 11, 1, BLOCKED);
        g.fill(0, 9, 11, 11, BLOCKED);
        corridor(r, &mut g, ex, ey - 2, Dir::West, 6);
        corridor(r, &mut g, ex, ey + 3, Dir::West, 6);
        corridor(r, &mut g, ex - 2, ey - 1, Dir::West, 3);
        corridor(r, &mut g, ex - 2, ey + 2, Dir::West, 3);
        while clean_edges(&mut g) {}
        let mut rooms = [Grid::new(), Grid::new(), Grid::new()];
        identify_rooms(r, &g, &mut rooms[0]);
        identify_rooms(r, &g, &mut rooms[1]);
        rooms[0].fill(ex + 1, ey, ex + 1, ey + 1, HALLWAY);
        rooms[1].fill(ex + 1, ey, ex + 1, ey + 1, HALLWAY);
        let mut l = Layout { base: g, third: Grid::new(), rooms };
        l.third_floor(r);
        let Layout { third, rooms, .. } = &mut l;
        identify_rooms(r, third, &mut rooms[2]);
        l
    }

    fn is_room(&self, x: i32, y: i32, floor: usize, id: i32) -> bool {
        self.rooms[floor].get(x, y) & ID_MASK == id
    }

    fn room_direction(&self, x: i32, y: i32, floor: usize, id: i32) -> Option<Dir> {
        Dir::HORIZONTAL.into_iter().find(|d| {
            let (dx, dy) = step(*d);
            self.is_room(x + dx, y + dy, floor, id)
        })
    }

    /// `setupThirdFloor`.
    fn third_floor(&mut self, r: &mut WorldgenRandom) {
        let mut list = Vec::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                let v = self.rooms[1].get(x, y);
                if v & TYPE_MASK == ROOM_1X2 && v & DOOR != 0 {
                    list.push((x, y));
                }
            }
        }
        if list.is_empty() {
            self.third.fill(0, 0, SIZE, SIZE, BLOCKED);
            return;
        }
        let (a, b) = list[r.next_int(list.len() as i32) as usize];
        let v = self.rooms[1].get(a, b);
        self.rooms[1].set(a, b, v | STAIRS);
        let (dx, dy) = step(self.room_direction(a, b, 1, v & ID_MASK).unwrap_or(Dir::North));
        let (hx, hy) = (a + dx, b + dy);
        for y in 0..SIZE {
            for x in 0..SIZE {
                if !self.base.is_house(x, y) {
                    self.third.set(x, y, BLOCKED);
                } else if (x, y) == (a, b) {
                    self.third.set(x, y, START);
                } else if (x, y) == (hx, hy) {
                    self.third.set(x, y, START);
                    self.rooms[2].set(x, y, HALLWAY);
                }
            }
        }
        let ways: Vec<Dir> = Dir::HORIZONTAL
            .into_iter()
            .filter(|d| {
                let (dx, dy) = step(*d);
                self.third.get(hx + dx, hy + dy) == CLEAR
            })
            .collect();
        if ways.is_empty() {
            self.third.fill(0, 0, SIZE, SIZE, BLOCKED);
            self.rooms[1].set(a, b, v);
        } else {
            let d = ways[r.next_int(ways.len() as i32) as usize];
            let (dx, dy) = step(d);
            corridor(r, &mut self.third, hx + dx, hy + dy, d, 4);
            while clean_edges(&mut self.third) {}
        }
    }
}

struct MansionPiece {
    name: String,
    at: BlockPos,
    rotation: Rotation,
    mirror: Mirror,
}

impl MansionPiece {
    fn settings(&self) -> Settings {
        let mut s = Settings::new(self.rotation, self.mirror);
        s.ignore_entities = true;
        s.processors = vec![Arc::new(Processor::ignore_structure_blocks())];
        s
    }
}

/// `PlacementData`.
#[derive(Clone, Copy)]
struct Wall {
    rotation: Rotation,
    at: BlockPos,
    kind: &'static str,
}

/// `MansionPiecePlacer`.
struct Placer<'a> {
    r: &'a mut WorldgenRandom,
    out: Vec<Piece>,
    rotation: Rotation,
}

/// Start cell of the outer walls.
const FROM: (i32, i32) = (ENTRANCE.0 + 1, ENTRANCE.1 + 1);

/// Move along directions of a rotated frame.
fn go(p: BlockPos, rotation: Rotation, moves: &[(Dir, i32)]) -> BlockPos {
    moves.iter().fold(p, |p, (d, n)| {
        let (x, _, z) = rotation.dir(*d).offset();
        off(p, x * n, 0, z * n)
    })
}

use Dir::{East, North, South, West};
use Rotation::{Ccw90, Cw180, Cw90};

impl Placer<'_> {
    fn mirrored(&mut self, name: impl Into<String>, at: BlockPos, rotation: Rotation, mirror: Mirror) {
        let b = MansionPiece { name: format!("woodland_mansion/{}", name.into()), at, rotation, mirror };
        let bb = template(&b.name).bounding_box(&b.settings(), at);
        self.out.push(Piece { bb, body: Box::new(b) });
    }

    fn add(&mut self, name: impl Into<String>, at: BlockPos, rotation: Rotation) {
        self.mirrored(name, at, rotation, Mirror::None);
    }

    /// World position of a grid cell.
    fn cell(&self, base: BlockPos, x: i32, y: i32) -> BlockPos {
        go(base, self.rotation, &[(South, 8 + (y - FROM.1) * 8), (East, (x - FROM.0) * 8)])
    }

    fn wall_piece(&mut self, w: &mut Wall) {
        self.add(w.kind, go(w.at, w.rotation, &[(East, 7)]), w.rotation);
        w.at = go(w.at, w.rotation, &[(South, 8)]);
    }

    fn turn(&mut self, w: &mut Wall) {
        w.at = go(w.at, w.rotation, &[(South, -1)]);
        self.add("wall_corner", w.at, w.rotation);
        w.at = go(w.at, w.rotation, &[(South, -7), (West, -6)]);
        w.rotation = w.rotation.then(Cw90);
    }

    fn inner_turn(&mut self, w: &mut Wall) {
        w.at = go(w.at, w.rotation, &[(South, 6), (East, 8)]);
        w.rotation = w.rotation.then(Ccw90);
    }

    /// `traverseOuterWalls`.
    fn walls(&mut self, w: &mut Wall, g: &Grid, first: Dir, from: (i32, i32), to: (i32, i32)) {
        let (mut x, mut y) = from;
        let mut d = first;
        loop {
            let (dx, dy) = step(d);
            let (cx, cy) = step(d.ccw());
            if !g.is_house(x + dx, y + dy) {
                self.turn(w);
                d = d.cw();
                if (x, y) != to || d != first {
                    self.wall_piece(w);
                }
            } else if g.is_house(x + dx + cx, y + dy + cy) {
                self.inner_turn(w);
                x += dx;
                y += dy;
                d = d.ccw();
            } else {
                x += dx;
                y += dy;
                if (x, y) != to || d != first {
                    self.wall_piece(w);
                }
            }
            if (x, y) == to && d == first {
                break;
            }
        }
    }

    fn roof(&mut self, base: BlockPos, g: &Grid, above: Option<&Grid>) {
        let rot = self.rotation;
        let covered = |x: i32, y: i32| above.is_some_and(|a| a.is_house(x, y));
        let cells = move || (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y)));
        for (x, y) in cells() {
            if !g.is_house(x, y) || covered(x, y) {
                continue;
            }
            let p = self.cell(base, x, y);
            self.add("roof", up(p, 3), rot);
            if !g.is_house(x + 1, y) {
                self.add("roof_front", go(p, rot, &[(East, 6)]), rot);
            }
            if !g.is_house(x - 1, y) {
                self.add("roof_front", go(p, rot, &[(South, 7)]), rot.then(Cw180));
            }
            if !g.is_house(x, y - 1) {
                self.add("roof_front", go(p, rot, &[(West, 1)]), rot.then(Ccw90));
            }
            if !g.is_house(x, y + 1) {
                self.add("roof_front", go(p, rot, &[(East, 6), (South, 6)]), rot.then(Cw90));
            }
        }
        for (x, y) in cells() {
            if above.is_none() || !g.is_house(x, y) || !covered(x, y) {
                continue;
            }
            let p = self.cell(base, x, y);
            let (e, w) = (!g.is_house(x + 1, y), !g.is_house(x - 1, y));
            let (n, s) = (!g.is_house(x, y - 1), !g.is_house(x, y + 1));
            if e {
                self.add("small_wall", go(p, rot, &[(East, 7)]), rot);
            }
            if w {
                self.add("small_wall", go(p, rot, &[(West, 1), (South, 6)]), rot.then(Cw180));
            }
            if n {
                self.add("small_wall", go(p, rot, &[(North, 1)]), rot.then(Ccw90));
            }
            if s {
                self.add("small_wall", go(p, rot, &[(East, 6), (South, 7)]), rot.then(Cw90));
            }
            if e && n {
                self.add("small_wall_corner", go(p, rot, &[(East, 7), (North, 2)]), rot);
            }
            if e && s {
                self.add("small_wall_corner", go(p, rot, &[(East, 8), (South, 7)]), rot.then(Cw90));
            }
            if w && n {
                self.add("small_wall_corner", go(p, rot, &[(West, 2), (North, 1)]), rot.then(Ccw90));
            }
            if w && s {
                self.add("small_wall_corner", go(p, rot, &[(West, 1), (South, 8)]), rot.then(Cw180));
            }
        }
        for (x, y) in cells() {
            if !g.is_house(x, y) || covered(x, y) {
                continue;
            }
            let p = self.cell(base, x, y);
            if !g.is_house(x + 1, y) {
                let q = go(p, rot, &[(East, 6)]);
                if !g.is_house(x, y + 1) {
                    self.add("roof_corner", go(q, rot, &[(South, 6)]), rot);
                } else if g.is_house(x + 1, y + 1) {
                    self.add("roof_inner_corner", go(q, rot, &[(South, 5)]), rot);
                }
                if !g.is_house(x, y - 1) {
                    self.add("roof_corner", q, rot.then(Ccw90));
                } else if g.is_house(x + 1, y - 1) {
                    self.add("roof_inner_corner", go(p, rot, &[(East, 9), (North, 2)]), rot.then(Cw90));
                }
            }
            if !g.is_house(x - 1, y) {
                if !g.is_house(x, y + 1) {
                    self.add("roof_corner", go(p, rot, &[(South, 6)]), rot.then(Cw90));
                } else if g.is_house(x - 1, y + 1) {
                    self.add("roof_inner_corner", go(p, rot, &[(South, 8), (West, 3)]), rot.then(Ccw90));
                }
                if !g.is_house(x, y - 1) {
                    self.add("roof_corner", p, rot.then(Cw180));
                } else if g.is_house(x - 1, y - 1) {
                    self.add("roof_inner_corner", go(p, rot, &[(South, 1)]), rot.then(Cw180));
                }
            }
        }
    }

    fn numbered(&mut self, prefix: &str, n: i32) -> String {
        format!("{prefix}{}", self.r.next_int(n) + 1)
    }

    fn room_1x1(&mut self, p: BlockPos, d: Option<Dir>, floor: usize) {
        let mut name = if floor == 0 { self.numbered("1x1_a", 5) } else { self.numbered("1x1_b", 5) };
        let own = match d {
            Some(East) => Rotation::None,
            Some(North) => Ccw90,
            Some(West) => Cw180,
            Some(South) => Cw90,
            _ => {
                name = self.numbered("1x1_as", 4);
                Rotation::None
            }
        };
        // getZeroPositionWithTransform((1, 0, 0), NONE, own, 7, 7)
        let zero = match own {
            Rotation::None => BlockPos::new(1, 0, 0),
            Cw90 => BlockPos::new(7, 0, 0),
            Cw180 => BlockPos::new(7, 0, 6),
            Ccw90 => BlockPos::new(1, 0, 6),
        };
        let z = transform(zero, Mirror::None, self.rotation, BlockPos::new(0, 0, 0));
        self.add(name, off(p, z.x, 0, z.z), own.then(self.rotation));
    }

    fn room_1x2(&mut self, p: BlockPos, front: Dir, side: Dir, floor: usize, stairs: bool) {
        let rot = self.rotation;
        enum Kind {
            Side,
            Front,
            Secret,
        }
        use Kind::*;
        let none = Mirror::None;
        let (moves, turn, mirror, kind): (&[(Dir, i32)], Rotation, Mirror, Kind) = match (side, front) {
            (East, South) => (&[(East, 1)], Rotation::None, none, Side),
            (East, North) => (&[(East, 1), (South, 6)], Rotation::None, Mirror::LeftRight, Side),
            (West, North) => (&[(East, 7), (South, 6)], Cw180, none, Side),
            (West, South) => (&[(East, 7)], Rotation::None, Mirror::FrontBack, Side),
            (South, East) => (&[(East, 1)], Cw90, Mirror::LeftRight, Side),
            (South, West) => (&[(East, 7)], Cw90, none, Side),
            (North, West) => (&[(East, 7), (South, 6)], Cw90, Mirror::FrontBack, Side),
            (North, East) => (&[(East, 1), (South, 6)], Ccw90, none, Side),
            (South, North) => (&[(East, 1), (North, 8)], Rotation::None, none, Front),
            (North, South) => (&[(East, 7), (South, 14)], Cw180, none, Front),
            (West, East) => (&[(East, 15)], Cw90, none, Front),
            (East, West) => (&[(West, 7), (South, 6)], Ccw90, none, Front),
            (Dir::Up, East) => (&[(East, 15)], Cw90, none, Secret),
            (Dir::Up, South) => (&[(East, 1)], Rotation::None, none, Secret),
            _ => return,
        };
        let name = match (kind, floor) {
            (Side, 0) => self.numbered("1x2_a", 9),
            (Front, 0) => self.numbered("1x2_b", 5),
            (Secret, 0) => self.numbered("1x2_s", 2),
            (Side, _) if stairs => "1x2_c_stairs".into(),
            (Side, _) => self.numbered("1x2_c", 4),
            (Front, _) if stairs => "1x2_d_stairs".into(),
            (Front, _) => self.numbered("1x2_d", 5),
            (Secret, _) => self.numbered("1x2_se", 1),
        };
        self.mirrored(name, go(p, rot, moves), rot.then(turn), mirror);
    }

    fn room_2x2(&mut self, p: BlockPos, front: Dir, side: Dir, floor: usize) {
        let none = Mirror::None;
        let (e, s, turn, mirror) = match (side, front) {
            (East, South) => (-7, 0, Rotation::None, none),
            (East, North) => (-7, 6, Rotation::None, Mirror::LeftRight),
            (North, East) => (1, 14, Ccw90, none),
            (North, West) => (7, 14, Ccw90, Mirror::LeftRight),
            (South, West) => (7, -8, Cw90, none),
            (South, East) => (1, -8, Cw90, Mirror::LeftRight),
            (West, North) => (15, 6, Cw180, none),
            (West, South) => (15, 0, Rotation::None, Mirror::FrontBack),
            _ => (0, 0, Rotation::None, none),
        };
        let name = if floor == 0 { self.numbered("2x2_a", 4) } else { self.numbered("2x2_b", 5) };
        self.mirrored(name, go(p, self.rotation, &[(East, e), (South, s)]), self.rotation.then(turn), mirror);
    }

    /// `createMansion`.
    fn build(&mut self, pos: BlockPos, l: &Layout) {
        let rot = self.rotation;
        let mut w = Wall { rotation: rot, at: pos, kind: "wall_flat" };
        self.add("entrance", go(pos, rot, &[(West, 9)]), rot);
        w.at = go(pos, rot, &[(South, 16)]);
        let mut upper = Wall { at: up(w.at, 8), kind: "wall_window", ..w };
        let to = (ENTRANCE.0 + 1, ENTRANCE.1);
        self.walls(&mut w, &l.base, South, FROM, to);
        self.walls(&mut upper, &l.base, South, FROM, to);
        // The first traversal moved and turned `w` once around the house.
        let mut third = Wall { at: up(w.at, 19), kind: "wall_window", ..w };
        'find: for y in 0..SIZE {
            for x in (0..SIZE).rev() {
                if l.third.is_house(x, y) {
                    third.at = self.cell(third.at, x, y);
                    self.wall_piece(&mut third);
                    self.walls(&mut third, &l.third, South, (x, y), (x, y));
                    break 'find;
                }
            }
        }
        self.roof(up(pos, 16), &l.base, Some(&l.third));
        self.roof(up(pos, 27), &l.third, None);
        for floor in 0..3 {
            self.floor(pos, l, floor);
        }
    }

    fn floor(&mut self, pos: BlockPos, l: &Layout, floor: usize) {
        let rot = self.rotation;
        let base = up(pos, 8 * floor as i32 + if floor == 2 { 3 } else { 0 });
        let rooms = &l.rooms[floor];
        let g = if floor == 2 { &l.third } else { &l.base };
        let pick = |a: &'static str, b: &'static str| if floor == 0 { a } else { b };
        let (south, west) = (pick("carpet_south_1", "carpet_south_2"), pick("carpet_west_1", "carpet_west_2"));
        for y in 0..SIZE {
            for x in 0..SIZE {
                if g.get(x, y) != CORRIDOR {
                    continue;
                }
                let p = self.cell(base, x, y);
                self.add("corridor_floor", p, rot);
                let open = |dx: i32, dy: i32| {
                    g.get(x + dx, y + dy) == CORRIDOR || rooms.get(x + dx, y + dy) & HALLWAY == HALLWAY
                };
                if open(0, -1) {
                    self.add("carpet_north", up(go(p, rot, &[(East, 1)]), 1), rot);
                }
                if open(1, 0) {
                    self.add("carpet_east", up(go(p, rot, &[(South, 1), (East, 5)]), 1), rot);
                }
                if open(0, 1) {
                    self.add(south, go(p, rot, &[(South, 5), (West, 1)]), rot);
                }
                if open(-1, 0) {
                    self.add(west, go(p, rot, &[(West, 1), (North, 1)]), rot);
                }
            }
        }
        let wall = pick("indoors_wall_1", "indoors_wall_2");
        let doorway = pick("indoors_door_1", "indoors_door_2");
        for y in 0..SIZE {
            for x in 0..SIZE {
                let start = floor == 2 && g.get(x, y) == START;
                if g.get(x, y) != ROOM && !start {
                    continue;
                }
                let v = rooms.get(x, y);
                let (kind, id) = (v & TYPE_MASK, v & ID_MASK);
                let hall = start && v & HALLWAY == HALLWAY;
                let mut doors = Vec::new();
                if v & DOOR == DOOR {
                    doors.extend(Dir::HORIZONTAL.into_iter().filter(|d| {
                        let (dx, dy) = step(*d);
                        g.get(x + dx, y + dy) == CORRIDOR
                    }));
                }
                let side = if !doors.is_empty() {
                    Some(doors[self.r.next_int(doors.len() as i32) as usize])
                } else if v & ORIGIN == ORIGIN {
                    Some(Dir::Up)
                } else {
                    None
                };
                let p = go(self.cell(base, x, y), rot, &[(East, -1)]);
                let name = |d: Dir| if side == Some(d) { doorway } else { wall };
                if g.is_house(x - 1, y) && !l.is_room(x - 1, y, floor, id) {
                    self.add(name(West), p, rot);
                }
                if g.get(x + 1, y) == CORRIDOR && !hall {
                    self.add(name(East), go(p, rot, &[(East, 8)]), rot);
                }
                if g.is_house(x, y + 1) && !l.is_room(x, y + 1, floor, id) {
                    self.add(name(South), go(p, rot, &[(South, 7), (East, 7)]), rot.then(Cw90));
                }
                if g.get(x, y - 1) == CORRIDOR && !hall {
                    self.add(name(North), go(p, rot, &[(North, 1), (East, 7)]), rot.then(Cw90));
                }
                match (kind, side) {
                    (ROOM_1X1, _) => self.room_1x1(p, side, floor),
                    (ROOM_1X2, Some(d)) => {
                        if let Some(front) = l.room_direction(x, y, floor, id) {
                            self.room_1x2(p, front, d, floor, v & STAIRS == STAIRS);
                        }
                    }
                    (ROOM_2X2, Some(Dir::Up)) => self.add("2x2_s1", go(p, rot, &[(East, 1)]), rot),
                    (ROOM_2X2, Some(d)) => {
                        let mut front = d.cw();
                        let (dx, dy) = step(front);
                        if !l.is_room(x + dx, y + dy, floor, id) {
                            front = front.opposite();
                        }
                        self.room_2x2(p, front, d, floor);
                    }
                    _ => {}
                }
            }
        }
    }
}

pub struct Mansion;

impl Shape for Mansion {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let rotation = Rotation::random(&mut c.r);
        let at = lowest_in_5x5(c, rotation);
        if at.y < 60 {
            return None;
        }
        Some((
            at,
            Box::new(move |c| {
                let layout = Layout::new(&mut c.r);
                let mut p = Placer { r: &mut c.r, out: Vec::new(), rotation };
                p.build(at, &layout);
                p.out
            }),
        ))
    }

    /// Cobblestone foundation below the lowest pieces.
    fn after_place(&self, p: &mut Placing, start: &Start) {
        let y = start.bb.min.y;
        let bottom = p.l.min_y();
        for x in p.area.min.x..=p.area.max.x {
            for z in p.area.min.z..=p.area.max.z {
                let q = BlockPos::new(x, y, z);
                if p.l.get_block(q).air() || !start.pieces.iter().any(|s| s.bb.contains(q)) {
                    continue;
                }
                for y in (bottom + 1..y).rev() {
                    let q = BlockPos::new(x, y, z);
                    let s = p.l.get_block(q);
                    if !s.air() && !matches!(bname(s), "water" | "lava") {
                        break;
                    }
                    p.l.set_block(q, st("cobblestone"), 2);
                }
            }
        }
    }
}

impl Body for MansionPiece {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let area = p.area;
        for (m, name) in place_template(p, &self.name, self.at, &self.settings(), area) {
            if let Some(d) = name.strip_prefix("Chest") {
                let mut s = st("chest");
                if let Some(d) = Dir::from_name(&d.to_lowercase()) {
                    s = s.with("facing", self.rotation.dir(d).name());
                }
                Draw::new(p, *bb, None).chest_at(m, "woodland_mansion", Some(s));
                continue;
            }
            let (mob, n) = match name.as_str() {
                "Mage" => ("evoker", 1),
                "Warrior" => ("vindicator", 1),
                "Group of Allays" => ("allay", p.l.level_random().next_int(3) + 1),
                _ => continue,
            };
            for _ in 0..n {
                persistent_mob(p, mob, [m.x as f64 + 0.5, m.y as f64, m.z as f64 + 0.5], "");
                p.l.set_block(m, 0, 2);
            }
        }
    }
}

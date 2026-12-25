//! Ocean monuments (`OceanMonumentPieces`).

use super::super::data::tag_entries;
use super::super::feature::tree::random_horizontal;
use super::super::level::{HeightmapKind, Rand, shuffle};

use super::super::template::BoundingBox;
use super::piece::{Draw, make_box, persistent_mob, st};
use super::templates::on_top;
use super::{Body, Ctx, Piece, Placing, Shape, Stub};
use crate::vredstone::{Dir, bname};
use std::sync::Arc;

/// `RoomDefinition`.
struct Def {
    index: i32,
    links: [Option<usize>; 6],
    open: [bool; 6],
    claimed: bool,
    source: bool,
    scan: i32,
}

struct Graph(Vec<Def>);

impl Graph {
    fn add(&mut self, index: i32) -> usize {
        self.0.push(Def {
            index,
            links: [None; 6],
            open: [false; 6],
            claimed: false,
            source: false,
            scan: 0,
        });
        self.0.len() - 1
    }

    fn link(&mut self, a: usize, d: Dir, b: usize) {
        self.0[a].links[d as usize] = Some(b);
        self.0[b].links[d.opposite() as usize] = Some(a);
    }

    fn update_openings(&mut self, i: usize) {
        let r = &mut self.0[i];
        r.open = r.links.map(|l| l.is_some());
    }

    /// `findSource`: whether the source room is reachable through openings.
    fn find_source(&mut self, i: usize, scan: i32) -> bool {
        if self.0[i].source {
            return true;
        }
        self.0[i].scan = scan;
        for d in 0..6 {
            if let Some(n) = self.0[i].links[d]
                && self.0[i].open[d]
                && self.0[n].scan != scan
                && self.find_source(n, scan)
            {
                return true;
            }
        }
        false
    }

    fn at(&self, i: usize, d: Dir) -> usize {
        self.0[i].links[d as usize].expect("room link")
    }

    /// Opening towards an unclaimed neighbour.
    fn takes(&self, i: usize, d: Dir) -> bool {
        self.0[i].open[d as usize] && !self.0[self.at(i, d)].claimed
    }

    fn claim(&mut self, i: usize, path: &[Dir]) {
        let i = path.iter().fold(i, |i, d| self.at(i, *d));
        self.0[i].claimed = true;
    }

    /// `generateRoomGraph`; returns the core room and the visiting order.
    fn generate(r: Rand) -> (Graph, usize, usize, Vec<usize>) {
        let mut g = Graph(Vec::new());
        let mut grid = [None; 75];
        let index = |x: i32, y: i32, z: i32| (y * 25 + z * 5 + x) as usize;
        // Array order of the original.
        for y in 0..3 {
            for z in 0..4 {
                for x in 0..5 {
                    if y < 2 || ((1..4).contains(&x) && z < 2) {
                        let i = index(x, y, z);
                        grid[i] = Some(g.add(i as i32));
                    }
                }
            }
        }
        let source = grid[index(2, 0, 0)].unwrap();
        for x in 0..5 {
            for z in 0..5 {
                for y in 0..3 {
                    let Some(a) = grid[index(x, y, z)] else {
                        continue;
                    };
                    for d in Dir::ALL {
                        let (dx, dy, dz) = d.offset();
                        let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                        if (0..5).contains(&nx)
                            && (0..5).contains(&nz)
                            && (0..3).contains(&ny)
                            && let Some(b) = grid[index(nx, ny, nz)]
                        {
                            g.link(a, if nz == z { d } else { d.opposite() }, b);
                        }
                    }
                }
            }
        }
        let rooms = g.0.len();
        let (top, left, right) = (g.add(1003), g.add(1001), g.add(1002));
        g.link(grid[index(2, 2, 0)].unwrap(), Dir::Up, top);
        g.link(grid[index(0, 1, 0)].unwrap(), Dir::South, left);
        g.link(grid[index(4, 1, 0)].unwrap(), Dir::South, right);
        for i in [top, left, right] {
            g.0[i].claimed = true;
        }
        g.0[source].source = true;
        let core = grid[index(r.next_int(4), 0, 2)].unwrap();
        for path in [
            &[][..],
            &[Dir::East],
            &[Dir::North],
            &[Dir::East, Dir::North],
            &[Dir::Up],
            &[Dir::East, Dir::Up],
            &[Dir::North, Dir::Up],
            &[Dir::East, Dir::North, Dir::Up],
        ] {
            g.claim(core, path);
        }
        for i in 0..rooms {
            g.update_openings(i);
        }
        g.update_openings(top);
        let mut list: Vec<usize> = (0..rooms).collect();
        shuffle(&mut list, r);
        let mut scan = 1;
        for &a in &list {
            let (mut closed, mut tries) = (0, 0);
            while closed < 2 && tries < 5 {
                tries += 1;
                let d = r.next_int(6) as usize;
                if !g.0[a].open[d] {
                    continue;
                }
                let o = d ^ 1;
                let b = g.0[a].links[d].unwrap();
                g.0[a].open[d] = false;
                g.0[b].open[o] = false;
                let mut reach = |i: usize| {
                    scan += 1;
                    g.find_source(i, scan - 1)
                };
                if reach(a) && reach(b) {
                    closed += 1;
                } else {
                    g.0[a].open[d] = true;
                    g.0[b].open[o] = true;
                }
            }
        }
        list.extend([top, left, right]);
        (g, source, core, list)
    }
}

/// A room seen from drawing code.
#[derive(Clone, Copy)]
struct Room<'a> {
    g: &'a Graph,
    i: usize,
    design: i32,
}

impl Room<'_> {
    fn to(self, d: Dir) -> Self {
        Room {
            i: self.g.at(self.i, d),
            ..self
        }
    }
    fn has(self, d: Dir) -> bool {
        self.g.0[self.i].links[d as usize].is_some()
    }
    fn open(self, d: Dir) -> bool {
        self.g.0[self.i].open[d as usize]
    }
    fn index(self) -> i32 {
        self.g.0[self.i].index
    }
    fn count_openings(self) -> usize {
        self.g.0[self.i].open.iter().filter(|o| **o).count()
    }
}

type DrawRoom = fn(&mut Draw, Room);

struct Part {
    bb: BoundingBox,
    draw: DrawRoom,
    room: usize,
    design: i32,
}

struct Building {
    facing: Dir,
    graph: Arc<Graph>,
    parts: Vec<Part>,
}

/// Building box, wings and rooms in world coordinates.
fn build(r: Rand, x: i32, z: i32) -> (BoundingBox, Building) {
    let facing = random_horizontal(r);
    let bb = make_box(x, 39, z, facing, 58, 23, 58);
    let (mut g, source, core, list) = Graph::generate(r);
    // getWorldPos of the building
    let pos = |x: i32, y: i32, z: i32| super::piece::world_pos(&bb, Some(facing), x, y, z);
    let origin = pos(9, 0, 22);
    let room_box = |g: &Graph, i: usize, (w, h, l): (i32, i32, i32)| {
        let n = g.0[i].index;
        let (x, z, y) = (n % 5, n / 5 % 5, n / 25);
        let b = make_box(0, 0, 0, facing, w * 8, h * 4, l * 8);
        let b = match facing {
            Dir::North => b.moved(x * 8, y * 4, -(z + l) * 8 + 1),
            Dir::South => b.moved(x * 8, y * 4, z * 8),
            Dir::West => b.moved(-(z + l) * 8 + 1, y * 4, x * 8),
            _ => b.moved(z * 8, y * 4, x * 8),
        };
        b.moved(origin.x, origin.y, origin.z)
    };
    g.0[source].claimed = true;
    let mut parts = Vec::new();
    let mut push = |g: &Graph, room: usize, size: (i32, i32, i32), draw: DrawRoom, design: i32| {
        parts.push(Part {
            bb: room_box(g, room, size),
            draw,
            room,
            design,
        });
    };
    push(&g, source, (1, 1, 1), ocean_monument_entry_room, 0);
    push(&g, core, (2, 2, 2), ocean_monument_core_room, 0);
    for i in list {
        if g.0[i].claimed || g.0[i].index >= 75 {
            continue;
        }
        let (e, n, u) = (Dir::East, Dir::North, Dir::Up);
        if g.takes(i, e) && g.takes(i, u) && g.takes(g.at(i, e), u) {
            for p in [&[][..], &[e], &[u], &[e, u]] {
                g.claim(i, p);
            }
            push(&g, i, (2, 2, 1), ocean_monument_double_xyroom, 0);
        } else if g.takes(i, n) && g.takes(i, u) && g.takes(g.at(i, n), u) {
            for p in [&[][..], &[n], &[u], &[n, u]] {
                g.claim(i, p);
            }
            push(&g, i, (1, 2, 2), ocean_monument_double_yzroom, 0);
        } else if g.takes(i, n) {
            g.claim(i, &[]);
            g.claim(i, &[n]);
            push(&g, i, (1, 1, 2), ocean_monument_double_zroom, 0);
        } else if g.takes(i, e) {
            g.claim(i, &[]);
            g.claim(i, &[e]);
            push(&g, i, (2, 1, 1), ocean_monument_double_xroom, 0);
        } else if g.takes(i, u) {
            g.claim(i, &[]);
            g.claim(i, &[u]);
            push(&g, i, (1, 2, 1), ocean_monument_double_yroom, 0);
        } else {
            g.claim(i, &[]);
            let open = g.0[i].open;
            if [Dir::West, e, n, Dir::South, u]
                .iter()
                .all(|d| !open[*d as usize])
            {
                push(&g, i, (1, 1, 1), ocean_monument_simple_top_room, 0);
            } else {
                push(&g, i, (1, 1, 1), ocean_monument_simple_room, r.next_int(3));
            }
        }
    }
    let wing = r.next_i32();
    for (a, b, draw, design) in [
        (
            (1, 1, 1),
            (23, 8, 21),
            ocean_monument_wing_room as DrawRoom,
            wing & 1,
        ),
        (
            (34, 1, 1),
            (56, 8, 21),
            ocean_monument_wing_room,
            wing.wrapping_add(1) & 1,
        ),
        ((22, 13, 22), (35, 17, 35), ocean_monument_penthouse, 0),
    ] {
        let bb = BoundingBox::from_corners(pos(a.0, a.1, a.2), pos(b.0, b.1, b.2));
        parts.push(Part {
            bb,
            draw,
            room: 0,
            design,
        });
    }
    (
        bb,
        Building {
            facing,
            graph: Arc::new(g),
            parts,
        },
    )
}

pub struct Monument;

impl Shape for Monument {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        static OCEAN: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
        let ocean = *OCEAN.get_or_init(|| {
            tag_entries("worldgen/biome", "required_ocean_monument_surrounding")
                .into_iter()
                .fold(0, |m, b| m | 1 << super::super::biome::biome_id(b))
        });
        // getBiomesWithin(x, sea level, z, 29)
        let (x, y, z) = (c.cx * 16 + 9, c.sea_level(), c.cz * 16 + 9);
        let n = c.noise();
        let range = |v: i32| (v - 29) >> 2..=(v + 29) >> 2;
        for qz in range(z) {
            for qx in range(x) {
                for qy in range(y) {
                    if ocean >> n.biome_at_quart(qx, qy, qz) & 1 == 0 {
                        return None;
                    }
                }
            }
        }
        on_top(c, HeightmapKind::OceanFloorWg, |c| {
            let (x, z) = (c.cx * 16 - 29, c.cz * 16 - 29);
            let (bb, b) = build(&mut c.r, x, z);
            vec![Piece {
                bb,
                body: Box::new(b),
            }]
        })
    }
}

impl Body for Building {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let room = Room {
            g: &self.graph,
            i: 0,
            design: 0,
        };
        monument_building(&mut Draw::new(p, *bb, Some(self.facing)), room);
        for part in &self.parts {
            if part.bb.intersects(&p.area) {
                let r = Room {
                    i: part.room,
                    design: part.design,
                    ..room
                };
                (part.draw)(&mut Draw::new(p, part.bb, Some(self.facing)), r);
            }
        }
    }
}

fn gray() -> u16 {
    st("prismarine")
}
fn light() -> u16 {
    st("prismarine_bricks")
}
fn black() -> u16 {
    st("dark_prismarine")
}
fn lamp() -> u16 {
    st("sea_lantern")
}

/// `generateWaterBox`.
fn water_box(d: &mut Draw, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            for z in z0..=z1 {
                let s = d.get(x, y, z);
                if matches!(bname(s), "ice" | "packed_ice" | "blue_ice" | "water") {
                    continue;
                }
                let dry = d.pos(x, y, z).y >= d.p.l.sea_level();
                d.put(if dry { 0 } else { st("water") }, x, y, z);
            }
        }
    }
}

/// `generateBoxOnFillOnly`.
fn fill_only(d: &mut Draw, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, s: u16) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            for z in z0..=z1 {
                if d.get(x, y, z) == st("water") {
                    d.put(s, x, y, z);
                }
            }
        }
    }
}

/// `generateDefaultFloor`.
fn default_floor(d: &mut Draw, x: i32, z: i32, hole: bool) {
    let (g, l) = (gray(), light());
    if !hole {
        d.fill(x, 0, z, x + 7, 0, z + 7, g, g, false);
        return;
    }
    d.fill(x, 0, z, x + 2, 0, z + 7, g, g, false);
    d.fill(x + 5, 0, z, x + 7, 0, z + 7, g, g, false);
    d.fill(x + 3, 0, z, x + 4, 0, z + 2, g, g, false);
    d.fill(x + 3, 0, z + 5, x + 4, 0, z + 7, g, g, false);
    d.fill(x + 3, 0, z + 2, x + 4, 0, z + 2, l, l, false);
    d.fill(x + 3, 0, z + 5, x + 4, 0, z + 5, l, l, false);
    d.fill(x + 2, 0, z + 3, x + 2, 0, z + 4, l, l, false);
    d.fill(x + 5, 0, z + 3, x + 5, 0, z + 4, l, l, false);
}

/// `chunkIntersects`.
fn near(d: &Draw, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
    let (a, b) = (d.pos(x0, 0, z0), d.pos(x1, 0, z1));
    d.p.area
        .intersects_xz(a.x.min(b.x), a.z.min(b.z), a.x.max(b.x), a.z.max(b.z))
}

/// `spawnElder`.
fn elder(d: &mut Draw, x: i32, y: i32, z: i32) {
    let q = d.pos(x, y, z);
    if d.inside(q) {
        persistent_mob(
            d.p,
            "elder_guardian",
            [q.x as f64 + 0.5, q.y as f64, q.z as f64 + 0.5],
            "",
        );
    }
}

fn monument_building(d: &mut Draw, _s: Room) {
    let i = (d.p.l.sea_level()).max(64) - d.bb.min.y;
    water_box(d, 0, 0, 0, 58, i, 58);
    generate_wing(d, false, 0);
    generate_wing(d, true, 33);
    generate_entrance_archs(d);
    generate_entrance_wall(d);
    generate_roof_piece(d);
    generate_lower_wall(d);
    generate_middle_wall(d);
    generate_upper_wall(d);
    for i1 in 0..7 {
        let mut i2 = 0;
        while i2 < 7 {
            if i2 == 0 && i1 == 3 {
                i2 = 6;
            }
            let i3 = i1 * 9;
            let i4 = i2 * 9;
            for i5 in 0..4 {
                for i6 in 0..4 {
                    d.put(light(), i3 + i5, 0, i4 + i6);
                    d.down(light(), i3 + i5, -1, i4 + i6);
                }
            }
            if i1 != 0 && i1 != 6 {
                i2 += 6;
            } else {
                i2 += 1;
            }
        }
    }
    for i1 in 0..5 {
        water_box(d, -1 - i1, 0 + i1 * 2, -1 - i1, -1 - i1, 23, 58 + i1);
        water_box(d, 58 + i1, 0 + i1 * 2, -1 - i1, 58 + i1, 23, 58 + i1);
        water_box(d, 0 - i1, 0 + i1 * 2, -1 - i1, 57 + i1, 23, -1 - i1);
        water_box(d, 0 - i1, 0 + i1 * 2, 58 + i1, 57 + i1, 23, 58 + i1);
    }
}

fn generate_wing(d: &mut Draw, wing: bool, x: i32) {
    if near(d, x, 0, x + 23, 20) {
        d.fill(x + 0, 0, 0, x + 24, 0, 20, gray(), gray(), false);
        water_box(d, x + 0, 1, 0, x + 24, 10, 20);
        for i1 in 0..4 {
            d.fill(
                x + i1,
                i1 + 1,
                i1,
                x + i1,
                i1 + 1,
                20,
                light(),
                light(),
                false,
            );
            d.fill(
                x + i1 + 7,
                i1 + 5,
                i1 + 7,
                x + i1 + 7,
                i1 + 5,
                20,
                light(),
                light(),
                false,
            );
            d.fill(
                x + 17 - i1,
                i1 + 5,
                i1 + 7,
                x + 17 - i1,
                i1 + 5,
                20,
                light(),
                light(),
                false,
            );
            d.fill(
                x + 24 - i1,
                i1 + 1,
                i1,
                x + 24 - i1,
                i1 + 1,
                20,
                light(),
                light(),
                false,
            );
            d.fill(
                x + i1 + 1,
                i1 + 1,
                i1,
                x + 23 - i1,
                i1 + 1,
                i1,
                light(),
                light(),
                false,
            );
            d.fill(
                x + i1 + 8,
                i1 + 5,
                i1 + 7,
                x + 16 - i1,
                i1 + 5,
                i1 + 7,
                light(),
                light(),
                false,
            );
        }
        d.fill(x + 4, 4, 4, x + 6, 4, 20, gray(), gray(), false);
        d.fill(x + 7, 4, 4, x + 17, 4, 6, gray(), gray(), false);
        d.fill(x + 18, 4, 4, x + 20, 4, 20, gray(), gray(), false);
        d.fill(x + 11, 8, 11, x + 13, 8, 20, gray(), gray(), false);
        d.put(light(), x + 12, 9, 12);
        d.put(light(), x + 12, 9, 15);
        d.put(light(), x + 12, 9, 18);
        let i1 = x + if wing { 19 } else { 5 };
        let i2 = x + if wing { 5 } else { 19 };
        for i3 in (5..=20).rev().step_by(3) {
            d.put(light(), i1, 5, i3);
        }
        for i3 in (7..=19).rev().step_by(3) {
            d.put(light(), i2, 5, i3);
        }
        for i3 in 0..4 {
            let i4 = if wing {
                x + 24 - (17 - i3 * 3)
            } else {
                x + 17 - i3 * 3
            };
            d.put(light(), i4, 5, 5);
        }
        d.put(light(), i2, 5, 5);
        d.fill(x + 11, 1, 12, x + 13, 7, 12, gray(), gray(), false);
        d.fill(x + 12, 1, 11, x + 12, 7, 13, gray(), gray(), false);
    }
}

/// `generateEntranceArchs`.
fn generate_entrance_archs(d: &mut Draw) {
    if near(d, 22, 5, 35, 17) {
        water_box(d, 25, 0, 0, 32, 8, 20);
        for i in 0..4 {
            d.fill(24, 2, 5 + i * 4, 24, 4, 5 + i * 4, light(), light(), false);
            d.fill(22, 4, 5 + i * 4, 23, 4, 5 + i * 4, light(), light(), false);
            d.put(light(), 25, 5, 5 + i * 4);
            d.put(light(), 26, 6, 5 + i * 4);
            d.put(lamp(), 26, 5, 5 + i * 4);
            d.fill(33, 2, 5 + i * 4, 33, 4, 5 + i * 4, light(), light(), false);
            d.fill(34, 4, 5 + i * 4, 35, 4, 5 + i * 4, light(), light(), false);
            d.put(light(), 32, 5, 5 + i * 4);
            d.put(light(), 31, 6, 5 + i * 4);
            d.put(lamp(), 31, 5, 5 + i * 4);
            d.fill(27, 6, 5 + i * 4, 30, 6, 5 + i * 4, gray(), gray(), false);
        }
    }
}

/// `generateEntranceWall`.
fn generate_entrance_wall(d: &mut Draw) {
    if near(d, 15, 20, 42, 21) {
        d.fill(15, 0, 21, 42, 0, 21, gray(), gray(), false);
        water_box(d, 26, 1, 21, 31, 3, 21);
        d.fill(21, 12, 21, 36, 12, 21, gray(), gray(), false);
        d.fill(17, 11, 21, 40, 11, 21, gray(), gray(), false);
        d.fill(16, 10, 21, 41, 10, 21, gray(), gray(), false);
        d.fill(15, 7, 21, 42, 9, 21, gray(), gray(), false);
        d.fill(16, 6, 21, 41, 6, 21, gray(), gray(), false);
        d.fill(17, 5, 21, 40, 5, 21, gray(), gray(), false);
        d.fill(21, 4, 21, 36, 4, 21, gray(), gray(), false);
        d.fill(22, 3, 21, 26, 3, 21, gray(), gray(), false);
        d.fill(31, 3, 21, 35, 3, 21, gray(), gray(), false);
        d.fill(23, 2, 21, 25, 2, 21, gray(), gray(), false);
        d.fill(32, 2, 21, 34, 2, 21, gray(), gray(), false);
        d.fill(28, 4, 20, 29, 4, 21, light(), light(), false);
        d.put(light(), 27, 3, 21);
        d.put(light(), 30, 3, 21);
        d.put(light(), 26, 2, 21);
        d.put(light(), 31, 2, 21);
        d.put(light(), 25, 1, 21);
        d.put(light(), 32, 1, 21);
        for i in 0..7 {
            d.put(black(), 28 - i, 6 + i, 21);
            d.put(black(), 29 + i, 6 + i, 21);
        }
        for i in 0..4 {
            d.put(black(), 28 - i, 9 + i, 21);
            d.put(black(), 29 + i, 9 + i, 21);
        }
        d.put(black(), 28, 12, 21);
        d.put(black(), 29, 12, 21);
        for i in 0..3 {
            d.put(black(), 22 - i * 2, 8, 21);
            d.put(black(), 22 - i * 2, 9, 21);
            d.put(black(), 35 + i * 2, 8, 21);
            d.put(black(), 35 + i * 2, 9, 21);
        }
        water_box(d, 15, 13, 21, 42, 15, 21);
        water_box(d, 15, 1, 21, 15, 6, 21);
        water_box(d, 16, 1, 21, 16, 5, 21);
        water_box(d, 17, 1, 21, 20, 4, 21);
        water_box(d, 21, 1, 21, 21, 3, 21);
        water_box(d, 22, 1, 21, 22, 2, 21);
        water_box(d, 23, 1, 21, 24, 1, 21);
        water_box(d, 42, 1, 21, 42, 6, 21);
        water_box(d, 41, 1, 21, 41, 5, 21);
        water_box(d, 37, 1, 21, 40, 4, 21);
        water_box(d, 36, 1, 21, 36, 3, 21);
        water_box(d, 33, 1, 21, 34, 1, 21);
        water_box(d, 35, 1, 21, 35, 2, 21);
    }
}

/// `generateRoofPiece`.
fn generate_roof_piece(d: &mut Draw) {
    if near(d, 21, 21, 36, 36) {
        d.fill(21, 0, 22, 36, 0, 36, gray(), gray(), false);
        water_box(d, 21, 1, 22, 36, 23, 36);
        for i in 0..4 {
            d.fill(
                21 + i,
                13 + i,
                21 + i,
                36 - i,
                13 + i,
                21 + i,
                light(),
                light(),
                false,
            );
            d.fill(
                21 + i,
                13 + i,
                36 - i,
                36 - i,
                13 + i,
                36 - i,
                light(),
                light(),
                false,
            );
            d.fill(
                21 + i,
                13 + i,
                22 + i,
                21 + i,
                13 + i,
                35 - i,
                light(),
                light(),
                false,
            );
            d.fill(
                36 - i,
                13 + i,
                22 + i,
                36 - i,
                13 + i,
                35 - i,
                light(),
                light(),
                false,
            );
        }
        d.fill(25, 16, 25, 32, 16, 32, gray(), gray(), false);
        d.fill(25, 17, 25, 25, 19, 25, light(), light(), false);
        d.fill(32, 17, 25, 32, 19, 25, light(), light(), false);
        d.fill(25, 17, 32, 25, 19, 32, light(), light(), false);
        d.fill(32, 17, 32, 32, 19, 32, light(), light(), false);
        d.put(light(), 26, 20, 26);
        d.put(light(), 27, 21, 27);
        d.put(lamp(), 27, 20, 27);
        d.put(light(), 26, 20, 31);
        d.put(light(), 27, 21, 30);
        d.put(lamp(), 27, 20, 30);
        d.put(light(), 31, 20, 31);
        d.put(light(), 30, 21, 30);
        d.put(lamp(), 30, 20, 30);
        d.put(light(), 31, 20, 26);
        d.put(light(), 30, 21, 27);
        d.put(lamp(), 30, 20, 27);
        d.fill(28, 21, 27, 29, 21, 27, gray(), gray(), false);
        d.fill(27, 21, 28, 27, 21, 29, gray(), gray(), false);
        d.fill(28, 21, 30, 29, 21, 30, gray(), gray(), false);
        d.fill(30, 21, 28, 30, 21, 29, gray(), gray(), false);
    }
}

/// `generateLowerWall`.
fn generate_lower_wall(d: &mut Draw) {
    if near(d, 0, 21, 6, 58) {
        d.fill(0, 0, 21, 6, 0, 57, gray(), gray(), false);
        water_box(d, 0, 1, 21, 6, 7, 57);
        d.fill(4, 4, 21, 6, 4, 53, gray(), gray(), false);
        for i in 0..4 {
            d.fill(i, i + 1, 21, i, i + 1, 57 - i, light(), light(), false);
        }
        for i in (23..53).step_by(3) {
            d.put(light(), 5, 5, i);
        }
        d.put(light(), 5, 5, 52);
        for i in 0..4 {
            d.fill(i, i + 1, 21, i, i + 1, 57 - i, light(), light(), false);
        }
        d.fill(4, 1, 52, 6, 3, 52, gray(), gray(), false);
        d.fill(5, 1, 51, 5, 3, 53, gray(), gray(), false);
    }
    if near(d, 51, 21, 58, 58) {
        d.fill(51, 0, 21, 57, 0, 57, gray(), gray(), false);
        water_box(d, 51, 1, 21, 57, 7, 57);
        d.fill(51, 4, 21, 53, 4, 53, gray(), gray(), false);
        for i in 0..4 {
            d.fill(
                57 - i,
                i + 1,
                21,
                57 - i,
                i + 1,
                57 - i,
                light(),
                light(),
                false,
            );
        }
        for i in (23..53).step_by(3) {
            d.put(light(), 52, 5, i);
        }
        d.put(light(), 52, 5, 52);
        d.fill(51, 1, 52, 53, 3, 52, gray(), gray(), false);
        d.fill(52, 1, 51, 52, 3, 53, gray(), gray(), false);
    }
    if near(d, 0, 51, 57, 57) {
        d.fill(7, 0, 51, 50, 0, 57, gray(), gray(), false);
        water_box(d, 7, 1, 51, 50, 10, 57);
        for i in 0..4 {
            d.fill(
                i + 1,
                i + 1,
                57 - i,
                56 - i,
                i + 1,
                57 - i,
                light(),
                light(),
                false,
            );
        }
    }
}

/// `generateMiddleWall`.
fn generate_middle_wall(d: &mut Draw) {
    if near(d, 7, 21, 13, 50) {
        d.fill(7, 0, 21, 13, 0, 50, gray(), gray(), false);
        water_box(d, 7, 1, 21, 13, 10, 50);
        d.fill(11, 8, 21, 13, 8, 53, gray(), gray(), false);
        for i in 0..4 {
            d.fill(i + 7, i + 5, 21, i + 7, i + 5, 54, light(), light(), false);
        }
        for i in (21..=45).step_by(3) {
            d.put(light(), 12, 9, i);
        }
    }
    if near(d, 44, 21, 50, 54) {
        d.fill(44, 0, 21, 50, 0, 50, gray(), gray(), false);
        water_box(d, 44, 1, 21, 50, 10, 50);
        d.fill(44, 8, 21, 46, 8, 53, gray(), gray(), false);
        for i in 0..4 {
            d.fill(
                50 - i,
                i + 5,
                21,
                50 - i,
                i + 5,
                54,
                light(),
                light(),
                false,
            );
        }
        for i in (21..=45).step_by(3) {
            d.put(light(), 45, 9, i);
        }
    }
    if near(d, 8, 44, 49, 54) {
        d.fill(14, 0, 44, 43, 0, 50, gray(), gray(), false);
        water_box(d, 14, 1, 44, 43, 10, 50);
        for i in (12..=45).step_by(3) {
            d.put(light(), i, 9, 45);
            d.put(light(), i, 9, 52);
            if i == 12 || i == 18 || i == 24 || i == 33 || i == 39 || i == 45 {
                d.put(light(), i, 9, 47);
                d.put(light(), i, 9, 50);
                d.put(light(), i, 10, 45);
                d.put(light(), i, 10, 46);
                d.put(light(), i, 10, 51);
                d.put(light(), i, 10, 52);
                d.put(light(), i, 11, 47);
                d.put(light(), i, 11, 50);
                d.put(light(), i, 12, 48);
                d.put(light(), i, 12, 49);
            }
        }
        for ix in 0..3 {
            d.fill(
                8 + ix,
                5 + ix,
                54,
                49 - ix,
                5 + ix,
                54,
                gray(),
                gray(),
                false,
            );
        }
        d.fill(11, 8, 54, 46, 8, 54, light(), light(), false);
        d.fill(14, 8, 44, 43, 8, 53, gray(), gray(), false);
    }
}

/// `generateUpperWall`.
fn generate_upper_wall(d: &mut Draw) {
    if near(d, 14, 21, 20, 43) {
        d.fill(14, 0, 21, 20, 0, 43, gray(), gray(), false);
        water_box(d, 14, 1, 22, 20, 14, 43);
        d.fill(18, 12, 22, 20, 12, 39, gray(), gray(), false);
        d.fill(18, 12, 21, 20, 12, 21, light(), light(), false);
        for i in 0..4 {
            d.fill(
                i + 14,
                i + 9,
                21,
                i + 14,
                i + 9,
                43 - i,
                light(),
                light(),
                false,
            );
        }
        for i in (23..=39).step_by(3) {
            d.put(light(), 19, 13, i);
        }
    }
    if near(d, 37, 21, 43, 43) {
        d.fill(37, 0, 21, 43, 0, 43, gray(), gray(), false);
        water_box(d, 37, 1, 22, 43, 14, 43);
        d.fill(37, 12, 22, 39, 12, 39, gray(), gray(), false);
        d.fill(37, 12, 21, 39, 12, 21, light(), light(), false);
        for i in 0..4 {
            d.fill(
                43 - i,
                i + 9,
                21,
                43 - i,
                i + 9,
                43 - i,
                light(),
                light(),
                false,
            );
        }
        for i in (23..=39).step_by(3) {
            d.put(light(), 38, 13, i);
        }
    }
    if near(d, 15, 37, 42, 43) {
        d.fill(21, 0, 37, 36, 0, 43, gray(), gray(), false);
        water_box(d, 21, 1, 37, 36, 14, 43);
        d.fill(21, 12, 37, 36, 12, 39, gray(), gray(), false);
        for i in 0..4 {
            d.fill(
                15 + i,
                i + 9,
                43 - i,
                42 - i,
                i + 9,
                43 - i,
                light(),
                light(),
                false,
            );
        }
        for i in (21..=36).step_by(3) {
            d.put(light(), i, 13, 38);
        }
    }
}

fn ocean_monument_core_room(d: &mut Draw, _s: Room) {
    fill_only(d, 1, 8, 0, 14, 8, 14, gray());
    let mut state = light();
    d.fill(0, 7, 0, 0, 7, 15, state, state, false);
    d.fill(15, 7, 0, 15, 7, 15, state, state, false);
    d.fill(1, 7, 0, 15, 7, 0, state, state, false);
    d.fill(1, 7, 15, 14, 7, 15, state, state, false);
    for ix in 1..=6 {
        state = light();
        if ix == 2 || ix == 6 {
            state = gray();
        }
        for i1 in (0..=15).step_by(15) {
            d.fill(i1, ix, 0, i1, ix, 1, state, state, false);
            d.fill(i1, ix, 6, i1, ix, 9, state, state, false);
            d.fill(i1, ix, 14, i1, ix, 15, state, state, false);
        }
        d.fill(1, ix, 0, 1, ix, 0, state, state, false);
        d.fill(6, ix, 0, 9, ix, 0, state, state, false);
        d.fill(14, ix, 0, 14, ix, 0, state, state, false);
        d.fill(1, ix, 15, 14, ix, 15, state, state, false);
    }
    d.fill(6, 3, 6, 9, 6, 9, black(), black(), false);
    d.fill(7, 4, 7, 8, 5, 8, st("gold_block"), st("gold_block"), false);
    for ix in (3..=6).step_by(3) {
        for i2 in (6..=9).step_by(3) {
            d.put(lamp(), i2, ix, 6);
            d.put(lamp(), i2, ix, 9);
        }
    }
    d.fill(5, 1, 6, 5, 2, 6, light(), light(), false);
    d.fill(5, 1, 9, 5, 2, 9, light(), light(), false);
    d.fill(10, 1, 6, 10, 2, 6, light(), light(), false);
    d.fill(10, 1, 9, 10, 2, 9, light(), light(), false);
    d.fill(6, 1, 5, 6, 2, 5, light(), light(), false);
    d.fill(9, 1, 5, 9, 2, 5, light(), light(), false);
    d.fill(6, 1, 10, 6, 2, 10, light(), light(), false);
    d.fill(9, 1, 10, 9, 2, 10, light(), light(), false);
    d.fill(5, 2, 5, 5, 6, 5, light(), light(), false);
    d.fill(5, 2, 10, 5, 6, 10, light(), light(), false);
    d.fill(10, 2, 5, 10, 6, 5, light(), light(), false);
    d.fill(10, 2, 10, 10, 6, 10, light(), light(), false);
    d.fill(5, 7, 1, 5, 7, 6, light(), light(), false);
    d.fill(10, 7, 1, 10, 7, 6, light(), light(), false);
    d.fill(5, 7, 9, 5, 7, 14, light(), light(), false);
    d.fill(10, 7, 9, 10, 7, 14, light(), light(), false);
    d.fill(1, 7, 5, 6, 7, 5, light(), light(), false);
    d.fill(1, 7, 10, 6, 7, 10, light(), light(), false);
    d.fill(9, 7, 5, 14, 7, 5, light(), light(), false);
    d.fill(9, 7, 10, 14, 7, 10, light(), light(), false);
    d.fill(2, 1, 2, 2, 1, 3, light(), light(), false);
    d.fill(3, 1, 2, 3, 1, 2, light(), light(), false);
    d.fill(13, 1, 2, 13, 1, 3, light(), light(), false);
    d.fill(12, 1, 2, 12, 1, 2, light(), light(), false);
    d.fill(2, 1, 12, 2, 1, 13, light(), light(), false);
    d.fill(3, 1, 13, 3, 1, 13, light(), light(), false);
    d.fill(13, 1, 12, 13, 1, 13, light(), light(), false);
    d.fill(12, 1, 13, 12, 1, 13, light(), light(), false);
}

fn ocean_monument_double_xroom(d: &mut Draw, s: Room) {
    let room_definition = s.to(Dir::East);
    let room_definition1 = s;
    if s.index() / 25 > 0 {
        default_floor(d, 8, 0, room_definition.open(Dir::Down));
        default_floor(d, 0, 0, room_definition1.open(Dir::Down));
    }
    if !room_definition1.has(Dir::Up) {
        fill_only(d, 1, 4, 1, 7, 4, 6, gray());
    }
    if !room_definition.has(Dir::Up) {
        fill_only(d, 8, 4, 1, 14, 4, 6, gray());
    }
    d.fill(0, 3, 0, 0, 3, 7, light(), light(), false);
    d.fill(15, 3, 0, 15, 3, 7, light(), light(), false);
    d.fill(1, 3, 0, 15, 3, 0, light(), light(), false);
    d.fill(1, 3, 7, 14, 3, 7, light(), light(), false);
    d.fill(0, 2, 0, 0, 2, 7, gray(), gray(), false);
    d.fill(15, 2, 0, 15, 2, 7, gray(), gray(), false);
    d.fill(1, 2, 0, 15, 2, 0, gray(), gray(), false);
    d.fill(1, 2, 7, 14, 2, 7, gray(), gray(), false);
    d.fill(0, 1, 0, 0, 1, 7, light(), light(), false);
    d.fill(15, 1, 0, 15, 1, 7, light(), light(), false);
    d.fill(1, 1, 0, 15, 1, 0, light(), light(), false);
    d.fill(1, 1, 7, 14, 1, 7, light(), light(), false);
    d.fill(5, 1, 0, 10, 1, 4, light(), light(), false);
    d.fill(6, 2, 0, 9, 2, 3, gray(), gray(), false);
    d.fill(5, 3, 0, 10, 3, 4, light(), light(), false);
    d.put(lamp(), 6, 2, 3);
    d.put(lamp(), 9, 2, 3);
    if room_definition1.open(Dir::South) {
        water_box(d, 3, 1, 0, 4, 2, 0);
    }
    if room_definition1.open(Dir::North) {
        water_box(d, 3, 1, 7, 4, 2, 7);
    }
    if room_definition1.open(Dir::West) {
        water_box(d, 0, 1, 3, 0, 2, 4);
    }
    if room_definition.open(Dir::South) {
        water_box(d, 11, 1, 0, 12, 2, 0);
    }
    if room_definition.open(Dir::North) {
        water_box(d, 11, 1, 7, 12, 2, 7);
    }
    if room_definition.open(Dir::East) {
        water_box(d, 15, 1, 3, 15, 2, 4);
    }
}

fn ocean_monument_double_xyroom(d: &mut Draw, s: Room) {
    let room_definition = s.to(Dir::East);
    let room_definition1 = s;
    let room_definition2 = room_definition1.to(Dir::Up);
    let room_definition3 = room_definition.to(Dir::Up);
    if s.index() / 25 > 0 {
        default_floor(d, 8, 0, room_definition.open(Dir::Down));
        default_floor(d, 0, 0, room_definition1.open(Dir::Down));
    }
    if !room_definition2.has(Dir::Up) {
        fill_only(d, 1, 8, 1, 7, 8, 6, gray());
    }
    if !room_definition3.has(Dir::Up) {
        fill_only(d, 8, 8, 1, 14, 8, 6, gray());
    }
    for i in 1..=7 {
        let mut state = light();
        if i == 2 || i == 6 {
            state = gray();
        }
        d.fill(0, i, 0, 0, i, 7, state, state, false);
        d.fill(15, i, 0, 15, i, 7, state, state, false);
        d.fill(1, i, 0, 15, i, 0, state, state, false);
        d.fill(1, i, 7, 14, i, 7, state, state, false);
    }
    d.fill(2, 1, 3, 2, 7, 4, light(), light(), false);
    d.fill(3, 1, 2, 4, 7, 2, light(), light(), false);
    d.fill(3, 1, 5, 4, 7, 5, light(), light(), false);
    d.fill(13, 1, 3, 13, 7, 4, light(), light(), false);
    d.fill(11, 1, 2, 12, 7, 2, light(), light(), false);
    d.fill(11, 1, 5, 12, 7, 5, light(), light(), false);
    d.fill(5, 1, 3, 5, 3, 4, light(), light(), false);
    d.fill(10, 1, 3, 10, 3, 4, light(), light(), false);
    d.fill(5, 7, 2, 10, 7, 5, light(), light(), false);
    d.fill(5, 5, 2, 5, 7, 2, light(), light(), false);
    d.fill(10, 5, 2, 10, 7, 2, light(), light(), false);
    d.fill(5, 5, 5, 5, 7, 5, light(), light(), false);
    d.fill(10, 5, 5, 10, 7, 5, light(), light(), false);
    d.put(light(), 6, 6, 2);
    d.put(light(), 9, 6, 2);
    d.put(light(), 6, 6, 5);
    d.put(light(), 9, 6, 5);
    d.fill(5, 4, 3, 6, 4, 4, light(), light(), false);
    d.fill(9, 4, 3, 10, 4, 4, light(), light(), false);
    d.put(lamp(), 5, 4, 2);
    d.put(lamp(), 5, 4, 5);
    d.put(lamp(), 10, 4, 2);
    d.put(lamp(), 10, 4, 5);
    if room_definition1.open(Dir::South) {
        water_box(d, 3, 1, 0, 4, 2, 0);
    }
    if room_definition1.open(Dir::North) {
        water_box(d, 3, 1, 7, 4, 2, 7);
    }
    if room_definition1.open(Dir::West) {
        water_box(d, 0, 1, 3, 0, 2, 4);
    }
    if room_definition.open(Dir::South) {
        water_box(d, 11, 1, 0, 12, 2, 0);
    }
    if room_definition.open(Dir::North) {
        water_box(d, 11, 1, 7, 12, 2, 7);
    }
    if room_definition.open(Dir::East) {
        water_box(d, 15, 1, 3, 15, 2, 4);
    }
    if room_definition2.open(Dir::South) {
        water_box(d, 3, 5, 0, 4, 6, 0);
    }
    if room_definition2.open(Dir::North) {
        water_box(d, 3, 5, 7, 4, 6, 7);
    }
    if room_definition2.open(Dir::West) {
        water_box(d, 0, 5, 3, 0, 6, 4);
    }
    if room_definition3.open(Dir::South) {
        water_box(d, 11, 5, 0, 12, 6, 0);
    }
    if room_definition3.open(Dir::North) {
        water_box(d, 11, 5, 7, 12, 6, 7);
    }
    if room_definition3.open(Dir::East) {
        water_box(d, 15, 5, 3, 15, 6, 4);
    }
}

fn ocean_monument_double_yroom(d: &mut Draw, s: Room) {
    if s.index() / 25 > 0 {
        default_floor(d, 0, 0, s.open(Dir::Down));
    }
    let room_definition = s.to(Dir::Up);
    if !room_definition.has(Dir::Up) {
        fill_only(d, 1, 8, 1, 6, 8, 6, gray());
    }
    d.fill(0, 4, 0, 0, 4, 7, light(), light(), false);
    d.fill(7, 4, 0, 7, 4, 7, light(), light(), false);
    d.fill(1, 4, 0, 6, 4, 0, light(), light(), false);
    d.fill(1, 4, 7, 6, 4, 7, light(), light(), false);
    d.fill(2, 4, 1, 2, 4, 2, light(), light(), false);
    d.fill(1, 4, 2, 1, 4, 2, light(), light(), false);
    d.fill(5, 4, 1, 5, 4, 2, light(), light(), false);
    d.fill(6, 4, 2, 6, 4, 2, light(), light(), false);
    d.fill(2, 4, 5, 2, 4, 6, light(), light(), false);
    d.fill(1, 4, 5, 1, 4, 5, light(), light(), false);
    d.fill(5, 4, 5, 5, 4, 6, light(), light(), false);
    d.fill(6, 4, 5, 6, 4, 5, light(), light(), false);
    let mut room_definition1 = s;
    for i in (1..=5).step_by(4) {
        let i1 = 0;
        if room_definition1.open(Dir::South) {
            d.fill(2, i, i1, 2, i + 2, i1, light(), light(), false);
            d.fill(5, i, i1, 5, i + 2, i1, light(), light(), false);
            d.fill(3, i + 2, i1, 4, i + 2, i1, light(), light(), false);
        } else {
            d.fill(0, i, i1, 7, i + 2, i1, light(), light(), false);
            d.fill(0, i + 1, i1, 7, i + 1, i1, gray(), gray(), false);
        }
        let var13 = 7;
        if room_definition1.open(Dir::North) {
            d.fill(2, i, var13, 2, i + 2, var13, light(), light(), false);
            d.fill(5, i, var13, 5, i + 2, var13, light(), light(), false);
            d.fill(3, i + 2, var13, 4, i + 2, var13, light(), light(), false);
        } else {
            d.fill(0, i, var13, 7, i + 2, var13, light(), light(), false);
            d.fill(0, i + 1, var13, 7, i + 1, var13, gray(), gray(), false);
        }
        let i2 = 0;
        if room_definition1.open(Dir::West) {
            d.fill(i2, i, 2, i2, i + 2, 2, light(), light(), false);
            d.fill(i2, i, 5, i2, i + 2, 5, light(), light(), false);
            d.fill(i2, i + 2, 3, i2, i + 2, 4, light(), light(), false);
        } else {
            d.fill(i2, i, 0, i2, i + 2, 7, light(), light(), false);
            d.fill(i2, i + 1, 0, i2, i + 1, 7, gray(), gray(), false);
        }
        let var14 = 7;
        if room_definition1.open(Dir::East) {
            d.fill(var14, i, 2, var14, i + 2, 2, light(), light(), false);
            d.fill(var14, i, 5, var14, i + 2, 5, light(), light(), false);
            d.fill(var14, i + 2, 3, var14, i + 2, 4, light(), light(), false);
        } else {
            d.fill(var14, i, 0, var14, i + 2, 7, light(), light(), false);
            d.fill(var14, i + 1, 0, var14, i + 1, 7, gray(), gray(), false);
        }
        room_definition1 = room_definition;
    }
}

fn ocean_monument_double_yzroom(d: &mut Draw, s: Room) {
    let room_definition = s.to(Dir::North);
    let room_definition1 = s;
    let room_definition2 = room_definition.to(Dir::Up);
    let room_definition3 = room_definition1.to(Dir::Up);
    if s.index() / 25 > 0 {
        default_floor(d, 0, 8, room_definition.open(Dir::Down));
        default_floor(d, 0, 0, room_definition1.open(Dir::Down));
    }
    if !room_definition3.has(Dir::Up) {
        fill_only(d, 1, 8, 1, 6, 8, 7, gray());
    }
    if !room_definition2.has(Dir::Up) {
        fill_only(d, 1, 8, 8, 6, 8, 14, gray());
    }
    for i in 1..=7 {
        let mut state = light();
        if i == 2 || i == 6 {
            state = gray();
        }
        d.fill(0, i, 0, 0, i, 15, state, state, false);
        d.fill(7, i, 0, 7, i, 15, state, state, false);
        d.fill(1, i, 0, 6, i, 0, state, state, false);
        d.fill(1, i, 15, 6, i, 15, state, state, false);
    }
    for i in 1..=7 {
        let mut state = black();
        if i == 2 || i == 6 {
            state = lamp();
        }
        d.fill(3, i, 7, 4, i, 8, state, state, false);
    }
    if room_definition1.open(Dir::South) {
        water_box(d, 3, 1, 0, 4, 2, 0);
    }
    if room_definition1.open(Dir::East) {
        water_box(d, 7, 1, 3, 7, 2, 4);
    }
    if room_definition1.open(Dir::West) {
        water_box(d, 0, 1, 3, 0, 2, 4);
    }
    if room_definition.open(Dir::North) {
        water_box(d, 3, 1, 15, 4, 2, 15);
    }
    if room_definition.open(Dir::West) {
        water_box(d, 0, 1, 11, 0, 2, 12);
    }
    if room_definition.open(Dir::East) {
        water_box(d, 7, 1, 11, 7, 2, 12);
    }
    if room_definition3.open(Dir::South) {
        water_box(d, 3, 5, 0, 4, 6, 0);
    }
    if room_definition3.open(Dir::East) {
        water_box(d, 7, 5, 3, 7, 6, 4);
        d.fill(5, 4, 2, 6, 4, 5, light(), light(), false);
        d.fill(6, 1, 2, 6, 3, 2, light(), light(), false);
        d.fill(6, 1, 5, 6, 3, 5, light(), light(), false);
    }
    if room_definition3.open(Dir::West) {
        water_box(d, 0, 5, 3, 0, 6, 4);
        d.fill(1, 4, 2, 2, 4, 5, light(), light(), false);
        d.fill(1, 1, 2, 1, 3, 2, light(), light(), false);
        d.fill(1, 1, 5, 1, 3, 5, light(), light(), false);
    }
    if room_definition2.open(Dir::North) {
        water_box(d, 3, 5, 15, 4, 6, 15);
    }
    if room_definition2.open(Dir::West) {
        water_box(d, 0, 5, 11, 0, 6, 12);
        d.fill(1, 4, 10, 2, 4, 13, light(), light(), false);
        d.fill(1, 1, 10, 1, 3, 10, light(), light(), false);
        d.fill(1, 1, 13, 1, 3, 13, light(), light(), false);
    }
    if room_definition2.open(Dir::East) {
        water_box(d, 7, 5, 11, 7, 6, 12);
        d.fill(5, 4, 10, 6, 4, 13, light(), light(), false);
        d.fill(6, 1, 10, 6, 3, 10, light(), light(), false);
        d.fill(6, 1, 13, 6, 3, 13, light(), light(), false);
    }
}

fn ocean_monument_double_zroom(d: &mut Draw, s: Room) {
    let room_definition = s.to(Dir::North);
    let room_definition1 = s;
    if s.index() / 25 > 0 {
        default_floor(d, 0, 8, room_definition.open(Dir::Down));
        default_floor(d, 0, 0, room_definition1.open(Dir::Down));
    }
    if !room_definition1.has(Dir::Up) {
        fill_only(d, 1, 4, 1, 6, 4, 7, gray());
    }
    if !room_definition.has(Dir::Up) {
        fill_only(d, 1, 4, 8, 6, 4, 14, gray());
    }
    d.fill(0, 3, 0, 0, 3, 15, light(), light(), false);
    d.fill(7, 3, 0, 7, 3, 15, light(), light(), false);
    d.fill(1, 3, 0, 7, 3, 0, light(), light(), false);
    d.fill(1, 3, 15, 6, 3, 15, light(), light(), false);
    d.fill(0, 2, 0, 0, 2, 15, gray(), gray(), false);
    d.fill(7, 2, 0, 7, 2, 15, gray(), gray(), false);
    d.fill(1, 2, 0, 7, 2, 0, gray(), gray(), false);
    d.fill(1, 2, 15, 6, 2, 15, gray(), gray(), false);
    d.fill(0, 1, 0, 0, 1, 15, light(), light(), false);
    d.fill(7, 1, 0, 7, 1, 15, light(), light(), false);
    d.fill(1, 1, 0, 7, 1, 0, light(), light(), false);
    d.fill(1, 1, 15, 6, 1, 15, light(), light(), false);
    d.fill(1, 1, 1, 1, 1, 2, light(), light(), false);
    d.fill(6, 1, 1, 6, 1, 2, light(), light(), false);
    d.fill(1, 3, 1, 1, 3, 2, light(), light(), false);
    d.fill(6, 3, 1, 6, 3, 2, light(), light(), false);
    d.fill(1, 1, 13, 1, 1, 14, light(), light(), false);
    d.fill(6, 1, 13, 6, 1, 14, light(), light(), false);
    d.fill(1, 3, 13, 1, 3, 14, light(), light(), false);
    d.fill(6, 3, 13, 6, 3, 14, light(), light(), false);
    d.fill(2, 1, 6, 2, 3, 6, light(), light(), false);
    d.fill(5, 1, 6, 5, 3, 6, light(), light(), false);
    d.fill(2, 1, 9, 2, 3, 9, light(), light(), false);
    d.fill(5, 1, 9, 5, 3, 9, light(), light(), false);
    d.fill(3, 2, 6, 4, 2, 6, light(), light(), false);
    d.fill(3, 2, 9, 4, 2, 9, light(), light(), false);
    d.fill(2, 2, 7, 2, 2, 8, light(), light(), false);
    d.fill(5, 2, 7, 5, 2, 8, light(), light(), false);
    d.put(lamp(), 2, 2, 5);
    d.put(lamp(), 5, 2, 5);
    d.put(lamp(), 2, 2, 10);
    d.put(lamp(), 5, 2, 10);
    d.put(light(), 2, 3, 5);
    d.put(light(), 5, 3, 5);
    d.put(light(), 2, 3, 10);
    d.put(light(), 5, 3, 10);
    if room_definition1.open(Dir::South) {
        water_box(d, 3, 1, 0, 4, 2, 0);
    }
    if room_definition1.open(Dir::East) {
        water_box(d, 7, 1, 3, 7, 2, 4);
    }
    if room_definition1.open(Dir::West) {
        water_box(d, 0, 1, 3, 0, 2, 4);
    }
    if room_definition.open(Dir::North) {
        water_box(d, 3, 1, 15, 4, 2, 15);
    }
    if room_definition.open(Dir::West) {
        water_box(d, 0, 1, 11, 0, 2, 12);
    }
    if room_definition.open(Dir::East) {
        water_box(d, 7, 1, 11, 7, 2, 12);
    }
}

fn ocean_monument_entry_room(d: &mut Draw, s: Room) {
    d.fill(0, 3, 0, 2, 3, 7, light(), light(), false);
    d.fill(5, 3, 0, 7, 3, 7, light(), light(), false);
    d.fill(0, 2, 0, 1, 2, 7, light(), light(), false);
    d.fill(6, 2, 0, 7, 2, 7, light(), light(), false);
    d.fill(0, 1, 0, 0, 1, 7, light(), light(), false);
    d.fill(7, 1, 0, 7, 1, 7, light(), light(), false);
    d.fill(0, 1, 7, 7, 3, 7, light(), light(), false);
    d.fill(1, 1, 0, 2, 3, 0, light(), light(), false);
    d.fill(5, 1, 0, 6, 3, 0, light(), light(), false);
    if s.open(Dir::North) {
        water_box(d, 3, 1, 7, 4, 2, 7);
    }
    if s.open(Dir::West) {
        water_box(d, 0, 1, 3, 1, 2, 4);
    }
    if s.open(Dir::East) {
        water_box(d, 6, 1, 3, 7, 2, 4);
    }
}

fn ocean_monument_penthouse(d: &mut Draw, _s: Room) {
    d.fill(2, -1, 2, 11, -1, 11, light(), light(), false);
    d.fill(0, -1, 0, 1, -1, 11, gray(), gray(), false);
    d.fill(12, -1, 0, 13, -1, 11, gray(), gray(), false);
    d.fill(2, -1, 0, 11, -1, 1, gray(), gray(), false);
    d.fill(2, -1, 12, 11, -1, 13, gray(), gray(), false);
    d.fill(0, 0, 0, 0, 0, 13, light(), light(), false);
    d.fill(13, 0, 0, 13, 0, 13, light(), light(), false);
    d.fill(1, 0, 0, 12, 0, 0, light(), light(), false);
    d.fill(1, 0, 13, 12, 0, 13, light(), light(), false);
    for i in (2..=11).step_by(3) {
        d.put(lamp(), 0, 0, i);
        d.put(lamp(), 13, 0, i);
        d.put(lamp(), i, 0, 0);
    }
    d.fill(2, 0, 3, 4, 0, 9, light(), light(), false);
    d.fill(9, 0, 3, 11, 0, 9, light(), light(), false);
    d.fill(4, 0, 9, 9, 0, 11, light(), light(), false);
    d.put(light(), 5, 0, 8);
    d.put(light(), 8, 0, 8);
    d.put(light(), 10, 0, 10);
    d.put(light(), 3, 0, 10);
    d.fill(3, 0, 3, 3, 0, 7, black(), black(), false);
    d.fill(10, 0, 3, 10, 0, 7, black(), black(), false);
    d.fill(6, 0, 10, 7, 0, 10, black(), black(), false);
    let mut i = 3;
    for _ in 0..2 {
        for i2 in (2..=8).step_by(3) {
            d.fill(i, 0, i2, i, 2, i2, light(), light(), false);
        }
        i = 10;
    }
    d.fill(5, 0, 10, 5, 2, 10, light(), light(), false);
    d.fill(8, 0, 10, 8, 2, 10, light(), light(), false);
    d.fill(6, -1, 7, 7, -1, 8, black(), black(), false);
    water_box(d, 6, -1, 3, 7, -1, 4);
    elder(d, 6, 1, 6);
}

fn ocean_monument_simple_room(d: &mut Draw, s: Room) {
    if s.index() / 25 > 0 {
        default_floor(d, 0, 0, s.open(Dir::Down));
    }
    if !s.has(Dir::Up) {
        fill_only(d, 1, 4, 1, 6, 4, 6, gray());
    }
    let flag = s.design != 0
        && d.r().next_bool()
        && !s.open(Dir::Down)
        && !s.open(Dir::Up)
        && s.count_openings() > 1;
    if s.design == 0 {
        d.fill(0, 1, 0, 2, 1, 2, light(), light(), false);
        d.fill(0, 3, 0, 2, 3, 2, light(), light(), false);
        d.fill(0, 2, 0, 0, 2, 2, gray(), gray(), false);
        d.fill(1, 2, 0, 2, 2, 0, gray(), gray(), false);
        d.put(lamp(), 1, 2, 1);
        d.fill(5, 1, 0, 7, 1, 2, light(), light(), false);
        d.fill(5, 3, 0, 7, 3, 2, light(), light(), false);
        d.fill(7, 2, 0, 7, 2, 2, gray(), gray(), false);
        d.fill(5, 2, 0, 6, 2, 0, gray(), gray(), false);
        d.put(lamp(), 6, 2, 1);
        d.fill(0, 1, 5, 2, 1, 7, light(), light(), false);
        d.fill(0, 3, 5, 2, 3, 7, light(), light(), false);
        d.fill(0, 2, 5, 0, 2, 7, gray(), gray(), false);
        d.fill(1, 2, 7, 2, 2, 7, gray(), gray(), false);
        d.put(lamp(), 1, 2, 6);
        d.fill(5, 1, 5, 7, 1, 7, light(), light(), false);
        d.fill(5, 3, 5, 7, 3, 7, light(), light(), false);
        d.fill(7, 2, 5, 7, 2, 7, gray(), gray(), false);
        d.fill(5, 2, 7, 6, 2, 7, gray(), gray(), false);
        d.put(lamp(), 6, 2, 6);
        if s.open(Dir::South) {
            d.fill(3, 3, 0, 4, 3, 0, light(), light(), false);
        } else {
            d.fill(3, 3, 0, 4, 3, 1, light(), light(), false);
            d.fill(3, 2, 0, 4, 2, 0, gray(), gray(), false);
            d.fill(3, 1, 0, 4, 1, 1, light(), light(), false);
        }
        if s.open(Dir::North) {
            d.fill(3, 3, 7, 4, 3, 7, light(), light(), false);
        } else {
            d.fill(3, 3, 6, 4, 3, 7, light(), light(), false);
            d.fill(3, 2, 7, 4, 2, 7, gray(), gray(), false);
            d.fill(3, 1, 6, 4, 1, 7, light(), light(), false);
        }
        if s.open(Dir::West) {
            d.fill(0, 3, 3, 0, 3, 4, light(), light(), false);
        } else {
            d.fill(0, 3, 3, 1, 3, 4, light(), light(), false);
            d.fill(0, 2, 3, 0, 2, 4, gray(), gray(), false);
            d.fill(0, 1, 3, 1, 1, 4, light(), light(), false);
        }
        if s.open(Dir::East) {
            d.fill(7, 3, 3, 7, 3, 4, light(), light(), false);
        } else {
            d.fill(6, 3, 3, 7, 3, 4, light(), light(), false);
            d.fill(7, 2, 3, 7, 2, 4, gray(), gray(), false);
            d.fill(6, 1, 3, 7, 1, 4, light(), light(), false);
        }
    } else if s.design == 1 {
        d.fill(2, 1, 2, 2, 3, 2, light(), light(), false);
        d.fill(2, 1, 5, 2, 3, 5, light(), light(), false);
        d.fill(5, 1, 5, 5, 3, 5, light(), light(), false);
        d.fill(5, 1, 2, 5, 3, 2, light(), light(), false);
        d.put(lamp(), 2, 2, 2);
        d.put(lamp(), 2, 2, 5);
        d.put(lamp(), 5, 2, 5);
        d.put(lamp(), 5, 2, 2);
        d.fill(0, 1, 0, 1, 3, 0, light(), light(), false);
        d.fill(0, 1, 1, 0, 3, 1, light(), light(), false);
        d.fill(0, 1, 7, 1, 3, 7, light(), light(), false);
        d.fill(0, 1, 6, 0, 3, 6, light(), light(), false);
        d.fill(6, 1, 7, 7, 3, 7, light(), light(), false);
        d.fill(7, 1, 6, 7, 3, 6, light(), light(), false);
        d.fill(6, 1, 0, 7, 3, 0, light(), light(), false);
        d.fill(7, 1, 1, 7, 3, 1, light(), light(), false);
        d.put(gray(), 1, 2, 0);
        d.put(gray(), 0, 2, 1);
        d.put(gray(), 1, 2, 7);
        d.put(gray(), 0, 2, 6);
        d.put(gray(), 6, 2, 7);
        d.put(gray(), 7, 2, 6);
        d.put(gray(), 6, 2, 0);
        d.put(gray(), 7, 2, 1);
        if !s.open(Dir::South) {
            d.fill(1, 3, 0, 6, 3, 0, light(), light(), false);
            d.fill(1, 2, 0, 6, 2, 0, gray(), gray(), false);
            d.fill(1, 1, 0, 6, 1, 0, light(), light(), false);
        }
        if !s.open(Dir::North) {
            d.fill(1, 3, 7, 6, 3, 7, light(), light(), false);
            d.fill(1, 2, 7, 6, 2, 7, gray(), gray(), false);
            d.fill(1, 1, 7, 6, 1, 7, light(), light(), false);
        }
        if !s.open(Dir::West) {
            d.fill(0, 3, 1, 0, 3, 6, light(), light(), false);
            d.fill(0, 2, 1, 0, 2, 6, gray(), gray(), false);
            d.fill(0, 1, 1, 0, 1, 6, light(), light(), false);
        }
        if !s.open(Dir::East) {
            d.fill(7, 3, 1, 7, 3, 6, light(), light(), false);
            d.fill(7, 2, 1, 7, 2, 6, gray(), gray(), false);
            d.fill(7, 1, 1, 7, 1, 6, light(), light(), false);
        }
    } else if s.design == 2 {
        d.fill(0, 1, 0, 0, 1, 7, light(), light(), false);
        d.fill(7, 1, 0, 7, 1, 7, light(), light(), false);
        d.fill(1, 1, 0, 6, 1, 0, light(), light(), false);
        d.fill(1, 1, 7, 6, 1, 7, light(), light(), false);
        d.fill(0, 2, 0, 0, 2, 7, black(), black(), false);
        d.fill(7, 2, 0, 7, 2, 7, black(), black(), false);
        d.fill(1, 2, 0, 6, 2, 0, black(), black(), false);
        d.fill(1, 2, 7, 6, 2, 7, black(), black(), false);
        d.fill(0, 3, 0, 0, 3, 7, light(), light(), false);
        d.fill(7, 3, 0, 7, 3, 7, light(), light(), false);
        d.fill(1, 3, 0, 6, 3, 0, light(), light(), false);
        d.fill(1, 3, 7, 6, 3, 7, light(), light(), false);
        d.fill(0, 1, 3, 0, 2, 4, black(), black(), false);
        d.fill(7, 1, 3, 7, 2, 4, black(), black(), false);
        d.fill(3, 1, 0, 4, 2, 0, black(), black(), false);
        d.fill(3, 1, 7, 4, 2, 7, black(), black(), false);
        if s.open(Dir::South) {
            water_box(d, 3, 1, 0, 4, 2, 0);
        }
        if s.open(Dir::North) {
            water_box(d, 3, 1, 7, 4, 2, 7);
        }
        if s.open(Dir::West) {
            water_box(d, 0, 1, 3, 0, 2, 4);
        }
        if s.open(Dir::East) {
            water_box(d, 7, 1, 3, 7, 2, 4);
        }
    }
    if flag {
        d.fill(3, 1, 3, 4, 1, 4, light(), light(), false);
        d.fill(3, 2, 3, 4, 2, 4, gray(), gray(), false);
        d.fill(3, 3, 3, 4, 3, 4, light(), light(), false);
    }
}

fn ocean_monument_simple_top_room(d: &mut Draw, s: Room) {
    if s.index() / 25 > 0 {
        default_floor(d, 0, 0, s.open(Dir::Down));
    }
    if !s.has(Dir::Up) {
        fill_only(d, 1, 4, 1, 6, 4, 6, gray());
    }
    for i in 1..=6 {
        for i1 in 1..=6 {
            if d.r().next_int(3) != 0 {
                let i2 = 2 + (d.r().next_int(4) != 0) as i32;
                let state = st("wet_sponge");
                d.fill(i, i2, i1, i, 3, i1, state, state, false);
            }
        }
    }
    d.fill(0, 1, 0, 0, 1, 7, light(), light(), false);
    d.fill(7, 1, 0, 7, 1, 7, light(), light(), false);
    d.fill(1, 1, 0, 6, 1, 0, light(), light(), false);
    d.fill(1, 1, 7, 6, 1, 7, light(), light(), false);
    d.fill(0, 2, 0, 0, 2, 7, black(), black(), false);
    d.fill(7, 2, 0, 7, 2, 7, black(), black(), false);
    d.fill(1, 2, 0, 6, 2, 0, black(), black(), false);
    d.fill(1, 2, 7, 6, 2, 7, black(), black(), false);
    d.fill(0, 3, 0, 0, 3, 7, light(), light(), false);
    d.fill(7, 3, 0, 7, 3, 7, light(), light(), false);
    d.fill(1, 3, 0, 6, 3, 0, light(), light(), false);
    d.fill(1, 3, 7, 6, 3, 7, light(), light(), false);
    d.fill(0, 1, 3, 0, 2, 4, black(), black(), false);
    d.fill(7, 1, 3, 7, 2, 4, black(), black(), false);
    d.fill(3, 1, 0, 4, 2, 0, black(), black(), false);
    d.fill(3, 1, 7, 4, 2, 7, black(), black(), false);
    if s.open(Dir::South) {
        water_box(d, 3, 1, 0, 4, 2, 0);
    }
}

fn ocean_monument_wing_room(d: &mut Draw, s: Room) {
    if s.design == 0 {
        for i in 0..4 {
            d.fill(
                10 - i,
                3 - i,
                20 - i,
                12 + i,
                3 - i,
                20,
                light(),
                light(),
                false,
            );
        }
        d.fill(7, 0, 6, 15, 0, 16, light(), light(), false);
        d.fill(6, 0, 6, 6, 3, 20, light(), light(), false);
        d.fill(16, 0, 6, 16, 3, 20, light(), light(), false);
        d.fill(7, 1, 7, 7, 1, 20, light(), light(), false);
        d.fill(15, 1, 7, 15, 1, 20, light(), light(), false);
        d.fill(7, 1, 6, 9, 3, 6, light(), light(), false);
        d.fill(13, 1, 6, 15, 3, 6, light(), light(), false);
        d.fill(8, 1, 7, 9, 1, 7, light(), light(), false);
        d.fill(13, 1, 7, 14, 1, 7, light(), light(), false);
        d.fill(9, 0, 5, 13, 0, 5, light(), light(), false);
        d.fill(10, 0, 7, 12, 0, 7, black(), black(), false);
        d.fill(8, 0, 10, 8, 0, 12, black(), black(), false);
        d.fill(14, 0, 10, 14, 0, 12, black(), black(), false);
        for i in (7..=18).rev().step_by(3) {
            d.put(lamp(), 6, 3, i);
            d.put(lamp(), 16, 3, i);
        }
        d.put(lamp(), 10, 0, 10);
        d.put(lamp(), 12, 0, 10);
        d.put(lamp(), 10, 0, 12);
        d.put(lamp(), 12, 0, 12);
        d.put(lamp(), 8, 3, 6);
        d.put(lamp(), 14, 3, 6);
        d.put(light(), 4, 2, 4);
        d.put(lamp(), 4, 1, 4);
        d.put(light(), 4, 0, 4);
        d.put(light(), 18, 2, 4);
        d.put(lamp(), 18, 1, 4);
        d.put(light(), 18, 0, 4);
        d.put(light(), 4, 2, 18);
        d.put(lamp(), 4, 1, 18);
        d.put(light(), 4, 0, 18);
        d.put(light(), 18, 2, 18);
        d.put(lamp(), 18, 1, 18);
        d.put(light(), 18, 0, 18);
        d.put(light(), 9, 7, 20);
        d.put(light(), 13, 7, 20);
        d.fill(6, 0, 21, 7, 4, 21, light(), light(), false);
        d.fill(15, 0, 21, 16, 4, 21, light(), light(), false);
        elder(d, 11, 2, 16);
    } else if s.design == 1 {
        d.fill(9, 3, 18, 13, 3, 20, light(), light(), false);
        d.fill(9, 0, 18, 9, 2, 18, light(), light(), false);
        d.fill(13, 0, 18, 13, 2, 18, light(), light(), false);
        let mut i = 9;
        for _ in 0..2 {
            d.put(light(), i, 6, 20);
            d.put(lamp(), i, 5, 20);
            d.put(light(), i, 4, 20);
            i = 13;
        }
        d.fill(7, 3, 7, 15, 3, 14, light(), light(), false);
        let mut var14 = 10;
        for _ in 0..2 {
            d.fill(var14, 0, 10, var14, 6, 10, light(), light(), false);
            d.fill(var14, 0, 12, var14, 6, 12, light(), light(), false);
            d.put(lamp(), var14, 0, 10);
            d.put(lamp(), var14, 0, 12);
            d.put(lamp(), var14, 4, 10);
            d.put(lamp(), var14, 4, 12);
            var14 = 12;
        }
        let mut var16 = 8;
        for _ in 0..2 {
            d.fill(var16, 0, 7, var16, 2, 7, light(), light(), false);
            d.fill(var16, 0, 14, var16, 2, 14, light(), light(), false);
            var16 = 14;
        }
        d.fill(8, 3, 8, 8, 3, 13, black(), black(), false);
        d.fill(14, 3, 8, 14, 3, 13, black(), black(), false);
        elder(d, 11, 5, 13);
    }
}

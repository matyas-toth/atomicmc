//! Mineshafts (`MineshaftPieces`).

use super::super::level::{HeightmapKind, Rand, off, up};
use super::super::random::RandomSource;
use super::super::template::BoundingBox;
use super::maze::{below_sea_level, collision};
use super::piece::{Draw, With, replaceable, st};
use super::{Body, Ctx, Piece, Placing, Shape, Stub};
use crate::vredstone::{Dir, bname, face_sturdy, rel};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;

pub struct Mineshaft {
    pub mesa: bool,
}

#[derive(Clone)]
enum Part {
    /// Entrance boxes of the corridors leaving the room.
    Room(Vec<BoundingBox>),
    Corridor {
        rails: bool,
        spider: bool,
        sections: i32,
    },
    Crossing {
        tall: bool,
    },
    Stairs,
}

#[derive(Clone)]
struct Shaft {
    mesa: bool,
    part: Part,
    bb: BoundingBox,
    facing: Dir,
    depth: i32,
}

struct Builder {
    mesa: bool,
    parts: Vec<Shaft>,
}

type At = (i32, i32, i32);

fn boxed((x, y, z): At, a: [i32; 6]) -> BoundingBox {
    BoundingBox::new(a[0], a[1], a[2], a[3], a[4], a[5]).moved(x, y, z)
}

impl Builder {
    fn free(&self, b: &BoundingBox) -> bool {
        collision(self.parts.iter().map(|p| &p.bb), b).is_none()
    }

    /// `createRandomShaftPiece`.
    fn create(&self, r: Rand, at: At, d: Dir, depth: i32) -> Option<Shaft> {
        let n = r.next_int(100);
        let (part, bb) = if n >= 80 {
            // findCrossing
            let h = if r.next_int(4) == 0 { 6 } else { 2 };
            let bb = boxed(
                at,
                match d {
                    Dir::South => [-1, 0, 0, 3, h, 4],
                    Dir::West => [-4, 0, -1, 0, h, 3],
                    Dir::East => [0, 0, -1, 4, h, 3],
                    _ => [-1, 0, -4, 3, h, 0],
                },
            );
            if !self.free(&bb) {
                return None;
            }
            (
                Part::Crossing {
                    tall: bb.span()[1] > 3,
                },
                bb,
            )
        } else if n >= 70 {
            // findStairs
            let bb = boxed(
                at,
                match d {
                    Dir::South => [0, -5, 0, 2, 2, 8],
                    Dir::West => [-8, -5, 0, 0, 2, 2],
                    Dir::East => [0, -5, 0, 8, 2, 2],
                    _ => [0, -5, -8, 2, 2, 0],
                },
            );
            if !self.free(&bb) {
                return None;
            }
            (Part::Stairs, bb)
        } else {
            // findCorridorSize
            let bb = (1..=r.next_int(3) + 2).rev().find_map(|i| {
                let l = i * 5;
                let bb = boxed(
                    at,
                    match d {
                        Dir::South => [0, 0, 0, 2, 2, l - 1],
                        Dir::West => [-(l - 1), 0, 0, 0, 2, 2],
                        Dir::East => [0, 0, 0, l - 1, 2, 2],
                        _ => [0, 0, -(l - 1), 2, 2, 0],
                    },
                );
                self.free(&bb).then_some(bb)
            })?;
            let rails = r.next_int(3) == 0;
            let spider = !rails && r.next_int(23) == 0;
            let s = bb.span();
            (
                Part::Corridor {
                    rails,
                    spider,
                    sections: if d.axis() == 2 { s[2] } else { s[0] } / 5,
                },
                bb,
            )
        };
        Some(Shaft {
            mesa: self.mesa,
            part,
            bb,
            facing: d,
            depth,
        })
    }

    /// `generateAndAddPiece`; returns the box of the new piece.
    fn add(&mut self, r: Rand, at: At, d: Dir, depth: i32) -> Option<BoundingBox> {
        let start = &self.parts[0].bb;
        if depth > 8 || (at.0 - start.min.x).abs() > 80 || (at.2 - start.min.z).abs() > 80 {
            return None;
        }
        let p = self.create(r, at, d, depth + 1)?;
        let bb = p.bb;
        self.parts.push(p);
        self.children(r, self.parts.len() - 1);
        Some(bb)
    }

    /// `addChildren`.
    fn children(&mut self, r: Rand, i: usize) {
        let Shaft {
            part,
            bb,
            facing,
            depth,
            ..
        } = self.parts[i].clone();
        let (a, b) = (bb.min, bb.max);
        match part {
            Part::Room(_) => {
                let s = bb.span();
                let h = (s[1] - 4).max(1);
                let mut boxes = Vec::new();
                for (d, len) in [
                    (Dir::North, s[0]),
                    (Dir::South, s[0]),
                    (Dir::West, s[2]),
                    (Dir::East, s[2]),
                ] {
                    let mut n = 0;
                    while n < len {
                        n += r.next_int(len);
                        if n + 3 > len {
                            break;
                        }
                        let y = a.y + r.next_int(h) + 1;
                        let at = match d {
                            Dir::North => (a.x + n, y, a.z - 1),
                            Dir::South => (a.x + n, y, b.z + 1),
                            Dir::West => (a.x - 1, y, a.z + n),
                            _ => (b.x + 1, y, a.z + n),
                        };
                        if let Some(c) = self.add(r, at, d, depth) {
                            let mut e = c;
                            match d {
                                Dir::North => (e.min.z, e.max.z) = (a.z, a.z + 1),
                                Dir::South => (e.min.z, e.max.z) = (b.z - 1, b.z),
                                Dir::West => (e.min.x, e.max.x) = (a.x, a.x + 1),
                                _ => (e.min.x, e.max.x) = (b.x - 1, b.x),
                            }
                            boxes.push(e);
                        }
                        n += 4;
                    }
                }
                self.parts[i].part = Part::Room(boxes);
            }
            Part::Corridor { .. } => {
                let n = r.next_int(4);
                let y = a.y - 1 + r.next_int(3);
                let (at, d) = match (facing, n) {
                    (Dir::South, 0 | 1) => ((a.x, y, b.z + 1), facing),
                    (Dir::South, 2) => ((a.x - 1, y, b.z - 3), Dir::West),
                    (Dir::South, _) => ((b.x + 1, y, b.z - 3), Dir::East),
                    (Dir::West, 0 | 1) => ((a.x - 1, y, a.z), facing),
                    (Dir::West, 2) => ((a.x, y, a.z - 1), Dir::North),
                    (Dir::West, _) => ((a.x, y, b.z + 1), Dir::South),
                    (Dir::East, 0 | 1) => ((b.x + 1, y, a.z), facing),
                    (Dir::East, 2) => ((b.x - 3, y, a.z - 1), Dir::North),
                    (Dir::East, _) => ((b.x - 3, y, b.z + 1), Dir::South),
                    (_, 0 | 1) => ((a.x, y, a.z - 1), facing),
                    (_, 2) => ((a.x - 1, y, a.z), Dir::West),
                    _ => ((b.x + 1, y, a.z), Dir::East),
                };
                self.add(r, at, d, depth);
                if depth < 8 {
                    let along_x = facing.axis() == 0;
                    let (mut i, end) = if along_x {
                        (a.x + 3, b.x)
                    } else {
                        (a.z + 3, b.z)
                    };
                    while i + 3 <= end {
                        let n = r.next_int(5);
                        if along_x {
                            if n == 0 {
                                self.add(r, (i, a.y, a.z - 1), Dir::North, depth + 1);
                            } else if n == 1 {
                                self.add(r, (i, a.y, b.z + 1), Dir::South, depth + 1);
                            }
                        } else if n == 0 {
                            self.add(r, (a.x - 1, a.y, i), Dir::West, depth + 1);
                        } else if n == 1 {
                            self.add(r, (b.x + 1, a.y, i), Dir::East, depth + 1);
                        }
                        i += 5;
                    }
                }
            }
            Part::Crossing { tall } => {
                let exit = |d: Dir, y: i32| match d {
                    Dir::North => (a.x + 1, y, a.z - 1),
                    Dir::South => (a.x + 1, y, b.z + 1),
                    Dir::West => (a.x - 1, y, a.z + 1),
                    _ => (b.x + 1, y, a.z + 1),
                };
                let ways = match facing {
                    Dir::South => [Dir::South, Dir::West, Dir::East],
                    Dir::West => [Dir::North, Dir::South, Dir::West],
                    Dir::East => [Dir::North, Dir::South, Dir::East],
                    _ => [Dir::North, Dir::West, Dir::East],
                };
                for d in ways {
                    self.add(r, exit(d, a.y), d, depth);
                }
                if tall {
                    for d in [Dir::North, Dir::West, Dir::East, Dir::South] {
                        if r.next_bool() {
                            self.add(r, exit(d, a.y + 4), d, depth);
                        }
                    }
                }
            }
            Part::Stairs => {
                let at = match facing {
                    Dir::South => (a.x, a.y, b.z + 1),
                    Dir::West => (a.x - 1, a.y, a.z),
                    Dir::East => (b.x + 1, a.y, a.z),
                    _ => (a.x, a.y, a.z - 1),
                };
                self.add(r, at, facing, depth);
            }
        }
    }
}

impl Shape for Mineshaft {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        c.r.next_f64();
        let (x, z) = (c.cx * 16 + 2, c.cz * 16 + 2);
        let (dx, h, dz) = (c.r.next_int(6), c.r.next_int(6), c.r.next_int(6));
        let room = Shaft {
            mesa: self.mesa,
            part: Part::Room(Vec::new()),
            bb: BoundingBox::new(x, 50, z, x + 7 + dx, 54 + h, z + 7 + dz),
            facing: Dir::North,
            depth: 0,
        };
        let mut b = Builder {
            mesa: self.mesa,
            parts: vec![room],
        };
        b.children(&mut c.r, 0);
        let all = BoundingBox::union(b.parts.iter().map(|p| &p.bb)).unwrap();
        let dy = if self.mesa {
            let m = all.center();
            let sea = c.sea_level();
            let h = c.first_free(m.x, m.z, HeightmapKind::WorldSurfaceWg);
            let y = if h <= sea {
                sea
            } else {
                c.r.next_between(sea, h)
            };
            y - m.y
        } else {
            below_sea_level(&all, c, 10)
        };
        let at = BlockPos::new(c.cx * 16 + 8, 50 + dy, c.cz * 16);
        let build = move |_: &mut Ctx| {
            b.parts
                .into_iter()
                .map(|mut p| {
                    p.bb = p.bb.moved(0, dy, 0);
                    if let Part::Room(e) = &mut p.part {
                        e.iter_mut().for_each(|e| *e = e.moved(0, dy, 0));
                    }
                    Piece {
                        bb: p.bb,
                        body: Box::new(p) as Box<dyn Body>,
                    }
                })
                .collect()
        };
        Some((at, Box::new(build)))
    }
}

impl Shaft {
    fn wood(&self) -> u16 {
        st(if self.mesa { "dark_oak_log" } else { "oak_log" })
    }
    fn planks(&self) -> u16 {
        st(if self.mesa {
            "dark_oak_planks"
        } else {
            "oak_planks"
        })
    }
    fn fence(&self) -> u16 {
        st(if self.mesa {
            "dark_oak_fence"
        } else {
            "oak_fence"
        })
    }
}

/// `isInInvalidLocation`.
fn invalid(d: &mut Draw) -> bool {
    let (b, o) = (d.bb, d.p.area);
    let lo = BlockPos::new(
        (b.min.x - 1).max(o.min.x),
        (b.min.y - 1).max(o.min.y),
        (b.min.z - 1).max(o.min.z),
    );
    let hi = BlockPos::new(
        (b.max.x + 1).min(o.max.x),
        (b.max.y + 1).min(o.max.y),
        (b.max.z + 1).min(o.max.z),
    );
    let c = BlockPos::new((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, (lo.z + hi.z) / 2);
    if super::super::biome::biome_name(d.p.l.biome(c)) == "deep_dark" {
        return true;
    }
    let wet = |x: i32, y: i32, z: i32| {
        matches!(
            bname(d.p.l.get_block(BlockPos::new(x, y, z))),
            "water" | "lava"
        )
    };
    (lo.x..=hi.x).any(|x| (lo.z..=hi.z).any(|z| wet(x, lo.y, z) || wet(x, hi.y, z)))
        || (lo.x..=hi.x).any(|x| (lo.y..=hi.y).any(|y| wet(x, y, lo.z) || wet(x, y, hi.z)))
        || (lo.z..=hi.z).any(|z| (lo.y..=hi.y).any(|y| wet(lo.x, y, z) || wet(hi.x, y, z)))
}

/// `setPlanksBlock`.
fn planks_at(d: &mut Draw, s: u16, x: i32, y: i32, z: i32) {
    if d.interior(x, y, z) {
        let q = d.pos(x, y, z);
        if !face_sturdy(d.p.l.get_block(q), Dir::Up) {
            d.p.l.set_block(q, s, 2);
        }
    }
}

/// `maybePlaceCobWeb`.
fn cobweb(d: &mut Draw, chance: f32, x: i32, y: i32, z: i32) {
    if d.interior(x, y, z) && d.r().next_f32() < chance {
        let q = d.pos(x, y, z);
        let n = Dir::ALL
            .iter()
            .filter(|f| {
                let n = rel(q, **f);
                d.inside(n) && face_sturdy(d.p.l.get_block(n), f.opposite())
            })
            .count();
        if n >= 2 {
            d.put(st("cobweb"), x, y, z);
        }
    }
}

impl Body for Shaft {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let oriented = matches!(self.part, Part::Corridor { .. } | Part::Stairs);
        let mut draw = Draw::new(p, *bb, oriented.then_some(self.facing));
        let d = &mut draw;
        d.can_replace = |s| {
            !matches!(
                bname(s),
                "oak_planks"
                    | "oak_log"
                    | "oak_fence"
                    | "dark_oak_planks"
                    | "dark_oak_log"
                    | "dark_oak_fence"
                    | "chain"
            )
        };
        if invalid(d) {
            return;
        }
        let air = st("cave_air");
        let (a, b) = (bb.min, bb.max);
        match &self.part {
            Part::Room(entrances) => {
                d.fill(
                    a.x,
                    a.y + 1,
                    a.z,
                    b.x,
                    (a.y + 3).min(b.y),
                    b.z,
                    air,
                    air,
                    false,
                );
                for e in entrances {
                    d.fill(
                        e.min.x,
                        e.max.y - 2,
                        e.min.z,
                        e.max.x,
                        e.max.y,
                        e.max.z,
                        air,
                        air,
                        false,
                    );
                }
                d.half_sphere(a.x, a.y + 4, a.z, b.x, b.y, b.z, air, false);
            }
            Part::Crossing { tall } => {
                if *tall {
                    d.fill(a.x + 1, a.y, a.z, b.x - 1, a.y + 2, b.z, air, air, false);
                    d.fill(a.x, a.y, a.z + 1, b.x, a.y + 2, b.z - 1, air, air, false);
                    d.fill(a.x + 1, b.y - 2, a.z, b.x - 1, b.y, b.z, air, air, false);
                    d.fill(a.x, b.y - 2, a.z + 1, b.x, b.y, b.z - 1, air, air, false);
                    d.fill(
                        a.x + 1,
                        a.y + 3,
                        a.z + 1,
                        b.x - 1,
                        a.y + 3,
                        b.z - 1,
                        air,
                        air,
                        false,
                    );
                } else {
                    d.fill(a.x + 1, a.y, a.z, b.x - 1, b.y, b.z, air, air, false);
                    d.fill(a.x, a.y, a.z + 1, b.x, b.y, b.z - 1, air, air, false);
                }
                let planks = self.planks();
                for (x, z) in [
                    (a.x + 1, a.z + 1),
                    (a.x + 1, b.z - 1),
                    (b.x - 1, a.z + 1),
                    (b.x - 1, b.z - 1),
                ] {
                    // placeSupportPillar
                    if !d.get(x, b.y + 1, z).air() {
                        d.fill(x, a.y, z, x, b.y, z, planks, air, false);
                    }
                }
                for x in a.x..=b.x {
                    for z in a.z..=b.z {
                        planks_at(d, planks, x, a.y - 1, z);
                    }
                }
            }
            Part::Stairs => {
                d.fill(0, 5, 0, 2, 7, 1, air, air, false);
                d.fill(0, 0, 7, 2, 2, 8, air, air, false);
                for i in 0..5 {
                    d.fill(
                        0,
                        5 - i - (i < 4) as i32,
                        2 + i,
                        2,
                        7 - i,
                        2 + i,
                        air,
                        air,
                        false,
                    );
                }
            }
            Part::Corridor {
                rails,
                spider,
                sections,
            } => self.corridor(d, *rails, *spider, *sections),
        }
    }
}

impl Shaft {
    fn corridor(&self, d: &mut Draw, rails: bool, spider: bool, sections: i32) {
        let air = st("cave_air");
        let end = sections * 5 - 1;
        d.fill(0, 0, 0, 2, 1, end, air, air, false);
        d.maybe_box(0.8, 0, 2, 0, 2, 2, end, air, air, false, false);
        if spider {
            d.maybe_box(0.6, 0, 0, 0, 2, 1, end, st("cobweb"), air, false, true);
        }
        let mut spawner = false;
        for i in 0..sections {
            let z = 2 + i * 5;
            self.support(d, z);
            for (chance, dz) in [(0.1, -1), (0.1, 1), (0.05, -2), (0.05, 2)] {
                cobweb(d, chance, 0, 2, z + dz);
                cobweb(d, chance, 2, 2, z + dz);
            }
            if d.r().next_int(100) == 0 {
                self.chest(d, 2, 0, z - 1);
            }
            if d.r().next_int(100) == 0 {
                self.chest(d, 0, 0, z + 1);
            }
            if spider && !spawner {
                let k = z - 1 + d.r().next_int(3);
                let q = d.pos(1, 0, k);
                if d.inside(q) && d.interior(1, 0, k) {
                    spawner = true;
                    // The original keeps one spawner per corridor in whichever chunk decorates
                    // first; here the chunk holding the start of the corridor owns it.
                    let first = d.pos(1, 0, 2);
                    if (first.x >> 4, first.z >> 4) == (q.x >> 4, q.z >> 4) {
                        d.spawner(1, 0, k, "cave_spider");
                    }
                }
            }
        }
        let planks = self.planks();
        for x in 0..=2 {
            for z in 0..=end {
                planks_at(d, planks, x, -1, z);
            }
        }
        self.double_support(d, 2);
        if sections > 1 {
            self.double_support(d, end - 2);
        }
        if rails {
            let rail = st("rail").with("shape", "north_south");
            for z in 0..=end {
                let s = d.get(1, -1, z);
                if !s.air() && state_bits::solid_render(s) {
                    let chance = if d.interior(1, 0, z) { 0.7 } else { 0.9 };
                    d.maybe(chance, 1, 0, z, rail);
                }
            }
        }
    }

    /// `createChest`: a chest minecart on a rail.
    fn chest(&self, d: &mut Draw, x: i32, y: i32, z: i32) {
        let q = d.pos(x, y, z);
        if !d.inside(q) || !d.p.l.get_block(q).air() || d.p.l.get_block(up(q, -1)).air() {
            return;
        }
        let shape = if d.r().next_bool() {
            "north_south"
        } else {
            "east_west"
        };
        d.put(st("rail").with("shape", shape), x, y, z);
        let seed = d.r().next_i64();
        d.p.l.add_entity(
            "minecraft:chest_minecart",
            [q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5],
            format!("{{LootTable:\"minecraft:chests/abandoned_mineshaft\",LootTableSeed:{seed}L}}"),
        );
    }

    /// `placeSupport(0, 0, z, 2, 2)`.
    fn support(&self, d: &mut Draw, z: i32) {
        if (0..=2).any(|x| d.get(x, 3, z).air()) {
            return;
        }
        let (planks, fence, air) = (self.planks(), self.fence(), st("cave_air"));
        d.fill(0, 0, z, 0, 1, z, fence.with("west", "true"), air, false);
        d.fill(2, 0, z, 2, 1, z, fence.with("east", "true"), air, false);
        if d.r().next_int(4) == 0 {
            d.fill(0, 2, z, 0, 2, z, planks, air, false);
            d.fill(2, 2, z, 2, 2, z, planks, air, false);
        } else {
            d.fill(0, 2, z, 2, 2, z, planks, air, false);
            d.maybe(0.05, 1, 2, z - 1, st("wall_torch").with("facing", "south"));
            d.maybe(0.05, 1, 2, z + 1, st("wall_torch").with("facing", "north"));
        }
    }

    /// `placeDoubleLowerOrUpperSupport(0, -1, z)`.
    fn double_support(&self, d: &mut Draw, z: i32) {
        let planks = self.planks();
        for x in [0, 2] {
            if d.get(x, -1, z) == planks {
                self.pillar_or_chain(d, x, -1, z);
            }
        }
    }

    /// `fillPillarDownOrChainUp`.
    fn pillar_or_chain(&self, d: &mut Draw, x: i32, y: i32, z: i32) {
        let q = d.pos(x, y, z);
        if !d.inside(q) {
            return;
        }
        let l = &mut *d.p.l;
        let (mut down, mut chain) = (true, true);
        let mut i = 1;
        while down || chain {
            if down {
                let p = off(q, 0, -i, 0);
                let s = l.get_block(p);
                let open = replaceable(s) && !s.is("lava");
                if !open && face_sturdy(s, Dir::Up) {
                    for y in q.y - i + 1..q.y {
                        l.set_block(BlockPos::new(q.x, y, q.z), self.wood(), 2);
                    }
                    return;
                }
                down = i <= 20 && open && p.y > l.min_y() + 1;
            }
            if chain {
                let p = off(q, 0, i, 0);
                let s = l.get_block(p);
                let open = replaceable(s);
                // canHangChainBelow
                if !open
                    && crate::behavior::center(s, Dir::Down)
                    && !atomic_data::is_instance(s, atomic_data::BlockClass::FallingBlock)
                {
                    l.set_block(up(q, 1), self.fence(), 2);
                    for y in q.y + 2..q.y + i {
                        l.set_block(BlockPos::new(q.x, y, q.z), st("chain"), 2);
                    }
                    return;
                }
                chain = i <= 50 && open && p.y < l.max_y();
            }
            i += 1;
        }
    }
}

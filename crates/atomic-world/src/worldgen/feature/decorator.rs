//! `TreeDecorator`s.

use super::super::data::{f32_of, i32_of, strip};
use super::super::level::{HeightmapKind, PosSet, Rand, WorldGenLevel, between, off, shuffle, up};
use super::config::StateP;
use super::tree::{is_dirt, is_log};
use super::{Registry, st};
use crate::blocks;
use crate::vredstone::{Dir, bname, rel, set, setb, seti};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashSet;
use serde_json::Value;

pub enum Decorator {
    Beehive(f32),
    Cocoa(f32),
    TrunkVine,
    LeaveVine(f32),
    AlterGround(StateP),
    AttachedToLeaves {
        chance: f32,
        xz: i32,
        y: i32,
        state: StateP,
        empty: i32,
        dirs: Vec<Dir>,
    },
    AttachedToLogs {
        chance: f32,
        state: StateP,
        dirs: Vec<Dir>,
    },
    PlaceOnGround {
        tries: i32,
        radius: i32,
        height: i32,
        state: StateP,
    },
    CreakingHeart(f32),
    PaleMoss {
        leaves: f32,
        trunk: f32,
        ground: f32,
    },
}

/// `TreeDecorator.Context`: positions sorted by height, ties in `HashSet` order.
pub struct Context<'a> {
    pub l: &'a mut dyn WorldGenLevel,
    pub r: Rand<'a>,
    logs: Vec<BlockPos>,
    leaves: Vec<BlockPos>,
    roots: Vec<BlockPos>,
    pub placed: Vec<BlockPos>,
}

impl<'a> Context<'a> {
    pub fn new(
        l: &'a mut dyn WorldGenLevel,
        r: Rand<'a>,
        logs: &PosSet,
        leaves: &PosSet,
        roots: &PosSet,
    ) -> Self {
        let sorted = |s: &PosSet| {
            let mut v = s.iter_order();
            v.sort_by_key(|p| p.y);
            v
        };
        Context {
            l,
            r,
            logs: sorted(logs),
            leaves: sorted(leaves),
            roots: sorted(roots),
            placed: Vec::new(),
        }
    }

    fn set(&mut self, p: BlockPos, s: u16) {
        self.placed.push(p);
        self.l.set_block(p, s, 19);
    }

    fn air(&self, p: BlockPos) -> bool {
        blocks::is_air(self.l.get_block(p))
    }

    fn vine(&mut self, p: BlockPos, side: Dir) {
        self.set(p, setb(st("vine"), side.name(), true));
    }

    /// `TreeFeature.getLowestTrunkOrRootOfTree`.
    fn lowest(&self) -> Vec<BlockPos> {
        if self.roots.is_empty() {
            self.logs.clone()
        } else if !self.logs.is_empty() && self.roots[0].y == self.logs[0].y {
            self.logs.iter().chain(&self.roots).copied().collect()
        } else {
            self.roots.clone()
        }
    }
}

fn dirs(v: &Value) -> Vec<Dir> {
    v.as_array()
        .unwrap()
        .iter()
        .filter_map(|d| Dir::from_name(d.as_str()?))
        .collect()
}

impl Decorator {
    pub fn parse(v: &'static Value) -> Self {
        let p = f32_of(&v["probability"]);
        match strip(v["type"].as_str().unwrap()) {
            "beehive" => Decorator::Beehive(p),
            "cocoa" => Decorator::Cocoa(p),
            "trunk_vine" => Decorator::TrunkVine,
            "leave_vine" => Decorator::LeaveVine(p),
            "alter_ground" => Decorator::AlterGround(StateP::parse(&v["provider"])),
            "attached_to_leaves" => Decorator::AttachedToLeaves {
                chance: p,
                xz: i32_of(&v["exclusion_radius_xz"]),
                y: i32_of(&v["exclusion_radius_y"]),
                state: StateP::parse(&v["block_provider"]),
                empty: i32_of(&v["required_empty_blocks"]),
                dirs: dirs(&v["directions"]),
            },
            "attached_to_logs" => Decorator::AttachedToLogs {
                chance: p,
                state: StateP::parse(&v["block_provider"]),
                dirs: dirs(&v["directions"]),
            },
            "place_on_ground" => Decorator::PlaceOnGround {
                tries: v["tries"].as_i64().unwrap_or(128) as i32,
                radius: v["radius"].as_i64().unwrap_or(2) as i32,
                height: v["height"].as_i64().unwrap_or(1) as i32,
                state: StateP::parse(&v["block_state_provider"]),
            },
            "creaking_heart" => Decorator::CreakingHeart(p),
            "pale_moss" => Decorator::PaleMoss {
                leaves: f32_of(&v["leaves_probability"]),
                trunk: f32_of(&v["trunk_probability"]),
                ground: f32_of(&v["ground_probability"]),
            },
            t => panic!("unknown tree decorator {t}"),
        }
    }

    pub fn place(&self, c: &mut Context) {
        match self {
            Decorator::Beehive(p) => beehive(c, *p),
            Decorator::Cocoa(p) => {
                if c.logs.is_empty() || c.r.next_f32() >= *p {
                    return;
                }
                let y = c.logs[0].y;
                for q in c.logs.clone().into_iter().filter(|q| q.y - y <= 2) {
                    for d in Dir::HORIZONTAL {
                        if c.r.next_f32() <= 0.25 {
                            let a = rel(q, d.opposite());
                            if c.air(a) {
                                let age = c.r.next_int(3) as u8;
                                c.set(a, set(seti(st("cocoa"), "age", age), "facing", d.name()));
                            }
                        }
                    }
                }
            }
            Decorator::TrunkVine => {
                for q in c.logs.clone() {
                    for d in [Dir::West, Dir::East, Dir::North, Dir::South] {
                        if c.r.next_int(3) > 0 {
                            let a = rel(q, d);
                            if c.air(a) {
                                c.vine(a, d.opposite());
                            }
                        }
                    }
                }
            }
            Decorator::LeaveVine(p) => {
                for q in c.leaves.clone() {
                    for d in [Dir::West, Dir::East, Dir::North, Dir::South] {
                        if c.r.next_f32() < *p {
                            let mut a = rel(q, d);
                            if c.air(a) {
                                c.vine(a, d.opposite());
                                a = up(a, -1);
                                let mut left = 4;
                                while c.air(a) && left > 0 {
                                    c.vine(a, d.opposite());
                                    a = up(a, -1);
                                    left -= 1;
                                }
                            }
                        }
                    }
                }
            }
            Decorator::AlterGround(state) => {
                let low = c.lowest();
                let Some(y) = low.first().map(|p| p.y) else {
                    return;
                };
                for p in low.into_iter().filter(|p| p.y == y) {
                    for (x, z) in [(-1, -1), (2, -1), (-1, 2), (2, 2)] {
                        ground_circle(c, off(p, x, 0, z), state);
                    }
                    for _ in 0..5 {
                        let n = c.r.next_int(64);
                        let (x, z) = (n % 8, n / 8);
                        if x == 0 || x == 7 || z == 0 || z == 7 {
                            ground_circle(c, off(p, x - 3, 0, z - 3), state);
                        }
                    }
                }
            }
            Decorator::AttachedToLeaves {
                chance,
                xz,
                y,
                state,
                empty,
                dirs,
            } => {
                let mut blocked: FxHashSet<BlockPos> = FxHashSet::default();
                let mut leaves = c.leaves.clone();
                shuffle(&mut leaves, c.r);
                for p in leaves {
                    let d = dirs[c.r.next_int(dirs.len() as i32) as usize];
                    let q = rel(p, d);
                    if blocked.contains(&q) || c.r.next_f32() >= *chance {
                        continue;
                    }
                    let (dx, dy, dz) = d.offset();
                    if !(1..=*empty).all(|i| c.air(off(p, dx * i, dy * i, dz * i))) {
                        continue;
                    }
                    blocked.extend(between(off(q, -xz, -y, -xz), off(q, *xz, *y, *xz)));
                    let s = state.state(c.r, q);
                    c.set(q, s);
                }
            }
            Decorator::AttachedToLogs {
                chance,
                state,
                dirs,
            } => {
                let mut logs = c.logs.clone();
                shuffle(&mut logs, c.r);
                for p in logs {
                    let d = dirs[c.r.next_int(dirs.len() as i32) as usize];
                    let q = rel(p, d);
                    if c.r.next_f32() <= *chance && c.air(q) {
                        let s = state.state(c.r, q);
                        c.set(q, s);
                    }
                }
            }
            Decorator::PlaceOnGround {
                tries,
                radius,
                height,
                state,
            } => {
                let low = c.lowest();
                let Some(f) = low.first().copied() else {
                    return;
                };
                let (mut x0, mut x1, mut z0, mut z1) = (f.x, f.x, f.z, f.z);
                for p in low.iter().filter(|p| p.y == f.y) {
                    x0 = x0.min(p.x);
                    x1 = x1.max(p.x);
                    z0 = z0.min(p.z);
                    z1 = z1.max(p.z);
                }
                for _ in 0..*tries {
                    let x = c.r.next_between(x0 - radius, x1 + radius);
                    let y = c.r.next_between(f.y - height, f.y + height);
                    let z = c.r.next_between(z0 - radius, z1 + radius);
                    let p = BlockPos::new(x, y, z);
                    let q = up(p, 1);
                    let s = c.l.get_block(q);
                    if (blocks::is_air(s) || bname(s) == "vine")
                        && state_bits::solid_render(c.l.get_block(p))
                        && c.l.height(HeightmapKind::MotionBlockingNoLeaves, p.x, p.z) <= q.y
                    {
                        let s = state.state(c.r, q);
                        c.set(q, s);
                    }
                }
            }
            Decorator::CreakingHeart(p) => {
                if c.logs.is_empty() || c.r.next_f32() >= *p {
                    return;
                }
                let mut logs = c.logs.clone();
                shuffle(&mut logs, c.r);
                let hit = logs
                    .into_iter()
                    .find(|p| Dir::ALL.iter().all(|d| is_log(c.l.get_block(rel(*p, *d)))));
                if let Some(p) = hit {
                    let s = setb(
                        set(st("creaking_heart"), "creaking_heart_state", "dormant"),
                        "natural",
                        true,
                    );
                    c.set(p, s);
                }
            }
            Decorator::PaleMoss {
                leaves,
                trunk,
                ground,
            } => {
                let mut logs = c.logs.clone();
                shuffle(&mut logs, c.r);
                let Some(mut low) = logs.first().copied() else {
                    return;
                };
                for p in &logs {
                    if p.y < low.y {
                        low = *p;
                    }
                }
                if c.r.next_f32() < *ground {
                    let f = Registry::of(c.l.dimension()).configured("pale_moss_patch");
                    f.place(c.l, c.r, up(low, 1));
                }
                for (list, chance) in [(c.logs.clone(), trunk), (c.leaves.clone(), leaves)] {
                    for p in list {
                        if c.r.next_f32() < *chance {
                            let mut q = up(p, -1);
                            if c.air(q) {
                                let moss = st("pale_hanging_moss");
                                while c.air(up(q, -1)) && c.r.next_f32() as f64 >= 0.5 {
                                    c.set(q, setb(moss, "tip", false));
                                    q = up(q, -1);
                                }
                                c.set(q, setb(moss, "tip", true));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn ground_circle(c: &mut Context, p: BlockPos, state: &StateP) {
    for x in -2..=2i32 {
        for z in -2..=2i32 {
            if x.abs() == 2 && z.abs() == 2 {
                continue;
            }
            let q = off(p, x, 0, z);
            for i in (-3..=2).rev() {
                let a = up(q, i);
                if is_dirt(c.l.get_block(a)) {
                    let s = state.state(c.r, q);
                    c.set(a, s);
                    break;
                }
                if !c.air(a) && i < 0 {
                    break;
                }
            }
        }
    }
}

fn beehive(c: &mut Context, chance: f32) {
    if c.logs.is_empty() || c.r.next_f32() >= chance {
        return;
    }
    let y = if let Some(l) = c.leaves.first() {
        (l.y - 1).max(c.logs[0].y + 1)
    } else {
        (c.logs[0].y + 1 + c.r.next_int(3)).min(c.logs[c.logs.len() - 1].y)
    };
    let mut spots: Vec<BlockPos> = c
        .logs
        .iter()
        .filter(|p| p.y == y)
        .flat_map(|p| [Dir::East, Dir::South, Dir::West].map(|d| rel(*p, d)))
        .collect();
    if spots.is_empty() {
        return;
    }
    shuffle(&mut spots, c.r);
    let Some(p) = spots
        .into_iter()
        .find(|p| c.air(*p) && c.air(rel(*p, Dir::South)))
    else {
        return;
    };
    c.set(p, set(st("bee_nest"), "facing", "south"));
    let n = 2 + c.r.next_int(2);
    let bees: Vec<String> = (0..n)
        .map(|_| {
            format!(
                "{{entity_data:{{id:\"minecraft:bee\"}},min_ticks_in_hive:600,ticks_in_hive:{}}}",
                c.r.next_int(599)
            )
        })
        .collect();
    c.l.set_block_entity(
        p,
        "minecraft:beehive",
        format!("{{bees:[{}]}}", bees.join(",")),
    );
}

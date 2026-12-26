//! End features and the void start platform.

use super::super::level::{between, empty, off, shuffle, up, Rand, WorldGenLevel};
use super::super::noise::floor;
use super::super::random::{LegacyRandom, RandomSource};
use super::st;
use super::tree::random_horizontal;
use crate::vredstone::{bname, rel, setb, seti, Dir};
use atomic_protocol::types::BlockPos;
use std::f64::consts::PI;

/// `SpikeFeature.EndSpike`.
#[derive(Debug, Clone, Copy)]
pub struct EndSpike {
    pub x: i32,
    pub z: i32,
    pub radius: i32,
    pub height: i32,
    pub guarded: bool,
}

/// `SpikeFeature.getSpikesForLevel`.
pub fn end_spikes(seed: i64) -> Vec<EndSpike> {
    let key = LegacyRandom::new(seed).next_i64() & 65535;
    let mut order: Vec<i32> = (0..10).collect();
    shuffle(&mut order, &mut LegacyRandom::new(key));
    (0..10)
        .map(|i| {
            let a = 2.0 * (-PI + (PI / 10.0) * i as f64);
            let n = order[i as usize];
            EndSpike {
                x: floor(42.0 * a.cos()),
                z: floor(42.0 * a.sin()),
                radius: 2 + n / 3,
                height: 76 + n * 3,
                guarded: n == 1 || n == 2,
            }
        })
        .collect()
}

/// `SpikeFeature`.
pub fn spikes(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, invulnerable: bool) -> bool {
    for s in end_spikes(l.seed()) {
        if s.x >> 4 != p.x >> 4 || s.z >> 4 != p.z >> 4 {
            continue;
        }
        place_spike(l, r, s, invulnerable);
    }
    true
}

pub fn place_spike(l: &mut dyn WorldGenLevel, r: Rand, s: EndSpike, invulnerable: bool) {
    let obsidian = st("obsidian");
    let n = s.radius;
    for q in between(BlockPos::new(s.x - n, l.min_y(), s.z - n), BlockPos::new(s.x + n, s.height + 10, s.z + n)) {
        let (dx, dz) = (q.x - s.x, q.z - s.z);
        if dx * dx + dz * dz <= n * n + 1 && q.y < s.height {
            l.set_block(q, obsidian, 3);
        } else if q.y > 65 {
            l.set_block(q, 0, 3);
        }
    }
    if s.guarded {
        for x in -2..=2i32 {
            for z in -2..=2i32 {
                for y in 0..=3 {
                    let (ex, ez, top) = (x.abs() == 2, z.abs() == 2, y == 3);
                    if ex || ez || top {
                        let (a, b) = (ex || top, ez || top);
                        let mut bars = st("iron_bars");
                        for (k, v) in [
                            ("north", a && z != -2),
                            ("south", a && z != 2),
                            ("west", b && x != -2),
                            ("east", b && x != 2),
                        ] {
                            bars = setb(bars, k, v);
                        }
                        l.set_block(BlockPos::new(s.x + x, s.height + y, s.z + z), bars, 3);
                    }
                }
            }
        }
    }
    let yaw = r.next_f32() * 360.0;
    l.add_entity(
        "minecraft:end_crystal",
        [s.x as f64 + 0.5, (s.height + 1) as f64, s.z as f64 + 0.5],
        format!("{{Invulnerable:{}b,Rotation:[{yaw}f,0.0f],ShowBottom:1b}}", invulnerable as u8),
    );
    let c = BlockPos::new(s.x, s.height + 1, s.z);
    l.set_block(up(c, -1), st("bedrock"), 3);
    let fire = crate::behavior::fire_state(l, c);
    l.set_block(c, fire, 3);
}

/// `EndPodiumFeature`: the fountain, with the way out open or not.
pub fn podium(l: &mut dyn WorldGenLevel, p: BlockPos, active: bool) {
    let (rock, stone, portal) = (st("bedrock"), st("end_stone"), crate::blocks::END_PORTAL);
    let put = |l: &mut dyn WorldGenLevel, q: BlockPos, s: u16| {
        if active && s != rock {
            // dropPreviousAndSetBlock
            if l.get_block(q) == s {
                return;
            }
            l.destroy_block(q, true);
        }
        l.set_block(q, s, 3);
    };
    for q in between(off(p, -4, -1, -4), off(p, 4, 32, 4)) {
        let d = (q.x - p.x).pow(2) + (q.y - p.y).pow(2) + (q.z - p.z).pow(2);
        let inner = d <= 6;
        if d > 12 {
            continue;
        }
        let s = match (q.y - p.y).signum() {
            -1 if inner => rock,
            -1 => stone,
            1 => 0,
            _ if !inner => rock,
            _ if active => portal,
            _ => 0,
        };
        put(l, q, s);
    }
    for i in 0..4 {
        l.set_block(up(p, i), rock, 3);
    }
    for d in Dir::HORIZONTAL {
        l.set_block(rel(up(p, 2), d), setb_str(st("wall_torch"), "facing", d.name()), 3);
    }
}

fn setb_str(s: u16, k: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(s, k, v).unwrap_or(s)
}

/// `EndIslandFeature`.
pub fn island(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    let stone = st("end_stone");
    let mut f = r.next_int(3) as f32 + 4.0;
    let mut y = 0;
    while f > 0.5 {
        let (lo, hi) = ((-f).floor() as i32, f.ceil() as i32);
        for x in lo..=hi {
            for z in lo..=hi {
                if (x * x + z * z) as f32 <= (f + 1.0) * (f + 1.0) {
                    l.set_block(off(p, x, y, z), stone, 3);
                }
            }
        }
        f -= r.next_int(2) as f32 + 0.5;
        y -= 1;
    }
    true
}

/// `EndPlatformFeature`.
pub fn platform(l: &mut dyn WorldGenLevel, p: BlockPos) -> bool {
    let obsidian = st("obsidian");
    for z in -2..=2 {
        for x in -2..=2 {
            for y in -1..3 {
                let q = off(p, x, y, z);
                let want = if y == -1 { obsidian } else { 0 };
                if l.get_block(q) != want {
                    l.set_block(q, want, 3);
                }
            }
        }
    }
    true
}

/// `EndGatewayFeature`.
pub fn gateway(l: &mut dyn WorldGenLevel, p: BlockPos, exit: Option<BlockPos>, exact: bool) -> bool {
    let bedrock = st("bedrock");
    for q in between(off(p, -1, -2, -1), off(p, 1, 2, 1)) {
        let (x, y, z) = (q.x == p.x, q.y == p.y, q.z == p.z);
        let cap = (q.y - p.y).abs() == 2;
        if x && y && z {
            l.set_block(q, st("end_gateway"), 3);
            if let Some(e) = exit {
                l.set_block_entity(
                    q,
                    "minecraft:end_gateway",
                    format!("{{Age:0L,ExactTeleport:{}b,exit_portal:[I;{},{},{}]}}", exact as u8, e.x, e.y, e.z),
                );
            }
        } else if y {
            l.set_block(q, 0, 3);
        } else if cap && x && z || (x || z) && !cap {
            l.set_block(q, bedrock, 3);
        } else {
            l.set_block(q, 0, 3);
        }
    }
    true
}

fn chorus_state(l: &dyn WorldGenLevel, p: BlockPos) -> u16 {
    let mut s = st("chorus_plant");
    for d in Dir::ALL {
        let n = bname(l.get_block(rel(p, d)));
        s = setb(s, d.name(), matches!(n, "chorus_plant" | "chorus_flower") || d == Dir::Down && n == "end_stone");
    }
    s
}

fn chorus_free(l: &dyn WorldGenLevel, p: BlockPos, except: Option<Dir>) -> bool {
    Dir::HORIZONTAL.iter().all(|d| Some(*d) == except || empty(l, rel(p, *d)))
}

/// `ChorusPlantFeature` (`ChorusFlowerBlock.generatePlant`).
pub fn chorus_plant(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
    if !empty(l, p) || bname(l.get_block(up(p, -1))) != "end_stone" {
        return false;
    }
    let s = chorus_state(l, p);
    l.set_block(p, s, 2);
    grow_chorus(l, r, p, p, 0);
    true
}

fn grow_chorus(l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos, origin: BlockPos, depth: i32) {
    let mut h = r.next_int(4) + 1;
    if depth == 0 {
        h += 1;
    }
    for i in 0..h {
        let q = up(p, i + 1);
        if !chorus_free(l, q, None) {
            return;
        }
        let s = chorus_state(l, q);
        l.set_block(q, s, 2);
        let s = chorus_state(l, up(q, -1));
        l.set_block(up(q, -1), s, 2);
    }
    let mut branched = false;
    if depth < 4 {
        let mut n = r.next_int(4);
        if depth == 0 {
            n += 1;
        }
        for _ in 0..n {
            let d = random_horizontal(r);
            let q = rel(up(p, h), d);
            if (q.x - origin.x).abs() < 8
                && (q.z - origin.z).abs() < 8
                && empty(l, q)
                && empty(l, up(q, -1))
                && chorus_free(l, q, Some(d.opposite()))
            {
                branched = true;
                let s = chorus_state(l, q);
                l.set_block(q, s, 2);
                let b = rel(q, d.opposite());
                let s = chorus_state(l, b);
                l.set_block(b, s, 2);
                grow_chorus(l, r, q, origin, depth + 1);
            }
        }
    }
    if !branched {
        l.set_block(up(p, h), seti(st("chorus_flower"), "age", 5), 2);
    }
}

/// `VoidStartPlatformFeature`.
pub fn void_start_platform(l: &mut dyn WorldGenLevel, p: BlockPos) -> bool {
    let (cx, cz) = (p.x >> 4, p.z >> 4);
    if cx.abs().max(cz.abs()) > 1 {
        return true;
    }
    let y = p.y + 3;
    for z in cz * 16..cz * 16 + 16 {
        for x in cx * 16..cx * 16 + 16 {
            if (x - 8).abs().max((z - 8).abs()) <= 16 {
                let s = if x == 8 && z == 8 { "cobblestone" } else { "stone" };
                l.set_block(BlockPos::new(x, y, z), st(s), 2);
            }
        }
    }
    true
}

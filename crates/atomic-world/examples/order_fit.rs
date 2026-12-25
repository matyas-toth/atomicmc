//! Find the chunk decoration order that reproduces a Paper golden: decorates a square around the
//! captured chunks one after another and improves the order by moving single chunks.
//! Usage: order_fit <golden.json> [rounds]
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;
use atomic_world::worldgen::proto::Proto;
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

type C = (i32, i32);

/// Sequential decoration in `order`, mismatches against the golden chunks.
fn cost(g: &Generator, golden: &HashMap<C, Vec<u16>>, order: &[C]) -> usize {
    let mut chunks: HashMap<C, Arc<Proto>> = HashMap::new();
    for &(cx, cz) in order {
        let mut near = Vec::with_capacity(9);
        for dx in -1..=1 {
            for dz in -1..=1 {
                let k = (cx + dx, cz + dz);
                near.push(chunks.entry(k).or_insert_with(|| g.carved(k.0, k.1)).clone());
            }
        }
        let (d, _) = g.decorate_with(cx, cz, near, false);
        for (p, s) in &d.blocks {
            let c = Arc::make_mut(chunks.get_mut(&(p.x >> 4, p.z >> 4)).unwrap());
            c.final_heightmaps = true;
            c.set(p.x, p.y, p.z, *s);
        }
    }
    golden.iter().map(|(k, b)| b.iter().zip(&chunks[k].blocks).filter(|(a, b)| a != b).count()).sum()
}

/// List the remaining differences of a sequential decoration.
fn show(g: &Generator, golden: &HashMap<C, Vec<u16>>, order: &[C], min_y: i32) {
    let mut chunks: HashMap<C, Arc<Proto>> = HashMap::new();
    for &(cx, cz) in order {
        let mut near = Vec::with_capacity(9);
        for dx in -1..=1 {
            for dz in -1..=1 {
                let k = (cx + dx, cz + dz);
                near.push(chunks.entry(k).or_insert_with(|| g.carved(k.0, k.1)).clone());
            }
        }
        for (p, s) in &g.decorate_with(cx, cz, near, false).0.blocks {
            let c = Arc::make_mut(chunks.get_mut(&(p.x >> 4, p.z >> 4)).unwrap());
            c.final_heightmaps = true;
            c.set(p.x, p.y, p.z, *s);
        }
    }
    let name = atomic_data::block_state::state_to_string;
    let mut kinds: HashMap<(String, String), Vec<(i32, i32, i32)>> = HashMap::new();
    for (k, want) in golden {
        let mut n = 0;
        for (i, (a, b)) in want.iter().zip(&chunks[k].blocks).enumerate() {
            if a != b {
                n += 1;
                let at = (k.0 * 16 + (i & 15) as i32, min_y + (i >> 8) as i32, k.1 * 16 + (i >> 4 & 15) as i32);
                kinds.entry((name(*a), name(*b))).or_default().push(at);
            }
        }
        println!("  chunk {k:?}: {n}");
    }
    let mut k: Vec<_> = kinds.into_iter().collect();
    k.sort_by_key(|e| std::cmp::Reverse(e.1.len()));
    for ((w, g), at) in k.into_iter().take(30) {
        println!("  {:4} want {w} got {g} {:?}", at.len(), &at[..at.len().min(4)]);
    }
}

/// Every chunk decorated on top of the earlier chunks around it, those in turn resolved one level
/// less deep.
fn leveled(g: &Generator, golden: &HashMap<C, Vec<u16>>, centre: C, levels: usize) -> usize {
    let key = |c: C| ((c.0 - centre.0).pow(2) + (c.1 - centre.1).pow(2), c.1, c.0);
    let r = 2 + 2 * levels as i32;
    let mut prev: HashMap<C, Vec<(atomic_protocol::types::BlockPos, u16)>> = HashMap::new();
    for l in 0..=levels as i32 {
        let r = r - 2 * l;
        let all: Vec<C> = (-r..=r).flat_map(|x| (-r..=r).map(move |z| (x, z))).collect();
        prev = all
            .par_iter()
            .map(|&n| {
                let mut near: Vec<Arc<Proto>> =
                    (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))).map(|(x, z)| g.carved(n.0 + x, n.1 + z)).collect();
                if l > 0 {
                    let mut early: Vec<C> = (-2..=2)
                        .flat_map(|x| (-2..=2).map(move |z| (n.0 + x, n.1 + z)))
                        .filter(|m| key(*m) < key(n))
                        .collect();
                    early.sort_by_key(|m| key(*m));
                    for m in early {
                        for (p, s) in &prev[&m] {
                            let (x, z) = ((p.x >> 4) - n.0 + 1, (p.z >> 4) - n.1 + 1);
                            if (0..3).contains(&x) && (0..3).contains(&z) {
                                let c = Arc::make_mut(&mut near[(x * 3 + z) as usize]);
                                c.final_heightmaps = true;
                                c.set(p.x, p.y, p.z, *s);
                            }
                        }
                    }
                }
                (n, g.decorate_with(n.0, n.1, near, false).0.blocks)
            })
            .collect();
    }
    golden
        .iter()
        .map(|(c, want)| {
            let mut p = (*g.carved(c.0, c.1)).clone();
            let mut near: Vec<C> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (c.0 + x, c.1 + z))).collect();
            near.sort_by_key(|m| key(*m));
            for m in near {
                for (q, s) in prev[&m].iter().filter(|(q, _)| (q.x >> 4, q.z >> 4) == *c) {
                    p.set(q.x, q.y, q.z, *s);
                }
            }
            want.iter().zip(&p.blocks).filter(|(a, b)| a != b).count()
        })
        .sum()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let j: Value = serde_json::from_slice(&std::fs::read(&a[0]).unwrap()).unwrap();
    let rounds: usize = a.get(1).map_or(3, |v| v.parse().unwrap());
    let v = &j["checks"]["worldgen_snapshot"]["value"];
    let dim = Dimension::from_name(v["dimension"].as_str().unwrap()).unwrap();
    let g = Generator::new(dim, v["seed"].as_i64().unwrap());
    let golden: HashMap<C, Vec<u16>> = v["chunks"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, c)| {
            let (x, z) = k.split_once(',').unwrap();
            let b = c["blocks"].as_array().unwrap().iter().map(|b| b.as_u64().unwrap() as u16).collect();
            ((x.parse().unwrap(), z.parse().unwrap()), b)
        })
        .collect();
    let area: Vec<C> = (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, z))).collect();
    let sorted = |f: &dyn Fn(C) -> (i32, i32, i32)| {
        let mut o = area.clone();
        o.sort_by_key(|c| f(*c));
        o
    };
    let spawn = atomic_world::source::WorldSource::get(dim, v["seed"].as_i64().unwrap() as u64, Default::default()).spawn();
    let sc = (spawn.x >> 4, spawn.z >> 4);
    println!("spawn {spawn:?} chunk {sc:?}");
    if let Ok(v) = std::env::var("ORDER") {
        // Explicit orders "x,z x,z ...;..."; chunks not named follow by distance.
        for o in v.split(';') {
            let mut o: Vec<C> = o
                .split_whitespace()
                .map(|c| c.split_once(',').map(|(x, z)| (x.parse().unwrap(), z.parse().unwrap())).unwrap())
                .collect();
            for c in sorted(&|c| (c.0 * c.0 + c.1 * c.1, c.1, c.0)) {
                if !o.contains(&c) {
                    o.push(c);
                }
            }
            print!("{} ", cost(&g, &golden, &o));
        }
        println!();
        return;
    }
    if let Ok(v) = std::env::var("SPAWN") {
        // Spawn region (given radius) first, then by distance from the origin.
        let r: i32 = v.parse().unwrap();
        let o = sorted(&|c| {
            let d = ((c.0 - sc.0).abs()).max((c.1 - sc.1).abs());
            if d <= r { (-1000 + (c.0 - sc.0).pow(2) + (c.1 - sc.1).pow(2), c.1, c.0) } else { (c.0 * c.0 + c.1 * c.1, c.1, c.0) }
        });
        println!("spawn region {r} first: {}", cost(&g, &golden, &o));
        show(&g, &golden, &o, dim.min_y());
        return;
    }
    if std::env::var("TIES").is_ok() {
        // Every order of the four nearest and the four diagonal chunks; one line per golden.
        let perms = |v: [C; 4]| {
            let mut out = Vec::new();
            for a in 0..4 {
                for b in (0..4).filter(|b| *b != a) {
                    for c in (0..4).filter(|c| *c != a && *c != b) {
                        out.push([v[a], v[b], v[c], v[6 - a - b - c]]);
                    }
                }
            }
            out
        };
        let near = |c: C| (c.0 - sc.0).abs().max((c.1 - sc.1).abs()) <= 2 && sc != (0, 0);
        let base = sorted(&|c| {
            if near(c) { (-1000 + (c.0 - sc.0).pow(2) + (c.1 - sc.1).pow(2), c.1, c.0) } else { (c.0 * c.0 + c.1 * c.1, c.1, c.0) }
        });
        let mut tries = Vec::new();
        for p in perms([(0, -1), (-1, 0), (1, 0), (0, 1)]) {
            for q in perms([(-1, -1), (1, -1), (-1, 1), (1, 1)]) {
                let rank = |c: &C| p.iter().position(|x| x == c).or(q.iter().position(|x| x == c)).unwrap_or(9);
                let mut o = base.clone();
                if sc == (0, 0) || (sc.0.abs() > 4) {
                    o.sort_by_key(|c| (c.0 * c.0 + c.1 * c.1, rank(c)));
                }
                tries.push(o);
            }
        }
        let r: Vec<String> = tries.par_iter().map(|o| cost(&g, &golden, o).to_string()).collect();
        println!("T {}", r.join(" "));
        return;
    }
    if rounds == 0 {
        // Centre search: order by distance from every centre around the area.
        let r: i32 = a.get(2).map_or(8, |v| v.parse().unwrap());
        let mut all: Vec<(usize, C)> = (-r..=r)
            .flat_map(|x| (-r..=r).map(move |z| (x, z)))
            .collect::<Vec<C>>()
            .par_iter()
            .map(|&(x, z)| (cost(&g, &golden, &sorted(&|c| ((c.0 - x).pow(2) + (c.1 - z).pow(2), c.1, c.0))), (x, z)))
            .collect();
        all.sort();
        println!("{:?}", &all[..8.min(all.len())]);
        for level in 0..4 {
            println!("level {level}: {}", leveled(&g, &golden, sc, level));
        }
        println!("spawn chunk as centre: {}", cost(&g, &golden, &sorted(&|c| ((c.0 - sc.0).pow(2) + (c.1 - sc.1).pow(2), c.1, c.0))));
        return;
    }
    let cheb = |c: C| c.0.abs().max(c.1.abs());
    let sq = |c: C| c.0 * c.0 + c.1 * c.1;
    let starts: Vec<(&str, Vec<C>)> = vec![
        ("x major", sorted(&|c| (c.0, c.1, 0))),
        ("z major", sorted(&|c| (c.1, c.0, 0))),
        ("x desc", sorted(&|c| (-c.0, -c.1, 0))),
        ("z desc", sorted(&|c| (-c.1, -c.0, 0))),
        ("distance, x, z", sorted(&|c| (sq(c), c.0, c.1))),
        ("distance, z, x", sorted(&|c| (sq(c), c.1, c.0))),
        ("manhattan, z, x", sorted(&|c| (c.0.abs() + c.1.abs(), c.1, c.0))),
        ("manhattan, x, z", sorted(&|c| (c.0.abs() + c.1.abs(), c.0, c.1))),
        ("ring, x, z", sorted(&|c| (cheb(c), c.0, c.1))),
        ("far first", sorted(&|c| (-sq(c), c.0, c.1))),
    ];
    let scored: Vec<usize> = starts.par_iter().map(|s| cost(&g, &golden, &s.1)).collect();
    for (s, c) in starts.iter().zip(&scored) {
        println!("{:16} {c}", s.0);
    }
    let best = scored.iter().enumerate().min_by_key(|e| e.1).unwrap().0;
    let (mut order, mut now) = (starts[best].1.clone(), scored[best]);
    for round in 0..rounds {
        let before = now;
        // Only chunks near the captured ones matter.
        for c in area.iter().filter(|c| cheb(**c) <= 2) {
            let from = order.iter().position(|o| o == c).unwrap();
            let mut rest = order.clone();
            rest.remove(from);
            // Positions right after each chunk it can interact with, and the very front.
            let mut slots: Vec<usize> = rest
                .iter()
                .enumerate()
                .filter(|(_, o)| (o.0 - c.0).abs() <= 2 && (o.1 - c.1).abs() <= 2)
                .map(|(i, _)| i + 1)
                .collect();
            slots.push(0);
            let (s, slot) = slots
                .par_iter()
                .map(|s| {
                    let mut o = rest.clone();
                    o.insert(*s, *c);
                    (cost(&g, &golden, &o), *s)
                })
                .min()
                .unwrap();
            if s < now {
                rest.insert(slot, *c);
                order = rest;
                now = s;
            }
        }
        println!("round {round}: {now} wrong");
        if now == before || now == 0 {
            break;
        }
    }
    println!("order {:?}", order.iter().filter(|c| cheb(**c) <= 2).collect::<Vec<_>>());
}

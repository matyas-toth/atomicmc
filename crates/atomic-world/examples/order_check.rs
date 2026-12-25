//! Infer the decoration order of neighbouring chunks in a reference dump: where two chunks wrote
//! different blocks to the same position, the reference holds the later write.
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;
use atomic_world::worldgen::proto::Proto;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let stem = std::path::Path::new(&path)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let p: Vec<&str> = stem.split('_').collect();
    let dim = match p[0] {
        "overworld" => Dimension::Overworld,
        "nether" => Dimension::TheNether,
        _ => Dimension::TheEnd,
    };
    let g: Generator = Generator::with_structures(dim, p[1].parse().unwrap(), p[4] == "s1");
    let data = std::fs::read(&path).unwrap();
    let vol = dim.height() as usize * 256;
    let mut at = 0;
    let mut world: HashMap<(i32, i32), usize> = HashMap::new();
    while at < data.len() {
        let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
        world.insert((i(at), i(at + 4)), at + 8);
        at += 8 + vol * 2;
        for _ in 0..dim.height() * 4 {
            at += 2 + u16::from_be_bytes([data[at], data[at + 1]]) as usize;
        }
    }
    let mut writes: HashMap<(i32, i32), HashMap<(i32, i32, i32), u16>> = HashMap::new();
    for k in world.keys() {
        let d = g.decoration(k.0, k.1);
        writes.insert(
            *k,
            d.blocks
                .iter()
                .map(|(p, s)| ((p.x, p.y, p.z), *s))
                .collect(),
        );
    }
    let state_at = |p: (i32, i32, i32)| -> Option<u16> {
        let o = world.get(&(p.0 >> 4, p.2 >> 4))?;
        let k = (((p.1 - dim.min_y()) << 8) | ((p.2 & 15) << 4) | (p.0 & 15)) as usize;
        Some(u16::from_le_bytes([data[o + k * 2], data[o + k * 2 + 1]]))
    };
    let mut keys: Vec<(i32, i32)> = world.keys().copied().collect();
    keys.sort();
    for round in 0..4 {
        // Pairwise order from conflicting writes, then a topological order.
        let mut before: HashMap<(i32, i32), Vec<(i32, i32)>> = HashMap::new();
        let mut votes: BTreeMap<(i32, i32), (usize, usize)> = BTreeMap::new();
        for a in &keys {
            for d in [
                (1, 0),
                (0, 1),
                (1, 1),
                (1, -1),
                (2, 0),
                (0, 2),
                (2, 1),
                (1, 2),
                (2, -1),
                (1, -2),
                (2, 2),
                (2, -2),
            ] {
                let b = (a.0 + d.0, a.1 + d.1);
                let (wa, Some(wb)) = (&writes[a], writes.get(&b)) else {
                    continue;
                };
                let (mut later, mut earlier) = (0, 0);
                for (p, sa) in wa {
                    let Some(sb) = wb.get(p) else { continue };
                    if sa == sb {
                        continue;
                    }
                    let Some(want) = state_at(*p) else { continue };
                    later += (want == *sb) as usize;
                    earlier += (want == *sa) as usize;
                }
                if later + earlier == 0 {
                    continue;
                }
                let e = votes.entry(d).or_default();
                if later > earlier {
                    e.0 += 1;
                    before.entry(b).or_default().push(*a);
                } else {
                    e.1 += 1;
                    before.entry(*a).or_default().push(b);
                }
            }
        }
        if round == 0 {
            for (d, (l, e)) in &votes {
                println!("offset {d:?}: later {l} earlier {e}");
            }
        }
        let mut order = Vec::new();
        let mut state: HashMap<(i32, i32), u8> = HashMap::new();
        fn visit(
            k: (i32, i32),
            before: &HashMap<(i32, i32), Vec<(i32, i32)>>,
            state: &mut HashMap<(i32, i32), u8>,
            out: &mut Vec<(i32, i32)>,
        ) {
            if state.get(&k).is_some() {
                return;
            }
            state.insert(k, 1);
            for b in before.get(&k).into_iter().flatten() {
                visit(*b, before, state, out);
            }
            out.push(k);
        }
        for k in &keys {
            visit(*k, &before, &mut state, &mut order);
        }
        // Sequential simulation in that order.
        let mut chunks: HashMap<(i32, i32), Arc<Proto>> = HashMap::new();
        let mut by: HashMap<(i32, i32, i32), &'static str> = HashMap::new();
        for (cx, cz) in &order {
            let mut near = Vec::new();
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let k = (cx + dx, cz + dz);
                    near.push(
                        chunks
                            .entry(k)
                            .or_insert_with(|| g.carved(k.0, k.1))
                            .clone(),
                    );
                }
            }
            let (d, trace) = g.decorate_with(*cx, *cz, near, true);
            for (p, _, f) in trace {
                by.insert((p.x, p.y, p.z), f);
            }
            for (p, s) in &d.blocks {
                let c = Arc::make_mut(chunks.get_mut(&(p.x >> 4, p.z >> 4)).unwrap());
                c.final_heightmaps = true;
                c.set(p.x, p.y, p.z, *s);
            }
            writes.insert(
                (*cx, *cz),
                d.blocks
                    .iter()
                    .map(|(p, s)| ((p.x, p.y, p.z), *s))
                    .collect(),
            );
        }
        let (x0, x1) = (keys[0].0, keys[keys.len() - 1].0);
        let (z0, z1) = (keys[0].1, keys[keys.len() - 1].1);
        let mut stats: BTreeMap<&str, (usize, (i32, i32, i32), u16, u16)> = BTreeMap::new();
        let (mut wrong, mut n, mut exact) = (0, 0, 0);
        for k in &keys {
            if k.0 == x0 || k.0 == x1 || k.1 == z0 || k.1 == z1 {
                continue;
            }
            let c = &chunks[k];
            n += 1;
            let mut bad = 0;
            for i in 0..vol {
                let p = (
                    k.0 * 16 + (i & 15) as i32,
                    (i >> 8) as i32 + dim.min_y(),
                    k.1 * 16 + (i >> 4 & 15) as i32,
                );
                let want = state_at(p).unwrap();
                if want != c.blocks[i] {
                    bad += 1;
                    let e = stats.entry(by.get(&p).copied().unwrap_or("-")).or_insert((
                        0,
                        p,
                        want,
                        c.blocks[i],
                    ));
                    e.0 += 1;
                }
            }
            wrong += bad;
            exact += (bad == 0) as usize;
        }
        println!(
            "round {round}: inner chunks {n}, exact {exact}, wrong {wrong} ({:.4}%)",
            100.0 - 100.0 * wrong as f64 / (n * vol) as f64
        );
        if round == 3 || std::env::var("VERBOSE").is_ok() {
            let mut v: Vec<_> = stats.into_iter().collect();
            v.sort_by_key(|e| std::cmp::Reverse(e.1.0));
            for (f, (n, p, w, s)) in v.into_iter().take(30) {
                let st = atomic_data::block_state::state_to_string;
                println!("  {f:32} {n:6} {p:?} want {} got {}", st(w), st(s));
            }
        }
    }
}

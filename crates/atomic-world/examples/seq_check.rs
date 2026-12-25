//! Replay `tools/dumpers/DumpDecorated.java`: decorate a square of chunks one after another in
//! x major order and compare with the reference made in the same order.
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;
use atomic_world::worldgen::proto::Proto;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

fn main() {
    let watch = std::env::var("WATCH").ok();
    let verbose = std::env::var("ONLY").ok();
    for path in std::env::args().skip(1) {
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
        let g = Generator::with_structures(dim, p[1].parse().unwrap(), p[4] == "s1");
        let data = std::fs::read(&path).unwrap();
        let vol = dim.height() as usize * 256;
        let mut at = 0;
        let mut keys = Vec::new();
        while at < data.len() {
            let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
            keys.push(((i(at), i(at + 4)), at + 8));
            at += 8 + vol * 2;
            for _ in 0..dim.height() * 4 {
                at += 2 + u16::from_be_bytes([data[at], data[at + 1]]) as usize;
            }
        }
        let mut chunks: HashMap<(i32, i32), Arc<Proto>> = HashMap::new();
        let mut by: HashMap<(i32, i32, i32), (&'static str, (i32, i32))> = HashMap::new();
        for ((cx, cz), _) in &keys {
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
            for (p, s, f) in trace {
                if watch.as_deref() == Some(&format!("{},{},{}", p.x, p.y, p.z)) {
                    println!(
                        "  write by {cx},{cz} {f}: {}",
                        atomic_data::block_state::state_to_string(s)
                    );
                }
                by.insert((p.x, p.y, p.z), (f, (*cx, *cz)));
            }
            for (p, s) in &d.blocks {
                let c = Arc::make_mut(chunks.get_mut(&(p.x >> 4, p.z >> 4)).unwrap());
                c.final_heightmaps = true;
                c.set(p.x, p.y, p.z, *s);
            }
        }
        let name = atomic_data::block_state::state_to_string;
        let mut stats: BTreeMap<&str, (usize, (i32, i32, i32), (i32, i32), u16, u16)> =
            BTreeMap::new();
        let (mut wrong, mut exact) = (0, 0);
        for (k, o) in &keys {
            let c = &chunks[k];
            let mut bad = 0;
            for i in 0..vol {
                let p = (
                    k.0 * 16 + (i & 15) as i32,
                    (i >> 8) as i32 + dim.min_y(),
                    k.1 * 16 + (i >> 4 & 15) as i32,
                );
                let want = u16::from_le_bytes([data[o + i * 2], data[o + i * 2 + 1]]);
                if want != c.blocks[i] {
                    bad += 1;
                    let (f, by) = by.get(&p).copied().unwrap_or(("-", (0, 0)));
                    if verbose.as_deref() == Some(f) {
                        println!(
                            "  {p:?} by {by:?} want {} got {}",
                            name(want),
                            name(c.blocks[i])
                        );
                    }
                    stats.entry(f).or_insert((0, p, by, want, c.blocks[i])).0 += 1;
                }
            }
            wrong += bad;
            exact += (bad == 0) as usize;
        }
        println!(
            "{stem}: {} chunks, {exact} exact, {wrong} wrong",
            keys.len()
        );
        let mut v: Vec<_> = stats.into_iter().collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.1.0));
        for (f, (n, p, by, w, s)) in v.into_iter().take(25) {
            println!(
                "  {f:32} {n:6} {p:?} by {by:?} want {} got {}",
                name(w),
                name(s)
            );
        }
    }
}

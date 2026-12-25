//! Compare generated chunks with the Paper goldens of the parity suite and list what differs.
//! Usage: golden_check <parity-tests/golden/worldgen/*.json>; `TOP=n` limits the listing.
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;
use serde_json::Value;
use std::collections::HashMap;

fn main() {
    let top: usize = std::env::var("TOP").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let raw = std::env::var("RAW").is_ok();
    let name = atomic_data::block_state::state_to_string;
    for path in std::env::args().skip(1) {
        let j: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let v = &j["checks"]["worldgen_snapshot"]["value"];
        let dim = Dimension::from_name(v["dimension"].as_str().unwrap()).unwrap();
        let g = Generator::new(dim, v["seed"].as_i64().unwrap());
        let mut kinds: HashMap<(String, String), (usize, (i32, i32, i32))> = HashMap::new();
        let (mut wrong, mut total) = (0, 0);
        println!("{}", std::path::Path::new(&path).file_stem().unwrap().to_string_lossy());
        for (k, c) in v["chunks"].as_object().unwrap() {
            let (cx, cz) = k.split_once(',').unwrap();
            let (cx, cz): (i32, i32) = (cx.parse().unwrap(), cz.parse().unwrap());
            let p: Vec<u16> = if raw {
                g.chunk(cx, cz).blocks
            } else {
                g.finished(cx, cz).sections.iter().flat_map(|s| s.to_dense()).collect()
            };
            let mut n = 0;
            for (i, want) in c["blocks"].as_array().unwrap().iter().enumerate() {
                let want = want.as_u64().unwrap() as u16;
                total += 1;
                if want != p[i] {
                    n += 1;
                    let at = (cx * 16 + (i & 15) as i32, dim.min_y() + (i >> 8) as i32, cz * 16 + (i >> 4 & 15) as i32);
                    kinds.entry((name(want), name(p[i]))).or_insert((0, at)).0 += 1;
                }
            }
            wrong += n;
            println!("  chunk {k}: {n} wrong");
        }
        println!("  {:.4}% ok", 100.0 - 100.0 * wrong as f64 / total as f64);
        let mut k: Vec<_> = kinds.into_iter().collect();
        k.sort_by_key(|e| std::cmp::Reverse(e.1.0));
        for ((w, g), (n, at)) in k.into_iter().take(top) {
            println!("    {n:5} want {w} got {g} {at:?}");
        }
    }
}

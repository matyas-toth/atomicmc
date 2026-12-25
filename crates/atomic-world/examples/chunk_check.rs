//! Compare fully generated chunks with reference dumps written by `tools/dev/paper_region.py`.
//! Usage: chunk_check [--n CHUNKS] [--at x,y,z] <dump files dim_seed_cx_cz_sN.bin>

use atomic_data::state_bits;
use atomic_world::Dimension;
use atomic_world::worldgen::biome::biome_name;
use atomic_world::worldgen::pipeline::Generator;
use std::collections::HashMap;
use std::time::Instant;

fn name(s: u16) -> String {
    atomic_data::block_def_for_state(s).name.to_string()
}

fn main() {
    let mut limit = usize::MAX;
    let mut files = Vec::new();
    let mut verbose = 25;
    let mut trace = false;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--n" => limit = args.next().unwrap().parse().unwrap(),
            "--only" => only = args.next(),
            "--trace" => trace = true,
            "--top" => verbose = args.next().unwrap().parse().unwrap(),
            _ => files.push(a),
        }
    }
    for path in files {
        let stem = std::path::Path::new(&path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let parts: Vec<&str> = stem.split('_').collect();
        let dim = match parts[0] {
            "overworld" => Dimension::Overworld,
            "nether" => Dimension::TheNether,
            _ => Dimension::TheEnd,
        };
        let structures = parts[4] == "s1";
        let g = Generator::with_structures(dim, parts[1].parse().unwrap(), structures);
        let data = std::fs::read(&path).unwrap();
        if trace {
            trace_features(&g, dim, &data, limit, only.as_deref());
            continue;
        }
        let vol = dim.height() as usize * 256;
        let quarts = dim.height() as usize * 4;
        let mut at = 0;
        let (mut n, mut wrong, mut fluid_wrong, mut biome_wrong, mut exact) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        let mut kinds: HashMap<(String, String), (usize, (i32, i32, i32))> = HashMap::new();
        let mut spent = std::time::Duration::ZERO;
        while at < data.len() && n < limit {
            let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
            let (cx, cz) = (i(at), i(at + 4));
            at += 8;
            let t = Instant::now();
            let c = g.chunk(cx, cz);
            spent += t.elapsed();
            n += 1;
            let mut bad = 0;
            for k in 0..vol {
                let want = u16::from_le_bytes([data[at + k * 2], data[at + k * 2 + 1]]);
                let got = c.blocks[k];
                if want == got {
                    continue;
                }
                let p = (
                    cx * 16 + (k & 15) as i32,
                    (k >> 8) as i32 + c.min_y,
                    cz * 16 + (k >> 4 & 15) as i32,
                );
                let open =
                    |s: u16| atomic_world::blocks::is_air(s) || state_bits::fluid_kind(s) != 0;
                if open(want) && open(got) {
                    fluid_wrong += 1;
                } else {
                    bad += 1;
                }
                let (mut a, mut b) = (name(want), name(got));
                if a == b {
                    a = atomic_data::block_state::state_to_string(want);
                    b = atomic_data::block_state::state_to_string(got);
                }
                kinds.entry((a, b)).or_insert((0, p)).0 += 1;
            }
            wrong += bad;
            exact += (bad == 0) as usize;
            at += vol * 2;
            for k in 0..quarts {
                let len = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
                biome_wrong +=
                    (&data[at + 2..at + 2 + len] != biome_name(c.biomes[k]).as_bytes()) as usize;
                at += 2 + len;
            }
        }
        println!(
            "{stem}: {n} chunks, {exact} exact, {wrong} blocks wrong ({:.4}% ok), {fluid_wrong} fluid/air, {biome_wrong} biomes, {:?}/chunk",
            100.0 - wrong as f64 * 100.0 / (n * vol) as f64,
            spent / n.max(1) as u32
        );
        let mut k: Vec<_> = kinds.into_iter().collect();
        k.sort_by_key(|e| std::cmp::Reverse(e.1.0));
        for ((w, g), (n, p)) in k.into_iter().take(verbose) {
            println!("    want {w} got {g} x{n} first {p:?}");
        }
    }
}

/// Per feature: how many of its final writes agree with the reference.
fn trace_features(g: &Generator, dim: Dimension, data: &[u8], limit: usize, only: Option<&str>) {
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
    let mut keys: Vec<_> = world.keys().copied().collect();
    keys.sort();
    let mut stats: std::collections::BTreeMap<
        &str,
        (usize, usize, Option<(i32, i32, i32, u16, u16)>),
    > = Default::default();
    for (cx, cz) in keys.into_iter().take(limit) {
        let mut last: HashMap<(i32, i32, i32), (u16, &str)> = HashMap::new();
        for (p, s, f) in g.trace(cx, cz) {
            if only == Some(f)
                && std::env::var("TRACE_CHUNK").is_ok_and(|c| c == format!("{cx},{cz}"))
                && let Some(o) = world.get(&(p.x >> 4, p.z >> 4))
            {
                let k = (((p.y - dim.min_y()) << 8) | ((p.z & 15) << 4) | (p.x & 15)) as usize;
                let want = u16::from_le_bytes([data[o + k * 2], data[o + k * 2 + 1]]);
                let n = atomic_data::block_state::state_to_string;
                println!(
                    "{} ({},{},{}) {} | {}",
                    if want == s { " " } else { "*" },
                    p.x,
                    p.y,
                    p.z,
                    n(s),
                    if want == s { String::new() } else { n(want) }
                );
            }
            last.insert((p.x, p.y, p.z), (s, f));
        }
        for ((x, y, z), (s, f)) in last {
            let Some(o) = world.get(&(x >> 4, z >> 4)) else {
                continue;
            };
            let k = (((y - dim.min_y()) << 8) | ((z & 15) << 4) | (x & 15)) as usize;
            let want = u16::from_le_bytes([data[o + k * 2], data[o + k * 2 + 1]]);
            let e = stats.entry(f).or_default();
            e.0 += 1;
            if want != s {
                e.1 += 1;
                if only == Some(f) {
                    let n = atomic_data::block_state::state_to_string;
                    println!(
                        "chunk {cx},{cz} ({x},{y},{z}) want {} got {}",
                        n(want),
                        n(s)
                    );
                }
                if e.2.is_none_or(|v| (x, z, y) < (v.0, v.2, v.1)) {
                    e.2 = Some((x, y, z, want, s));
                }
            }
        }
    }
    for (f, (n, bad, ex)) in stats {
        let ex = ex
            .map(|(x, y, z, w, s)| {
                format!(
                    "({x},{y},{z}) want {} got {}",
                    atomic_data::block_state::state_to_string(w),
                    atomic_data::block_state::state_to_string(s)
                )
            })
            .unwrap_or_default();
        println!("  {f:36} {n:7} writes {bad:6} wrong {ex}");
    }
}

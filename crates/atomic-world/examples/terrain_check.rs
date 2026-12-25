//! Compare the terrain stages with reference dumps written by `tools/dumpers/DumpTerrain.java`.
//! Usage: terrain_check <dump files named dim_seed_cx_cz_n.bin>

use atomic_world::Dimension;
use atomic_world::worldgen::biome::biome_name;
use atomic_world::worldgen::pipeline::{Generator, Stage};
use std::collections::HashMap;
use std::time::Instant;

fn main() {
    for path in std::env::args().skip(1) {
        let name = std::path::Path::new(&path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let parts: Vec<&str> = name.split('_').collect();
        let dim = match parts[0] {
            "overworld" => Dimension::Overworld,
            "nether" => Dimension::TheNether,
            _ => Dimension::TheEnd,
        };
        let seed: i64 = parts[1].parse().unwrap();
        let data = std::fs::read(&path).unwrap();
        let t = Instant::now();
        let g = Generator::new(dim, seed);
        println!("{name}: setup {:?}", t.elapsed());
        let vol = dim.height() as usize * 256;
        let mut at = 0;
        let mut total = [0usize; 4];
        let mut wrong = [0usize; 4];
        let mut spent = std::time::Duration::ZERO;
        let mut kinds: HashMap<(usize, String, String), (usize, (i32, i32, i32))> = HashMap::new();
        while at < data.len() {
            let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
            let (cx, cz) = (i(at), i(at + 4));
            at += 8;
            for (s, stage) in [Stage::Noise, Stage::Surface, Stage::Carvers]
                .into_iter()
                .enumerate()
            {
                let t = Instant::now();
                let c = g.terrain(cx, cz, None, stage);
                if stage == Stage::Carvers {
                    spent += t.elapsed();
                }
                for n in 0..vol {
                    let want = u16::from_le_bytes([data[at + n * 2], data[at + n * 2 + 1]]);
                    total[s] += 1;
                    if want != c.blocks[n] {
                        wrong[s] += 1;
                        let nm = |s: u16| atomic_data::block_def_for_state(s).name.to_string();
                        let p = (
                            cx * 16 + (n & 15) as i32,
                            (n >> 8) as i32 + c.min_y,
                            cz * 16 + (n >> 4 & 15) as i32,
                        );
                        kinds
                            .entry((s, nm(want), nm(c.blocks[n])))
                            .or_insert((0, p))
                            .0 += 1;
                    }
                }
                at += vol * 2;
                if stage == Stage::Carvers {
                    for b in &c.biomes {
                        let len = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
                        let want = std::str::from_utf8(&data[at + 2..at + 2 + len]).unwrap();
                        total[3] += 1;
                        if want != biome_name(*b) {
                            wrong[3] += 1;
                            kinds
                                .entry((3, want.to_string(), biome_name(*b).to_string()))
                                .or_insert((0, (cx, 0, cz)))
                                .0 += 1;
                        }
                        at += 2 + len;
                    }
                }
            }
        }
        for (s, l) in ["noise", "surface", "carvers", "biomes"].iter().enumerate() {
            println!("  {l}: {} wrong of {}", wrong[s], total[s]);
        }
        println!("  {:?} per chunk", spent / (total[0] / vol) as u32);
        let mut k: Vec<_> = kinds.into_iter().collect();
        k.sort_by_key(|e| std::cmp::Reverse(e.1.0));
        for ((s, w, g), (n, p)) in k.into_iter().take(12) {
            println!("    stage {s}: want {w} got {g} x{n} first {p:?}");
        }
    }
}

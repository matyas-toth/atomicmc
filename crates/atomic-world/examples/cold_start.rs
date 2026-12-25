//! What a join in a fresh world waits for: cold_start [worlds] [first seed]
use atomic_world::source::{LevelType, WorldSource};
use atomic_world::{ChunkPos, Dimension};
use std::time::Instant;


fn main() {
    let num = |i: usize, d: u64| std::env::args().nth(i).map_or(d, |v| v.parse().unwrap());
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    // Shared tables are built once per process.
    WorldSource::get(Dimension::Overworld, 1, LevelType::Normal).spawn();
    let mut all = Vec::new();
    for seed in num(2, 1000)..num(2, 1000) + num(1, 8) {
        let s = WorldSource::get(Dimension::Overworld, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), LevelType::Normal);
        let t = Instant::now();
        let g = s.generator().unwrap();
        let setup = ms(t);
        let t = Instant::now();
        let (x, z) = g.noise.find_spawn_position();
        let search = ms(t);
        let t = Instant::now();
        let p = s.spawn();
        let spawn = ms(t);
        let c = ChunkPos::from_block(p.x, p.z);
        let core: Vec<ChunkPos> = (-1..=1).flat_map(|a| (-1..=1).map(move |b| ChunkPos::new(c.x + a, c.z + b))).collect();
        let t = Instant::now();
        s.chunks(&core);
        let chunks = ms(t);
        println!("{seed}: setup {setup:.1}  search {search:.1} ({x},{z})  spawn {spawn:.1}  core {chunks:.1}  = {:.1} ms", setup + search + spawn + chunks);
        all.push(setup + search + spawn + chunks);
    }
    all.sort_by(f64::total_cmp);
    println!("p50 {:.1} ms", all[all.len() / 2]);
}

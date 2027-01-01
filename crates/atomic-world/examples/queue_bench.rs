//! How fast chunks come that somebody walks into: queue_bench [cx cz] [radius] [seed]
//! Asks for an area as the server does and prints a hash of its blocks, which no change of speed may change.
use atomic_world::source::{LevelType, WorldSource};
use atomic_world::{ChunkPos, DimensionKind};
use std::time::{Duration, Instant};
use xxhash_rust::xxh3::Xxh3;

fn main() {
    let num = |i: usize, d: i64| std::env::args().nth(i).map_or(d, |v| v.parse().unwrap());
    let (x0, z0, r, seed) = (num(1, 3000) as i32, num(2, 1000) as i32, num(3, 5) as i32, num(4, 42));
    let s = WorldSource::get(DimensionKind::Overworld, seed as u64, LevelType::Normal);
    s.generator();
    let mut all: Vec<ChunkPos> = (-r..=r).flat_map(|x| (-r..=r).map(move |z| ChunkPos::new(x0 + x, z0 + z))).collect();
    all.sort_by_key(|c| (c.x - x0).pow(2) + (c.z - z0).pow(2));
    let t = Instant::now();
    let (mut left, mut first) = (all.clone(), None);
    while !left.is_empty() {
        left.retain(|c| s.request(*c).is_none());
        if all.len() - left.len() >= all.len().min(9) {
            first.get_or_insert(t.elapsed());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let time = t.elapsed().as_secs_f64();
    let mut h = Xxh3::new();
    for c in &all {
        let b = s.chunk(*c);
        for i in 0..(s.dim.height() as usize) << 8 {
            h.update(&b.get(i & 15, i >> 8, i >> 4 & 15).to_le_bytes());
        }
    }
    let (n, first) = (all.len(), first.unwrap_or_default().as_secs_f64());
    println!(
        "{n} chunks in {time:.2} s, {:.1} per second, the first 9 after {first:.2} s, blocks {:016x}",
        n as f64 / time,
        h.digest()
    );
}

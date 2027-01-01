//! How fast terrain is generated that nobody waits for: ahead_bench <folder> [cx cz] [width] [seed] [length]
//! With PLAYER=1, somebody meanwhile asks for a chunk far away every 3 seconds, and it prints how long they had to wait.
use atomic_world::source::{LevelType, WorldSource};
use atomic_world::{chunk_store, ChunkPos, DimensionKind};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    let folder = std::env::args().nth(1).expect("a folder for the chunks");
    let num = |i: usize, d: i32| std::env::args().nth(i).map_or(d, |v| v.parse().unwrap());
    let (x0, z0, side, seed) = (num(2, 3000), num(3, 1000), num(4, 32), num(5, 42));
    chunk_store::keep_in(folder.as_ref());
    let s = WorldSource::get(DimensionKind::Overworld, seed as u64, LevelType::Normal);
    s.generator();
    let (send, done) = channel();
    let mut orders = 0;
    // Row by row in a strip that is `side` wide, which needs the least of the surroundings twice.
    let long = num(6, 48);
    let all: Vec<ChunkPos> = (0..long).flat_map(|z| (0..side).map(move |x| ChunkPos::new(x0 + x, z0 + z))).collect();
    for area in all.chunks(64) {
        let send = send.clone();
        s.generate_ahead(area.to_vec(), move |r| send.send(r).unwrap()).unwrap();
        orders += 1;
    }
    let t = Instant::now();
    let (mut made, mut there, mut bytes, mut waits) = (0, 0, 0, Vec::new());
    while orders > 0 {
        if let Ok(r) = done.recv_timeout(Duration::from_secs(3)) {
            let m = r.unwrap();
            (made, there, bytes, orders) = (made + m.made, there + m.there, bytes + m.bytes, orders - 1);
        } else if std::env::var_os("PLAYER").is_some() {
            let (at, c) = (Instant::now(), ChunkPos::new(-9000 - waits.len() as i32 * 40, 500));
            while s.request(c).is_none() {
                std::thread::sleep(Duration::from_millis(2));
            }
            waits.push(at.elapsed().as_millis());
        }
    }
    let time = t.elapsed().as_secs_f64();
    println!("{made} chunks in {time:.2} s, {:.1} per second, {there} were there, {} bytes each, waits in ms: {waits:?}", made as f64 / time, bytes / u64::from(made.max(1)));
}

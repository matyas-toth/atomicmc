//! Print blocks of a reference dump: refpeek <dump> x y z radius
use std::collections::HashMap;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = std::fs::read(&a[0]).unwrap();
    let overworld = a[0].contains("overworld");
    let (h, min) = if overworld {
        (384usize, -64)
    } else if a[0].contains("nether") {
        (128, 0)
    } else {
        (256, 0)
    };
    let mut at = 0;
    let mut w = HashMap::new();
    while at < data.len() {
        let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
        w.insert((i(at), i(at + 4)), at + 8);
        at += 8 + h * 512;
        for _ in 0..h * 4 {
            at += 2 + u16::from_be_bytes([data[at], data[at + 1]]) as usize;
        }
    }
    let n: Vec<i32> = a[1..5].iter().map(|v| v.parse().unwrap()).collect();
    for y in n[1] - n[3]..=n[1] + n[3] {
        for z in n[2] - n[3]..=n[2] + n[3] {
            for x in n[0] - n[3]..=n[0] + n[3] {
                let Some(o) = w.get(&(x >> 4, z >> 4)) else {
                    continue;
                };
                let k = (((y - min) << 8) | ((z & 15) << 4) | (x & 15)) as usize * 2;
                let s = u16::from_le_bytes([data[o + k], data[o + k + 1]]);
                println!(
                    "{x} {y} {z} {}",
                    atomic_data::block_state::state_to_string(s)
                );
            }
        }
    }
}

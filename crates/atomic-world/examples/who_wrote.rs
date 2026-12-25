//! Which feature of which chunk writes a block: who_wrote <dim> <seed> <x> <y> <z> [radius]
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let g = Generator::with_structures(
        Dimension::from_name(&a[0]).unwrap(),
        a[1].parse().unwrap(),
        std::env::var("NOSTRUCT").is_err(),
    );
    let n = |i: usize| a[i].parse::<i32>().unwrap();
    let (x, y, z, r) = (n(2), n(3), n(4), a.get(5).map_or(0, |v| v.parse().unwrap()));
    let (cx, cz) = (x >> 4, z >> 4);
    for i in -1..=1 {
        for k in -1..=1 {
            for (p, s, f) in g.trace(cx + i, cz + k) {
                if (p.x - x).abs() <= r && (p.y - y).abs() <= r && (p.z - z).abs() <= r {
                    println!("chunk {},{} {f}: {:?} {}", cx + i, cz + k, p, atomic_data::block_state::state_to_string(s));
                }
            }
        }
    }
}

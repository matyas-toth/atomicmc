//! Single thread generator timings per stage: gen_bench [dim] [seed] [chunks per side] [cx cz]
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::{Generator, Stage};
use std::time::Instant;


fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dim = match a.first().map(String::as_str) {
        Some("nether") => Dimension::TheNether,
        Some("end") => Dimension::TheEnd,
        _ => Dimension::Overworld,
    };
    let num = |i: usize, d: i64| a.get(i).map_or(d, |v| v.parse().unwrap());
    let (seed, n, x0, z0) = (num(1, 42), num(2, 8) as i32, num(3, 0) as i32, num(4, 0) as i32);
    let area = || (x0..x0 + n).flat_map(|x| (z0..z0 + n).map(move |z| (x, z)));
    let count = (n * n) as f64;
    let t = Instant::now();
    let g = Generator::new(dim, seed);
    println!("generator setup {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let mut last = 0.0;
    let mut step = |name: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        let ms = t.elapsed().as_secs_f64() * 1e3 / count;
        println!("{name:28} {ms:8.3} ms/chunk   (+{:.3})", ms - last);
        last = ms;
    };
    step("biomes", &mut || area().for_each(|(x, z)| drop(g.biomes(x, z))));
    step("noise", &mut || area().for_each(|(x, z)| drop(g.terrain(x, z, None, Stage::Noise))));
    step("noise + surface", &mut || area().for_each(|(x, z)| drop(g.terrain(x, z, None, Stage::Surface))));
    step("noise + surface + carvers", &mut || area().for_each(|(x, z)| drop(g.terrain(x, z, None, Stage::Carvers))));
    step("structure references", &mut || area().for_each(|(x, z)| drop(g.references(x, z))));
    step("carved (with beards)", &mut || area().for_each(|(x, z)| drop(g.carved(x, z))));
    step("decoration (warm inner)", &mut || area().for_each(|(x, z)| drop(g.decoration(x, z))));
    let g = Generator::new(dim, seed);
    step("decorated, cold", &mut || area().for_each(|(x, z)| drop(g.chunk(x, z))));
    step("settled, warm", &mut || area().for_each(|(x, z)| drop(g.finished(x, z))));
    let g = Generator::new(dim, seed);
    step("decorated", &mut || area().for_each(|(x, z)| drop(g.chunk(x, z))));
    step("everything, warm", &mut || area().for_each(|(x, z)| drop(g.finished(x, z))));
}

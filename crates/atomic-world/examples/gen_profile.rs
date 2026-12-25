//! Where the generator spends its time: gen_profile <carved|decorated|finished> [seed] [chunks per side] [depth]
//! Samples the working thread; build with debug info (`CARGO_PROFILE_FAST_DEBUG=1`).
#[cfg(windows)]
#[path = "common/sampler.rs"]
mod sampler;

#[cfg(windows)]
fn main() {
    use atomic_world::worldgen::pipeline::Generator;
    use std::sync::atomic::{AtomicBool, Ordering};
    let a: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, d: i64| a.get(i).map_or(d, |v| v.parse().unwrap());
    let (seed, n, depth) = (num(1, 42), num(2, 10) as i32, num(3, 2) as usize);
    let g = Generator::new(atomic_world::Dimension::Overworld, seed);
    let area: Vec<(i32, i32)> = (0..n).flat_map(|x| (0..n).map(move |z| (x, z))).collect();
    let decorate = a.first().is_some_and(|w| w == "decorated");
    let finish = a.first().is_some_and(|w| w == "finished");
    if decorate || finish {
        area.iter().for_each(|c| drop(g.carved(c.0, c.1)));
        g.prepare(if finish { &area } else { &[(0, 0)] });
    }
    let id = sampler::this_thread();
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let t = sampler::watch(id, done.clone());
    for c in &area {
        if finish {
            g.finished(c.0, c.1);
        } else if decorate {
            g.decoration(c.0, c.1);
        } else {
            g.carved(c.0, c.1);
        }
    }
    done.store(true, Ordering::Relaxed);
    sampler::report(&t.join().unwrap(), depth);
}

#[cfg(not(windows))]
fn main() {}

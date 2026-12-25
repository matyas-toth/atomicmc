//! Print reference vs generated blocks of columns. Usage: column <dump> x,z,y0,y1 ...
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let stem = std::path::Path::new(&a[0])
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let p: Vec<&str> = stem.split('_').collect();
    let dim = match p[0] {
        "overworld" => Dimension::Overworld,
        "nether" => Dimension::TheNether,
        _ => Dimension::TheEnd,
    };
    let g = Generator::with_structures(dim, p[1].parse().unwrap(), p[4] == "s1");
    let data = std::fs::read(&a[0]).unwrap();
    let vol = dim.height() as usize * 256;
    let n = atomic_data::block_state::state_to_string;
    for q in &a[1..] {
        let v: Vec<i32> = q.split(',').map(|s| s.parse().unwrap()).collect();
        let (x, z) = (v[0], v[1]);
        let mut at = 0;
        while at < data.len() {
            let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
            let (cx, cz) = (i(at), i(at + 4));
            at += 8;
            if cx == x >> 4 && cz == z >> 4 {
                let c = g.chunk(cx, cz);
                let t = g.carved(cx, cz);
                println!("column {x},{z}: reference | generated | carved | decorated by");
                for y in v[2]..=v[3] {
                    let k = (((y - dim.min_y()) << 8) | ((z & 15) << 4) | (x & 15)) as usize;
                    let want = u16::from_le_bytes([data[at + k * 2], data[at + k * 2 + 1]]);
                    let mut by = Vec::new();
                    for dx in -1..=1 {
                        for dz in -1..=1 {
                            for (p, s, f) in g.trace(cx + dx, cz + dz) {
                                if (p.x, p.y, p.z) == (x, y, z) {
                                    by.push(format!("{f}@{},{}={}", cx + dx, cz + dz, n(s)));
                                }
                            }
                        }
                    }
                    let got = c.blocks[k];
                    println!(
                        "{} {y:4} {} | {} | {} | {}",
                        if want == got { ' ' } else { '*' },
                        n(want),
                        n(got),
                        n(t.blocks[k]),
                        by.join(" ")
                    );
                }
            }
            at += vol * 2;
            for _ in 0..dim.height() * 4 {
                at += 2 + u16::from_be_bytes([data[at], data[at + 1]]) as usize;
            }
        }
    }
}

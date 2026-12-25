//! List positions of a block in a reference dump and in generated chunks.
//! Usage: find_block <dump> <block name> [max]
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
    let id = atomic_data::block_id_by_name(&a[1]).unwrap();
    let is = |s: u16| atomic_data::state_to_block_id(s) == id;
    let (mut want, mut got) = (Vec::new(), Vec::new());
    let mut at = 0;
    while at < data.len() {
        let i = |o: usize| i32::from_be_bytes(data[o..o + 4].try_into().unwrap());
        let (cx, cz) = (i(at), i(at + 4));
        at += 8;
        let c = g.chunk(cx, cz);
        for k in 0..vol {
            let p = (
                cx * 16 + (k & 15) as i32,
                (k >> 8) as i32 + dim.min_y(),
                cz * 16 + (k >> 4 & 15) as i32,
            );
            if is(u16::from_le_bytes([data[at + k * 2], data[at + k * 2 + 1]])) {
                want.push(p);
            }
            if is(c.blocks[k]) {
                got.push(p);
            }
        }
        at += vol * 2;
        for _ in 0..dim.height() * 4 {
            at += 2 + u16::from_be_bytes([data[at], data[at + 1]]) as usize;
        }
    }
    let max = a.get(2).map_or(40, |v| v.parse().unwrap());
    println!("reference {} generated {}", want.len(), got.len());
    println!(
        "only reference: {:?}",
        want.iter()
            .filter(|p| !got.contains(p))
            .take(max)
            .collect::<Vec<_>>()
    );
    println!(
        "only generated: {:?}",
        got.iter()
            .filter(|p| !want.contains(p))
            .take(max)
            .collect::<Vec<_>>()
    );
}

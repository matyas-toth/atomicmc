//! Compare structure layouts with `tools/dumpers/DumpStarts.java`.
//! Usage: starts_check <dim_seed_cx_cz_n.txt ...>; `ONLY=<structure>` prints the first difference.
use atomic_world::Dimension;
use atomic_world::worldgen::pipeline::Generator;
use atomic_world::worldgen::structure::defs;
use atomic_world::worldgen::template::BoundingBox;
use std::collections::BTreeMap;

type Boxes = (Vec<i32>, Vec<Vec<i32>>);

fn flat(b: &BoundingBox) -> Vec<i32> {
    vec![b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
}

fn main() {
    let only = std::env::var("ONLY").ok();
    for path in std::env::args().skip(1) {
        let stem = std::path::Path::new(&path)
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
        let i = |k: usize| p[k].parse::<i32>().unwrap();
        let g = Generator::new(dim, p[1].parse().unwrap());
        let mut want: BTreeMap<(String, i32, i32), Boxes> = BTreeMap::new();
        let mut last = None;
        for l in std::fs::read_to_string(&path).unwrap().lines() {
            let f: Vec<&str> = l.split(' ').collect();
            let nums = |a: usize| {
                f[a..a + 6]
                    .iter()
                    .map(|v| v.parse().unwrap())
                    .collect::<Vec<i32>>()
            };
            if f[0] == "S" {
                let k = (
                    f[3].to_string(),
                    f[1].parse().unwrap(),
                    f[2].parse().unwrap(),
                );
                want.insert(k.clone(), (nums(4), Vec::new()));
                last = Some(k);
            } else {
                want.get_mut(last.as_ref().unwrap())
                    .unwrap()
                    .1
                    .push(nums(1));
            }
        }
        let t = std::time::Instant::now();
        let mut got: BTreeMap<(String, i32, i32), Boxes> = BTreeMap::new();
        for x in i(2)..i(2) + i(4) {
            for z in i(3)..i(3) + i(4) {
                for s in g.structures.starts(&g, x, z).iter() {
                    got.insert(
                        (s.def.name.into(), x, z),
                        (flat(&s.bb), s.pieces.iter().map(|p| flat(&p.bb)).collect()),
                    );
                }
            }
        }
        println!("{stem}: {} starts in {:?}", got.len(), t.elapsed());
        for d in defs() {
            let w: Vec<_> = want.iter().filter(|e| e.0.0 == d.name).collect();
            let g: Vec<_> = got.iter().filter(|e| e.0.0 == d.name).collect();
            let same = w.iter().filter(|e| got.get(e.0) == Some(e.1)).count();
            if !w.is_empty() || !g.is_empty() {
                let extra = g.iter().filter(|e| !want.contains_key(e.0)).count();
                let missing = w.iter().filter(|e| !got.contains_key(e.0)).count();
                let bad = if same == w.len() && extra == 0 {
                    ""
                } else {
                    "  <<<"
                };
                println!(
                    "  {:24} {:5} want {same:5} same {missing:4} missing {extra:4} extra{bad}",
                    d.name,
                    w.len()
                );
            }
            if only.as_deref() == Some(d.name) {
                for e in g.iter().filter(|e| !want.contains_key(e.0)) {
                    println!("    extra {:?}", e.0);
                }
                for (k, a) in w {
                    let Some(b) = got.get(k) else {
                        println!("    missing {k:?}");
                        continue;
                    };
                    if a != b {
                        println!("    {k:?}: want {} pieces got {}", a.1.len(), b.1.len());
                        for (n, (x, y)) in a.1.iter().zip(&b.1).enumerate() {
                            if x != y {
                                println!("      piece {n} want {x:?} got {y:?}");
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

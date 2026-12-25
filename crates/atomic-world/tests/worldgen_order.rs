//! Feature ordering must match `FeatureSorter.buildFeaturesPerStep` of the reference server.
use atomic_world::worldgen::biome::{BiomeSource, ParameterList, biome_name};
use atomic_world::worldgen::feature::features_per_step;

#[test]
fn feature_order_matches_reference() {
    for line in include_str!("data/feature_order.txt").lines() {
        let mut p = line.splitn(3, ' ');
        let (dim, step, list) = (p.next().unwrap(), p.next().unwrap(), p.next().unwrap_or(""));
        let want: Vec<&str> = list.split(',').filter(|s| !s.is_empty()).collect();
        let source = match dim {
            "overworld" => BiomeSource::MultiNoise(ParameterList::overworld()),
            "nether" => BiomeSource::MultiNoise(ParameterList::nether()),
            _ => BiomeSource::End,
        };
        let biomes = source.possible(dim);
        if step == "biomes" {
            let got: Vec<&str> = biomes.iter().map(|b| biome_name(*b)).collect();
            assert_eq!(got, want, "{dim} biomes");
        } else {
            assert_eq!(
                features_per_step(&biomes)[step.parse::<usize>().unwrap()],
                want,
                "{dim} step {step}"
            );
        }
    }
}

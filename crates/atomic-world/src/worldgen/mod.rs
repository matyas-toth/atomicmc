//! Vanilla 1.21.8 world generation.
//!
//! - [`random`]: bit-exact Java / Xoroshiro random sources and `WorldgenRandom` seeding.
//! - [`noise`], [`density`]: noises and density function graphs.
//! - [`noise_chunk`]: terrain fill (interpolation, aquifers, ore veins) and biomes.
//! - [`surface`], [`carver`]: surface rules, caves and canyons.
//! - [`level`]: the block access trait features and structures are written against, so the
//!   same feature code runs during chunk generation and on live worlds.
//! - [`pipeline`]: chunk generation stages.

pub mod biome;
pub mod biome_names;
pub mod carver;
pub mod data;
pub mod density;
pub mod feature;
pub mod level;
pub(crate) mod md5;
pub mod noise;
pub mod noise_chunk;
pub mod pipeline;
mod pos_set;
pub mod proto;
pub mod providers;
pub mod random;
pub mod region;
pub mod settle;
pub mod structure;
pub mod surface;
pub mod template;

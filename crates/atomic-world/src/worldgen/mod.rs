//! Vanilla 1.21.8 world generation.
//!
//! - [`random`]: bit-exact Java / Xoroshiro random sources and `WorldgenRandom` seeding.
//! - [`level`]: the block access trait features and structures are written against, so the
//!   same feature code runs during chunk generation and on live worlds.

pub mod level;
pub mod random;

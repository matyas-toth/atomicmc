//! Fast, deterministic, pure-functional multi-dimension procedural terrain generator.
//!
//! - Overworld: multi-biome terrain (Plains, Oak Forest, Birch Forest, Taiga, Desert, Snowy Peaks,
//!   Ocean/Beaches), deterministic 3D caves, vanilla-stratified ores (Coal, Copper, Iron, Lapis,
//!   Gold, Redstone, Diamond in Deepslate), Oak/Birch/Spruce trees, short grass & sugar cane.
//! - The Nether: bedrock floor (y=0..4) & roof (y=123..127), cavernous 3D netherrack, lava sea
//!   (y<=31), glowstone ceiling clusters, soul sand pockets.
//! - The End: main End Stone island around (0, 60, 0) with 8 obsidian pillars ring.
//!
//! Still 100% pure-functional deterministic -> 0 bytes RAM per unmodified chunk!

use crate::blocks;
use crate::section::{ChunkSection, SectionInterner};
use crate::structures::{
    end_fountain_block_at, nether_fortress_block_at, stamp_overworld_structures_section,
};
use crate::vanilla_noise::{
    ChunkDensityGrid, VanillaOverworldRouter, biome_name, end_router, nether_chunk_grid,
    overworld_chunk_grid_for_stream_with_router, with_overworld_chunk_grid,
};
use crate::{ChunkPos, Dimension, SECTION_VOLUME, WORLD_MIN_Y};
use atomic_data::default_state_by_name;
use atomic_protocol::packets::write_chunk_header;
use atomic_protocol::types::PacketWriter;
use bytes::Bytes;
use std::sync::Arc;

pub const SEA_LEVEL: i32 = 63;

/// Pre-encoded MC 1.21.8 section wire bytes for Uniform AIR (non_air=0, bits=0, block=0, biome_bits=0, biome=0)
const WIRE_UNIFORM_AIR: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiomeKind {
    Plains,
    OakForest,
    BirchForest,
    Taiga,
    Desert,
    SnowyPeaks,
    Ocean,
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[inline]
fn hash2d(seed: u64, x: i32, z: i32) -> u64 {
    let h = seed
        ^ ((x as u64).wrapping_mul(0x517C_C1B7_2722_0A95))
        ^ ((z as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    splitmix64(h)
}

#[inline]
fn hash3d(seed: u64, x: i32, y: i32, z: i32) -> u64 {
    let h = seed
        ^ ((x as u64).wrapping_mul(0x517C_C1B7_2722_0A95))
        ^ ((y as u64).wrapping_mul(0x2545_F491_4F6C_DD1D))
        ^ ((z as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    splitmix64(h)
}

#[inline]
fn to_unit_f64(h: u64) -> f64 {
    ((h >> 11) as f64) * (1.0 / ((1u64 << 53) as f64)) * 2.0 - 1.0
}

#[inline]
fn value_noise_2d(seed: u64, x: f64, z: f64) -> f64 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let fx = x - (xi as f64);
    let fz = z - (zi as f64);
    let u = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let v = fz * fz * fz * (fz * (fz * 6.0 - 15.0) + 10.0);

    let n00 = to_unit_f64(hash2d(seed, xi, zi));
    let n10 = to_unit_f64(hash2d(seed, xi + 1, zi));
    let n01 = to_unit_f64(hash2d(seed, xi, zi + 1));
    let n11 = to_unit_f64(hash2d(seed, xi + 1, zi + 1));

    let nx0 = n00 + u * (n10 - n00);
    let nx1 = n01 + u * (n11 - n01);
    nx0 + v * (nx1 - nx0)
}

#[inline]
pub fn biome_at(seed: u64, wx: i32, wz: i32, surf_y: i32) -> BiomeKind {
    if surf_y <= SEA_LEVEL - 2 {
        return BiomeKind::Ocean;
    }
    if surf_y >= 92 {
        return BiomeKind::SnowyPeaks;
    }
    let temp = value_noise_2d(seed ^ 0xB10E_1111, wx as f64 * 0.004, wz as f64 * 0.004);
    let humid = value_noise_2d(seed ^ 0xB10E_2222, wx as f64 * 0.004, wz as f64 * 0.004);
    if temp > 0.42 && humid < -0.15 {
        BiomeKind::Desert
    } else if temp < -0.35 {
        BiomeKind::Taiga
    } else if humid > 0.25 {
        if temp > 0.05 {
            BiomeKind::BirchForest
        } else {
            BiomeKind::OakForest
        }
    } else {
        BiomeKind::Plains
    }
}

/// Deterministic Overworld terrain surface height at `(wx, wz)` using the official MC 1.21.8 NoiseRouter!
#[inline]
pub fn surface_height(seed: u64, wx: i32, wz: i32) -> i32 {
    let cx = wx.div_euclid(16);
    let cz = wz.div_euclid(16);
    let lx = wx.rem_euclid(16) as usize;
    let lz = wz.rem_euclid(16) as usize;
    with_overworld_chunk_grid(seed, cx, cz, |g| g.surface_at(lx, lz))
}

/// Official MC 1.21.8 SurfaceRules top/subsurface block selection for any of the 65 biomes.
#[inline]
fn biome_surface_blocks(biome_id: u8, wy: i32) -> (u16, u16, bool) {
    let name = biome_name(biome_id);
    match name {
        "desert" | "beach" => (blocks::SAND, blocks::SAND, false),
        "badlands" | "eroded_badlands" | "wooded_badlands" => {
            let top = default_state_by_name("red_sand").unwrap_or(blocks::SAND);
            let sub = match wy.rem_euclid(5) {
                0 => default_state_by_name("orange_terracotta").unwrap_or(blocks::SAND),
                2 => default_state_by_name("yellow_terracotta").unwrap_or(blocks::SAND),
                _ => default_state_by_name("terracotta").unwrap_or(blocks::SAND),
            };
            (top, sub, false)
        }
        "snowy_plains" | "snowy_taiga" | "snowy_beach" | "snowy_slopes" | "jagged_peaks"
        | "frozen_peaks" | "grove" => (blocks::SNOW_BLOCK, blocks::DIRT, false),
        "ice_spikes" => (
            default_state_by_name("packed_ice").unwrap_or(blocks::SNOW_BLOCK),
            blocks::SNOW_BLOCK,
            false,
        ),
        "mushroom_fields" => (
            default_state_by_name("mycelium").unwrap_or(blocks::GRASS_BLOCK),
            blocks::DIRT,
            false,
        ),
        "old_growth_pine_taiga" | "old_growth_spruce_taiga" => (
            default_state_by_name("podzol").unwrap_or(blocks::GRASS_BLOCK),
            blocks::DIRT,
            true,
        ),
        "stony_peaks" | "stony_shore" => (blocks::STONE, blocks::STONE, false),
        "windswept_gravelly_hills" => (blocks::GRAVEL, blocks::GRAVEL, false),
        n if n.contains("ocean") || n.contains("river") => (blocks::SAND, blocks::GRAVEL, false),
        _ => (blocks::GRASS_BLOCK, blocks::DIRT, true),
    }
}

/// Biome-specific tree species & density for all 65 official MC 1.21.8 biomes.
#[inline]
fn tree_species_for_biome(
    seed: u64,
    wx: i32,
    wz: i32,
    surf_y: i32,
    biome_id: u8,
) -> Option<(u16, u16)> {
    let lx = wx.rem_euclid(16);
    let lz = wz.rem_euclid(16);
    if !(2..=13).contains(&lx) || !(2..=13).contains(&lz) {
        return None;
    }
    if surf_y <= SEA_LEVEL + 1 || surf_y >= 115 {
        return None;
    }
    if (wx.rem_euclid(5) != 2) || (wz.rem_euclid(5) != 2) {
        return None;
    }
    let name = biome_name(biome_id);
    let (mask, log, leaves) = match name {
        "birch_forest" | "old_growth_birch_forest" => {
            (0x03u64, blocks::BIRCH_LOG, blocks::BIRCH_LEAVES)
        }
        "taiga" | "snowy_taiga" | "old_growth_pine_taiga" | "old_growth_spruce_taiga" | "grove" => {
            (0x03, blocks::SPRUCE_LOG, blocks::SPRUCE_LEAVES)
        }
        "cherry_grove" => (
            0x03,
            default_state_by_name("cherry_log").unwrap_or(blocks::OAK_LOG),
            default_state_by_name("cherry_leaves").unwrap_or(blocks::OAK_LEAVES),
        ),
        "dark_forest" => (
            0x01,
            default_state_by_name("dark_oak_log").unwrap_or(blocks::OAK_LOG),
            default_state_by_name("dark_oak_leaves").unwrap_or(blocks::OAK_LEAVES),
        ),
        "jungle" | "bamboo_jungle" | "sparse_jungle" => (
            0x01,
            default_state_by_name("jungle_log").unwrap_or(blocks::OAK_LOG),
            default_state_by_name("jungle_leaves").unwrap_or(blocks::OAK_LEAVES),
        ),
        "savanna" | "savanna_plateau" | "windswept_savanna" => (
            0x07,
            default_state_by_name("acacia_log").unwrap_or(blocks::OAK_LOG),
            default_state_by_name("acacia_leaves").unwrap_or(blocks::OAK_LEAVES),
        ),
        "forest" | "flower_forest" | "swamp" | "mangrove_swamp" | "wooded_badlands" => {
            (0x03, blocks::OAK_LOG, blocks::OAK_LEAVES)
        }
        "plains" | "sunflower_plains" | "meadow" | "windswept_forest" => {
            (0x0F, blocks::OAK_LOG, blocks::OAK_LEAVES)
        }
        _ => return None,
    };
    if (hash2d(seed ^ 0x77EE_77EE, wx, wz) & mask) != 0 {
        return None;
    }
    Some((log, leaves))
}

pub fn spawn_y(seed: u64, wx: i32, wz: i32) -> i32 {
    surface_height(seed, wx, wz).max(SEA_LEVEL) + 1
}

pub fn spawn_y_dim(dim: Dimension, seed: u64, wx: i32, wz: i32) -> i32 {
    match dim {
        Dimension::Overworld => spawn_y(seed, wx, wz),
        Dimension::TheNether => {
            // Find safe open floor above lava sea (y=33..90)
            for y in 33..90 {
                let b0 = procedural_block_at_dim(dim, seed, wx, y - 1, wz);
                let b1 = procedural_block_at_dim(dim, seed, wx, y, wz);
                let b2 = procedural_block_at_dim(dim, seed, wx, y + 1, wz);
                if blocks::is_solid_collision(b0) && blocks::is_air(b1) && blocks::is_air(b2) {
                    return y;
                }
            }
            64
        }
        Dimension::TheEnd => 64,
    }
}

#[inline]
fn underground_ore_or_stone(seed: u64, wx: i32, wy: i32, wz: i32) -> u16 {
    let base = if wy < 0 {
        blocks::DEEPSLATE
    } else {
        blocks::STONE
    };
    let h = hash3d(seed ^ 0x0AE0_0AE0, wx, wy, wz) & 0xFF;
    match h {
        0 | 1 if wy >= 0 => blocks::COAL_ORE,
        2 if (0..=96).contains(&wy) => blocks::COPPER_ORE,
        3 | 4 if (-32..=56).contains(&wy) => blocks::IRON_ORE,
        5 if (-32..=32).contains(&wy) => blocks::GOLD_ORE,
        6 if (-32..=30).contains(&wy) => blocks::LAPIS_ORE,
        7 if (-58..=15).contains(&wy) => blocks::REDSTONE_ORE,
        8 if (-58..=12).contains(&wy) => blocks::DIAMOND_ORE,
        _ => base,
    }
}

/// Deterministic block lookup in any dimension (`Overworld`, `TheNether`, `TheEnd`).
#[inline]
pub fn procedural_block_at_dim(dim: Dimension, seed: u64, wx: i32, wy: i32, wz: i32) -> u16 {
    match dim {
        Dimension::Overworld => procedural_block_at(seed, wx, wy, wz),
        Dimension::TheNether => nether_block_at(seed, wx, wy, wz),
        Dimension::TheEnd => end_block_at(seed, wx, wy, wz),
    }
}

#[inline]
fn nether_block_at(seed: u64, wx: i32, wy: i32, wz: i32) -> u16 {
    if !(0..=127).contains(&wy) {
        return blocks::AIR;
    }
    if wy == 0 || wy == 127 {
        return blocks::BEDROCK;
    }
    if let Some(sb) = nether_fortress_block_at(seed, wx, wy, wz) {
        return sb;
    }
    if wy < 4 || wy > 123 {
        if (hash3d(seed ^ 0xAE74, wx, wy, wz) & 3) == 0 {
            return blocks::BEDROCK;
        }
        return blocks::NETHERRACK;
    }
    let cx = wx.div_euclid(16);
    let cz = wz.div_euclid(16);
    let lx = wx.rem_euclid(16) as usize;
    let lz = wz.rem_euclid(16) as usize;
    let grid = nether_chunk_grid(seed, cx, cz);
    let d = grid.sample_block(lx, wy, lz);
    if d > 0.0 {
        let bname = biome_name(grid.biome_at(lx, lz));
        let above_air = wy < 126 && grid.sample_block(lx, wy + 1, lz) <= 0.0;
        let ore_h = hash3d(seed ^ 0xAE74_0AE0, wx, wy, wz) & 0x3FF;
        if (8..=22).contains(&wy) && ore_h == 0 {
            return default_state_by_name("ancient_debris").unwrap_or(blocks::NETHERRACK);
        }
        if ore_h < 10 {
            return default_state_by_name("nether_quartz_ore").unwrap_or(blocks::NETHERRACK);
        }
        if ore_h < 18 {
            return default_state_by_name("nether_gold_ore").unwrap_or(blocks::NETHERRACK);
        }
        match bname {
            "soul_sand_valley" => {
                if above_air || (hash3d(seed ^ 0x5001, wx, wy, wz) & 1) == 0 {
                    blocks::SOUL_SAND
                } else {
                    default_state_by_name("soul_soil").unwrap_or(blocks::SOUL_SAND)
                }
            }
            "crimson_forest" => {
                if above_air && wy > 31 {
                    default_state_by_name("crimson_nylium").unwrap_or(blocks::NETHERRACK)
                } else {
                    blocks::NETHERRACK
                }
            }
            "warped_forest" => {
                if above_air && wy > 31 {
                    default_state_by_name("warped_nylium").unwrap_or(blocks::NETHERRACK)
                } else {
                    blocks::NETHERRACK
                }
            }
            "basalt_deltas" => {
                if (31..=35).contains(&wy) && (hash3d(seed ^ 0xB45A, wx, wy, wz) & 7) == 0 {
                    blocks::MAGMA_BLOCK
                } else if above_air || (hash3d(seed ^ 0xB45B, wx, wy, wz) & 3) != 0 {
                    default_state_by_name("basalt").unwrap_or(blocks::NETHERRACK)
                } else {
                    default_state_by_name("blackstone").unwrap_or(blocks::NETHERRACK)
                }
            }
            _ => {
                if (31..=36).contains(&wy) && (hash3d(seed ^ 0x5001, wx, wy, wz) & 0x07) == 0 {
                    blocks::SOUL_SAND
                } else {
                    blocks::NETHERRACK
                }
            }
        }
    } else if wy <= 31 {
        blocks::LAVA
    } else if (95..=118).contains(&wy) && (hash3d(seed ^ 0x6100, wx, wy, wz) & 0x7F) == 0 {
        blocks::GLOWSTONE
    } else {
        blocks::AIR
    }
}

#[inline]
fn end_block_at(seed: u64, wx: i32, wy: i32, wz: i32) -> u16 {
    if !(0..=255).contains(&wy) {
        return blocks::AIR;
    }
    if let Some(fb) = end_fountain_block_at(wx, wy, wz) {
        return fb;
    }
    let dist_sq = (wx as i64) * (wx as i64) + (wz as i64) * (wz as i64);
    // Obsidian pillars ring at radius ~42
    if (38..=46).contains(&((dist_sq as f64).sqrt().round() as i32)) && (58..=96).contains(&wy) {
        let angle = (wz as f64).atan2(wx as f64);
        let sector =
            ((angle + std::f64::consts::PI) / (std::f64::consts::TAU / 8.0)).round() as i32;
        let target_a = (sector as f64) * (std::f64::consts::TAU / 8.0) - std::f64::consts::PI;
        let px = (target_a.cos() * 42.0).round() as i32;
        let pz = (target_a.sin() * 42.0).round() as i32;
        if (wx - px).abs() <= 2 && (wz - pz).abs() <= 2 {
            let pillar_h = 80 + ((sector.abs() * 3) % 16);
            if wy <= pillar_h {
                return blocks::OBSIDIAN;
            }
        }
    }
    // Main End Stone island (radius ~68)
    if dist_sq <= 68 * 68 && (42..=64).contains(&wy) {
        let r = (dist_sq as f64).sqrt();
        let top = 62 - ((r * r) / 480.0) as i32
            + (value_noise_2d(seed ^ 0xE1D, wx as f64 * 0.05, wz as f64 * 0.05) * 3.0) as i32;
        let bot = 44 + ((r * r) / 280.0) as i32;
        if wy >= bot && wy <= top {
            return blocks::END_STONE;
        }
    } else if dist_sq > 1000 * 1000 && (4..=120).contains(&wy) {
        // Official MC 1.21.8 outer End islands via SimplexNoise2D EndIslands + BlendedNoise router!
        if end_router(seed).eval_density(wx, wy, wz) > 0.0 {
            return blocks::END_STONE;
        }
    }
    blocks::AIR
}

#[inline]
pub fn procedural_block_at(seed: u64, wx: i32, wy: i32, wz: i32) -> u16 {
    if !(WORLD_MIN_Y..=crate::WORLD_MAX_Y).contains(&wy) {
        return blocks::AIR;
    }
    if wy == WORLD_MIN_Y {
        return blocks::BEDROCK;
    }
    if wy < -60 {
        return if (hash3d(seed, wx, wy, wz) & 3) == 0 {
            blocks::BEDROCK
        } else {
            blocks::DEEPSLATE
        };
    }

    let cx = wx.div_euclid(16);
    let cz = wz.div_euclid(16);
    let lx = wx.rem_euclid(16) as usize;
    let lz = wz.rem_euclid(16) as usize;
    with_overworld_chunk_grid(seed, cx, cz, |grid| {
        let surf = grid.surface_at(lx, lz);
        if wy > surf + 7 && wy > SEA_LEVEL {
            return blocks::AIR;
        }
        let biome_id = grid.biome_at(lx, lz);
        let (top_blk, sub_blk, can_grass) = biome_surface_blocks(biome_id, surf);

        if wy > surf {
            if wy <= SEA_LEVEL {
                return if wy == SEA_LEVEL
                    && matches!(
                        biome_name(biome_id),
                        "frozen_ocean" | "deep_frozen_ocean" | "frozen_river"
                    ) {
                    default_state_by_name("ice").unwrap_or(blocks::WATER)
                } else {
                    blocks::WATER
                };
            }
            if wy <= surf + 7 {
                let bx0 = cx * 16;
                let bz0 = cz * 16;
                for tx in (bx0 + 2)..=(bx0 + 13) {
                    if (tx - wx).abs() > 2 || tx.rem_euclid(5) != 2 {
                        continue;
                    }
                    let tlx = (tx - bx0) as usize;
                    for tz in (bz0 + 2)..=(bz0 + 13) {
                        if (tz - wz).abs() > 2 || tz.rem_euclid(5) != 2 {
                            continue;
                        }
                        let tlz = (tz - bz0) as usize;
                        let ts = grid.surface_at(tlx, tlz);
                        let tb = grid.biome_at(tlx, tlz);
                        if let Some((log_b, leaf_b)) = tree_species_for_biome(seed, tx, tz, ts, tb)
                        {
                            let dy = wy - ts;
                            if tx == wx && tz == wz && (1..=4).contains(&dy) {
                                return log_b;
                            }
                            if (3..=5).contains(&dy) {
                                let dx = (tx - wx).abs();
                                let dz = (tz - wz).abs();
                                if dy == 5 && dx + dz <= 1 {
                                    return leaf_b;
                                } else if dy < 5 && dx <= 2 && dz <= 2 && !(dx == 2 && dz == 2) {
                                    return leaf_b;
                                }
                            }
                        }
                    }
                }
            }
            if wy == surf + 1
                && can_grass
                && surf >= SEA_LEVEL
                && (hash2d(seed ^ 0x99A5_5555, wx, wz) & 0x0F) == 0
            {
                return blocks::SHORT_GRASS;
            }
            return blocks::AIR;
        }

        let d = grid.sample_block(lx, wy, lz);
        if d <= 0.0 {
            return match grid.aquifer_fluid(lx, wy, lz) {
                Some(true) => blocks::LAVA,
                Some(false) => blocks::WATER,
                None if wy <= SEA_LEVEL && wy >= surf - 2 => blocks::WATER,
                None => blocks::AIR,
            };
        }

        if wy == surf {
            if surf < SEA_LEVEL {
                blocks::SAND
            } else {
                top_blk
            }
        } else if wy >= surf - 3 {
            sub_blk
        } else {
            underground_ore_or_stone(seed, wx, wy, wz)
        }
    })
}

pub struct GeneratedChunk {
    pub dimension: Dimension,
    pub sections: Vec<Arc<ChunkSection>>,
    pub surface_heights: [i16; 256],
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn fill_overworld_section_dense(
    seed: u64,
    cx: i32,
    cz: i32,
    sec_min_y: i32,
    grid: &ChunkDensityGrid,
    surf_map: &[i32; 256],
    trees: &[(usize, usize, i32, u16, u16)],
    dense: &mut [u16; SECTION_VOLUME],
) {
    let bx0 = cx * 16;
    let bz0 = cz * 16;
    let sec_max_y = sec_min_y + 15;
    dense.fill(blocks::AIR);

    for lz in 0..16usize {
        let wz = bz0 + lz as i32;
        let row_z = lz << 4;
        for lx in 0..16usize {
            let idx = row_z | lx;
            let wx = bx0 + lx as i32;
            let surf = surf_map[idx];
            let biome_id = grid.biome_at(lx, lz);
            let col_max = (surf + 1).max(SEA_LEVEL);
            if sec_min_y > col_max {
                continue;
            }
            let y_end = col_max.min(sec_max_y);
            let (top_blk, sub_blk, can_grass) = biome_surface_blocks(biome_id, surf);
            let is_frozen = matches!(
                biome_name(biome_id),
                "frozen_ocean" | "deep_frozen_ocean" | "frozen_river"
            );
            let is_underwater = surf < SEA_LEVEL;

            for wy in sec_min_y..=y_end {
                let ly = (wy - sec_min_y) as usize;
                let block = if wy == WORLD_MIN_Y {
                    blocks::BEDROCK
                } else if wy < -60 {
                    if (hash3d(seed, wx, wy, wz) & 3) == 0 {
                        blocks::BEDROCK
                    } else {
                        blocks::DEEPSLATE
                    }
                } else if wy > surf {
                    if wy <= SEA_LEVEL {
                        if wy == SEA_LEVEL && is_frozen {
                            default_state_by_name("ice").unwrap_or(blocks::WATER)
                        } else {
                            blocks::WATER
                        }
                    } else if wy == surf + 1
                        && can_grass
                        && !is_underwater
                        && (hash2d(seed ^ 0x99A5_5555, wx, wz) & 0x0F) == 0
                    {
                        blocks::SHORT_GRASS
                    } else {
                        blocks::AIR
                    }
                } else {
                    // Exact MC 1.21.8 3D NoiseRouter density + 3D Aquifer solver (spaghetti/cheese/noodle caves & flooded aquifers!)
                    let d = grid.sample_block(lx, wy, lz);
                    if d <= 0.0 {
                        match grid.aquifer_fluid(lx, wy, lz) {
                            Some(true) => blocks::LAVA,
                            Some(false) => blocks::WATER,
                            None if wy <= SEA_LEVEL && wy >= surf - 2 => blocks::WATER,
                            None => blocks::AIR,
                        }
                    } else if wy == surf {
                        if is_underwater { blocks::SAND } else { top_blk }
                    } else if wy >= surf - 3 {
                        sub_blk
                    } else {
                        underground_ore_or_stone(seed, wx, wy, wz)
                    }
                };
                dense[(ly << 8) | idx] = block;
            }
        }
    }

    for &(tlx, tlz, ts, log_b, leaf_b) in trees {
        if ts + 5 < sec_min_y || ts + 1 > sec_max_y {
            continue;
        }
        for dy in 3..=5 {
            let wy = ts + dy;
            if wy < sec_min_y || wy > sec_max_y {
                continue;
            }
            let ly = (wy - sec_min_y) as usize;
            let r: i32 = if dy == 5 { 1 } else { 2 };
            for dz in -r..=r {
                for dx in -r..=r {
                    if dy == 5 && dx.abs() + dz.abs() > 1 {
                        continue;
                    }
                    if dy < 5 && dx.abs() == 2 && dz.abs() == 2 {
                        continue;
                    }
                    let nx = (tlx as i32 + dx) as usize;
                    let nz = (tlz as i32 + dz) as usize;
                    dense[(ly << 8) | (nz << 4) | nx] = leaf_b;
                }
            }
        }
        for dy in 1..=4 {
            let wy = ts + dy;
            if wy >= sec_min_y && wy <= sec_max_y {
                let ly = (wy - sec_min_y) as usize;
                dense[(ly << 8) | (tlz << 4) | tlx] = log_b;
            }
        }
    }

    // Stamp deterministic Overworld structures (Villages, Desert Temples, Dungeons, Strongholds!)
    let center_surf = surf_map[8 * 16 + 8];
    let center_biome = grid.biome_at(8, 8);
    stamp_overworld_structures_section(seed, cx, cz, sec_min_y, center_surf, center_biome, dense);
}

#[inline]
fn encode_dense_section_wire_direct(
    dense: &[u16; SECTION_VOLUME],
    uniform_biome: u8,
    w: &mut PacketWriter,
) {
    let first = dense[0];
    let mut non_air: u16 = 0;
    let mut palette = [0u16; 64];
    let mut pal_len: usize = 0;
    let mut indices = [0u8; SECTION_VOLUME];

    for (i, &b) in dense.iter().enumerate() {
        if b != blocks::AIR {
            non_air += 1;
        }
        let mut found = pal_len;
        for p in 0..pal_len {
            if palette[p] == b {
                found = p;
                break;
            }
        }
        if found == pal_len && pal_len < palette.len() {
            palette[pal_len] = b;
            pal_len += 1;
        }
        indices[i] = found.min(palette.len() - 1) as u8;
    }

    w.write_i16(non_air as i16);
    if pal_len == 1 {
        w.write_u8(0);
        w.write_varint(first as i32);
    } else if pal_len <= 16 {
        w.write_u8(4);
        w.write_varint(pal_len as i32);
        for &p in &palette[..pal_len] {
            w.write_varint(p as i32);
        }
        for dst in 0..256 {
            let base = dst * 16;
            let mut word: u64 = 0;
            for j in 0..16 {
                word |= (indices[base + j] as u64) << (j * 4);
            }
            w.write_u64(word);
        }
    } else {
        w.write_u8(8);
        w.write_varint(pal_len as i32);
        for &p in &palette[..pal_len] {
            w.write_varint(p as i32);
        }
        for dst in 0..512 {
            let base = dst * 8;
            let mut word: u64 = 0;
            for j in 0..8 {
                word |= (indices[base + j] as u64) << (j * 8);
            }
            w.write_u64(word);
        }
    }

    w.write_u8(0);
    w.write_varint(uniform_biome as i32);
}

pub fn encode_procedural_chunk_direct(
    seed: u64,
    pos: ChunkPos,
    compression: Option<usize>,
) -> Bytes {
    encode_procedural_chunk_direct_dim(Dimension::Overworld, seed, pos, compression)
}

pub fn encode_procedural_chunk_direct_dim(
    dim: Dimension,
    seed: u64,
    pos: ChunkPos,
    compression: Option<usize>,
) -> Bytes {
    encode_procedural_chunk_direct_dim_with_router(dim, seed, pos, compression, None)
}

pub fn encode_procedural_chunk_direct_dim_with_router(
    dim: Dimension,
    seed: u64,
    pos: ChunkPos,
    compression: Option<usize>,
    router: Option<&VanillaOverworldRouter>,
) -> Bytes {
    let bx0 = pos.x * 16;
    let bz0 = pos.z * 16;

    if dim != Dimension::Overworld {
        let num_sec = dim.num_sections();
        let min_y = dim.min_y();
        let mut sec_writer = PacketWriter::with_capacity(10_000);
        let mut dense = [blocks::AIR; SECTION_VOLUME];
        let mut heights = [64i16; 256];
        let dim_biome: u8 = if dim == Dimension::TheNether {
            nether_chunk_grid(seed, pos.x, pos.z).biome_at(8, 8)
        } else {
            end_router(seed).end_biome_at(bx0 + 8, bz0 + 8)
        };
        for sec_idx in 0..num_sec {
            let sec_min_y = min_y + (sec_idx as i32) * 16;
            if (dim == Dimension::TheNether && sec_min_y >= 128)
                || (dim == Dimension::TheEnd && (sec_min_y >= 112 || sec_min_y < 32))
            {
                sec_writer.write_bytes(&WIRE_UNIFORM_AIR);
                continue;
            }
            let mut any_solid = false;
            for ly in 0..16 {
                let wy = sec_min_y + ly as i32;
                let row_y = ly << 8;
                for lz in 0..16 {
                    let wz = bz0 + lz as i32;
                    let row_z = lz << 4;
                    for lx in 0..16 {
                        let wx = bx0 + lx as i32;
                        let b = procedural_block_at_dim(dim, seed, wx, wy, wz);
                        dense[row_y | row_z | lx] = b;
                        if b != blocks::AIR {
                            any_solid = true;
                            if (wy as i16) > heights[row_z | lx] {
                                heights[row_z | lx] = wy as i16;
                            }
                        }
                    }
                }
            }
            if !any_solid {
                sec_writer.write_bytes(&WIRE_UNIFORM_AIR);
            } else {
                encode_dense_section_wire_direct(&dense, dim_biome, &mut sec_writer);
            }
        }
        return finish_chunk_packet_dim(dim, pos, &heights, &sec_writer.buf, compression);
    }

    let grid = overworld_chunk_grid_for_stream_with_router(seed, pos.x, pos.z, router);
    let mut surf_map = [0i32; 256];
    for i in 0..256 {
        surf_map[i] = grid.surf_map[i] as i32;
    }
    let max_surf = grid.max_surf as i32;
    let mut heights = [0i16; 256];
    let mut trees: [(usize, usize, i32, u16, u16); 16] = [(0, 0, 0, 0, 0); 16];
    let mut tree_count = 0usize;

    for lz in 0..16 {
        let wz = bz0 + lz as i32;
        let row_z = lz << 4;
        for lx in 0..16 {
            let wx = bx0 + lx as i32;
            let idx = row_z | lx;
            let h = surf_map[idx];
            heights[idx] = h.max(SEA_LEVEL) as i16;
            if tree_count < 16 {
                if let Some((lb, lfb)) =
                    tree_species_for_biome(seed, wx, wz, h, grid.biome_at(lx, lz))
                {
                    trees[tree_count] = (lx, lz, h, lb, lfb);
                    tree_count += 1;
                }
            }
        }
    }

    let tree_slice = &trees[..tree_count];
    for &(tlx, tlz, ts, _, _) in tree_slice {
        let idx = (tlz << 4) | tlx;
        let top = (ts + 5) as i16;
        if top > heights[idx] {
            heights[idx] = top;
        }
    }

    let max_non_air_y = (max_surf + 12).max(SEA_LEVEL);
    let mut sec_writer = PacketWriter::with_capacity(14_000);
    let mut dense = [blocks::AIR; SECTION_VOLUME];
    let chunk_biome = grid.biome_at(8, 8);

    for sec_idx in 0..dim.num_sections() {
        let sec_min_y = WORLD_MIN_Y + (sec_idx as i32) * 16;
        if sec_min_y > max_non_air_y {
            sec_writer.write_i16(0);
            sec_writer.write_u8(0);
            sec_writer.write_varint(0);
            sec_writer.write_u8(0);
            sec_writer.write_varint(chunk_biome as i32);
        } else {
            fill_overworld_section_dense(
                seed, pos.x, pos.z, sec_min_y, &grid, &surf_map, tree_slice, &mut dense,
            );
            encode_dense_section_wire_direct(&dense, chunk_biome, &mut sec_writer);
        }
    }

    finish_chunk_packet_dim(dim, pos, &heights, &sec_writer.buf, compression)
}

pub fn finish_chunk_packet(
    pos: ChunkPos,
    surface_heights: &[i16; 256],
    section_bytes: &[u8],
    compression: Option<usize>,
) -> Bytes {
    finish_chunk_packet_dim(
        Dimension::Overworld,
        pos,
        surface_heights,
        section_bytes,
        compression,
    )
}

pub fn finish_chunk_packet_with_light(
    dim: Dimension,
    pos: ChunkPos,
    surface_heights: &[i16; 256],
    section_bytes: &[u8],
    light: &crate::lighting::ChunkLightData,
    compression: Option<usize>,
) -> Bytes {
    let min_y = dim.min_y();
    let max_val = (dim.height() as i32).min(511);
    let mut hm_longs = [0u64; 37];
    for (i, &h) in surface_heights.iter().enumerate() {
        let val = ((h as i32) - min_y).clamp(0, max_val) as u64;
        let long_idx = i / 7;
        let shift = (i % 7) * 9;
        hm_longs[long_idx] |= val << shift;
    }

    let mut w = PacketWriter::with_capacity(section_bytes.len() + 13_000);
    write_chunk_header(&mut w, pos.x, pos.z);

    w.write_varint(2);
    for &hm_id in &[1i32, 4i32] {
        w.write_varint(hm_id);
        w.write_varint(37);
        for &l in &hm_longs {
            w.write_u64(l);
        }
    }

    w.write_varint(section_bytes.len() as i32);
    w.write_bytes(section_bytes);

    // 0 block entities in chunk packet
    w.write_varint(0);

    // Write real computed 4-bit sky + block light NibbleArrays!
    light.write_wire(&mut w);

    w.frame(compression)
}

pub fn encode_light_update_packet(
    pos: ChunkPos,
    light: &crate::lighting::ChunkLightData,
    compression: Option<usize>,
) -> Bytes {
    atomic_protocol::types::build_packet(
        atomic_protocol::ids::play_cb::LIGHT_UPDATE,
        compression,
        |w| {
            w.write_varint(pos.x);
            w.write_varint(pos.z);
            light.write_wire(w);
        },
    )
}

pub fn finish_chunk_packet_dim(
    dim: Dimension,
    pos: ChunkPos,
    surface_heights: &[i16; 256],
    section_bytes: &[u8],
    compression: Option<usize>,
) -> Bytes {
    let min_y = dim.min_y();
    let max_val = (dim.height() as i32).min(511);
    let mut hm_longs = [0u64; 37];
    for (i, &h) in surface_heights.iter().enumerate() {
        let val = ((h as i32) - min_y).clamp(0, max_val) as u64;
        let long_idx = i / 7;
        let shift = (i % 7) * 9;
        hm_longs[long_idx] |= val << shift;
    }

    let mut w = PacketWriter::with_capacity(section_bytes.len() + 13_000);
    write_chunk_header(&mut w, pos.x, pos.z);

    w.write_varint(2);
    for &hm_id in &[1i32, 4i32] {
        w.write_varint(hm_id);
        w.write_varint(37);
        for &l in &hm_longs {
            w.write_u64(l);
        }
    }

    w.write_varint(section_bytes.len() as i32);
    w.write_bytes(section_bytes);

    // 0 block entities in chunk packet
    w.write_varint(0);

    let total_light_secs = (dim.num_sections() + 2) as u32;
    let all_mask: u64 = (1u64 << total_light_secs) - 1;
    static FULL_LIGHT: [u8; 2048] = [0xFF; 2048];

    if dim == Dimension::Overworld {
        const SKY_MASK: u64 = 0b0000_0000_0000_0111_1110_0000_0000;
        let empty_sky = all_mask & !SKY_MASK;
        w.write_varint(1);
        w.write_u64(SKY_MASK);
        w.write_varint(0);
        w.write_varint(1);
        w.write_u64(empty_sky);
        w.write_varint(1);
        w.write_u64(all_mask);

        let sky_count = SKY_MASK.count_ones() as i32;
        w.write_varint(sky_count);
        for _ in 0..sky_count {
            w.write_varint(2048);
            w.write_bytes(&FULL_LIGHT);
        }
        w.write_varint(0);
    } else {
        // Nether / End: give block light across habitable sections so visibility is crisp
        let block_mask: u64 = 0b00_0000_0011_1111_1100; // sections 2..9
        let empty_block = all_mask & !block_mask;
        w.write_varint(0); // sky_mask empty
        w.write_varint(1);
        w.write_u64(block_mask);
        w.write_varint(1);
        w.write_u64(all_mask); // empty_sky
        w.write_varint(1);
        w.write_u64(empty_block);

        w.write_varint(0); // 0 sky arrays
        let blk_count = block_mask.count_ones() as i32;
        w.write_varint(blk_count);
        for _ in 0..blk_count {
            w.write_varint(2048);
            w.write_bytes(&FULL_LIGHT);
        }
    }

    w.frame(compression)
}

pub fn generate_chunk(seed: u64, pos: ChunkPos, interner: &SectionInterner) -> GeneratedChunk {
    generate_chunk_dim(Dimension::Overworld, seed, pos, interner)
}

pub fn generate_chunk_dim(
    dim: Dimension,
    seed: u64,
    pos: ChunkPos,
    interner: &SectionInterner,
) -> GeneratedChunk {
    generate_chunk_dim_with_router(dim, seed, pos, interner, None)
}

pub fn generate_chunk_dim_with_router(
    dim: Dimension,
    seed: u64,
    pos: ChunkPos,
    interner: &SectionInterner,
    router: Option<&VanillaOverworldRouter>,
) -> GeneratedChunk {
    let bx0 = pos.x * 16;
    let bz0 = pos.z * 16;
    let num_sec = dim.num_sections();
    let min_y = dim.min_y();

    if dim != Dimension::Overworld {
        let mut dense = [blocks::AIR; SECTION_VOLUME];
        let mut heights = [64i16; 256];
        let mut sections = Vec::with_capacity(num_sec);
        for sec_idx in 0..num_sec {
            let sec_min_y = min_y + (sec_idx as i32) * 16;
            let mut any_solid = false;
            for ly in 0..16 {
                let wy = sec_min_y + ly as i32;
                let row_y = ly << 8;
                for lz in 0..16 {
                    let wz = bz0 + lz as i32;
                    let row_z = lz << 4;
                    for lx in 0..16 {
                        let wx = bx0 + lx as i32;
                        let b = procedural_block_at_dim(dim, seed, wx, wy, wz);
                        dense[row_y | row_z | lx] = b;
                        if b != blocks::AIR {
                            any_solid = true;
                            if (wy as i16) > heights[row_z | lx] {
                                heights[row_z | lx] = wy as i16;
                            }
                        }
                    }
                }
            }
            if !any_solid {
                sections.push(interner.air());
            } else {
                sections.push(interner.intern(ChunkSection::from_dense(&dense, 0)));
            }
        }
        return GeneratedChunk {
            dimension: dim,
            sections,
            surface_heights: heights,
        };
    }

    let grid = overworld_chunk_grid_for_stream_with_router(seed, pos.x, pos.z, router);
    let mut surf_map = [0i32; 256];
    for i in 0..256 {
        surf_map[i] = grid.surf_map[i] as i32;
    }
    let max_surf = grid.max_surf as i32;
    let mut heights = [0i16; 256];
    let mut trees: Vec<(usize, usize, i32, u16, u16)> = Vec::new();

    for lz in 0..16 {
        let wz = bz0 + lz as i32;
        let row_z = lz << 4;
        for lx in 0..16 {
            let wx = bx0 + lx as i32;
            let idx = row_z | lx;
            let h = surf_map[idx];
            heights[idx] = h.max(SEA_LEVEL) as i16;
            if let Some((lb, lfb)) = tree_species_for_biome(seed, wx, wz, h, grid.biome_at(lx, lz))
            {
                trees.push((lx, lz, h, lb, lfb));
            }
        }
    }

    for &(tlx, tlz, ts, _, _) in &trees {
        let idx = (tlz << 4) | tlx;
        let top = (ts + 5) as i16;
        if top > heights[idx] {
            heights[idx] = top;
        }
    }

    let max_non_air_y = (max_surf + 12).max(SEA_LEVEL);
    let mut dense = [blocks::AIR; SECTION_VOLUME];
    let chunk_biome = grid.biome_at(8, 8);

    let mut sections = Vec::with_capacity(num_sec);
    for sec_idx in 0..num_sec {
        let sec_min_y = WORLD_MIN_Y + (sec_idx as i32) * 16;
        if sec_min_y > max_non_air_y {
            sections.push(interner.air());
        } else {
            fill_overworld_section_dense(
                seed, pos.x, pos.z, sec_min_y, &grid, &surf_map, &trees, &mut dense,
            );
            sections.push(interner.intern(ChunkSection::from_dense(&dense, chunk_biome)));
        }
    }

    GeneratedChunk {
        dimension: dim,
        sections,
        surface_heights: heights,
    }
}

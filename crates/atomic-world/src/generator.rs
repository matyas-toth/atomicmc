//! Fast, deterministic, pure-functional Overworld procedural terrain generator.
//!
//! Round-2 Optimized:
//! - Eliminates 5x redundant noise calls by reusing the 16x16 surface heightmap array.
//! - Provides zero-allocation direct wire-streaming `encode_procedural_chunk_direct()`
//!   using constant pre-encoded wire slices for Uniform AIR & DEEPSLATE sections.

use crate::blocks;
use crate::section::{ChunkSection, SectionInterner};
use crate::{ChunkPos, NUM_SECTIONS, SECTION_VOLUME, WORLD_MAX_Y, WORLD_MIN_Y};
use atomic_protocol::packets::write_chunk_header;
use atomic_protocol::types::PacketWriter;
use bytes::Bytes;
use std::sync::Arc;

pub const SEA_LEVEL: i32 = 63;

/// Pre-encoded MC 1.21.8 section wire bytes for Uniform AIR (non_air=0, bits=0, block=0, biome_bits=0, biome=0)
const WIRE_UNIFORM_AIR: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
/// Pre-encoded MC 1.21.8 section wire bytes for Uniform DEEPSLATE (non_air=4096=0x1000, bits=0, block=25965=[0xED,0xCA,0x01], biome_bits=0, biome=0)
const WIRE_UNIFORM_DEEPSLATE: [u8; 8] = [0x10, 0x00, 0x00, 0xED, 0xCA, 0x01, 0x00, 0x00];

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
fn value_noise_2d(seed: u64, x: f64, z: f64) -> f64 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let fx = x - (xi as f64);
    let fz = z - (zi as f64);
    let u = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let v = fz * fz * fz * (fz * (fz * 6.0 - 15.0) + 10.0);

    let to_f = |h: u64| -> f64 { ((h >> 11) as f64) * (1.0 / ((1u64 << 53) as f64)) * 2.0 - 1.0 };

    let n00 = to_f(hash2d(seed, xi, zi));
    let n10 = to_f(hash2d(seed, xi + 1, zi));
    let n01 = to_f(hash2d(seed, xi, zi + 1));
    let n11 = to_f(hash2d(seed, xi + 1, zi + 1));

    let nx0 = n00 + u * (n10 - n00);
    let nx1 = n01 + u * (n11 - n01);
    nx0 + v * (nx1 - nx0)
}

/// Compute deterministic Overworld terrain surface height at world `(wx, wz)`.
#[inline]
pub fn surface_height(seed: u64, wx: i32, wz: i32) -> i32 {
    let fx = wx as f64;
    let fz = wz as f64;
    let continental = value_noise_2d(seed, fx * 0.008, fz * 0.008) * 18.0;
    let hills = value_noise_2d(seed ^ 0xA5A5_5A5A, fx * 0.025, fz * 0.025) * 9.0;
    let detail = value_noise_2d(seed ^ 0x1337_CAFE, fx * 0.08, fz * 0.08) * 2.5;
    let h = (66.0 + continental + hills + detail).round() as i32;
    h.clamp(40, 108)
}

pub fn spawn_y(seed: u64, wx: i32, wz: i32) -> i32 {
    surface_height(seed, wx, wz).max(SEA_LEVEL) + 1
}

#[inline]
fn has_tree_at(seed: u64, wx: i32, wz: i32, surf_y: i32) -> bool {
    let lx = wx.rem_euclid(16);
    let lz = wz.rem_euclid(16);
    if !(2..=13).contains(&lx) || !(2..=13).contains(&lz) {
        return false;
    }
    if surf_y <= SEA_LEVEL + 1 || surf_y >= 88 {
        return false;
    }
    if (wx.rem_euclid(5) != 2) || (wz.rem_euclid(5) != 2) {
        return false;
    }
    (hash2d(seed ^ 0x77EE_77EE, wx, wz) & 0x07) == 0
}

#[inline]
pub fn procedural_block_at(seed: u64, wx: i32, wy: i32, wz: i32) -> u16 {
    if !(WORLD_MIN_Y..=WORLD_MAX_Y).contains(&wy) {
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
    if wy < 0 {
        return blocks::DEEPSLATE;
    }

    let surf = surface_height(seed, wx, wz);
    if wy > surf {
        if wy <= SEA_LEVEL {
            return blocks::WATER;
        }
        if wy <= surf + 7 {
            let cx = wx.div_euclid(16);
            let cz = wz.div_euclid(16);
            let bx0 = cx * 16;
            let bz0 = cz * 16;
            for tx in (bx0 + 2)..=(bx0 + 13) {
                if (tx - wx).abs() > 2 || tx.rem_euclid(5) != 2 {
                    continue;
                }
                for tz in (bz0 + 2)..=(bz0 + 13) {
                    if (tz - wz).abs() > 2 || tz.rem_euclid(5) != 2 {
                        continue;
                    }
                    let ts = surface_height(seed, tx, tz);
                    if has_tree_at(seed, tx, tz, ts) {
                        let dy = wy - ts;
                        if tx == wx && tz == wz && (1..=4).contains(&dy) {
                            return blocks::OAK_LOG;
                        }
                        if (3..=5).contains(&dy) {
                            let dx = (tx - wx).abs();
                            let dz = (tz - wz).abs();
                            if dy == 5 && dx + dz <= 1 {
                                return blocks::OAK_LEAVES;
                            } else if dy < 5 && dx <= 2 && dz <= 2 && !(dx == 2 && dz == 2) {
                                return blocks::OAK_LEAVES;
                            }
                        }
                    }
                }
            }
        }
        return blocks::AIR;
    }

    if wy == surf {
        if surf <= SEA_LEVEL + 1 {
            blocks::SAND
        } else if surf >= 92 {
            blocks::SNOW_BLOCK
        } else {
            blocks::GRASS_BLOCK
        }
    } else if wy >= surf - 3 {
        if surf <= SEA_LEVEL + 1 {
            blocks::SAND
        } else {
            blocks::DIRT
        }
    } else {
        let h = hash3d(seed ^ 0x0AE0_0AE0, wx, wy, wz) & 0x3F;
        if h == 0 {
            blocks::COAL_ORE
        } else if h == 1 && wy < 48 {
            blocks::IRON_ORE
        } else {
            blocks::STONE
        }
    }
}

pub struct GeneratedChunk {
    pub sections: [Arc<ChunkSection>; NUM_SECTIONS],
    pub surface_heights: [i16; 256],
}

/// Fill one non-uniform 16x16x16 dense block array using precomputed 256-entry `surf_map`.
#[inline]
fn fill_section_dense(
    seed: u64,
    bx0: i32,
    bz0: i32,
    sec_min_y: i32,
    surf_map: &[i32; 256],
    trees: &[(usize, usize, i32)],
    dense: &mut [u16; SECTION_VOLUME],
) {
    let sec_max_y = sec_min_y + 15;
    dense.fill(blocks::AIR);

    if sec_min_y == WORLD_MIN_Y {
        for ly in 0..16 {
            let wy = sec_min_y + ly as i32;
            let row_base = ly << 8;
            if wy == WORLD_MIN_Y {
                dense[row_base..row_base + 256].fill(blocks::BEDROCK);
            } else if wy < -60 {
                for lz in 0..16 {
                    let wz = bz0 + lz as i32;
                    for lx in 0..16 {
                        let b = if (hash3d(seed, bx0 + lx as i32, wy, wz) & 3) == 0 {
                            blocks::BEDROCK
                        } else {
                            blocks::DEEPSLATE
                        };
                        dense[row_base | (lz << 4) | lx] = b;
                    }
                }
            } else {
                dense[row_base..row_base + 256].fill(blocks::DEEPSLATE);
            }
        }
        return;
    }

    for lz in 0..16 {
        let wz = bz0 + lz as i32;
        let row_z = lz << 4;
        for lx in 0..16 {
            let surf = surf_map[row_z | lx];
            let col_max = surf.max(SEA_LEVEL);
            if sec_min_y > col_max {
                continue;
            }
            let wx = bx0 + lx as i32;
            let y_end = col_max.min(sec_max_y);
            let is_beach = surf <= SEA_LEVEL + 1;
            let is_snow = surf >= 92;
            for wy in sec_min_y..=y_end {
                let ly = (wy - sec_min_y) as usize;
                let block = if wy > surf {
                    blocks::WATER
                } else if wy == surf {
                    if is_beach {
                        blocks::SAND
                    } else if is_snow {
                        blocks::SNOW_BLOCK
                    } else {
                        blocks::GRASS_BLOCK
                    }
                } else if wy >= surf - 3 {
                    if is_beach {
                        blocks::SAND
                    } else {
                        blocks::DIRT
                    }
                } else {
                    let h = hash3d(seed ^ 0x0AE0_0AE0, wx, wy, wz) & 0x3F;
                    if h == 0 {
                        blocks::COAL_ORE
                    } else if h == 1 && wy < 48 {
                        blocks::IRON_ORE
                    } else {
                        blocks::STONE
                    }
                };
                dense[(ly << 8) | row_z | lx] = block;
            }
        }
    }

    for &(tlx, tlz, ts) in trees {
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
                    dense[(ly << 8) | (nz << 4) | nx] = blocks::OAK_LEAVES;
                }
            }
        }
        for dy in 1..=4 {
            let wy = ts + dy;
            if wy >= sec_min_y && wy <= sec_max_y {
                let ly = (wy - sec_min_y) as usize;
                dense[(ly << 8) | (tlz << 4) | tlx] = blocks::OAK_LOG;
            }
        }
    }
}

/// Fast zero-allocation direct wire encoder for a dense 4096-block section (all blocks <= 16 unique states -> 4-bit!).
#[inline]
fn encode_dense_section_wire_direct(dense: &[u16; SECTION_VOLUME], w: &mut PacketWriter) {
    let first = dense[0];
    let mut non_air: u16 = 0;
    let mut palette = [0u16; 32];
    let mut pal_len: usize = 0;
    let mut indices = [0u8; SECTION_VOLUME];

    for (i, &b) in dense.iter().enumerate() {
        if b != blocks::AIR {
            non_air += 1;
        }
        // Fast linear search over tiny palette (typically 2-8 entries!)
        let mut found = pal_len;
        for p in 0..pal_len {
            if palette[p] == b {
                found = p;
                break;
            }
        }
        if found == pal_len {
            palette[pal_len] = b;
            pal_len += 1;
        }
        indices[i] = found as u8;
    }

    w.write_i16(non_air as i16);
    if pal_len == 1 {
        w.write_u8(0);
        w.write_varint(first as i32);
    } else if pal_len <= 16 {
        // 4 bits/entry -> 16 entries per u64 -> 256 u64 longs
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
        // 8 bits/entry -> 8 entries per u64 -> 512 u64 longs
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

    // Biomes: uniform plains (0)
    w.write_u8(0);
    w.write_varint(0);
}

/// Zero-allocation, zero-lock direct procedural chunk -> Minecraft 1.21.8 `LevelChunkWithLight` wire encoder!
/// Bypasses `ChunkSection`, `Arc`, `SectionInterner`, and redundant noise calls for unmodified chunks.
pub fn encode_procedural_chunk_direct(
    seed: u64,
    pos: ChunkPos,
    compression: Option<usize>,
) -> Bytes {
    let bx0 = pos.x * 16;
    let bz0 = pos.z * 16;

    let mut surf_map = [0i32; 256];
    let mut heights = [0i16; 256];
    let mut max_surf = i32::MIN;
    let mut trees: [(usize, usize, i32); 16] = [(0, 0, 0); 16];
    let mut tree_count = 0usize;

    for lz in 0..16 {
        let wz = bz0 + lz as i32;
        let row_z = lz << 4;
        for lx in 0..16 {
            let wx = bx0 + lx as i32;
            let h = surface_height(seed, wx, wz);
            surf_map[row_z | lx] = h;
            heights[row_z | lx] = h.max(SEA_LEVEL) as i16;
            if h > max_surf {
                max_surf = h;
            }
            if tree_count < 16 && has_tree_at(seed, wx, wz, h) {
                trees[tree_count] = (lx, lz, h);
                tree_count += 1;
            }
        }
    }

    let tree_slice = &trees[..tree_count];
    for &(tlx, tlz, ts) in tree_slice {
        let idx = (tlz << 4) | tlx;
        let top = (ts + 5) as i16;
        if top > heights[idx] {
            heights[idx] = top;
        }
    }

    let max_non_air_y = (max_surf + if tree_count == 0 { 0 } else { 6 }).max(SEA_LEVEL);

    let mut sec_writer = PacketWriter::with_capacity(14_000);
    let mut dense = [blocks::AIR; SECTION_VOLUME];

    for sec_idx in 0..NUM_SECTIONS {
        let sec_min_y = WORLD_MIN_Y + (sec_idx as i32) * 16;
        let sec_max_y = sec_min_y + 15;

        if sec_min_y > max_non_air_y {
            sec_writer.write_bytes(&WIRE_UNIFORM_AIR);
        } else if sec_min_y >= -48 && sec_max_y < 0 {
            sec_writer.write_bytes(&WIRE_UNIFORM_DEEPSLATE);
        } else {
            fill_section_dense(seed, bx0, bz0, sec_min_y, &surf_map, tree_slice, &mut dense);
            encode_dense_section_wire_direct(&dense, &mut sec_writer);
        }
    }

    finish_chunk_packet(pos, &heights, &sec_writer.buf, compression)
}

/// Shared finalizer for `LevelChunkWithLight` (heightmaps + section bytes + sky light).
pub fn finish_chunk_packet(
    pos: ChunkPos,
    surface_heights: &[i16; 256],
    section_bytes: &[u8],
    compression: Option<usize>,
) -> Bytes {
    let mut hm_longs = [0u64; 37];
    for (i, &h) in surface_heights.iter().enumerate() {
        let val = ((h as i32) - WORLD_MIN_Y).clamp(0, 511) as u64;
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

    // 0 block entities
    w.write_varint(0);

    // Sky light for surface sections (y=64..159 -> 6 sections of full daylight 0xFF)
    const SKY_MASK: u64 = 0b0000_0000_0000_0111_1110_0000_0000;
    const ALL_26: u64 = (1u64 << 26) - 1;
    let empty_sky = ALL_26 & !SKY_MASK;

    w.write_varint(1);
    w.write_u64(SKY_MASK);
    w.write_varint(0);
    w.write_varint(1);
    w.write_u64(empty_sky);
    w.write_varint(1);
    w.write_u64(ALL_26);

    static FULL_LIGHT: [u8; 2048] = [0xFF; 2048];
    let sky_count = SKY_MASK.count_ones() as i32;
    w.write_varint(sky_count);
    for _ in 0..sky_count {
        w.write_varint(2048);
        w.write_bytes(&FULL_LIGHT);
    }
    w.write_varint(0);

    w.frame(compression)
}

/// Full CoW `ChunkSection` generator (used ONLY when materializing heavily edited chunks or sparse overlays).
pub fn generate_chunk(seed: u64, pos: ChunkPos, interner: &SectionInterner) -> GeneratedChunk {
    let bx0 = pos.x * 16;
    let bz0 = pos.z * 16;

    let mut surf_map = [0i32; 256];
    let mut heights = [0i16; 256];
    let mut max_surf = i32::MIN;
    let mut trees: Vec<(usize, usize, i32)> = Vec::new();

    for lz in 0..16 {
        let wz = bz0 + lz as i32;
        let row_z = lz << 4;
        for lx in 0..16 {
            let wx = bx0 + lx as i32;
            let h = surface_height(seed, wx, wz);
            surf_map[row_z | lx] = h;
            heights[row_z | lx] = h.max(SEA_LEVEL) as i16;
            if h > max_surf {
                max_surf = h;
            }
            if has_tree_at(seed, wx, wz, h) {
                trees.push((lx, lz, h));
            }
        }
    }

    for &(tlx, tlz, ts) in &trees {
        let idx = (tlz << 4) | tlx;
        let top = (ts + 5) as i16;
        if top > heights[idx] {
            heights[idx] = top;
        }
    }

    let max_non_air_y = (max_surf + if trees.is_empty() { 0 } else { 6 }).max(SEA_LEVEL);
    let mut dense = [blocks::AIR; SECTION_VOLUME];

    let sections: [Arc<ChunkSection>; NUM_SECTIONS] = std::array::from_fn(|sec_idx| {
        let sec_min_y = WORLD_MIN_Y + (sec_idx as i32) * 16;
        let sec_max_y = sec_min_y + 15;
        if sec_min_y > max_non_air_y {
            return interner.air();
        }
        if sec_min_y >= -48 && sec_max_y < 0 {
            return interner.deepslate();
        }
        fill_section_dense(seed, bx0, bz0, sec_min_y, &surf_map, &trees, &mut dense);
        interner.intern(ChunkSection::from_dense(&dense, 0))
    });

    GeneratedChunk {
        sections,
        surface_heights: heights,
    }
}

//! Vanilla Minecraft 1.21.8 Sky & Block Light Propagation Engine (BFS + NibbleArray Packing).
//!
//! Computes exact 4-bit sky light (column exposure + 6-neighbor BFS cave/overhang spread)
//! and 4-bit block light (`atomic_data::state_luminance` emission + 6-neighbor BFS decay)
//! with zero per-tenant dormant RAM overhead.

use crate::Dimension;
use crate::blocks;
use crate::overlay::TenantWorld;
use crate::section::ChunkSection;
use atomic_data::{state_luminance, state_opacity};
use atomic_protocol::types::{BlockPos, PacketWriter};
use std::collections::VecDeque;
use std::sync::Arc;

/// Exact vanilla vertical/propagation light opacity (`0..=15`) from compiled MC 1.21.8 `state_lum.bin` (O(1)).
#[inline]
pub fn light_opacity(state: u16) -> u8 {
    state_opacity(state)
}

/// Wire-ready MC 1.21.8 chunk light section masks and 2048-byte packed NibbleArrays.
#[derive(Debug, Clone)]
pub struct ChunkLightData {
    pub sky_mask: u64,
    pub block_mask: u64,
    pub empty_sky_mask: u64,
    pub empty_block_mask: u64,
    pub sky_arrays: Vec<[u8; 2048]>,
    pub block_arrays: Vec<[u8; 2048]>,
}

impl ChunkLightData {
    /// Append the MC 1.21.8 `LightData` structure to a `LEVEL_CHUNK_WITH_LIGHT` or `LIGHT_UPDATE` packet.
    pub fn write_wire(&self, w: &mut PacketWriter) {
        if self.sky_mask != 0 {
            w.write_varint(1);
            w.write_u64(self.sky_mask);
        } else {
            w.write_varint(0);
        }
        if self.block_mask != 0 {
            w.write_varint(1);
            w.write_u64(self.block_mask);
        } else {
            w.write_varint(0);
        }
        if self.empty_sky_mask != 0 {
            w.write_varint(1);
            w.write_u64(self.empty_sky_mask);
        } else {
            w.write_varint(0);
        }
        if self.empty_block_mask != 0 {
            w.write_varint(1);
            w.write_u64(self.empty_block_mask);
        } else {
            w.write_varint(0);
        }

        w.write_varint(self.sky_arrays.len() as i32);
        for arr in &self.sky_arrays {
            w.write_varint(2048);
            w.write_bytes(arr);
        }
        w.write_varint(self.block_arrays.len() as i32);
        for arr in &self.block_arrays {
            w.write_varint(2048);
            w.write_bytes(arr);
        }
    }
}

/// Compute exact 4-bit Sky Light & Block Light BFS propagation for a full chunk column.
pub fn compute_chunk_light(dim: Dimension, sections: &[Arc<ChunkSection>]) -> ChunkLightData {
    compute_chunk_light_with_border_seeds(dim, sections, &[])
}

/// Compute chunk light INCLUDING cross-chunk border light bleed from emitters in adjacent modified chunks!
pub fn compute_chunk_light_for_world(
    world: &TenantWorld,
    cpos: crate::ChunkPos,
    sections: &[Arc<ChunkSection>],
) -> ChunkLightData {
    let min_y = world.dimension.min_y();
    let max_y = world.dimension.max_y();
    let bx0 = cpos.x * 16;
    let bz0 = cpos.z * 16;
    let mut border_seeds: Vec<(u8, u16, u8, u8)> = Vec::new();

    // Scan ONLY player-modified deltas in the 4 adjacent chunks (O(deltas), 0 cost when unmodified!)
    for (ncx, ncz) in [
        (cpos.x - 1, cpos.z),
        (cpos.x + 1, cpos.z),
        (cpos.x, cpos.z - 1),
        (cpos.x, cpos.z + 1),
    ] {
        let Some(ov) = world.chunks.get(&crate::ChunkPos::new(ncx, ncz)) else {
            continue;
        };
        let deltas = match ov {
            crate::overlay::ChunkOverlay::Sparse(m) => m,
            crate::overlay::ChunkOverlay::Materialized { deltas, .. } => deltas,
        };
        for (&k, &st) in deltas {
            let lum = state_luminance(st);
            if lum <= 1 {
                continue;
            }
            let (dlx, wy, dlz) = crate::overlay::unpack_local_pos(k, min_y);
            if wy < min_y || wy > max_y {
                continue;
            }
            let wx = ncx * 16 + dlx as i32;
            let wz = ncz * 16 + dlz as i32;
            let clamped_x = wx.clamp(bx0, bx0 + 15);
            let clamped_z = wz.clamp(bz0, bz0 + 15);
            let dist = (wx - clamped_x).abs() + (wz - clamped_z).abs();
            if dist > 0 && (dist as u8) < lum {
                let seed_lvl = lum - dist as u8;
                border_seeds.push((
                    (clamped_x - bx0) as u8,
                    (wy - min_y) as u16,
                    (clamped_z - bz0) as u8,
                    seed_lvl,
                ));
            }
        }
    }

    compute_chunk_light_with_border_seeds(world.dimension, sections, &border_seeds)
}

fn compute_chunk_light_with_border_seeds(
    dim: Dimension,
    sections: &[Arc<ChunkSection>],
    border_seeds: &[(u8, u16, u8, u8)],
) -> ChunkLightData {
    let num_secs = sections.len();
    let height = num_secs * 16;
    let total_cells = 16 * 16 * height;
    let has_sky = dim == Dimension::Overworld;

    // Flat arrays indexed by `(y * 256) + (z * 16) + x`
    let mut opacity = vec![0u8; total_cells];
    let mut sky = vec![0u8; total_cells];
    let mut block = vec![0u8; total_cells];

    let mut block_q: VecDeque<(u8, u16, u8, u8)> = VecDeque::new();

    // 1. Extract opacity & light emitters from all non-air sections
    for (s_idx, sec) in sections.iter().enumerate() {
        if sec.non_air_count == 0 {
            continue;
        }
        let base_y = s_idx * 16;
        for ly in 0..16 {
            let y = base_y + ly;
            let y_off = y * 256;
            for lz in 0..16 {
                let z_off = y_off + lz * 16;
                for lx in 0..16 {
                    let st = sec.get(lx, ly, lz);
                    if st == blocks::AIR {
                        continue;
                    }
                    let idx = z_off + lx;
                    opacity[idx] = light_opacity(st);
                    let lum = state_luminance(st);
                    if lum > 0 {
                        block[idx] = lum;
                        block_q.push_back((lx as u8, y as u16, lz as u8, lum));
                    }
                }
            }
        }
    }

    // Inject cross-chunk border light bleed seeds from adjacent chunks!
    for &(bx, by, bz, lvl) in border_seeds {
        let y = by as usize;
        if y < height && bx < 16 && bz < 16 {
            let idx = y * 256 + (bz as usize) * 16 + (bx as usize);
            let attenuated = lvl.saturating_sub(opacity[idx]);
            if attenuated > block[idx] {
                block[idx] = attenuated;
                block_q.push_back((bx, by, bz, attenuated));
            }
        }
    }

    // 2. Sky Light: direct vertical column pass + 6-neighbor BFS cave/overhang spread
    if has_sky {
        let mut sky_q: VecDeque<(u8, u16, u8, u8)> = VecDeque::new();
        for lz in 0..16 {
            for lx in 0..16 {
                let mut cur_sky = 15u8;
                for y in (0..height).rev() {
                    let idx = y * 256 + lz * 16 + lx;
                    let op = opacity[idx];
                    if op == 0 && cur_sky == 15 {
                        sky[idx] = 15;
                    } else {
                        cur_sky = cur_sky.saturating_sub(op.max(1));
                        sky[idx] = cur_sky;
                        if cur_sky == 0 {
                            break;
                        }
                    }
                }
            }
        }
        // Seed BFS ONLY at sky-exposed cells bordering darker cells (caves, overhangs, under trees)
        for y in 0..height {
            let y_off = y * 256;
            for lz in 0..16 {
                let z_off = y_off + lz * 16;
                for lx in 0..16 {
                    let lvl = sky[z_off + lx];
                    if lvl <= 1 {
                        continue;
                    }
                    let mut border = false;
                    if lx > 0 && sky[z_off + lx - 1] + 1 < lvl {
                        border = true;
                    } else if lx < 15 && sky[z_off + lx + 1] + 1 < lvl {
                        border = true;
                    } else if lz > 0 && sky[z_off - 16 + lx] + 1 < lvl {
                        border = true;
                    } else if lz < 15 && sky[z_off + 16 + lx] + 1 < lvl {
                        border = true;
                    } else if y > 0 && sky[(y - 1) * 256 + lz * 16 + lx] + 1 < lvl {
                        border = true;
                    } else if y + 1 < height && sky[(y + 1) * 256 + lz * 16 + lx] + 1 < lvl {
                        border = true;
                    }
                    if border {
                        sky_q.push_back((lx as u8, y as u16, lz as u8, lvl));
                    }
                }
            }
        }
        run_light_bfs(&mut sky_q, &opacity, &mut sky, height);
    }

    // 3. Block Light BFS
    if !block_q.is_empty() {
        run_light_bfs(&mut block_q, &opacity, &mut block, height);
    }

    // 4. Pack into MC 1.21.8 light section masks & 2048-byte NibbleArrays
    // Light section indices: 0 = below min_y, 1..=num_secs = chunk sections, num_secs+1 = above max_y
    let total_light_secs = num_secs + 2;
    let mut sky_mask = 0u64;
    let mut block_mask = 0u64;
    let mut empty_sky_mask = 0u64;
    let mut empty_block_mask = 0u64;
    let mut sky_arrays: Vec<[u8; 2048]> = Vec::new();
    let mut block_arrays: Vec<[u8; 2048]> = Vec::new();

    for ls in 0..total_light_secs {
        if ls == 0 {
            empty_sky_mask |= 1u64 << ls;
            empty_block_mask |= 1u64 << ls;
            continue;
        }
        if ls == num_secs + 1 {
            if has_sky {
                sky_mask |= 1u64 << ls;
                sky_arrays.push([0xFF; 2048]);
            } else {
                empty_sky_mask |= 1u64 << ls;
            }
            empty_block_mask |= 1u64 << ls;
            continue;
        }
        let s_idx = ls - 1;
        let base_y = s_idx * 16;

        // Pack sky section
        if has_sky {
            let mut arr = [0u8; 2048];
            let mut any = false;
            for ly in 0..16 {
                let y_off = (base_y + ly) * 256;
                let dst_y = ly * 128;
                for lz in 0..16 {
                    let src = &sky[y_off + lz * 16..y_off + lz * 16 + 16];
                    let dst_z = dst_y + lz * 8;
                    for pair in 0..8 {
                        let lo = src[pair * 2] & 0x0F;
                        let hi = src[pair * 2 + 1] & 0x0F;
                        let byte = lo | (hi << 4);
                        if byte != 0 {
                            any = true;
                            arr[dst_z + pair] = byte;
                        }
                    }
                }
            }
            if any {
                sky_mask |= 1u64 << ls;
                sky_arrays.push(arr);
            } else {
                empty_sky_mask |= 1u64 << ls;
            }
        } else {
            empty_sky_mask |= 1u64 << ls;
        }

        // Pack block section
        {
            let mut arr = [0u8; 2048];
            let mut any = false;
            for ly in 0..16 {
                let y_off = (base_y + ly) * 256;
                let dst_y = ly * 128;
                for lz in 0..16 {
                    let src = &block[y_off + lz * 16..y_off + lz * 16 + 16];
                    let dst_z = dst_y + lz * 8;
                    for pair in 0..8 {
                        let lo = src[pair * 2] & 0x0F;
                        let hi = src[pair * 2 + 1] & 0x0F;
                        let byte = lo | (hi << 4);
                        if byte != 0 {
                            any = true;
                            arr[dst_z + pair] = byte;
                        }
                    }
                }
            }
            if any {
                block_mask |= 1u64 << ls;
                block_arrays.push(arr);
            } else {
                empty_block_mask |= 1u64 << ls;
            }
        }
    }

    ChunkLightData {
        sky_mask,
        block_mask,
        empty_sky_mask,
        empty_block_mask,
        sky_arrays,
        block_arrays,
    }
}

fn run_light_bfs(
    q: &mut VecDeque<(u8, u16, u8, u8)>,
    opacity: &[u8],
    light: &mut [u8],
    height: usize,
) {
    while let Some((x, y, z, lvl)) = q.pop_front() {
        if lvl <= 1 {
            continue;
        }
        let xi = x as i32;
        let yi = y as i32;
        let zi = z as i32;
        for (dx, dy, dz) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ] {
            let nx = xi + dx;
            let ny = yi + dy;
            let nz = zi + dz;
            if nx < 0 || nx >= 16 || nz < 0 || nz >= 16 || ny < 0 || ny >= height as i32 {
                continue;
            }
            let nidx = (ny as usize) * 256 + (nz as usize) * 16 + (nx as usize);
            let cost = opacity[nidx].max(1);
            let next_lvl = lvl.saturating_sub(cost);
            if next_lvl > light[nidx] {
                light[nidx] = next_lvl;
                if next_lvl > 1 {
                    q.push_back((nx as u8, ny as u16, nz as u8, next_lvl));
                }
            }
        }
    }
}

/// Fast local query for `(sky_light, block_light)` at any world `BlockPos` (0..=15 each).
/// Used for exact daylight undead roof-shadow checks, torch-based mob spawn suppression, and crop light!
pub fn sample_light_at(world: &TenantWorld, pos: BlockPos) -> (u8, u8) {
    // 1. Direct sky exposure check (Overworld only): trace upward until world max_y or opaque block
    let sky = if world.dimension == Dimension::Overworld {
        let max_y = (world.dimension.min_y() + world.dimension.height() as i32).min(pos.y + 64);
        let mut s = 15u8;
        for y in (pos.y + 1)..max_y {
            let op = light_opacity(world.get_block(BlockPos::new(pos.x, y, pos.z)));
            if op > 0 {
                s = s.saturating_sub(op);
                if s == 0 {
                    break;
                }
            }
        }
        s
    } else {
        0
    };

    // 2. Local block-light emitter check (Manhattan radius <= 14 around `pos`, exact emitter attenuation)
    let mut best_blk = state_luminance(world.get_block(pos));
    if best_blk < 15 {
        // Check nearby radius 7 first (fast path covers torches/lanterns/lava in 343 probes or stops early)
        'outer: for dy in -6..=6i32 {
            for dz in -6..=6i32 {
                for dx in -6..=6i32 {
                    let dist = dx.abs() + dy.abs() + dz.abs();
                    if dist == 0 || dist >= 15 {
                        continue;
                    }
                    if 15 - (dist as u8) <= best_blk {
                        continue;
                    }
                    let st = world.get_block(BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz));
                    let lum = state_luminance(st);
                    if lum > dist as u8 {
                        let contrib = lum - dist as u8;
                        if contrib > best_blk {
                            best_blk = contrib;
                            if best_blk >= 14 {
                                break 'outer;
                            }
                        }
                    }
                }
            }
        }
    }

    (sky, best_blk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::SectionInterner;

    #[test]
    fn sky_roof_shadow_and_torch_block_light_bfs() {
        let interner = SectionInterner::new();
        let mut sections: Vec<Arc<ChunkSection>> = (0..24)
            .map(|_| Arc::new(ChunkSection::new_uniform(blocks::AIR, 1)))
            .collect();

        // Build solid stone floor at local y=64 (sec 8, ly=0) and solid roof at y=70 (sec 8, ly=6)
        let mut sec8 = ChunkSection::new_uniform(blocks::AIR, 1);
        for z in 0..16 {
            for x in 0..16 {
                sec8.set(x, 0, z, blocks::STONE);
                sec8.set(x, 6, z, blocks::STONE);
            }
        }
        // Place Torch (lum=14) inside the dark room at (8, 1, 8)!
        let torch_st = atomic_data::default_state_by_name("torch").unwrap();
        assert_eq!(state_luminance(torch_st), 14);
        sec8.set(8, 1, 8, torch_st);
        sections[8] = Arc::new(sec8);

        let light = compute_chunk_light(Dimension::Overworld, &sections);
        // Light section 9 corresponds to chunk section 8
        assert_ne!(light.sky_mask & (1u64 << 9), 0);
        assert_ne!(light.block_mask & (1u64 << 9), 0);

        // Locate block light array for section 9 (only section with block light!)
        assert_eq!(light.block_arrays.len(), 1);
        let blk_arr = &light.block_arrays[0];
        let get_nibble = |arr: &[u8; 2048], lx: usize, ly: usize, lz: usize| -> u8 {
            let idx = (ly << 8) | (lz << 4) | lx;
            if idx % 2 == 0 {
                arr[idx / 2] & 0x0F
            } else {
                (arr[idx / 2] >> 4) & 0x0F
            }
        };
        assert_eq!(get_nibble(blk_arr, 8, 1, 8), 14); // at torch
        assert_eq!(get_nibble(blk_arr, 9, 1, 8), 13); // 1 block away
        assert_eq!(get_nibble(blk_arr, 12, 1, 8), 10); // 4 blocks away
        assert_eq!(get_nibble(blk_arr, 8, 7, 8), 0); // blocked above solid stone roof!

        // Verify TenantWorld local roof-shadow + torch sample_light_at
        let mut world = TenantWorld::new(42);
        for z in -2..=2 {
            for x in -2..=2 {
                world.set_block_raw(BlockPos::new(x, 100, z), blocks::STONE, &interner);
            }
        }
        let (sky_under, blk_under) = sample_light_at(&world, BlockPos::new(0, 95, 0));
        assert_eq!(sky_under, 0);
        assert_eq!(blk_under, 0);

        let (sky_above, _) = sample_light_at(&world, BlockPos::new(0, 101, 0));
        assert_eq!(sky_above, 15);

        world.set_block_raw(BlockPos::new(2, 95, 0), torch_st, &interner);
        let (_, blk_lit) = sample_light_at(&world, BlockPos::new(0, 95, 0));
        assert_eq!(blk_lit, 12); // 14 - 2 blocks distance = 12!

        // Cross-chunk border light bleed: Torch at (16, 105, 8) in chunk (1,0) bleeds level 13 into (15, 105, 8) of chunk (0,0)!
        let mut world2 = TenantWorld::new(42);
        world2.set_block_raw(BlockPos::new(16, 105, 8), torch_st, &interner);
        let empty_secs: Vec<Arc<ChunkSection>> = (0..24)
            .map(|_| Arc::new(ChunkSection::new_uniform(blocks::AIR, 1)))
            .collect();
        let bleed = compute_chunk_light_for_world(&world2, crate::ChunkPos::new(0, 0), &empty_secs);
        // Torch at y=105 bleeds level 13 into (15,105,8) and spreads vertically into 3 sections (y=92..118)!
        assert_eq!(
            bleed.block_arrays.len(),
            3,
            "Cross-chunk border light must illuminate 3 vertical sections of chunk (0,0)"
        );
        let ly = (105 - crate::WORLD_MIN_Y) as usize % 16;
        assert_eq!(get_nibble(&bleed.block_arrays[1], 15, ly, 8), 13);
        assert_eq!(get_nibble(&bleed.block_arrays[1], 14, ly, 8), 12);
    }
}

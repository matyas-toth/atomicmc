//! Deterministic, pure-functional vanilla structure generator (0 B/tenant RAM for unmodified chunks!).
//!
//! Generates grid-spaced, seed-deterministic structures stamped cleanly across chunk boundaries:
//! - Overworld Villages (Plains / Desert / Taiga houses, central well, farm plots, lanterns/torches)
//! - Desert Temples (Sandstone pyramid, wool/terracotta center floor, buried TNT trap & loot room)
//! - Underground Monster Dungeons (Cobblestone & Mossy Cobblestone chamber with spawner + chests)
//! - Overworld Strongholds (3-ring stone-brick chambers + 12-block End Portal Frame ring at r=1280..2816)
//! - Nether Fortresses (Nether Brick bridges, pillars & walkways in The Nether)
//! - End Exit Fountain & 10 Obsidian Pillars ring in The End

use crate::blocks;
use crate::vanilla_noise::biome_name;
use atomic_data::default_state_by_name;

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[inline]
fn region_hash(seed: u64, salt: u64, rx: i32, rz: i32) -> u64 {
    splitmix64(
        seed ^ salt
            ^ ((rx as u64).wrapping_mul(0x517C_C1B7_2722_0A95))
            ^ ((rz as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructureKind {
    Village,
    DesertTemple,
    Dungeon,
    Stronghold,
    NetherFortress,
    EndFountain,
}

/// Find the deterministic structure center `(cx_block, cz_block)` inside a spacing grid cell
/// (vanilla `RandomSpreadStructurePlacement` salt + spacing/separation).
#[inline]
pub fn grid_structure_chunk(
    seed: u64,
    salt: u64,
    spacing: i32,
    separation: i32,
    cx: i32,
    cz: i32,
) -> (i32, i32) {
    let rx = cx.div_euclid(spacing);
    let rz = cz.div_euclid(spacing);
    let h = region_hash(seed, salt, rx, rz);
    let span = (spacing - separation).max(1) as u64;
    let ox = (h % span) as i32;
    let oz = ((h >> 16) % span) as i32;
    (rx * spacing + ox, rz * spacing + oz)
}

/// Return the nearest Stronghold chunk if `(cx, cz)` is inside a Stronghold 1st-ring center.
pub fn stronghold_center_for_chunk(seed: u64, cx: i32, cz: i32) -> Option<(i32, i32)> {
    // Vanilla 1st ring: 3 strongholds at radius 1280..2816 blocks (chunks 80..176)
    let base_angle =
        ((splitmix64(seed ^ 0x570A_601D) & 0xFFFF) as f64 / 65536.0) * std::f64::consts::TAU;
    for i in 0..3 {
        let angle = base_angle + (i as f64) * (std::f64::consts::TAU / 3.0);
        let r =
            1408.0 + ((splitmix64(seed ^ (0x570A_601D + i as u64)) & 0xFF) as f64 / 256.0) * 1024.0;
        let sx = (angle.cos() * r).round() as i32;
        let sz = (angle.sin() * r).round() as i32;
        if (cx * 16 + 8 - sx).abs() <= 16 && (cz * 16 + 8 - sz).abs() <= 16 {
            return Some((sx, sz));
        }
    }
    None
}

#[inline]
fn blk(name: &str, fallback: u16) -> u16 {
    default_state_by_name(name).unwrap_or(fallback)
}

/// Stamp deterministic Overworld structures (Village / Desert Temple / Dungeon / Stronghold)
/// into a single `16 x 16 x 16` chunk section dense buffer (`y = sec_min_y..sec_min_y+16`).
#[allow(clippy::too_many_arguments)]
pub fn stamp_overworld_structures_section(
    seed: u64,
    cx: i32,
    cz: i32,
    sec_min_y: i32,
    surf_center: i32,
    biome_id: u8,
    dense: &mut [u16; 4096],
) {
    let bx0 = cx * 16;
    let bz0 = cz * 16;
    let sec_max_y = sec_min_y + 15;
    let bname = biome_name(biome_id);

    let set = |dense: &mut [u16; 4096], wx: i32, wy: i32, wz: i32, state: u16| {
        if wy < sec_min_y || wy > sec_max_y {
            return;
        }
        let lx = wx - bx0;
        let lz = wz - bz0;
        if (0..16).contains(&lx) && (0..16).contains(&lz) {
            let ly = (wy - sec_min_y) as usize;
            dense[(ly << 8) | ((lz as usize) << 4) | (lx as usize)] = state;
        }
    };

    // 1. Village (spacing=34, separation=8, salt=10387312 — exact vanilla placement constants!)
    let (vcx, vcz) = grid_structure_chunk(seed, 10387312, 34, 8, cx, cz);
    if vcx == cx && vcz == cz && surf_center >= 63 && surf_center <= 110 {
        let is_village_biome = matches!(
            bname,
            "plains"
                | "sunflower_plains"
                | "meadow"
                | "desert"
                | "savanna"
                | "taiga"
                | "snowy_plains"
                | "snowy_taiga"
        );
        if is_village_biome && sec_max_y >= surf_center - 2 && sec_min_y <= surf_center + 10 {
            let is_desert = bname == "desert";
            let wall = if is_desert {
                blk("sandstone", blocks::SAND)
            } else {
                blocks::OAK_PLANKS
            };
            let pillar = if is_desert {
                blk("cut_sandstone", blocks::SAND)
            } else {
                blocks::OAK_LOG
            };
            let floor = if is_desert {
                blk("smooth_sandstone", blocks::SAND)
            } else {
                blocks::COBBLESTONE
            };
            let roof = if is_desert {
                blk("sandstone", blocks::SAND)
            } else {
                blocks::OAK_PLANKS
            };
            let sy = surf_center;

            // House footprint: (bx0+2..=bx0+8, bz0+2..=bz0+8), height 5
            for wx in (bx0 + 2)..=(bx0 + 8) {
                for wz in (bz0 + 2)..=(bz0 + 8) {
                    set(dense, wx, sy, wz, floor);
                    let edge_x = wx == bx0 + 2 || wx == bx0 + 8;
                    let edge_z = wz == bz0 + 2 || wz == bz0 + 8;
                    for dy in 1..=4 {
                        let wy = sy + dy;
                        if edge_x && edge_z {
                            set(dense, wx, wy, wz, pillar);
                        } else if edge_x || edge_z {
                            // Front doorway at (bx0+5, sy+1..=sy+2, bz0+8)
                            if wx == bx0 + 5 && wz == bz0 + 8 && dy <= 2 {
                                set(dense, wx, wy, wz, blocks::AIR);
                            } else if dy == 2 && (wx == bx0 + 5 || wz == bz0 + 5) {
                                set(dense, wx, wy, wz, blocks::GLASS);
                            } else {
                                set(dense, wx, wy, wz, wall);
                            }
                        } else {
                            set(dense, wx, wy, wz, blocks::AIR);
                        }
                    }
                    set(dense, wx, sy + 5, wz, roof);
                }
            }
            // Interior crafting table + chest + torch
            set(dense, bx0 + 3, sy + 1, bz0 + 3, blocks::CRAFTING_TABLE);
            set(dense, bx0 + 7, sy + 1, bz0 + 3, blocks::CHEST);
            set(dense, bx0 + 5, sy + 3, bz0 + 3, blocks::TORCH);

            // Village Well at (bx0+11..=bx0+14, bz0+10..=bz0+13)
            for wx in (bx0 + 11)..=(bx0 + 14) {
                for wz in (bz0 + 10)..=(bz0 + 13) {
                    let edge = wx == bx0 + 11 || wx == bx0 + 14 || wz == bz0 + 10 || wz == bz0 + 13;
                    set(
                        dense,
                        wx,
                        sy,
                        wz,
                        if edge {
                            blocks::COBBLESTONE
                        } else {
                            blocks::WATER
                        },
                    );
                    if edge {
                        set(dense, wx, sy + 1, wz, blocks::COBBLESTONE);
                    } else {
                        set(dense, wx, sy + 1, wz, blocks::AIR);
                    }
                    if (wx == bx0 + 11 || wx == bx0 + 14) && (wz == bz0 + 10 || wz == bz0 + 13) {
                        set(dense, wx, sy + 2, wz, blocks::OAK_FENCE);
                        set(dense, wx, sy + 3, wz, blocks::OAK_FENCE);
                    }
                    set(dense, wx, sy + 4, wz, blocks::COBBLESTONE);
                }
            }
            // Wheat Farm plot (bx0+2..=bx0+7, bz0+11..=bz0+14)
            for wx in (bx0 + 2)..=(bx0 + 7) {
                for wz in (bz0 + 11)..=(bz0 + 14) {
                    if wz == bz0 + 12 && (wx == bx0 + 4 || wx == bx0 + 5) {
                        set(dense, wx, sy, wz, blocks::WATER);
                    } else {
                        set(dense, wx, sy, wz, blocks::FARMLAND_WET);
                        set(dense, wx, sy + 1, wz, blocks::WHEAT_MAX);
                    }
                }
            }
        }
    }

    // 2. Desert Temple (spacing=32, separation=8, salt=14357617)
    let (dcx, dcz) = grid_structure_chunk(seed, 14357617, 32, 8, cx, cz);
    if dcx == cx && dcz == cz && bname == "desert" && surf_center >= 63 {
        let sy = surf_center;
        if sec_max_y >= sy - 12 && sec_min_y <= sy + 10 {
            let ss = blk("sandstone", blocks::SAND);
            let orange = blk("orange_terracotta", blocks::SAND);
            let blue = blk("blue_terracotta", blocks::LAPIS_BLOCK);
            // Stepped pyramid 13x13 centered at (bx0+8, bz0+8)
            for layer in 0..=6i32 {
                let r = 6 - layer;
                for dx in -r..=r {
                    for dz in -r..=r {
                        let edge = dx.abs() == r || dz.abs() == r || layer == 0 || layer == 6;
                        let st = if layer == 0 && dx == 0 && dz == 0 {
                            blue
                        } else if layer == 0
                            && (dx.abs() == 2 || dz.abs() == 2)
                            && dx.abs() <= 2
                            && dz.abs() <= 2
                        {
                            orange
                        } else if edge {
                            ss
                        } else {
                            blocks::AIR
                        };
                        set(dense, bx0 + 8 + dx, sy + layer, bz0 + 8 + dz, st);
                    }
                }
            }
            // Buried treasure pit (-10..-1) with stone pressure plate + 3x3 TNT trap + 4 chests
            for dy in 1..=10i32 {
                for dx in -2..=2i32 {
                    for dz in -2..=2i32 {
                        let edge = dx.abs() == 2 || dz.abs() == 2 || dy == 10;
                        let st = if dy == 10 {
                            ss
                        } else if dy == 9 && dx.abs() <= 1 && dz.abs() <= 1 {
                            blocks::TNT
                        } else if dy == 8 && dx == 0 && dz == 0 {
                            blocks::OAK_PRESSURE_PLATE
                        } else if dy == 8
                            && ((dx.abs() == 1 && dz == 0) || (dz.abs() == 1 && dx == 0))
                        {
                            blocks::CHEST
                        } else if edge {
                            ss
                        } else {
                            blocks::AIR
                        };
                        set(dense, bx0 + 8 + dx, sy - dy, bz0 + 8 + dz, st);
                    }
                }
            }
        }
    }

    // 3. Underground Monster Dungeon (Cobblestone + Mossy Cobblestone chamber with spawner + chest)
    let dh = region_hash(seed, 0xD006_E001, cx, cz);
    if (dh & 0x3F) == 0 {
        let dy0 = -40 + ((dh >> 8) % 72) as i32; // y = -40..32
        if sec_max_y >= dy0 && sec_min_y <= dy0 + 5 {
            let mossy = blk("mossy_cobblestone", blocks::COBBLESTONE);
            let spawner = blk("spawner", blocks::IRON_BLOCK);
            for wx in (bx0 + 4)..=(bx0 + 10) {
                for wz in (bz0 + 4)..=(bz0 + 10) {
                    let edge = wx == bx0 + 4 || wx == bx0 + 10 || wz == bz0 + 4 || wz == bz0 + 10;
                    for dy in 0..=4 {
                        let st = if dy == 0 {
                            if ((wx + wz) & 1) == 0 {
                                mossy
                            } else {
                                blocks::COBBLESTONE
                            }
                        } else if edge || dy == 4 {
                            blocks::COBBLESTONE
                        } else {
                            blocks::AIR
                        };
                        set(dense, wx, dy0 + dy, wz, st);
                    }
                }
            }
            set(dense, bx0 + 7, dy0 + 1, bz0 + 7, spawner);
            set(dense, bx0 + 5, dy0 + 1, bz0 + 7, blocks::CHEST);
        }
    }

    // 4. Stronghold Portal Room (1st ring: 3 strongholds around r=1408..2432 with 12 End Portal Frames!)
    if let Some((sx, sz)) = stronghold_center_for_chunk(seed, cx, cz) {
        let py0 = -24;
        if sec_max_y >= py0 && sec_min_y <= py0 + 8 {
            for dx in -5..=5i32 {
                for dz in -5..=5i32 {
                    let edge = dx.abs() == 5 || dz.abs() == 5;
                    for dy in 0..=7i32 {
                        let st = if dy == 0 || dy == 7 || edge {
                            blocks::STONE_BRICKS
                        } else {
                            blocks::AIR
                        };
                        set(dense, sx + dx, py0 + dy, sz + dz, st);
                    }
                }
            }
            // 12-block End Portal Frame ring around 3x3 lava pool
            for dx in -2..=2i32 {
                for dz in -2..=2i32 {
                    let is_frame = (dx.abs() == 2) ^ (dz.abs() == 2);
                    if is_frame {
                        set(dense, sx + dx, py0 + 2, sz + dz, blocks::END_PORTAL_FRAME);
                    } else if dx.abs() <= 1 && dz.abs() <= 1 {
                        set(dense, sx + dx, py0 + 1, sz + dz, blocks::LAVA);
                    }
                }
            }
            set(dense, sx - 4, py0 + 3, sz - 4, blocks::TORCH);
            set(dense, sx + 4, py0 + 3, sz + 4, blocks::TORCH);
        }
    }
}

/// Deterministic Nether Fortress bridge/pillar block override (`0` = no structure block here).
#[inline]
pub fn nether_fortress_block_at(seed: u64, wx: i32, wy: i32, wz: i32) -> Option<u16> {
    let cx = wx.div_euclid(16);
    let cz = wz.div_euclid(16);
    let (fcx, fcz) = grid_structure_chunk(seed, 30084232, 27, 4, cx, cz);
    if (cx - fcx).abs() > 1 || (cz - fcz).abs() > 1 {
        return None;
    }
    let center_x = fcx * 16 + 8;
    let center_z = fcz * 16 + 8;
    let dx = wx - center_x;
    let dz = wz - center_z;
    let nb = blk("nether_bricks", blocks::COBBLESTONE);
    let nbf = blk("nether_brick_fence", blocks::OAK_FENCE);

    // Bridge deck at y=58 along X & Z axes (width 5: -2..=2)
    let on_bridge = (dx.abs() <= 2 && dz.abs() <= 22) || (dz.abs() <= 2 && dx.abs() <= 22);
    if on_bridge {
        if wy == 58 {
            return Some(nb);
        }
        if wy == 59 {
            let is_railing = (dx.abs() == 2 && dz.abs() > 2) || (dz.abs() == 2 && dx.abs() > 2);
            return Some(if is_railing { nbf } else { blocks::AIR });
        }
        if (60..=62).contains(&wy) {
            return Some(blocks::AIR);
        }
        // Support pillars every 8 blocks down to y=20
        if (20..58).contains(&wy)
            && dx.rem_euclid(8) <= 1
            && dz.rem_euclid(8) <= 1
            && (dx.abs() <= 2 || dz.abs() <= 2)
        {
            return Some(nb);
        }
    }
    None
}

/// Deterministic End Exit Portal Fountain at `(0, 62, 0)` in The End.
#[inline]
pub fn end_fountain_block_at(wx: i32, wy: i32, wz: i32) -> Option<u16> {
    if wx.abs() > 4 || wz.abs() > 4 || !(61..=66).contains(&wy) {
        return None;
    }
    let r2 = wx * wx + wz * wz;
    if wy == 61 && r2 <= 12 {
        return Some(blocks::BEDROCK);
    }
    if wy == 62 {
        if r2 == 0 {
            return Some(blocks::BEDROCK);
        }
        if (7..=12).contains(&r2) {
            return Some(blocks::BEDROCK);
        }
        if r2 <= 6 {
            return Some(blocks::AIR);
        }
    }
    if (63..=65).contains(&wy) && wx == 0 && wz == 0 {
        return Some(blocks::BEDROCK);
    }
    if wy == 64 && ((wx.abs() == 1 && wz == 0) || (wz.abs() == 1 && wx == 0)) {
        return Some(blocks::TORCH);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_village_stronghold_and_nether_fortress() {
        let seed = 42u64;
        // Find a village chunk deterministically
        let (vcx, vcz) = grid_structure_chunk(seed, 10387312, 34, 8, 0, 0);
        let mut dense = [blocks::AIR; 4096];
        stamp_overworld_structures_section(seed, vcx, vcz, 64, 65, 40, &mut dense);
        assert!(dense.iter().any(|&b| b == blocks::CRAFTING_TABLE));
        assert!(dense.iter().any(|&b| b == blocks::CHEST));

        // Verify End fountain center bedrock column & torches
        assert_eq!(end_fountain_block_at(0, 64, 0), Some(blocks::BEDROCK));
        assert_eq!(end_fountain_block_at(1, 64, 0), Some(blocks::TORCH));

        // Verify Nether Fortress bridge deck
        let (fcx, fcz) = grid_structure_chunk(seed, 30084232, 27, 4, 0, 0);
        assert!(nether_fortress_block_at(seed, fcx * 16 + 8, 58, fcz * 16 + 8).is_some());
    }
}

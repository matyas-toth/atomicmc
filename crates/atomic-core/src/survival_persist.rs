//! Lazy CoW Survival State Persistence (inventories, ender chests, vitals, XP, dimension,
//! chests, furnaces/blast/smokers, brewing stands, hoppers, Nether/End deltas).
//!
//! Stored in `<data_dir>/tenants/<host>/.atomic/survival.json` ONLY when modified,
//! preserving AtomicMC's ~58 B RAM / ~87 B disk dormant world baseline!

use crate::combat::PlayerVitals;
use crate::vanilla::block_entities::BlockEntities;
use crate::inventory::{
    BeaconState, BlockEntityState, BrewingStandState, ChestState, DispenserState, FurnaceState,
    HopperState, PlayerInventory, SerItem,
};
use crate::panel::tenant_root_dir;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPlayerSurvival {
    pub uuid: String,
    pub dimension: u8,
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub xp_total: i32,
    pub inventory: Vec<(u8, SerItem)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ender_chest: Vec<(u8, SerItem)>,
    /// Vanilla level/progress are independent of the total; `None` in pre-parity saves.
    #[serde(default)]
    pub xp_level: Option<i32>,
    #[serde(default)]
    pub xp_progress: Option<f32>,
    #[serde(default)]
    pub exhaustion: f32,
    /// `(effect id, amplifier, remaining ticks; -1 = infinite)`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<(u8, u8, i32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<crate::vanilla::attributes::AttrOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respawn: Option<crate::vanilla::respawn::RespawnConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Advancement, criterion, when it was met
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advancements: Vec<(String, String, i64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipes: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seen_credits: bool,
    #[serde(default)]
    pub warned: crate::vanilla::sculk::Warned,
    /// Kind and value of a statistic, and its count
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<(String, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SavedBlockEntity {
    Generic {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
    },
    Chest {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        slots: Vec<(u8, SerItem)>,
    },
    Furnace {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        #[serde(default)]
        station: u8,
        input: Option<SerItem>,
        fuel: Option<SerItem>,
        output: Option<SerItem>,
        lit_rem: u16,
        lit_tot: u16,
        cook_spent: u16,
        #[serde(default)]
        recipes: Vec<(u16, u16)>,
        #[serde(default)]
        cook_total: u16,
    },
    BrewingStand {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        slots: Vec<(u8, SerItem)>,
        brew_time: u16,
        fuel_charges: u8,
    },
    Hopper {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        slots: Vec<(u8, SerItem)>,
        #[serde(default)]
        cooldown: u8,
    },
    Dispenser {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        slots: Vec<(u8, SerItem)>,
    },
    ShulkerBox {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        slots: Vec<(u8, SerItem)>,
    },
    Beacon {
        dim: u8,
        x: i32,
        y: i32,
        z: i32,
        level: u8,
        primary_effect: i32,
        secondary_effect: i32,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TenantSurvivalSave {
    pub players: Vec<SavedPlayerSurvival>,
    pub block_entities: Vec<SavedBlockEntity>,
    pub nether_deltas: Vec<(i32, i32, i32, u16)>,
    pub end_deltas: Vec<(i32, i32, i32, u16)>,
    /// Non-player entities as vanilla SNBT (with `id`, `Pos`, `UUID`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<String>,
    /// Extra block-entity NBT `(dim, x, y, z, snbt)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_entity_extra: Vec<(u8, i32, i32, i32, String)>,
    /// Non-default game rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gamerules: Vec<(String, i32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_spawn: Option<(i32, i32, i32, f32)>,
    /// Chunks that got their first mobs: 32x32 bit maps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub populated: Vec<(u8, i32, i32, Vec<u32>)>,
    /// Random sequences of loot tables: name and state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequences: Vec<(String, u64, u64)>,
    /// Teams, boss bars, world border, force loaded chunks, scoreboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Box<crate::vanilla::server_state::ServerState>>,
}

pub fn load_survival_state(data_dir: &Path, host: &str) -> Option<TenantSurvivalSave> {
    let path = tenant_root_dir(data_dir, host)
        .join(".atomic")
        .join("survival.json");
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_survival_state(
    data_dir: &Path,
    host: &str,
    save: &TenantSurvivalSave,
) -> std::io::Result<()> {
    if save.players.is_empty()
        && save.block_entities.is_empty()
        && save.nether_deltas.is_empty()
        && save.end_deltas.is_empty()
    {
        return Ok(());
    }
    let dir = tenant_root_dir(data_dir, host).join(".atomic");
    fs::create_dir_all(&dir)?;
    let bytes = serde_json::to_vec(save).unwrap_or_default();
    fs::write(dir.join("survival.json"), bytes)
}

pub fn hydrate_block_entities(
    saved: &[SavedBlockEntity],
) -> BlockEntities {
    let mut map = BlockEntities::default();
    for entry in saved {
        match entry {
            SavedBlockEntity::Chest {
                dim,
                x,
                y,
                z,
                slots,
            } => {
                let mut ch = ChestState::default();
                for (idx, it) in slots {
                    if (*idx as usize) < 27 {
                        ch.slots[*idx as usize] = it.clone().into();
                    }
                }
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::Chest(ch),
                );
            }
            SavedBlockEntity::Furnace {
                dim,
                x,
                y,
                z,
                station,
                input,
                fuel,
                output,
                lit_rem,
                lit_tot,
                cook_spent,
                recipes,
                cook_total,
            } => {
                let f = FurnaceState {
                    station: *station,
                    input: input.clone().map(Into::into).unwrap_or(ItemStack::EMPTY),
                    fuel: fuel.clone().map(Into::into).unwrap_or(ItemStack::EMPTY),
                    output: output.clone().map(Into::into).unwrap_or(ItemStack::EMPTY),
                    lit_time_remaining: *lit_rem,
                    lit_total_time: *lit_tot,
                    cook_time_spent: *cook_spent,
                    cook_total_time: *cook_total,
                    recipes: recipes.clone(),
                };
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::Furnace(f),
                );
            }
            SavedBlockEntity::BrewingStand {
                dim,
                x,
                y,
                z,
                slots,
                brew_time,
                fuel_charges,
            } => {
                let mut bs = BrewingStandState {
                    slots: [ItemStack::EMPTY; 5],
                    brew_time: *brew_time,
                    fuel_charges: *fuel_charges,
                    ingredient: 0,
                };
                for (idx, it) in slots {
                    if (*idx as usize) < 5 {
                        bs.slots[*idx as usize] = it.clone().into();
                    }
                }
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::BrewingStand(bs),
                );
            }
            SavedBlockEntity::Hopper {
                dim,
                x,
                y,
                z,
                slots,
                cooldown,
            } => {
                let mut h = HopperState { cooldown: *cooldown, ..HopperState::default() };
                for (idx, it) in slots {
                    if (*idx as usize) < 5 {
                        h.slots[*idx as usize] = it.clone().into();
                    }
                }
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::Hopper(h),
                );
            }
            SavedBlockEntity::Dispenser {
                dim,
                x,
                y,
                z,
                slots,
            } => {
                let mut d = DispenserState::default();
                for (idx, it) in slots {
                    if (*idx as usize) < 9 {
                        d.slots[*idx as usize] = it.clone().into();
                    }
                }
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::Dispenser(d),
                );
            }
            SavedBlockEntity::ShulkerBox {
                dim,
                x,
                y,
                z,
                slots,
            } => {
                let mut ch = ChestState::default();
                for (idx, it) in slots {
                    if (*idx as usize) < 27 {
                        ch.slots[*idx as usize] = it.clone().into();
                    }
                }
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::ShulkerBox(ch),
                );
            }
            SavedBlockEntity::Generic { dim, x, y, z } => {
                map.insert((Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)), BlockEntityState::Generic);
            }
            SavedBlockEntity::Beacon {
                dim,
                x,
                y,
                z,
                level,
                primary_effect,
                secondary_effect,
            } => {
                map.insert(
                    (Dimension::from_u8(*dim), BlockPos::new(*x, *y, *z)),
                    BlockEntityState::Beacon(BeaconState { level: *level, ..BeaconState::new(*primary_effect, *secondary_effect) }),
                );
            }
        }
    }
    map
}

pub fn serialize_block_entities(
    map: &BlockEntities,
) -> Vec<SavedBlockEntity> {
    let mut out = Vec::with_capacity(map.len());
    for ((dim, pos), state) in map.ordered() {
        match state {
            BlockEntityState::Chest(ch) => {
                let slots: Vec<(u8, SerItem)> = ch
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| (i as u8, (*s).into()))
                    .collect();
                out.push(SavedBlockEntity::Chest {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                });
            }
            BlockEntityState::Furnace(f) => {
                out.push(SavedBlockEntity::Furnace {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    station: f.station,
                    input: (!f.input.is_empty()).then(|| f.input.into()),
                    fuel: (!f.fuel.is_empty()).then(|| f.fuel.into()),
                    output: (!f.output.is_empty()).then(|| f.output.into()),
                    lit_rem: f.lit_time_remaining,
                    lit_tot: f.lit_total_time,
                    cook_spent: f.cook_time_spent,
                    recipes: f.recipes.clone(),
                    cook_total: f.cook_total_time,
                });
            }
            BlockEntityState::BrewingStand(bs) => {
                let slots: Vec<(u8, SerItem)> = bs
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| (i as u8, (*s).into()))
                    .collect();
                out.push(SavedBlockEntity::BrewingStand {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                    brew_time: bs.brew_time,
                    fuel_charges: bs.fuel_charges,
                });
            }
            BlockEntityState::Hopper(h) => {
                let slots: Vec<(u8, SerItem)> = h
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| (i as u8, (*s).into()))
                    .collect();
                out.push(SavedBlockEntity::Hopper {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                    cooldown: h.cooldown,
                });
            }
            BlockEntityState::Dispenser(d) => {
                let slots: Vec<(u8, SerItem)> = d
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| (i as u8, (*s).into()))
                    .collect();
                out.push(SavedBlockEntity::Dispenser {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                });
            }
            BlockEntityState::ShulkerBox(ch) => {
                let slots: Vec<(u8, SerItem)> = ch
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| (i as u8, (*s).into()))
                    .collect();
                out.push(SavedBlockEntity::ShulkerBox {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                });
            }
            BlockEntityState::Beacon(b) => {
                out.push(SavedBlockEntity::Beacon {
                    dim: dim as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    level: b.level,
                    primary_effect: b.primary_effect,
                    secondary_effect: b.secondary_effect,
                });
            }
            BlockEntityState::Generic => out.push(SavedBlockEntity::Generic {
                dim: dim as u8,
                x: pos.x,
                y: pos.y,
                z: pos.z,
            }),
        }
    }
    out
}

pub fn build_player_survival_record(
    uuid: Uuid,
    dim: Dimension,
    vitals: &PlayerVitals,
    inv: &PlayerInventory,
    attributes: &[crate::vanilla::attributes::AttrOverride],
    respawn: Option<crate::vanilla::respawn::RespawnConfig>,
    tags: &[String],
    adv: &crate::vanilla::advancements::Progress,
    warned: crate::vanilla::sculk::Warned,
) -> SavedPlayerSurvival {
    let ender_chest = inv
        .ender_chest
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_empty())
        .map(|(i, s)| (i as u8, (*s).into()))
        .collect();
    SavedPlayerSurvival {
        uuid: uuid.to_string(),
        dimension: dim as u8,
        health: vitals.health,
        food: vitals.food,
        saturation: vitals.saturation,
        xp_total: vitals.xp_total,
        inventory: inv.to_sparse_vec(),
        ender_chest,
        xp_level: Some(vitals.xp_level),
        xp_progress: Some(vitals.xp_progress),
        exhaustion: vitals.exhaustion,
        effects: vitals
            .effects
            .list
            .iter()
            .map(|e| (e.effect_id, e.amplifier, e.duration_ticks))
            .collect(),
        attributes: attributes.to_vec(),
        respawn,
        tags: tags.to_vec(),
        advancements: adv.save(),
        recipes: adv.recipes.iter().map(|r| r.to_string()).collect(),
        seen_credits: adv.seen_credits,
        warned,
        stats: adv.stats.save(),
    }
}

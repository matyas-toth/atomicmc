//! Lazy CoW Survival State Persistence (inventories, ender chests, vitals, XP, dimension,
//! chests, furnaces/blast/smokers, brewing stands, hoppers, Nether/End deltas).
//!
//! Stored in `<data_dir>/tenants/<host>/.atomic/survival.json` ONLY when modified,
//! preserving AtomicMC's ~58 B RAM / ~87 B disk dormant world baseline!

use crate::combat::PlayerVitals;
use crate::vanilla::block_entities::BlockEntitySnapshot;
use crate::worlds::load::key;
use crate::worlds::save::WorldSnapshot;
use crate::vanilla::nbt::{to_snbt, Compound, Tag};
use crate::inventory::{
    BeaconState, BlockEntityState, BrewingStandState, ChestState, DispenserState, FurnaceState,
    HopperState, PlayerInventory, SerItem,
};
use crate::panel::tenant_root_dir;
use crate::reload::Away;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::{Dimension, World};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPlayerSurvival {
    pub uuid: String,
    pub dimension: Dimension,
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
    /// `abilities.flying`
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flying: bool,
    #[serde(default)]
    pub warned: crate::vanilla::sculk::Warned,
    /// SNBT of who sits on the left and the right shoulder
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shoulders: Vec<Option<String>>,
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
    /// Sections with many changes: kind of the dimension, and the sections in Base64.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<(u8, String)>,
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
    /// The terrain of the first World is not generated any more; this is what there was when that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub land: Option<Vec<crate::features::Row>>,
    /// Random sequences of loot tables: name and state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequences: Vec<(String, u64, u64)>,
    /// Teams, boss bars, world border, force loaded chunks, scoreboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Box<crate::vanilla::server_state::ServerState>>,
    /// Who has to wait before they can click an NPC or a hologram again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rests: Vec<crate::scene::clicks::SavedRests>,
    /// Redstone, liquids and pistons that were not finished, by the kind of their dimension.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<(u8, atomic_world::running::Running)>,
}

/// What a world hands over to be saved, as it was cheapest to copy.
#[derive(Default)]
pub struct SurvivalSnapshot {
    pub players: Vec<Arc<SavedPlayerSurvival>>,
    pub block_entities: BlockEntitySnapshot,
    pub entities: Vec<Compound>,
    pub block_entity_extra: Vec<((Dimension, BlockPos), Compound)>,
    /// Sections with many changes, by the kind of the dimension.
    pub sections: Vec<(u8, Vec<(atomic_world::ChunkPos, u8, atomic_world::overlay::Patch)>)>,
    /// Everything else as it is saved.
    pub rest: TenantSurvivalSave,
    /// The Worlds beside the first one, which have files of their own.
    pub more_worlds: Vec<WorldSnapshot>,
}

impl SurvivalSnapshot {
    /// Bring over a World that this one left out from an older one that was not written.
    pub(crate) fn carry(&mut self, w: WorldSnapshot, old: &mut SurvivalSnapshot) {
        self.block_entities.carry(w.world, &mut old.block_entities);
        self.block_entity_extra.extend(old.block_entity_extra.extract_if(.., |(k, _)| k.0.world == w.world));
        self.more_worlds.push(w);
    }

    /// The save of the Instance with its first World, and what is needed to write the other ones.
    pub fn into_save(self) -> TenantSurvivalSave {
        self.split().0
    }

    /// Write everything.
    pub(crate) fn write(self, data_dir: &Path, host: &str, known: &mut FxHashMap<PathBuf, u64>, away: Option<&Away>) -> std::io::Result<()> {
        let mut own = self;
        let more = std::mem::take(&mut own.more_worlds);
        let extra: Vec<((Dimension, BlockPos), String)> = if more.is_empty() {
            Vec::new()
        } else {
            let of_others = own.block_entity_extra.iter().filter(|((d, _), _)| !d.world.is_first());
            of_others.map(|(k, c)| (*k, to_snbt(&Tag::Compound(c.clone())))).collect()
        };
        let (save, block_entities) = own.split();
        let save_it = || {
            let place = away.map_or_else(|| data_dir.to_owned(), |a| a.place(host, data_dir));
            let top = away.and_then(Away::top).filter(|top| place.starts_with(top));
            save_survival_state(&place, host, &save, top)
        };
        let mut done = save_it();
        if done.is_err() {
            // Somebody may be moving the folder in this moment.
            std::thread::sleep(std::time::Duration::from_millis(50));
            done = save_it();
        }
        if away.is_some_and(|a| a.bring_worlds(host)) {
            // Other files are there now.
            known.clear();
        }
        let elsewhere = away.map(|a| (a, a.worlds(host)));
        // One broken folder does not keep the others from being saved.
        for world in more {
            let known = known.entry(world.folder.clone()).or_default();
            done = world.write(&block_entities, &extra, known, elsewhere.as_ref().map(|(a, w)| (*a, w.as_path()))).and(done);
        }
        done
    }

    fn split(self) -> (TenantSurvivalSave, BlockEntitySnapshot) {
        let save = TenantSurvivalSave {
            players: self.players.into_iter().map(Arc::unwrap_or_clone).collect(),
            block_entities: serialize_block_entities(&self.block_entities, World::FIRST),
            entities: self.entities.into_iter().map(|c| to_snbt(&Tag::Compound(c))).collect(),
            block_entity_extra: self
                .block_entity_extra
                .into_iter()
                .filter(|((d, _), _)| d.world.is_first())
                .map(|((d, p), c)| (d.kind as u8, p.x, p.y, p.z, to_snbt(&Tag::Compound(c))))
                .collect(),
            sections: self
                .sections
                .into_iter()
                .map(|(kind, l)| (kind, crate::files::encode_base64(&atomic_world::bulk::encode_sections(&l))))
                .collect(),
            ..self.rest
        };
        (save, self.block_entities)
    }
}

pub fn load_survival_state(data_dir: &Path, host: &str) -> Option<TenantSurvivalSave> {
    let path = tenant_root_dir(data_dir, host)
        .join(".atomic")
        .join("survival.json");
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Like `create_dir_all`, but fails if `top` is not there.
fn make_below(top: &Path, dir: &Path) -> std::io::Result<()> {
    let missing: Vec<&Path> = dir.ancestors().take_while(|d| *d != top).collect();
    missing.into_iter().rev().try_for_each(|d| match fs::create_dir(d) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        done => done,
    })
}

/// A folder `top` that is not there stays away: whoever moved it does not get a second one in its old place.
pub fn save_survival_state(
    data_dir: &Path,
    host: &str,
    save: &TenantSurvivalSave,
    top: Option<&Path>,
) -> std::io::Result<()> {
    let dir = tenant_root_dir(data_dir, host).join(".atomic");
    if save.players.is_empty()
        && save.block_entities.is_empty()
        && save.nether_deltas.is_empty()
        && save.end_deltas.is_empty()
        && save.sections.is_empty()
        && save.land.is_none()
        && save.running.is_empty()
        && !dir.join("survival.json").exists()
    {
        return Ok(());
    }
    match top {
        Some(top) => make_below(top, &dir)?,
        None => fs::create_dir_all(&dir)?,
    }
    let bytes = serde_json::to_vec(save)?;
    // Never leave half a file behind: it has everybody's inventory.
    let (path, temp) = (dir.join("survival.json"), dir.join("survival.json.tmp"));
    fs::write(&temp, &bytes)?;
    fs::rename(&temp, &path).or_else(|_| {
        // Windows refuses while another program looks at the file.
        fs::write(&path, &bytes)?;
        fs::remove_file(&temp)
    })
}

/// Block entities of a World from its save.
pub fn hydrate_block_entities(saved: &[SavedBlockEntity], world: World) -> Vec<((Dimension, BlockPos), BlockEntityState)> {
    let mut map = Vec::with_capacity(saved.len());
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::Chest(ch)));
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::Furnace(f)));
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::BrewingStand(bs)));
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::Hopper(h)));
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::Dispenser(d)));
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::ShulkerBox(ch)));
            }
            SavedBlockEntity::Generic { dim, x, y, z } => {
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::Generic));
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
                map.push((key(world, *dim, *x, *y, *z), BlockEntityState::Beacon(BeaconState { level: *level, ..BeaconState::new(*primary_effect, *secondary_effect) })));
            }
        }
    }
    map
}

/// Block entities of one World to be saved.
pub fn serialize_block_entities(all: &BlockEntitySnapshot, world: World) -> Vec<SavedBlockEntity> {
    let mut out = Vec::new();
    for ((dim, pos), state) in all.ordered().filter(|((d, _), _)| d.world == world) {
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
                    dim: dim.kind as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                });
            }
            BlockEntityState::Furnace(f) => {
                out.push(SavedBlockEntity::Furnace {
                    dim: dim.kind as u8,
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
                    dim: dim.kind as u8,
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
                    dim: dim.kind as u8,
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
                    dim: dim.kind as u8,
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
                    dim: dim.kind as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    slots,
                });
            }
            BlockEntityState::Beacon(b) => {
                out.push(SavedBlockEntity::Beacon {
                    dim: dim.kind as u8,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    level: b.level,
                    primary_effect: b.primary_effect,
                    secondary_effect: b.secondary_effect,
                });
            }
            BlockEntityState::Generic => out.push(SavedBlockEntity::Generic {
                dim: dim.kind as u8,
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
    shoulders: Option<&crate::vanilla::shoulders::Shoulders>,
    flying: bool,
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
        dimension: dim,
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
        flying,
        warned,
        shoulders: shoulders.map(|s| s.save()).unwrap_or_default(),
        stats: adv.stats.save(),
    }
}

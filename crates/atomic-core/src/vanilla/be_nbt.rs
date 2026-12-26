//! Loading block entities from NBT: `/setblock` and `/fill` with data, `/data merge block`,
//! structures and features placed in a running world.

use super::cmd_data::item_from_nbt;
use super::cmd_loot::slots_mut;
use super::cmd_world::{default_block_entity, default_block_entity_extra};
use super::nbt::{parse_snbt_compound, Compound, Tag};
use crate::inventory::BlockEntityState;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::BlockClass as C;
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;

/// Keys a block entity keeps in `block_entity_extra`; the rest is dropped like vanilla does.
pub fn kept_keys(state: u16) -> Vec<&'static str> {
    let name = atomic_data::block_def_for_state(state).name;
    let c = atomic_data::block_class(state);
    let mut k: Vec<&'static str> = match name {
        n if n.ends_with("_sign") => vec!["front_text", "back_text", "is_waxed"],
        n if n.ends_with("_banner") => vec!["patterns", "CustomName"],
        n if n.ends_with("_skull") || n.ends_with("_head") => vec!["profile", "note_block_sound", "custom_name"],
        "spawner" => vec![
            "Delay", "MinSpawnDelay", "MaxSpawnDelay", "SpawnCount", "MaxNearbyEntities", "RequiredPlayerRange", "SpawnRange", "SpawnData",
            "SpawnPotentials",
        ],
        "trial_spawner" => vec!["normal_config", "ominous_config", "required_player_range", "target_cooldown_length", "spawn_data"],
        "vault" => vec!["config", "server_data", "shared_data"],
        "beehive" | "bee_nest" => vec!["bees", "flower_pos"],
        "suspicious_sand" | "suspicious_gravel" => vec!["item", "LootTable", "LootTableSeed"],
        "campfire" | "soul_campfire" => vec!["Items", "CookingTimes", "CookingTotalTimes"],
        "chiseled_bookshelf" => vec!["Items", "last_interacted_slot"],
        "crafter" => vec!["Items", "disabled_slots", "CustomName", "lock", "LootTable", "LootTableSeed"],
        "comparator" => vec!["OutputSignal"],
        "conduit" => vec!["Target"],
        "creaking_heart" => vec!["creaking"],
        "decorated_pot" => vec!["sherds", "item", "LootTable", "LootTableSeed"],
        "jigsaw" => vec!["name", "target", "pool", "final_state", "joint", "placement_priority", "selection_priority"],
        "jukebox" => vec!["RecordItem"],
        "lectern" => vec!["Book", "Page"],
        "sculk_sensor" | "calibrated_sculk_sensor" => vec!["last_vibration_frequency", "listener"],
        "sculk_shrieker" => vec!["warning_level", "listener"],
        "end_gateway" => vec!["Age", "exit_portal", "ExactTeleport"],
        "enchanting_table" => vec!["CustomName"],
        "command_block" | "chain_command_block" | "repeating_command_block" => {
            vec!["Command", "SuccessCount", "CustomName", "TrackOutput", "LastOutput", "UpdateLastExecution", "LastExecution", "powered", "conditionMet", "auto"]
        }
        "structure_block" => vec![
            "name", "author", "metadata", "posX", "posY", "posZ", "sizeX", "sizeY", "sizeZ", "rotation", "mirror", "mode", "ignoreEntities",
            "strict", "powered", "showair", "showboundingbox", "integrity", "seed",
        ],
        _ => vec!["CustomName", "lock", "LootTable", "LootTableSeed"],
    };
    if c == C::BedBlock {
        k.clear();
    }
    k
}

/// Block entity of a state loaded with `nbt`; the second part goes to `block_entity_extra`.
pub fn load(state: u16, nbt: &Compound) -> Option<(BlockEntityState, Option<Compound>)> {
    let mut be = default_block_entity(state)?;
    let keep = kept_keys(state);
    if let Some(Tag::List(l)) = nbt.get("Items").filter(|_| !keep.contains(&"Items")) {
        let mut slots = slots_mut(&mut be);
        for i in l.iter().filter_map(Tag::as_compound) {
            let k = i.get("Slot").and_then(Tag::as_f64).unwrap_or(0.0) as i32 & 255;
            if let (Some(s), Some(item)) = (slots.get_mut(k as usize), item_from_nbt(i)) {
                **s = item;
            }
        }
    }
    let num = |k: &str| nbt.get(k).and_then(Tag::as_f64);
    match &mut be {
        BlockEntityState::Furnace(f) => {
            f.lit_time_remaining = num("lit_time_remaining").unwrap_or(0.0) as u16;
            f.lit_total_time = num("lit_total_time").unwrap_or(0.0) as u16;
            f.cook_time_spent = num("cooking_time_spent").unwrap_or(0.0) as u16;
            f.cook_total_time = num("cooking_total_time").unwrap_or(0.0) as u16;
            if let Some(Tag::Compound(r)) = nbt.get("RecipesUsed") {
                let all = atomic_world::vdata::require("cooking_recipes");
                let used = r.0.iter().filter_map(|(k, n)| {
                    let input = all[k.trim_start_matches("minecraft:")][f.station as usize].as_str()?;
                    Some((atomic_data::item_id_by_name(input)?, n.as_f64()? as u16))
                });
                f.recipes = used.collect();
            }
        }
        BlockEntityState::BrewingStand(b) => {
            b.brew_time = num("BrewTime").unwrap_or(0.0) as u16;
            b.fuel_charges = num("Fuel").unwrap_or(0.0) as u8;
            if b.brew_time > 0 {
                b.ingredient = b.slots[3].item_id;
            }
        }
        BlockEntityState::Hopper(h) => h.cooldown = num("TransferCooldown").unwrap_or(0.0).max(0.0) as u8,
        BlockEntityState::Beacon(b) => {
            let effect = |k: &str| {
                let n = nbt.get(k).and_then(Tag::as_str)?;
                let n = n.strip_prefix("minecraft:").unwrap_or(n);
                atomic_data::STATUS_EFFECTS.iter().find(|d| d.name == n).map(|d| d.id as i32)
            };
            b.level = num("Levels").unwrap_or(0.0).clamp(0.0, 4.0) as u8;
            b.primary_effect = effect("primary_effect").unwrap_or(-1);
            b.secondary_effect = effect("secondary_effect").unwrap_or(-1);
        }
        _ => {}
    }
    let mut extra = default_block_entity_extra(state).unwrap_or_default();
    for (k, v) in nbt.0.iter().filter(|(k, _)| keep.contains(&k.as_str())) {
        extra.put(k.clone(), v.clone());
    }
    if atomic_data::block_def_for_state(state).name == "chain_command_block" && nbt.get("auto").is_none() {
        extra.put("auto", Tag::Byte(0));
    }
    if atomic_data::block_def_for_state(state).name == "spawner" {
        for (k, d) in [
            ("Delay", 20),
            ("MinSpawnDelay", 200),
            ("MaxSpawnDelay", 800),
            ("SpawnCount", 4),
            ("MaxNearbyEntities", 6),
            ("RequiredPlayerRange", 16),
            ("SpawnRange", 4),
        ] {
            let v = extra.get(k).and_then(Tag::as_f64).map_or(d, |v| v as i16);
            extra.put(k, Tag::Short(v));
        }
        if extra.get("SpawnPotentials").is_none() {
            let mut one = Compound::new();
            let empty = || {
                let mut c = Compound::new();
                c.put("entity", Tag::Compound(Compound::new()));
                Tag::Compound(c)
            };
            one.put("data", extra.get("SpawnData").cloned().unwrap_or_else(empty));
            one.put("weight", Tag::Int(1));
            extra.put("SpawnPotentials", Tag::List(vec![Tag::Compound(one)]));
        }
    }
    // Item lists go through the item codec: full ids, unknown items gone.
    if let Some(Tag::List(l)) = extra.get("Items") {
        let l = l.iter().filter_map(Tag::as_compound).filter_map(|c| {
            let mut n = Compound::new();
            n.put("Slot", Tag::Byte(c.get("Slot").and_then(Tag::as_f64).unwrap_or(0.0) as i8));
            n.0.extend(super::entity_nbt::item_nbt(&item_from_nbt(c)?).0);
            Some(Tag::Compound(n))
        });
        let l = Tag::List(l.collect());
        extra.put("Items", l);
    }
    Some((be, (!extra.is_empty()).then_some(extra)))
}

impl TenantRuntime {
    /// Give the block at `pos` the block entity described by `nbt`.
    pub(crate) fn set_block_entity(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, nbt: &Compound) -> bool {
        let st = g.world_for_mut(dim).get_block(pos);
        let was = self.command_block_auto(g, dim, pos);
        let Some((be, extra)) = load(st, nbt) else { return false };
        let food = atomic_data::block_class(st) == C::CampfireBlock && matches!(nbt.get("Items"), Some(Tag::List(l)) if !l.is_empty());
        g.block_entities.insert((dim, pos), be);
        match extra {
            Some(e) => g.block_entity_extra.insert((dim, pos), e),
            None => g.block_entity_extra.remove(&(dim, pos)),
        };
        if food {
            g.campfires.insert((dim, pos));
        }
        g.survival_dirty = true;
        let interner = self.interner.clone();
        self.block_entity_changed_locked(g, dim, pos, &interner);
        self.command_block_loaded(g, dim, pos, was, &interner);
        true
    }

    /// Block entities and entities that came with a feature, tree or structure.
    pub(crate) fn adopt_placed(&self, g: &mut TenantInner, dim: Dimension, extra: atomic_world::live::Extra) {
        for b in extra.block_entities {
            if let Ok(c) = parse_snbt_compound(&b.nbt) {
                self.set_block_entity(g, dim, b.pos, &c);
            }
        }
        for e in extra.entities {
            let mut c = parse_snbt_compound(&e.nbt).unwrap_or_default();
            c.put("PersistenceRequired", Tag::Byte(1));
            let name = e.id.strip_prefix("minecraft:").unwrap_or(&e.id).to_string();
            self.summon_entity(g, dim, &name, (e.pos[0], e.pos[1], e.pos[2]), &c);
        }
    }
}

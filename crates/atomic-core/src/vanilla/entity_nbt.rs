//! Vanilla NBT views of AtomicMC entities, items and block entities (for `/data get` & friends).
//!
//! Field names, tag types and insertion order follow 1.21.8 `saveWithoutId` /
//! `addAdditionalSaveData` / `ItemStack.CODEC`. Only state AtomicMC actually simulates is
//! emitted; anything it does not model is simply absent (so a query for it fails honestly).

use atomic_protocol::items::ItemStack;
use uuid::Uuid;

use super::nbt::{Compound, Tag};
use crate::inventory::BlockEntityState;
use crate::tenant::TenantInner;

/// `UUIDUtil.CODEC`: int array of 4 (most significant first).
pub fn uuid_tag(u: Uuid) -> Tag {
    let b = u.as_u128();
    Tag::IntArray(vec![(b >> 96) as i32, (b >> 64) as i32, (b >> 32) as i32, b as i32])
}

/// `ItemStack.CODEC` (`id`, `count`, then `components` patch when non-default).
pub fn item_nbt(stack: &ItemStack) -> Compound {
    let mut c = Compound::new();
    let def = atomic_data::item_def(stack.item_id.max(0) as u16);
    c.put("id", Tag::String(format!("minecraft:{}", def.name)));
    c.put("count", Tag::Int(stack.count as i32));
    let mut comps = Compound::new();
    if let Some(name) = stack.custom_name() {
        comps.put("minecraft:custom_name", super::server_state::name_tag(&name));
    }
    if stack.damage > 0 {
        comps.put("minecraft:damage", Tag::Int(stack.damage as i32));
    }
    let ench = stack.all_enchantments();
    if !ench.is_empty() {
        let mut m = Compound::new();
        for (id, lvl) in ench {
            if let Some(e) = atomic_data::ENCHANTMENTS.iter().find(|e| e.id == id) {
                m.put(format!("minecraft:{}", e.name), Tag::Int(lvl as i32));
            }
        }
        comps.put("minecraft:enchantments", Tag::Compound(m));
    }
    let stored = stack.all_stored_enchantments();
    if !stored.is_empty() {
        let mut m = Compound::new();
        for (id, lvl) in stored {
            if let Some(e) = atomic_data::ENCHANTMENTS.iter().find(|e| e.id == id) {
                m.put(format!("minecraft:{}", e.name), Tag::Int(lvl as i32));
            }
        }
        comps.put("minecraft:stored_enchantments", Tag::Compound(m));
    }
    if let Some(pid) = stack.potion() {
        if let Some(p) = atomic_data::POTIONS.iter().find(|p| p.id == pid) {
            let mut pc = Compound::new();
            pc.put("potion", Tag::String(format!("minecraft:{}", p.name)));
            comps.put("minecraft:potion_contents", Tag::Compound(pc));
        }
    }
    if stack.repair_cost() > 0 {
        comps.put("minecraft:repair_cost", Tag::Int(stack.repair_cost() as i32));
    }
    if stack.is_unbreakable() {
        comps.put("minecraft:unbreakable", Tag::Compound(Compound::new()));
    }
    if let Some(rgb) = stack.dyed_color() {
        comps.put("minecraft:dyed_color", Tag::Int(rgb as i32));
    }
    if let Some(x) = stack.extra() {
        if !x.stew_effects.is_empty() {
            let list = x.stew_effects.iter().map(|(e, t)| {
                let mut o = Compound::new();
                let name = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == *e).map_or("", |d| d.name);
                o.put("id", Tag::String(format!("minecraft:{name}")));
                if *t != 160 {
                    o.put("duration", Tag::Int(*t));
                }
                Tag::Compound(o)
            });
            comps.put("minecraft:suspicious_stew_effects", Tag::List(list.collect()));
        }
        if !x.container_items.is_empty() {
            let list = x.container_items.iter().map(|i| {
                let mut o = Compound::new();
                o.put("slot", Tag::Int(i.slot as i32));
                o.put("item", Tag::Compound(item_nbt(&i.item)));
                Tag::Compound(o)
            });
            comps.put("minecraft:container", Tag::List(list.collect()));
        }
        if !x.charged.is_empty() {
            let list = x.charged.iter().map(|i| Tag::Compound(item_nbt(&i.item)));
            comps.put("minecraft:charged_projectiles", Tag::List(list.collect()));
        }
        for (k, v) in &x.components {
            if let Some(gone) = k.strip_prefix('!') {
                comps.put(format!("!minecraft:{gone}"), Tag::Compound(Compound::new()));
                continue;
            }
            if k == "damage" && stack.damage > 0 {
                continue;
            }
            let v = match super::nbt::parse_snbt(v) {
                Ok(Tag::String(s)) if !v.starts_with(['"', '\'']) => Tag::String(format!("minecraft:{s}")),
                Ok(t) => t,
                Err(_) => Tag::String(format!("minecraft:{v}")),
            };
            comps.put(format!("minecraft:{k}"), v);
        }
    }
    for (k, v) in comps.0.iter_mut() {
        *v = super::components::canonical(k.trim_start_matches("minecraft:"), std::mem::replace(v, Tag::Byte(0)));
    }
    if !comps.is_empty() {
        c.put("components", Tag::Compound(comps));
    }
    c
}

/// Container item list with `Slot` bytes (`ContainerHelper.saveAllItems`).
pub fn items_with_slots(slots: &[ItemStack]) -> Tag {
    let mut out = Vec::new();
    for (i, s) in slots.iter().enumerate() {
        if s.is_empty() {
            continue;
        }
        let mut c = Compound::new();
        c.put("Slot", Tag::Byte(i as i8));
        for (k, v) in item_nbt(s).0 {
            c.put(k, v);
        }
        out.push(Tag::Compound(c));
    }
    Tag::List(out)
}

/// `NbtUtils.writeBlockState`: `{Name, Properties}`.
pub fn block_state_nbt(state: u16) -> Compound {
    let mut c = Compound::new();
    c.put("Name", Tag::String(format!("minecraft:{}", atomic_data::block_def_for_state(state).name)));
    let props = atomic_data::block_state::state_properties(state);
    if !props.is_empty() {
        let mut p = Compound::new();
        for (k, v) in props {
            p.put(k, Tag::String(v.to_string()));
        }
        c.put("Properties", Tag::Compound(p));
    }
    c
}

/// `NbtUtils.readBlockState` (unknown blocks/properties fall back to defaults).
pub fn block_state_from_nbt(c: &Compound) -> Option<u16> {
    let name = c.get("Name").and_then(Tag::as_str)?;
    let mut st = atomic_data::block_state::parse_block_state(name).ok()?;
    if let Some(Tag::Compound(p)) = c.get("Properties") {
        for (k, v) in &p.0 {
            if let Some(v) = v.as_str() {
                st = atomic_data::block_state::with_property(st, k, v).unwrap_or(st);
            }
        }
    }
    Some(st)
}

/// Player inventory list in vanilla save slot numbering (hotbar 0-8, main 9-35, armor 100-103,
/// offhand -106) from AtomicMC's 46-slot container layout.
pub fn inventory_nbt(slots: &[ItemStack]) -> Tag {
    let mut out = Vec::new();
    let mut push = |slot: i8, s: &ItemStack| {
        if s.is_empty() {
            return;
        }
        let mut c = Compound::new();
        c.put("Slot", Tag::Byte(slot));
        for (k, v) in item_nbt(s).0 {
            c.put(k, v);
        }
        out.push(Tag::Compound(c));
    };
    for i in 0..9 {
        push(i as i8, &slots[36 + i]);
    }
    for i in 9..36 {
        push(i as i8, &slots[i]);
    }
    Tag::List(out)
}

/// Full block-entity NBT at a position (simulated state + stored extras), if one exists.
pub fn be_nbt(g: &TenantInner, dim: atomic_world::Dimension, pos: atomic_protocol::types::BlockPos) -> Option<Compound> {
    let st = g.world_for(dim)?.get_block(pos);
    let ty = atomic_world::wire::block_entity_type(st)?;
    let mut c = match g.block_entities.get(&(dim, pos)) {
        Some(be) => block_entity_nbt(be),
        None => {
            // Generated block entities nobody has touched yet.
            let base = g.world_for(dim)?.base(atomic_world::ChunkPos::from_block(pos.x, pos.z));
            base.block_entity(pos).and_then(|b| super::nbt::parse_snbt_compound(&b.nbt).ok()).unwrap_or_default()
        }
    };
    if let Some(extra) = g.block_entity_extra.get(&(dim, pos)) {
        for (k, v) in &extra.0 {
            c.put(k.clone(), v.clone());
        }
    }
    match atomic_data::block_def_for_state(st).name {
        "crafter" => {
            let mut n = Compound::new();
            n.put("crafting_ticks_remaining", Tag::Int(g.block_entities.crafting_left(&(dim, pos)) as i32));
            n.put("Items", c.remove("Items").unwrap_or(Tag::List(Vec::new())));
            n.put("disabled_slots", c.remove("disabled_slots").unwrap_or(Tag::IntArray(Vec::new())));
            let on = atomic_data::block_state::get_property(st, "triggered") == Some("true");
            n.put("triggered", Tag::Int(on as i32));
            n.0.append(&mut c.0);
            c = n;
        }
        "vault" => {
            if c.get("config").is_none() {
                let mut key = Compound::new();
                key.put("id", Tag::String("minecraft:trial_key".into()));
                key.put("count", Tag::Int(1));
                let mut conf = Compound::new();
                conf.put("key_item", Tag::Compound(key));
                c.put("config", Tag::Compound(conf));
            }
            for k in ["shared_data", "server_data"] {
                if c.get(k).is_none() {
                    c.put(k, Tag::Compound(Compound::new()));
                }
            }
        }
        "beehive" | "bee_nest" => {
            c.put("Bukkit.MaxEntities", Tag::Int(3));
        }
        "comparator" => {
            c.put("OutputSignal", Tag::Int(g.world_for(dim)?.comparator_output(pos) as i32));
        }
        "jukebox" => {
            if let Some(t) = g.block_entities.song_ticks(&(dim, pos)) {
                c.put("ticks_since_song_started", Tag::Long(t as i64));
            }
        }
        "spawner" => {
            // BaseSpawner.save
            let mut n = Compound::new();
            for k in [
                "Delay", "MinSpawnDelay", "MaxSpawnDelay", "SpawnCount", "MaxNearbyEntities", "RequiredPlayerRange", "SpawnRange", "SpawnData",
                "SpawnPotentials",
            ] {
                if let Some(v) = c.remove(k) {
                    n.put(k, v);
                }
            }
            c = n;
        }
        "command_block" | "chain_command_block" | "repeating_command_block" => {
            // BaseCommandBlock.save
            let order = super::be_nbt::kept_keys(st);
            c.0.sort_by_key(|(k, _)| order.iter().position(|o| o == k));
        }
        "sculk_sensor" | "calibrated_sculk_sensor" | "sculk_shrieker" => {
            let k = if atomic_data::block_def_for_state(st).name == "sculk_shrieker" { "warning_level" } else { "last_vibration_frequency" };
            let n = c.remove(k).unwrap_or(Tag::Int(0));
            c.remove("listener");
            c.put(k, n);
            let fresh = g.world_for(dim)?.deafened.contains(&pos);
            c.put("listener", super::sculk::ears_nbt(g.sculk.ears.get(&(dim, pos)).filter(|_| !fresh)));
        }
        "sculk_catalyst" => {
            c.put("cursors", super::sculk::cursors_nbt(g.sculk.spreading.get(&(dim, pos))));
        }
        "chiseled_bookshelf" => {
            let items = c.remove("Items").unwrap_or(Tag::List(Vec::new()));
            let last = c.remove("last_interacted_slot").unwrap_or(Tag::Int(-1));
            c.put("Items", items);
            c.put("last_interacted_slot", last);
        }
        _ => {}
    }
    if c.get("LootTable").and_then(Tag::as_str) == Some("") {
        // Rolled already.
        c.remove("LootTable");
        c.remove("LootTableSeed");
    }
    // BlockEntity.saveWithFullMetadata
    let name = atomic_data::generated::block_entities::BLOCK_ENTITY_TYPES.get(ty as usize).copied().unwrap_or("");
    let more = c.remove("components").unwrap_or(Tag::Compound(Compound::new()));
    c.put("components", more);
    c.put("id", Tag::String(format!("minecraft:{name}")));
    c.put("x", Tag::Int(pos.x));
    c.put("y", Tag::Int(pos.y));
    c.put("z", Tag::Int(pos.z));
    Some(c)
}

/// Name of the cooking recipe of an item in a kind of furnace.
fn recipe_name(station: u8, item: u16) -> Option<&'static str> {
    let n = atomic_data::item_def(item).name;
    let all = atomic_world::vdata::require("cooking_recipes").as_object()?;
    all.iter().find(|(_, v)| v[station as usize].as_str() == Some(n)).map(|(k, _)| k.as_str())
}

/// Block entity NBT (`saveWithoutMetadata`) for `/data get block`.
pub fn block_entity_nbt(be: &BlockEntityState) -> Compound {
    let mut c = Compound::new();
    match be {
        BlockEntityState::Chest(s) => {
            c.put("Items", items_with_slots(&s.slots));
        }
        BlockEntityState::ShulkerBox(s) => {
            if s.slots.iter().any(|s| !s.is_empty()) {
                c.put("Items", items_with_slots(&s.slots));
            }
        }
        BlockEntityState::Hopper(h) => {
            c.put("Items", items_with_slots(&h.slots));
            c.put("TransferCooldown", Tag::Int(h.cooldown as i32));
        }
        BlockEntityState::Dispenser(d) => {
            c.put("Items", items_with_slots(&d.slots));
        }
        BlockEntityState::Furnace(f) => {
            c.put("cooking_time_spent", Tag::Short(f.cook_time_spent as i16));
            c.put("cooking_total_time", Tag::Short(f.cook_total_time as i16));
            c.put("lit_time_remaining", Tag::Short(f.lit_time_remaining as i16));
            c.put("lit_total_time", Tag::Short(f.lit_total_time as i16));
            c.put("Items", items_with_slots(&[f.input, f.fuel, f.output]));
            let mut used = Compound::new();
            for (item, n) in &f.recipes {
                if let Some(r) = recipe_name(f.station, *item) {
                    used.put(format!("minecraft:{r}"), Tag::Int(*n as i32));
                }
            }
            c.put("RecipesUsed", Tag::Compound(used));
            c.put("Paper.CookSpeedMultiplier", Tag::Double(1.0));
        }
        BlockEntityState::BrewingStand(b) => {
            c.put("Items", items_with_slots(&b.slots));
            c.put("BrewTime", Tag::Short(b.brew_time as i16));
            c.put("Fuel", Tag::Byte(b.fuel_charges as i8));
        }
        BlockEntityState::Beacon(b) => {
            if b.primary_effect >= 0 {
                if let Some(d) = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id as i32 == b.primary_effect) {
                    c.put("primary_effect", Tag::String(format!("minecraft:{}", d.name)));
                }
            }
            if b.secondary_effect >= 0 {
                if let Some(d) = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id as i32 == b.secondary_effect) {
                    c.put("secondary_effect", Tag::String(format!("minecraft:{}", d.name)));
                }
            }
            c.put("Levels", Tag::Int(b.level as i32));
            c.put("Paper.Range", Tag::Double(-1.0));
        }
        BlockEntityState::Generic => {}
    }
    c
}

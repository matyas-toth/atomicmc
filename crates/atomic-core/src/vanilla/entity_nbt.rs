//! Vanilla NBT views of AtomicMC entities, items and block entities (for `/data get` & friends).
//!
//! Field names, tag types and insertion order follow 1.21.8 `saveWithoutId` /
//! `addAdditionalSaveData` / `ItemStack.CODEC`. Only state AtomicMC actually simulates is
//! emitted; anything it does not model is simply absent (so a query for it fails honestly).

use atomic_protocol::items::ItemStack;
use uuid::Uuid;

use super::nbt::{Compound, Tag};
use super::selector::{EntityKind, EntityView};
use crate::inventory::BlockEntityState;
use crate::tenant::TenantInner;

fn dlist(v: [f64; 3]) -> Tag {
    Tag::List(v.iter().map(|x| Tag::Double(*x)).collect())
}

fn flist(v: [f32; 2]) -> Tag {
    Tag::List(v.iter().map(|x| Tag::Float(*x)).collect())
}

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
        comps.put("minecraft:custom_name", Tag::String(name));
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
                o.put("duration", Tag::Int(*t));
                Tag::Compound(o)
            });
            comps.put("minecraft:suspicious_stew_effects", Tag::List(list.collect()));
        }
        for (k, v) in &x.components {
            let v = match super::nbt::parse_snbt_compound(v) {
                Ok(c) => Tag::Compound(c),
                Err(_) => match v.parse::<i32>() {
                    Ok(n) => Tag::Int(n),
                    Err(_) if v.starts_with('"') => Tag::String(v.trim_matches('"').to_string()),
                    Err(_) => Tag::String(format!("minecraft:{v}")),
                },
            };
            comps.put(format!("minecraft:{k}"), v);
        }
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

fn base_entity(c: &mut Compound, e: &EntityView, motion: [f64; 3], rot: [f32; 2], fire: i16, air: i16, on_ground: bool) {
    c.put("Pos", dlist([e.pos.0, e.pos.1, e.pos.2]));
    c.put("Motion", dlist(motion));
    c.put("Rotation", flist(rot));
    c.put("fall_distance", Tag::Double(0.0));
    c.put("Fire", Tag::Short(fire));
    c.put("Air", Tag::Short(air));
    c.put("OnGround", Tag::Byte(on_ground as i8));
    c.put("Invulnerable", Tag::Byte(0));
    c.put("PortalCooldown", Tag::Int(0));
    c.put("UUID", uuid_tag(e.uuid));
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

/// Full entity NBT (`saveWithoutId`) for an entity view.
pub fn entity_nbt(g: &TenantInner, e: &EntityView) -> Compound {
    let mut c = Compound::new();
    match e.kind {
        EntityKind::Player => {
            let Some(p) = g.players.get(&e.eid) else { return c };
            base_entity(&mut c, e, [0.0, 0.0, 0.0], [p.yaw, p.pitch], p.vitals.fire_ticks as i16, p.vitals.air_ticks, p.on_ground);
            c.put("Health", Tag::Float(p.vitals.health));
            c.put("HurtTime", Tag::Short(0));
            c.put("HurtByTimestamp", Tag::Int(0));
            c.put("DeathTime", Tag::Short(0));
            c.put("AbsorptionAmount", Tag::Float(p.vitals.absorption));
            c.put("FallFlying", Tag::Byte(p.is_gliding as i8));
            c.put("DataVersion", Tag::Int(4440));
            c.put("Inventory", inventory_nbt(&p.inventory.slots));
            c.put("SelectedItemSlot", Tag::Int(p.held_slot as i32));
            c.put("Score", Tag::Int(0));
            c.put("XpP", Tag::Float(p.vitals.xp_progress));
            c.put("XpLevel", Tag::Int(p.vitals.xp_level));
            c.put("XpTotal", Tag::Int(p.vitals.xp_total));
            c.put("XpSeed", Tag::Int(p.enchant_seed));
            c.put("foodLevel", Tag::Int(p.vitals.food));
            c.put("foodTickTimer", Tag::Int(p.vitals.regen_timer as i32));
            c.put("foodSaturationLevel", Tag::Float(p.vitals.saturation));
            c.put("foodExhaustionLevel", Tag::Float(p.vitals.exhaustion));
            c.put("EnderItems", items_with_slots(&p.inventory.ender_chest));
            c.put("playerGameType", Tag::Int(p.gamemode as i32));
            c.put("Dimension", Tag::String(p.dimension.registry_name().to_string()));
        }
        EntityKind::Mob => {
            let Some(m) = g.mobs.iter().find(|m| m.entity_id == e.eid) else { return c };
            let ai = m.ai.as_deref();
            let (pitch, air, ground) = ai.map_or((0.0, 300, true), |a| (a.pitch, a.air, a.on_ground));
            base_entity(&mut c, e, [m.vx, m.vy, m.vz], [m.yaw, pitch], m.fire_ticks as i16, air, ground);
            if let Some(ext) = &m.ext {
                if let Some(n) = &ext.custom_name {
                    c.put("CustomName", Tag::String(n.clone()));
                }
                if ext.custom_name_visible {
                    c.put("CustomNameVisible", Tag::Byte(1));
                }
                if ext.silent {
                    c.put("Silent", Tag::Byte(1));
                }
                if ext.no_gravity {
                    c.put("NoGravity", Tag::Byte(1));
                }
                if ext.glowing {
                    c.put("Glowing", Tag::Byte(1));
                }
                if !ext.tags.is_empty() {
                    c.put("Tags", Tag::List(ext.tags.iter().map(|t| Tag::String(t.clone())).collect()));
                }
            }
            c.put("Health", Tag::Float(m.health));
            c.put("HurtTime", Tag::Short(0));
            c.put("HurtByTimestamp", Tag::Int(0));
            c.put("DeathTime", Tag::Short(0));
            c.put("AbsorptionAmount", Tag::Float(0.0));
            c.put("FallFlying", Tag::Byte(0));
            c.put("CanPickUpLoot", Tag::Byte(0));
            c.put(
                "PersistenceRequired",
                Tag::Byte(m.ext.as_ref().is_some_and(|x| x.persistence_required) as i8),
            );
            c.put("LeftHanded", Tag::Byte(0));
            if m.no_ai() {
                c.put("NoAI", Tag::Byte(1));
            }
            mob_extras(&mut c, m);
        }
        EntityKind::Item => {
            let Some(it) = g.dropped_items.iter().find(|i| i.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [it.vx, it.vy, it.vz], [0.0, 0.0], -1, 300, it.on_ground);
            c.put("Health", Tag::Short(5));
            c.put("Age", Tag::Short(it.age_ticks as i16));
            c.put("PickupDelay", Tag::Short(it.pickup_delay as i16));
            c.put("Item", Tag::Compound(item_nbt(&it.item)));
        }
        EntityKind::Tnt => {
            let Some(t) = g.primed_tnts.iter().find(|t| t.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [t.vx, t.vy, t.vz], [0.0, 0.0], -1, 300, t.on_ground);
            c.put("fuse", Tag::Short(t.fuse_ticks as i16));
        }
        EntityKind::FallingBlock => {
            let Some(f) = g.falling_blocks.iter().find(|f| f.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [f.vx, f.vy, f.vz], [0.0, 0.0], -1, 300, f.on_ground);
            c.put("BlockState", Tag::Compound(block_state_nbt(f.state)));
            c.put("Time", Tag::Int(f.time as i32));
            c.put("DropItem", Tag::Byte(f.drop_item as i8));
            c.put("HurtEntities", Tag::Byte(0));
            c.put("FallHurtMax", Tag::Int(40));
            c.put("FallHurtAmount", Tag::Float(0.0));
            c.put("CancelDrop", Tag::Byte(0));
        }
        EntityKind::XpOrb => {
            let Some(o) = g.xp_orbs.iter().find(|o| o.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [o.vx, o.vy, o.vz], [0.0, 0.0], -1, 300, o.on_ground);
            c.put("Health", Tag::Short(o.health));
            c.put("Age", Tag::Short(o.age));
            c.put("Value", Tag::Int(o.value));
            c.put("Count", Tag::Int(o.count));
        }
        EntityKind::Projectile => {
            let Some(a) = g.arrows.iter().find(|a| a.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [a.vx, a.vy, a.vz], [0.0, 0.0], -1, 300, false);
            c.put("HasBeenShot", Tag::Byte(1));
            c.put("LeftOwner", Tag::Byte(0));
            if a.kind.is_arrow_like() {
                c.put("life", Tag::Short(a.life as i16));
                c.put("shake", Tag::Byte(0));
                c.put("inGround", Tag::Byte(a.in_ground as i8));
                c.put("pickup", Tag::Byte(0));
                c.put("damage", Tag::Double(a.damage as f64));
                c.put("crit", Tag::Byte(0));
                c.put("PierceLevel", Tag::Byte(0));
            }
        }
        EntityKind::Vehicle => {
            let Some(v) = g.vehicles.iter().find(|v| v.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [v.vx, v.vy, v.vz], [v.yaw, v.pitch], -1, 300, v.phys.on_ground);
            if let Some(items) = v.container.as_deref() {
                c.put("Items", items_with_slots(items));
                if v.kind == crate::mob_ai::VehicleKind::HopperMinecart {
                    c.put("Enabled", Tag::Byte(v.enabled as i8));
                }
            }
        }
        EntityKind::Generic => {
            let Some(ge) = g.generic_entities.iter().find(|x| x.entity_id == e.eid) else { return c };
            base_entity(&mut c, e, [0.0, 0.0, 0.0], [ge.yaw, ge.pitch], -1, 300, false);
            if let Some(extra) = &ge.nbt {
                for (k, v) in &extra.0 {
                    if !matches!(k.as_str(), "Pos" | "Motion" | "Rotation" | "UUID" | "id") {
                        c.put(k.clone(), v.clone());
                    }
                }
            }
        }
        _ => {
            base_entity(&mut c, e, [0.0, 0.0, 0.0], [0.0, 0.0], -1, 300, false);
        }
    }
    c
}

/// Player inventory list in vanilla save slot numbering (hotbar 0-8, main 9-35, armor 100-103,
/// offhand -106) from AtomicMC's 46-slot container layout.
fn inventory_nbt(slots: &[ItemStack]) -> Tag {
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
    // container slots 5..8 = head, chest, legs, feet -> 103..100
    for (k, idx) in [(100i16, 8usize), (101, 7), (102, 6), (103, 5)] {
        push(k as i8, &slots[idx]);
    }
    push(-106, &slots[45]);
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
        "chiseled_bookshelf" => {
            let items = c.remove("Items").unwrap_or(Tag::List(Vec::new()));
            let last = c.remove("last_interacted_slot").unwrap_or(Tag::Int(-1));
            c.put("Items", items);
            c.put("last_interacted_slot", last);
        }
        _ => {}
    }
    // BlockEntity.saveWithFullMetadata
    let name = atomic_data::generated::block_entities::BLOCK_ENTITY_TYPES.get(ty as usize).copied().unwrap_or("");
    c.put("components", Tag::Compound(Compound::new()));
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

/// State particular to kinds of mobs, plus attributes, effects and equipment.
fn mob_extras(c: &mut Compound, m: &crate::mob_ai::WorldMob) {
    use crate::mob_ai::MobExtra;
    let name = m.def().name;
    let id = |n: &str| Tag::String(format!("minecraft:{n}"));
    if let Some(x) = &m.ext {
        if !x.attributes.is_empty() {
            let list = x.attributes.iter().map(|a| {
                let mut o = Compound::new();
                o.put("id", id(super::attributes::ATTRIBUTES[a.attr as usize].0));
                let holder = super::attributes::AttrHolder::Mob(m.entity_type_id);
                o.put("base", Tag::Double(a.base.unwrap_or_else(|| super::attributes::default_base(holder, a.attr))));
                if !a.modifiers.is_empty() {
                    let ms = a.modifiers.iter().map(|m| {
                        use super::attributes::Op;
                        let mut o = Compound::new();
                        o.put("id", Tag::String(m.id.clone()));
                        o.put("amount", Tag::Double(m.amount));
                        let op = match m.op {
                            Op::AddValue => "add_value",
                            Op::AddMultipliedBase => "add_multiplied_base",
                            Op::AddMultipliedTotal => "add_multiplied_total",
                        };
                        o.put("operation", Tag::String(op.into()));
                        Tag::Compound(o)
                    });
                    o.put("modifiers", Tag::List(ms.collect()));
                }
                Tag::Compound(o)
            });
            c.put("attributes", Tag::List(list.collect()));
        }
        if !x.effects.list.is_empty() {
            let list = x.effects.list.iter().map(|e| {
                let mut o = Compound::new();
                let def = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == e.effect_id);
                o.put("id", id(def.map_or("", |d| d.name)));
                if e.amplifier > 0 {
                    o.put("amplifier", Tag::Byte(e.amplifier as i8));
                }
                o.put("duration", Tag::Int(e.duration_ticks));
                o.put("show_icon", Tag::Byte(1));
                Tag::Compound(o)
            });
            c.put("active_effects", Tag::List(list.collect()));
        }
    }
    if m.age != 0 || m.love_ticks > 0 {
        c.put("Age", Tag::Int(m.age));
        c.put("InLove", Tag::Int(m.love_ticks as i32));
    }
    if m.is_baby && m.age == 0 {
        c.put("IsBaby", Tag::Byte(1));
    }
    let saddled = matches!(m.extra, MobExtra::Saddled { .. });
    if m.equipment.is_some() || saddled {
        let mut o = Compound::new();
        let slots = ["mainhand", "offhand", "feet", "legs", "chest", "head"];
        for (k, i) in m.equipment.iter().flat_map(|e| e.iter()).enumerate().filter(|(_, i)| !i.is_empty()) {
            o.put(slots[k], Tag::Compound(item_nbt(i)));
        }
        if saddled {
            let mut s = Compound::new();
            s.put("id", id("saddle"));
            s.put("count", Tag::Int(1));
            o.put("saddle", Tag::Compound(s));
        }
        c.put("equipment", Tag::Compound(o));
    }
    match m.extra {
        MobExtra::Sheep { sheared } => {
            c.put("Sheared", Tag::Byte(sheared as i8));
            c.put("Color", Tag::Byte(m.color as i8));
        }
        MobExtra::Slime { size } => {
            c.put("Size", Tag::Int(size as i32 - 1));
        }
        _ => {}
    }
    if let Some(u) = m.owner_uuid {
        c.put("Owner", uuid_tag(u));
        c.put("Sitting", Tag::Byte(m.sitting as i8));
    }
    if m.charged {
        c.put("powered", Tag::Byte(1));
    }
    if m.carried != 0 {
        c.put("carriedBlockState", Tag::Compound(block_state_nbt(m.carried)));
    }
    if m.player_created {
        c.put("PlayerCreated", Tag::Byte(1));
    }
    if name == "chicken" {
        c.put("EggLayTime", Tag::Int(m.egg_time));
    }
    if m.anger_ticks > 0 {
        c.put("AngerTime", Tag::Int(m.anger_ticks as i32));
    }
}

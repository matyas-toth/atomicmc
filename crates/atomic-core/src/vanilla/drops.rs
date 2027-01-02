//! What blocks and mobs leave behind: loot tables, container contents, experience, and breaking
//! blocks as a player (`ServerPlayerGameMode.destroyBlock`).

use atomic_world::sculk::Event;
use super::gamerules::rule;
use super::living::damage_tags;
use super::nbt::{Compound, Tag};
use crate::inventory::BlockEntityState;
use crate::mob::Rng;
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::{is_instance, BlockClass as C};
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::loot::{self, Params, Who};
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{rel, tagged, Dir};
use atomic_world::{blocks, Dimension};

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn prop(st: u16, n: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, n)
}

/// `Player.hasCorrectToolForDrops`
pub fn correct_tool(st: u16, tool: ItemStack) -> bool {
    if atomic_data::state_flags(st) & atomic_data::block_flags::TOOL_REQUIRED == 0 {
        return true;
    }
    super::traits::tool(&tool).is_some_and(|t| t.correct(st))
}

/// A mob as loot conditions see it.
pub fn mob_who(m: &WorldMob) -> Who<'static> {
    let (size, sheared) = match m.extra {
        MobExtra::Slime { size } => (size as i32, false),
        MobExtra::Sheep { sheared } => (0, sheared),
        _ => (0, false),
    };
    Who {
        kind: m.def().name,
        burning: m.fire_ticks > 0,
        baby: m.is_baby,
        size,
        sheared,
        color: m.color,
        variant: m.variant_name(),
        weapon: m.equipment.as_ref().map_or(ItemStack::EMPTY, |e| e[0]),
        ..Who::default()
    }
}

/// `Raider.isCaptain` outside of a raid.
fn captain(g: &TenantInner, m: &WorldMob) -> bool {
    use crate::mob::raids::{is_banner, note};
    let at = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
    note(m, "PatrolLeader").unwrap_or(0) != 0
        && m.equipment.as_ref().is_some_and(|e| is_banner(&e[5]))
        && g.raid_of(m).is_none()
        && g.raid_at(m.dimension, at).is_none()
}

pub fn who(g: &TenantInner, eid: i32) -> Who<'static> {
    if let Some(p) = g.players.get(&eid) {
        return Who {
            kind: "player",
            burning: p.vitals.fire_ticks > 0,
            weapon: p.inventory.hotbar_slot(p.held_slot),
            ..Who::default()
        };
    }
    g.mobs.iter().find(|m| m.entity_id == eid).map_or(Who::default(), mob_who)
}

/// Items of a block entity that spill when it is removed.
fn spilled(be: &BlockEntityState) -> Vec<ItemStack> {
    match be {
        BlockEntityState::Chest(c) => c.slots.to_vec(),
        BlockEntityState::Furnace(f) => vec![f.input, f.fuel, f.output],
        BlockEntityState::BrewingStand(b) => b.slots.to_vec(),
        BlockEntityState::Hopper(h) => h.slots.to_vec(),
        BlockEntityState::Dispenser(d) => d.slots.to_vec(),
        _ => Vec::new(),
    }
}

/// Block that is being dropped and what is known about it.
pub struct Drop<'a> {
    pub st: u16,
    pub tool: ItemStack,
    pub by: Option<i32>,
    pub explosion: Option<f32>,
    pub be: Option<&'a BlockEntityState>,
    pub extra: Option<&'a Compound>,
}

impl<'a> Drop<'a> {
    pub fn plain(st: u16) -> Self {
        Drop { st, tool: ItemStack::EMPTY, by: None, explosion: None, be: None, extra: None }
    }
}

impl TenantRuntime {
    /// `Block.getDrops`
    pub(crate) fn block_drops(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, d: &Drop) -> Vec<ItemStack> {
        let Some(t) = loot::block_table(d.st) else { return Vec::new() };
        g.world_for_mut(dim);
        let copy = |s: &mut ItemStack, names: &[&str]| {
            if names.contains(&"custom_name") {
                if let Some(n) = d.extra.and_then(|e| e.get("CustomName")) {
                    s.set_custom_name(Some(super::server_state::raw_name(n)));
                }
            }
            if let (Some(BlockEntityState::ShulkerBox(c)), true) = (d.be, names.contains(&"container")) {
                let packed: Vec<items::Inside> = c
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| items::Inside { slot: i as u8, item: *s })
                    .collect();
                if !packed.is_empty() {
                    s.modify_extra(|x| x.container_items = packed);
                }
            }
            let key = |k: &str| d.extra.and_then(|e| e.get(k));
            for (component, k) in super::be_nbt::KEYS {
                if let (true, Some(v)) = (names.contains(&component), key(k)) {
                    s.set_component(component, &super::nbt::to_snbt(v));
                }
            }
            if let (true, Some(n)) = (names.contains(&"custom_name"), key("custom_name")) {
                s.set_custom_name(Some(super::server_state::raw_name(n)));
            }
            if let (true, Some(t)) = (names.contains(&"container_loot"), key("LootTable").filter(|t| t.as_str() != Some(""))) {
                let mut l = Compound::new();
                l.put("loot_table", t.clone());
                if let Some(n) = key("LootTableSeed").filter(|n| n.as_f64() != Some(0.0)) {
                    l.put("seed", n.clone());
                }
                s.set_component("container_loot", &super::nbt::to_snbt(&Tag::Compound(l)));
            }
            for (k, v) in key("components").and_then(Tag::as_compound).into_iter().flat_map(|c| &c.0) {
                if names.contains(&k.trim_start_matches("minecraft:")) {
                    let mut one = Compound::new();
                    one.put(k.clone(), v.clone());
                    let _ = super::cmd_items::apply_components(s, &one);
                }
            }
        };
        let sherds: Vec<ItemStack> = match d.extra.and_then(|e| e.get("sherds")) {
            Some(Tag::List(l)) => l
                .iter()
                .filter_map(Tag::as_str)
                .filter_map(|n| atomic_data::item_id_by_name(n.trim_start_matches("minecraft:")))
                .map(|i| ItemStack::new(i as i32, 1))
                .collect(),
            _ => vec![ItemStack::new(atomic_data::item_id_by_name("brick").unwrap_or(0) as i32, 1); 4],
        };
        let this = d.by.map_or(Who::default(), |e| who(g, e));
        let w = g.world_for(dim).expect("loaded world");
        let p = Params {
            world: Some(w),
            origin: Some(pos),
            tool: Some(d.tool),
            block: Some(d.st),
            explosion: d.explosion,
            this,
            block_entity: Some(&copy),
            dynamic: if name_of(d.st) == "decorated_pot" { &sherds } else { &[] },
            ..Params::default()
        };
        t.items(&p, &w.loot, 0)
    }

    /// `Block.dropResources`
    pub(crate) fn drop_block(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, d: &Drop) {
        if !g.rules(dim).get_bool(rule::DO_TILE_DROPS) {
            return;
        }
        for i in self.block_drops(g, dim, pos, d) {
            self.pop_resource(g, dim, pos, i);
        }
        self.after_break(g, dim, pos, d.st, d.tool, false);
    }

    /// `Level.destroyBlock(pos, drop)`
    pub(crate) fn destroy_block(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, drop: bool, interner: &SectionInterner) -> bool {
        let st = g.world_for_mut(dim).get_block(pos);
        if blocks::is_air(st) {
            return false;
        }
        if atomic_data::block_class(st) != C::BaseFireBlock {
            g.level_event(dim, 2001, pos, st as i32, false, self.compression());
        }
        let left = match atomic_data::state_bits::fluid_kind(st) {
            1 => atomic_data::default_state_by_name("water").unwrap_or(0),
            _ => blocks::AIR,
        };
        self.set_state(g, dim, interner, pos, left, 3);
        g.game_event(dim, Event::BlockDestroy, super::sculk::mid(pos), -1, st);
        let (be, extra) = self.take_block_entity(g, dim, pos);
        if drop {
            self.drop_block(g, dim, pos, &Drop { be: be.as_ref(), extra: extra.as_ref(), ..Drop::plain(st) });
        }
        true
    }

    /// `BlockBehaviour.spawnAfterBreak`: experience of ores, silverfish of infested blocks.
    fn after_break(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, tool: ItemStack, xp: bool) {
        let silk = tool.enchant_level_by_name("silk_touch") > 0;
        if xp && !silk {
            let b = atomic_data::block_def_for_state(st);
            let (lo, hi) = (b.xp_min as i32, b.xp_max as i32);
            let n = if b.name == "spawner" {
                let w = g.world_for_mut(dim);
                15 + w.rand_int(15) as i32 + w.rand_int(15) as i32
            } else if hi > 0 {
                lo + g.world_for_mut(dim).rand_int((hi - lo + 1) as u32) as i32
            } else {
                0
            };
            if n > 0 {
                self.award_xp_locked(g, dim, (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5), n);
            }
        }
        if name_of(st).starts_with("infested_") && !silk {
            let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
            if let Some(id) = self.spawn_mob_at(g, "silverfish", dim, at, 0.0) {
                g.to_watchers(id, encode_entity_event(id, 20, self.compression()));
            }
        }
    }

    /// `Containers.dropItemStack`
    pub(crate) fn drop_contents(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, items: &[ItemStack]) {
        for s in items.iter().filter(|s| !s.is_empty()) {
            let mut r = Rng(g.world_for_mut(dim).rand_u64());
            let at = [pos.x, pos.y, pos.z].map(|v| v as f64 + r.f64() * 0.75);
            let (x, y, z) = (at[0] + 0.125, at[1], at[2] + 0.125);
            let mut left = *s;
            while left.count > 0 {
                let n = (r.int(21) + 10).min(left.count as i32) as u8;
                let mut part = left;
                part.count = n;
                left.count -= n;
                self.spawn_dropped_item_locked(g, dim, part, x, y, z);
                let mut tri = |m: f64| m + 0.114_850_001_711_398_36 * (r.f64() - r.f64());
                let v = [tri(0.0), tri(0.2), tri(0.0)];
                if let Some(i) = g.dropped_items.last_mut() {
                    (i.vx, i.vy, i.vz) = (v[0], v[1], v[2]);
                }
            }
        }
    }

    /// Remove the block entity of a block that is gone, spilling its contents.
    pub(crate) fn take_block_entity(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) -> (Option<BlockEntityState>, Option<Compound>) {
        if g.block_entity_extra.get(&(dim, pos)).is_some_and(|e| e.get("creaking").is_some()) {
            self.lose_protector(g, dim, pos, None);
        }
        let extra = g.block_entity_extra.remove(&(dim, pos));
        let be = g.block_entities.remove(&(dim, pos));
        if let Some(b) = &be {
            let mut items = spilled(b);
            if let Some(e) = &extra {
                if let Some(Tag::List(l)) = e.get("Items") {
                    items.extend(l.iter().filter_map(Tag::as_compound).filter_map(super::cmd_data::item_from_nbt));
                }
                for k in ["item", "Book"] {
                    items.extend(e.get(k).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt));
                }
                // JukeboxBlockEntity.popOutTheItem
                if let Some(disc) = e.get("RecordItem").and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt) {
                    g.level_event(dim, 1011, pos, 0, false, self.compression());
                    self.spawn_dropped_item_locked(g, dim, disc, pos.x as f64 + 0.5, pos.y as f64 + 1.01, pos.z as f64 + 0.5);
                }
            }
            if matches!(b, BlockEntityState::Beacon(_)) {
                self.sound_at(g, dim, pos, "block.beacon.deactivate");
            }
            g.world_for_mut(dim).emitted.remove(&pos);
            self.drop_contents(g, dim, pos, &items);
            g.survival_dirty = true;
        }
        (be, extra)
    }

    /// `ServerPlayerGameMode.destroyBlock` once the dig is accepted.
    pub(crate) fn player_break(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, tick: u64, interner: &SectionInterner) -> bool {
        let comp = self.compression();
        let Some(p) = g.players.get(&eid) else { return false };
        let (dim, creative, tool) = (p.dimension, p.gamemode == 1, p.inventory.hotbar_slot(p.held_slot));
        g.broadcast_near(dim, pos, 32.0, eid, encode_block_destruction(eid, pos, 255, comp));
        let st = g.world_for_mut(dim).get_block(pos);
        let tool_name = if tool.is_empty() { "air" } else { items::item_name(tool.item_id) };
        // Item.canDestroyBlock
        let does = super::traits::tool(&tool);
        let no_dig = creative && does.as_ref().is_some_and(|t| !t.creative) || tool_name == "debug_stick";
        if tool_name == "debug_stick" && !blocks::is_air(st) {
            self.debug_stick(g, eid, 0, dim, pos, false, interner);
        }
        if blocks::is_air(st) || !creative && !blocks::is_breakable(st) || no_dig {
            let _ = g.players[&eid].tx.try_send(encode_block_update(pos, st as i32, comp));
            return false;
        }
        if !self.may_break(g, eid, pos, st) {
            g.undo_on_client(eid, pos, 0, comp);
            return false;
        }
        self.broke(g, eid, pos, st);
        self.will_destroy(g, dim, pos, st, creative, eid, interner);
        // Block.spawnDestroyParticles: who breaks it has seen and heard it already
        g.level_event_except(dim, 2001, pos, st as i32, eid, comp);
        self.unpack_loot(g, dim, pos, Some(eid));
        let Some((old, ev)) = g.world_for_mut(dim).set_block_with_events(pos, blocks::AIR, tick, interner) else { return false };
        g.game_event(dim, Event::BlockDestroy, super::sculk::mid(pos), eid, old);
        self.broadcast_world_events_locked(g, dim, ev);
        let (be, extra) = self.take_block_entity(g, dim, pos);
        if be.is_some() {
            let cev = g.world_for_mut(dim).update_container_signal(pos, 0, tick, interner);
            self.broadcast_world_events_locked(g, dim, cev);
        }
        let bees = extra.as_ref().map(crate::mob::bees::bees_of).filter(|_| is_instance(old, C::BeehiveBlock)).unwrap_or_default();
        if creative {
            // BeehiveBlock.playerWillDestroy: neither bees nor honey get lost
            let honey = prop(old, "honey_level").is_some_and(|v| v != "0");
            if is_instance(old, C::BeehiveBlock) && (honey || !bees.is_empty()) && g.rules(dim).get_bool(rule::DO_TILE_DROPS) {
                let mut silk = ItemStack::new(atomic_data::item_id_by_name("stick").unwrap_or(0) as i32, 1);
                silk.set_enchant(loot::enchant_id("silk_touch"), 1);
                let d = Drop { st: old, tool: silk, by: Some(eid), explosion: None, be: be.as_ref(), extra: extra.as_ref() };
                for i in self.block_drops(g, dim, pos, &d) {
                    self.spawn_dropped_item_locked(g, dim, i, pos.x as f64, pos.y as f64, pos.z as f64);
                }
            }
            // ShulkerBoxBlock.playerWillDestroy: a filled box drops even in creative
            if let Some(BlockEntityState::ShulkerBox(c)) = &be {
                if c.slots.iter().any(|s| !s.is_empty()) {
                    let d = Drop { st: old, tool: ItemStack::EMPTY, by: Some(eid), explosion: None, be: be.as_ref(), extra: extra.as_ref() };
                    self.drop_block(g, dim, pos, &d);
                }
            }
            return true;
        }
        let correct = correct_tool(old, tool);
        // ItemStack.mineBlock
        if does.is_some() {
            self.award_used(g, eid, &tool);
        }
        let wear = does.map_or(0, |t| t.wear);
        if wear > 0 && atomic_data::block_def_for_state(old).hardness != 0.0 {
            self.hurt_hand(g, eid, 0, wear);
        }
        if correct {
            self.award_stat(g, eid, super::stats::MINED, atomic_data::state_to_block_id(old), 1);
            if let Some(p) = g.players.get_mut(&eid) {
                p.vitals.add_exhaustion(0.005);
            }
            if g.rules(dim).get_bool(rule::DO_TILE_DROPS) {
                let d = Drop { st: old, tool, by: Some(eid), explosion: None, be: be.as_ref(), extra: extra.as_ref() };
                for i in self.block_drops(g, dim, pos, &d) {
                    self.pop_resource(g, dim, pos, i);
                }
                self.after_break(g, dim, pos, old, tool, true);
            }
            self.player_destroyed(g, dim, pos, old, tool, eid, interner);
        }
        if correct && is_instance(old, C::BeehiveBlock) {
            let (n, block) = (bees.len(), name_of(old));
            self.criterion(g, eid, "bee_nest_destroyed", &|_, w, _| {
                w["block"].as_str().is_none_or(|b| b.trim_start_matches("minecraft:") == block)
                    && super::advancements::item_matches(&w["item"], &tool)
                    && super::advancements::within(&w["num_bees_inside"], n as f64)
            });
        }
        if is_instance(old, C::BeehiveBlock) && tool.enchant_level_by_name("silk_touch") == 0 {
            self.release_these(g, dim, pos, old, bees, crate::mob::bees::Release::Emergency, Some(eid));
            self.anger_bees(g, dim, pos);
        }
        g.survival_dirty = true;
        true
    }

    /// `Block.playerWillDestroy`
    #[allow(clippy::too_many_arguments)]
    fn will_destroy(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, creative: bool, eid: i32, interner: &SectionInterner) {
        // Whoever cuts a tripwire with shears does not set it off.
        let hand = g.players.get(&eid).map_or(ItemStack::EMPTY, |p| p.inventory.hotbar_slot(p.held_slot));
        if is_instance(st, C::TripWireBlock) && !hand.is_empty() && items::item_name(hand.item_id) == "shears" {
            self.set_state(g, dim, interner, pos, atomic_data::block_state::with_property(st, "disarmed", "true").unwrap_or(st), 260);
            g.block_event(dim, Event::Shear, pos, eid);
        }
        // In creative the other half of beds, doors and tall plants goes without drops.
        if creative && is_instance(st, C::BedBlock) && prop(st, "part") == Some("foot") {
            let d = prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North);
            let head = rel(pos, d);
            let other = g.world_for_mut(dim).get_block(head);
            if name_of(other) == name_of(st) && prop(other, "part") == Some("head") {
                self.set_state(g, dim, interner, head, blocks::AIR, 35);
                g.level_event_except(dim, 2001, head, other as i32, eid, self.compression());
            }
        }
        if creative && (is_instance(st, C::DoorBlock) || is_instance(st, C::DoublePlantBlock)) && prop(st, "half") == Some("upper") {
            let low = rel(pos, Dir::Down);
            let other = g.world_for_mut(dim).get_block(low);
            if name_of(other) == name_of(st) && prop(other, "half") == Some("lower") {
                let wet = prop(other, "waterlogged") == Some("true") || atomic_data::state_bits::fluid_kind(other) == 1;
                let left = if wet { atomic_data::default_state_by_name("water").unwrap_or(0) } else { blocks::AIR };
                self.set_state(g, dim, interner, low, left, 35);
                g.level_event_except(dim, 2001, low, other as i32, eid, self.compression());
            }
        }
        if !creative && is_instance(st, C::DoublePlantBlock) && prop(st, "half").is_some() {
            // DoublePlantBlock.playerWillDestroy drops with the tool, playerDestroy with air again
        }
        if tagged(st, "guarded_by_piglins") {
            self.anger_piglins(g, eid, true);
        }
        if name_of(st) == "creaking_heart" {
            self.lose_protector(g, dim, pos, Some(eid));
            if !creative && prop(st, "natural") == Some("true") {
                let n = 20 + g.world_for_mut(dim).rand_int(5) as i32;
                self.award_xp_locked(g, dim, (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5), n);
            }
        }
    }

    /// `Block.playerDestroy` of blocks that leave something else behind.
    #[allow(clippy::too_many_arguments)]
    fn player_destroyed(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, tool: ItemStack, _eid: i32, interner: &SectionInterner) {
        let silk = tool.enchant_level_by_name("silk_touch") > 0;
        match name_of(st) {
            // IceBlock.afterDestroy
            "ice" if !silk => {
                if dim.is_nether() {
                    return;
                }
                let below = g.world_for_mut(dim).get_block(rel(pos, Dir::Down));
                if atomic_data::state_flags(below) & atomic_data::block_flags::SOLID != 0 || atomic_data::state_bits::fluid_kind(below) != 0 {
                    let water = atomic_data::default_state_by_name("water").unwrap_or(0);
                    self.set_state(g, dim, interner, pos, water, 3);
                }
            }
            // TurtleEggBlock.playerDestroy: one egg at a time
            "turtle_egg" => {
                let n = prop(st, "eggs").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
                let pitch = 0.9 + g.world_for_mut(dim).rand_f32() * 0.2;
                g.play_sound(dim, super::sculk::mid(pos).into(), "entity.turtle.egg_break", 4, 0.7, pitch, None, self.compression());
                if n > 1 {
                    let left = atomic_data::block_state::with_property(st, "eggs", &(n - 1).to_string()).unwrap_or(st);
                    self.set_state(g, dim, interner, pos, left, 2);
                }
            }
            _ => {}
        }
    }

    /// `LivingEntity.dropFromLootTable`
    pub(crate) fn mob_loot(&self, g: &TenantInner, m: &WorldMob, attacker: Option<i32>, by_player: bool, dtype: i32) -> Vec<ItemStack> {
        let table = match m.def().name {
            "sheep" => "entities/sheep".to_string(),
            n => format!("entities/{n}"),
        };
        let Some(t) = loot::table(&table) else { return Vec::new() };
        let Some(w) = g.world_for(m.dimension) else { return Vec::new() };
        let tags = damage_tags(dtype);
        use super::damage_data::{tag, DAMAGE_SEMANTICS};
        let mut names: Vec<&str> = Vec::new();
        for (bit, n) in [(tag::IS_PROJECTILE, "is_projectile"), (tag::IS_LIGHTNING, "is_lightning"), (tag::IS_FIRE, "is_fire")] {
            if tags & bit != 0 {
                names.push(n);
            }
        }
        let killer = attacker.map_or(Who::default(), |a| who(g, a));
        let kind = DAMAGE_SEMANTICS.get(dtype as usize).map_or("", |d| d.0);
        let direct = match kind {
            "fireball" => Who { kind: "fireball", ..Who::default() },
            "arrow" | "trident" | "thrown" | "mob_projectile" => Who { kind: "arrow", ..Who::default() },
            _ => killer,
        };
        let p = Params {
            world: Some(w),
            origin: Some(BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32)),
            this: Who { captain: captain(g, m), ..mob_who(m) },
            attacker: killer,
            direct,
            by_player,
            damage_tags: &names,
            ..Params::default()
        };
        t.items(&p, &w.loot, 0)
    }

    /// Items of a table rolled at a place, for shearing, gifts and the like.
    pub(crate) fn roll_at(&self, g: &TenantInner, table: &str, dim: Dimension, pos: BlockPos, this: Who, tool: ItemStack) -> Vec<ItemStack> {
        let (Some(t), Some(w)) = (loot::table(table), g.world_for(dim)) else { return Vec::new() };
        let p = Params { world: Some(w), origin: Some(pos), this, tool: Some(tool), ..Params::default() };
        t.items(&p, &w.loot, 0)
    }

    /// Whether a container still has to be filled from its loot table.
    pub(crate) fn is_sealed(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> bool {
        if let Some(e) = g.block_entity_extra.get(&(dim, pos)) {
            if e.get("LootTable").is_some() {
                return true;
            }
        }
        !g.block_entities.contains_key(&(dim, pos)) && g.world_for(dim).is_some_and(|w| generated_loot(w, dim, pos).is_some())
    }

    /// `RandomizableContainer.unpackLootTable`: generated containers fill up when first needed.
    pub(crate) fn unpack_loot(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, by: Option<i32>) {
        let st = g.world_for_mut(dim).get_block(pos);
        use BlockEntityState as B;
        if !matches!(super::cmd_world::default_block_entity(st), Some(B::Chest(_) | B::ShulkerBox(_) | B::Hopper(_) | B::Dispenser(_))) {
            return;
        }
        // Loot set with /setblock or /data
        let from_nbt = g.block_entity_extra.get(&(dim, pos)).and_then(|e| {
            let t = e.get("LootTable").and_then(Tag::as_str)?.to_string();
            Some((t, e.get("LootTableSeed").and_then(Tag::as_f64).unwrap_or(0.0) as i64, seed_of(e)))
        });
        let (table, seed) = match from_nbt {
            Some((t, _, s)) => {
                if let Some(e) = g.block_entity_extra.get_mut(&(dim, pos)) {
                    e.remove("LootTable");
                    e.remove("LootTableSeed");
                }
                (t, s)
            }
            None => {
                if g.block_entities.contains_key(&(dim, pos)) {
                    return;
                }
                match generated_loot(g.world_for_mut(dim), dim, pos) {
                    Some(l) => l,
                    None => return,
                }
            }
        };
        let mut be = match g.block_entities.remove(&(dim, pos)).or_else(|| super::cmd_world::default_block_entity(st)) {
            Some(b) => b,
            None => return,
        };
        if let Some(p) = by {
            let name = table.trim_start_matches("minecraft:").to_string();
            self.criterion(g, p, "player_generates_container_loot", &|_, w, _| w["loot_table"].as_str() == Some(&name));
        }
        let Some(t) = loot::table(&table) else { return };
        let w = g.world_for(dim).expect("loaded world");
        let p = Params { world: Some(w), origin: Some(pos), ..Params::default() };
        match &mut be {
            BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c) => t.fill(&p, &w.loot, seed, &mut c.slots[..]),
            BlockEntityState::Hopper(h) => t.fill(&p, &w.loot, seed, &mut h.slots[..]),
            BlockEntityState::Dispenser(d) => t.fill(&p, &w.loot, seed, &mut d.slots[..]),
            _ => {}
        }
        if let BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c) = &mut be {
            for s in c.slots.iter_mut().filter(|s| !s.is_empty()) {
                if let Some(m) = self.resolve_explorer(g, dim, pos, s) {
                    *s = m;
                }
            }
        }
        g.block_entities.insert((dim, pos), be);
        g.survival_dirty = true;
    }
}

/// Loot table and seed of a container as the generator left it.
fn generated_loot(w: &atomic_world::overlay::TenantWorld, dim: Dimension, pos: BlockPos) -> Option<(String, i64)> {
    let base = w.base(atomic_world::ChunkPos::from_block(pos.x, pos.z));
    let b = base.block_entity(pos)?;
    // Someone may have replaced the generated block since.
    let y = (pos.y - dim.min_y()) as usize;
    let made = base.get((pos.x & 15) as usize, y, (pos.z & 15) as usize);
    if atomic_data::state_to_block_id(w.get_block(pos)) != atomic_data::state_to_block_id(made) {
        return None;
    }
    let c = super::nbt::parse_snbt_compound(&b.nbt).ok()?;
    Some((c.get("LootTable").and_then(Tag::as_str)?.to_string(), seed_of(&c)))
}

pub fn seed_of(c: &Compound) -> i64 {
    match c.get("LootTableSeed") {
        Some(Tag::Long(v)) => *v,
        Some(t) => t.as_f64().unwrap_or(0.0) as i64,
        None => 0,
    }
}

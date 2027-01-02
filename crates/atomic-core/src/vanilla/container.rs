//! Containers as machines see them: hoppers, droppers, dispensers and crafters reach into any
//! block or entity with an inventory through its faces (`Container`, `WorldlyContainer`).

use super::block_entities::BlockEntities;
use super::menus::chest_partner;
use super::nbt::Tag;
use super::recipes;
use crate::inventory::BlockEntityState;
use crate::mob_ai::VehicleKind;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::types::BlockPos;
use atomic_world::sculk::Event;
use atomic_world::physics::Aabb;
use atomic_world::vredstone::{tagged, Dir};
use atomic_world::{blocks, vdata, Dimension};

#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// Block entities with slots; both halves of a double chest.
    Blocks(Vec<BlockPos>),
    Crafter(BlockPos),
    Bookshelf(BlockPos),
    Jukebox(BlockPos),
    Pot(BlockPos),
    Composter(BlockPos, i32),
    Vehicle(i32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Rules {
    Any,
    Shulker,
    Furnace,
    Brewing,
    Crafter { disabled: u16 },
    Bookshelf,
    Jukebox,
    ComposterIn,
    ComposterOut,
}

/// An inventory with a copy of its items; `store` writes changes back.
#[derive(Debug, Clone)]
pub struct Container {
    place: Place,
    rules: Rules,
    pub items: Vec<ItemStack>,
    /// Paper: a book that joins others in a hopper leaves the shelf without the shelf noticing.
    unnoticed: bool,
}

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        item_name(s.item_id)
    }
}

pub fn one(s: &ItemStack) -> ItemStack {
    ItemStack { count: 1, ..*s }
}

/// `ItemStack.shrink`
pub fn shrunk(s: &ItemStack, n: u8) -> ItemStack {
    if s.count <= n {
        ItemStack::EMPTY
    } else {
        ItemStack { count: s.count - n, ..*s }
    }
}

fn is_fuel(s: &ItemStack) -> bool {
    atomic_data::item_def(s.item_id.max(0) as u16).fuel_ticks > 0
}

impl Container {
    /// `Container.getMaxStackSize(stack)`
    fn max(&self, s: &ItemStack) -> u8 {
        let own = match self.rules {
            Rules::Bookshelf | Rules::Jukebox | Rules::ComposterIn | Rules::ComposterOut => 1,
            _ => 99,
        };
        s.max_stack_size().min(own)
    }

    /// `getSlotsForFace`, every slot for containers without faces.
    fn slots(&self, face: Option<Dir>) -> Vec<usize> {
        if self.items.is_empty() {
            return Vec::new();
        }
        let all = || (0..self.items.len()).collect();
        match (self.rules, face) {
            (_, None) => all(),
            (Rules::Furnace, Some(Dir::Down)) => vec![2, 1],
            (Rules::Furnace, Some(Dir::Up)) => vec![0],
            (Rules::Furnace, _) => vec![1],
            (Rules::Brewing, Some(Dir::Up)) => vec![3],
            (Rules::Brewing, Some(Dir::Down)) => vec![0, 1, 2, 3],
            (Rules::Brewing, _) => vec![0, 1, 2, 4],
            (Rules::ComposterIn, Some(Dir::Up)) | (Rules::ComposterOut, Some(Dir::Down)) => vec![0],
            (Rules::ComposterIn | Rules::ComposterOut, _) => Vec::new(),
            _ => all(),
        }
    }

    /// `canPlaceItem` and `canPlaceItemThroughFace`
    fn can_place(&self, i: usize, s: &ItemStack, face: Option<Dir>) -> bool {
        let have = &self.items[i];
        match self.rules {
            Rules::Any => true,
            Rules::Shulker => face.is_none() || !name(s).ends_with("shulker_box"),
            Rules::Furnace => match i {
                0 => true,
                1 => is_fuel(s) || name(s) == "bucket" && name(have) != "bucket",
                _ => false,
            },
            Rules::Brewing => match i {
                3 => atomic_data::BREWING_RECIPES.iter().any(|r| r.ingredient_item == s.item_id as u16) || is_brewing_ingredient(s),
                4 => vdata::tag("item", "brewing_fuel").contains(&name(s)),
                _ => matches!(name(s), "potion" | "splash_potion" | "lingering_potion" | "glass_bottle") && have.is_empty(),
            },
            Rules::Crafter { disabled } => {
                if disabled >> i & 1 != 0 || have.count >= have.max_stack_size() && !have.is_empty() {
                    return false;
                }
                // smallerStackExist: later slots with less of the same come first
                have.is_empty()
                    || !(i + 1..9).filter(|j| disabled >> j & 1 == 0).any(|j| {
                        let o = &self.items[j];
                        o.is_empty() || o.count < have.count && o.can_stack_with(have)
                    })
            }
            Rules::Bookshelf => have.is_empty() && s.count == 1 && vdata::tag("item", "bookshelf_books").contains(&name(s)),
            Rules::Jukebox => have.is_empty() && super::traits::has(s, "jukebox_playable"),
            Rules::ComposterIn => {
                have.is_empty() && face == Some(Dir::Up) && atomic_data::compost_chance(name(s)).is_some()
            }
            Rules::ComposterOut => false,
        }
    }

    /// `canTakeItem` and `canTakeItemThroughFace` of a hopper below.
    fn can_take(&self, i: usize, into: &Container) -> bool {
        let s = &self.items[i];
        match self.rules {
            Rules::Furnace => i != 1 || matches!(name(s), "water_bucket" | "bucket"),
            Rules::Brewing => i != 3 || name(s) == "glass_bottle",
            Rules::Jukebox => into.items.iter().any(ItemStack::is_empty),
            Rules::Bookshelf => into.items.iter().any(|o| o.is_empty() || o.can_stack_with(s) && o.count + s.count <= into.max(o)),
            Rules::ComposterOut => name(s) == "bone_meal",
            Rules::ComposterIn => false,
            _ => true,
        }
    }

    /// `HopperBlockEntity.addItem`: what does not fit.
    pub fn add(&mut self, mut s: ItemStack, face: Option<Dir>) -> ItemStack {
        for i in self.slots(face) {
            if s.is_empty() {
                break;
            }
            if !self.can_place(i, &s, face) {
                continue;
            }
            let have = self.items[i];
            let max = self.max(&s);
            if have.is_empty() {
                let n = s.count.min(max);
                self.items[i] = ItemStack { count: n, ..s };
                s = shrunk(&s, n);
            } else if have.count < have.max_stack_size() && have.can_stack_with(&s) {
                let n = s.count.min(max.saturating_sub(have.count));
                self.items[i].count += n;
                if n > 0 {
                    s = shrunk(&s, n);
                }
            }
        }
        s
    }

    fn full(&self, face: Dir) -> bool {
        self.slots(Some(face)).iter().all(|i| !self.items[*i].is_empty() && self.items[*i].count >= self.items[*i].max_stack_size())
    }

    fn is_empty(&self) -> bool {
        self.items.iter().all(ItemStack::is_empty)
    }

    /// The hopper block this is, if any.
    fn hopper(&self, map: &BlockEntities, dim: Dimension) -> Option<BlockPos> {
        match &self.place {
            Place::Blocks(l) if matches!(map.get(&(dim, l[0])), Some(BlockEntityState::Hopper(_))) => Some(l[0]),
            _ => None,
        }
    }
}

/// `PotionBrewing.isIngredient`: also what turns bottles into splash and lingering ones.
pub fn is_brewing_ingredient(s: &ItemStack) -> bool {
    matches!(name(s), "gunpowder" | "dragon_breath")
}

fn state_name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn prop(st: u16, k: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, k)
}

fn with(st: u16, k: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, k, v).unwrap_or(st)
}

pub fn rel(p: BlockPos, d: Dir) -> BlockPos {
    let o = d.offset();
    BlockPos::new(p.x + o.0, p.y + o.1, p.z + o.2)
}

/// `FrontAndTop.front` of a crafter or jigsaw.
pub fn front_of(st: u16) -> Dir {
    prop(st, "orientation").and_then(|o| Dir::from_name(o.split('_').next().unwrap_or("north"))).unwrap_or(Dir::North)
}

impl TenantRuntime {
    /// `HopperBlockEntity.getContainerAt`: the block's container or, without one, that of an
    /// entity around `at`.
    pub(crate) fn container_at(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, at: [f64; 3]) -> Option<Container> {
        let st = g.world_for_mut(dim).get_block(pos);
        if let Some(c) = self.block_container(g, dim, pos, st) {
            return Some(c);
        }
        let b = Aabb { min: at.map(|v| v - 0.5), max: at.map(|v| v + 0.5) };
        let found: Vec<i32> = g
            .vehicles
            .iter()
            .filter(|v| v.dimension == dim && v.container.is_some())
            .filter(|v| {
                let d = atomic_data::entity_def(v.entity_type_id).map_or((0.98, 0.7), |d| (d.width as f64, d.height as f64));
                Aabb::of_entity(v.x, v.y, v.z, d.0, d.1).intersects(&b)
            })
            .map(|v| v.entity_id)
            .collect();
        if found.is_empty() {
            return None;
        }
        let id = found[g.world_for_mut(dim).rand_int(found.len() as u32) as usize];
        self.vehicle_container(g, id)
    }

    fn vehicle_container(&self, g: &TenantInner, id: i32) -> Option<Container> {
        let v = g.vehicles.iter().find(|v| v.entity_id == id)?;
        let n = if v.kind == VehicleKind::HopperMinecart { 5 } else { 27 };
        Some(Container { place: Place::Vehicle(id), rules: Rules::Any, items: v.container.as_deref()?[..n].to_vec(), unnoticed: false })
    }

    pub(crate) fn block_container(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) -> Option<Container> {
        let all = match chest_partner(g, dim, pos) {
            Some((q, true)) => vec![q, pos],
            Some((q, false)) => vec![pos, q],
            None => vec![pos],
        };
        self.container_of(g, dim, pos, st, all)
    }

    /// The block's own slots, without those of a chest next to it.
    pub(crate) fn own_container(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) -> Option<Container> {
        self.container_of(g, dim, pos, st, vec![pos])
    }

    fn container_of(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, all: Vec<BlockPos>) -> Option<Container> {
        let n = state_name(st);
        let single = |items: Vec<ItemStack>, place: Place, rules: Rules| Some(Container { place, rules, items, unnoticed: false });
        match n {
            "composter" => {
                let level = prop(st, "level").and_then(|v| v.parse().ok()).unwrap_or(0);
                return match level {
                    8 => {
                        let meal = atomic_data::item_id_by_name("bone_meal").map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1));
                        single(vec![meal], Place::Composter(pos, level), Rules::ComposterOut)
                    }
                    7 => single(Vec::new(), Place::Composter(pos, level), Rules::ComposterOut),
                    _ => single(vec![ItemStack::EMPTY], Place::Composter(pos, level), Rules::ComposterIn),
                };
            }
            "crafter" => {
                let disabled = self.crafter_disabled(g, dim, pos);
                return single(self.nbt_items(g, dim, pos, 9), Place::Crafter(pos), Rules::Crafter { disabled });
            }
            "chiseled_bookshelf" => return single(self.nbt_items(g, dim, pos, 6), Place::Bookshelf(pos), Rules::Bookshelf),
            "jukebox" => return single(vec![self.be_item(g, dim, pos, "RecordItem")], Place::Jukebox(pos), Rules::Jukebox),
            "decorated_pot" => {
                self.unpack_loot(g, dim, pos, None);
                return single(vec![self.be_item(g, dim, pos, "item")], Place::Pot(pos), Rules::Any);
            }
            _ => {}
        }
        if !matches!(n, "chest" | "trapped_chest" | "barrel" | "hopper" | "dispenser" | "dropper" | "furnace" | "blast_furnace" | "smoker" | "brewing_stand")
            && !n.ends_with("shulker_box")
        {
            return None;
        }
        let mut items = Vec::new();
        let mut rules = Rules::Any;
        for p in &all {
            self.unpack_loot(g, dim, *p, None);
            self.ensure_block_entity(g, dim, *p);
            match g.block_entities.get(&(dim, *p))? {
                BlockEntityState::Chest(c) => items.extend_from_slice(&c.slots),
                BlockEntityState::ShulkerBox(c) => {
                    items.extend_from_slice(&c.slots);
                    rules = Rules::Shulker;
                }
                BlockEntityState::Hopper(h) => items.extend_from_slice(&h.slots),
                BlockEntityState::Dispenser(d) => items.extend_from_slice(&d.slots),
                BlockEntityState::Furnace(f) => {
                    items.extend_from_slice(&[f.input, f.fuel, f.output]);
                    rules = Rules::Furnace;
                }
                BlockEntityState::BrewingStand(b) => {
                    items.extend_from_slice(&b.slots);
                    rules = Rules::Brewing;
                }
                _ => return None,
            }
        }
        Some(Container { place: Place::Blocks(all), rules, items, unnoticed: false })
    }

    /// Write the items back; `setChanged` of the container when they differ.
    pub(crate) fn store_container(&self, g: &mut TenantInner, dim: Dimension, c: &Container, old: &[ItemStack]) {
        if c.items == old {
            return;
        }
        g.survival_dirty = true;
        let interner = self.interner.clone();
        match &c.place {
            Place::Blocks(l) => {
                let n = c.items.len() / l.len();
                for (k, p) in l.iter().enumerate() {
                    let part = &c.items[k * n..(k + 1) * n];
                    if part == &old[k * n..(k + 1) * n] {
                        continue;
                    }
                    match g.block_entities.get_mut(&(dim, *p)) {
                        Some(BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c)) => c.slots.copy_from_slice(part),
                        Some(BlockEntityState::Hopper(h)) => h.slots.copy_from_slice(part),
                        Some(BlockEntityState::Dispenser(d)) => d.slots.copy_from_slice(part),
                        Some(BlockEntityState::BrewingStand(b)) => b.slots.copy_from_slice(part),
                        Some(BlockEntityState::Furnace(f)) => f.set_items(part),
                        _ => {}
                    }
                    self.block_entity_changed_locked(g, dim, *p, &interner);
                }
            }
            Place::Crafter(p) => {
                self.set_nbt_items(g, dim, *p, &c.items);
                self.crafter_changed(g, dim, *p);
            }
            Place::Bookshelf(p) if c.unnoticed => {
                self.set_nbt_items(g, dim, *p, &c.items);
                self.block_entity_changed_locked(g, dim, *p, &interner);
            }
            Place::Bookshelf(p) => {
                for i in (0..6).filter(|i| c.items[*i] != old[*i]) {
                    self.set_shelf_slot(g, dim, *p, i, c.items[i]);
                }
            }
            Place::Jukebox(p) => self.set_record(g, dim, *p, c.items[0]),
            Place::Pot(p) => {
                self.be_set_item(g, dim, *p, "item", c.items[0]);
                self.block_entity_changed_locked(g, dim, *p, &interner);
            }
            Place::Composter(p, level) => {
                if c.rules == Rules::ComposterOut {
                    let st = with(g.world_for_mut(dim).get_block(*p), "level", "0");
                    self.set_state(g, dim, &interner, *p, st, 3);
                } else {
                    let raised = self.compost(g, dim, *p, *level, &c.items[0]);
                    g.level_event(dim, 1500, *p, raised as i32, false, self.compression());
                }
            }
            Place::Vehicle(id) => {
                if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == *id).and_then(|v| v.container.as_deref_mut()) {
                    v[..c.items.len()].copy_from_slice(&c.items);
                }
            }
        }
    }

    /// `ChiseledBookShelfBlockEntity.setItem` and `updateState`
    pub(crate) fn set_shelf_slot(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, slot: usize, s: ItemStack) {
        let interner = self.interner.clone();
        let mut items = self.nbt_items(g, dim, pos, 6);
        items[slot] = s;
        self.set_nbt_items(g, dim, pos, &items);
        g.block_entity_extra.entry((dim, pos)).or_default().put("last_interacted_slot", Tag::Int(slot as i32));
        let st = g.world_for_mut(dim).get_block(pos);
        let taken = |s: &ItemStack| if s.is_empty() { "false" } else { "true" };
        let st = items.iter().enumerate().fold(st, |st, (i, s)| with(st, &format!("slot_{i}_occupied"), taken(s)));
        self.set_state(g, dim, &interner, pos, st, 3);
        self.block_entity_changed_locked(g, dim, pos, &interner);
    }

    /// `getAnalogOutputSignal` of blocks whose signal comes from what they hold.
    pub(crate) fn container_fullness(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> u8 {
        let signal = |items: &[ItemStack]| blocks::comparator_container_signal(items);
        match g.block_entities.get(&(dim, pos)) {
            Some(BlockEntityState::Generic) => {}
            Some(BlockEntityState::Chest(c)) => {
                if let Some((q, _)) = chest_partner(g, dim, pos) {
                    let mut all = c.slots.to_vec();
                    match g.block_entities.get(&(dim, q)) {
                        Some(BlockEntityState::Chest(c)) => all.extend_from_slice(&c.slots),
                        _ => all.extend_from_slice(&[ItemStack::EMPTY; 27]),
                    }
                    return signal(&all);
                }
                return signal(&c.slots);
            }
            Some(b) => return b.comparator_signal(),
            None => return 0,
        }
        let Some(w) = g.world_for(dim) else { return 0 };
        match state_name(w.get_block(pos)) {
            "chiseled_bookshelf" => {
                let last = g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("last_interacted_slot")).and_then(Tag::as_f64);
                last.map_or(0, |l| (l + 1.0) as u8)
            }
            "lectern" if prop(w.get_block(pos), "has_book") == Some("true") => self.lectern_signal(g, dim, pos),
            "lectern" => 0,
            "jukebox" => {
                let disc = self.be_item(g, dim, pos, "RecordItem");
                let song = super::traits::name(&disc, "jukebox_playable").unwrap_or_default();
                vdata::get(&format!("jukebox_song/{song}")).and_then(|s| s["comparator_output"].as_u64()).unwrap_or(0) as u8
            }
            "creaking_heart" => g.block_entities.hearts.get(&(dim, pos)).map_or(0, |h| h.signal),
            "decorated_pot" => signal(&[self.be_item(g, dim, pos, "item")]),
            _ => w.container_signal(pos),
        }
    }

    /// `ComposterBlock.addItem`: whether the level rises.
    pub(crate) fn compost(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, level: i32, s: &ItemStack) -> bool {
        let chance = atomic_data::compost_chance(name(s)).unwrap_or(0.0) as f64;
        let w = g.world_for_mut(dim);
        let rolled = w.rand_f64() < chance;
        if chance <= 0.0 || level != 0 && !rolled {
            return false;
        }
        let st = with(w.get_block(pos), "level", &(level + 1).to_string());
        // on_place starts the 20 ticks until it is ready
        let interner = self.interner.clone();
        self.set_state(g, dim, &interner, pos, st, 3);
        true
    }

    /// `JukeboxBlockEntity.setTheItem`
    pub(crate) fn set_record(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, disc: ItemStack) {
        let interner = self.interner.clone();
        self.be_set_item(g, dim, pos, "RecordItem", disc);
        let has = !disc.is_empty();
        let st = g.world_for_mut(dim).get_block(pos);
        let st = with(st, "has_record", if has { "true" } else { "false" });
        self.world_act(g, dim, &interner, |w, cx| {
            if has {
                w.emitted.insert(pos, 15);
            } else {
                w.emitted.remove(&pos);
            }
            atomic_world::vredstone::set_block(w, cx, pos, st, 2, 512);
            atomic_world::vredstone::update_neighbors_at(w, cx, pos, atomic_data::state_to_block_id(st));
        });
        self.block_entity_changed_locked(g, dim, pos, &interner);
        let song = super::traits::name(&disc, "jukebox_playable").and_then(|n| atomic_data::jukebox_song_id(&n));
        match song {
            Some(s) => g.level_event(dim, 1010, pos, s, false, self.compression()),
            None => {
                g.block_event(dim, Event::JukeboxStopPlay, pos, -1);
                g.level_event(dim, 1011, pos, 0, false, self.compression());
            }
        }
        g.block_entities.playing(dim, pos, has);
        if !has {
            crate::mob::beasts::hear_music(g, dim, pos, false);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Hoppers
    // -----------------------------------------------------------------------------------------

    /// `HopperBlockEntity.pushItemsTick`
    pub(crate) fn tick_hopper(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let now = g.meta.world_age;
        let Some(BlockEntityState::Hopper(h)) = g.block_entities.get_mut(&(dim, pos)) else { return };
        h.cooldown = h.cooldown.saturating_sub(1);
        h.ticked = now;
        if h.cooldown > 0 {
            return;
        }
        let st = g.world_for_mut(dim).get_block(pos);
        if prop(st, "enabled") == Some("false") {
            return;
        }
        self.unpack_loot(g, dim, pos, None);
        let slots = |g: &TenantInner| match g.block_entities.get(&(dim, pos)) {
            Some(BlockEntityState::Hopper(h)) => h.slots,
            _ => [ItemStack::EMPTY; 5],
        };
        let before = slots(g);
        let full = before.iter().all(|s| !s.is_empty() && s.count >= s.max_stack_size());
        let mut moved = false;
        let mut wait = false;
        if before.iter().any(|s| !s.is_empty()) {
            let d = prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::Down);
            (moved, wait) = self.hopper_push(g, dim, pos, d);
        }
        if !full || moved {
            let level = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
            let own = Container { place: Place::Blocks(vec![pos]), rules: Rules::Any, items: slots(g).to_vec(), unnoticed: false };
            let (took, stuck) = self.suck_in(g, dim, own, level, true);
            moved |= took;
            wait |= stuck;
        }
        if moved || wait {
            if let Some(BlockEntityState::Hopper(h)) = g.block_entities.get_mut(&(dim, pos)) {
                h.cooldown = 8;
            }
        }
    }

    /// `ejectItems`: (moved something, wait because the target is full).
    fn hopper_push(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, d: Dir) -> (bool, bool) {
        let q = rel(pos, d);
        let Some(mut to) = self.container_at(g, dim, q, [q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5]) else { return (false, false) };
        let face = d.opposite();
        if to.full(face) {
            return (false, false);
        }
        let Some(BlockEntityState::Hopper(h)) = g.block_entities.get(&(dim, pos)) else { return (false, false) };
        let (slots, ticked) = (h.slots, h.ticked);
        for (i, s) in slots.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
            let old = to.items.clone();
            let was_empty = to.is_empty();
            if !to.add(one(s), Some(face)).is_empty() {
                continue;
            }
            if let Some(BlockEntityState::Hopper(h)) = g.block_entities.get_mut(&(dim, pos)) {
                h.slots[i] = shrunk(s, 1);
            }
            self.store_container(g, dim, &to, &old);
            // An empty hopper waits after receiving; one tick less if it already ticked.
            if let Some(p) = to.hopper(&g.block_entities, dim).filter(|_| was_empty) {
                if let Some(BlockEntityState::Hopper(h)) = g.block_entities.get_mut(&(dim, p)) {
                    if h.cooldown <= 8 {
                        h.cooldown = 8 - (h.ticked >= ticked) as u8;
                    }
                }
            }
            let interner = self.interner.clone();
            self.block_entity_changed_locked(g, dim, pos, &interner);
            return (true, false);
        }
        (false, true)
    }

    /// `HopperBlockEntity.suckInItems` for hoppers and hopper minecarts at `at`:
    /// (took something, wait because nothing fits).
    pub(crate) fn suck_in(&self, g: &mut TenantInner, dim: Dimension, mut own: Container, at: [f64; 3], aligned: bool) -> (bool, bool) {
        let above = BlockPos::new(at[0].floor() as i32, (at[1] + 1.0).floor() as i32, at[2].floor() as i32);
        let before = own.items.clone();
        let mut stuck = false;
        if let Some(mut from) = self.container_at(g, dim, above, [at[0], at[1] + 1.0, at[2]]) {
            for i in from.slots(Some(Dir::Down)) {
                let s = from.items[i];
                if s.is_empty() || !from.can_take(i, &own) {
                    continue;
                }
                if own.add(one(&s), None).is_empty() {
                    let old = from.items.clone();
                    from.items[i] = shrunk(&s, 1);
                    from.unnoticed = own.items.iter().zip(&before).any(|(a, b)| a.count != b.count && !b.is_empty());
                    self.store_container(g, dim, &from, &old);
                    self.store_container(g, dim, &own, &before);
                    return (true, false);
                }
                stuck = true;
            }
            return (false, stuck);
        }
        let st = g.world_for_mut(dim).get_block(above);
        let full = atomic_data::collision_boxes(st) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        if aligned && full && !tagged(st, "does_not_block_hoppers") {
            return (false, false);
        }
        // Hopper.SUCK_AABB
        let b = Aabb { min: [at[0] - 0.5, at[1] - 0.5 + 0.6875, at[2] - 0.5], max: [at[0] + 0.5, at[1] - 0.5 + 2.0, at[2] + 0.5] };
        (self.collect_items(g, dim, &mut own, &b), false)
    }

    /// `HopperBlockEntity.addItem(container, itemEntity)` for the items in a box, until one is gone.
    pub(crate) fn collect_items(&self, g: &mut TenantInner, dim: Dimension, own: &mut Container, b: &Aabb) -> bool {
        let ids: Vec<i32> = g
            .dropped_items
            .iter()
            .filter(|d| d.dimension == dim && !d.item.is_empty() && Aabb::of_entity(d.x, d.y, d.z, 0.25, 0.25).intersects(b))
            .map(|d| d.entity_id)
            .collect();
        for id in ids {
            let Some(k) = g.dropped_items.iter().position(|d| d.entity_id == id) else { continue };
            let before = own.items.clone();
            let left = own.add(g.dropped_items[k].item, None);
            self.store_container(g, dim, own, &before);
            if left.is_empty() {
                g.dropped_items.remove(k);
                return true;
            }
            g.dropped_items[k].item = left;
        }
        false
    }

    /// `MinecartHopper.tryConsumeItems`
    pub(crate) fn tick_hopper_minecarts(&self, g: &mut TenantInner) {
        let carts: Vec<i32> =
            g.vehicles.iter().filter(|v| v.kind == VehicleKind::HopperMinecart && v.container.is_some() && v.enabled).map(|v| v.entity_id).collect();
        for id in carts {
            let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) else { continue };
            let (dim, x, y, z) = (v.dimension, v.x, v.y, v.z);
            let Some(own) = self.vehicle_container(g, id) else { continue };
            if self.suck_in(g, dim, own, [x, y + 0.5, z], false).0 {
                continue;
            }
            let Some(mut own) = self.vehicle_container(g, id) else { continue };
            let b = Aabb::of_entity(x, y, z, 0.98 + 0.5, 0.7);
            self.collect_items(g, dim, &mut own, &b);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Crafters and droppers
    // -----------------------------------------------------------------------------------------

    /// `CrafterBlock.dispenseFrom`
    pub(crate) fn craft_block(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) {
        let comp = self.compression();
        let grid = self.nbt_items(g, dim, pos, 9);
        let Some((recipe, result)) = recipes::craft(3, 3, &grid) else {
            g.level_event(dim, 1050, pos, 0, false, comp);
            return;
        };
        let interner = self.interner.clone();
        g.block_entities.crafting(dim, pos, 6);
        self.set_state(g, dim, &interner, pos, with(st, "crafting", "true"), 2);
        self.crafter_dispense(g, dim, pos, st, result);
        let mut left = grid.clone();
        let mut rest = recipes::use_up(recipe, &mut left);
        // Nothing goes back into the cells of a crafter.
        for (s, old) in left.iter_mut().zip(&grid) {
            if !s.is_empty() && (s.item_id != old.item_id || old.count == 1) {
                rest.push(std::mem::replace(s, ItemStack::EMPTY));
            }
        }
        let id = recipes::get(recipe).id;
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.criterion_near(g, dim, at, [8.5; 3], "crafter_recipe_crafted", &|_, w, _| w["recipe_id"].as_str() == Some(id));
        for r in rest {
            self.crafter_dispense(g, dim, pos, st, r);
        }
        self.set_nbt_items(g, dim, pos, &left);
        self.crafter_changed(g, dim, pos);
    }

    /// `CrafterBlock.dispenseItem`: into the container in front, the rest is thrown.
    fn crafter_dispense(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, mut s: ItemStack) {
        let d = front_of(st);
        let q = rel(pos, d);
        if let Some(mut to) = self.container_at(g, dim, q, [q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5]) {
            let old = to.items.clone();
            // One by one where slots hold less than the stack, so that every slot gets its share.
            if matches!(to.rules, Rules::Crafter { .. }) || s.count > to.max(&s) {
                while !s.is_empty() && to.add(one(&s), Some(d.opposite())).is_empty() {
                    s = shrunk(&s, 1);
                }
            } else {
                s = to.add(s, Some(d.opposite()));
            }
            self.store_container(g, dim, &to, &old);
        }
        if !s.is_empty() {
            self.throw_from(g, dim, pos, d, s);
            let comp = self.compression();
            g.level_event(dim, 1049, pos, 0, false, comp);
            g.level_event(dim, 2010, pos, d as i32, false, comp);
        }
    }

    /// `DefaultDispenseItemBehavior.spawnItem` with speed 6 from the front of a block.
    pub(crate) fn throw_from(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, d: Dir, s: ItemStack) {
        let (dx, dy, dz) = d.offset();
        let at = |v: i32, o: i32| v as f64 + 0.5 + o as f64 * 0.7;
        let y = at(pos.y, dy) - if dy != 0 { 0.125 } else { 0.15625 };
        self.spawn_dropped_item_locked(g, dim, s, at(pos.x, dx), y, at(pos.z, dz));
        let w = g.world_for_mut(dim);
        let speed = w.rand_f64() * 0.1 + 0.2;
        let mut tri = |m: f64| m + 0.0172275 * 6.0 * (w.rand_f64() - w.rand_f64());
        let v = [tri(dx as f64 * speed), tri(0.2), tri(dz as f64 * speed)];
        if let Some(i) = g.dropped_items.last_mut() {
            (i.vx, i.vy, i.vz) = (v[0], v[1], v[2]);
        }
    }

    /// `DispenserBlockEntity.getRandomSlot`
    pub(crate) fn random_slot(&self, g: &mut TenantInner, dim: Dimension, items: &[ItemStack]) -> Option<usize> {
        let w = g.world_for_mut(dim);
        let mut pick = None;
        let mut n = 1;
        for (i, s) in items.iter().enumerate() {
            if !s.is_empty() {
                if w.rand_int(n) == 0 {
                    pick = Some(i);
                }
                n += 1;
            }
        }
        pick
    }

    /// `DropperBlock.dispenseFrom`: the new content of the slot, `None` to throw the item instead.
    pub(crate) fn drop_into(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, d: Dir, s: &ItemStack) -> Option<ItemStack> {
        let q = rel(pos, d);
        let mut to = self.container_at(g, dim, q, [q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5])?;
        let old = to.items.clone();
        if to.add(one(s), Some(d.opposite())).is_empty() {
            self.store_container(g, dim, &to, &old);
            return Some(shrunk(s, 1));
        }
        Some(*s)
    }
}

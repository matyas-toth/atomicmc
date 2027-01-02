//! `AbstractContainerMenu`: every screen with item slots, from the player's own inventory to
//! merchants. A menu is a list of slots gathered from where the items live (block entities, the
//! player, the menu itself); clicks work on that list and the changes are written back. What the
//! client believes to see is remembered per slot, so only differences are sent.

use atomic_world::sculk::Event;
use super::attributes;
use super::living::player_attribute;
use super::menu::{do_click, move_item_stack_to, place_item_back_in_inventory, ClickHooks, DragState, MenuType};
use super::nbt::Tag;
use super::villager::{pays, price};
use super::recipes;
use crate::inventory::{BlockEntityState, FurnaceState, PlayerInventory};
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::vredstone::{is_conductor, tagged, Dir};
use atomic_world::worldgen::random::{LegacyRandom, RandomSource};
use atomic_world::{blocks, loot, vdata, Dimension};
use std::cell::RefCell;

/// Where the items of a storage menu are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Store {
    Block(BlockPos),
    Ender(BlockPos),
    Vehicle(i32),
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// `InventoryMenu`
    Inventory,
    /// Chests (double ones as two stores), barrels, shulker boxes, hoppers, dispensers.
    Storage(Vec<Store>),
    Furnace(BlockPos),
    Brewing(BlockPos),
    Beacon(BlockPos),
    Crafter(BlockPos),
    Lectern(BlockPos),
    Crafting(BlockPos),
    Smithing(BlockPos),
    Anvil { pos: BlockPos, name: String, cost: i32, units: u8, only_renaming: bool },
    Grindstone(BlockPos),
    Stonecutter { pos: BlockPos, selected: i32, input: i32, sound: i64 },
    Loom { pos: BlockPos, selected: i32, patterns: Vec<&'static str>, sound: i64 },
    Cartography { pos: BlockPos, sound: i64 },
    Enchanting { pos: BlockPos, costs: [i32; 3], clues: [i32; 3], levels: [i32; 3] },
    Merchant { eid: i32, hint: i32, offers: Vec<MerchantOfferWire>, active: Option<usize> },
    /// The inventory of a horse, donkey, llama or camel.
    Horse(i32),
    /// Buttons of a plugin, which nobody can take.
    Buttons { menu: u64, items: Vec<ItemStack> },
}

/// `RemoteSlot`: what the client has in a slot, or says it has.
#[derive(Debug, Clone, Copy)]
enum Remote {
    Known(ItemStack),
    Claimed(HashedStack),
}

impl Remote {
    fn matches(&mut self, s: &ItemStack) -> bool {
        match self {
            Remote::Known(k) => k == s || k.is_empty() && s.is_empty(),
            Remote::Claimed(h) => {
                let ok = h.matches(s);
                if ok {
                    *self = Remote::Known(*s);
                }
                ok
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Menu {
    pub id: i32,
    pub kind: Kind,
    /// Items only the menu holds: inputs and the result.
    local: Vec<ItemStack>,
    remote: Vec<Remote>,
    remote_cursor: Remote,
    remote_data: Vec<i32>,
    state: i32,
    drag: DragState,
    /// `selectedItem` of a bundle in one of the slots
    picked: Option<(usize, i32)>,
}

impl Menu {
    fn new(id: i32, kind: Kind) -> Self {
        let local = match &kind {
            Kind::Crafting(_) => 10,
            Kind::Smithing(_) | Kind::Loom { .. } => 4,
            Kind::Anvil { .. } | Kind::Grindstone(_) | Kind::Cartography { .. } | Kind::Merchant { .. } => 3,
            Kind::Stonecutter { .. } | Kind::Enchanting { .. } => 2,
            Kind::Beacon(_) => 1,
            _ => 0,
        };
        Menu {
            id,
            kind,
            local: vec![ItemStack::EMPTY; local],
            remote: Vec::new(),
            remote_cursor: Remote::Known(ItemStack::EMPTY),
            remote_data: Vec::new(),
            state: 0,
            drag: DragState::default(),
            picked: None,
        }
    }

    /// The player's own screen, which is always there.
    pub fn inventory() -> Self {
        let mut m = Menu::new(0, Kind::Inventory);
        m.remote = vec![Remote::Known(ItemStack::EMPTY); 46];
        m
    }

    pub fn set_remote(&mut self, slot: usize, s: ItemStack) {
        if let Some(r) = self.remote.get_mut(slot) {
            *r = Remote::Known(s);
        }
    }

    /// `sendAllDataToRemote` of the player's own screen; `content_sent` once it is on its way.
    pub fn content(&self, inv: &PlayerInventory, comp: Option<usize>) -> Vec<bytes::Bytes> {
        let id = |n| (self.state + n) & 32767;
        vec![
            encode_container_set_content(0, id(1), &inv.slots, inv.cursor, comp),
            encode_container_set_slot(0, id(2), 45, inv.slots[45], comp),
        ]
    }

    pub fn content_sent(&mut self, inv: &PlayerInventory) {
        self.state = (self.state + 2) & 32767;
        self.remote = inv.slots.iter().map(|s| Remote::Known(*s)).collect();
        self.remote_cursor = Remote::Known(inv.cursor);
    }

    fn next_state(&mut self) -> i32 {
        self.state = (self.state + 1) & 32767;
        self.state
    }
}

const PLAYER_PART: std::ops::Range<usize> = 9..45;

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        item_name(s.item_id)
    }
}

/// `EnchantmentHelper.getEnchantmentsForCrafting`
fn enchantments(s: &ItemStack) -> Vec<(u8, u8)> {
    if name(s) == "enchanted_book" {
        s.all_stored_enchantments()
    } else {
        s.all_enchantments()
    }
}

fn set_enchantments(s: &mut ItemStack, l: Vec<(u8, u8)>) {
    let book = name(s) == "enchanted_book";
    s.modify_extra(|e| {
        if book {
            e.stored_enchantments = l;
        } else {
            e.enchantments = l;
        }
    });
}

fn increased_repair_cost(c: u32) -> u32 {
    (c as u64 * 2 + 1).min(i32::MAX as u64) as u32
}

/// `ItemStack.isValidRepairItem`
fn repairs(tool: &ItemStack, with: &ItemStack) -> bool {
    let v = &vdata::require("item_repair")[name(tool)];
    v.as_array().is_some_and(|l| l.iter().any(|i| i.as_str() == Some(name(with))))
}

/// `AnvilMenu.createResult`: result, cost, units of material used, only a new name.
pub fn anvil_result(left: &ItemStack, right: &ItemStack, new_name: &str, creative: bool) -> (ItemStack, i32, u8, bool) {
    let none = |cost| (ItemStack::EMPTY, cost, 0, false);
    if left.is_empty() {
        return none(-1);
    }
    let mut out = *left;
    let mut ench = enchantments(left);
    let base = left.repair_cost() as i64 + if right.is_empty() { 0 } else { right.repair_cost() as i64 };
    let (mut cost, mut units, max) = (0i32, 0u8, left.max_damage() as i32);
    if !right.is_empty() {
        let book = !right.all_stored_enchantments().is_empty();
        if max > 0 && repairs(left, right) {
            let mut mend = (out.damage as i32).min(max / 4);
            if mend <= 0 {
                return none(-1);
            }
            while mend > 0 && units < right.count {
                out.damage -= mend as u16;
                cost += 1;
                units += 1;
                mend = (out.damage as i32).min(max / 4);
            }
        } else {
            if !book && (left.item_id != right.item_id || max == 0) {
                return none(-1);
            }
            if max > 0 && !book {
                let left_over = max - left.damage as i32;
                let other = right.max_damage() as i32 - right.damage as i32;
                let damage = (max - (left_over + other + max * 12 / 100)).max(0);
                if damage < out.damage as i32 {
                    out.damage = damage as u16;
                    cost += 2;
                }
            }
            let (mut any, mut refused) = (false, false);
            for (e, l) in enchantments(right) {
                let have = ench.iter().find(|x| x.0 == e).map_or(0, |x| x.1);
                let def = vdata::require(&format!("enchantment/{}", atomic_data::ENCHANTMENTS[e as usize].name));
                let max_level = def["max_level"].as_i64().unwrap_or(1) as u8;
                let mut level = if have == l { l + 1 } else { l.max(have) };
                let mut ok = creative || name(left) == "enchanted_book" || loot::supports(e, left.item_id);
                for (other, _) in &ench {
                    if *other != e && !loot::compatible(e, *other) {
                        ok = false;
                        cost += 1;
                    }
                }
                if !ok {
                    refused = true;
                    continue;
                }
                any = true;
                level = level.min(max_level);
                match ench.iter_mut().find(|x| x.0 == e) {
                    Some(x) => x.1 = level,
                    None => ench.push((e, level)),
                }
                let mut each = def["anvil_cost"].as_i64().unwrap_or(1) as i32;
                if book {
                    each = (each / 2).max(1);
                }
                cost += each * level as i32;
                if left.count > 1 {
                    cost = 40;
                }
            }
            if refused && !any {
                return none(-1);
            }
        }
    }
    let mut renamed = 0;
    if !new_name.trim().is_empty() {
        let shown = left.custom_name().map_or_else(|| english_name(left), |n| super::cmd_more::shown_name(&n).to_plain());
        if new_name != shown {
            renamed = 1;
            out.set_custom_name(Some(new_name.to_string()));
        }
    } else if left.custom_name().is_some() {
        renamed = 1;
        out.set_custom_name(None);
    }
    cost += renamed;
    let mut total = if cost <= 0 { 0 } else { (base + cost as i64).clamp(0, i32::MAX as i64) as i32 };
    if cost <= 0 {
        return (ItemStack::EMPTY, total, units, false);
    }
    let only_renaming = renamed == cost && renamed > 0;
    if only_renaming && total >= 40 {
        total = 39;
    }
    if total >= 40 && !creative {
        return (ItemStack::EMPTY, total, units, only_renaming);
    }
    let mut rc = out.repair_cost().max(if right.is_empty() { 0 } else { right.repair_cost() });
    if renamed != cost || renamed == 0 {
        rc = increased_repair_cost(rc);
    }
    out.set_repair_cost(rc);
    set_enchantments(&mut out, ench);
    (out, total, units, only_renaming)
}

/// The name the server knows an item by: items are named in English there.
fn english_name(s: &ItemStack) -> String {
    vdata::require("item_names")[name(s)].as_str().unwrap_or("").to_string()
}

/// `GrindstoneMenu.computeResult`
pub fn grindstone_result(a: &ItemStack, b: &ItemStack) -> ItemStack {
    let curse = |e: u8| loot::enchantment_tag("curse").contains(&e);
    let strip = |mut s: ItemStack, ench: Vec<(u8, u8)>| {
        let kept: Vec<(u8, u8)> = ench.into_iter().filter(|e| curse(e.0)).collect();
        let n = kept.len();
        set_enchantments(&mut s, kept);
        if name(&s) == "enchanted_book" && n == 0 {
            if let Some(id) = atomic_data::item_id_by_name("book") {
                s.item_id = id as i32;
            }
        }
        s.set_repair_cost((0..n).fold(0, |c, _| increased_repair_cost(c)));
        s
    };
    if a.is_empty() && b.is_empty() || a.count > 1 || b.count > 1 {
        return ItemStack::EMPTY;
    }
    if a.is_empty() || b.is_empty() {
        let one = if a.is_empty() { b } else { a };
        let e = enchantments(one);
        return if e.is_empty() { ItemStack::EMPTY } else { strip(*one, e) };
    }
    if a.item_id != b.item_id {
        return ItemStack::EMPTY;
    }
    let max = a.max_damage().max(b.max_damage()) as i32;
    let mut out = *a;
    if a.max_damage() == 0 {
        if a.max_stack_size() < 2 || a != b {
            return ItemStack::EMPTY;
        }
        out.count = 2;
    } else {
        let left = (max - a.damage as i32) + (max - b.damage as i32) + max * 5 / 100;
        out.damage = (max - left).max(0) as u16;
    }
    let mut e = enchantments(a);
    for (id, l) in enchantments(b) {
        match e.iter_mut().find(|x| x.0 == id) {
            Some(x) if !curse(id) => x.1 = x.1.max(l),
            Some(_) => {}
            None => e.push((id, l)),
        }
    }
    strip(out, e)
}

/// `getExperienceFromItem` of both inputs.
fn grindstone_xp(a: &ItemStack, b: &ItemStack) -> i32 {
    let curses = loot::enchantment_tag("curse");
    [a, b]
        .iter()
        .flat_map(|s| enchantments(s))
        .filter(|e| !curses.contains(&e.0))
        .map(|(e, l)| {
            let c = &vdata::require(&format!("enchantment/{}", atomic_data::ENCHANTMENTS[e as usize].name))["min_cost"];
            let n = |k: &str| c[k].as_i64().unwrap_or(0) as i32;
            n("base") + n("per_level_above_first") * (l as i32 - 1)
        })
        .sum()
}

fn smithing_result(s: &[ItemStack]) -> ItemStack {
    if s[..3].iter().any(ItemStack::is_empty) {
        return ItemStack::EMPTY;
    }
    if let Some(out) = atomic_data::match_smithing(s[0].item_id as u16, s[1].item_id as u16, s[2].item_id as u16) {
        let mut r = s[1];
        r.item_id = out as i32;
        r.count = 1;
        return r;
    }
    // SmithingTrimRecipe
    let (template, material) = (name(&s[0]), name(&s[2]));
    let Some(pattern) = template.strip_suffix("_armor_trim_smithing_template") else { return ItemStack::EMPTY };
    let Some(m) = vdata::require("trim_materials")[material].as_str() else { return ItemStack::EMPTY };
    if !vdata::tag("item", "trimmable_armor").contains(&name(&s[1])) {
        return ItemStack::EMPTY;
    }
    let trim = format!("{{\"material\":\"minecraft:{m}\",\"pattern\":\"minecraft:{pattern}\"}}");
    if s[1].component("trim").as_deref() == Some(&trim) {
        return ItemStack::EMPTY;
    }
    let mut r = s[1];
    r.count = 1;
    r.set_component("trim", &trim);
    r
}

/// Item placed in the wrong combiner slot? (`SmithingMenu` item tests)
pub fn smithing_accepts(slot: usize, item: &ItemStack) -> bool {
    let id = item.item_id as u16;
    let n = name(item);
    match slot {
        0 => n.ends_with("_smithing_template"),
        1 => vdata::tag("item", "trimmable_armor").contains(&n) || atomic_data::SMITHING_RECIPES.iter().any(|r| r.base.matches(id)),
        _ => vdata::require("trim_materials")[n].is_string() || atomic_data::SMITHING_RECIPES.iter().any(|r| r.addition.matches(id)),
    }
}

fn banner_patterns(item: &ItemStack) -> Vec<&'static str> {
    if item.is_empty() {
        return vdata::tag("banner_pattern", "no_item_required");
    }
    match vdata::require("item_patterns")[name(item)].as_str() {
        Some(t) => vdata::tag("banner_pattern", t),
        None => Vec::new(),
    }
}

/// Item with a component `banner_patterns` one layer richer.
fn loom_result(banner: &ItemStack, dye: &ItemStack, pattern: &str) -> ItemStack {
    let mut out = *banner;
    out.count = 1;
    let old = banner.component("banner_patterns").unwrap_or_else(|| "[]".into());
    let inner = old.trim().trim_start_matches('[').trim_end_matches(']').to_string();
    let color = name(dye).trim_end_matches("_dye");
    let layer = format!("{{\"pattern\":\"minecraft:{pattern}\",\"color\":\"{color}\"}}");
    let all = if inner.trim().is_empty() { layer } else { format!("{inner},{layer}") };
    out.set_component("banner_patterns", &format!("[{all}]"));
    out
}

fn banner_layers(banner: &ItemStack) -> usize {
    banner.component("banner_patterns").map_or(0, |c| c.matches("\"pattern\"").count())
}

/// `facts`: scale of the map, whether it is locked and whether it leads somewhere.
fn cartography_result(map: &ItemStack, with: &ItemStack, facts: Option<(u8, bool, bool)>) -> ItemStack {
    let Some((scale, locked, _)) = facts.filter(|_| name(map) == "filled_map") else { return ItemStack::EMPTY };
    let mut out = *map;
    out.count = 1;
    match name(with) {
        "map" => out.count = 2,
        "paper" if !locked && scale < 4 => out.set_component("map_post_processing", "1"),
        "glass_pane" if !locked => out.set_component("map_post_processing", "0"),
        _ => return ItemStack::EMPTY,
    }
    out
}

/// What a click leads to outside of the menu.
#[derive(Debug, Clone, PartialEq)]
enum Effect {
    /// Experience at the player.
    FurnaceXp,
    /// Pay levels, wear the anvil.
    AnvilUsed(i32),
    Grindstone(i32),
    Sound(&'static str),
    Trade(usize),
    /// A recipe was used, on these items.
    Crafted(u16, Vec<ItemStack>),
    /// Left over and without a place in the grid
    Give(ItemStack),
}

/// Facts about the player and the surroundings that decide what a menu offers.
struct Env {
    creative: bool,
    level: i32,
    seed: i32,
    bookshelves: i32,
    time: i64,
    /// The only recipes that work with `doLimitedCrafting`
    limited: Option<Vec<&'static str>>,
    /// Scale, lock and purpose of maps by their id.
    maps: Vec<(i32, (u8, bool, bool))>,
}

impl Env {
    fn map(&self, s: &ItemStack) -> Option<(u8, bool, bool)> {
        let id = super::maps::map_id(s)?;
        self.maps.iter().find(|m| m.0 == id).map(|m| m.1)
    }

    fn crafted(&self, n: usize, grid: &[ItemStack]) -> ItemStack {
        let known = |r: u16| self.limited.as_ref().is_none_or(|l| recipes::get(r).special() || l.contains(&recipes::get(r).id));
        let made = recipes::craft(n, n, grid).filter(|(r, _)| known(*r)).map_or(ItemStack::EMPTY, |r| r.1);
        // MapExtendingRecipe: not beyond the largest, and not those that lead somewhere.
        let grows = name(&made) == "filled_map" && made.component("map_post_processing").is_some();
        if grows && self.map(&made).is_none_or(|(scale, _, leads)| scale >= 4 || leads) {
            return ItemStack::EMPTY;
        }
        made
    }
}

/// `slotsChanged`: recompute the result slots.
fn recompute(kind: &mut Kind, s: &mut [ItemStack], env: &Env) {
    match kind {
        Kind::Inventory => s[0] = env.crafted(2, &s[1..5]),
        Kind::Crafting(_) => s[0] = env.crafted(3, &s[1..10]),
        Kind::Smithing(_) => s[3] = smithing_result(&s[..3]),
        Kind::Anvil { name, cost, units, only_renaming, .. } => {
            (s[2], *cost, *units, *only_renaming) = anvil_result(&s[0], &s[1], name, env.creative);
        }
        Kind::Grindstone(_) => s[2] = grindstone_result(&s[0], &s[1]),
        Kind::Stonecutter { selected, input, .. } => {
            let id = if s[0].is_empty() { 0 } else { s[0].item_id };
            if id != *input {
                *input = id;
                *selected = -1;
            }
            s[1] = cut(&s[0], *selected);
        }
        Kind::Loom { selected, patterns, .. } => {
            if s[0].is_empty() || s[1].is_empty() {
                s[3] = ItemStack::EMPTY;
                patterns.clear();
                *selected = -1;
                return;
            }
            let chosen = patterns.get((*selected).max(0) as usize).copied().filter(|_| *selected >= 0);
            *patterns = banner_patterns(&s[2]);
            *selected = match (patterns.len(), chosen) {
                (1, _) => 0,
                (_, Some(c)) => patterns.iter().position(|p| *p == c).map_or(-1, |i| i as i32),
                _ => -1,
            };
            if banner_layers(&s[0]) >= 6 {
                *selected = -1;
            }
            s[3] = match patterns.get((*selected).max(0) as usize).filter(|_| *selected >= 0) {
                Some(p) => loom_result(&s[0], &s[1], p),
                None => ItemStack::EMPTY,
            };
        }
        Kind::Cartography { .. } => {
            s[2] = if s[0].is_empty() || s[1].is_empty() { ItemStack::EMPTY } else { cartography_result(&s[0], &s[1], env.map(&s[0])) }
        }
        Kind::Enchanting { costs, clues, levels, .. } => {
            (*costs, *clues, *levels) = ([0; 3], [-1; 3], [-1; 3]);
            if s[0].is_empty() || !enchantable(&s[0]) {
                return;
            }
            let mut r = LegacyRandom::new(env.seed as i64);
            for (i, c) in costs.iter_mut().enumerate() {
                *c = enchantment_cost(&mut r, i as i32, env.bookshelves, &s[0]);
                if *c < i as i32 + 1 {
                    *c = 0;
                }
            }
            for i in 0..3 {
                if costs[i] > 0 {
                    let (list, mut r) = enchantment_list(env.seed, &s[0], i as i32, costs[i]);
                    if !list.is_empty() {
                        let (e, l) = list[r.next_int(list.len() as i32) as usize];
                        clues[i] = e as i32;
                        levels[i] = l as i32;
                    }
                }
            }
        }
        Kind::Merchant { hint, offers, active, .. } => {
            let (a, b) = if s[0].is_empty() { (s[1], ItemStack::EMPTY) } else { (s[0], s[1]) };
            *active = None;
            s[2] = ItemStack::EMPTY;
            if a.is_empty() || offers.is_empty() {
                return;
            }
            // MerchantOffers.getRecipeFor
            let find = |a: &ItemStack, b: &ItemStack| {
                if *hint > 0 && (*hint as usize) < offers.len() {
                    return Some(*hint as usize).filter(|i| pays(&offers[*i], a, b));
                }
                offers.iter().position(|o| pays(o, a, b))
            };
            let open = |i: &usize| offers[*i].uses < offers[*i].max_uses;
            let mut found = find(&a, &b);
            if !found.as_ref().is_some_and(open) {
                *active = found;
                found = find(&b, &a);
            }
            if let Some(i) = found.filter(open) {
                *active = Some(i);
                s[2] = offers[i].result;
            }
        }
        _ => {}
    }
}

fn cut(input: &ItemStack, selected: i32) -> ItemStack {
    if input.is_empty() || selected < 0 {
        return ItemStack::EMPTY;
    }
    atomic_data::stonecutting_for_item(input.item_id as u16)
        .get(selected as usize)
        .and_then(|r| atomic_data::STONECUTTING_RECIPES.get(*r as usize))
        .map_or(ItemStack::EMPTY, |r| ItemStack::new(r.output_id as i32, r.output_count))
}

fn enchantable(s: &ItemStack) -> bool {
    atomic_data::item_def(s.item_id as u16).enchantability > 0 && !s.has_enchantments() && s.all_stored_enchantments().is_empty()
}

/// `EnchantmentHelper.getEnchantmentCost`
fn enchantment_cost(r: &mut LegacyRandom, slot: i32, power: i32, item: &ItemStack) -> i32 {
    if atomic_data::item_def(item.item_id as u16).enchantability == 0 {
        return 0;
    }
    let power = power.min(15);
    let i = r.next_int(8) + 1 + (power >> 1) + r.next_int(power + 1);
    match slot {
        0 => (i / 3).max(1),
        1 => i * 2 / 3 + 1,
        _ => i.max(power * 2),
    }
}

/// `EnchantmentMenu.getEnchantmentList`, and the random source where it stopped.
fn enchantment_list(seed: i32, item: &ItemStack, slot: i32, cost: i32) -> (Vec<(u8, u8)>, LegacyRandom) {
    let mut r = LegacyRandom::new(seed.wrapping_add(slot) as i64);
    let mut list = loot::select_enchantments(&mut r, item, cost, &loot::enchantment_tag("in_enchanting_table"));
    if name(item) == "book" && list.len() > 1 {
        let k = r.next_int(list.len() as i32) as usize;
        list.remove(k);
    }
    (list, r)
}

/// `Slot.onTake` of the result slot.
/// The slot a menu makes things in that count as crafted.
fn result_slot(kind: &Kind) -> Option<usize> {
    Some(match kind {
        Kind::Inventory | Kind::Crafting(_) => 0,
        Kind::Furnace(_) | Kind::Merchant { .. } => 2,
        Kind::Stonecutter { .. } => 1,
        Kind::Smithing(_) => 3,
        _ => return None,
    })
}

fn taken(kind: &mut Kind, s: &mut [ItemStack], env: &Env, out: &mut Vec<Effect>) {
    let once = |last: &mut i64, name: &'static str, out: &mut Vec<Effect>| {
        if *last != env.time {
            *last = env.time;
            out.push(Effect::Sound(name));
        }
    };
    match kind {
        Kind::Inventory | Kind::Crafting(_) => {
            let n = if matches!(kind, Kind::Inventory) { 2 } else { 3 };
            let grid = &mut s[1..n * n + 1];
            if let Some((r, _)) = recipes::craft(n, n, grid) {
                out.push(Effect::Crafted(r, grid.to_vec()));
                out.extend(recipes::use_up(r, grid).into_iter().map(Effect::Give));
            }
        }
        Kind::Smithing(_) => {
            // The result is gone from its slot by now.
            if let Some(r) = recipes::shaped_by(&s[..3], &smithing_result(&s[..3])) {
                out.push(Effect::Crafted(r, s[..3].to_vec()));
            }
            s[..3].iter_mut().for_each(shrink);
        }
        Kind::Furnace(_) => out.push(Effect::FurnaceXp),
        Kind::Anvil { cost, units, only_renaming, .. } => {
            out.push(Effect::AnvilUsed(*cost));
            if *units > 0 && s[1].count > *units {
                s[1].count -= *units;
            } else if *units > 0 || !*only_renaming {
                s[1] = ItemStack::EMPTY;
            }
            s[0] = ItemStack::EMPTY;
        }
        Kind::Grindstone(_) => {
            out.push(Effect::Grindstone(grindstone_xp(&s[0], &s[1])));
            s[0] = ItemStack::EMPTY;
            s[1] = ItemStack::EMPTY;
        }
        Kind::Stonecutter { sound, selected, .. } => {
            if let Some(r) = recipes::shaped_by(&s[..1], &cut(&s[0], *selected)) {
                out.push(Effect::Crafted(r, s[..1].to_vec()));
            }
            shrink(&mut s[0]);
            once(sound, "ui.stonecutter.take_result", out);
        }
        Kind::Loom { sound, .. } => {
            shrink(&mut s[0]);
            shrink(&mut s[1]);
            once(sound, "ui.loom.take_result", out);
        }
        Kind::Cartography { sound, .. } => {
            shrink(&mut s[0]);
            shrink(&mut s[1]);
            once(sound, "ui.cartography_table.take_result", out);
        }
        Kind::Merchant { offers, active, .. } => {
            if let Some(i) = *active {
                let (a, b) = if pays(&offers[i], &s[0], &s[1]) { (0, 1) } else { (1, 0) };
                if pays(&offers[i], &s[a].clone(), &s[b].clone()) {
                    let n = price(&offers[i]) as u8;
                    (0..n).for_each(|_| shrink(&mut s[a]));
                    if let Some((_, n)) = offers[i].cost_b {
                        (0..n).for_each(|_| shrink(&mut s[b]));
                    }
                    offers[i].uses += 1;
                    out.push(Effect::Trade(i));
                }
            }
        }
        _ => {}
    }
    recompute(kind, s, env);
}

fn shrink(s: &mut ItemStack) {
    if s.count <= 1 {
        *s = ItemStack::EMPTY;
    } else {
        s.count -= 1;
    }
}

/// `EnchantingTableBlock.isValidBookShelf` around a table.
fn bookshelves(g: &TenantInner, dim: Dimension, p: BlockPos) -> i32 {
    let Some(w) = g.world_for(dim) else { return 0 };
    let mut n = 0;
    for y in 0..=1 {
        for x in -2..=2i32 {
            for z in -2..=2i32 {
                if x.abs() != 2 && z.abs() != 2 {
                    continue;
                }
                let at = |x: i32, y: i32, z: i32| w.get_block(BlockPos::new(p.x + x, p.y + y, p.z + z));
                if tagged(at(x, y, z), "enchantment_power_provider") && tagged(at(x / 2, y, z / 2), "enchantment_power_transmitter") {
                    n += 1;
                }
            }
        }
    }
    n
}

fn prop(st: u16, k: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, k)
}

fn block_name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

/// The other half of a double chest: `(position, whether it comes first)`.
pub fn chest_partner(g: &TenantInner, dim: Dimension, pos: BlockPos) -> Option<(BlockPos, bool)> {
    let w = g.world_for(dim)?;
    let st = w.get_block(pos);
    let ty = prop(st, "type")?;
    if ty == "single" || !blocks::is_chest(st) {
        return None;
    }
    let facing = prop(st, "facing").and_then(Dir::from_name)?;
    // getConnectedDirection: clockwise for the left half
    let d = match (facing, ty == "left") {
        (Dir::North, true) | (Dir::South, false) => (1, 0),
        (Dir::East, true) | (Dir::West, false) => (0, 1),
        (Dir::South, true) | (Dir::North, false) => (-1, 0),
        _ => (0, -1),
    };
    let q = BlockPos::new(pos.x + d.0, pos.y, pos.z + d.1);
    let other = w.get_block(q);
    let fits = atomic_data::state_to_block_id(other) == atomic_data::state_to_block_id(st)
        && prop(other, "facing") == prop(st, "facing")
        && prop(other, "type").is_some_and(|t| t != "single" && t != ty);
    fits.then_some((q, ty == "left"))
}

impl TenantRuntime {
    fn menu_env(&self, g: &TenantInner, eid: i32, kind: &Kind) -> Env {
        let p = &g.players[&eid];
        Env {
            creative: p.gamemode == 1,
            level: p.vitals.xp_level,
            seed: p.enchant_seed,
            bookshelves: if let Kind::Enchanting { pos, .. } = kind { bookshelves(g, p.dimension, *pos) } else { 0 },
            time: g.meta.world_age,
            maps: g.state.maps.iter().map(|m| (m.id, g.facts_of(m))).collect(),
            limited: g.rules(p.dimension).get_bool(super::gamerules::rule::DO_LIMITED_CRAFTING).then(|| p.adv.recipes.clone()),
        }
    }

    /// Slot rules and quick-move routing of a menu.
    fn menu_type(&self, g: &TenantInner, dim: Dimension, kind: &Kind) -> MenuType {
        match kind {
            Kind::Inventory => MenuType::PlayerInventory,
            Kind::Storage(l) => {
                let size = l.iter().map(|s| self.store_len(g, dim, s)).sum::<usize>() as u8;
                let shulker = matches!(l[0], Store::Block(p) if g.world_for(dim).is_some_and(|w| block_name(w.get_block(p)).ends_with("shulker_box")));
                MenuType::Container { size, shulker, dispenser: size == 9 }
            }
            Kind::Furnace(p) => {
                let station = match g.block_entities.get(&(dim, *p)) {
                    Some(BlockEntityState::Furnace(f)) => f.station,
                    _ => 0,
                };
                MenuType::Furnace { station }
            }
            Kind::Brewing(_) => MenuType::Brewing,
            Kind::Beacon(_) => MenuType::Beacon,
            Kind::Crafter(p) => MenuType::Crafter { disabled: self.crafter_disabled(g, dim, *p) },
            Kind::Lectern(_) => MenuType::Lectern,
            Kind::Crafting(_) => MenuType::Crafting,
            Kind::Smithing(_) => MenuType::Smithing,
            Kind::Anvil { .. } => MenuType::Combiner { inputs: 2 },
            Kind::Grindstone(_) => MenuType::Grindstone,
            Kind::Stonecutter { .. } => MenuType::Stonecutter,
            Kind::Loom { .. } => MenuType::Loom,
            Kind::Cartography { .. } => MenuType::Cartography,
            Kind::Enchanting { .. } => MenuType::Enchanting,
            Kind::Merchant { .. } => MenuType::Merchant,
            Kind::Buttons { items, .. } => MenuType::Container { size: items.len() as u8, shulker: false, dispenser: false },
            Kind::Horse(id) => match g.mobs.iter().find(|m| m.entity_id == *id) {
                Some(m) => {
                    let size = m.keep.as_ref().map_or(0, |k| k.items.len()) as u8;
                    let kind = m.def().name;
                    MenuType::Horse { kind, size, saddle: !m.is_baby && (m.tame() || kind == "camel") }
                }
                None => MenuType::Horse { kind: "horse", size: 0, saddle: false },
            },
        }
    }

    fn store_len(&self, g: &TenantInner, dim: Dimension, s: &Store) -> usize {
        match s {
            Store::Block(p) => match g.block_entities.get(&(dim, *p)) {
                Some(BlockEntityState::Hopper(_)) => 5,
                Some(BlockEntityState::Dispenser(_)) => 9,
                _ => 27,
            },
            Store::Vehicle(v) => {
                let hopper = g.vehicles.iter().any(|x| x.entity_id == *v && x.kind == crate::mob_ai::VehicleKind::HopperMinecart);
                if hopper {
                    5
                } else {
                    27
                }
            }
            Store::Ender(_) => 27,
        }
    }

    pub(crate) fn crafter_disabled(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> u16 {
        match g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("disabled_slots")) {
            Some(Tag::IntArray(l)) => l.iter().filter(|i| (0..9).contains(*i)).fold(0, |b, i| b | 1 << i),
            _ => 0,
        }
    }

    /// Items of a block entity kept as NBT (`Items` with `Slot`).
    pub(crate) fn nbt_items(&self, g: &TenantInner, dim: Dimension, pos: BlockPos, n: usize) -> Vec<ItemStack> {
        let mut out = vec![ItemStack::EMPTY; n];
        if let Some(Tag::List(l)) = g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("Items")) {
            for i in l.iter().filter_map(Tag::as_compound) {
                let k = i.get("Slot").and_then(Tag::as_f64).unwrap_or(0.0) as usize;
                if let (Some(s), Some(item)) = (out.get_mut(k), super::cmd_data::item_from_nbt(i)) {
                    *s = item;
                }
            }
        }
        out
    }

    pub(crate) fn set_nbt_items(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, items: &[ItemStack]) {
        let l = items.iter().enumerate().filter(|(_, i)| !i.is_empty()).map(|(k, i)| {
            let mut c = super::entity_nbt::item_nbt(i);
            c.put("Slot", Tag::Byte(k as i8));
            Tag::Compound(c)
        });
        let l = Tag::List(l.collect());
        g.block_entity_extra.entry((dim, pos)).or_default().put("Items", l);
        g.block_entities.entry((dim, pos)).or_insert(BlockEntityState::Generic);
        g.survival_dirty = true;
    }

    /// All slots of a menu as they are now.
    fn menu_slots(&self, g: &TenantInner, eid: i32, m: &Menu) -> Vec<ItemStack> {
        let p = &g.players[&eid];
        let dim = p.dimension;
        let block = |pos: &BlockPos| g.block_entities.get(&(dim, *pos));
        let mut out = match &m.kind {
            Kind::Inventory => return p.inventory.slots.to_vec(),
            Kind::Storage(l) => {
                let mut v = Vec::with_capacity(54 + 36);
                for s in l {
                    let n = self.store_len(g, dim, s);
                    match s {
                        Store::Ender(_) => v.extend_from_slice(&p.inventory.ender_chest),
                        Store::Vehicle(id) => {
                            let c = g.vehicles.iter().find(|x| x.entity_id == *id).and_then(|x| x.container.as_deref());
                            v.extend_from_slice(&c.copied().unwrap_or([ItemStack::EMPTY; 27])[..n]);
                        }
                        Store::Block(pos) => match block(pos) {
                            Some(BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c)) => v.extend_from_slice(&c.slots),
                            Some(BlockEntityState::Hopper(h)) => v.extend_from_slice(&h.slots),
                            Some(BlockEntityState::Dispenser(d)) => v.extend_from_slice(&d.slots),
                            _ => v.extend_from_slice(&[ItemStack::EMPTY; 27]),
                        },
                    }
                }
                v
            }
            Kind::Furnace(pos) => match block(pos) {
                Some(BlockEntityState::Furnace(f)) => vec![f.input, f.fuel, f.output],
                _ => vec![ItemStack::EMPTY; 3],
            },
            Kind::Brewing(pos) => match block(pos) {
                Some(BlockEntityState::BrewingStand(b)) => b.slots.to_vec(),
                _ => vec![ItemStack::EMPTY; 5],
            },
            Kind::Lectern(pos) => return vec![self.be_item(g, dim, *pos, "Book")],
            Kind::Horse(id) => match g.mobs.iter().find(|m| m.entity_id == *id) {
                Some(m) => {
                    let mut v = vec![m.worn(7), m.worn(6)];
                    v.extend(m.keep.iter().flat_map(|k| k.items.iter()));
                    v
                }
                None => vec![ItemStack::EMPTY; 2],
            },
            Kind::Crafter(pos) => {
                let mut v = self.nbt_items(g, dim, *pos, 9);
                let result = recipes::craft(3, 3, &v).map_or(ItemStack::EMPTY, |r| r.1);
                v.extend_from_slice(&p.inventory.slots[PLAYER_PART]);
                v.push(result);
                return v;
            }
            Kind::Buttons { items, .. } => items.clone(),
            _ => m.local.clone(),
        };
        out.extend_from_slice(&p.inventory.slots[PLAYER_PART]);
        out
    }

    /// The items of the screen a player has open.
    pub(crate) fn open_slots(&self, g: &TenantInner, p: &ConnectedPlayer) -> Vec<ItemStack> {
        p.menu.as_ref().map_or_else(Vec::new, |m| self.menu_slots(g, p.entity_id, m))
    }

    /// `DataSlot`s of a menu.
    fn menu_data(&self, g: &TenantInner, eid: i32, m: &Menu) -> Vec<i32> {
        let p = &g.players[&eid];
        let block = |pos: &BlockPos| g.block_entities.get(&(p.dimension, *pos));
        match &m.kind {
            Kind::Furnace(pos) => match block(pos) {
                Some(BlockEntityState::Furnace(f)) => {
                    [f.lit_time_remaining, f.lit_total_time, f.cook_time_spent, f.cook_total_time].map(|v| v as i32).to_vec()
                }
                _ => vec![0; 4],
            },
            Kind::Brewing(pos) => match block(pos) {
                Some(BlockEntityState::BrewingStand(b)) => vec![b.brew_time as i32, b.fuel_charges as i32],
                _ => vec![0; 2],
            },
            Kind::Beacon(pos) => match block(pos) {
                Some(BlockEntityState::Beacon(b)) => vec![b.level as i32, b.primary_effect + 1, b.secondary_effect + 1],
                _ => vec![0; 3],
            },
            Kind::Crafter(pos) => {
                let d = self.crafter_disabled(g, p.dimension, *pos);
                let on = g.world_for(p.dimension).is_some_and(|w| prop(w.get_block(*pos), "triggered") == Some("true"));
                (0..9).map(|i| (d >> i & 1) as i32).chain([on as i32]).collect()
            }
            Kind::Lectern(pos) => {
                vec![self.lectern_at(g, p.dimension, *pos).1]
            }
            Kind::Smithing(_) => {
                let l = &m.local;
                vec![(!l[0].is_empty() && !l[1].is_empty() && !l[2].is_empty() && l[3].is_empty()) as i32]
            }
            Kind::Anvil { cost, .. } => vec![*cost],
            Kind::Stonecutter { selected, .. } | Kind::Loom { selected, .. } => vec![*selected],
            Kind::Enchanting { costs, clues, levels, .. } => {
                let mut v = costs.to_vec();
                v.push(p.enchant_seed);
                v.extend(clues);
                v.extend(levels);
                v
            }
            _ => Vec::new(),
        }
    }

    /// Write the slots back to where they live.
    fn store_slots(&self, g: &mut TenantInner, eid: i32, m: &mut Menu, old: &[ItemStack], s: &[ItemStack]) {
        if old == s {
            return;
        }
        g.survival_dirty = true;
        let dim = g.players[&eid].dimension;
        let inv = |g: &mut TenantInner, part: &[ItemStack]| {
            if let Some(p) = g.players.get_mut(&eid) {
                p.inventory.slots[PLAYER_PART].copy_from_slice(part);
            }
        };
        let mut touched: Vec<BlockPos> = Vec::new();
        let own = match &m.kind {
            Kind::Inventory => {
                if let Some(p) = g.players.get_mut(&eid) {
                    p.inventory.slots.copy_from_slice(s);
                }
                return;
            }
            Kind::Storage(l) => {
                let mut at = 0;
                for store in l.clone() {
                    let n = self.store_len(g, dim, &store);
                    let part = &s[at..at + n];
                    let changed = part != &old[at..at + n];
                    at += n;
                    if !changed {
                        continue;
                    }
                    match store {
                        Store::Ender(_) => {
                            if let Some(p) = g.players.get_mut(&eid) {
                                p.inventory.ender_chest.copy_from_slice(part);
                            }
                        }
                        Store::Vehicle(id) => {
                            if let Some(c) = g.vehicles.iter_mut().find(|x| x.entity_id == id).and_then(|x| x.container.as_deref_mut()) {
                                c[..n].copy_from_slice(part);
                            }
                        }
                        Store::Block(pos) => {
                            match g.block_entities.get_mut(&(dim, pos)) {
                                Some(BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c)) => c.slots.copy_from_slice(part),
                                Some(BlockEntityState::Hopper(h)) => h.slots.copy_from_slice(part),
                                Some(BlockEntityState::Dispenser(d)) => d.slots.copy_from_slice(part),
                                _ => {}
                            }
                            touched.push(pos);
                        }
                    }
                }
                at
            }
            Kind::Furnace(pos) => {
                if let Some(BlockEntityState::Furnace(f)) = g.block_entities.get_mut(&(dim, *pos)) {
                    f.set_items(&s[..3]);
                }
                touched.push(*pos);
                3
            }
            Kind::Brewing(pos) => {
                if let Some(BlockEntityState::BrewingStand(b)) = g.block_entities.get_mut(&(dim, *pos)) {
                    b.slots.copy_from_slice(&s[..5]);
                }
                touched.push(*pos);
                5
            }
            Kind::Crafter(pos) => {
                let pos = *pos;
                self.set_nbt_items(g, dim, pos, &s[..9]);
                inv(g, &s[9..45]);
                self.crafter_changed(g, dim, pos);
                return;
            }
            Kind::Lectern(_) => return,
            Kind::Horse(id) => {
                let id = *id;
                let n = s.len() - 36;
                if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
                    for (i, slot) in [(0, 7), (1, 6)] {
                        if s[i] != old[i] {
                            m.wear(slot, s[i]);
                            m.always_drop(slot);
                            m.ext_mut().persistence_required = true;
                        }
                    }
                    if let Some(k) = m.keep.as_mut().filter(|k| k.items.len() == n - 2) {
                        k.items.copy_from_slice(&s[2..n]);
                    }
                }
                for (i, slot) in [(0, 7), (1, 6)] {
                    if s[i] != old[i] && !s[i].is_empty() {
                        self.equip_sound(g, id, slot, &s[i]);
                    }
                }
                n
            }
            _ => {
                let n = m.local.len();
                m.local.copy_from_slice(&s[..n]);
                if let Kind::Merchant { eid: mob, .. } = m.kind {
                    if s[..2] != old[..2] {
                        self.trade_updated(g, mob, !s[2].is_empty());
                    }
                }
                n
            }
        };
        inv(g, &s[own..own + 36]);
        let interner = self.interner.clone();
        for pos in touched {
            self.block_entity_changed_locked(g, dim, pos, &interner);
        }
    }

    /// Comparators next to a crafter count its filled or disabled slots.
    pub(crate) fn crafter_changed(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let off = self.crafter_disabled(g, dim, pos);
        let n = self.nbt_items(g, dim, pos, 9).iter().enumerate().filter(|(i, s)| !s.is_empty() || off >> i & 1 != 0).count();
        let now = g.meta.world_age.max(0) as u64;
        let interner = self.interner.clone();
        let ev = g.world_for_mut(dim).update_container_signal(pos, n as u8, now, &interner);
        self.broadcast_world_events_locked(g, dim, ev);
    }

    /// `ServerPlayer.openMenu`
    pub(crate) fn open_menu(&self, g: &mut TenantInner, eid: i32, kind: Kind, title: &Text) {
        if g.players[&eid].menu.is_some() {
            self.close_menu(g, eid, false, false);
        }
        let comp = self.compression();
        let dim = g.players[&eid].dimension;
        let shown = match &kind {
            Kind::Inventory => return,
            Kind::Storage(_) => match self.menu_type(g, dim, &kind) {
                MenuType::Container { size: 5, .. } => 16,
                MenuType::Container { size: 9, .. } => 6,
                MenuType::Container { shulker: true, .. } => 20,
                MenuType::Container { size: 54, .. } => 5,
                _ => 2,
            },
            Kind::Furnace(p) => match g.block_entities.get(&(dim, *p)) {
                Some(BlockEntityState::Furnace(f)) => [14, 10, 22][f.station.min(2) as usize],
                _ => 14,
            },
            Kind::Brewing(_) => 11,
            Kind::Beacon(_) => 9,
            Kind::Crafter(_) => 7,
            Kind::Lectern(_) => 17,
            Kind::Crafting(_) => 12,
            Kind::Smithing(_) => 21,
            Kind::Anvil { .. } => 8,
            Kind::Grindstone(_) => 15,
            Kind::Stonecutter { .. } => 24,
            Kind::Loom { .. } => 18,
            Kind::Cartography { .. } => 23,
            Kind::Enchanting { .. } => 13,
            Kind::Merchant { .. } => 19,
            Kind::Horse(_) => -1,
            Kind::Buttons { items, .. } => items.len() as i32 / 9 - 1,
        };
        let size = if let MenuType::Horse { size, .. } = self.menu_type(g, dim, &kind) { size } else { 0 };
        let Some(p) = g.players.get_mut(&eid) else { return };
        p.next_window_id = p.next_window_id % 100 + 1;
        let id = p.next_window_id;
        let _ = p.tx.try_send(if let Kind::Horse(horse) = kind {
            encode_horse_screen_open(id, size as i32 / 3, horse, comp)
        } else {
            encode_open_screen(id, shown, title, comp)
        });
        let mut m = Box::new(Menu::new(id, kind));
        let env = self.menu_env(g, eid, &m.kind);
        let mut s = self.menu_slots(g, eid, &m);
        if !m.local.is_empty() {
            recompute(&mut m.kind, &mut s, &env);
        }
        self.send_all(g, eid, &mut m);
        let stores = if let Kind::Storage(l) = &m.kind { l.clone() } else { Vec::new() };
        if let Some(p) = g.players.get_mut(&eid) {
            p.menu = Some(m);
        }
        self.openers_changed(g, dim, eid, &stores, true);
    }

    /// `sendAllDataToRemote`
    fn send_all(&self, g: &mut TenantInner, eid: i32, m: &mut Menu) {
        let comp = self.compression();
        let (slots, data) = (self.menu_slots(g, eid, m), self.menu_data(g, eid, m));
        let Some(p) = g.players.get_mut(&eid) else { return };
        let cursor = p.inventory.cursor;
        let _ = p.tx.try_send(encode_container_set_content(m.id, m.next_state(), &slots, cursor, comp));
        for (i, v) in data.iter().enumerate() {
            let _ = p.tx.try_send(encode_container_set_data(m.id, i as i16, *v as i16, comp));
        }
        let off = p.inventory.slots[45];
        let own = if m.id == 0 { m.next_state() } else { p.own.next_state() };
        let _ = p.tx.try_send(encode_container_set_slot(0, own, 45, off, comp));
        m.remote = slots.into_iter().map(Remote::Known).collect();
        m.remote_cursor = Remote::Known(cursor);
        m.remote_data = data;
    }

    /// `broadcastChanges`; `part` limits it to the slots no other open menu shows.
    fn broadcast_menu(&self, g: &mut TenantInner, eid: i32, m: &mut Menu, only_own: bool) {
        let comp = self.compression();
        let (slots, data) = (self.menu_slots(g, eid, m), self.menu_data(g, eid, m));
        let Some(p) = g.players.get_mut(&eid) else { return };
        for (i, s) in slots.iter().enumerate() {
            if only_own && PLAYER_PART.contains(&i) {
                m.remote[i] = Remote::Known(*s);
            } else if !m.remote[i].matches(s) {
                m.remote[i] = Remote::Known(*s);
                let _ = p.tx.try_send(encode_container_set_slot(m.id, m.next_state(), i as i16, *s, comp));
            }
        }
        if only_own {
            return;
        }
        let cursor = p.inventory.cursor;
        if !m.remote_cursor.matches(&cursor) {
            m.remote_cursor = Remote::Known(cursor);
            let _ = p.tx.try_send(encode_set_cursor_item(cursor, comp));
        }
        for (i, v) in data.iter().enumerate() {
            if m.remote_data.get(i) != Some(v) {
                let _ = p.tx.try_send(encode_container_set_data(m.id, i as i16, *v as i16, comp));
            }
        }
        m.remote_data = data;
    }

    /// `ServerPlayer.tick`: keep the open screens up to date and close those out of reach.
    pub(crate) fn tick_menus(&self, g: &mut TenantInner) {
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let Some(p) = g.players.get_mut(&eid) else { continue };
            let menu = p.menu.take();
            let mut own = std::mem::replace(&mut p.own, Box::new(Menu::inventory()));
            let open = menu.is_some();
            if let Some(mut m) = menu {
                self.broadcast_menu(g, eid, &mut m, false);
                let valid = self.menu_valid(g, eid, &m);
                if let Some(p) = g.players.get_mut(&eid) {
                    p.menu = Some(m);
                }
                if !valid {
                    self.broadcast_menu(g, eid, &mut own, true);
                    if let Some(p) = g.players.get_mut(&eid) {
                        p.own = own;
                    }
                    self.close_menu(g, eid, true, false);
                    continue;
                }
            }
            self.broadcast_menu(g, eid, &mut own, open);
            if let Some(p) = g.players.get_mut(&eid) {
                p.own = own;
            }
        }
    }

    /// Tell a player now, and not at the end of the tick, what changed in the inventory.
    pub(super) fn show_own_slots(&self, g: &mut TenantInner, eid: i32) {
        let Some(mut own) = g.players.get_mut(&eid).map(|p| std::mem::replace(&mut p.own, Box::new(Menu::inventory()))) else { return };
        self.broadcast_menu(g, eid, &mut own, false);
        if let Some(p) = g.players.get_mut(&eid) {
            p.own = own;
        }
    }

    /// `stillValid`
    fn menu_valid(&self, g: &TenantInner, eid: i32, m: &Menu) -> bool {
        let p = &g.players[&eid];
        if p.vitals.is_dead || p.sleep.bed.is_some() {
            return false;
        }
        let Some(w) = g.world_for(p.dimension) else { return false };
        let near = |b: &BlockPos, extra: f64| {
            let eye = p.y + super::player_move::dims(p).2;
            let d = |v: f64, lo: i32| (lo as f64 - v).max(v - (lo as f64 + 1.0)).max(0.0);
            let range = player_attribute(p, "block_interaction_range") + extra;
            d(p.x, b.x).powi(2) + d(eye, b.y).powi(2) + d(p.z, b.z).powi(2) < range * range
        };
        let is = |b: &BlockPos, f: &dyn Fn(&str) -> bool| f(block_name(w.get_block(*b))) && near(b, 4.0);
        match &m.kind {
            Kind::Inventory | Kind::Buttons { .. } => true,
            Kind::Storage(l) => l.iter().all(|s| match s {
                Store::Block(b) => g.block_entities.contains_key(&(p.dimension, *b)) && near(b, 4.0),
                Store::Ender(b) => is(b, &|n| n == "ender_chest"),
                Store::Vehicle(id) => g.vehicles.iter().any(|v| {
                    v.entity_id == *id && v.dimension == p.dimension && {
                        let r = player_attribute(p, "entity_interaction_range") + 4.0;
                        (v.x - p.x).powi(2) + (v.y - p.y).powi(2) + (v.z - p.z).powi(2) < r * r
                    }
                }),
            }),
            Kind::Furnace(b) => matches!(g.block_entities.get(&(p.dimension, *b)), Some(BlockEntityState::Furnace(_))) && near(b, 4.0),
            Kind::Brewing(b) => is(b, &|n| n == "brewing_stand"),
            Kind::Beacon(b) => is(b, &|n| n == "beacon"),
            Kind::Crafter(b) => is(b, &|n| n == "crafter"),
            Kind::Lectern(b) => is(b, &|n| n == "lectern") && prop(w.get_block(*b), "has_book") == Some("true"),
            Kind::Crafting(b) => is(b, &|n| n == "crafting_table"),
            Kind::Smithing(b) => is(b, &|n| n == "smithing_table"),
            Kind::Anvil { pos, .. } => is(pos, &|n| n.ends_with("anvil")),
            Kind::Grindstone(b) => is(b, &|n| n == "grindstone"),
            Kind::Stonecutter { pos, .. } => is(pos, &|n| n == "stonecutter"),
            Kind::Loom { pos, .. } => is(pos, &|n| n == "loom"),
            Kind::Cartography { pos, .. } => is(pos, &|n| n == "cartography_table"),
            Kind::Enchanting { pos, .. } => is(pos, &|n| n == "enchanting_table"),
            Kind::Horse(id) => g.mobs.iter().any(|v| {
                let r = player_attribute(p, "entity_interaction_range") + 4.0;
                let b = super::dispenser::mob_box(v);
                let eye = [p.x, p.y + super::player_move::dims(p).2, p.z];
                let d = |k: usize| (b.min[k] - eye[k]).max(eye[k] - b.max[k]).max(0.0);
                let size = v.keep.as_ref().map_or(0, |k| k.items.len());
                v.entity_id == *id
                    && v.health > 0.0
                    && v.dimension == p.dimension
                    && (m.remote.is_empty() || m.remote.len() == size + 38)
                    && d(0).powi(2) + d(1).powi(2) + d(2).powi(2) < r * r
            }),
            Kind::Merchant { eid: mob, .. } => g.mobs.iter().any(|v| {
                let r = player_attribute(p, "entity_interaction_range") + 4.0;
                let customer = super::villager::villager(v).and_then(|v| v.customer);
                v.entity_id == *mob
                    && v.health > 0.0
                    && customer.is_none_or(|c| c == eid)
                    && (v.x - p.x).powi(2) + (v.y - p.y).powi(2) + (v.z - p.z).powi(2) < r * r
            }),
        }
    }

    /// Close the open screen (`closeContainer` with `tell`, `doCloseContainer` otherwise). Of a
    /// player who is `gone` everything falls to the ground.
    pub(crate) fn close_menu(&self, g: &mut TenantInner, eid: i32, tell: bool, gone: bool) {
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid) else { return };
        let menu = p.menu.take();
        let dim = p.dimension;
        match menu.as_ref().map(|m| &m.kind) {
            Some(Kind::Merchant { eid: mob, .. }) => self.stop_trading(g, *mob),
            Some(Kind::Buttons { menu, .. }) => self.plugin_menu_closed(g, eid, *menu),
            _ => {}
        }
        let Some(p) = g.players.get_mut(&eid) else { return };
        if let Some(m) = menu.as_ref().filter(|_| tell) {
            let _ = p.tx.try_send(encode_container_close_cb(m.id, comp));
        }
        if tell && menu.is_none() {
            return;
        }
        let carried = std::mem::replace(&mut p.inventory.cursor, ItemStack::EMPTY);
        let mut grid: Vec<ItemStack> = Vec::new();
        let mut drop: Vec<ItemStack> = Vec::new();
        let mut stores = Vec::new();
        match menu.map(|m| *m) {
            None => {
                // InventoryMenu.removed: the crafting grid
                grid.extend(p.inventory.slots[1..5].iter_mut().map(|s| std::mem::replace(s, ItemStack::EMPTY)));
                p.inventory.slots[0] = ItemStack::EMPTY;
            }
            Some(mut m) => {
                // AbstractContainerMenu.transferState
                let base = m.remote.len().saturating_sub(36);
                if !matches!(m.kind, Kind::Lectern(_) | Kind::Crafter(_)) {
                    for (i, r) in m.remote.drain(base..).enumerate() {
                        p.own.remote[PLAYER_PART.start + i] = r;
                    }
                }
                match m.kind {
                    Kind::Storage(l) => stores = l,
                    Kind::Beacon(_) => drop.push(m.local[0]),
                    Kind::Crafting(_) => grid.extend_from_slice(&m.local[1..10]),
                    Kind::Enchanting { .. } => grid.extend_from_slice(&m.local),
                    _ if !m.local.is_empty() => grid.extend_from_slice(&m.local[..m.local.len() - 1]),
                    _ => {}
                }
            }
        }
        let mut back = vec![carried];
        if gone {
            drop.append(&mut back);
        }
        if gone || p.vitals.health <= 0.0 {
            drop.append(&mut grid);
        }
        back.append(&mut grid);
        let held = p.held_slot;
        for s in back.into_iter().filter(|s| !s.is_empty()) {
            let (touched, left) = place_item_back_in_inventory(&mut p.inventory, held, s);
            for slot in touched {
                let c = match slot {
                    0..=8 => 36 + slot,
                    40 => 45,
                    _ => slot,
                };
                let _ = p.tx.try_send(encode_set_player_inventory(slot as i32, p.inventory.slots[c], comp));
            }
            drop.extend(left);
        }
        for s in drop.into_iter().filter(|s| !s.is_empty()) {
            self.throw_item(g, eid, s, false);
        }
        self.openers_changed(g, dim, eid, &stores, false);
    }

    /// `ContainerOpenersCounter`: lids, barrel doors and their sounds.
    fn openers_changed(&self, g: &mut TenantInner, dim: Dimension, eid: i32, stores: &[Store], opening: bool) {
        if g.players.get(&eid).is_some_and(|p| p.gamemode == 3) {
            return;
        }
        for s in stores {
            let (Store::Block(pos) | Store::Ender(pos)) = *s else { continue };
            let n = g
                .players
                .values()
                .filter(|p| p.dimension == dim && p.gamemode != 3)
                .filter(|p| p.menu.as_ref().is_some_and(|m| matches!(&m.kind, Kind::Storage(l) if l.contains(s))))
                .count() as u8;
            let first = opening && n == 1;
            let last = !opening && n == 0;
            let st = g.world_for_mut(dim).get_block(pos);
            let kind = block_name(st);
            let block = atomic_data::state_to_block_id(st);
            if (first || last) && !matches!(kind, "hopper" | "dispenser" | "dropper") {
                g.block_event(dim, if first { Event::ContainerOpen } else { Event::ContainerClose }, pos, eid);
            }
            let (sound, mut at) = match kind {
                "ender_chest" => ("block.ender_chest", Some([0.0; 3])),
                "barrel" => ("block.barrel", prop(st, "facing").and_then(Dir::from_name).map(|d| {
                    let o = BlockPos::new(0, 0, 0).offset_face(d as i32);
                    [o.x as f64 / 2.0, o.y as f64 / 2.0, o.z as f64 / 2.0]
                })),
                n if n.ends_with("shulker_box") => ("block.shulker_box", Some([0.0; 3])),
                "chest" | "trapped_chest" => ("block.chest", Some([0.0; 3])),
                _ => continue,
            };
            if let Some((q, left)) = chest_partner(g, dim, pos) {
                // The right half makes the noise, in the middle of both.
                at = (!left).then(|| [(q.x - pos.x) as f64 / 2.0, 0.0, (q.z - pos.z) as f64 / 2.0]);
            }
            if let Some(o) = at.filter(|_| first || last) {
                let pitch = g.world_for_mut(dim).rand_f32() * 0.1 + 0.9;
                let p = (pos.x as f64 + 0.5 + o[0], pos.y as f64 + 0.5 + o[1], pos.z as f64 + 0.5 + o[2]);
                g.play_sound(dim, p, &format!("{sound}.{}", if first { "open" } else { "close" }), 4, 0.5, pitch, None, self.compression());
            }
            if kind == "barrel" {
                if first || last {
                    let ns = atomic_data::block_state::with_property(st, "open", if first { "true" } else { "false" }).unwrap_or(st);
                    let interner = self.interner.clone();
                    self.set_state(g, dim, &interner, pos, ns, 3);
                }
            } else {
                let interner = self.interner.clone();
                self.world_act(g, dim, &interner, |w, _| atomic_world::vredstone::block_event(w, pos, block, 1, n));
            }
            if kind == "trapped_chest" {
                let now = g.meta.world_age.max(0) as u64;
                let interner = self.interner.clone();
                let ev = g.world_for_mut(dim).set_emitted(pos, n, now, &interner);
                self.broadcast_world_events_locked(g, dim, ev);
            }
        }
    }

    pub fn handle_container_close(&self, eid: i32) {
        let g = &mut *self.inner.lock();
        self.close_menu(g, eid, false, false);
    }

    /// `handleContainerClick`
    pub fn handle_container_click(&self, eid: i32, pkt: &ContainerClickPacket) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get_mut(&eid).filter(|p| p.gamemode != 3 && !p.vitals.is_dead) else { return };
        let own = pkt.window_id == 0;
        if own != p.menu.is_none() {
            return;
        }
        let mut m = if own { std::mem::replace(&mut p.own, Box::new(Menu::inventory())) } else { p.menu.take().expect("open menu") };
        let put_back = |g: &mut TenantInner, m: Box<Menu>| {
            if let Some(p) = g.players.get_mut(&eid) {
                if own {
                    p.own = m;
                } else {
                    p.menu = Some(m);
                }
            }
        };
        if m.id != pkt.window_id || !self.menu_valid(g, eid, &m) {
            return put_back(g, m);
        }
        if let Kind::Buttons { menu, items } = &m.kind {
            let (menu, on_button) = (*menu, usize::try_from(pkt.slot).is_ok_and(|s| s < items.len()));
            // Whatever the client moved goes back to where it was.
            self.send_all(g, eid, &mut m);
            put_back(g, m);
            if on_button {
                self.plugin_menu_clicked(g, eid, menu, pkt.slot, pkt.button, pkt.mode);
            }
            return;
        }
        let p = &g.players[&eid];
        let dim = p.dimension;
        let env = self.menu_env(g, eid, &m.kind);
        let mt = self.menu_type(g, dim, &m.kind);
        let before = self.menu_slots(g, eid, &m);
        if pkt.slot < -1 && pkt.slot != -999 || pkt.slot as i32 >= before.len() as i32 {
            return put_back(g, m);
        }
        let stale = pkt.state_id != m.state;
        let mut slots = before.clone();
        let (mut cursor, mut offhand) = (p.inventory.cursor, p.inventory.slots[45]);
        let held = cursor;
        let locked = match &m.kind {
            Kind::Anvil { cost, .. } => !(env.creative || env.level >= *cost) || *cost <= -1,
            Kind::Crafter(_) => true,
            _ => false,
        };
        let state = RefCell::new((&mut m.kind, Vec::new()));
        let mut drag = std::mem::take(&mut m.drag);
        let mut hooks = ClickHooks {
            on_result_taken: &mut |s: &mut [ItemStack]| {
                let (k, e) = &mut *state.borrow_mut();
                taken(k, s, &env, e);
            },
            on_changed: &mut |s: &mut [ItemStack]| recompute(state.borrow_mut().0, s, &env),
            creative: env.creative,
            result_locked: locked,
            picked: &mut m.picked,
            sound: None,
        };
        let drops = do_click(
            mt,
            &mut slots,
            &mut cursor,
            &mut drag,
            pkt.slot as i32,
            pkt.button as i32,
            pkt.mode,
            &mut offhand,
            &mut hooks,
        );
        let heard = hooks.sound;
        let effects = state.into_inner().1;
        m.drag = drag;
        self.store_slots(g, eid, &mut m, &before, &slots);
        if matches!(m.kind, Kind::Brewing(_)) {
            // BrewingStandMenu.PotionSlot.onTake
            for (was, now) in before.iter().zip(&slots).take(3) {
                if was.potion_id != 0 && now != was {
                    let brewed = atomic_data::POTIONS.get(was.potion_id as usize - 1).map_or("", |p| p.name);
                    self.criterion(g, eid, "brewed_potion", &|_, w, _| w["potion"].as_str().is_none_or(|p| p.trim_start_matches("minecraft:") == brewed));
                }
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.inventory.cursor = cursor;
            if !own {
                p.inventory.slots[45] = offhand;
            }
        }
        for (i, h) in &pkt.changed_slots {
            if let Some(r) = m.remote.get_mut(*i as usize) {
                *r = Remote::Claimed(*h);
            }
        }
        m.remote_cursor = Remote::Claimed(pkt.carried);
        if stale {
            self.send_all(g, eid, &mut m);
        } else {
            self.broadcast_menu(g, eid, &mut m, false);
        }
        let kind = m.kind.clone();
        put_back(g, m);
        // ItemStack.onCraftedBy: whatever there is more of now than before
        let out = result_slot(&kind).filter(|i| *i == pkt.slot as usize).map(|i| before[i]);
        if let Some(r) = out.filter(|r| !r.is_empty()) {
            let count = |l: &[ItemStack]| l.iter().enumerate().filter(|(i, s)| *i != pkt.slot as usize && s.item_id == r.item_id).map(|x| x.1.count as i32).sum::<i32>();
            let one = |s: &ItemStack| if s.item_id == r.item_id { s.count as i32 } else { 0 };
            let made = count(&slots) + one(&cursor) + drops.iter().map(one).sum::<i32>() - count(&before) - one(&held);
            if made > 0 {
                self.award_stat(g, eid, super::stats::CRAFTED, r.item_id as u16, made);
                if matches!(kind, Kind::Merchant { .. }) {
                    self.award_custom(g, eid, "traded_with_villager", 1);
                }
            }
        }
        if let Some(s) = heard {
            self.bundle_sound(g, eid, s);
        }
        for d in drops {
            if !self.may_drop(g, eid, &d) {
                let left = g.players.get_mut(&eid).and_then(|p| place_item_back_in_inventory(&mut p.inventory, p.held_slot, d).1);
                left.into_iter().for_each(|d| self.throw_item(g, eid, d, false));
                continue;
            }
            self.throw_item(g, eid, d, false);
            self.award_dropped(g, eid, &d);
            self.dropped(g, eid, &d);
        }
        for e in effects {
            self.menu_effect(g, eid, dim, &kind, e);
        }
    }

    /// Close a crafting table and the like, whose items go back to the player. Menus of plugins stay.
    pub(crate) fn put_grid_back(&self, g: &mut TenantInner, eid: i32) {
        if g.players.get(&eid).and_then(|p| p.menu.as_ref()).is_some_and(|m| !matches!(m.kind, Kind::Buttons { .. })) {
            self.close_menu(g, eid, true, false);
        }
    }

    /// `handleBundleItemSelectedPacket`
    pub fn handle_select_bundle_item(&self, eid: i32, slot: i32, index: i32) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get(&eid).filter(|_| slot >= 0) else { return };
        let m = p.menu.as_deref().unwrap_or(&p.own);
        let slots = self.menu_slots(g, eid, m);
        let Some(s) = slots.get(slot as usize) else { return };
        let picked = super::bundles::toggle(m.picked, slot as usize, s, index);
        if let Some(p) = g.players.get_mut(&eid) {
            p.menu.as_deref_mut().unwrap_or(&mut p.own).picked = picked;
        }
    }

    /// `handlePlaceRecipe`
    pub fn handle_place_recipe(&self, eid: i32, window: i32, display: i32, all: bool) {
        let g = &mut *self.inner.lock();
        let Some(r) = recipes::displayed(display) else { return };
        let Some(p) = g.players.get_mut(&eid).filter(|p| p.gamemode != 3 && p.adv.recipes.contains(&r.id)) else { return };
        let creative = p.gamemode == 1;
        let own = p.menu.is_none();
        let mut m = p.menu.take().unwrap_or_else(|| std::mem::replace(&mut p.own, Box::new(Menu::inventory())));
        // Where the cells begin, how many there are in a row, where the inventory begins
        let place = match (&m.kind, r.kind) {
            (Kind::Inventory, k) if !matches!(k, recipes::Kind::Cooking(_)) => Some((1, 2, 9)),
            (Kind::Crafting(_), k) if !matches!(k, recipes::Kind::Cooking(_)) => Some((1, 3, 10)),
            (Kind::Furnace(_), recipes::Kind::Cooking(_)) => Some((0, 1, 3)),
            _ => None,
        };
        let mut ghost = false;
        if let Some((from, n, inv)) = place.filter(|_| m.id == window && self.menu_valid(g, eid, &m)) {
            let env = self.menu_env(g, eid, &m.kind);
            let before = self.menu_slots(g, eid, &m);
            let mut slots = before.clone();
            let mut grid = slots[from..from + n * n].to_vec();
            if n == 1 {
                // A furnace gives back what it has made, too.
                grid.push(slots[2]);
            }
            // The hotbar comes first in an inventory.
            let mut items: Vec<ItemStack> = slots[inv + 27..inv + 36].iter().chain(&slots[inv..inv + 27]).copied().collect();
            if let Some(done) = recipes::lay_out(r, n, n, &mut grid, &mut items, all, creative) {
                ghost = !done;
                slots[from..from + n * n].copy_from_slice(&grid[..n * n]);
                if n == 1 {
                    slots[2] = grid[1];
                }
                slots[inv + 27..inv + 36].copy_from_slice(&items[..9]);
                slots[inv..inv + 27].copy_from_slice(&items[9..]);
                recompute(&mut m.kind, &mut slots, &env);
                // The grid was empty in between, and with it the result; a crafting table keeps quiet about it.
                if n == 2 && !before[0].is_empty() && slots != before {
                    if let Some(p) = g.players.get(&eid) {
                        let _ = p.tx.try_send(encode_container_set_slot(m.id, m.next_state(), 0, ItemStack::EMPTY, self.compression()));
                    }
                    m.remote[0] = Remote::Known(ItemStack::EMPTY);
                }
                self.store_slots(g, eid, &mut m, &before, &slots);
                self.broadcast_menu(g, eid, &mut m, false);
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            if ghost {
                let _ = p.tx.try_send(self.ghost_recipe(window, r));
            }
            if own {
                p.own = m;
            } else {
                p.menu = Some(m);
            }
        }
    }

    fn menu_effect(&self, g: &mut TenantInner, eid: i32, dim: Dimension, kind: &Kind, e: Effect) {
        let comp = self.compression();
        let pos = match kind {
            Kind::Furnace(p) | Kind::Grindstone(p) => *p,
            Kind::Anvil { pos, .. } | Kind::Stonecutter { pos, .. } | Kind::Loom { pos, .. } | Kind::Cartography { pos, .. } => *pos,
            _ => BlockPos::new(0, 0, 0),
        };
        let centre = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
        match e {
            Effect::FurnaceXp => {
                let Some(BlockEntityState::Furnace(f)) = g.block_entities.get_mut(&(dim, pos)) else { return };
                // createExperience per recipe
                let (station, recipes) = (f.station, std::mem::take(&mut f.recipes));
                let p = &g.players[&eid];
                let at = (p.x, p.y, p.z);
                for (input, _) in &recipes {
                    if let Some(r) = recipes::cooked(station, *input) {
                        self.crafted(g, eid, r, &[]);
                    }
                }
                for (input, n) in recipes {
                    let each = atomic_data::match_cooking(station, input).map_or(0.0, |r| r.xp_x100 as f32 / 100.0);
                    let xp = each * n as f32;
                    let xp = xp.floor() as i32 + (xp.fract() != 0.0 && g.world_for_mut(dim).rand_f32() < xp.fract()) as i32;
                    if xp > 0 {
                        self.award_xp_locked(g, dim, at, xp);
                    }
                }
            }
            Effect::AnvilUsed(cost) => {
                let Some(p) = g.players.get_mut(&eid) else { return };
                let creative = p.gamemode == 1;
                if !creative {
                    p.vitals.give_experience_levels(-cost);
                }
                let st = g.world_for_mut(dim).get_block(pos);
                let breaks = !creative && tagged(st, "anvil") && g.world_for_mut(dim).rand_f32() < 0.12;
                let next = match block_name(st) {
                    "anvil" => Some("chipped_anvil"),
                    "chipped_anvil" => Some("damaged_anvil"),
                    _ => None,
                };
                let interner = self.interner.clone();
                match next.and_then(atomic_data::default_state_by_name).filter(|_| breaks) {
                    Some(n) => {
                        let n = atomic_data::block_state::with_property(n, "facing", prop(st, "facing").unwrap_or("north")).unwrap_or(n);
                        self.set_state(g, dim, &interner, pos, n, 2);
                        g.level_event(dim, 1030, pos, 0, false, comp);
                    }
                    None if breaks => {
                        self.set_state(g, dim, &interner, pos, blocks::AIR, 3);
                        g.level_event(dim, 1029, pos, 0, false, comp);
                    }
                    None => g.level_event(dim, 1030, pos, 0, false, comp),
                }
            }
            Effect::Grindstone(xp) => {
                if xp > 0 {
                    let half = (xp + 1) / 2;
                    let n = half + g.world_for_mut(dim).rand_int(half as u32) as i32;
                    self.award_xp_locked(g, dim, centre, n);
                }
                g.level_event(dim, 1042, pos, 0, false, comp);
            }
            Effect::Crafted(r, from) => self.crafted(g, eid, r, &from),
            Effect::Give(s) => self.give_or_drop(g, eid, s),
            Effect::Sound(s) => g.play_sound(dim, centre, s, 4, 1.0, 1.0, None, comp),
            Effect::Trade(i) => {
                if let Kind::Merchant { eid: mob, offers, .. } = kind {
                    self.process_trade(g, *mob, eid, i, offers[i].uses);
                }
            }
        }
    }

    /// `clickMenuButton`
    pub fn handle_container_button_click(&self, eid: i32, window: i32, button: i32) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get_mut(&eid).filter(|p| p.gamemode != 3) else { return };
        let Some(mut m) = p.menu.take() else { return };
        let ok = m.id == window && self.menu_valid(g, eid, &m) && self.menu_button(g, eid, &mut m, button);
        if ok {
            self.broadcast_menu(g, eid, &mut m, false);
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.menu = Some(m);
        }
    }

    fn menu_button(&self, g: &mut TenantInner, eid: i32, m: &mut Menu, button: i32) -> bool {
        let dim = g.players[&eid].dimension;
        let env = self.menu_env(g, eid, &m.kind);
        match &mut m.kind {
            Kind::Stonecutter { selected, .. } => {
                if *selected == button {
                    return false;
                }
                let n = if m.local[0].is_empty() { 0 } else { atomic_data::stonecutting_for_item(m.local[0].item_id as u16).len() };
                if (0..n as i32).contains(&button) {
                    *selected = button;
                    m.local[1] = cut(&m.local[0], button);
                }
                true
            }
            Kind::Loom { selected, patterns, .. } => {
                let Some(p) = patterns.get(button.max(0) as usize).filter(|_| button >= 0) else { return false };
                *selected = button;
                m.local[3] = loom_result(&m.local[0], &m.local[1], p);
                true
            }
            Kind::Enchanting { pos, costs, .. } => {
                let (pos, i) = (*pos, button + 1);
                let Some(cost) = costs.get(button.max(0) as usize).copied().filter(|_| button >= 0) else { return false };
                let lapis = if name(&m.local[1]) == "lapis_lazuli" { m.local[1].count as i32 } else { 0 };
                let able = env.creative || lapis >= i && env.level >= i && env.level >= cost;
                if !able || cost <= 0 || m.local[0].is_empty() {
                    return false;
                }
                let (list, _) = enchantment_list(env.seed, &m.local[0], button, cost);
                if list.is_empty() {
                    return true;
                }
                if name(&m.local[0]) == "book" {
                    if let Some(id) = atomic_data::item_id_by_name("enchanted_book") {
                        m.local[0].item_id = id as i32;
                    }
                }
                let mut all = enchantments(&m.local[0]);
                all.extend(list);
                set_enchantments(&mut m.local[0], all);
                let seed = g.world_for_mut(dim).rand_u64() as i32;
                if let Some(p) = g.players.get_mut(&eid) {
                    if !env.creative {
                        (0..i).for_each(|_| shrink(&mut m.local[1]));
                    }
                    // Player.onEnchantmentPerformed
                    p.vitals.xp_level -= i;
                    if p.vitals.xp_level < 0 {
                        (p.vitals.xp_level, p.vitals.xp_progress, p.vitals.xp_total) = (0, 0.0, 0);
                    }
                    p.vitals.dirty_xp = true;
                    p.enchant_seed = seed;
                }
                g.survival_dirty = true;
                let done = m.local[0];
                self.award_custom(g, eid, "enchant_item", 1);
                self.criterion(g, eid, "enchanted_item", &|_, w, _| {
                    super::advancements::item_matches(&w["item"], &done) && super::advancements::within(&w["levels"], i as f64)
                });
                let env = self.menu_env(g, eid, &m.kind);
                let mut s = m.local.clone();
                recompute(&mut m.kind, &mut s, &env);
                let pitch = g.world_for_mut(dim).rand_f32() * 0.1 + 0.9;
                let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
                g.play_sound(dim, at, "block.enchantment_table.use", 4, 1.0, pitch, None, self.compression());
                true
            }
            Kind::Lectern(pos) => {
                let pos = *pos;
                let page = self.menu_data(g, eid, m)[0];
                match button {
                    1 => self.lectern_page(g, dim, pos, page - 1),
                    2 => self.lectern_page(g, dim, pos, page + 1),
                    3 => {
                        if g.players[&eid].gamemode == 2 {
                            return false;
                        }
                        let book = self.be_item(g, dim, pos, "Book");
                        self.set_lectern_book(g, dim, pos, ItemStack::EMPTY);
                        let st = g.world_for_mut(dim).get_block(pos);
                        let ns = ["has_book", "powered"].iter().fold(st, |s, k| {
                            atomic_data::block_state::with_property(s, k, "false").unwrap_or(s)
                        });
                        let interner = self.interner.clone();
                        self.set_state(g, dim, &interner, pos, ns, 3);
                        self.block_entity_changed_locked(g, dim, pos, &interner);
                        let mut book = book;
                        if let Some(p) = g.players.get_mut(&eid) {
                            book.count = p.inventory.add_stack(book);
                        }
                        self.throw_item(g, eid, book, false);
                    }
                    b if b >= 100 => self.lectern_page(g, dim, pos, b - 100),
                    _ => return false,
                }
                true
            }
            _ => false,
        }
    }

    /// `LecternBlockEntity.setPage` with its redstone pulse.
    fn lectern_page(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, page: i32) {
        let (pages, old) = self.lectern_at(g, dim, pos);
        let new = super::books::clamp_page(page, pages);
        if new == old {
            return;
        }
        g.block_entity_extra.entry((dim, pos)).or_default().put("Page", Tag::Int(new));
        g.survival_dirty = true;
        // LecternBlock.signalPageChange
        let st = g.world_for_mut(dim).get_block(pos);
        let signal = self.lectern_signal(g, dim, pos);
        let now = g.meta.world_age.max(0) as u64;
        let interner = self.interner.clone();
        let ev = g.world_for_mut(dim).lectern_page(pos, st, signal, now, &interner);
        self.broadcast_world_events_locked(g, dim, ev);
        g.level_event(dim, 1043, pos, 0, false, self.compression());
    }

    /// `AnvilMenu.setItemName`
    pub fn handle_rename_item(&self, eid: i32, new_name: &str) {
        let g = &mut *self.inner.lock();
        let Some(mut m) = g.players.get_mut(&eid).and_then(|p| p.menu.take()) else { return };
        if self.menu_valid(g, eid, &m) {
            let env = self.menu_env(g, eid, &m.kind);
            if let Kind::Anvil { name, .. } = &mut m.kind {
                let clean: String = new_name.chars().filter(|c| *c != '\u{a7}' && *c >= ' ' && *c != '\u{7f}').collect();
                if clean.chars().count() <= 50 && clean != *name {
                    *name = clean;
                    let mut s = m.local.clone();
                    recompute(&mut m.kind, &mut s, &env);
                    m.local = s;
                    self.send_all(g, eid, &mut m);
                }
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.menu = Some(m);
        }
    }

    /// `handleSelectTrade`
    pub fn handle_select_trade(&self, eid: i32, index: i32) {
        let g = &mut *self.inner.lock();
        let Some(mut m) = g.players.get_mut(&eid).and_then(|p| p.menu.take()) else { return };
        if self.menu_valid(g, eid, &m) {
            let env = self.menu_env(g, eid, &m.kind);
            let before = self.menu_slots(g, eid, &m);
            let mut s = before.clone();
            let mut offer = None;
            if let Kind::Merchant { hint, offers, .. } = &mut m.kind {
                *hint = index;
                offer = offers.get(index.max(0) as usize).filter(|_| index >= 0).cloned();
            }
            recompute(&mut m.kind, &mut s, &env);
            if let Some(o) = offer {
                // MerchantMenu.tryMoveItems
                let mut clear = true;
                for i in 0..2 {
                    if !s[i].is_empty() {
                        let mut it = std::mem::replace(&mut s[i], ItemStack::EMPTY);
                        let moved = move_item_stack_to(MenuType::Merchant, &mut s, &mut it, 3, 39, true);
                        s[i] = it;
                        if !moved {
                            clear = false;
                            break;
                        }
                    }
                }
                if clear && s[0].is_empty() && s[1].is_empty() {
                    let mut fill = |slot: usize, id: i32| {
                        for i in 3..39 {
                            if s[i].is_empty() || s[i].item_id != id || !(s[slot].is_empty() || s[slot].can_stack_with(&s[i])) {
                                continue;
                            }
                            let max = s[i].max_stack_size();
                            let have = if s[slot].is_empty() { 0 } else { s[slot].count };
                            let n = (max - have).min(s[i].count);
                            let mut put = s[i];
                            put.count = have + n;
                            (0..n).for_each(|_| shrink(&mut s[i]));
                            s[slot] = put;
                            if put.count >= max {
                                break;
                            }
                        }
                    };
                    fill(0, o.cost_a_id);
                    if let Some((id, _)) = o.cost_b {
                        fill(1, id);
                    }
                }
                recompute(&mut m.kind, &mut s, &env);
            }
            self.store_slots(g, eid, &mut m, &before, &s);
            self.broadcast_menu(g, eid, &mut m, false);
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.menu = Some(m);
        }
    }

    /// `ServerboundSetBeaconPacket`
    pub fn handle_set_beacon(&self, eid: i32, primary: Option<i32>, secondary: Option<i32>) {
        let g = &mut *self.inner.lock();
        let Some(mut m) = g.players.get_mut(&eid).and_then(|p| p.menu.take()) else { return };
        if self.menu_valid(g, eid, &m) && !m.local.first().is_none_or(ItemStack::is_empty) {
            if let Kind::Beacon(pos) = m.kind {
                let dim = g.players[&eid].dimension;
                let level = match g.block_entities.get(&(dim, pos)) {
                    Some(BlockEntityState::Beacon(b)) => b.level,
                    _ => 0,
                };
                // BeaconBlockEntity.filterEffect with the tiers of every effect
                let tier = |e: i32| match atomic_data::STATUS_EFFECTS.get(e.max(0) as usize).map_or("", |d| d.name) {
                    "speed" | "haste" => 1,
                    "resistance" | "jump_boost" => 2,
                    "strength" => 3,
                    "regeneration" => 4,
                    _ => 99,
                };
                let first = primary.filter(|e| tier(*e) <= 3 && tier(*e) <= level as i32);
                let second = secondary.filter(|e| level >= 4 && (Some(*e) == first || tier(*e) == 4));
                if let Some(BlockEntityState::Beacon(b)) = g.block_entities.get_mut(&(dim, pos)) {
                    (b.primary_effect, b.secondary_effect) = (first.unwrap_or(-1), second.unwrap_or(-1));
                }
                shrink(&mut m.local[0]);
                g.survival_dirty = true;
                let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
                g.play_sound(dim, at, "block.beacon.power_select", 4, 1.0, 1.0, None, self.compression());
                self.broadcast_menu(g, eid, &mut m, false);
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.menu = Some(m);
        }
    }

    /// `handleContainerSlotStateChanged`: lock or unlock a crafter slot.
    pub fn handle_slot_state(&self, eid: i32, slot: i32, window: i32, enabled: bool) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get(&eid).filter(|p| p.gamemode != 3) else { return };
        let dim = p.dimension;
        let Some(Kind::Crafter(pos)) = p.menu.as_ref().filter(|m| m.id == window).map(|m| &m.kind) else { return };
        let pos = *pos;
        if !(0..9).contains(&slot) || !self.nbt_items(g, dim, pos, 9)[slot as usize].is_empty() {
            return;
        }
        let mut off = self.crafter_disabled(g, dim, pos);
        off = if enabled { off & !(1 << slot) } else { off | 1 << slot };
        let l = (0..9).filter(|i| off >> i & 1 != 0).collect();
        g.block_entity_extra.entry((dim, pos)).or_default().put("disabled_slots", Tag::IntArray(l));
        g.survival_dirty = true;
        self.crafter_changed(g, dim, pos);
    }

    /// Open the screen of a block; false when it has none.
    pub(crate) fn open_block_menu(&self, g: &mut TenantInner, eid: i32, pos: BlockPos) -> bool {
        let Some((dim, watches)) = g.players.get(&eid).map(|p| (p.dimension, p.gamemode == 3)) else { return false };
        // Who only looks on does not decide what is in there.
        let mut sealed = watches && self.is_sealed(g, dim, pos);
        if !sealed {
            self.unpack_loot(g, dim, pos, Some(eid));
        }
        let st = g.world_for_mut(dim).get_block(pos);
        let n = block_name(st);
        let covered = |g: &TenantInner, q: BlockPos| {
            let above = BlockPos::new(q.x, q.y + 1, q.z);
            let solid = g.world_for(dim).is_some_and(|w| is_conductor(w.get_block(above)));
            solid
                || g.mobs.iter().any(|m| {
                    m.dimension == dim
                        && m.sitting
                        && m.def().name == "cat"
                        && (m.x.floor() as i32, m.z.floor() as i32) == (q.x, q.z)
                        && (q.y as f64 + 0.5..q.y as f64 + 2.0).contains(&m.y)
                })
        };
        let tr = |k: &str| Text::tr(format!("container.{k}"), vec![]);
        // Names given by an anvil or a command.
        let custom = g
            .block_entity_extra
            .get(&(dim, pos))
            .and_then(|e| e.get("CustomName"))
            .map(super::server_state::component);
        let none = -1i64;
        let (kind, title) = match n {
            "crafting_table" => (Kind::Crafting(pos), tr("crafting")),
            "furnace" => (Kind::Furnace(pos), tr("furnace")),
            "blast_furnace" => (Kind::Furnace(pos), tr("blast_furnace")),
            "smoker" => (Kind::Furnace(pos), tr("smoker")),
            "brewing_stand" => (Kind::Brewing(pos), tr("brewing")),
            "beacon" => (Kind::Beacon(pos), tr("beacon")),
            "crafter" => (Kind::Crafter(pos), tr("crafter")),
            "lectern" => {
                if prop(st, "has_book") != Some("true") {
                    return false;
                }
                (Kind::Lectern(pos), tr("lectern"))
            }
            "smithing_table" => (Kind::Smithing(pos), tr("upgrade")),
            "anvil" | "chipped_anvil" | "damaged_anvil" => {
                (Kind::Anvil { pos, name: String::new(), cost: 0, units: 0, only_renaming: false }, tr("repair"))
            }
            "grindstone" => (Kind::Grindstone(pos), tr("grindstone_title")),
            "stonecutter" => (Kind::Stonecutter { pos, selected: -1, input: 0, sound: none }, tr("stonecutter")),
            "loom" => (Kind::Loom { pos, selected: -1, patterns: Vec::new(), sound: none }, tr("loom")),
            "cartography_table" => (Kind::Cartography { pos, sound: none }, tr("cartography_table")),
            "enchanting_table" => {
                (Kind::Enchanting { pos, costs: [0; 3], clues: [-1; 3], levels: [-1; 3] }, custom.clone().unwrap_or(tr("enchant")))
            }
            "ender_chest" => {
                if g.world_for(dim).is_some_and(|w| {
                    is_conductor(w.get_block(BlockPos::new(pos.x, pos.y + 1, pos.z)))
                }) {
                    return true;
                }
                (Kind::Storage(vec![Store::Ender(pos)]), tr("enderchest"))
            }
            "chest" | "trapped_chest" => {
                if covered(g, pos) {
                    return true;
                }
                match chest_partner(g, dim, pos) {
                    Some((q, left)) => {
                        if covered(g, q) {
                            return true;
                        }
                        sealed |= watches && self.is_sealed(g, dim, q);
                        if sealed {
                            self.cannot_look(g, eid);
                            return true;
                        }
                        self.unpack_loot(g, dim, q, Some(eid));
                        self.ensure_block_entity(g, dim, q);
                        // The right half holds the upper rows.
                        let l = if left { vec![Store::Block(q), Store::Block(pos)] } else { vec![Store::Block(pos), Store::Block(q)] };
                        (Kind::Storage(l), tr("chestDouble"))
                    }
                    None => (Kind::Storage(vec![Store::Block(pos)]), tr("chest")),
                }
            }
            "barrel" => (Kind::Storage(vec![Store::Block(pos)]), tr("barrel")),
            "hopper" => (Kind::Storage(vec![Store::Block(pos)]), tr("hopper")),
            "dispenser" => (Kind::Storage(vec![Store::Block(pos)]), tr("dispenser")),
            "dropper" => (Kind::Storage(vec![Store::Block(pos)]), tr("dropper")),
            n if n.ends_with("shulker_box") => (Kind::Storage(vec![Store::Block(pos)]), tr("shulkerBox")),
            _ => return false,
        };
        if sealed {
            self.cannot_look(g, eid);
            return true;
        }
        self.ensure_block_entity(g, dim, pos);
        let halves: Vec<BlockPos> = match &kind {
            Kind::Storage(l) => l.iter().filter_map(|s| if let Store::Block(p) = s { Some(*p) } else { None }).collect(),
            _ => vec![pos],
        };
        if halves.into_iter().any(|p| self.locked(g, eid, dim, p, custom.as_ref().unwrap_or(&title))) {
            return true;
        }
        self.open_menu(g, eid, kind, &custom.unwrap_or(title));
        self.opened(g, eid, n);
        true
    }

    /// Tell a spectator why a container without its loot stays closed.
    pub(crate) fn cannot_look(&self, g: &TenantInner, eid: i32) {
        if let Some(p) = g.players.get(&eid) {
            let t = Text::tr("container.spectatorCantOpen", vec![]).color("red");
            let _ = p.tx.try_send(encode_system_chat_text(&t, true, self.compression()));
        }
    }

    /// `BaseContainerBlockEntity.canUnlock`: whether a block stays closed to what a player holds.
    fn locked(&self, g: &TenantInner, eid: i32, dim: Dimension, pos: BlockPos, title: &Text) -> bool {
        let Some(key) = g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("lock")) else { return false };
        let Some(p) = g.players.get(&eid).filter(|p| p.gamemode != 3) else { return false };
        if super::advancements::item_matches(&super::cmd_execute::json(key), &p.inventory.hotbar_slot(p.held_slot)) {
            return false;
        }
        let t = Text::tr("container.isLocked", vec![title.clone()]);
        let _ = p.tx.try_send(encode_system_chat_text(&t, true, self.compression()));
        if let Some(id) = atomic_data::sound_event_id("block.chest.locked") {
            let _ = p.tx.try_send(encode_sound(id, 4, (p.x, p.y, p.z), 1.0, 1.0, g.meta.world_age, self.compression()));
        }
        true
    }

    /// Generated and long placed blocks get their block entity when first used.
    pub(crate) fn ensure_block_entity(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = g.world_for_mut(dim).get_block(pos);
        if g.block_entities.contains_key(&(dim, pos)) {
            return;
        }
        if let Some(b) = super::cmd_world::default_block_entity(st) {
            g.block_entities.insert((dim, pos), b);
        } else if let Some(station) = ["furnace", "blast_furnace", "smoker"].iter().position(|n| *n == block_name(st)) {
            g.block_entities.insert((dim, pos), BlockEntityState::Furnace(FurnaceState::new_station(station as u8)));
        }
    }
}

impl ConnectedPlayer {
    /// Whether a player has the container at a place open.
    pub fn looks_into(&self, p: BlockPos) -> bool {
        self.gamemode != 3 && self.menu.as_ref().is_some_and(|m| matches!(&m.kind, Kind::Storage(l) if l.contains(&Store::Block(p))))
    }

    /// The merchant a player is trading with.
    pub fn trading_with(&self) -> Option<i32> {
        match self.menu.as_ref().map(|m| &m.kind) {
            Some(Kind::Merchant { eid, .. }) => Some(*eid),
            _ => None,
        }
    }
}

const _: fn(&str) -> Option<u8> = attributes::attr_id;

#[cfg(test)]
mod tests {
    use super::*;

    fn st(n: &str, c: u8) -> ItemStack {
        ItemStack::new(atomic_data::item_id_by_name(n).unwrap() as i32, c)
    }

    #[test]
    fn anvil_repairs_with_material_and_renames() {
        let mut pick = st("iron_pickaxe", 1);
        pick.damage = 100;
        let (out, cost, units, _) = anvil_result(&pick, &st("iron_ingot", 5), "", false);
        // 62 points per ingot
        assert_eq!((out.damage, cost, units), (0, 2, 2));
        assert_eq!(out.repair_cost(), 1);
        // Two swords with the same enchantment make the next level.
        let mut a = st("diamond_sword", 1);
        a.set_enchant(loot::enchant_id("sharpness"), 1);
        let (out, cost, ..) = anvil_result(&a, &a, "Excalibur", false);
        assert_eq!((out.enchant_level(loot::enchant_id("sharpness")), out.custom_name().as_deref()), (2, Some("Excalibur")));
        assert_eq!(cost, 3);
        let (out, cost, _, only) = anvil_result(&st("stick", 1), &ItemStack::EMPTY, "Wand", false);
        assert_eq!((out.custom_name().as_deref(), cost, only), (Some("Wand"), 1, true));
    }

    #[test]
    fn grindstone_removes_enchantments() {
        let mut s = st("diamond_sword", 1);
        s.set_enchant(loot::enchant_id("sharpness"), 3);
        s.set_enchant(loot::enchant_id("vanishing_curse"), 1);
        let out = grindstone_result(&s, &ItemStack::EMPTY);
        assert_eq!(out.all_enchantments(), vec![(loot::enchant_id("vanishing_curse"), 1)]);
        assert_eq!(grindstone_xp(&s, &ItemStack::EMPTY), 23);
    }

    #[test]
    fn enchanting_costs_rise_with_shelves() {
        let env = Env { creative: false, level: 30, seed: 12345, bookshelves: 15, time: 0, limited: None, maps: Vec::new() };
        let mut k = Kind::Enchanting { pos: BlockPos::new(0, 0, 0), costs: [0; 3], clues: [-1; 3], levels: [-1; 3] };
        let mut s = vec![st("diamond_pickaxe", 1), ItemStack::EMPTY];
        recompute(&mut k, &mut s, &env);
        let Kind::Enchanting { costs, clues, .. } = k else { unreachable!() };
        assert!(costs[0] >= 1 && costs[2] >= 30 && clues[2] >= 0);
    }
}

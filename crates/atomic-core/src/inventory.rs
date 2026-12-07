//! Data-Driven Vanilla 1.21.8 Survival Inventory, Crafting (all 968 recipes),
//! Cooking Workstations (Furnace / Blast Furnace / Smoker — all 114 recipes & 269 fuels),
//! Brewing Stand (all 63 recipes), Stonecutter (254), Smithing (9), Anvil, Enchanting, Chests & Hoppers.
//!
//! All recipe, fuel, and component tables live in immutable `.rodata` inside `atomic_data`
//! -> **0 bytes RAM overhead per tenant!**

use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::types::BlockPos;
use serde::{Deserialize, Serialize};

pub const PLAYER_INV_SLOTS: usize = 46;
// Vanilla Player Inventory slot indices:
// 0 = Craft Output, 1..=4 = 2x2 Craft Grid, 5..=8 = Armor (Head, Chest, Legs, Feet),
// 9..=35 = Main Inventory (27), 36..=44 = Hotbar (9), 45 = Offhand.

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}
fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}
fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerItem {
    pub id: i32,
    pub count: u8,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub dmg: u16,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub pot: u8,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub ench: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<items::ItemExtra>,
}

impl From<ItemStack> for SerItem {
    fn from(s: ItemStack) -> Self {
        if let Some(ex) = s.extra() {
            Self {
                id: s.item_id,
                count: s.count,
                dmg: s.damage,
                pot: s.potion_id,
                ench: 0,
                extra: Some((*ex).clone()),
            }
        } else {
            Self {
                id: s.item_id,
                count: s.count,
                dmg: s.damage,
                pot: s.potion_id,
                ench: s.enchant_bits,
                extra: None,
            }
        }
    }
}

impl From<SerItem> for ItemStack {
    fn from(s: SerItem) -> Self {
        let mut st = ItemStack {
            item_id: s.id,
            count: s.count,
            damage: s.dmg,
            potion_id: s.pot,
            enchant_bits: s.ench,
        };
        if let Some(ex) = s.extra {
            st.set_extra(ex);
        }
        st
    }
}

#[derive(Debug, Clone, Default)]
pub struct QuickCraftDrag {
    /// 0 = inactive, 1 = left-drag (split evenly), 2 = right-drag (1 per slot)
    pub kind: u8,
    pub slots: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct PlayerInventory {
    pub slots: [ItemStack; PLAYER_INV_SLOTS],
    pub ender_chest: [ItemStack; 27],
    pub cursor: ItemStack,
    pub state_id: i32,
    pub drag: QuickCraftDrag,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; PLAYER_INV_SLOTS],
            ender_chest: [ItemStack::EMPTY; 27],
            cursor: ItemStack::EMPTY,
            state_id: 1,
            drag: QuickCraftDrag::default(),
        }
    }
}

impl PlayerInventory {
    pub fn new_empty() -> Self {
        Self::default()
    }

    pub fn next_state_id(&mut self) -> i32 {
        self.state_id = self.state_id.wrapping_add(1).max(1);
        self.state_id
    }

    #[inline]
    pub fn hotbar_slot(&self, held_slot: u8) -> ItemStack {
        self.slots[36 + (held_slot as usize % 9)]
    }

    #[inline]
    pub fn hotbar_slot_mut(&mut self, held_slot: u8) -> &mut ItemStack {
        &mut self.slots[36 + (held_slot as usize % 9)]
    }

    #[inline]
    pub fn armor_slots(&self) -> [ItemStack; 4] {
        [self.slots[5], self.slots[6], self.slots[7], self.slots[8]]
    }

    /// Total vanilla armor defense points & toughness from slots 5..=8.
    pub fn total_armor(&self) -> (f32, f32) {
        let mut def = 0.0f32;
        let mut tough = 0.0f32;
        for idx in 5..=8 {
            let it = self.slots[idx];
            if !it.is_empty() {
                let (d, t) = items::armor_stats(it.item_id);
                def += d;
                tough += t;
            }
        }
        (def, tough)
    }

    /// Insert an item stack with full metadata (durability, enchantments, potion) into hotbar then main.
    /// Returns remaining count that didn't fit.
    pub fn add_stack(&mut self, mut stack: ItemStack) -> u8 {
        if stack.is_empty() {
            return 0;
        }
        let max_stack = stack.max_stack_size();
        // Pass 1: stack into matching partial slots
        for idx in (36..=44).chain(9..=35) {
            if self.slots[idx].can_stack_with(&stack) && self.slots[idx].count < max_stack {
                let space = max_stack - self.slots[idx].count;
                let take = space.min(stack.count);
                self.slots[idx].count += take;
                stack.count -= take;
                if stack.count == 0 {
                    return 0;
                }
            }
        }
        // Pass 2: empty slots
        for idx in (36..=44).chain(9..=35) {
            if self.slots[idx].is_empty() {
                let take = max_stack.min(stack.count);
                let mut placed = stack;
                placed.count = take;
                self.slots[idx] = placed;
                stack.count -= take;
                if stack.count == 0 {
                    return 0;
                }
            }
        }
        stack.count
    }

    pub fn add_item(&mut self, item_id: i32, count: u8) -> u8 {
        if item_id <= 0 || count == 0 {
            return 0;
        }
        self.add_stack(ItemStack::new(item_id, count))
    }

    pub fn consume_held(&mut self, held_slot: u8, amount: u8) -> bool {
        let slot = self.hotbar_slot_mut(held_slot);
        if slot.is_empty() || slot.count < amount {
            return false;
        }
        slot.count -= amount;
        if slot.count == 0 {
            *slot = ItemStack::EMPTY;
        }
        true
    }

    pub fn consume_item_anywhere(&mut self, item_id: i32, mut amount: u8) -> bool {
        let total: usize = (36..=45)
            .chain(9..=35)
            .filter(|&i| self.slots[i].item_id == item_id)
            .map(|i| self.slots[i].count as usize)
            .sum();
        if total < amount as usize {
            return false;
        }
        for idx in (36..=45).chain(9..=35) {
            if self.slots[idx].item_id == item_id {
                let take = self.slots[idx].count.min(amount);
                self.slots[idx].count -= take;
                if self.slots[idx].count == 0 {
                    self.slots[idx] = ItemStack::EMPTY;
                }
                amount -= take;
                if amount == 0 {
                    return true;
                }
            }
        }
        true
    }

    pub fn recompute_player_craft_output(&mut self) {
        let grid = [self.slots[1], self.slots[2], self.slots[3], self.slots[4]];
        self.slots[0] = match_crafting_recipe(2, 2, &grid).unwrap_or(ItemStack::EMPTY);
    }

    pub fn consume_player_craft_inputs(&mut self) {
        for idx in 1..=4 {
            consume_craft_slot(&mut self.slots[idx]);
        }
        self.recompute_player_craft_output();
    }

    pub fn clear_and_drain(&mut self) -> Vec<ItemStack> {
        let mut drops = Vec::new();
        for slot in &mut self.slots {
            if !slot.is_empty() {
                drops.push(*slot);
                *slot = ItemStack::EMPTY;
            }
        }
        if !self.cursor.is_empty() {
            drops.push(self.cursor);
            self.cursor = ItemStack::EMPTY;
        }
        drops
    }

    pub fn to_sparse_vec(&self) -> Vec<(u8, SerItem)> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.is_empty())
            .map(|(i, s)| (i as u8, (*s).into()))
            .collect()
    }

    pub fn from_sparse_vec(entries: &[(u8, SerItem)]) -> Self {
        let mut inv = Self::default();
        for (idx, it) in entries {
            if (*idx as usize) < PLAYER_INV_SLOTS {
                inv.slots[*idx as usize] = it.clone().into();
            }
        }
        inv.recompute_player_craft_output();
        inv
    }
}

/// Consume 1 craft input respecting vanilla `crafting_remainder` (Buckets, Glass Bottles, Bowls, etc.)!
pub fn consume_craft_slot(slot: &mut ItemStack) {
    if slot.is_empty() {
        return;
    }
    let rem = atomic_data::item_def(slot.item_id as u16).crafting_remainder;
    if rem != 0 && slot.count == 1 {
        *slot = ItemStack::new(rem as i32, 1);
        return;
    }
    slot.count -= 1;
    if slot.count == 0 {
        *slot = if rem != 0 {
            ItemStack::new(rem as i32, 1)
        } else {
            ItemStack::EMPTY
        };
    }
}

// ======================== DATA-DRIVEN CRAFTING & COOKING ========================

/// Match ANY of the 968 official MC 1.21.8 shaped & shapeless crafting recipes in O(bucket) time, 0 heap allocs!
pub fn match_crafting_recipe(grid_w: usize, grid_h: usize, grid: &[ItemStack]) -> Option<ItemStack> {
    let mut ids = [0u16; 9];
    let n = (grid_w * grid_h).min(9).min(grid.len());
    for i in 0..n {
        if !grid[i].is_empty() && grid[i].item_id > 0 {
            ids[i] = grid[i].item_id as u16;
        }
    }
    atomic_data::match_crafting(grid_w, grid_h, &ids[..n])
        .map(|(out_id, out_cnt)| ItemStack::new(out_id as i32, out_cnt))
}

/// O(1) lookup across all 114 official MC 1.21.8 cooking recipes (`0=Furnace, 1=BlastFurnace, 2=Smoker`).
pub fn cooking_result(station: u8, input_id: i32) -> Option<(i32, f32, u16)> {
    if input_id <= 0 {
        return None;
    }
    atomic_data::match_cooking(station, input_id as u16).map(|r| {
        (
            r.output_id as i32,
            (r.xp_x100 as f32) * 0.01,
            r.cook_ticks.max(1),
        )
    })
}

/// Convenience alias for standard Furnace smelting (`station = 0`).
pub fn smelting_result(input_id: i32) -> Option<(i32, f32)> {
    cooking_result(0, input_id).map(|(id, xp, _)| (id, xp))
}

/// Compute Anvil combine / repair result for `(left, right)` supporting UNLIMITED enchantments & repair cost!
pub fn compute_anvil_result(left: ItemStack, right: ItemStack) -> ItemStack {
    if left.is_empty() || right.is_empty() {
        return ItemStack::EMPTY;
    }
    let merge_enchs = |out: &mut ItemStack, src: &[(u8, u8)]| {
        for &(eid, r_lvl) in src {
            let l_lvl = out.enchant_level(eid);
            let max_lvl = atomic_data::ENCHANTMENTS
                .get(eid as usize)
                .map(|e| e.max_level)
                .unwrap_or(5);
            let merged = if l_lvl == r_lvl && l_lvl < max_lvl {
                l_lvl + 1
            } else {
                l_lvl.max(r_lvl)
            };
            out.set_enchant(eid, merged);
        }
    };
    // Same item repair & enchantment merge (no 4-enchant cap!)
    if left.item_id == right.item_id && left.max_damage() > 0 {
        let mut out = left;
        let max_d = left.max_damage();
        let rem_l = max_d.saturating_sub(left.damage);
        let rem_r = max_d.saturating_sub(right.damage);
        let bonus = max_d / 12;
        let new_rem = (rem_l as u32 + rem_r as u32 + bonus as u32).min(max_d as u32) as u16;
        out.damage = max_d.saturating_sub(new_rem);
        merge_enchs(&mut out, &right.all_enchantments());
        let next_cost = left.repair_cost().max(right.repair_cost()) * 2 + 1;
        out.set_repair_cost(next_cost);
        return out;
    }
    // Enchanted book applied to tool/armor/weapon (checks both stored_enchantments and enchantments)
    if right.item_id == items::ENCHANTED_BOOK {
        let book_enchs = {
            let mut v = right.all_stored_enchantments();
            if v.is_empty() {
                v = right.all_enchantments();
            }
            v
        };
        if !book_enchs.is_empty() {
            let mut out = left;
            merge_enchs(&mut out, &book_enchs);
            let next_cost = left.repair_cost().max(right.repair_cost()) * 2 + 1;
            out.set_repair_cost(next_cost);
            return out;
        }
    }
    ItemStack::EMPTY
}

// ======================== PERSISTENT BLOCK ENTITIES ========================

#[derive(Debug, Clone)]
pub struct ChestState {
    pub slots: [ItemStack; 27],
}

impl Default for ChestState {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; 27],
        }
    }
}

#[derive(Debug, Clone)]
pub struct FurnaceState {
    /// 0 = Furnace (200t), 1 = Blast Furnace (100t), 2 = Smoker (100t)
    pub station: u8,
    pub input: ItemStack,
    pub fuel: ItemStack,
    pub output: ItemStack,
    pub lit_time_remaining: u16,
    pub lit_total_time: u16,
    pub cook_time_spent: u16,
    pub cook_total_time: u16,
    pub stored_xp: f32,
}

impl Default for FurnaceState {
    fn default() -> Self {
        Self::new_station(0)
    }
}

impl FurnaceState {
    pub fn new_station(station: u8) -> Self {
        Self {
            station,
            input: ItemStack::EMPTY,
            fuel: ItemStack::EMPTY,
            output: ItemStack::EMPTY,
            lit_time_remaining: 0,
            lit_total_time: 0,
            cook_time_spent: 0,
            cook_total_time: if station == 0 { 200 } else { 100 },
            stored_xp: 0.0,
        }
    }

    pub fn is_lit(&self) -> bool {
        self.lit_time_remaining > 0
    }

    /// Tick furnace/blast-furnace/smoker once (20 TPS). Returns `(lit_state_changed, became_lit, dirty_ui)`.
    pub fn tick(&mut self) -> (bool, bool, bool) {
        let was_lit = self.is_lit();
        let mut dirty = false;

        if self.lit_time_remaining > 0 {
            self.lit_time_remaining -= 1;
            dirty = true;
        }

        let recipe = if !self.input.is_empty() {
            cooking_result(self.station, self.input.item_id)
        } else {
            None
        };

        let can_smelt = if let Some((out_id, _, cook_t)) = recipe {
            self.cook_total_time = cook_t;
            self.output.is_empty()
                || (self.output.item_id == out_id
                    && self.output.count < items::max_stack_size(out_id))
        } else {
            false
        };

        if can_smelt {
            if self.lit_time_remaining == 0 {
                if let Some(raw_burn) = items::fuel_burn_ticks(self.fuel.item_id) {
                    if !self.fuel.is_empty() {
                        // Blast Furnace & Smoker burn fuel at 2x rate (half burn duration per item)
                        let burn = if self.station == 0 {
                            raw_burn
                        } else {
                            (raw_burn / 2).max(1)
                        };
                        self.lit_time_remaining = burn;
                        self.lit_total_time = burn;
                        let rem = atomic_data::item_def(self.fuel.item_id as u16).crafting_remainder;
                        if rem != 0 && self.fuel.count == 1 {
                            self.fuel = ItemStack::new(rem as i32, 1);
                        } else {
                            self.fuel.count -= 1;
                            if self.fuel.count == 0 {
                                self.fuel = ItemStack::EMPTY;
                            }
                        }
                        dirty = true;
                    }
                }
            }
            if self.lit_time_remaining > 0 {
                self.cook_time_spent += 1;
                dirty = true;
                if self.cook_time_spent >= self.cook_total_time {
                    self.cook_time_spent = 0;
                    if let Some((out_id, xp, _)) = recipe {
                        self.input.count -= 1;
                        if self.input.count == 0 {
                            self.input = ItemStack::EMPTY;
                        }
                        if self.output.is_empty() {
                            self.output = ItemStack::new(out_id, 1);
                        } else {
                            self.output.count += 1;
                        }
                        self.stored_xp += xp;
                    }
                }
            } else if self.cook_time_spent > 0 {
                self.cook_time_spent = self.cook_time_spent.saturating_sub(2);
                dirty = true;
            }
        } else if self.cook_time_spent > 0 {
            self.cook_time_spent = 0;
            dirty = true;
        }

        let now_lit = self.is_lit();
        (was_lit != now_lit, now_lit, dirty)
    }
}

#[derive(Debug, Clone)]
pub struct BrewingStandState {
    /// 0..=2 = 3 potion bottle slots, 3 = ingredient, 4 = blaze powder fuel
    pub slots: [ItemStack; 5],
    pub brew_time: u16,
    pub fuel_charges: u8,
}

impl Default for BrewingStandState {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; 5],
            brew_time: 0,
            fuel_charges: 0,
        }
    }
}

impl BrewingStandState {
    /// Tick Brewing Stand once (20 TPS, 400 ticks per brew, 20 charges per Blaze Powder).
    pub fn tick(&mut self) -> bool {
        let mut dirty = false;
        if self.fuel_charges == 0
            && !self.slots[4].is_empty()
            && self.slots[4].item_id == items::BLAZE_POWDER
        {
            self.fuel_charges = 20;
            self.slots[4].count -= 1;
            if self.slots[4].count == 0 {
                self.slots[4] = ItemStack::EMPTY;
            }
            dirty = true;
        }

        let ing = self.slots[3];
        let can_brew = self.fuel_charges > 0
            && !ing.is_empty()
            && (0..3).any(|i| {
                let b = self.slots[i];
                !b.is_empty()
                    && b.item_id == items::POTION
                    && atomic_data::match_brewing(b.potion_id, ing.item_id as u16).is_some()
            });

        if can_brew {
            if self.brew_time == 0 {
                self.brew_time = 400;
                dirty = true;
            } else {
                self.brew_time -= 1;
                dirty = true;
                if self.brew_time == 0 {
                    for i in 0..3 {
                        let b = &mut self.slots[i];
                        if !b.is_empty() && b.item_id == items::POTION {
                            if let Some(new_pot) =
                                atomic_data::match_brewing(b.potion_id, ing.item_id as u16)
                            {
                                b.potion_id = new_pot;
                            }
                        }
                    }
                    self.slots[3].count -= 1;
                    if self.slots[3].count == 0 {
                        self.slots[3] = ItemStack::EMPTY;
                    }
                    self.fuel_charges = self.fuel_charges.saturating_sub(1);
                }
            }
        } else if self.brew_time > 0 {
            self.brew_time = 0;
            dirty = true;
        }
        dirty
    }
}

#[derive(Debug, Clone)]
pub struct HopperState {
    pub slots: [ItemStack; 5],
    pub cooldown: u8,
}

impl Default for HopperState {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; 5],
            cooldown: 0,
        }
    }
}

impl HopperState {
    pub fn insert_one(&mut self, item: ItemStack) -> bool {
        if item.is_empty() {
            return false;
        }
        let mut single = item;
        single.count = 1;
        let max_s = single.max_stack_size();
        for s in &mut self.slots {
            if s.can_stack_with(&single) && s.count < max_s {
                s.count += 1;
                return true;
            }
        }
        for s in &mut self.slots {
            if s.is_empty() {
                *s = single;
                return true;
            }
        }
        false
    }

    pub fn take_one(&mut self) -> Option<ItemStack> {
        for s in &mut self.slots {
            if !s.is_empty() {
                let mut one = *s;
                one.count = 1;
                s.count -= 1;
                if s.count == 0 {
                    *s = ItemStack::EMPTY;
                }
                return Some(one);
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub enum BlockEntityState {
    Chest(ChestState),
    Furnace(FurnaceState),
    BrewingStand(BrewingStandState),
    Hopper(HopperState),
}

// ======================== OPEN CONTAINER WINDOW ========================

#[derive(Debug, Clone)]
pub enum OpenWindowKind {
    CraftingTable {
        grid: [ItemStack; 9],
        output: ItemStack,
    },
    Furnace {
        pos: BlockPos,
        station: u8,
    },
    Chest {
        pos: BlockPos,
    },
    EnderChest,
    BrewingStand {
        pos: BlockPos,
    },
    Hopper {
        pos: BlockPos,
    },
    Stonecutter {
        input: ItemStack,
        selected: usize,
    },
    Smithing {
        template: ItemStack,
        base: ItemStack,
        addition: ItemStack,
        output: ItemStack,
    },
    Anvil {
        left: ItemStack,
        right: ItemStack,
        output: ItemStack,
    },
}

#[derive(Debug, Clone)]
pub struct OpenWindow {
    pub window_id: i32,
    pub kind: OpenWindowKind,
}

/// Apply a vanilla `CONTAINER_CLICK` (Modes 0..=6) on a generic slot slice.
/// Respects `ItemStack::can_stack_with` so enchanted/damaged tools never lose metadata!
#[allow(clippy::too_many_arguments)]
pub fn handle_slot_click(
    slots: &mut [ItemStack],
    cursor: &mut ItemStack,
    drag: &mut QuickCraftDrag,
    slot_idx: i16,
    button: i8,
    mode: i32,
    hotbar_base: usize,
    is_output_slot: impl Fn(usize) -> bool,
    on_output_taken: &mut dyn FnMut(&mut [ItemStack]),
    on_grid_changed: &mut dyn FnMut(&mut [ItemStack]),
) -> Vec<ItemStack> {
    let mut dropped = Vec::new();

    if mode == 5 {
        match button {
            0 | 4 => {
                drag.kind = if button == 0 { 1 } else { 2 };
                drag.slots.clear();
            }
            1 | 5 => {
                if drag.kind != 0 && slot_idx >= 0 {
                    let u = slot_idx as usize;
                    if u < slots.len() && !is_output_slot(u) && !drag.slots.contains(&u) {
                        drag.slots.push(u);
                    }
                }
            }
            2 | 6 => {
                if drag.kind != 0 && !cursor.is_empty() && !drag.slots.is_empty() {
                    let per_slot: u8 = if drag.kind == 2 {
                        1
                    } else {
                        (cursor.count as usize / drag.slots.len()).max(1) as u8
                    };
                    let max_s = cursor.max_stack_size();
                    for &u in &drag.slots {
                        if cursor.is_empty() {
                            break;
                        }
                        let dst = &mut slots[u];
                        if dst.is_empty() || dst.can_stack_with(cursor) {
                            let cur_c = if dst.is_empty() { 0 } else { dst.count };
                            let add = per_slot.min(cursor.count).min(max_s.saturating_sub(cur_c));
                            if add > 0 {
                                let mut placed = *cursor;
                                placed.count = cur_c + add;
                                *dst = placed;
                                cursor.count -= add;
                                if cursor.count == 0 {
                                    *cursor = ItemStack::EMPTY;
                                }
                            }
                        }
                    }
                    on_grid_changed(slots);
                }
                drag.kind = 0;
                drag.slots.clear();
            }
            _ => {
                drag.kind = 0;
                drag.slots.clear();
            }
        }
        return dropped;
    }

    if slot_idx < 0 {
        if !cursor.is_empty() {
            if button == 0 {
                dropped.push(*cursor);
                *cursor = ItemStack::EMPTY;
            } else if button == 1 {
                let mut one = *cursor;
                one.count = 1;
                dropped.push(one);
                cursor.count -= 1;
                if cursor.count == 0 {
                    *cursor = ItemStack::EMPTY;
                }
            }
        }
        return dropped;
    }

    let idx = slot_idx as usize;
    if idx >= slots.len() {
        return dropped;
    }

    match mode {
        0 => {
            if is_output_slot(idx) {
                let out = slots[idx];
                if !out.is_empty() {
                    if cursor.is_empty() {
                        *cursor = out;
                        on_output_taken(slots);
                    } else if cursor.can_stack_with(&out)
                        && cursor.count + out.count <= out.max_stack_size()
                    {
                        cursor.count += out.count;
                        on_output_taken(slots);
                    }
                }
                return dropped;
            }

            let cur = slots[idx];
            if button == 0 {
                if cursor.is_empty() {
                    *cursor = cur;
                    slots[idx] = ItemStack::EMPTY;
                } else if cur.is_empty() {
                    slots[idx] = *cursor;
                    *cursor = ItemStack::EMPTY;
                } else if cur.can_stack_with(cursor) {
                    let max_s = cur.max_stack_size();
                    let space = max_s.saturating_sub(cur.count);
                    let moved = space.min(cursor.count);
                    slots[idx].count += moved;
                    cursor.count -= moved;
                    if cursor.count == 0 {
                        *cursor = ItemStack::EMPTY;
                    }
                } else {
                    slots[idx] = *cursor;
                    *cursor = cur;
                }
            } else if button == 1 {
                if cursor.is_empty() && !cur.is_empty() {
                    let take = cur.count.div_ceil(2);
                    let mut half = cur;
                    half.count = take;
                    *cursor = half;
                    slots[idx].count -= take;
                    if slots[idx].count == 0 {
                        slots[idx] = ItemStack::EMPTY;
                    }
                } else if !cursor.is_empty() {
                    if cur.is_empty() {
                        let mut one = *cursor;
                        one.count = 1;
                        slots[idx] = one;
                        cursor.count -= 1;
                        if cursor.count == 0 {
                            *cursor = ItemStack::EMPTY;
                        }
                    } else if cur.can_stack_with(cursor) && cur.count < cur.max_stack_size() {
                        slots[idx].count += 1;
                        cursor.count -= 1;
                        if cursor.count == 0 {
                            *cursor = ItemStack::EMPTY;
                        }
                    }
                }
            }
            on_grid_changed(slots);
        }
        1 => {
            if is_output_slot(idx) {
                for _ in 0..64 {
                    let out = slots[idx];
                    if out.is_empty() {
                        break;
                    }
                    let inv_start = hotbar_base.saturating_sub(27);
                    if !insert_into_slice(&mut slots[inv_start..], out) {
                        break;
                    }
                    on_output_taken(slots);
                }
                return dropped;
            }
            let item = slots[idx];
            if !item.is_empty() {
                let inv_start = hotbar_base.saturating_sub(27);
                if idx < inv_start {
                    if insert_into_slice(&mut slots[inv_start..], item) {
                        slots[idx] = ItemStack::EMPTY;
                    }
                } else if idx < hotbar_base {
                    if insert_into_slice(&mut slots[hotbar_base..], item) {
                        slots[idx] = ItemStack::EMPTY;
                    }
                } else if insert_into_slice(&mut slots[inv_start..hotbar_base], item) {
                    slots[idx] = ItemStack::EMPTY;
                }
                on_grid_changed(slots);
            }
        }
        2 => {
            if !is_output_slot(idx) {
                if (0..=8).contains(&button) {
                    let hb = hotbar_base + button as usize;
                    if hb < slots.len() {
                        slots.swap(idx, hb);
                        on_grid_changed(slots);
                    }
                } else if button == 40 && slots.len() == PLAYER_INV_SLOTS {
                    slots.swap(idx, 45);
                    on_grid_changed(slots);
                }
            }
        }
        4 => {
            if !is_output_slot(idx) && !slots[idx].is_empty() {
                if button == 1 {
                    dropped.push(slots[idx]);
                    slots[idx] = ItemStack::EMPTY;
                } else {
                    let mut one = slots[idx];
                    one.count = 1;
                    dropped.push(one);
                    slots[idx].count -= 1;
                    if slots[idx].count == 0 {
                        slots[idx] = ItemStack::EMPTY;
                    }
                }
                on_grid_changed(slots);
            }
        }
        6 => {
            if !cursor.is_empty() {
                let max_s = cursor.max_stack_size();
                for i in 0..slots.len() {
                    if cursor.count >= max_s {
                        break;
                    }
                    if is_output_slot(i) || !slots[i].can_stack_with(cursor) {
                        continue;
                    }
                    let take = (max_s - cursor.count).min(slots[i].count);
                    cursor.count += take;
                    slots[i].count -= take;
                    if slots[i].count == 0 {
                        slots[i] = ItemStack::EMPTY;
                    }
                }
                on_grid_changed(slots);
            }
        }
        _ => {}
    }

    dropped
}

pub fn insert_into_slice(dst: &mut [ItemStack], mut item: ItemStack) -> bool {
    let max_s = item.max_stack_size();
    for s in dst.iter_mut() {
        if s.can_stack_with(&item) && s.count < max_s {
            let take = (max_s - s.count).min(item.count);
            s.count += take;
            item.count -= take;
            if item.count == 0 {
                return true;
            }
        }
    }
    for s in dst.iter_mut() {
        if s.is_empty() {
            *s = item;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_driven_crafting_furnace_blast_smoker_and_brewing() {
        // 1. Log -> 4 Oak Planks (data-driven!)
        let mut g2 = [ItemStack::EMPTY; 4];
        g2[0] = ItemStack::new(items::OAK_LOG, 1);
        assert_eq!(
            match_crafting_recipe(2, 2, &g2),
            Some(ItemStack::new(items::OAK_PLANKS, 4))
        );

        // 2. Crafting Table
        let g_ct = [ItemStack::new(items::OAK_PLANKS, 1); 4];
        assert_eq!(
            match_crafting_recipe(2, 2, &g_ct),
            Some(ItemStack::new(items::CRAFTING_TABLE, 1))
        );

        // 3. Blast Furnace recipe (previously NOT hardcoded!)
        let smooth_stone = items::item_from_name("smooth_stone").unwrap();
        let blast_furnace_id = items::item_from_name("blast_furnace").unwrap();
        let i = ItemStack::new(items::IRON_INGOT, 1);
        let f = ItemStack::new(items::FURNACE, 1);
        let ss = ItemStack::new(smooth_stone, 1);
        let g_bf = [i, i, i, i, f, i, ss, ss, ss];
        assert_eq!(
            match_crafting_recipe(3, 3, &g_bf),
            Some(ItemStack::new(blast_furnace_id, 1))
        );

        // 4. Blast Furnace cooks Raw Iron in 100 ticks (2x speed!)
        let mut bf = FurnaceState::new_station(1);
        bf.input = ItemStack::new(items::RAW_IRON, 1);
        bf.fuel = ItemStack::new(items::COAL, 1);
        for _ in 0..100 {
            bf.tick();
        }
        assert_eq!(bf.output, ItemStack::new(items::IRON_INGOT, 1));
        assert!(bf.input.is_empty());

        // 5. Smoker cooks Raw Beef in 100 ticks!
        let mut sm = FurnaceState::new_station(2);
        sm.input = ItemStack::new(items::BEEF, 1);
        sm.fuel = ItemStack::new(items::COAL, 1);
        for _ in 0..100 {
            sm.tick();
        }
        assert_eq!(sm.output, ItemStack::new(items::COOKED_BEEF, 1));

        // 6. Brewing Stand: Water Bottle + Nether Wart -> Awkward Potion in 400 ticks!
        let mut bs = BrewingStandState::default();
        bs.slots[0] = ItemStack::new_potion(items::POTION, 0); // water
        bs.slots[3] = ItemStack::new(items::item_from_name("nether_wart").unwrap(), 1);
        bs.slots[4] = ItemStack::new(items::BLAZE_POWDER, 1);
        for _ in 0..401 {
            bs.tick();
        }
        assert_eq!(atomic_data::POTIONS[bs.slots[0].potion_id as usize].name, "awkward");
        assert!(bs.slots[3].is_empty());
        assert_eq!(bs.fuel_charges, 19);
    }
}

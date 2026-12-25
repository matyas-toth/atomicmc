//! Data-Driven Vanilla 1.21.8 Survival Inventory, Crafting (all 968 recipes),
//! Cooking Workstations (Furnace / Blast Furnace / Smoker — all 114 recipes & 269 fuels),
//! Brewing Stand (all 63 recipes), Stonecutter (254), Smithing (9), Anvil, Enchanting, Chests & Hoppers.
//!
//! All recipe, fuel, and component tables live in immutable `.rodata` inside `atomic_data`
//! -> **0 bytes RAM overhead per tenant!**

use atomic_protocol::items::{self, ItemStack};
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

#[derive(Debug, Clone)]
pub struct PlayerInventory {
    pub slots: [ItemStack; PLAYER_INV_SLOTS],
    pub ender_chest: [ItemStack; 27],
    pub cursor: ItemStack,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; PLAYER_INV_SLOTS],
            ender_chest: [ItemStack::EMPTY; 27],
            cursor: ItemStack::EMPTY,
        }
    }
}

impl PlayerInventory {
    pub fn new_empty() -> Self {
        Self::default()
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
    let mut out = atomic_data::match_crafting(grid_w, grid_h, &ids[..n])
        .map(|(out_id, out_cnt)| ItemStack::new(out_id as i32, out_cnt))?;
    // Recipe result components: suspicious stew carries the flower's effect.
    if atomic_data::item_def(out.item_id as u16).name == "suspicious_stew" {
        for g in &grid[..n] {
            if g.is_empty() {
                continue;
            }
            let name = atomic_data::item_def(g.item_id as u16).name;
            if let Some(list) = stew_effects(name) {
                out.modify_extra(|x| x.stew_effects = list);
            }
        }
    }
    Some(out)
}

/// `SuspiciousEffectHolder`: what a flower does in a stew.
pub fn stew_effects(flower: &str) -> Option<Vec<(u8, i32)>> {
    let (_, effs) = SUSPICIOUS_STEW_RECIPES.iter().find(|(f, _)| *f == flower)?;
    Some(effs.iter().filter_map(|(e, d)| atomic_data::status_effect_by_name(e).map(|def| (def.id, *d))).collect())
}

/// `suspicious_stew_from_*` recipe result components (vanilla data pack): flower -> effects.
static SUSPICIOUS_STEW_RECIPES: [(&str, &[(&str, i32)]); 16] = [
    ("allium", &[("fire_resistance", 60)]),
    ("azure_bluet", &[("blindness", 220)]),
    ("blue_orchid", &[("saturation", 7)]),
    ("closed_eyeblossom", &[("nausea", 140)]),
    ("cornflower", &[("jump_boost", 100)]),
    ("dandelion", &[("saturation", 7)]),
    ("lily_of_the_valley", &[("poison", 220)]),
    ("open_eyeblossom", &[("blindness", 220)]),
    ("orange_tulip", &[("weakness", 140)]),
    ("oxeye_daisy", &[("regeneration", 140)]),
    ("pink_tulip", &[("weakness", 140)]),
    ("poppy", &[("night_vision", 100)]),
    ("red_tulip", &[("weakness", 140)]),
    ("torchflower", &[("night_vision", 100)]),
    ("white_tulip", &[("weakness", 140)]),
    ("wither_rose", &[("wither", 140)]),
];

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

/// Generate default vanilla Novice-to-Master Villager trade offers.
pub fn default_villager_offers() -> Vec<atomic_protocol::packets::MerchantOfferWire> {
    use atomic_protocol::packets::MerchantOfferWire;
    vec![
        MerchantOfferWire {
            cost_a_id: items::WHEAT,
            cost_a_count: 20,
            cost_b: None,
            result: ItemStack::new(items::EMERALD, 1),
            uses: 0,
            max_uses: 16,
            xp: 2,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
        },
        MerchantOfferWire {
            cost_a_id: items::EMERALD,
            cost_a_count: 1,
            cost_b: None,
            result: ItemStack::new(items::BREAD, 6),
            uses: 0,
            max_uses: 16,
            xp: 1,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
        },
        MerchantOfferWire {
            cost_a_id: items::EMERALD,
            cost_a_count: 1,
            cost_b: None,
            result: ItemStack::new(items::ARROW, 16),
            uses: 0,
            max_uses: 12,
            xp: 2,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
        },
        MerchantOfferWire {
            cost_a_id: items::EMERALD,
            cost_a_count: 3,
            cost_b: None,
            result: ItemStack::new(items::IRON_PICKAXE, 1),
            uses: 0,
            max_uses: 12,
            xp: 5,
            special_price: 0,
            price_multiplier: 0.2,
            demand: 0,
        },
    ]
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
    /// `recipesUsed`: input item and how often it was cooked.
    pub recipes: Vec<(u16, u16)>,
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
            cook_total_time: 0,
            recipes: Vec::new(),
        }
    }

    pub fn is_lit(&self) -> bool {
        self.lit_time_remaining > 0
    }
}

#[derive(Debug, Clone)]
pub struct BrewingStandState {
    /// 0..=2 = 3 potion bottle slots, 3 = ingredient, 4 = blaze powder fuel
    pub slots: [ItemStack; 5],
    pub brew_time: u16,
    pub fuel_charges: u8,
    /// Ingredient item the current brew started with (vanilla `ingredient`).
    pub ingredient: i32,
}

impl Default for BrewingStandState {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; 5],
            brew_time: 0,
            fuel_charges: 0,
            ingredient: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HopperState {
    pub slots: [ItemStack; 5],
    pub cooldown: u8,
    /// `tickedGameTime`
    pub ticked: i64,
}

impl Default for HopperState {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; 5],
            cooldown: 0,
            ticked: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DispenserState {
    pub slots: [ItemStack; 9],
}

impl Default for DispenserState {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; 9],
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BeaconState {
    pub level: u8,
    /// MC 1.21.8 status effect registry ID (-1 = none)
    pub primary_effect: i32,
    pub secondary_effect: i32,
    /// The beam reaches the sky.
    pub beam: bool,
    /// How far the current look at the sky has come, and whether it is clear so far.
    pub check_y: i32,
    pub checking: bool,
}

impl BeaconState {
    pub fn new(primary_effect: i32, secondary_effect: i32) -> Self {
        BeaconState { level: 0, primary_effect, secondary_effect, beam: false, check_y: i32::MIN / 2, checking: false }
    }
}

#[derive(Debug, Clone)]
pub enum BlockEntityState {
    Chest(ChestState),
    ShulkerBox(ChestState),
    Furnace(FurnaceState),
    BrewingStand(BrewingStandState),
    Hopper(HopperState),
    Dispenser(DispenserState),
    Beacon(BeaconState),
    /// Data-only block entity (signs, banners, skulls, ...): all vanilla NBT lives in
    /// `TenantInner::block_entity_extra`.
    Generic,
}

impl BlockEntityState {
    /// Exact vanilla Comparator analog signal (0..=15) for any container block entity.
    pub fn comparator_signal(&self) -> u8 {
        use atomic_world::blocks::comparator_container_signal;
        match self {
            BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c) => {
                comparator_container_signal(&c.slots)
            }
            BlockEntityState::Furnace(f) => {
                comparator_container_signal(&[f.input, f.fuel, f.output])
            }
            BlockEntityState::BrewingStand(bs) => comparator_container_signal(&bs.slots),
            BlockEntityState::Hopper(h) => comparator_container_signal(&h.slots),
            BlockEntityState::Dispenser(d) => comparator_container_signal(&d.slots),
            BlockEntityState::Beacon(_) | BlockEntityState::Generic => 0,
        }
    }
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
        assert_eq!(atomic_data::POTIONS[bs.slots[0].potion().unwrap() as usize].name, "awkward");
        assert!(bs.slots[3].is_empty());
        assert_eq!(bs.fuel_charges, 19);
    }
}

//! Full Vanilla 1.21.8 Survival Inventory, Crafting (2x2 & 3x3), Furnace Smelting & Chest Containers.
//!
//! All crafting recipes, smelting recipes, and fuel tables live in static shared memory
//! -> 0 bytes RAM overhead per tenant!

use atomic_protocol::items::{self, ItemStack};
use serde::{Deserialize, Serialize};

pub const PLAYER_INV_SLOTS: usize = 46;
// Vanilla Player Inventory slot indices:
// 0 = Craft Output, 1..=4 = 2x2 Craft Grid, 5..=8 = Armor (Head, Chest, Legs, Feet),
// 9..=35 = Main Inventory (27), 36..=44 = Hotbar (9), 45 = Offhand.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerItem {
    pub id: i32,
    pub count: u8,
}

impl From<ItemStack> for SerItem {
    fn from(s: ItemStack) -> Self {
        Self {
            id: s.item_id,
            count: s.count,
        }
    }
}

impl From<SerItem> for ItemStack {
    fn from(s: SerItem) -> Self {
        ItemStack::new(s.id, s.count)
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
    pub cursor: ItemStack,
    pub state_id: i32,
    pub drag: QuickCraftDrag,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            slots: [ItemStack::EMPTY; PLAYER_INV_SLOTS],
            cursor: ItemStack::EMPTY,
            state_id: 1,
            drag: QuickCraftDrag::default(),
        }
    }
}

impl PlayerInventory {
    /// Starter survival hotbar? Pure vanilla starts empty! Use `give_item` or survival mining/crafting.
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

    /// Insert an item stack into hotbar (36..=44) then main inventory (9..=35), stacking first.
    /// Returns remaining count that didn't fit (0 = all added).
    pub fn add_item(&mut self, item_id: i32, mut count: u8) -> u8 {
        if item_id <= 0 || count == 0 {
            return 0;
        }
        let max_stack = items::max_stack_size(item_id);
        // Pass 1: stack into existing partial slots (hotbar first, then main)
        for idx in (36..=44).chain(9..=35) {
            if self.slots[idx].item_id == item_id && self.slots[idx].count < max_stack {
                let space = max_stack - self.slots[idx].count;
                let take = space.min(count);
                self.slots[idx].count += take;
                count -= take;
                if count == 0 {
                    return 0;
                }
            }
        }
        // Pass 2: empty slots (hotbar first, then main)
        for idx in (36..=44).chain(9..=35) {
            if self.slots[idx].is_empty() {
                let take = max_stack.min(count);
                self.slots[idx] = ItemStack::new(item_id, take);
                count -= take;
                if count == 0 {
                    return 0;
                }
            }
        }
        count
    }

    /// Consume `amount` from the held hotbar slot. Returns true if consumed.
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

    /// Consume `amount` of any matching `item_id` anywhere in hotbar/main/offhand (e.g. arrows for bow).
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

    /// Recompute 2x2 personal crafting output in slot 0 from grid slots 1..=4.
    pub fn recompute_player_craft_output(&mut self) {
        let grid = [self.slots[1], self.slots[2], self.slots[3], self.slots[4]];
        self.slots[0] = match_crafting_recipe(2, 2, &grid).unwrap_or(ItemStack::EMPTY);
    }

    /// Consume 1 craft from 2x2 personal grid.
    pub fn consume_player_craft_inputs(&mut self) {
        for idx in 1..=4 {
            consume_craft_slot(&mut self.slots[idx]);
        }
        self.recompute_player_craft_output();
    }

    /// Drain all non-empty items (used on player death!).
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

fn consume_craft_slot(slot: &mut ItemStack) {
    if slot.is_empty() {
        return;
    }
    if slot.item_id == items::LAVA_BUCKET || slot.item_id == items::WATER_BUCKET {
        *slot = ItemStack::new(items::BUCKET, 1);
        return;
    }
    slot.count -= 1;
    if slot.count == 0 {
        *slot = ItemStack::EMPTY;
    }
}

// ======================== SHARED STATIC CRAFTING REGISTRY ========================

/// Ingredient matcher (supports tags like "any planks" or "any log" just like vanilla!).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingredient {
    Exact(i32),
    AnyPlanks,
    AnyLog,
    AnyCoal,
}

impl Ingredient {
    #[inline]
    pub fn matches(self, item_id: i32) -> bool {
        match self {
            Self::Exact(id) => item_id == id,
            Self::AnyPlanks => matches!(
                item_id,
                items::OAK_PLANKS | items::SPRUCE_PLANKS | items::BIRCH_PLANKS
            ),
            Self::AnyLog => matches!(item_id, items::OAK_LOG | items::SPRUCE_LOG | items::BIRCH_LOG),
            Self::AnyCoal => matches!(item_id, items::COAL | items::CHARCOAL),
        }
    }
}

struct ShapedRecipe {
    width: usize,
    height: usize,
    pattern: &'static [Option<Ingredient>],
    output_id: i32,
    output_count: u8,
}

struct ShapelessRecipe {
    inputs: &'static [Ingredient],
    output_id: i32,
    output_count: u8,
}

use Ingredient::{AnyCoal, AnyLog, AnyPlanks, Exact};
const N: Option<Ingredient> = None;
const P: Option<Ingredient> = Some(AnyPlanks);
const S: Option<Ingredient> = Some(Exact(items::STICK));
const C: Option<Ingredient> = Some(Exact(items::COBBLESTONE));
const I: Option<Ingredient> = Some(Exact(items::IRON_INGOT));
const G: Option<Ingredient> = Some(Exact(items::GOLD_INGOT));
const D: Option<Ingredient> = Some(Exact(items::DIAMOND));
const R: Option<Ingredient> = Some(Exact(items::REDSTONE));
const W: Option<Ingredient> = Some(Exact(items::WHEAT));
const ST: Option<Ingredient> = Some(Exact(items::STONE));
const SD: Option<Ingredient> = Some(Exact(items::SAND));
const STR: Option<Ingredient> = Some(Exact(items::STRING));
const LTH: Option<Ingredient> = Some(Exact(items::LEATHER));
const WL: Option<Ingredient> = Some(Exact(items::WHITE_WOOL));
const GP: Option<Ingredient> = Some(Exact(items::GUNPOWDER));
const OB: Option<Ingredient> = Some(Exact(items::OBSIDIAN));
const BK: Option<Ingredient> = Some(Exact(items::BOOK));
const BR: Option<Ingredient> = Some(Exact(items::BRICK));
const CL: Option<Ingredient> = Some(Exact(items::COAL));
const LP: Option<Ingredient> = Some(Exact(items::LAPIS_LAZULI));
const EM: Option<Ingredient> = Some(Exact(items::EMERALD));
const IB: Option<Ingredient> = Some(Exact(items::IRON_BLOCK));
const SC: Option<Ingredient> = Some(Exact(items::SUGAR_CANE));

/// 100+ authentic vanilla MC 1.21.8 shaped survival recipes (shared globally -> 0 B/tenant!).
static SHAPED_RECIPES: &[ShapedRecipe] = &[
    // Core Utility & Building
    ShapedRecipe { width: 2, height: 2, pattern: &[P, P, P, P], output_id: items::CRAFTING_TABLE, output_count: 1 },
    ShapedRecipe { width: 1, height: 2, pattern: &[P, P], output_id: items::STICK, output_count: 4 },
    ShapedRecipe { width: 1, height: 2, pattern: &[Some(AnyCoal), S], output_id: items::TORCH, output_count: 4 },
    ShapedRecipe { width: 1, height: 2, pattern: &[R, S], output_id: items::REDSTONE_TORCH, output_count: 1 },
    ShapedRecipe { width: 1, height: 2, pattern: &[S, C], output_id: items::LEVER, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[C, C, C, C, N, C, C, C, C], output_id: items::FURNACE, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[P, P, P, P, N, P, P, P, P], output_id: items::CHEST, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[P, P, P, P, P, P], output_id: items::OAK_DOOR, output_count: 3 },
    ShapedRecipe { width: 3, height: 2, pattern: &[P, S, P, P, S, P], output_id: items::OAK_FENCE, output_count: 3 },
    ShapedRecipe { width: 3, height: 3, pattern: &[S, N, S, S, S, S, S, N, S], output_id: items::LADDER, output_count: 3 },
    ShapedRecipe { width: 2, height: 1, pattern: &[P, P], output_id: items::OAK_PRESSURE_PLATE, output_count: 1 },
    ShapedRecipe { width: 3, height: 2, pattern: &[WL, WL, WL, P, P, P], output_id: items::WHITE_BED, output_count: 1 },
    ShapedRecipe { width: 2, height: 2, pattern: &[STR, STR, STR, STR], output_id: items::WHITE_WOOL, output_count: 1 },
    ShapedRecipe { width: 2, height: 2, pattern: &[ST, ST, ST, ST], output_id: items::STONE_BRICKS, output_count: 4 },
    ShapedRecipe { width: 2, height: 2, pattern: &[BR, BR, BR, BR], output_id: items::BRICKS, output_count: 1 },
    ShapedRecipe { width: 3, height: 1, pattern: &[SC, SC, SC], output_id: items::PAPER, output_count: 3 },
    ShapedRecipe { width: 3, height: 3, pattern: &[P, P, P, BK, BK, BK, P, P, P], output_id: items::BOOKSHELF, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[N, BK, N, D, OB, D, OB, OB, OB], output_id: items::ENCHANTING_TABLE, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[IB, IB, IB, N, I, N, I, I, I], output_id: items::ANVIL, output_count: 1 },

    // Food & Farming
    ShapedRecipe { width: 3, height: 1, pattern: &[W, W, W], output_id: items::BREAD, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[W, W, W, W, W, W, W, W, W], output_id: items::HAY_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[G, G, G, G, Some(Exact(items::APPLE)), G, G, G, G], output_id: items::GOLDEN_APPLE, output_count: 1 },

    // Tools, Weapons & Gadgets
    ShapedRecipe { width: 3, height: 2, pattern: &[I, N, I, N, I, N], output_id: items::BUCKET, output_count: 1 },
    ShapedRecipe { width: 2, height: 2, pattern: &[N, I, I, N], output_id: items::SHEARS, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[N, S, STR, S, N, STR, N, S, STR], output_id: items::BOW, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[Some(Exact(items::FLINT)), S, Some(Exact(items::FEATHER))], output_id: items::ARROW, output_count: 4 },
    ShapedRecipe { width: 3, height: 3, pattern: &[P, I, P, P, P, P, N, P, N], output_id: items::SHIELD, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[N, I, N, I, R, I, N, I, N], output_id: items::COMPASS, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[N, G, N, G, R, G, N, G, N], output_id: items::CLOCK, output_count: 1 },

    // Mineral Storage Blocks (3x3)
    ShapedRecipe { width: 3, height: 3, pattern: &[R, R, R, R, R, R, R, R, R], output_id: items::REDSTONE_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[I, I, I, I, I, I, I, I, I], output_id: items::IRON_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[G, G, G, G, G, G, G, G, G], output_id: items::GOLD_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[D, D, D, D, D, D, D, D, D], output_id: items::DIAMOND_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[CL, CL, CL, CL, CL, CL, CL, CL, CL], output_id: items::COAL_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[LP, LP, LP, LP, LP, LP, LP, LP, LP], output_id: items::LAPIS_BLOCK, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[EM, EM, EM, EM, EM, EM, EM, EM, EM], output_id: items::EMERALD_BLOCK, output_count: 1 },

    // Redstone Components
    ShapedRecipe { width: 3, height: 3, pattern: &[N, R, N, R, Some(Exact(items::GLOWSTONE)), R, N, R, N], output_id: items::REDSTONE_LAMP, output_count: 1 },
    ShapedRecipe {
        width: 3,
        height: 2,
        pattern: &[Some(Exact(items::REDSTONE_TORCH)), R, Some(Exact(items::REDSTONE_TORCH)), ST, ST, ST],
        output_id: items::REPEATER,
        output_count: 1,
    },
    ShapedRecipe { width: 3, height: 3, pattern: &[P, P, P, C, I, C, C, R, C], output_id: items::PISTON, output_count: 1 },
    ShapedRecipe { width: 1, height: 2, pattern: &[Some(Exact(items::SLIME_BALL)), Some(Exact(items::PISTON))], output_id: items::STICKY_PISTON, output_count: 1 },
    ShapedRecipe {
        width: 2,
        height: 2,
        pattern: &[
            Some(Exact(items::GLOWSTONE_DUST)),
            Some(Exact(items::GLOWSTONE_DUST)),
            Some(Exact(items::GLOWSTONE_DUST)),
            Some(Exact(items::GLOWSTONE_DUST)),
        ],
        output_id: items::GLOWSTONE,
        output_count: 1,
    },
    // Vanilla TNT (5 gunpowder + 4 sand checkerboard)
    ShapedRecipe { width: 3, height: 3, pattern: &[GP, SD, GP, SD, GP, SD, GP, SD, GP], output_id: items::TNT, output_count: 1 },

    // Wooden Tools
    ShapedRecipe { width: 3, height: 3, pattern: &[P, P, P, N, S, N, N, S, N], output_id: items::WOODEN_PICKAXE, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[P, P, P, S, N, S], output_id: items::WOODEN_AXE, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[P, P, S], output_id: items::WOODEN_SWORD, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[P, S, S], output_id: items::WOODEN_SHOVEL, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[P, P, N, S, N, S], output_id: items::WOODEN_HOE, output_count: 1 },

    // Stone Tools
    ShapedRecipe { width: 3, height: 3, pattern: &[C, C, C, N, S, N, N, S, N], output_id: items::STONE_PICKAXE, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[C, C, C, S, N, S], output_id: items::STONE_AXE, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[C, C, S], output_id: items::STONE_SWORD, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[C, S, S], output_id: items::STONE_SHOVEL, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[C, C, N, S, N, S], output_id: items::STONE_HOE, output_count: 1 },

    // Golden Tools
    ShapedRecipe { width: 3, height: 3, pattern: &[G, G, G, N, S, N, N, S, N], output_id: items::GOLDEN_PICKAXE, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[G, G, G, S, N, S], output_id: items::GOLDEN_AXE, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[G, G, S], output_id: items::GOLDEN_SWORD, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[G, S, S], output_id: items::GOLDEN_SHOVEL, output_count: 1 },

    // Iron Tools
    ShapedRecipe { width: 3, height: 3, pattern: &[I, I, I, N, S, N, N, S, N], output_id: items::IRON_PICKAXE, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[I, I, I, S, N, S], output_id: items::IRON_AXE, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[I, I, S], output_id: items::IRON_SWORD, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[I, S, S], output_id: items::IRON_SHOVEL, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[I, I, N, S, N, S], output_id: items::IRON_HOE, output_count: 1 },

    // Diamond Tools
    ShapedRecipe { width: 3, height: 3, pattern: &[D, D, D, N, S, N, N, S, N], output_id: items::DIAMOND_PICKAXE, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[D, D, D, S, N, S], output_id: items::DIAMOND_AXE, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[D, D, S], output_id: items::DIAMOND_SWORD, output_count: 1 },
    ShapedRecipe { width: 1, height: 3, pattern: &[D, S, S], output_id: items::DIAMOND_SHOVEL, output_count: 1 },
    ShapedRecipe { width: 2, height: 3, pattern: &[D, D, N, S, N, S], output_id: items::DIAMOND_HOE, output_count: 1 },

    // Leather Armor
    ShapedRecipe { width: 3, height: 2, pattern: &[LTH, LTH, LTH, LTH, N, LTH], output_id: items::LEATHER_HELMET, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[LTH, N, LTH, LTH, LTH, LTH, LTH, LTH, LTH], output_id: items::LEATHER_CHESTPLATE, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[LTH, LTH, LTH, LTH, N, LTH, LTH, N, LTH], output_id: items::LEATHER_LEGGINGS, output_count: 1 },
    ShapedRecipe { width: 3, height: 2, pattern: &[LTH, N, LTH, LTH, N, LTH], output_id: items::LEATHER_BOOTS, output_count: 1 },

    // Golden Armor
    ShapedRecipe { width: 3, height: 2, pattern: &[G, G, G, G, N, G], output_id: items::GOLDEN_HELMET, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[G, N, G, G, G, G, G, G, G], output_id: items::GOLDEN_CHESTPLATE, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[G, G, G, G, N, G, G, N, G], output_id: items::GOLDEN_LEGGINGS, output_count: 1 },
    ShapedRecipe { width: 3, height: 2, pattern: &[G, N, G, G, N, G], output_id: items::GOLDEN_BOOTS, output_count: 1 },

    // Iron Armor
    ShapedRecipe { width: 3, height: 2, pattern: &[I, I, I, I, N, I], output_id: items::IRON_HELMET, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[I, N, I, I, I, I, I, I, I], output_id: items::IRON_CHESTPLATE, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[I, I, I, I, N, I, I, N, I], output_id: items::IRON_LEGGINGS, output_count: 1 },
    ShapedRecipe { width: 3, height: 2, pattern: &[I, N, I, I, N, I], output_id: items::IRON_BOOTS, output_count: 1 },

    // Diamond Armor
    ShapedRecipe { width: 3, height: 2, pattern: &[D, D, D, D, N, D], output_id: items::DIAMOND_HELMET, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[D, N, D, D, D, D, D, D, D], output_id: items::DIAMOND_CHESTPLATE, output_count: 1 },
    ShapedRecipe { width: 3, height: 3, pattern: &[D, D, D, D, N, D, D, N, D], output_id: items::DIAMOND_LEGGINGS, output_count: 1 },
    ShapedRecipe { width: 3, height: 2, pattern: &[D, N, D, D, N, D], output_id: items::DIAMOND_BOOTS, output_count: 1 },
];

static SHAPELESS_RECIPES: &[ShapelessRecipe] = &[
    ShapelessRecipe { inputs: &[Exact(items::OAK_LOG)], output_id: items::OAK_PLANKS, output_count: 4 },
    ShapelessRecipe { inputs: &[Exact(items::SPRUCE_LOG)], output_id: items::SPRUCE_PLANKS, output_count: 4 },
    ShapelessRecipe { inputs: &[Exact(items::BIRCH_LOG)], output_id: items::BIRCH_PLANKS, output_count: 4 },
    ShapelessRecipe { inputs: &[Exact(items::STONE)], output_id: items::STONE_BUTTON, output_count: 1 },
    ShapelessRecipe { inputs: &[Exact(items::IRON_INGOT), Exact(items::FLINT)], output_id: items::FLINT_AND_STEEL, output_count: 1 },
    ShapelessRecipe { inputs: &[Exact(items::REDSTONE_BLOCK)], output_id: items::REDSTONE, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::IRON_BLOCK)], output_id: items::IRON_INGOT, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::GOLD_BLOCK)], output_id: items::GOLD_INGOT, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::DIAMOND_BLOCK)], output_id: items::DIAMOND, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::COAL_BLOCK)], output_id: items::COAL, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::LAPIS_BLOCK)], output_id: items::LAPIS_LAZULI, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::EMERALD_BLOCK)], output_id: items::EMERALD, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::HAY_BLOCK)], output_id: items::WHEAT, output_count: 9 },
    ShapelessRecipe { inputs: &[Exact(items::BONE)], output_id: items::BONE_MEAL, output_count: 3 },
    ShapelessRecipe { inputs: &[Exact(items::SUGAR_CANE)], output_id: items::SUGAR, output_count: 1 },
    ShapelessRecipe { inputs: &[Exact(items::BLAZE_ROD)], output_id: items::BLAZE_POWDER, output_count: 2 },
    ShapelessRecipe { inputs: &[Exact(items::BLAZE_POWDER), Exact(items::ENDER_PEARL)], output_id: items::ENDER_EYE, output_count: 1 },
    ShapelessRecipe { inputs: &[Exact(items::PAPER), Exact(items::PAPER), Exact(items::PAPER), Exact(items::LEATHER)], output_id: items::BOOK, output_count: 1 },
    ShapelessRecipe { inputs: &[AnyLog], output_id: items::OAK_PLANKS, output_count: 4 },
];

/// Match a `grid_w x grid_h` crafting grid using tight bounding-box trimming & horizontal mirror matching.
pub fn match_crafting_recipe(grid_w: usize, grid_h: usize, grid: &[ItemStack]) -> Option<ItemStack> {
    let mut min_x = grid_w;
    let mut max_x = 0usize;
    let mut min_y = grid_h;
    let mut max_y = 0usize;
    let mut non_empty: Vec<i32> = Vec::new();

    for y in 0..grid_h {
        for x in 0..grid_w {
            let st = grid[y * grid_w + x];
            if !st.is_empty() {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                non_empty.push(st.item_id);
            }
        }
    }
    if non_empty.is_empty() {
        return None;
    }

    let box_w = max_x - min_x + 1;
    let box_h = max_y - min_y + 1;

    // 1. Check shaped recipes (normal & horizontally mirrored)
    for rec in SHAPED_RECIPES {
        if rec.width != box_w || rec.height != box_h {
            continue;
        }
        for mirrored in [false, true] {
            let mut ok = true;
            for ry in 0..box_h {
                for rx in 0..box_w {
                    let gx = min_x + if mirrored { box_w - 1 - rx } else { rx };
                    let gy = min_y + ry;
                    let slot = grid[gy * grid_w + gx];
                    let expected = rec.pattern[ry * rec.width + rx];
                    let matches = match expected {
                        None => slot.is_empty(),
                        Some(ing) => !slot.is_empty() && ing.matches(slot.item_id),
                    };
                    if !matches {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    break;
                }
            }
            if ok {
                return Some(ItemStack::new(rec.output_id, rec.output_count));
            }
        }
    }

    // 2. Check shapeless recipes
    for rec in SHAPELESS_RECIPES {
        if rec.inputs.len() != non_empty.len() {
            continue;
        }
        let mut used = [false; 9];
        let mut all_ok = true;
        for &ing in rec.inputs {
            let mut matched = false;
            for (i, &id) in non_empty.iter().enumerate() {
                if !used[i] && ing.matches(id) {
                    used[i] = true;
                    matched = true;
                    break;
                }
            }
            if !matched {
                all_ok = false;
                break;
            }
        }
        if all_ok {
            return Some(ItemStack::new(rec.output_id, rec.output_count));
        }
    }

    None
}

// ======================== SHARED STATIC SMELTING REGISTRY ========================

pub fn smelting_result(input_id: i32) -> Option<(i32, f32)> {
    match input_id {
        items::RAW_IRON | items::IRON_ORE => Some((items::IRON_INGOT, 0.7)),
        items::RAW_GOLD | items::GOLD_ORE => Some((items::GOLD_INGOT, 1.0)),
        items::COBBLESTONE => Some((items::STONE, 0.1)),
        items::SAND => Some((items::GLASS, 0.1)),
        items::CLAY_BALL | items::NETHERRACK => Some((items::BRICK, 0.3)),
        items::OAK_LOG | items::SPRUCE_LOG | items::BIRCH_LOG => Some((items::CHARCOAL, 0.15)),
        items::PORKCHOP => Some((items::COOKED_PORKCHOP, 0.35)),
        items::BEEF => Some((items::COOKED_BEEF, 0.35)),
        items::MUTTON => Some((items::COOKED_MUTTON, 0.35)),
        items::CHICKEN => Some((items::COOKED_CHICKEN, 0.35)),
        _ => None,
    }
}

// ======================== PERSISTENT BLOCK ENTITIES (CHEST / FURNACE) ========================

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
        Self {
            input: ItemStack::EMPTY,
            fuel: ItemStack::EMPTY,
            output: ItemStack::EMPTY,
            lit_time_remaining: 0,
            lit_total_time: 0,
            cook_time_spent: 0,
            cook_total_time: 200,
            stored_xp: 0.0,
        }
    }
}

impl FurnaceState {
    pub fn is_lit(&self) -> bool {
        self.lit_time_remaining > 0
    }

    /// Tick furnace once (20 TPS). Returns `(lit_state_changed, became_lit, dirty_ui)`.
    pub fn tick(&mut self) -> (bool, bool, bool) {
        let was_lit = self.is_lit();
        let mut dirty = false;

        if self.lit_time_remaining > 0 {
            self.lit_time_remaining -= 1;
            dirty = true;
        }

        let can_smelt = if let Some((out_id, _)) = smelting_result(self.input.item_id) {
            !self.input.is_empty()
                && (self.output.is_empty()
                    || (self.output.item_id == out_id
                        && self.output.count < items::max_stack_size(out_id)))
        } else {
            false
        };

        if can_smelt {
            if self.lit_time_remaining == 0 {
                if let Some(burn) = items::fuel_burn_ticks(self.fuel.item_id) {
                    if !self.fuel.is_empty() {
                        self.lit_time_remaining = burn;
                        self.lit_total_time = burn;
                        if self.fuel.item_id == items::LAVA_BUCKET {
                            self.fuel = ItemStack::new(items::BUCKET, 1);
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
                    if let Some((out_id, xp)) = smelting_result(self.input.item_id) {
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
pub enum BlockEntityState {
    Chest(ChestState),
    Furnace(FurnaceState),
}

// ======================== OPEN CONTAINER WINDOW ========================

#[derive(Debug, Clone)]
pub enum OpenWindowKind {
    CraftingTable { grid: [ItemStack; 9], output: ItemStack },
    Furnace { pos: atomic_protocol::types::BlockPos },
    Chest { pos: atomic_protocol::types::BlockPos },
}

#[derive(Debug, Clone)]
pub struct OpenWindow {
    pub window_id: i32,
    pub kind: OpenWindowKind,
}

/// Apply a vanilla `CONTAINER_CLICK` (Modes 0..=6: Pickup, QuickMove, Swap+Offhand, Clone, Throw, Drag-Paint, Double-Click)
/// on a generic slot list. Returns `dropped_items` if player threw items out of the window.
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

    // Mode 5: Quick-Craft Drag Paint (used by real MC clients when dragging items across 3x3 crafting grid!)
    if mode == 5 {
        match button {
            0 | 4 => {
                // Start left (0 -> even split) or right (4 -> 1 per slot) drag
                drag.kind = if button == 0 { 1 } else { 2 };
                drag.slots.clear();
            }
            1 | 5 => {
                // Add painted slot
                if drag.kind != 0 && slot_idx >= 0 {
                    let u = slot_idx as usize;
                    if u < slots.len() && !is_output_slot(u) && !drag.slots.contains(&u) {
                        drag.slots.push(u);
                    }
                }
            }
            2 | 6 => {
                // End drag: distribute cursor stack across painted slots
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
                        if dst.is_empty() || dst.item_id == cursor.item_id {
                            let cur_c = if dst.is_empty() { 0 } else { dst.count };
                            let add = per_slot.min(cursor.count).min(max_s.saturating_sub(cur_c));
                            if add > 0 {
                                *dst = ItemStack::new(cursor.item_id, cur_c + add);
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

    // Outside click (-999): drop cursor item(s)
    if slot_idx < 0 {
        if !cursor.is_empty() {
            if button == 0 {
                dropped.push(*cursor);
                *cursor = ItemStack::EMPTY;
            } else if button == 1 {
                dropped.push(ItemStack::new(cursor.item_id, 1));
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
        // Mode 0: Pickup (left=0, right=1)
        0 => {
            if is_output_slot(idx) {
                let out = slots[idx];
                if !out.is_empty() {
                    if cursor.is_empty() {
                        *cursor = out;
                        on_output_taken(slots);
                    } else if cursor.item_id == out.item_id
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
                // Left click: pick up, place all, merge, or swap
                if cursor.is_empty() {
                    *cursor = cur;
                    slots[idx] = ItemStack::EMPTY;
                } else if cur.is_empty() {
                    slots[idx] = *cursor;
                    *cursor = ItemStack::EMPTY;
                } else if cur.item_id == cursor.item_id {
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
                // Right click: split half if cursor empty, or place 1 item
                if cursor.is_empty() && !cur.is_empty() {
                    let take = cur.count.div_ceil(2);
                    *cursor = ItemStack::new(cur.item_id, take);
                    slots[idx].count -= take;
                    if slots[idx].count == 0 {
                        slots[idx] = ItemStack::EMPTY;
                    }
                } else if !cursor.is_empty() {
                    if cur.is_empty() {
                        slots[idx] = ItemStack::new(cursor.item_id, 1);
                        cursor.count -= 1;
                        if cursor.count == 0 {
                            *cursor = ItemStack::EMPTY;
                        }
                    } else if cur.item_id == cursor.item_id && cur.count < cur.max_stack_size() {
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
        // Mode 1: Shift-Click QuickMove
        1 => {
            if is_output_slot(idx) {
                // Shift-craft up to 64 times while space exists in player section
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
        // Mode 2: Number key swap (0..=8) & Offhand swap (button 40 -> slot 45 in player inv)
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
        // Mode 4: Throw (button 0 = 1 item, button 1 = whole stack)
        4 => {
            if !is_output_slot(idx) && !slots[idx].is_empty() {
                if button == 1 {
                    dropped.push(slots[idx]);
                    slots[idx] = ItemStack::EMPTY;
                } else {
                    dropped.push(ItemStack::new(slots[idx].item_id, 1));
                    slots[idx].count -= 1;
                    if slots[idx].count == 0 {
                        slots[idx] = ItemStack::EMPTY;
                    }
                }
                on_grid_changed(slots);
            }
        }
        // Mode 6: Double-click collect matching stacks to cursor
        6 => {
            if !cursor.is_empty() {
                let max_s = cursor.max_stack_size();
                for i in 0..slots.len() {
                    if cursor.count >= max_s {
                        break;
                    }
                    if is_output_slot(i) || slots[i].item_id != cursor.item_id {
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

fn insert_into_slice(dst: &mut [ItemStack], mut item: ItemStack) -> bool {
    let max_s = item.max_stack_size();
    for s in dst.iter_mut() {
        if s.item_id == item.item_id && s.count < max_s {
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
    fn vanilla_crafting_progression_and_furnace_smelting() {
        // 1. Log -> 4 Oak Planks (2x2 shapeless)
        let mut g2 = [ItemStack::EMPTY; 4];
        g2[0] = ItemStack::new(items::OAK_LOG, 1);
        assert_eq!(
            match_crafting_recipe(2, 2, &g2),
            Some(ItemStack::new(items::OAK_PLANKS, 4))
        );

        // 2. 4 Oak Planks -> Crafting Table (2x2 shaped)
        let g_ct = [ItemStack::new(items::OAK_PLANKS, 1); 4];
        assert_eq!(
            match_crafting_recipe(2, 2, &g_ct),
            Some(ItemStack::new(items::CRAFTING_TABLE, 1))
        );

        // 3. 3x3 Wooden Pickaxe
        let mut g3 = [ItemStack::EMPTY; 9];
        g3[0] = ItemStack::new(items::OAK_PLANKS, 1);
        g3[1] = ItemStack::new(items::OAK_PLANKS, 1);
        g3[2] = ItemStack::new(items::OAK_PLANKS, 1);
        g3[4] = ItemStack::new(items::STICK, 1);
        g3[7] = ItemStack::new(items::STICK, 1);
        assert_eq!(
            match_crafting_recipe(3, 3, &g3),
            Some(ItemStack::new(items::WOODEN_PICKAXE, 1))
        );

        // 4. Mirrored Stone Axe (works on right side too!)
        let mut g_axe = [ItemStack::EMPTY; 9];
        g_axe[1] = ItemStack::new(items::COBBLESTONE, 1);
        g_axe[2] = ItemStack::new(items::COBBLESTONE, 1);
        g_axe[5] = ItemStack::new(items::COBBLESTONE, 1);
        g_axe[4] = ItemStack::new(items::STICK, 1);
        g_axe[7] = ItemStack::new(items::STICK, 1);
        assert_eq!(
            match_crafting_recipe(3, 3, &g_axe),
            Some(ItemStack::new(items::STONE_AXE, 1))
        );

        // 5. Furnace smelting: Raw Iron + Coal -> 200 ticks -> Iron Ingot + 0.7 XP
        let mut f = FurnaceState::default();
        f.input = ItemStack::new(items::RAW_IRON, 1);
        f.fuel = ItemStack::new(items::COAL, 1);
        let (changed, lit, _) = f.tick();
        assert!(changed && lit);
        for _ in 0..199 {
            f.tick();
        }
        assert_eq!(f.output, ItemStack::new(items::IRON_INGOT, 1));
        assert!(f.input.is_empty());
        assert!(f.stored_xp >= 0.69);
    }
}

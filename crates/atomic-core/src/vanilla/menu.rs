//! Vanilla container-menu click handling (`AbstractContainerMenu.doClick`,
//! `moveItemStackTo`, `Slot.safeInsert/tryRemove/safeTake`) and per-menu `quickMoveStack`.
//!
//! A menu is described by its [`MenuType`] (slot rules + quick-move routing). Result slots are
//! take-only; taking from them calls `on_result_taken` (vanilla `ResultSlot.onTake`: consume
//! ingredients, award XP, ...), and any change calls `on_changed` (`slotsChanged`).

use atomic_protocol::items::ItemStack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuType {
    /// `InventoryMenu` (window 0): 0 result, 1-4 grid, 5-8 armor, 9-35 main, 36-44 hotbar, 45 offhand.
    PlayerInventory,
    /// `ChestMenu`/`HopperMenu`/`ShulkerBoxMenu`/`DispenserMenu`: `n` container slots + 36 player slots.
    Container { size: u8, shulker: bool, dispenser: bool },
    /// `CraftingMenu`: 0 result, 1-9 grid, 10-36 main, 37-45 hotbar.
    Crafting,
    /// `AbstractFurnaceMenu`: 0 input, 1 fuel, 2 result, 3-29 main, 30-38 hotbar.
    Furnace,
    /// `BrewingStandMenu`: 0-2 bottles, 3 ingredient, 4 fuel, 5-31 main, 32-40 hotbar.
    Brewing,
    /// `ItemCombinerMenu` (anvil: 2 inputs, smithing: 3 inputs) with the result after the inputs.
    Combiner { inputs: u8 },
    /// `StonecutterMenu`: 0 input, 1 result, 2-28 main, 29-37 hotbar.
    Stonecutter,
    /// `GrindstoneMenu`: 0,1 inputs, 2 result, 3-29 main, 30-38 hotbar.
    Grindstone,
    /// `EnchantmentMenu`: 0 item (max 1), 1 lapis, 2-28 main, 29-37 hotbar.
    Enchanting,
    /// `BeaconMenu`: 0 payment (max 1), 1-27 main, 28-36 hotbar.
    Beacon,
    /// Menus with `n` input slots followed by one result slot (loom, cartography).
    InputsResult { inputs: u8 },
}

impl MenuType {
    pub fn container_len(self) -> usize {
        match self {
            MenuType::PlayerInventory => 9,
            MenuType::Container { size, .. } => size as usize,
            MenuType::Crafting => 10,
            MenuType::Furnace => 3,
            MenuType::Brewing => 5,
            MenuType::Combiner { inputs } => inputs as usize + 1,
            MenuType::Stonecutter => 2,
            MenuType::Grindstone => 3,
            MenuType::Enchanting => 2,
            MenuType::Beacon => 1,
            MenuType::InputsResult { inputs } => inputs as usize + 1,
        }
    }

    pub fn total_len(self) -> usize {
        match self {
            MenuType::PlayerInventory => 46,
            m => m.container_len() + 36,
        }
    }

    /// First slot of the player's 27 main-inventory slots, and of the 9 hotbar slots.
    fn inv_ranges(self) -> (usize, usize, usize) {
        match self {
            MenuType::PlayerInventory => (9, 36, 45),
            m => {
                let s = m.container_len();
                (s, s + 27, s + 36)
            }
        }
    }

    pub fn is_result(self, i: usize) -> bool {
        match self {
            MenuType::PlayerInventory | MenuType::Crafting => i == 0,
            MenuType::Furnace | MenuType::Grindstone => i == 2,
            MenuType::Combiner { inputs } | MenuType::InputsResult { inputs } => i == inputs as usize,
            MenuType::Stonecutter => i == 1,
            _ => false,
        }
    }

    /// `Slot.getMaxStackSize()` (container limit; 99 unless the slot is special).
    fn slot_limit(self, i: usize) -> u8 {
        match self {
            MenuType::PlayerInventory if (5..=8).contains(&i) => 1,
            MenuType::Brewing if i <= 2 => 1,
            MenuType::Enchanting if i == 0 => 1,
            MenuType::Beacon if i == 0 => 1,
            _ => 99,
        }
    }

    /// `Slot.getMaxStackSize(ItemStack)`
    pub fn max_stack(self, i: usize, item: &ItemStack) -> u8 {
        let mut m = self.slot_limit(i).min(item.max_stack_size().max(1));
        if self == MenuType::Furnace && i == 1 && is_bucket(item.item_id) {
            m = 1;
        }
        m
    }

    /// `Slot.mayPlace`
    pub fn may_place(self, i: usize, item: &ItemStack) -> bool {
        if self.is_result(i) {
            return false;
        }
        let name = atomic_data::item_def(item.item_id.max(0) as u16).name;
        match self {
            MenuType::PlayerInventory if (5..=8).contains(&i) => {
                atomic_protocol::items::armor_slot_index(item.item_id) == Some(i)
            }
            MenuType::Container { shulker: true, .. } if i < self.container_len() => {
                !name.ends_with("shulker_box")
            }
            MenuType::Furnace if i == 1 => {
                atomic_protocol::items::fuel_burn_ticks(item.item_id).is_some() || is_bucket(item.item_id)
            }
            MenuType::Brewing => match i {
                0..=2 => matches!(name, "potion" | "splash_potion" | "lingering_potion" | "glass_bottle"),
                3 => is_brewing_ingredient(item.item_id),
                4 => name == "blaze_powder",
                _ => true,
            },
            MenuType::Enchanting if i == 1 => name == "lapis_lazuli",
            MenuType::Beacon if i == 0 => matches!(
                name,
                "iron_ingot" | "gold_ingot" | "emerald" | "diamond" | "netherite_ingot"
            ),
            _ => true,
        }
    }

    /// `canDragTo` / `canTakeItemForPickAll`: never the result slot.
    fn can_drag_to(self, i: usize) -> bool {
        !self.is_result(i)
    }
}

fn is_bucket(item_id: i32) -> bool {
    atomic_data::item_def(item_id.max(0) as u16).name == "bucket"
}

fn is_brewing_ingredient(item_id: i32) -> bool {
    let name = atomic_data::item_def(item_id.max(0) as u16).name;
    matches!(name, "gunpowder" | "dragon_breath")
        || atomic_data::BREWING_RECIPES.iter().any(|r| r.ingredient_item as i32 == item_id)
}

fn same_item_same_components(a: &ItemStack, b: &ItemStack) -> bool {
    !a.is_empty() && !b.is_empty() && a.can_stack_with(b)
}

/// Side effects a click needs from its owner.
pub struct ClickHooks<'a> {
    /// `ResultSlot.onTake` (consume inputs / award XP). Receives the whole slot array.
    pub on_result_taken: &'a mut dyn FnMut(&mut [ItemStack]),
    /// `slotsChanged` (recompute result slots).
    pub on_changed: &'a mut dyn FnMut(&mut [ItemStack]),
    /// Player has infinite materials (creative).
    pub creative: bool,
    /// Result slot `mayPickup` is false (anvil cost not affordable, ...).
    pub result_locked: bool,
}

/// Quick-craft (drag) state (`quickcraftStatus/Type/Slots`).
#[derive(Debug, Clone, Default)]
pub struct DragState {
    pub status: u8,
    pub kind: u8,
    pub slots: Vec<usize>,
}

fn can_item_quick_replace(slot: &ItemStack, carried: &ItemStack, stack_size_matters: bool) -> bool {
    let empty = slot.is_empty();
    if !empty && same_item_same_components(carried, slot) {
        slot.count as u32 + if stack_size_matters { 0 } else { carried.count as u32 } <= carried.max_stack_size() as u32
    } else {
        empty
    }
}

fn split(stack: &mut ItemStack, n: u8) -> ItemStack {
    let n = n.min(stack.count);
    let mut out = *stack;
    out.count = n;
    stack.count -= n;
    if stack.count == 0 {
        *stack = ItemStack::EMPTY;
    }
    if n == 0 { ItemStack::EMPTY } else { out }
}

/// `moveItemStackTo(stack, start, end, reverse)`
pub fn move_item_stack_to(mt: MenuType, slots: &mut [ItemStack], stack: &mut ItemStack, start: usize, end: usize, reverse: bool) -> bool {
    let mut moved = false;
    let range: Vec<usize> = if reverse { (start..end).rev().collect() } else { (start..end).collect() };
    if stack.max_stack_size() > 1 {
        for &i in &range {
            if stack.is_empty() {
                break;
            }
            let item = slots[i];
            if !item.is_empty() && same_item_same_components(stack, &item) {
                let j = item.count as u32 + stack.count as u32;
                let max = mt.max_stack(i, &item) as u32;
                if j <= max {
                    *stack = ItemStack::EMPTY;
                    slots[i].count = j as u8;
                    moved = true;
                } else if (item.count as u32) < max {
                    stack.count -= (max - item.count as u32) as u8;
                    slots[i].count = max as u8;
                    moved = true;
                }
            }
        }
    }
    if !stack.is_empty() {
        for &i in &range {
            if slots[i].is_empty() && mt.may_place(i, stack) {
                let max = mt.max_stack(i, stack);
                slots[i] = split(stack, stack.count.min(max));
                moved = true;
                break;
            }
        }
    }
    moved
}

/// `Slot.safeInsert(stack, increment)` — returns the remaining carried stack.
fn safe_insert(mt: MenuType, slots: &mut [ItemStack], i: usize, mut stack: ItemStack, increment: u8) -> ItemStack {
    if stack.is_empty() || !mt.may_place(i, &stack) {
        return stack;
    }
    let cur = slots[i];
    let max = mt.max_stack(i, &stack) as i32;
    let n = (increment.min(stack.count) as i32).min(max - if cur.is_empty() { 0 } else { cur.count as i32 });
    if n <= 0 {
        return stack;
    }
    if cur.is_empty() {
        slots[i] = split(&mut stack, n as u8);
    } else if same_item_same_components(&cur, &stack) {
        stack.count -= n as u8;
        if stack.count == 0 {
            stack = ItemStack::EMPTY;
        }
        slots[i].count += n as u8;
    }
    stack
}

/// `Slot.tryRemove(count, decrement)`; result slots only allow taking the whole stack.
fn try_remove(mt: MenuType, slots: &mut [ItemStack], i: usize, count: u8, decrement: u32, locked: bool) -> Option<ItemStack> {
    let cur = slots[i];
    if locked && mt.is_result(i) {
        return None;
    }
    if cur.is_empty() {
        return None;
    }
    let allow_modification = !mt.is_result(i) && mt.may_place(i, &cur);
    if !allow_modification && decrement < cur.count as u32 {
        return None;
    }
    let n = (count as u32).min(decrement).min(255) as u8;
    let taken = split(&mut slots[i], n);
    (!taken.is_empty()).then_some(taken)
}

/// `quickMoveStack(index)`: returns the original stack copy, or EMPTY when nothing moved.
fn quick_move_stack(mt: MenuType, slots: &mut [ItemStack], index: usize, hooks: &mut ClickHooks, drops: &mut Vec<ItemStack>) -> ItemStack {
    let item0 = slots[index];
    if item0.is_empty() {
        return ItemStack::EMPTY;
    }
    let original = item0;
    let mut item = item0;
    slots[index] = ItemStack::EMPTY; // work on `item`, write back after
    let (main, hot, end) = mt.inv_ranges();
    let ok = match mt {
        MenuType::PlayerInventory => {
            let armor = atomic_protocol::items::armor_slot_index(item.item_id);
            if index == 0 {
                move_item_stack_to(mt, slots, &mut item, 9, 45, true)
            } else if (1..9).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 9, 45, false)
            } else if let Some(a) = armor.filter(|a| slots[*a].is_empty()) {
                move_item_stack_to(mt, slots, &mut item, a, a + 1, false)
            } else if (9..36).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 36, 45, false)
            } else if (36..45).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 9, 36, false)
            } else {
                move_item_stack_to(mt, slots, &mut item, 9, 45, false)
            }
        }
        MenuType::Container { size, .. } => {
            let s = size as usize;
            if index < s {
                move_item_stack_to(mt, slots, &mut item, s, slots.len(), true)
            } else {
                move_item_stack_to(mt, slots, &mut item, 0, s, false)
            }
        }
        MenuType::Crafting => {
            if index == 0 {
                move_item_stack_to(mt, slots, &mut item, 10, 46, true)
            } else if (10..46).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 1, 10, false)
                    || if index < 37 {
                        move_item_stack_to(mt, slots, &mut item, 37, 46, false)
                    } else {
                        move_item_stack_to(mt, slots, &mut item, 10, 37, false)
                    }
            } else {
                move_item_stack_to(mt, slots, &mut item, 10, 46, false)
            }
        }
        MenuType::Furnace => {
            if index == 2 {
                move_item_stack_to(mt, slots, &mut item, 3, 39, true)
            } else if index != 1 && index != 0 {
                let smeltable = atomic_data::match_cooking(0, item.item_id as u16).is_some();
                let fuel = atomic_protocol::items::fuel_burn_ticks(item.item_id).is_some();
                if smeltable {
                    move_item_stack_to(mt, slots, &mut item, 0, 1, false)
                } else if fuel {
                    move_item_stack_to(mt, slots, &mut item, 1, 2, false)
                } else if (3..30).contains(&index) {
                    move_item_stack_to(mt, slots, &mut item, 30, 39, false)
                } else {
                    (30..39).contains(&index) && move_item_stack_to(mt, slots, &mut item, 3, 30, false)
                }
            } else {
                move_item_stack_to(mt, slots, &mut item, 3, 39, false)
            }
        }
        MenuType::Brewing => {
            if index > 4 {
                let name = atomic_data::item_def(item.item_id.max(0) as u16).name;
                if name == "blaze_powder" {
                    // `moveItemStackTo(fuel) || ingredient.mayPlace && !moveItemStackTo(ingredient)` -> EMPTY
                    if move_item_stack_to(mt, slots, &mut item, 4, 5, false) {
                        false
                    } else {
                        !(mt.may_place(3, &item) && !move_item_stack_to(mt, slots, &mut item, 3, 4, false))
                    }
                } else if mt.may_place(3, &item) {
                    move_item_stack_to(mt, slots, &mut item, 3, 4, false)
                } else if mt.may_place(0, &item) {
                    move_item_stack_to(mt, slots, &mut item, 0, 3, false)
                } else if (5..32).contains(&index) {
                    move_item_stack_to(mt, slots, &mut item, 32, 41, false)
                } else if (32..41).contains(&index) {
                    move_item_stack_to(mt, slots, &mut item, 5, 32, false)
                } else {
                    move_item_stack_to(mt, slots, &mut item, 5, 41, false)
                }
            } else {
                move_item_stack_to(mt, slots, &mut item, 5, 41, true)
            }
        }
        MenuType::Combiner { inputs } | MenuType::InputsResult { inputs } => {
            let r = inputs as usize;
            if index == r {
                move_item_stack_to(mt, slots, &mut item, main, end, true)
            } else if index < r {
                move_item_stack_to(mt, slots, &mut item, main, end, false)
            } else if (main..end).contains(&index) && move_item_stack_to(mt, slots, &mut item, 0, r, false) {
                true
            } else if (main..hot).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, hot, end, false)
            } else {
                (hot..end).contains(&index) && move_item_stack_to(mt, slots, &mut item, main, hot, false)
            }
        }
        MenuType::Stonecutter => {
            if index == 1 {
                move_item_stack_to(mt, slots, &mut item, 2, 38, true)
            } else if index == 0 {
                move_item_stack_to(mt, slots, &mut item, 2, 38, false)
            } else if !atomic_data::stonecutting_for_item(item.item_id as u16).is_empty() {
                move_item_stack_to(mt, slots, &mut item, 0, 1, false)
            } else if (2..29).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 29, 38, false)
            } else {
                (29..38).contains(&index) && move_item_stack_to(mt, slots, &mut item, 2, 29, false)
            }
        }
        MenuType::Grindstone => {
            if index == 2 {
                move_item_stack_to(mt, slots, &mut item, 3, 39, true)
            } else if index != 0 && index != 1 {
                if !slots[0].is_empty() && !slots[1].is_empty() {
                    if (3..30).contains(&index) {
                        move_item_stack_to(mt, slots, &mut item, 30, 39, false)
                    } else {
                        (30..39).contains(&index) && move_item_stack_to(mt, slots, &mut item, 3, 30, false)
                    }
                } else {
                    move_item_stack_to(mt, slots, &mut item, 0, 2, false)
                }
            } else {
                move_item_stack_to(mt, slots, &mut item, 3, 39, false)
            }
        }
        MenuType::Enchanting => {
            if index == 0 || index == 1 {
                move_item_stack_to(mt, slots, &mut item, 2, 38, true)
            } else if atomic_data::item_def(item.item_id.max(0) as u16).name == "lapis_lazuli" {
                move_item_stack_to(mt, slots, &mut item, 1, 2, true)
            } else if !slots[0].is_empty() || !mt.may_place(0, &item) {
                false
            } else {
                slots[0] = split(&mut item, 1);
                true
            }
        }
        MenuType::Beacon => {
            if index == 0 {
                move_item_stack_to(mt, slots, &mut item, 1, 37, true)
            } else if slots[0].is_empty() && mt.may_place(0, &item) && item.count == 1 {
                move_item_stack_to(mt, slots, &mut item, 0, 1, false)
            } else if (1..28).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 28, 37, false)
            } else if (28..37).contains(&index) {
                move_item_stack_to(mt, slots, &mut item, 1, 28, false)
            } else {
                move_item_stack_to(mt, slots, &mut item, 1, 37, false)
            }
        }
    };
    if !ok {
        slots[index] = original;
        return ItemStack::EMPTY;
    }
    slots[index] = item; // remainder (or EMPTY)
    if item.count == original.count && !item.is_empty() {
        return ItemStack::EMPTY;
    }
    if mt.is_result(index) {
        // The result slot was emptied by the move: consume inputs (onTake) and recompute.
        slots[index] = ItemStack::EMPTY;
        (hooks.on_result_taken)(slots);
        if !item.is_empty() && matches!(mt, MenuType::PlayerInventory | MenuType::Crafting | MenuType::Stonecutter) {
            drops.push(item); // `player.drop(item, false)` for the part that did not fit
        }
    } else {
        (hooks.on_changed)(slots);
    }
    original
}

/// `AbstractContainerMenu.doClick`. `hotbar` maps a hotbar button (0-8) or 40 (offhand) to the
/// player's storage outside this menu when the menu doesn't contain it (only for the offhand in
/// non-player menus). Returns items to drop at the player.
#[allow(clippy::too_many_arguments)]
pub fn do_click(
    mt: MenuType,
    slots: &mut [ItemStack],
    carried: &mut ItemStack,
    drag: &mut DragState,
    slot_id: i32,
    button: i32,
    mode: i32,
    offhand: &mut ItemStack,
    hooks: &mut ClickHooks,
) -> Vec<ItemStack> {
    let mut drops = Vec::new();
    let n = slots.len();
    let (main, hot, _end) = mt.inv_ranges();
    let _ = main;
    if mode == 5 {
        let prev = drag.status;
        drag.status = (button & 3) as u8;
        if (prev != 1 || drag.status != 2) && prev != drag.status {
            *drag = DragState::default();
        } else if carried.is_empty() {
            *drag = DragState::default();
        } else if drag.status == 0 {
            drag.kind = ((button >> 2) & 3) as u8;
            let valid = drag.kind == 0 || drag.kind == 1 || (drag.kind == 2 && hooks.creative);
            if valid {
                drag.status = 1;
                drag.slots.clear();
            } else {
                *drag = DragState::default();
            }
        } else if drag.status == 1 {
            if slot_id < 0 || slot_id as usize >= n {
                return drops;
            }
            let i = slot_id as usize;
            if can_item_quick_replace(&slots[i], carried, true)
                && mt.may_place(i, carried)
                && (drag.kind == 2 || carried.count as usize > drag.slots.len())
                && mt.can_drag_to(i)
                && !drag.slots.contains(&i)
            {
                drag.slots.push(i);
            }
        } else if drag.status == 2 {
            if !drag.slots.is_empty() {
                if drag.slots.len() == 1 {
                    let i = drag.slots[0];
                    let kind = drag.kind as i32;
                    *drag = DragState::default();
                    return do_click(mt, slots, carried, drag, i as i32, kind, 0, offhand, hooks);
                }
                let proto = *carried;
                let mut count = carried.count as i32;
                let ds = drag.slots.clone();
                for &i in &ds {
                    if can_item_quick_replace(&slots[i], carried, true)
                        && mt.may_place(i, carried)
                        && (drag.kind == 2 || carried.count as usize >= ds.len())
                        && mt.can_drag_to(i)
                    {
                        let have = if slots[i].is_empty() { 0 } else { slots[i].count as i32 };
                        let max = (proto.max_stack_size() as i32).min(mt.max_stack(i, &proto) as i32);
                        let per = match drag.kind {
                            0 => (proto.count as usize / ds.len()) as i32,
                            1 => 1,
                            _ => proto.max_stack_size() as i32,
                        };
                        let place = (per + have).min(max);
                        count -= place - have;
                        let mut s = proto;
                        s.count = place as u8;
                        slots[i] = if place > 0 { s } else { ItemStack::EMPTY };
                    }
                }
                let mut c = proto;
                c.count = count.max(0) as u8;
                *carried = if count > 0 { c } else { ItemStack::EMPTY };
                (hooks.on_changed)(slots);
            }
            *drag = DragState::default();
        } else {
            *drag = DragState::default();
        }
        return drops;
    }
    if drag.status != 0 {
        *drag = DragState::default();
        return drops;
    }
    match mode {
        0 | 1 if button == 0 || button == 1 => {
            if slot_id == -999 {
                if !carried.is_empty() {
                    if button == 0 {
                        drops.push(*carried);
                        *carried = ItemStack::EMPTY;
                    } else {
                        drops.push(split(carried, 1));
                    }
                }
                return drops;
            }
            if slot_id < 0 || slot_id as usize >= n {
                return drops;
            }
            let i = slot_id as usize;
            if mode == 1 {
                if hooks.result_locked && mt.is_result(i) {
                    return drops; // `slot.mayPickup(player)` is false
                }
                let mut moved = quick_move_stack(mt, slots, i, hooks, &mut drops);
                while !moved.is_empty() && !slots[i].is_empty() && slots[i].item_id == moved.item_id {
                    moved = quick_move_stack(mt, slots, i, hooks, &mut drops);
                }
                return drops;
            }
            let primary = button == 0;
            let item = slots[i];
            if item.is_empty() {
                if !carried.is_empty() {
                    let inc = if primary { carried.count } else { 1 };
                    *carried = safe_insert(mt, slots, i, *carried, inc);
                    (hooks.on_changed)(slots);
                }
            } else if carried.is_empty() {
                let want = if primary { item.count } else { item.count.div_ceil(2) };
                if let Some(taken) = try_remove(mt, slots, i, want, u32::MAX, hooks.result_locked) {
                    *carried = taken;
                    if mt.is_result(i) {
                        (hooks.on_result_taken)(slots);
                    } else {
                        (hooks.on_changed)(slots);
                    }
                }
            } else if mt.may_place(i, carried) {
                if same_item_same_components(&item, carried) {
                    let inc = if primary { carried.count } else { 1 };
                    *carried = safe_insert(mt, slots, i, *carried, inc);
                } else if carried.count <= mt.max_stack(i, carried) {
                    let c = *carried;
                    *carried = item;
                    slots[i] = c;
                }
                (hooks.on_changed)(slots);
            } else if same_item_same_components(&item, carried) {
                let room = carried.max_stack_size().saturating_sub(carried.count) as u32;
                if let Some(taken) = try_remove(mt, slots, i, item.count, room, hooks.result_locked) {
                    carried.count += taken.count;
                    if mt.is_result(i) {
                        (hooks.on_result_taken)(slots);
                    } else {
                        (hooks.on_changed)(slots);
                    }
                }
            }
        }
        2 if (0..9).contains(&button) || button == 40 => {
            if slot_id < 0 || slot_id as usize >= n {
                return drops;
            }
            let i = slot_id as usize;
            // Hotbar slot `button` of the player's inventory inside this menu (or the offhand).
            let hb_idx: Option<usize> = if button == 40 {
                if mt == MenuType::PlayerInventory { Some(45) } else { None }
            } else {
                Some(hot + button as usize)
            };
            let mut hb_item = match hb_idx {
                Some(h) => slots[h],
                None => *offhand,
            };
            let cur = slots[i];
            if hb_item.is_empty() && cur.is_empty() {
                return drops;
            }
            let is_res = mt.is_result(i);
            if is_res && hooks.result_locked {
                return drops;
            }
            if hb_item.is_empty() {
                // move slot -> hotbar
                match hb_idx {
                    Some(h) => slots[h] = cur,
                    None => *offhand = cur,
                }
                slots[i] = ItemStack::EMPTY;
                if is_res {
                    (hooks.on_result_taken)(slots);
                } else {
                    (hooks.on_changed)(slots);
                }
            } else if cur.is_empty() {
                if mt.may_place(i, &hb_item) {
                    let max = mt.max_stack(i, &hb_item);
                    if hb_item.count > max {
                        slots[i] = split(&mut hb_item, max);
                    } else {
                        slots[i] = hb_item;
                        hb_item = ItemStack::EMPTY;
                    }
                    match hb_idx {
                        Some(h) => slots[h] = hb_item,
                        None => *offhand = hb_item,
                    }
                    (hooks.on_changed)(slots);
                }
            } else if !is_res && mt.may_place(i, &hb_item) {
                let max = mt.max_stack(i, &hb_item);
                if hb_item.count > max {
                    slots[i] = split(&mut hb_item, max);
                    match hb_idx {
                        Some(h) => slots[h] = hb_item,
                        None => *offhand = hb_item,
                    }
                    // carried (old slot content) goes back into the inventory or is dropped
                    let mut rest = cur;
                    let (m0, _, e0) = mt.inv_ranges();
                    if !move_item_stack_to(mt, slots, &mut rest, m0, e0, false) || !rest.is_empty() {
                        if !rest.is_empty() {
                            drops.push(rest);
                        }
                    }
                } else {
                    match hb_idx {
                        Some(h) => slots[h] = cur,
                        None => *offhand = cur,
                    }
                    slots[i] = hb_item;
                }
                (hooks.on_changed)(slots);
            }
        }
        3 => {
            if hooks.creative && carried.is_empty() && slot_id >= 0 && (slot_id as usize) < n {
                let it = slots[slot_id as usize];
                if !it.is_empty() {
                    let mut c = it;
                    c.count = it.max_stack_size().max(1);
                    *carried = c;
                }
            }
        }
        4 => {
            if carried.is_empty() && slot_id >= 0 && (slot_id as usize) < n {
                let i = slot_id as usize;
                let amount = if button == 0 { 1 } else { slots[i].count };
                let is_res = mt.is_result(i);
                if let Some(t) = try_remove(mt, slots, i, amount, u32::MAX, hooks.result_locked) {
                    drops.push(t);
                    if is_res {
                        (hooks.on_result_taken)(slots);
                        if button == 1 {
                            while !slots[i].is_empty() && slots[i].item_id == t.item_id {
                                match try_remove(mt, slots, i, amount, u32::MAX, hooks.result_locked) {
                                    Some(t2) => {
                                        drops.push(t2);
                                        (hooks.on_result_taken)(slots);
                                    }
                                    None => break,
                                }
                            }
                        }
                    } else {
                        (hooks.on_changed)(slots);
                    }
                }
            }
        }
        6 => {
            if slot_id < 0 || slot_id as usize >= n || carried.is_empty() {
                return drops;
            }
            let i = slot_id as usize;
            if !slots[i].is_empty() && !mt.is_result(i) {
                return drops;
            }
            let order: Vec<usize> = if button == 0 { (0..n).collect() } else { (0..n).rev().collect() };
            for pass in 0..2 {
                for &k in &order {
                    if carried.count >= carried.max_stack_size() {
                        break;
                    }
                    let s = slots[k];
                    if !s.is_empty() && can_item_quick_replace(&s, carried, true) && mt.can_drag_to(k) {
                        if pass != 0 || s.count != s.max_stack_size() {
                            let room = carried.max_stack_size() - carried.count;
                            if let Some(t) = try_remove(mt, slots, k, s.count, room as u32, hooks.result_locked) {
                                carried.count += t.count;
                            }
                        }
                    }
                }
            }
            (hooks.on_changed)(slots);
        }
        _ => {}
    }
    drops
}

/// Vanilla `broadcastChanges` after a click: the client's view is our pre-click state, overridden by
/// the slots/carried item it claims in the packet. Sends `set_slot` for every slot that differs
/// (each with a fresh state id) and `set_cursor_item` if the carried item differs; a stale state
/// id triggers `broadcastFullState` instead.
#[allow(clippy::too_many_arguments)]
pub fn sync_after_click(
    pkt: &atomic_protocol::packets::ContainerClickPacket,
    state_id: &mut i32,
    before: &[ItemStack],
    after: &[ItemStack],
    before_cursor: ItemStack,
    after_cursor: ItemStack,
    comp: Option<usize>,
) -> Vec<bytes::Bytes> {
    use atomic_protocol::packets::{encode_container_set_content, encode_container_set_slot, encode_set_cursor_item, HashedStack};
    let mut out = Vec::new();
    let stale = pkt.state_id != *state_id;
    if stale {
        *state_id = state_id.wrapping_add(1) & 0x7FFF;
        out.push(encode_container_set_content(pkt.window_id, *state_id, after, after_cursor, comp));
        return out;
    }
    let claim_of = |i: usize| -> Option<HashedStack> {
        pkt.changed_slots.iter().rev().find(|(s, _)| *s as usize == i).map(|(_, h)| *h)
    };
    for i in 0..after.len() {
        let in_sync = match claim_of(i) {
            Some(h) => h.matches(&after[i]),
            None => before.get(i).is_some_and(|b| *b == after[i]),
        };
        if !in_sync {
            *state_id = state_id.wrapping_add(1) & 0x7FFF;
            out.push(encode_container_set_slot(pkt.window_id, *state_id, i as i16, after[i], comp));
        }
    }
    let _ = before_cursor;
    if !pkt.carried.matches(&after_cursor) && !(pkt.carried == HashedStack::Empty && after_cursor.is_empty()) {
        out.push(encode_set_cursor_item(after_cursor, comp));
    }
    out
}

/// Vanilla `Inventory` index (0-8 hotbar, 9-35 main, 40 offhand) -> AtomicMC 46-slot index.
fn inv_to_container(i: usize) -> usize {
    match i {
        0..=8 => 36 + i,
        40 => 45,
        _ => i,
    }
}

/// `Inventory.placeItemBackInInventory(stack)`: stack into the selected slot / offhand / main
/// inventory, else the first free slot, else drop. Returns `(vanilla inventory slots touched,
/// leftover to drop)`.
pub fn place_item_back_in_inventory(
    inv: &mut crate::inventory::PlayerInventory,
    held_slot: u8,
    mut stack: ItemStack,
) -> (Vec<usize>, Option<ItemStack>) {
    let mut touched = Vec::new();
    while !stack.is_empty() {
        let has_space = |inv: &crate::inventory::PlayerInventory, i: usize| {
            let it = inv.slots[inv_to_container(i)];
            !it.is_empty() && it.can_stack_with(&stack) && it.count < it.max_stack_size()
        };
        let sel = held_slot as usize % 9;
        let mut target = None;
        if has_space(inv, sel) {
            target = Some(sel);
        } else if has_space(inv, 40) {
            target = Some(40);
        } else {
            target = target.or_else(|| (0..36).find(|&i| has_space(inv, i)));
        }
        if target.is_none() {
            target = (0..36).find(|&i| inv.slots[inv_to_container(i)].is_empty());
        }
        let Some(t) = target else {
            return (touched, Some(stack));
        };
        let c = inv_to_container(t);
        let cur = inv.slots[c];
        let room = stack.max_stack_size() - if cur.is_empty() { 0 } else { cur.count };
        let n = room.min(stack.count);
        if cur.is_empty() {
            let mut placed = stack;
            placed.count = n;
            inv.slots[c] = placed;
        } else {
            inv.slots[c].count += n;
        }
        stack.count -= n;
        if stack.count == 0 {
            stack = ItemStack::EMPTY;
        }
        if !touched.contains(&t) {
            touched.push(t);
        }
    }
    (touched, None)
}

/// What the client currently has for the container part of its open block-entity menu
/// (vanilla `remoteSlots` / `remoteDataSlots`).
#[derive(Debug, Clone, Default)]
pub struct MenuRemote {
    pub window_id: i32,
    pub slots: Vec<ItemStack>,
    pub data: Vec<i32>,
}

/// Container slots + data slots of an open block-entity menu (`None` for other windows).
pub fn be_menu_view(
    g: &crate::tenant::TenantInner,
    dim: atomic_world::Dimension,
    kind: &crate::inventory::OpenWindowKind,
) -> Option<(Vec<ItemStack>, Vec<i32>)> {
    use crate::inventory::{BlockEntityState as B, OpenWindowKind as K};
    let pos = match kind {
        K::Furnace { pos, .. }
        | K::Chest { pos }
        | K::ShulkerBox { pos }
        | K::BrewingStand { pos }
        | K::Hopper { pos }
        | K::Dispenser { pos } => *pos,
        _ => return None,
    };
    Some(match g.block_entities.get(&(dim, pos))? {
        B::Furnace(f) => (
            vec![f.input, f.fuel, f.output],
            vec![f.lit_time_remaining as i32, f.lit_total_time as i32, f.cook_time_spent as i32, f.cook_total_time as i32],
        ),
        B::BrewingStand(b) => (b.slots.to_vec(), vec![b.brew_time as i32, b.fuel_charges as i32]),
        B::Chest(c) | B::ShulkerBox(c) => (c.slots.to_vec(), Vec::new()),
        B::Hopper(h) => (h.slots.to_vec(), Vec::new()),
        B::Dispenser(d) => (d.slots.to_vec(), Vec::new()),
        _ => return None,
    })
}

/// Vanilla `AbstractContainerMenu.broadcastChanges` for one player's open block-entity menu:
/// send `set_slot` / `set_data` only for what changed since the client's last known state.
pub fn broadcast_changes(g: &mut crate::tenant::TenantInner, eid: i32, comp: Option<usize>) {
    use atomic_protocol::packets::{encode_container_set_data, encode_container_set_slot};
    let Some((dim, wid, view)) = g.players.get(&eid).and_then(|p| {
        let w = p.open_window.as_ref()?;
        Some((p.dimension, w.window_id, be_menu_view(g, p.dimension, &w.kind)?))
    }) else {
        return;
    };
    let _ = dim;
    let (slots, data) = view;
    let Some(p) = g.players.get_mut(&eid) else { return };
    if p.menu_remote.window_id != wid {
        // Freshly opened: the open sequence sent the full state.
        p.menu_remote = MenuRemote { window_id: wid, slots, data };
        return;
    }
    for (i, it) in slots.iter().enumerate() {
        if p.menu_remote.slots.get(i) != Some(it) {
            let sid = p.inventory.next_state_id();
            let _ = p.tx.try_send(encode_container_set_slot(wid, sid, i as i16, *it, comp));
        }
    }
    for (i, v) in data.iter().enumerate() {
        if p.menu_remote.data.get(i) != Some(v) {
            let _ = p.tx.try_send(encode_container_set_data(wid, i as i16, *v as i16, comp));
        }
    }
    p.menu_remote.slots = slots;
    p.menu_remote.data = data;
}

/// After a click, the click response already synchronised the client: adopt the current state.
pub fn adopt_remote(g: &mut crate::tenant::TenantInner, eid: i32) {
    let Some((wid, view)) = g.players.get(&eid).and_then(|p| {
        let w = p.open_window.as_ref()?;
        Some((w.window_id, be_menu_view(g, p.dimension, &w.kind)?))
    }) else {
        return;
    };
    if let Some(p) = g.players.get_mut(&eid) {
        p.menu_remote = MenuRemote { window_id: wid, slots: view.0, data: view.1 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(name: &str, n: u8) -> ItemStack {
        ItemStack::new(atomic_data::item_id_by_name(name).unwrap() as i32, n)
    }

    #[test]
    fn crafting_result_quick_move_goes_to_hotbar_end() {
        let mt = MenuType::PlayerInventory;
        let mut slots = vec![ItemStack::EMPTY; 46];
        slots[0] = st("oak_planks", 4);
        let mut carried = ItemStack::EMPTY;
        let mut drag = DragState::default();
        let mut off = ItemStack::EMPTY;
        let mut taken = 0;
        let mut hooks = ClickHooks { on_result_taken: &mut |s: &mut [ItemStack]| { taken += 1; s[0] = ItemStack::EMPTY; }, on_changed: &mut |_| {}, creative: false, result_locked: false };
        do_click(mt, &mut slots, &mut carried, &mut drag, 0, 0, 1, &mut off, &mut hooks);
        assert_eq!(slots[44].count, 4);
    }

    #[test]
    fn chest_quick_move_from_hotbar_into_slot0() {
        let mt = MenuType::Container { size: 27, shulker: false, dispenser: false };
        let mut slots = vec![ItemStack::EMPTY; 63];
        slots[54] = st("diamond", 12);
        let (mut c, mut d, mut o) = (ItemStack::EMPTY, DragState::default(), ItemStack::EMPTY);
        let mut hooks = ClickHooks { on_result_taken: &mut |_| {}, on_changed: &mut |_| {}, creative: false, result_locked: false };
        do_click(mt, &mut slots, &mut c, &mut d, 54, 0, 1, &mut o, &mut hooks);
        assert_eq!(slots[0].count, 12);
        assert!(slots[54].is_empty());
    }

    #[test]
    fn right_click_split_takes_half_rounded_up() {
        let mt = MenuType::PlayerInventory;
        let mut slots = vec![ItemStack::EMPTY; 46];
        slots[36] = st("cobblestone", 8);
        let (mut c, mut d, mut o) = (ItemStack::EMPTY, DragState::default(), ItemStack::EMPTY);
        let mut hooks = ClickHooks { on_result_taken: &mut |_| {}, on_changed: &mut |_| {}, creative: false, result_locked: false };
        do_click(mt, &mut slots, &mut c, &mut d, 36, 1, 0, &mut o, &mut hooks);
        assert_eq!((c.count, slots[36].count), (4, 4));
    }
}

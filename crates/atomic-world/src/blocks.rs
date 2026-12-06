//! Exact Minecraft Java Edition 1.21.8 (Protocol 772) Block State IDs, Loot & Redstone/Fluid helpers.
//!
//! Verified against official MC 1.21.8 extracted block registry.

use atomic_data::{
    block_def, block_def_for_state, block_flags, default_state_by_name, item_def,
    roll_block_loot, state_flags, state_to_block_id,
};
use atomic_protocol::items::{self, ItemStack};

// Core terrain & ores
pub const AIR: u16 = 0;
pub const STONE: u16 = 1;
pub const GRASS_BLOCK: u16 = 9;
pub const DIRT: u16 = 10;
pub const COBBLESTONE: u16 = 14;
pub const OAK_PLANKS: u16 = 15;
pub const SPRUCE_PLANKS: u16 = 16;
pub const BIRCH_PLANKS: u16 = 17;
pub const BEDROCK: u16 = 85;
pub const WATER: u16 = 86; // 86..=101 (86 + level 0..=15)
pub const WATER_MAX: u16 = 101;
pub const LAVA: u16 = 102; // 102..=117 (102 + level 0..=15)
pub const LAVA_MAX: u16 = 117;
pub const SAND: u16 = 118;
pub const GRAVEL: u16 = 124;
pub const GOLD_ORE: u16 = 129;
pub const IRON_ORE: u16 = 131;
pub const COAL_ORE: u16 = 133;
pub const OAK_LOG: u16 = 137;
pub const SPRUCE_LOG: u16 = 140;
pub const BIRCH_LOG: u16 = 143;
pub const OAK_LEAVES: u16 = 253; // persistent=true
pub const SPRUCE_LEAVES: u16 = 281;
pub const BIRCH_LEAVES: u16 = 309;
pub const GLASS: u16 = 562;
pub const LAPIS_ORE: u16 = 563;
pub const SHORT_GRASS: u16 = 2048;
pub const GOLD_BLOCK: u16 = 2137;
pub const TNT: u16 = 2141;
pub const OBSIDIAN: u16 = 2400;
pub const TORCH: u16 = 2401;
pub const CHEST: u16 = 3019;
pub const DIAMOND_ORE: u16 = 4338;
pub const DIAMOND_BLOCK: u16 = 4340;
pub const CRAFTING_TABLE: u16 = 4341;
pub const WHEAT_BASE: u16 = 4342; // 4342..=4349 (age 0..=7)
pub const WHEAT_MAX: u16 = 4349;
pub const FARMLAND_DRY: u16 = 4350;
pub const FARMLAND_WET: u16 = 4357;
pub const FURNACE_LIT: u16 = 4358;
pub const FURNACE_UNLIT: u16 = 4359;
pub const REDSTONE_ORE: u16 = 5913;
pub const SNOW_BLOCK: u16 = 5959;
pub const CLAY: u16 = 5977;
pub const SUGAR_CANE: u16 = 5978;
pub const NETHERRACK: u16 = 6028;
pub const SOUL_SAND: u16 = 6029;
pub const GLOWSTONE: u16 = 6042;
pub const NETHER_PORTAL_X: u16 = 6043;
pub const NETHER_PORTAL_Z: u16 = 6044;
pub const END_STONE: u16 = 8199;
pub const COPPER_ORE: u16 = 24002;
pub const DEEPSLATE: u16 = 25997;
pub const OAK_SAPLING: u16 = 29;
pub const END_PORTAL: u16 = 8190;
pub const END_PORTAL_FRAME: u16 = 8195;
pub const WHITE_BED: u16 = 1734; // 1731..=1746
pub const IRON_BLOCK: u16 = 2138;
pub const COAL_BLOCK: u16 = 11634;
pub const EMERALD_ORE: u16 = 8295;
pub const EMERALD_BLOCK: u16 = 8449;
pub const LAPIS_BLOCK: u16 = 565;
pub const BOOKSHELF: u16 = 2142;
pub const ENCHANTING_TABLE: u16 = 8173;
pub const STONE_BRICKS: u16 = 6780;
pub const BRICKS: u16 = 2139;
pub const OAK_FENCE: u16 = 6027;
pub const LADDER: u16 = 4751;
pub const OAK_PRESSURE_PLATE: u16 = 5893;
pub const STICKY_PISTON: u16 = 2041;
pub const ANVIL: u16 = 9916;
pub const WHITE_WOOL: u16 = 2093;
pub const HAY_BLOCK: u16 = 11615;

// Redstone exact ranges (Protocol 772 / MC 1.21.8)
pub const REDSTONE_WIRE_MIN: u16 = 3042;
pub const REDSTONE_WIRE_MAX: u16 = 4337;
pub const REDSTONE_WIRE_DEFAULT: u16 = 4202; // all none, power=0
pub const REDSTONE_TORCH_LIT: u16 = 5916;
pub const REDSTONE_TORCH_UNLIT: u16 = 5917;
pub const REDSTONE_BLOCK: u16 = 10032;
pub const LEVER_MIN: u16 = 5802;
pub const LEVER_MAX: u16 = 5825;
pub const LEVER_FLOOR_UNPOWERED: u16 = 5803;
pub const LEVER_FLOOR_POWERED: u16 = 5802;
pub const STONE_BUTTON_MIN: u16 = 5926;
pub const STONE_BUTTON_MAX: u16 = 5949;
pub const STONE_BUTTON_FLOOR_UNPOWERED: u16 = 5927;
pub const STONE_BUTTON_FLOOR_POWERED: u16 = 5926;
pub const REPEATER_MIN: u16 = 6060;
pub const REPEATER_MAX: u16 = 6123;
pub const REPEATER_DEFAULT: u16 = 6063; // delay=1, north, unlocked, unpowered
pub const REDSTONE_LAMP_LIT: u16 = 8201;
pub const REDSTONE_LAMP_UNLIT: u16 = 8202;
pub const PISTON_EXTENDED_MIN: u16 = 2057;
pub const PISTON_EXTENDED_MAX: u16 = 2062;
pub const PISTON_UNEXTENDED_MIN: u16 = 2063;
pub const PISTON_UNEXTENDED_MAX: u16 = 2068;
pub const PISTON_DEFAULT: u16 = 2063; // north, unextended
pub const PISTON_HEAD_BASE: u16 = 2069;
pub const OAK_DOOR_MIN: u16 = 4686;
pub const OAK_DOOR_MAX: u16 = 4749;
pub const OAK_DOOR_LOWER_CLOSED: u16 = 4697;
pub const OAK_DOOR_LOWER_OPEN: u16 = 4695;
pub const OAK_DOOR_UPPER_CLOSED: u16 = 4689;
pub const OAK_DOOR_UPPER_OPEN: u16 = 4687;

#[inline]
pub const fn is_air(state: u16) -> bool {
    state == AIR
}

#[inline]
pub const fn is_water(state: u16) -> bool {
    state >= WATER && state <= WATER_MAX
}

#[inline]
pub const fn water_level(state: u16) -> Option<u8> {
    if is_water(state) {
        Some((state - WATER) as u8)
    } else {
        None
    }
}

#[inline]
pub const fn water_state(level: u8) -> u16 {
    WATER + (if level > 15 { 15 } else { level }) as u16
}

#[inline]
pub const fn is_lava(state: u16) -> bool {
    state >= LAVA && state <= LAVA_MAX
}

#[inline]
pub const fn lava_level(state: u16) -> Option<u8> {
    if is_lava(state) {
        Some((state - LAVA) as u8)
    } else {
        None
    }
}

#[inline]
pub const fn lava_state(level: u8) -> u16 {
    LAVA + (if level > 15 { 15 } else { level }) as u16
}

#[inline]
pub const fn is_fluid(state: u16) -> bool {
    is_water(state) || is_lava(state)
}

#[inline]
pub fn is_portal(state: u16) -> bool {
    (state_flags(state) & block_flags::PORTAL) != 0
}

#[inline]
pub fn is_bed(state: u16) -> bool {
    (state_flags(state) & block_flags::BED) != 0
}

/// Vanilla experience points dropped when breaking any ore/sculk/spawner block in survival mode (`atomic_data`).
#[inline]
pub fn block_xp_reward(state: u16) -> i32 {
    let b = block_def_for_state(state);
    if b.xp_max == 0 {
        0
    } else {
        ((b.xp_min as i32) + (b.xp_max as i32)) / 2
    }
}

#[inline]
pub fn is_replaceable_by_fluid(state: u16) -> bool {
    state == AIR
        || (state_flags(state) & block_flags::REPLACEABLE) != 0 && !is_fluid(state)
        || state == TORCH
        || is_redstone_wire(state)
        || (state >= WHEAT_BASE && state <= WHEAT_MAX)
}

#[inline]
pub fn is_breakable(state: u16) -> bool {
    state != AIR
        && !is_fluid(state)
        && !is_portal(state)
        && block_def_for_state(state).hardness >= 0.0
}

#[inline]
pub fn is_blast_proof(state: u16) -> bool {
    let b = block_def_for_state(state);
    b.hardness < 0.0 || b.blast_resistance >= 100.0 || is_fluid(state) || is_portal(state)
}

#[inline]
pub fn is_gravity_block(state: u16) -> bool {
    (state_flags(state) & block_flags::GRAVITY) != 0
}

#[inline]
pub fn is_furnace(state: u16) -> bool {
    block_def_for_state(state).name == "furnace"
}

#[inline]
pub fn is_blast_furnace(state: u16) -> bool {
    block_def_for_state(state).name == "blast_furnace"
}

#[inline]
pub fn is_smoker(state: u16) -> bool {
    block_def_for_state(state).name == "smoker"
}

#[inline]
pub fn is_brewing_stand(state: u16) -> bool {
    block_def_for_state(state).name == "brewing_stand"
}

#[inline]
pub fn is_enchanting_table(state: u16) -> bool {
    block_def_for_state(state).name == "enchanting_table"
}

#[inline]
pub fn is_anvil(state: u16) -> bool {
    matches!(
        block_def_for_state(state).name,
        "anvil" | "chipped_anvil" | "damaged_anvil"
    )
}

#[inline]
pub fn is_stonecutter(state: u16) -> bool {
    block_def_for_state(state).name == "stonecutter"
}

#[inline]
pub fn is_smithing_table(state: u16) -> bool {
    block_def_for_state(state).name == "smithing_table"
}

#[inline]
pub fn is_chest(state: u16) -> bool {
    matches!(
        block_def_for_state(state).name,
        "chest" | "trapped_chest" | "barrel"
    )
}

#[inline]
pub fn is_ender_chest(state: u16) -> bool {
    block_def_for_state(state).name == "ender_chest"
}

#[inline]
pub fn is_hopper(state: u16) -> bool {
    block_def_for_state(state).name == "hopper"
}

#[inline]
pub fn is_observer(state: u16) -> bool {
    block_def_for_state(state).name == "observer"
}

#[inline]
pub fn is_comparator(state: u16) -> bool {
    block_def_for_state(state).name == "comparator"
}

#[inline]
pub fn state_block_id(state: u16) -> u16 {
    state_to_block_id(state)
}

#[inline]
pub const fn is_redstone_wire(state: u16) -> bool {
    state >= REDSTONE_WIRE_MIN && state <= REDSTONE_WIRE_MAX
}

/// Exact MC 1.21.8 redstone_wire state encoder (`conn`: 0=up, 1=side, 2=none; `power`: 0..=15).
#[inline]
pub const fn redstone_wire_state(power: u8, north: u8, south: u8, east: u8, west: u8) -> u16 {
    let p = (if power > 15 { 15 } else { power }) as u16;
    let e = (east % 3) as u16;
    let n = (north % 3) as u16;
    let s = (south % 3) as u16;
    let w = (west % 3) as u16;
    REDSTONE_WIRE_MIN + ((((e * 3 + n) * 16 + p) * 3 + s) * 3 + w)
}

#[inline]
pub const fn redstone_wire_power(state: u16) -> Option<u8> {
    if !is_redstone_wire(state) {
        return None;
    }
    let idx = state - REDSTONE_WIRE_MIN;
    Some(((idx / 9) % 16) as u8)
}

#[inline]
pub const fn is_lever(state: u16) -> bool {
    state >= LEVER_MIN && state <= LEVER_MAX
}

#[inline]
pub const fn lever_powered(state: u16) -> bool {
    is_lever(state) && ((state - LEVER_MIN) % 2 == 0)
}

#[inline]
pub const fn toggle_lever(state: u16) -> u16 {
    if !is_lever(state) {
        return state;
    }
    if lever_powered(state) {
        state + 1
    } else {
        state - 1
    }
}

#[inline]
pub const fn is_stone_button(state: u16) -> bool {
    state >= STONE_BUTTON_MIN && state <= STONE_BUTTON_MAX
}

#[inline]
pub const fn button_powered(state: u16) -> bool {
    is_stone_button(state) && ((state - STONE_BUTTON_MIN) % 2 == 0)
}

#[inline]
pub const fn set_button_powered(state: u16, powered: bool) -> u16 {
    if !is_stone_button(state) {
        return state;
    }
    let base = state - ((state - STONE_BUTTON_MIN) % 2);
    if powered {
        base
    } else {
        base + 1
    }
}

#[inline]
pub const fn is_repeater(state: u16) -> bool {
    state >= REPEATER_MIN && state <= REPEATER_MAX
}

/// Returns `(delay_1_to_4, facing_0n_1s_2w_3e, locked, powered)`.
#[inline]
pub const fn repeater_decode(state: u16) -> Option<(u8, u8, bool, bool)> {
    if !is_repeater(state) {
        return None;
    }
    let idx = state - REPEATER_MIN;
    let powered = (idx % 2) == 0;
    let locked = ((idx / 2) % 2) == 0;
    let facing = ((idx / 4) % 4) as u8;
    let delay = ((idx / 16) + 1) as u8;
    Some((delay, facing, locked, powered))
}

#[inline]
pub const fn repeater_encode(delay: u8, facing: u8, locked: bool, powered: bool) -> u16 {
    let d = (if delay < 1 { 1 } else if delay > 4 { 4 } else { delay } - 1) as u16;
    let f = (facing % 4) as u16;
    let l = if locked { 0u16 } else { 1u16 };
    let p = if powered { 0u16 } else { 1u16 };
    REPEATER_MIN + d * 16 + f * 4 + l * 2 + p
}

#[inline]
pub const fn is_oak_door(state: u16) -> bool {
    state >= OAK_DOOR_MIN && state <= OAK_DOOR_MAX
}

#[inline]
pub const fn oak_door_open(state: u16) -> bool {
    if !is_oak_door(state) {
        return false;
    }
    // States cycle: powered(0=true,1=false), open(0=true,1=false) in lowest 2 bits
    (((state - OAK_DOOR_MIN) / 2) % 2) == 0
}

#[inline]
pub const fn set_oak_door_open(state: u16, open: bool, powered: bool) -> u16 {
    if !is_oak_door(state) {
        return state;
    }
    let base = state - ((state - OAK_DOOR_MIN) % 4);
    let o = if open { 0 } else { 2 };
    let p = if powered { 0 } else { 1 };
    base + o + p
}

#[inline]
pub const fn is_piston(state: u16) -> bool {
    state >= PISTON_EXTENDED_MIN && state <= PISTON_UNEXTENDED_MAX
}

#[inline]
pub const fn piston_extended(state: u16) -> bool {
    state >= PISTON_EXTENDED_MIN && state <= PISTON_EXTENDED_MAX
}

pub const STICKY_PISTON_EXTENDED_MIN: u16 = 2035;
pub const STICKY_PISTON_EXTENDED_MAX: u16 = 2040;
pub const STICKY_PISTON_UNEXTENDED_MIN: u16 = 2041;
pub const STICKY_PISTON_UNEXTENDED_MAX: u16 = 2046;

#[inline]
pub const fn is_sticky_piston(state: u16) -> bool {
    state >= STICKY_PISTON_EXTENDED_MIN && state <= STICKY_PISTON_UNEXTENDED_MAX
}

#[inline]
pub const fn sticky_piston_extended(state: u16) -> bool {
    state >= STICKY_PISTON_EXTENDED_MIN && state <= STICKY_PISTON_EXTENDED_MAX
}

pub const OBSERVER_MIN: u16 = 13573;
pub const OBSERVER_MAX: u16 = 13584;

/// Decode Observer `(facing_dir 0..6 = N,E,S,W,U,D, powered: bool)`.
#[inline]
pub const fn observer_decode(state: u16) -> Option<(u8, bool)> {
    if state < OBSERVER_MIN || state > OBSERVER_MAX {
        return None;
    }
    let idx = state - OBSERVER_MIN;
    Some(((idx / 2) as u8, (idx % 2) == 0))
}

#[inline]
pub const fn observer_encode(dir: u8, powered: bool) -> u16 {
    OBSERVER_MIN + ((dir % 6) as u16) * 2 + if powered { 0 } else { 1 }
}

pub const COMPARATOR_MIN: u16 = 9984;
pub const COMPARATOR_MAX: u16 = 9999;

/// Decode Comparator `(facing 0..4 = N,S,W,E, subtract: bool, powered: bool)`.
#[inline]
pub const fn comparator_decode(state: u16) -> Option<(u8, bool, bool)> {
    if state < COMPARATOR_MIN || state > COMPARATOR_MAX {
        return None;
    }
    let idx = state - COMPARATOR_MIN;
    let powered = (idx % 2) == 0;
    let subtract = ((idx / 2) % 2) == 1;
    let facing = ((idx / 4) % 4) as u8;
    Some((facing, subtract, powered))
}

#[inline]
pub const fn comparator_encode(facing: u8, subtract: bool, powered: bool) -> u16 {
    COMPARATOR_MIN
        + ((facing % 4) as u16) * 4
        + if subtract { 2 } else { 0 }
        + if powered { 0 } else { 1 }
}

/// Solid opaque block capable of conducting strong redstone power (`atomic_data` O(1) bitflag).
#[inline]
pub fn is_solid_conductor(state: u16) -> bool {
    (state_flags(state) & block_flags::REDSTONE_CONDUCTOR) != 0
}

/// Solid collision block across ALL 27,946 MC 1.21.8 states (`atomic_data` O(1) bitflag).
#[inline]
pub fn is_solid_collision(state: u16) -> bool {
    (state_flags(state) & block_flags::SOLID) != 0 && !is_fluid(state) && !is_portal(state)
}

/// Evaluate ALL 1,023 official MC 1.21.8 block loot tables respecting tool tier, Silk Touch, and Fortune!
pub fn roll_block_survival_drops(state: u16, held: ItemStack, rng_seed: u64) -> Vec<ItemStack> {
    let silk = held.enchant_level_by_name("silk_touch") > 0;
    let fortune = held.enchant_level_by_name("fortune");
    roll_block_loot(state, held.item_id.max(0) as u16, silk, fortune, rng_seed)
        .into_iter()
        .map(|(id, cnt)| ItemStack::new(id as i32, cnt))
        .collect()
}

/// Backwards-compatible wrapper for legacy callers.
pub fn block_survival_drop(state: u16, pickaxe_tier: u8) -> Option<(i32, u8)> {
    let tool = match pickaxe_tier {
        1 => items::WOODEN_PICKAXE,
        2 => items::STONE_PICKAXE,
        3 => items::IRON_PICKAXE,
        4.. => items::DIAMOND_PICKAXE,
        _ => 0,
    };
    let drops = roll_block_loot(state, tool as u16, false, 0, state as u64);
    drops.first().map(|&(id, cnt)| (id as i32, cnt))
}

/// Convert ANY of the 1,416 MC 1.21.8 held item IDs to its placed block state (`atomic_data`).
#[inline]
pub fn item_to_placed_block(item_id: i32) -> Option<u16> {
    if item_id <= 0 {
        return None;
    }
    let bid = item_def(item_id as u16).placed_block;
    if bid == u16::MAX {
        None
    } else {
        Some(block_def(bid).default_state)
    }
}

pub fn block_from_hotbar_slot(slot: u8) -> u16 {
    match slot % 9 {
        0 => COBBLESTONE,
        1 => OAK_PLANKS,
        2 => STONE,
        3 => DIRT,
        4 => GLASS,
        5 => SAND,
        6 => OAK_LOG,
        7 => GOLD_BLOCK,
        8 => DIAMOND_BLOCK,
        _ => COBBLESTONE,
    }
}

/// O(log N) lookup across ALL 1,105 official MC 1.21.8 block names (plus friendly aliases & `[...]` stripping)!
pub fn block_from_name(name: &str) -> Option<u16> {
    let base = name.split('[').next().unwrap_or(name);
    let clean = base.strip_prefix("minecraft:").unwrap_or(base);
    let aliased = match clean {
        "grass" => "grass_block",
        "cobble" => "cobblestone",
        "planks" => "oak_planks",
        "log" => "oak_log",
        "leaves" => "oak_leaves",
        "snow" => "snow_block",
        "redstone" => "redstone_wire",
        "bed" => "white_bed",
        other => other,
    };
    default_state_by_name(aliased)
}

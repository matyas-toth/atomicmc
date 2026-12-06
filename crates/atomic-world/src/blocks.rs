//! Exact Minecraft Java Edition 1.21.8 (Protocol 772) Block State IDs, Loot & Redstone/Fluid helpers.
//!
//! Verified against official MC 1.21.8 extracted block registry.

use atomic_protocol::items;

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
pub const fn is_portal(state: u16) -> bool {
    state == NETHER_PORTAL_X || state == NETHER_PORTAL_Z || state == END_PORTAL
}

#[inline]
pub const fn is_bed(state: u16) -> bool {
    state >= 1731 && state <= 1746
}

/// Vanilla experience points dropped when breaking an ore block in survival mode.
#[inline]
pub const fn block_xp_reward(state: u16) -> i32 {
    match state {
        COAL_ORE => 1,
        REDSTONE_ORE | 5912 => 3,
        LAPIS_ORE => 3,
        DIAMOND_ORE | EMERALD_ORE => 5,
        _ => 0,
    }
}

#[inline]
pub const fn is_replaceable_by_fluid(state: u16) -> bool {
    state == AIR
        || state == SHORT_GRASS
        || state == TORCH
        || is_redstone_wire(state)
        || (state >= WHEAT_BASE && state <= WHEAT_MAX)
}

#[inline]
pub const fn is_breakable(state: u16) -> bool {
    state != AIR && state != BEDROCK && !is_fluid(state) && !is_portal(state)
}

#[inline]
pub const fn is_blast_proof(state: u16) -> bool {
    state == BEDROCK || state == OBSIDIAN || is_fluid(state) || is_portal(state)
}

#[inline]
pub const fn is_gravity_block(state: u16) -> bool {
    state == SAND || state == GRAVEL
}

#[inline]
pub const fn is_furnace(state: u16) -> bool {
    state >= 4358 && state <= 4365
}

#[inline]
pub const fn is_chest(state: u16) -> bool {
    state >= 3018 && state <= 3041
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

/// Solid opaque block capable of conducting strong redstone power.
#[inline]
pub const fn is_solid_conductor(state: u16) -> bool {
    !is_air(state)
        && !is_fluid(state)
        && !is_redstone_wire(state)
        && !is_lever(state)
        && !is_stone_button(state)
        && !is_repeater(state)
        && !is_oak_door(state)
        && !is_portal(state)
        && state != GLASS
        && state != TORCH
        && state != REDSTONE_TORCH_LIT
        && state != REDSTONE_TORCH_UNLIT
        && state != SHORT_GRASS
        && state != SUGAR_CANE
        && !(state >= WHEAT_BASE && state <= WHEAT_MAX)
}

#[inline]
pub const fn is_solid_collision(state: u16) -> bool {
    !is_air(state)
        && !is_fluid(state)
        && !is_portal(state)
        && state != SHORT_GRASS
        && state != TORCH
        && state != REDSTONE_TORCH_LIT
        && state != REDSTONE_TORCH_UNLIT
        && !is_redstone_wire(state)
        && !(state >= WHEAT_BASE && state <= WHEAT_MAX)
}

/// Vanilla survival block loot table respecting tool harvest tier (0=hand, 1=wood, 2=stone, 3=iron, 4=diamond).
pub fn block_survival_drop(state: u16, pickaxe_tier: u8) -> Option<(i32, u8)> {
    match state {
        STONE => (pickaxe_tier >= 1).then_some((items::COBBLESTONE, 1)),
        COBBLESTONE => (pickaxe_tier >= 1).then_some((items::COBBLESTONE, 1)),
        DEEPSLATE => (pickaxe_tier >= 1).then_some((items::COBBLESTONE, 1)),
        GRASS_BLOCK | DIRT | FARMLAND_DRY..=FARMLAND_WET => Some((items::DIRT, 1)),
        OAK_PLANKS => Some((items::OAK_PLANKS, 1)),
        SPRUCE_PLANKS => Some((items::SPRUCE_PLANKS, 1)),
        BIRCH_PLANKS => Some((items::BIRCH_PLANKS, 1)),
        OAK_LOG => Some((items::OAK_LOG, 1)),
        SPRUCE_LOG => Some((items::SPRUCE_LOG, 1)),
        BIRCH_LOG => Some((items::BIRCH_LOG, 1)),
        SAND => Some((items::SAND, 1)),
        GRAVEL => Some((items::GRAVEL, 1)),
        COAL_ORE => (pickaxe_tier >= 1).then_some((items::COAL, 1)),
        IRON_ORE => (pickaxe_tier >= 2).then_some((items::RAW_IRON, 1)),
        GOLD_ORE => (pickaxe_tier >= 3).then_some((items::RAW_GOLD, 1)),
        DIAMOND_ORE => (pickaxe_tier >= 3).then_some((items::DIAMOND, 1)),
        EMERALD_ORE => (pickaxe_tier >= 3).then_some((items::EMERALD, 1)),
        LAPIS_ORE => (pickaxe_tier >= 2).then_some((items::LAPIS_LAZULI, 4)),
        REDSTONE_ORE | 5912 => (pickaxe_tier >= 3).then_some((items::REDSTONE, 4)),
        OBSIDIAN => (pickaxe_tier >= 4).then_some((items::OBSIDIAN, 1)),
        IRON_BLOCK => (pickaxe_tier >= 2).then_some((items::IRON_BLOCK, 1)),
        GOLD_BLOCK => (pickaxe_tier >= 3).then_some((items::GOLD_BLOCK, 1)),
        DIAMOND_BLOCK => (pickaxe_tier >= 3).then_some((items::DIAMOND_BLOCK, 1)),
        COAL_BLOCK => (pickaxe_tier >= 1).then_some((items::COAL_BLOCK, 1)),
        EMERALD_BLOCK => (pickaxe_tier >= 3).then_some((items::EMERALD_BLOCK, 1)),
        LAPIS_BLOCK => (pickaxe_tier >= 2).then_some((items::LAPIS_BLOCK, 1)),
        STONE_BRICKS => (pickaxe_tier >= 1).then_some((items::STONE_BRICKS, 1)),
        BRICKS => (pickaxe_tier >= 1).then_some((items::BRICKS, 1)),
        BOOKSHELF => Some((items::BOOK, 3)),
        ENCHANTING_TABLE => (pickaxe_tier >= 1).then_some((items::ENCHANTING_TABLE, 1)),
        ANVIL..=9919 => (pickaxe_tier >= 1).then_some((items::ANVIL, 1)),
        WHITE_WOOL => Some((items::WHITE_WOOL, 1)),
        HAY_BLOCK | 11614..=11616 => Some((items::HAY_BLOCK, 1)),
        OAK_SAPLING | 30 => Some((items::OAK_SAPLING, 1)),
        OAK_FENCE | 5996..=6027 => Some((items::OAK_FENCE, 1)),
        LADDER | 4750..=4757 => Some((items::LADDER, 1)),
        OAK_PRESSURE_PLATE | 5892 => Some((items::OAK_PRESSURE_PLATE, 1)),
        s if is_bed(s) => Some((items::WHITE_BED, 1)),
        CRAFTING_TABLE => Some((items::CRAFTING_TABLE, 1)),
        s if is_furnace(s) => (pickaxe_tier >= 1).then_some((items::FURNACE, 1)),
        s if is_chest(s) => Some((items::CHEST, 1)),
        TORCH => Some((items::TORCH, 1)),
        REDSTONE_TORCH_LIT | REDSTONE_TORCH_UNLIT => Some((items::REDSTONE_TORCH, 1)),
        REDSTONE_BLOCK => (pickaxe_tier >= 1).then_some((items::REDSTONE_BLOCK, 1)),
        REDSTONE_LAMP_LIT | REDSTONE_LAMP_UNLIT => Some((items::REDSTONE_LAMP, 1)),
        TNT => Some((items::TNT, 1)),
        NETHERRACK => (pickaxe_tier >= 1).then_some((items::NETHERRACK, 1)),
        SOUL_SAND => Some((items::SOUL_SAND, 1)),
        GLOWSTONE => Some((items::GLOWSTONE_DUST, 3)),
        END_STONE => (pickaxe_tier >= 1).then_some((items::END_STONE, 1)),
        SUGAR_CANE => Some((items::SUGAR_CANE, 1)),
        WHEAT_MAX => Some((items::WHEAT, 1)),
        WHEAT_BASE..=4348 => Some((items::WHEAT_SEEDS, 1)),
        s if is_redstone_wire(s) => Some((items::REDSTONE, 1)),
        s if is_lever(s) => Some((items::LEVER, 1)),
        s if is_stone_button(s) => Some((items::STONE_BUTTON, 1)),
        s if is_repeater(s) => Some((items::REPEATER, 1)),
        s if is_piston(s) => Some((items::PISTON, 1)),
        s if is_oak_door(s) => Some((items::OAK_DOOR, 1)),
        _ => None,
    }
}

/// Convert a held item ID to the block state placed on right-click (`USE_ITEM_ON`).
pub fn item_to_placed_block(item_id: i32) -> Option<u16> {
    match item_id {
        items::STONE => Some(STONE),
        items::GRASS_BLOCK => Some(GRASS_BLOCK),
        items::DIRT => Some(DIRT),
        items::COBBLESTONE => Some(COBBLESTONE),
        items::OAK_PLANKS => Some(OAK_PLANKS),
        items::SPRUCE_PLANKS => Some(SPRUCE_PLANKS),
        items::BIRCH_PLANKS => Some(BIRCH_PLANKS),
        items::SAND => Some(SAND),
        items::GRAVEL => Some(GRAVEL),
        items::OAK_LOG => Some(OAK_LOG),
        items::SPRUCE_LOG => Some(SPRUCE_LOG),
        items::BIRCH_LOG => Some(BIRCH_LOG),
        items::GLASS => Some(GLASS),
        items::OBSIDIAN => Some(OBSIDIAN),
        items::TORCH => Some(TORCH),
        items::CHEST => Some(CHEST),
        items::CRAFTING_TABLE => Some(CRAFTING_TABLE),
        items::FURNACE => Some(FURNACE_UNLIT),
        items::NETHERRACK => Some(NETHERRACK),
        items::SOUL_SAND => Some(SOUL_SAND),
        items::GLOWSTONE => Some(GLOWSTONE),
        items::END_STONE => Some(END_STONE),
        items::REDSTONE => Some(REDSTONE_WIRE_DEFAULT),
        items::REDSTONE_TORCH => Some(REDSTONE_TORCH_LIT),
        items::REDSTONE_BLOCK => Some(REDSTONE_BLOCK),
        items::REPEATER => Some(REPEATER_DEFAULT),
        items::PISTON => Some(PISTON_DEFAULT),
        items::LEVER => Some(LEVER_FLOOR_UNPOWERED),
        items::STONE_BUTTON => Some(STONE_BUTTON_FLOOR_UNPOWERED),
        items::TNT => Some(TNT),
        items::REDSTONE_LAMP => Some(REDSTONE_LAMP_UNLIT),
        items::OAK_DOOR => Some(OAK_DOOR_LOWER_CLOSED),
        items::WATER_BUCKET => Some(WATER),
        items::LAVA_BUCKET => Some(LAVA),
        items::WHEAT_SEEDS => Some(WHEAT_BASE),
        items::SUGAR_CANE => Some(SUGAR_CANE),
        items::OAK_SAPLING => Some(OAK_SAPLING),
        items::IRON_BLOCK => Some(IRON_BLOCK),
        items::GOLD_BLOCK => Some(GOLD_BLOCK),
        items::DIAMOND_BLOCK => Some(DIAMOND_BLOCK),
        items::COAL_BLOCK => Some(COAL_BLOCK),
        items::EMERALD_BLOCK => Some(EMERALD_BLOCK),
        items::LAPIS_BLOCK => Some(LAPIS_BLOCK),
        items::BOOKSHELF => Some(BOOKSHELF),
        items::ENCHANTING_TABLE => Some(ENCHANTING_TABLE),
        items::STONE_BRICKS => Some(STONE_BRICKS),
        items::BRICKS => Some(BRICKS),
        items::OAK_FENCE => Some(OAK_FENCE),
        items::LADDER => Some(LADDER),
        items::OAK_PRESSURE_PLATE => Some(OAK_PRESSURE_PLATE),
        items::STICKY_PISTON => Some(STICKY_PISTON),
        items::ANVIL => Some(ANVIL),
        items::WHITE_WOOL => Some(WHITE_WOOL),
        items::HAY_BLOCK => Some(HAY_BLOCK),
        items::WHITE_BED => Some(WHITE_BED),
        _ => None,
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

pub fn block_from_name(name: &str) -> Option<u16> {
    let base = name.split('[').next().unwrap_or(name);
    let clean = base.strip_prefix("minecraft:").unwrap_or(base);
    match clean {
        "air" => Some(AIR),
        "stone" => Some(STONE),
        "grass_block" | "grass" => Some(GRASS_BLOCK),
        "dirt" => Some(DIRT),
        "cobblestone" | "cobble" => Some(COBBLESTONE),
        "oak_planks" | "planks" => Some(OAK_PLANKS),
        "spruce_planks" => Some(SPRUCE_PLANKS),
        "birch_planks" => Some(BIRCH_PLANKS),
        "bedrock" => Some(BEDROCK),
        "water" => Some(WATER),
        "lava" => Some(LAVA),
        "sand" => Some(SAND),
        "gravel" => Some(GRAVEL),
        "gold_ore" => Some(GOLD_ORE),
        "iron_ore" => Some(IRON_ORE),
        "coal_ore" => Some(COAL_ORE),
        "diamond_ore" => Some(DIAMOND_ORE),
        "redstone_ore" => Some(REDSTONE_ORE),
        "lapis_ore" => Some(LAPIS_ORE),
        "copper_ore" => Some(COPPER_ORE),
        "oak_log" | "log" => Some(OAK_LOG),
        "spruce_log" => Some(SPRUCE_LOG),
        "birch_log" => Some(BIRCH_LOG),
        "oak_leaves" | "leaves" => Some(OAK_LEAVES),
        "glass" => Some(GLASS),
        "obsidian" => Some(OBSIDIAN),
        "gold_block" => Some(GOLD_BLOCK),
        "tnt" => Some(TNT),
        "torch" => Some(TORCH),
        "chest" => Some(CHEST),
        "crafting_table" => Some(CRAFTING_TABLE),
        "furnace" => Some(FURNACE_UNLIT),
        "diamond_block" => Some(DIAMOND_BLOCK),
        "snow_block" | "snow" => Some(SNOW_BLOCK),
        "clay" => Some(CLAY),
        "sugar_cane" => Some(SUGAR_CANE),
        "netherrack" => Some(NETHERRACK),
        "soul_sand" => Some(SOUL_SAND),
        "glowstone" => Some(GLOWSTONE),
        "nether_portal" => Some(NETHER_PORTAL_X),
        "end_stone" => Some(END_STONE),
        "deepslate" => Some(DEEPSLATE),
        "redstone_wire" | "redstone" => Some(REDSTONE_WIRE_DEFAULT),
        "redstone_torch" => Some(REDSTONE_TORCH_LIT),
        "redstone_block" => Some(REDSTONE_BLOCK),
        "lever" => Some(LEVER_FLOOR_UNPOWERED),
        "stone_button" => Some(STONE_BUTTON_FLOOR_UNPOWERED),
        "repeater" => Some(REPEATER_DEFAULT),
        "redstone_lamp" => Some(REDSTONE_LAMP_UNLIT),
        "piston" => Some(PISTON_DEFAULT),
        "oak_door" => Some(OAK_DOOR_LOWER_CLOSED),
        "farmland" => Some(FARMLAND_WET),
        "wheat" => Some(WHEAT_BASE),
        "oak_sapling" => Some(OAK_SAPLING),
        "end_portal" => Some(END_PORTAL),
        "end_portal_frame" => Some(END_PORTAL_FRAME),
        "white_bed" | "bed" => Some(WHITE_BED),
        "iron_block" => Some(IRON_BLOCK),
        "coal_block" => Some(COAL_BLOCK),
        "emerald_ore" => Some(EMERALD_ORE),
        "emerald_block" => Some(EMERALD_BLOCK),
        "lapis_block" => Some(LAPIS_BLOCK),
        "bookshelf" => Some(BOOKSHELF),
        "enchanting_table" => Some(ENCHANTING_TABLE),
        "stone_bricks" => Some(STONE_BRICKS),
        "bricks" => Some(BRICKS),
        "oak_fence" => Some(OAK_FENCE),
        "ladder" => Some(LADDER),
        "oak_pressure_plate" => Some(OAK_PRESSURE_PLATE),
        "sticky_piston" => Some(STICKY_PISTON),
        "anvil" => Some(ANVIL),
        "white_wool" | "wool" => Some(WHITE_WOOL),
        "hay_block" => Some(HAY_BLOCK),
        _ => None,
    }
}

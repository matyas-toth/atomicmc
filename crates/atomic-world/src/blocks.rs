//! Exact Minecraft Java Edition 1.21.8 block state IDs.

pub const AIR: u16 = 0;
pub const STONE: u16 = 1;
pub const GRASS_BLOCK: u16 = 9;
pub const DIRT: u16 = 10;
pub const COBBLESTONE: u16 = 14;
pub const OAK_PLANKS: u16 = 15;
pub const BEDROCK: u16 = 85;
pub const WATER: u16 = 86;
pub const SAND: u16 = 118;
pub const GRAVEL: u16 = 124;
pub const IRON_ORE: u16 = 131;
pub const COAL_ORE: u16 = 133;
pub const OAK_LOG: u16 = 137;
pub const OAK_LEAVES: u16 = 277;
pub const GLASS: u16 = 562;
pub const GOLD_BLOCK: u16 = 2137;
pub const TORCH: u16 = 2401;
pub const CHEST: u16 = 3018;
pub const DIAMOND_BLOCK: u16 = 4340;
pub const SNOW_BLOCK: u16 = 5959;
pub const DEEPSLATE: u16 = 25965;

#[inline]
pub const fn is_air(state: u16) -> bool {
    state == AIR
}

#[inline]
pub const fn is_breakable(state: u16) -> bool {
    state != AIR && state != BEDROCK && state != WATER
}

#[inline]
pub const fn is_gravity_block(state: u16) -> bool {
    state == SAND || state == GRAVEL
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
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    match clean {
        "air" => Some(AIR),
        "stone" => Some(STONE),
        "grass_block" | "grass" => Some(GRASS_BLOCK),
        "dirt" => Some(DIRT),
        "cobblestone" | "cobble" => Some(COBBLESTONE),
        "oak_planks" | "planks" => Some(OAK_PLANKS),
        "bedrock" => Some(BEDROCK),
        "water" => Some(WATER),
        "sand" => Some(SAND),
        "gravel" => Some(GRAVEL),
        "iron_ore" => Some(IRON_ORE),
        "coal_ore" => Some(COAL_ORE),
        "oak_log" | "log" => Some(OAK_LOG),
        "oak_leaves" | "leaves" => Some(OAK_LEAVES),
        "glass" => Some(GLASS),
        "gold_block" => Some(GOLD_BLOCK),
        "torch" => Some(TORCH),
        "chest" => Some(CHEST),
        "diamond_block" => Some(DIAMOND_BLOCK),
        "snow_block" | "snow" => Some(SNOW_BLOCK),
        "deepslate" => Some(DEEPSLATE),
        _ => None,
    }
}

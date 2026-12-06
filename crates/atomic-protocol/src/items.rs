//! Exact Minecraft Java Edition 1.21.8 (Protocol 772) Item IDs, Food, Weapon, Armor & Tool tables.
//!
//! Verified 1:1 against official MC 1.21.8 `minecraft:item` registry.
//! Globally immutable static lookup tables -> 0 bytes RAM per tenant.

pub const AIR: i32 = 0;
pub const STONE: i32 = 1;
pub const GRASS_BLOCK: i32 = 27;
pub const DIRT: i32 = 28;
pub const COBBLESTONE: i32 = 35;
pub const OAK_PLANKS: i32 = 36;
pub const SPRUCE_PLANKS: i32 = 37;
pub const BIRCH_PLANKS: i32 = 38;
pub const OAK_SAPLING: i32 = 49;
pub const SAND: i32 = 59;
pub const GRAVEL: i32 = 63;
pub const COAL_ORE: i32 = 64;
pub const IRON_ORE: i32 = 66;
pub const GOLD_ORE: i32 = 70;
pub const DIAMOND_ORE: i32 = 78;
pub const COAL_BLOCK: i32 = 83;
pub const IRON_BLOCK: i32 = 90;
pub const GOLD_BLOCK: i32 = 92;
pub const DIAMOND_BLOCK: i32 = 93;
pub const OAK_LOG: i32 = 134;
pub const SPRUCE_LOG: i32 = 135;
pub const BIRCH_LOG: i32 = 136;
pub const GLASS: i32 = 195;
pub const LAPIS_BLOCK: i32 = 197;
pub const WHITE_WOOL: i32 = 213;
pub const SUGAR_CANE: i32 = 256;
pub const BRICKS: i32 = 304;
pub const BOOKSHELF: i32 = 305;
pub const OBSIDIAN: i32 = 309;
pub const TORCH: i32 = 310;
pub const CHEST: i32 = 319;
pub const CRAFTING_TABLE: i32 = 320;
pub const FURNACE: i32 = 322;
pub const LADDER: i32 = 323;
pub const OAK_FENCE: i32 = 332;
pub const NETHERRACK: i32 = 347;
pub const SOUL_SAND: i32 = 348;
pub const GLOWSTONE: i32 = 354;
pub const STONE_BRICKS: i32 = 362;
pub const ENCHANTING_TABLE: i32 = 404;
pub const END_STONE: i32 = 406;
pub const EMERALD_BLOCK: i32 = 411;
pub const ANVIL: i32 = 449;
pub const HAY_BLOCK: i32 = 475;

// Redstone & Utility (exact MC 1.21.8 protocol IDs)
pub const REDSTONE: i32 = 688;
pub const REDSTONE_TORCH: i32 = 689;
pub const REDSTONE_BLOCK: i32 = 690;
pub const REPEATER: i32 = 691;
pub const PISTON: i32 = 693;
pub const STICKY_PISTON: i32 = 694;
pub const LEVER: i32 = 703;
pub const TNT: i32 = 710;
pub const REDSTONE_LAMP: i32 = 711;
pub const STONE_BUTTON: i32 = 713;
pub const OAK_PRESSURE_PLATE: i32 = 731;
pub const OAK_DOOR: i32 = 744;

// Materials & Combat
pub const FLINT_AND_STEEL: i32 = 855;
pub const APPLE: i32 = 857;
pub const BOW: i32 = 858;
pub const ARROW: i32 = 859;
pub const COAL: i32 = 860;
pub const CHARCOAL: i32 = 861;
pub const DIAMOND: i32 = 862;
pub const EMERALD: i32 = 863;
pub const LAPIS_LAZULI: i32 = 864;
pub const RAW_IRON: i32 = 867;
pub const IRON_INGOT: i32 = 868;
pub const RAW_GOLD: i32 = 871;
pub const GOLD_INGOT: i32 = 872;
pub const NETHERITE_INGOT: i32 = 873;

// Tools: Sword / Shovel / Pickaxe / Axe / Hoe (Wood, Stone, Gold, Iron, Diamond, Netherite)
pub const WOODEN_SWORD: i32 = 875;
pub const WOODEN_SHOVEL: i32 = 876;
pub const WOODEN_PICKAXE: i32 = 877;
pub const WOODEN_AXE: i32 = 878;
pub const WOODEN_HOE: i32 = 879;
pub const STONE_SWORD: i32 = 880;
pub const STONE_SHOVEL: i32 = 881;
pub const STONE_PICKAXE: i32 = 882;
pub const STONE_AXE: i32 = 883;
pub const STONE_HOE: i32 = 884;
pub const GOLDEN_SWORD: i32 = 885;
pub const GOLDEN_SHOVEL: i32 = 886;
pub const GOLDEN_PICKAXE: i32 = 887;
pub const GOLDEN_AXE: i32 = 888;
pub const IRON_SWORD: i32 = 890;
pub const IRON_SHOVEL: i32 = 891;
pub const IRON_PICKAXE: i32 = 892;
pub const IRON_AXE: i32 = 893;
pub const IRON_HOE: i32 = 894;
pub const DIAMOND_SWORD: i32 = 895;
pub const DIAMOND_SHOVEL: i32 = 896;
pub const DIAMOND_PICKAXE: i32 = 897;
pub const DIAMOND_AXE: i32 = 898;
pub const DIAMOND_HOE: i32 = 899;
pub const NETHERITE_SWORD: i32 = 900;
pub const NETHERITE_PICKAXE: i32 = 902;
pub const NETHERITE_AXE: i32 = 903;

pub const STICK: i32 = 905;
pub const STRING: i32 = 907;
pub const FEATHER: i32 = 908;
pub const GUNPOWDER: i32 = 909;
pub const WHEAT_SEEDS: i32 = 910;
pub const WHEAT: i32 = 911;
pub const BREAD: i32 = 912;

// Armor: Leather / Iron / Diamond / Gold
pub const LEATHER_HELMET: i32 = 913;
pub const LEATHER_CHESTPLATE: i32 = 914;
pub const LEATHER_LEGGINGS: i32 = 915;
pub const LEATHER_BOOTS: i32 = 916;
pub const IRON_HELMET: i32 = 921;
pub const IRON_CHESTPLATE: i32 = 922;
pub const IRON_LEGGINGS: i32 = 923;
pub const IRON_BOOTS: i32 = 924;
pub const DIAMOND_HELMET: i32 = 925;
pub const DIAMOND_CHESTPLATE: i32 = 926;
pub const DIAMOND_LEGGINGS: i32 = 927;
pub const DIAMOND_BOOTS: i32 = 928;
pub const GOLDEN_HELMET: i32 = 929;
pub const GOLDEN_CHESTPLATE: i32 = 930;
pub const GOLDEN_LEGGINGS: i32 = 931;
pub const GOLDEN_BOOTS: i32 = 932;

pub const FLINT: i32 = 937;
pub const PORKCHOP: i32 = 938;
pub const COOKED_PORKCHOP: i32 = 939;
pub const GOLDEN_APPLE: i32 = 941;
pub const BUCKET: i32 = 967;
pub const WATER_BUCKET: i32 = 968;
pub const LAVA_BUCKET: i32 = 969;
pub const LEATHER: i32 = 972;
pub const BRICK: i32 = 980;
pub const CLAY_BALL: i32 = 981;
pub const PAPER: i32 = 983;
pub const BOOK: i32 = 984;
pub const SLIME_BALL: i32 = 985;
pub const COMPASS: i32 = 989;
pub const CLOCK: i32 = 1009;
pub const GLOWSTONE_DUST: i32 = 1011;
pub const BONE_MEAL: i32 = 1037;
pub const BONE: i32 = 1038;
pub const SUGAR: i32 = 1039;
pub const WHITE_BED: i32 = 1041;
pub const SHEARS: i32 = 1060;
pub const BEEF: i32 = 1065;
pub const COOKED_BEEF: i32 = 1066;
pub const CHICKEN: i32 = 1067;
pub const COOKED_CHICKEN: i32 = 1068;
pub const ROTTEN_FLESH: i32 = 1069;
pub const ENDER_PEARL: i32 = 1070;
pub const BLAZE_ROD: i32 = 1071;
pub const SPIDER_EYE: i32 = 1077;
pub const BLAZE_POWDER: i32 = 1079;
pub const ENDER_EYE: i32 = 1083;
pub const MUTTON: i32 = 1212;
pub const COOKED_MUTTON: i32 = 1213;
pub const SHIELD: i32 = 1243;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemStack {
    pub item_id: i32,
    pub count: u8,
}

impl ItemStack {
    pub const EMPTY: Self = Self {
        item_id: 0,
        count: 0,
    };

    #[inline]
    pub const fn new(item_id: i32, count: u8) -> Self {
        if item_id <= 0 || count == 0 {
            Self::EMPTY
        } else {
            Self { item_id, count }
        }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.item_id <= 0 || self.count == 0
    }

    #[inline]
    pub fn max_stack_size(&self) -> u8 {
        max_stack_size(self.item_id)
    }
}

pub fn max_stack_size(item_id: i32) -> u8 {
    match item_id {
        WOODEN_SWORD..=NETHERITE_AXE
        | LEATHER_HELMET..=GOLDEN_BOOTS
        | BOW
        | SHIELD
        | SHEARS
        | WHITE_BED
        | FLINT_AND_STEEL
        | WATER_BUCKET
        | LAVA_BUCKET => 1,
        BUCKET | ENDER_PEARL => 16,
        _ => 64,
    }
}

/// Vanilla melee attack damage (Java Edition 1.21.8).
pub fn attack_damage(item_id: i32) -> f32 {
    match item_id {
        WOODEN_SWORD | GOLDEN_SWORD => 4.0,
        STONE_SWORD => 5.0,
        IRON_SWORD => 6.0,
        DIAMOND_SWORD => 7.0,
        NETHERITE_SWORD => 8.0,
        WOODEN_AXE | GOLDEN_AXE => 7.0,
        STONE_AXE | IRON_AXE | DIAMOND_AXE => 9.0,
        NETHERITE_AXE => 10.0,
        WOODEN_PICKAXE | GOLDEN_PICKAXE => 2.0,
        STONE_PICKAXE => 3.0,
        IRON_PICKAXE => 4.0,
        DIAMOND_PICKAXE => 5.0,
        NETHERITE_PICKAXE => 6.0,
        WOODEN_SHOVEL | GOLDEN_SHOVEL => 2.5,
        STONE_SHOVEL => 3.5,
        IRON_SHOVEL => 4.5,
        DIAMOND_SHOVEL => 5.5,
        _ => 1.0,
    }
}

/// Vanilla 1.9+ attack recharge duration in ticks (20 / attack_speed).
pub fn attack_cooldown_ticks(item_id: i32) -> f32 {
    match item_id {
        WOODEN_SWORD | STONE_SWORD | GOLDEN_SWORD | IRON_SWORD | DIAMOND_SWORD | NETHERITE_SWORD => {
            12.5 // 1.6 attacks/sec
        }
        WOODEN_AXE | STONE_AXE => 25.0, // 0.8/sec
        IRON_AXE => 22.2,               // 0.9/sec
        GOLDEN_AXE | DIAMOND_AXE | NETHERITE_AXE => 20.0, // 1.0/sec
        WOODEN_PICKAXE | STONE_PICKAXE | GOLDEN_PICKAXE | IRON_PICKAXE | DIAMOND_PICKAXE
        | NETHERITE_PICKAXE => 16.6, // 1.2/sec
        WOODEN_SHOVEL | STONE_SHOVEL | GOLDEN_SHOVEL | IRON_SHOVEL | DIAMOND_SHOVEL => 20.0,
        _ => 5.0, // 4.0/sec (hand / items)
    }
}

/// Armor slot index in player inventory (`5`=head, `6`=chest, `7`=legs, `8`=feet).
pub fn armor_slot_index(item_id: i32) -> Option<usize> {
    match item_id {
        LEATHER_HELMET | IRON_HELMET | DIAMOND_HELMET | GOLDEN_HELMET => Some(5),
        LEATHER_CHESTPLATE | IRON_CHESTPLATE | DIAMOND_CHESTPLATE | GOLDEN_CHESTPLATE => Some(6),
        LEATHER_LEGGINGS | IRON_LEGGINGS | DIAMOND_LEGGINGS | GOLDEN_LEGGINGS => Some(7),
        LEATHER_BOOTS | IRON_BOOTS | DIAMOND_BOOTS | GOLDEN_BOOTS => Some(8),
        _ => None,
    }
}

/// Vanilla armor (defense_points, toughness).
pub fn armor_stats(item_id: i32) -> (f32, f32) {
    match item_id {
        LEATHER_HELMET => (1.0, 0.0),
        LEATHER_CHESTPLATE => (3.0, 0.0),
        LEATHER_LEGGINGS => (2.0, 0.0),
        LEATHER_BOOTS => (1.0, 0.0),
        GOLDEN_HELMET => (2.0, 0.0),
        GOLDEN_CHESTPLATE => (5.0, 0.0),
        GOLDEN_LEGGINGS => (3.0, 0.0),
        GOLDEN_BOOTS => (1.0, 0.0),
        IRON_HELMET => (2.0, 0.0),
        IRON_CHESTPLATE => (6.0, 0.0),
        IRON_LEGGINGS => (5.0, 0.0),
        IRON_BOOTS => (2.0, 0.0),
        DIAMOND_HELMET => (3.0, 2.0),
        DIAMOND_CHESTPLATE => (8.0, 2.0),
        DIAMOND_LEGGINGS => (6.0, 2.0),
        DIAMOND_BOOTS => (3.0, 2.0),
        _ => (0.0, 0.0),
    }
}

/// Vanilla food (nutrition points, saturation restored).
pub fn food_stats(item_id: i32) -> Option<(i32, f32)> {
    match item_id {
        APPLE => Some((4, 2.4)),
        GOLDEN_APPLE => Some((4, 9.6)),
        BREAD => Some((5, 6.0)),
        PORKCHOP | BEEF => Some((3, 1.8)),
        MUTTON | CHICKEN => Some((2, 1.2)),
        COOKED_PORKCHOP | COOKED_BEEF => Some((8, 12.8)),
        COOKED_MUTTON => Some((6, 9.6)),
        COOKED_CHICKEN => Some((6, 7.2)),
        ROTTEN_FLESH => Some((4, 0.8)),
        SPIDER_EYE => Some((2, 3.2)),
        _ => None,
    }
}

/// Vanilla furnace fuel burn duration in ticks (20 ticks/sec; 200 ticks = 1 smelted item).
pub fn fuel_burn_ticks(item_id: i32) -> Option<u16> {
    match item_id {
        LAVA_BUCKET => Some(20_000),
        COAL_BLOCK => Some(16_000),
        BLAZE_ROD => Some(2400),
        COAL | CHARCOAL => Some(1600),
        OAK_LOG | SPRUCE_LOG | BIRCH_LOG | OAK_PLANKS | SPRUCE_PLANKS | BIRCH_PLANKS
        | CRAFTING_TABLE | CHEST | BOOKSHELF | OAK_FENCE | LADDER | OAK_PRESSURE_PLATE => {
            Some(300)
        }
        WOODEN_SWORD | WOODEN_PICKAXE | WOODEN_AXE | WOODEN_SHOVEL | WOODEN_HOE | OAK_DOOR
        | BOW => Some(200),
        STICK | OAK_SAPLING | WHITE_WOOL => Some(100),
        _ => None,
    }
}

/// Pickaxe harvest tier: 0=hand, 1=wood/gold, 2=stone, 3=iron, 4=diamond/netherite.
pub fn pickaxe_tier(item_id: i32) -> u8 {
    match item_id {
        WOODEN_PICKAXE | GOLDEN_PICKAXE => 1,
        STONE_PICKAXE => 2,
        IRON_PICKAXE => 3,
        DIAMOND_PICKAXE | NETHERITE_PICKAXE => 4,
        _ => 0,
    }
}

pub fn is_hoe(item_id: i32) -> bool {
    matches!(item_id, WOODEN_HOE | STONE_HOE | IRON_HOE | DIAMOND_HOE)
}

pub fn item_from_name(name: &str) -> Option<i32> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    match clean {
        "stone" => Some(STONE),
        "grass_block" => Some(GRASS_BLOCK),
        "dirt" => Some(DIRT),
        "cobblestone" | "cobble" => Some(COBBLESTONE),
        "oak_planks" | "planks" => Some(OAK_PLANKS),
        "spruce_planks" => Some(SPRUCE_PLANKS),
        "birch_planks" => Some(BIRCH_PLANKS),
        "oak_sapling" | "sapling" => Some(OAK_SAPLING),
        "sand" => Some(SAND),
        "gravel" => Some(GRAVEL),
        "coal_block" => Some(COAL_BLOCK),
        "iron_block" => Some(IRON_BLOCK),
        "gold_block" => Some(GOLD_BLOCK),
        "diamond_block" => Some(DIAMOND_BLOCK),
        "oak_log" | "log" => Some(OAK_LOG),
        "spruce_log" => Some(SPRUCE_LOG),
        "birch_log" => Some(BIRCH_LOG),
        "glass" => Some(GLASS),
        "lapis_block" => Some(LAPIS_BLOCK),
        "white_wool" | "wool" => Some(WHITE_WOOL),
        "sugar_cane" => Some(SUGAR_CANE),
        "bricks" => Some(BRICKS),
        "bookshelf" => Some(BOOKSHELF),
        "obsidian" => Some(OBSIDIAN),
        "torch" => Some(TORCH),
        "chest" => Some(CHEST),
        "crafting_table" => Some(CRAFTING_TABLE),
        "furnace" => Some(FURNACE),
        "ladder" => Some(LADDER),
        "oak_fence" => Some(OAK_FENCE),
        "netherrack" => Some(NETHERRACK),
        "soul_sand" => Some(SOUL_SAND),
        "glowstone" => Some(GLOWSTONE),
        "stone_bricks" => Some(STONE_BRICKS),
        "enchanting_table" => Some(ENCHANTING_TABLE),
        "end_stone" => Some(END_STONE),
        "emerald_block" => Some(EMERALD_BLOCK),
        "anvil" => Some(ANVIL),
        "hay_block" => Some(HAY_BLOCK),
        "redstone" => Some(REDSTONE),
        "redstone_torch" => Some(REDSTONE_TORCH),
        "redstone_block" => Some(REDSTONE_BLOCK),
        "repeater" => Some(REPEATER),
        "piston" => Some(PISTON),
        "sticky_piston" => Some(STICKY_PISTON),
        "lever" => Some(LEVER),
        "stone_button" => Some(STONE_BUTTON),
        "oak_pressure_plate" => Some(OAK_PRESSURE_PLATE),
        "tnt" => Some(TNT),
        "redstone_lamp" => Some(REDSTONE_LAMP),
        "oak_door" => Some(OAK_DOOR),
        "flint_and_steel" => Some(FLINT_AND_STEEL),
        "apple" => Some(APPLE),
        "golden_apple" => Some(GOLDEN_APPLE),
        "bow" => Some(BOW),
        "arrow" => Some(ARROW),
        "shield" => Some(SHIELD),
        "coal" => Some(COAL),
        "charcoal" => Some(CHARCOAL),
        "diamond" => Some(DIAMOND),
        "emerald" => Some(EMERALD),
        "lapis_lazuli" => Some(LAPIS_LAZULI),
        "raw_iron" => Some(RAW_IRON),
        "iron_ingot" => Some(IRON_INGOT),
        "raw_gold" => Some(RAW_GOLD),
        "gold_ingot" => Some(GOLD_INGOT),
        "netherite_ingot" => Some(NETHERITE_INGOT),
        "wooden_sword" => Some(WOODEN_SWORD),
        "wooden_shovel" => Some(WOODEN_SHOVEL),
        "wooden_pickaxe" => Some(WOODEN_PICKAXE),
        "wooden_axe" => Some(WOODEN_AXE),
        "wooden_hoe" => Some(WOODEN_HOE),
        "stone_sword" => Some(STONE_SWORD),
        "stone_shovel" => Some(STONE_SHOVEL),
        "stone_pickaxe" => Some(STONE_PICKAXE),
        "stone_axe" => Some(STONE_AXE),
        "stone_hoe" => Some(STONE_HOE),
        "golden_sword" => Some(GOLDEN_SWORD),
        "golden_shovel" => Some(GOLDEN_SHOVEL),
        "golden_pickaxe" => Some(GOLDEN_PICKAXE),
        "golden_axe" => Some(GOLDEN_AXE),
        "iron_sword" => Some(IRON_SWORD),
        "iron_shovel" => Some(IRON_SHOVEL),
        "iron_pickaxe" => Some(IRON_PICKAXE),
        "iron_axe" => Some(IRON_AXE),
        "iron_hoe" => Some(IRON_HOE),
        "diamond_sword" => Some(DIAMOND_SWORD),
        "diamond_shovel" => Some(DIAMOND_SHOVEL),
        "diamond_pickaxe" => Some(DIAMOND_PICKAXE),
        "diamond_axe" => Some(DIAMOND_AXE),
        "diamond_hoe" => Some(DIAMOND_HOE),
        "netherite_sword" => Some(NETHERITE_SWORD),
        "netherite_pickaxe" => Some(NETHERITE_PICKAXE),
        "netherite_axe" => Some(NETHERITE_AXE),
        "stick" => Some(STICK),
        "string" => Some(STRING),
        "feather" => Some(FEATHER),
        "gunpowder" => Some(GUNPOWDER),
        "wheat_seeds" => Some(WHEAT_SEEDS),
        "wheat" => Some(WHEAT),
        "bread" => Some(BREAD),
        "leather_helmet" => Some(LEATHER_HELMET),
        "leather_chestplate" => Some(LEATHER_CHESTPLATE),
        "leather_leggings" => Some(LEATHER_LEGGINGS),
        "leather_boots" => Some(LEATHER_BOOTS),
        "golden_helmet" => Some(GOLDEN_HELMET),
        "golden_chestplate" => Some(GOLDEN_CHESTPLATE),
        "golden_leggings" => Some(GOLDEN_LEGGINGS),
        "golden_boots" => Some(GOLDEN_BOOTS),
        "iron_helmet" => Some(IRON_HELMET),
        "iron_chestplate" => Some(IRON_CHESTPLATE),
        "iron_leggings" => Some(IRON_LEGGINGS),
        "iron_boots" => Some(IRON_BOOTS),
        "diamond_helmet" => Some(DIAMOND_HELMET),
        "diamond_chestplate" => Some(DIAMOND_CHESTPLATE),
        "diamond_leggings" => Some(DIAMOND_LEGGINGS),
        "diamond_boots" => Some(DIAMOND_BOOTS),
        "flint" => Some(FLINT),
        "porkchop" => Some(PORKCHOP),
        "cooked_porkchop" => Some(COOKED_PORKCHOP),
        "bucket" => Some(BUCKET),
        "water_bucket" => Some(WATER_BUCKET),
        "lava_bucket" => Some(LAVA_BUCKET),
        "leather" => Some(LEATHER),
        "brick" => Some(BRICK),
        "clay_ball" => Some(CLAY_BALL),
        "paper" => Some(PAPER),
        "book" => Some(BOOK),
        "slime_ball" => Some(SLIME_BALL),
        "compass" => Some(COMPASS),
        "clock" => Some(CLOCK),
        "glowstone_dust" => Some(GLOWSTONE_DUST),
        "bone_meal" => Some(BONE_MEAL),
        "bone" => Some(BONE),
        "sugar" => Some(SUGAR),
        "white_bed" | "bed" => Some(WHITE_BED),
        "shears" => Some(SHEARS),
        "beef" => Some(BEEF),
        "cooked_beef" | "steak" => Some(COOKED_BEEF),
        "chicken" => Some(CHICKEN),
        "cooked_chicken" => Some(COOKED_CHICKEN),
        "mutton" => Some(MUTTON),
        "cooked_mutton" => Some(COOKED_MUTTON),
        "rotten_flesh" => Some(ROTTEN_FLESH),
        "ender_pearl" => Some(ENDER_PEARL),
        "blaze_rod" => Some(BLAZE_ROD),
        "spider_eye" => Some(SPIDER_EYE),
        "blaze_powder" => Some(BLAZE_POWDER),
        "ender_eye" => Some(ENDER_EYE),
        _ => None,
    }
}

pub fn item_name(item_id: i32) -> &'static str {
    match item_id {
        STONE => "stone",
        GRASS_BLOCK => "grass_block",
        DIRT => "dirt",
        COBBLESTONE => "cobblestone",
        OAK_PLANKS => "oak_planks",
        SPRUCE_PLANKS => "spruce_planks",
        BIRCH_PLANKS => "birch_planks",
        OAK_SAPLING => "oak_sapling",
        SAND => "sand",
        GRAVEL => "gravel",
        OAK_LOG => "oak_log",
        SPRUCE_LOG => "spruce_log",
        BIRCH_LOG => "birch_log",
        GLASS => "glass",
        OBSIDIAN => "obsidian",
        TORCH => "torch",
        CHEST => "chest",
        CRAFTING_TABLE => "crafting_table",
        FURNACE => "furnace",
        NETHERRACK => "netherrack",
        SOUL_SAND => "soul_sand",
        GLOWSTONE => "glowstone",
        END_STONE => "end_stone",
        REDSTONE => "redstone",
        REDSTONE_TORCH => "redstone_torch",
        REDSTONE_BLOCK => "redstone_block",
        REPEATER => "repeater",
        PISTON => "piston",
        STICKY_PISTON => "sticky_piston",
        LEVER => "lever",
        STONE_BUTTON => "stone_button",
        TNT => "tnt",
        REDSTONE_LAMP => "redstone_lamp",
        OAK_DOOR => "oak_door",
        FLINT_AND_STEEL => "flint_and_steel",
        APPLE => "apple",
        GOLDEN_APPLE => "golden_apple",
        BOW => "bow",
        ARROW => "arrow",
        SHIELD => "shield",
        COAL => "coal",
        CHARCOAL => "charcoal",
        DIAMOND => "diamond",
        EMERALD => "emerald",
        LAPIS_LAZULI => "lapis_lazuli",
        RAW_IRON => "raw_iron",
        IRON_INGOT => "iron_ingot",
        RAW_GOLD => "raw_gold",
        GOLD_INGOT => "gold_ingot",
        NETHERITE_INGOT => "netherite_ingot",
        WOODEN_SWORD => "wooden_sword",
        WOODEN_PICKAXE => "wooden_pickaxe",
        WOODEN_AXE => "wooden_axe",
        STONE_SWORD => "stone_sword",
        STONE_PICKAXE => "stone_pickaxe",
        STONE_AXE => "stone_axe",
        IRON_SWORD => "iron_sword",
        IRON_PICKAXE => "iron_pickaxe",
        IRON_AXE => "iron_axe",
        DIAMOND_SWORD => "diamond_sword",
        DIAMOND_PICKAXE => "diamond_pickaxe",
        DIAMOND_AXE => "diamond_axe",
        NETHERITE_SWORD => "netherite_sword",
        STICK => "stick",
        STRING => "string",
        FEATHER => "feather",
        GUNPOWDER => "gunpowder",
        WHEAT => "wheat",
        WHEAT_SEEDS => "wheat_seeds",
        BREAD => "bread",
        PORKCHOP => "porkchop",
        COOKED_PORKCHOP => "cooked_porkchop",
        BUCKET => "bucket",
        WATER_BUCKET => "water_bucket",
        LAVA_BUCKET => "lava_bucket",
        BONE => "bone",
        BONE_MEAL => "bone_meal",
        LEATHER => "leather",
        WHITE_WOOL => "white_wool",
        WHITE_BED => "white_bed",
        BEEF => "beef",
        COOKED_BEEF => "cooked_beef",
        CHICKEN => "chicken",
        COOKED_CHICKEN => "cooked_chicken",
        MUTTON => "mutton",
        COOKED_MUTTON => "cooked_mutton",
        ROTTEN_FLESH => "rotten_flesh",
        ENDER_PEARL => "ender_pearl",
        ENDER_EYE => "ender_eye",
        _ => "item",
    }
}

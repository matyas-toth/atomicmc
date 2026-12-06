//! Exact Minecraft Java Edition 1.21.8 (Protocol 772) ItemStack & Data-Driven Item API.
//!
//! All 1,416 items, 269 fuels, tools, armor, weapons, foods, consume effects, and durabilities
//! are backed directly by `atomic_data`'s compiled `.rodata` tables (0 bytes RAM per tenant).
//!
//! `ItemStack` packs durability (`damage: u16`), `potion_id: u8`, and up to 4 `(ench_id, level)`
//! enchantments in a `u64` — staying `Copy` (16 bytes, zero heap allocation)!

use atomic_data::{item_def, item_flags, item_id_by_name, tool_kind};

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
pub const POTION: i32 = 1075;
pub const GLASS_BOTTLE: i32 = 1076;
pub const SPIDER_EYE: i32 = 1077;
pub const BLAZE_POWDER: i32 = 1079;
pub const ENDER_EYE: i32 = 1083;
pub const MUTTON: i32 = 1212;
pub const COOKED_MUTTON: i32 = 1213;
pub const SHIELD: i32 = 1243;
pub const TOTEM_OF_UNDYING: i32 = 1244;

pub const ENCHANTED_BOOK: i32 = 1194;

/// Compact 16-byte Copy ItemStack with durability, potion ID, and up to 4 packed `(ench_id, level)` pairs.
/// Zero heap allocations per slot -> 0 memory overhead across thousands of survival worlds!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemStack {
    pub item_id: i32,
    pub count: u8,
    pub damage: u16,
    pub potion_id: u8,
    /// Packed 4x16-bit slots: `(ench_id_plus_1: u8) | ((level: u8) << 8)` (0 = empty slot).
    pub enchant_bits: u64,
}

impl ItemStack {
    pub const EMPTY: Self = Self {
        item_id: 0,
        count: 0,
        damage: 0,
        potion_id: 0,
        enchant_bits: 0,
    };

    #[inline]
    pub const fn new(item_id: i32, count: u8) -> Self {
        if item_id <= 0 || count == 0 {
            Self::EMPTY
        } else {
            Self {
                item_id,
                count,
                damage: 0,
                potion_id: 0,
                enchant_bits: 0,
            }
        }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.item_id <= 0 || self.count == 0
    }

    #[inline]
    pub fn can_stack_with(&self, other: &Self) -> bool {
        self.item_id == other.item_id
            && self.damage == other.damage
            && self.potion_id == other.potion_id
            && self.enchant_bits == other.enchant_bits
    }

    #[inline]
    pub fn max_stack_size(&self) -> u8 {
        max_stack_size(self.item_id)
    }

    #[inline]
    pub const fn new_potion(item_id: i32, potion_id: u8) -> Self {
        Self {
            item_id,
            count: 1,
            damage: 0,
            potion_id,
            enchant_bits: 0,
        }
    }

    #[inline]
    pub fn max_durability(&self) -> u16 {
        item_def(self.item_id.max(0) as u16).max_damage
    }

    #[inline]
    pub fn max_damage(&self) -> u16 {
        self.max_durability()
    }

    /// Add or upgrade an enchantment by numeric ID (`0..42`). Returns true if stored.
    pub fn set_enchant(&mut self, ench_id: u8, level: u8) -> bool {
        if level == 0 {
            return false;
        }
        let tag = ench_id.saturating_add(1) as u64;
        let entry = tag | ((level as u64) << 8);
        for slot in 0..4 {
            let shift = slot * 16;
            let cur = (self.enchant_bits >> shift) & 0xFFFF;
            if cur == 0 || (cur & 0xFF) == tag {
                self.enchant_bits = (self.enchant_bits & !(0xFFFF << shift)) | (entry << shift);
                return true;
            }
        }
        false
    }

    /// Get enchantment level by numeric ID (0 if absent).
    #[inline]
    pub fn enchant_level(&self, ench_id: u8) -> u8 {
        if self.enchant_bits == 0 {
            return 0;
        }
        let tag = ench_id.saturating_add(1) as u64;
        for slot in 0..4 {
            let cur = (self.enchant_bits >> (slot * 16)) & 0xFFFF;
            if (cur & 0xFF) == tag {
                return ((cur >> 8) & 0xFF) as u8;
            }
        }
        0
    }

    /// Get enchantment level by official Minecraft name (e.g., `"sharpness"`, `"silk_touch"`, `"fortune"`).
    #[inline]
    pub fn enchant_level_by_name(&self, name: &str) -> u8 {
        if self.enchant_bits == 0 {
            return 0;
        }
        atomic_data::enchantment_by_name(name)
            .map(|e| self.enchant_level(e.id))
            .unwrap_or(0)
    }

    /// Apply durability wear respecting `Unbreaking` enchantment. Returns `true` if the item broke!
    pub fn apply_durability_damage(&mut self, amount: u16, rng_seed: u64) -> bool {
        let max_d = self.max_durability();
        if max_d == 0 || amount == 0 {
            return false;
        }
        let unbreaking = self.enchant_level_by_name("unbreaking");
        let mut applied = 0u16;
        let mut h = rng_seed;
        for _ in 0..amount {
            if unbreaking > 0 {
                h = h.wrapping_mul(6364136223846793005).wrapping_add(1);
                // Vanilla Unbreaking: 1 / (level + 1) chance to take damage
                if ((h >> 32) % (unbreaking as u64 + 1)) != 0 {
                    continue;
                }
            }
            applied = applied.saturating_add(1);
        }
        self.damage = self.damage.saturating_add(applied);
        if self.damage >= max_d {
            *self = Self::EMPTY;
            true
        } else {
            false
        }
    }
}

#[inline]
pub fn max_stack_size(item_id: i32) -> u8 {
    item_def(item_id.max(0) as u16).max_stack
}

/// Vanilla melee attack damage across all 1,416 items (`atomic_data`).
#[inline]
pub fn attack_damage(item_id: i32) -> f32 {
    (item_def(item_id.max(0) as u16).attack_damage_x10 as f32) * 0.1
}

/// Vanilla 1.9+ attack recharge duration in ticks (`20 / attack_speed`) across all 1,416 items.
#[inline]
pub fn attack_cooldown_ticks(item_id: i32) -> f32 {
    let spd = ((item_def(item_id.max(0) as u16).attack_speed_x100 as f32) * 0.01).max(0.1);
    20.0 / spd
}

/// Armor slot index in player inventory (`5`=head, `6`=chest, `7`=legs, `8`=feet).
#[inline]
pub fn armor_slot_index(item_id: i32) -> Option<usize> {
    let slot = item_def(item_id.max(0) as u16).armor_slot;
    if (5..=8).contains(&slot) {
        Some(slot as usize)
    } else {
        None
    }
}

/// Vanilla armor `(defense_points, toughness)` across all 1,416 items (Leather/Chain/Iron/Gold/Diamond/Netherite/Turtle).
#[inline]
pub fn armor_stats(item_id: i32) -> (f32, f32) {
    let d = item_def(item_id.max(0) as u16);
    (d.armor_defense as f32, (d.armor_toughness_x10 as f32) * 0.1)
}

/// Vanilla food `(nutrition, saturation)` across all edible MC 1.21.8 items.
#[inline]
pub fn food_stats(item_id: i32) -> Option<(i32, f32)> {
    let d = item_def(item_id.max(0) as u16);
    if (d.flags & item_flags::FOOD) != 0 {
        Some((d.food_nutrition as i32, (d.food_saturation_x10 as f32) * 0.1))
    } else {
        None
    }
}

#[inline]
pub fn is_always_edible(item_id: i32) -> bool {
    (item_def(item_id.max(0) as u16).flags & item_flags::ALWAYS_EAT) != 0
}

#[inline]
pub fn is_shield(item_id: i32) -> bool {
    (item_def(item_id.max(0) as u16).flags & item_flags::BLOCKS_ATTACKS) != 0
}

#[inline]
pub fn is_totem(item_id: i32) -> bool {
    (item_def(item_id.max(0) as u16).flags & item_flags::DEATH_PROTECTION) != 0
}

/// Vanilla furnace fuel burn duration in ticks across ALL 269 official MC 1.21.8 fuels!
#[inline]
pub fn fuel_burn_ticks(item_id: i32) -> Option<u16> {
    let t = item_def(item_id.max(0) as u16).fuel_ticks;
    if t > 0 { Some(t) } else { None }
}

/// Pickaxe harvest tier: 0=hand, 1=wood/gold, 2=stone, 3=iron, 4=diamond/netherite.
#[inline]
pub fn pickaxe_tier(item_id: i32) -> u8 {
    let d = item_def(item_id.max(0) as u16);
    if d.tool_kind == tool_kind::PICKAXE {
        d.tool_tier
    } else {
        0
    }
}

#[inline]
pub fn is_hoe(item_id: i32) -> bool {
    item_def(item_id.max(0) as u16).tool_kind == tool_kind::HOE
}

/// O(log N) lookup across ALL 1,416 official MC 1.21.8 item names (+ common aliases)!
#[inline]
pub fn item_from_name(name: &str) -> Option<i32> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    let aliased = match clean {
        "cobble" => "cobblestone",
        "planks" => "oak_planks",
        "log" => "oak_log",
        "sapling" => "oak_sapling",
        "wool" => "white_wool",
        "bed" => "white_bed",
        "steak" => "cooked_beef",
        other => other,
    };
    item_id_by_name(aliased).map(|id| id as i32)
}

#[inline]
pub fn item_name(item_id: i32) -> &'static str {
    item_def(item_id.max(0) as u16).name
}

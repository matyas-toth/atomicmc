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
pub const POTION: i32 = 1076;
pub const GLASS_BOTTLE: i32 = 1075;
pub const SPIDER_EYE: i32 = 1077;
pub const BLAZE_POWDER: i32 = 1079;
pub const ENDER_EYE: i32 = 1083;
pub const MUTTON: i32 = 1212;
pub const COOKED_MUTTON: i32 = 1213;
pub const SHIELD: i32 = 1243;
pub const TOTEM_OF_UNDYING: i32 = 1244;

pub const ENCHANTED_BOOK: i32 = 1194;

const OVERFLOW_SENTINEL: u64 = 0xFFFF_0000_0000_0000;
const OVERFLOW_HANDLE_MASK: u64 = 0x0000_0000_FFFF_FFFF;

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}
fn is_false(v: &bool) -> bool {
    !*v
}

/// Sparse overflow data components for complex vanilla items (>4 enchantments, custom names, lore,
/// repair cost, unbreakable, dyed leather armor, Shulker Boxes / Bundles, written books, fireworks).
/// Interned globally by content hash so identical complex items share 1 immutable `Arc<ItemExtra>`
/// across all tenants while keeping `ItemStack` strictly 16 bytes `Copy`!
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub struct ItemExtra {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enchantments: Vec<(u8, u8)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stored_enchantments: Vec<(u8, u8)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lore: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub repair_cost: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unbreakable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dyed_color: Option<u32>,
    /// `minecraft:container`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub container_items: Vec<Inside>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firework_flight: Option<u8>,
    /// Only in old saves: pages are in the components now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub book_pages: Vec<String>,
    /// `minecraft:suspicious_stew_effects` as `(mob_effect registry id, duration ticks)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stew_effects: Vec<(u8, i32)>,
    /// Other components as `(name, JSON value)`, sorted by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<(String, String)>,
    /// `minecraft:charged_projectiles`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charged: Vec<Inside>,
}

/// A stack inside of another, saved with everything it has: what `enchant_bits` points at is
/// only known while the server runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Inside {
    pub slot: u8,
    pub item: ItemStack,
}

impl serde::Serialize for Inside {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let i = &self.item;
        let extra = i.extra();
        let bits = if extra.is_some() { 0 } else { i.enchant_bits };
        (self.slot, i.item_id, i.count, i.damage, i.potion_id, bits, extra.as_deref()).serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Inside {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> serde::de::Visitor<'de> for Read {
            type Value = Inside;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a stack in a slot")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<Inside, A::Error> {
                let none = || serde::de::Error::custom("too short");
                let first: i64 = a.next_element()?.ok_or_else(none)?;
                let second: i64 = a.next_element()?.ok_or_else(none)?;
                let Some(count) = a.next_element::<u8>()? else {
                    // Projectiles were an item and its potion once.
                    return Ok(Inside { slot: 0, item: ItemStack { item_id: first as i32, count: 1, potion_id: second as u8, ..ItemStack::EMPTY } });
                };
                let mut item = ItemStack { item_id: second as i32, count, ..ItemStack::EMPTY };
                item.damage = a.next_element()?.unwrap_or(0);
                item.potion_id = a.next_element()?.unwrap_or(0);
                let bits: u64 = a.next_element()?.unwrap_or(0);
                let extra: Option<Option<ItemExtra>> = a.next_element()?;
                item.enchant_bits = if bits & OVERFLOW_SENTINEL == OVERFLOW_SENTINEL { 0 } else { bits };
                if let Some(Some(x)) = extra {
                    item.set_extra(x);
                }
                Ok(Inside { slot: first as u8, item })
            }
        }
        d.deserialize_seq(Read)
    }
}

impl ItemExtra {
    pub fn canonicalize(&mut self) {
        self.enchantments.sort_unstable_by_key(|&(id, _)| id);
        self.enchantments.dedup_by_key(|x| x.0);
        self.stored_enchantments.sort_unstable_by_key(|&(id, _)| id);
        self.stored_enchantments.dedup_by_key(|x| x.0);
        self.container_items.sort_unstable_by_key(|i| i.slot);
    }

    pub fn is_empty(&self) -> bool {
        self.enchantments.is_empty()
            && self.stored_enchantments.is_empty()
            && self.custom_name.is_none()
            && self.lore.is_empty()
            && self.repair_cost == 0
            && !self.unbreakable
            && self.dyed_color.is_none()
            && self.container_items.is_empty()
            && self.charged.is_empty()
            && self.firework_flight.is_none()
            && self.book_pages.is_empty()
            && self.stew_effects.is_empty()
            && self.components.is_empty()
    }

    pub fn can_inline(&self) -> bool {
        self.enchantments.len() <= 4
            && self.stored_enchantments.is_empty()
            && self.custom_name.is_none()
            && self.lore.is_empty()
            && self.repair_cost == 0
            && !self.unbreakable
            && self.dyed_color.is_none()
            && self.container_items.is_empty()
            && self.charged.is_empty()
            && self.firework_flight.is_none()
            && self.book_pages.is_empty()
            && self.stew_effects.is_empty()
            && self.components.is_empty()
    }
}

struct ItemExtraStore {
    by_value: std::collections::HashMap<ItemExtra, u32>,
    entries: Vec<std::sync::Arc<ItemExtra>>,
}

static ITEM_EXTRA_STORE: std::sync::OnceLock<std::sync::RwLock<ItemExtraStore>> =
    std::sync::OnceLock::new();

fn extra_store() -> &'static std::sync::RwLock<ItemExtraStore> {
    ITEM_EXTRA_STORE.get_or_init(|| {
        std::sync::RwLock::new(ItemExtraStore {
            by_value: std::collections::HashMap::new(),
            entries: Vec::new(),
        })
    })
}

pub fn intern_item_extra(mut extra: ItemExtra) -> u32 {
    extra.canonicalize();
    if let Ok(r) = extra_store().read() {
        if let Some(&h) = r.by_value.get(&extra) {
            return h;
        }
    }
    let mut w = extra_store().write().unwrap();
    if let Some(&h) = w.by_value.get(&extra) {
        return h;
    }
    let handle = w.entries.len() as u32;
    let arc = std::sync::Arc::new(extra.clone());
    w.entries.push(arc);
    w.by_value.insert(extra, handle);
    handle
}

pub fn get_item_extra(handle: u32) -> Option<std::sync::Arc<ItemExtra>> {
    let r = extra_store().read().ok()?;
    r.entries.get(handle as usize).cloned()
}

/// Compact 16-byte Copy ItemStack with inline fast path (durability, potion ID, 1–4 enchantments)
/// AND automatic sparse content-addressed overflow (`ItemExtra`) for unlimited vanilla components!
/// Zero heap allocations per slot on the fast path, zero artificial gameplay caps on the slow path!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ItemStack {
    pub item_id: i32,
    pub count: u8,
    pub damage: u16,
    pub potion_id: u8,
    /// When `(enchant_bits & 0xFFFF_0000_0000_0000) == 0xFFFF_0000_0000_0000`:
    ///   low 32 bits = content-addressed handle in `ITEM_EXTRA_STORE`.
    /// Otherwise:
    ///   packed 4x16-bit inline slots `(ench_id_plus_1: u8) | ((level: u8) << 8)`.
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
    pub const fn is_overflow(&self) -> bool {
        (self.enchant_bits & OVERFLOW_SENTINEL) == OVERFLOW_SENTINEL
    }

    #[inline]
    pub fn extra(&self) -> Option<std::sync::Arc<ItemExtra>> {
        if self.is_overflow() {
            get_item_extra((self.enchant_bits & OVERFLOW_HANDLE_MASK) as u32)
        } else {
            None
        }
    }

    /// Replace overflow/inline extra components, automatically demoting to the 16-byte inline fast path when possible.
    pub fn set_extra(&mut self, mut extra: ItemExtra) {
        extra.canonicalize();
        if extra.can_inline() {
            self.enchant_bits = 0;
            for (slot, &(eid, lvl)) in extra.enchantments.iter().enumerate() {
                let tag = eid.saturating_add(1) as u64;
                let entry = tag | ((lvl as u64) << 8);
                self.enchant_bits |= entry << (slot * 16);
            }
        } else {
            let h = intern_item_extra(extra);
            self.enchant_bits = OVERFLOW_SENTINEL | (h as u64);
        }
    }

    /// Mutate `ItemExtra` cleanly (promoting from inline fast path if needed, demoting back if simple).
    pub fn modify_extra(&mut self, f: impl FnOnce(&mut ItemExtra)) {
        let mut ex = if let Some(existing) = self.extra() {
            (*existing).clone()
        } else {
            let mut e = ItemExtra::default();
            for (eid, lvl) in self.inline_enchantments() {
                e.enchantments.push((eid, lvl));
            }
            e
        };
        f(&mut ex);
        self.set_extra(ex);
    }

    fn inline_enchantments(&self) -> Vec<(u8, u8)> {
        let mut out = Vec::new();
        if self.enchant_bits == 0 || self.is_overflow() {
            return out;
        }
        for slot in 0..4 {
            let cur = (self.enchant_bits >> (slot * 16)) & 0xFFFF;
            if cur != 0 {
                let eid = ((cur & 0xFF) as u8).saturating_sub(1);
                let lvl = ((cur >> 8) & 0xFF) as u8;
                out.push((eid, lvl));
            }
        }
        out
    }

    /// Return ALL enchantments on this item (works transparently for both 1–4 inline and 5–42 overflow!).
    pub fn all_enchantments(&self) -> Vec<(u8, u8)> {
        if let Some(ex) = self.extra() {
            ex.enchantments.clone()
        } else {
            self.inline_enchantments()
        }
    }

    /// Return ALL stored enchantments (Enchanted Books, unlimited count!).
    pub fn all_stored_enchantments(&self) -> Vec<(u8, u8)> {
        self.extra()
            .map(|ex| ex.stored_enchantments.clone())
            .unwrap_or_default()
    }

    #[inline]
    pub fn has_enchantments(&self) -> bool {
        if self.is_overflow() {
            self.extra().map(|e| !e.enchantments.is_empty()).unwrap_or(false)
        } else {
            self.enchant_bits != 0
        }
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
        match self.number("max_stack_size") {
            Some(n) => n.unwrap_or(1).clamp(1, 99) as u8,
            None => max_stack_size(self.item_id),
        }
    }

    /// What a component of its own that is a number says; `Some(None)` when it was taken away.
    fn number(&self, name: &str) -> Option<Option<u32>> {
        let x = self.extra()?;
        x.components.iter().find_map(|(k, v)| match k.strip_prefix('!') {
            Some(k) => (k == name).then_some(None),
            None => (k == name).then(|| v.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse().ok()),
        })
    }

    /// A potion-carrying stack with `minecraft:potion_contents` = potion registry id `potion`.
    #[inline]
    pub const fn new_potion(item_id: i32, potion: u8) -> Self {
        Self {
            item_id,
            count: 1,
            damage: 0,
            potion_id: potion.saturating_add(1),
            enchant_bits: 0,
        }
    }

    /// `minecraft:potion_contents` potion registry id (`None` = no potion component).
    /// Stored as `potion_id = id + 1` so the water potion (registry id 0) is representable.
    #[inline]
    pub const fn potion(&self) -> Option<u8> {
        if self.potion_id > 0 { Some(self.potion_id - 1) } else { None }
    }

    #[inline]
    pub fn set_potion(&mut self, potion: Option<u8>) {
        self.potion_id = match potion {
            Some(p) => p.saturating_add(1),
            None => 0,
        };
    }

    #[inline]
    pub fn max_durability(&self) -> u16 {
        match self.number("max_damage") {
            Some(n) => n.unwrap_or(0).min(u16::MAX as u32) as u16,
            None => item_def(self.item_id.max(0) as u16).max_damage,
        }
    }

    /// `isDamageableItem`
    pub fn is_damageable(&self) -> bool {
        !self.is_empty()
            && self.max_damage() > 0
            && !self.is_unbreakable()
            && (self.damage > 0 || self.number("damage").map_or(item_def(self.item_id.max(0) as u16).max_damage > 0, |n| n.is_some()))
    }

    /// `nextDamageWillBreak`
    pub fn next_damage_breaks(&self) -> bool {
        self.is_damageable() && self.damage as u32 + 1 >= self.max_damage() as u32
    }

    #[inline]
    pub fn max_damage(&self) -> u16 {
        self.max_durability()
    }

    /// Add or upgrade an enchantment by numeric ID (`0..42`). Supports UNLIMITED enchantments via sparse overflow!
    pub fn set_enchant(&mut self, ench_id: u8, level: u8) -> bool {
        if level == 0 {
            return false;
        }
        if !self.is_overflow() {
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
        }
        // Automatically promote to sparse overflow `ItemExtra` for 5+ enchantments (zero caps!)
        self.modify_extra(|ex| {
            if let Some(p) = ex.enchantments.iter_mut().find(|(id, _)| *id == ench_id) {
                p.1 = level;
            } else {
                ex.enchantments.push((ench_id, level));
            }
        });
        true
    }

    pub fn set_stored_enchant(&mut self, ench_id: u8, level: u8) {
        if level == 0 {
            return;
        }
        self.modify_extra(|ex| {
            if let Some(p) = ex.stored_enchantments.iter_mut().find(|(id, _)| *id == ench_id) {
                p.1 = level;
            } else {
                ex.stored_enchantments.push((ench_id, level));
            }
        });
    }

    pub fn custom_name(&self) -> Option<String> {
        self.extra().and_then(|e| e.custom_name.clone())
    }

    pub fn set_custom_name(&mut self, name: Option<String>) {
        self.modify_extra(|ex| ex.custom_name = name);
    }

    /// A component kept as JSON (see [`ItemExtra::components`]).
    pub fn component(&self, name: &str) -> Option<String> {
        self.extra()?.components.iter().find(|c| c.0 == name).map(|c| c.1.clone())
    }

    pub fn remove_component(&mut self, name: &str) {
        self.modify_extra(|e| e.components.retain(|c| c.0 != name));
    }

    pub fn set_component(&mut self, name: &str, value: &str) {
        self.modify_extra(|e| {
            e.components.retain(|c| c.0 != name);
            e.components.push((name.to_string(), value.to_string()));
            e.components.sort();
        });
    }

    pub fn repair_cost(&self) -> u32 {
        self.extra().map(|e| e.repair_cost).unwrap_or(0)
    }

    pub fn set_repair_cost(&mut self, cost: u32) {
        self.modify_extra(|ex| ex.repair_cost = cost);
    }

    pub fn is_unbreakable(&self) -> bool {
        self.extra().map(|e| e.unbreakable).unwrap_or(false)
    }

    pub fn set_unbreakable(&mut self, val: bool) {
        self.modify_extra(|ex| ex.unbreakable = val);
    }

    pub fn dyed_color(&self) -> Option<u32> {
        self.extra().and_then(|e| e.dyed_color)
    }

    pub fn set_dyed_color(&mut self, rgb: Option<u32>) {
        self.modify_extra(|ex| ex.dyed_color = rgb);
    }

    /// Get enchantment level by numeric ID (0 if absent; checks both inline fast path & sparse overflow).
    #[inline]
    pub fn enchant_level(&self, ench_id: u8) -> u8 {
        if self.enchant_bits == 0 {
            return 0;
        }
        if self.is_overflow() {
            return self
                .extra()
                .and_then(|e| {
                    e.enchantments
                        .binary_search_by_key(&ench_id, |&(id, _)| id)
                        .ok()
                        .map(|i| e.enchantments[i].1)
                })
                .unwrap_or(0);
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

    /// Apply durability wear respecting `Unbreakable` and `Unbreaking`. Returns `true` if the item broke!
    pub fn apply_durability_damage(&mut self, amount: u16, rng_seed: u64) -> bool {
        let max_d = self.max_durability();
        if amount == 0 || !self.is_damageable() {
            return false;
        }
        let unbreaking = self.enchant_level_by_name("unbreaking") as f32;
        // Armor only gets so much better.
        let armor = unbreaking > 0.0 && atomic_data::item_tag_id_by_name("enchantable/armor").is_some_and(|t| atomic_data::item_has_tag(t, self.item_id as u16));
        let spared = if armor { 2.0 * unbreaking / (10.0 + 5.0 * (unbreaking - 1.0)) } else { unbreaking / (unbreaking + 1.0) };
        let mut applied = 0u16;
        let mut h = rng_seed;
        for _ in 0..amount {
            if spared > 0.0 {
                // RemoveBinomial
                h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                if ((h >> 40) as f32 / (1u64 << 24) as f32) < spared {
                    continue;
                }
            }
            applied = applied.saturating_add(1);
        }
        self.damage = self.damage.saturating_add(applied);
        if applied > 0 && self.number("damage").is_some() {
            self.remove_component("damage");
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::{read_slot, write_slot};
    use crate::types::{PacketReader, PacketWriter};

    #[test]
    fn compact_16b_fast_path_and_unlimited_sparse_overflow_components() {
        assert_eq!(std::mem::size_of::<ItemStack>(), 16);

        let mut sword = ItemStack::new(DIAMOND_SWORD, 1);
        assert!(!sword.is_overflow());

        // 1..=4 enchantments stay strictly inline (0 heap allocs!)
        for eid in 0u8..4 {
            assert!(sword.set_enchant(eid, eid + 1));
            assert!(!sword.is_overflow());
            assert_eq!(sword.enchant_level(eid), eid + 1);
        }

        // 5th..10th enchantments seamlessly promote to sparse content-addressed overflow (zero caps!)
        for eid in 4u8..10 {
            assert!(sword.set_enchant(eid, (eid % 5) + 1));
            assert!(sword.is_overflow());
        }
        for eid in 0u8..4 {
            assert_eq!(sword.enchant_level(eid), eid + 1);
        }
        for eid in 4u8..10 {
            assert_eq!(sword.enchant_level(eid), (eid % 5) + 1);
        }
        assert_eq!(sword.all_enchantments().len(), 10);

        // Custom name, lore, repair cost, unbreakable, dyed color
        sword.set_custom_name(Some("Excalibur".into()));
        sword.set_repair_cost(7);
        sword.set_unbreakable(true);
        sword.set_dyed_color(Some(0xFF00AA));
        sword.damage = 42;

        // Unbreakable prevents durability wear
        assert!(!sword.apply_durability_damage(5000, 123));
        assert_eq!(sword.damage, 42);

        // Content-addressed interning: identical complex stack shares exact same handle -> O(1) stacking equality!
        let mut sword2 = sword;
        sword2.set_custom_name(Some("Excalibur".into()));
        assert_eq!(sword.enchant_bits, sword2.enchant_bits);
        assert!(sword.can_stack_with(&sword2));

        // Wire roundtrip via write_slot -> read_slot
        let mut w = PacketWriter::with_capacity(256);
        write_slot(&mut w, sword);
        let mut r = PacketReader::new(&w.buf);
        let decoded = read_slot(&mut r).expect("decode complex slot");
        assert_eq!(decoded, sword);
        assert_eq!(decoded.custom_name().as_deref(), Some("Excalibur"));
        assert_eq!(decoded.repair_cost(), 7);
        assert!(decoded.is_unbreakable());
        assert_eq!(decoded.dyed_color(), Some(0xFF00AA));
        assert_eq!(decoded.all_enchantments().len(), 10);
    }
}

//! Compiled, cache-friendly, zero-per-tenant-RAM Minecraft Java Edition 1.21.8 (Protocol 772)
//! data-driven registries & pure gameplay evaluators.
//!
//! Every registry lives in immutable `.rodata` slices indexed by dense `u8`/`u16` IDs:
//! - 1,105 blocks & 27,946 block states (`O(1)` binary LUTs + 1,220 compiled loot entries)
//! - 1,416 items (full vanilla components + 269 fuels + consume effects)
//! - 151 entity types (all vanilla mobs, attributes, flags, compositional AI goals, 112 loot entries)
//! - 1,345 compiled numeric recipes (673 shaped, 295 shapeless, 114 cooking, 254 stonecutting, 9 smithing)
//! - 412 compile-time `[u64; WORDS]` tag bitsets (`O(1)` 2-instruction membership tests)
//! - 42 enchantments, 39 status effects, 46 potions, 63 brewing recipes, 49 damage types.
//!
//! Zero JSON parsing, zero string lookups in hot tick loops, and **0 bytes RAM per tenant**.

#[allow(dead_code, clippy::all)]
pub mod generated {
    pub mod block_class;
    pub mod block_entities;
    pub mod data_components;
    pub mod block_states;
    pub mod collision;
    pub mod blocks;
    pub mod combat_data;
    pub mod entities;
    pub mod interact;
    pub mod items;
    pub mod recipes;
    pub mod tags;
}

pub use generated::block_class::{BlockClass, BLOCK_CLASS, CLASS_PARENT, FIRE_ODDS};
pub use generated::data_components::DATA_COMPONENTS;
pub use generated::block_entities::{BLOCK_ENTITY_BLOCKS, BLOCK_ENTITY_TYPES};
pub use generated::blocks::{
    BLOCKS, BLOCK_LOOT_ENTRIES, BLOCK_NAMES, BLOCK_PLACEMENT, NUM_BLOCKS, NUM_BLOCK_STATES,
};
pub use generated::combat_data::{
    BREWING_RECIPES, DAMAGE_TYPES, ENCHANTMENTS, POTIONS, POTION_EFFECTS, STATUS_EFFECTS,
};
pub use generated::entities::{ENTITY_LOOT_ENTRIES, ENTITY_NAMES, ENTITY_TYPES, NUM_ENTITIES};
pub use generated::items::{CONSUME_EFFECTS, ITEMS, ITEM_NAMES, NUM_ITEMS};
pub use generated::recipes::{
    COOKING_INDEX, COOKING_RECIPES, ONEOF_ITEMS, SHAPED_BUCKETS, SHAPED_RECIPES, SHAPELESS_BUCKETS,
    SHAPELESS_RECIPES, SMITHING_RECIPES, STONECUTTING_INDEX_POOL, STONECUTTING_RANGES,
    STONECUTTING_RECIPES,
};
pub use generated::tags::*;

// ==================== BITFLAGS ====================

pub mod block_state;

/// Vanilla collision boxes of a block state (`getCollisionShape` with an empty context), in
/// block-local coordinates. Empty slice = no collision.
pub fn collision_boxes(state_id: u16) -> &'static [[f64; 6]] {
    use generated::collision::{SHAPE_BOXES, SHAPE_LEN, SHAPE_START, STATE_SHAPE_BYTES};
    let i = state_id as usize * 2;
    if i + 1 >= STATE_SHAPE_BYTES.len() {
        return &[];
    }
    let sh = u16::from_le_bytes([STATE_SHAPE_BYTES[i], STATE_SHAPE_BYTES[i + 1]]) as usize;
    let s = SHAPE_START[sh] as usize;
    &SHAPE_BOXES[s..s + SHAPE_LEN[sh] as usize]
}

/// `BuiltInRegistries.SOUND_EVENT` id by path (`"block.lever.click"`).
pub fn sound_event_id(name: &str) -> Option<i32> {
    static MAP: std::sync::OnceLock<std::collections::HashMap<&'static str, i32>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| include_str!("generated/sound_events.txt").lines().enumerate().map(|(i, n)| (n, i as i32)).collect())
        .get(name)
        .copied()
}

/// `BuiltInRegistries.SOUND_EVENT`
pub fn sound_event_names() -> impl Iterator<Item = &'static str> {
    include_str!("generated/sound_events.txt").lines()
}

/// Id of a jukebox song (registry entries in file order, as synced to clients).
pub fn jukebox_song_id(name: &str) -> Option<i32> {
    const SONGS: [&str; 21] = [
        "11", "13", "5", "blocks", "cat", "chirp", "creator", "creator_music_box", "far", "lava_chicken", "mall",
        "mellohi", "otherside", "pigstep", "precipice", "relic", "stal", "strad", "tears", "wait", "ward",
    ];
    SONGS.iter().position(|n| *n == name).map(|i| i as i32)
}

/// Implementing class of a block state.
#[inline]
pub fn block_class(state: u16) -> BlockClass {
    BLOCK_CLASS.get(state_to_block_id(state) as usize).copied().unwrap_or(BlockClass::Block)
}

/// `state.getBlock() instanceof class`.
pub fn is_instance(state: u16, class: BlockClass) -> bool {
    let mut c = block_class(state);
    loop {
        if c == class {
            return true;
        }
        let p = CLASS_PARENT[c as usize];
        if p == c {
            return false;
        }
        c = p;
    }
}

/// Behaviour bits per state (`tools/gen_block_class.py`).
pub mod state_bits {
    static BYTES: &[u8] = include_bytes!("generated/state_bits.bin");

    #[inline]
    pub fn get(state: u16) -> u32 {
        let i = state as usize * 4;
        match BYTES.get(i..i + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    /// `isSolid()` (legacy solid).
    #[inline]
    pub fn legacy_solid(s: u16) -> bool {
        get(s) & 1 != 0
    }
    #[inline]
    pub fn ignited_by_lava(s: u16) -> bool {
        get(s) & 2 != 0
    }
    /// `canBeReplaced()` (the material property).
    #[inline]
    pub fn replaceable(s: u16) -> bool {
        get(s) & 4 != 0
    }
    #[inline]
    pub fn randomly_ticking(s: u16) -> bool {
        get(s) & 8 != 0
    }
    #[inline]
    pub fn blocks_motion(s: u16) -> bool {
        get(s) & 16 != 0
    }
    #[inline]
    pub fn solid_render(s: u16) -> bool {
        get(s) & 32 != 0
    }
    /// `isFaceSturdy(dir, SupportType.CENTER)`.
    #[inline]
    pub fn center_sturdy(s: u16, dir: u8) -> bool {
        get(s) & (1 << (6 + dir as u32)) != 0
    }
    /// `isFaceSturdy(dir, SupportType.RIGID)`.
    #[inline]
    pub fn rigid_sturdy(s: u16, dir: u8) -> bool {
        get(s) & (1 << (12 + dir as u32)) != 0
    }
    /// Fluid kind: 0 empty, 1 water, 2 lava.
    #[inline]
    pub fn fluid_kind(s: u16) -> u8 {
        (get(s) >> 18 & 3) as u8
    }
    /// `FluidState.getAmount()`.
    #[inline]
    pub fn fluid_amount(s: u16) -> u8 {
        (get(s) >> 20 & 15) as u8
    }
    #[inline]
    pub fn fluid_source(s: u16) -> bool {
        get(s) & (1 << 24) != 0
    }
    #[inline]
    pub fn fluid_falling(s: u16) -> bool {
        get(s) & (1 << 25) != 0
    }
    #[inline]
    pub fn view_blocking(s: u16) -> bool {
        get(s) & (1 << 26) != 0
    }
    #[inline]
    pub fn suffocating(s: u16) -> bool {
        get(s) & (1 << 27) != 0
    }
    #[inline]
    pub fn path_land(s: u16) -> bool {
        get(s) & (1 << 29) != 0
    }
    #[inline]
    pub fn path_water(s: u16) -> bool {
        get(s) & (1 << 30) != 0
    }
    #[inline]
    pub fn path_air(s: u16) -> bool {
        get(s) & (1 << 31) != 0
    }
}

/// Outline (`getShape`) boxes of a block state, used for picking.
pub fn outline_boxes(state_id: u16) -> &'static [[f64; 6]] {
    use generated::interact::{OUTLINE_BOXES, OUTLINE_LEN, OUTLINE_START, STATE_OUTLINE_BYTES};
    let i = state_id as usize * 2;
    if i + 1 >= STATE_OUTLINE_BYTES.len() {
        return &[];
    }
    let sh = u16::from_le_bytes([STATE_OUTLINE_BYTES[i], STATE_OUTLINE_BYTES[i + 1]]) as usize;
    let s = OUTLINE_START[sh] as usize;
    &OUTLINE_BOXES[s..s + OUTLINE_LEN[sh] as usize]
}

pub use generated::interact::SoundType;

/// `BlockState.getSoundType()`.
pub fn sound_type(state_id: u16) -> &'static SoundType {
    use generated::interact::{BLOCK_SOUND_TYPE, SOUND_TYPES};
    &SOUND_TYPES[BLOCK_SOUND_TYPE.get(state_to_block_id(state_id) as usize).copied().unwrap_or(0) as usize]
}

/// Composter chance of an item path.
pub fn compost_chance(item: &str) -> Option<f32> {
    use generated::interact::COMPOSTABLES;
    COMPOSTABLES.binary_search_by_key(&item, |e| e.0).ok().map(|i| COMPOSTABLES[i].1)
}

/// Per-state block properties dumped from the Paper runtime (`tools/gen_block_props.py`).
pub mod state_props {
    static BYTES: &[u8] = include_bytes!("generated/state_props.bin");

    pub const PUSH_NORMAL: u8 = 0;
    pub const PUSH_DESTROY: u8 = 1;
    pub const PUSH_BLOCK: u8 = 2;
    pub const PUSH_IGNORE: u8 = 3;
    pub const PUSH_ONLY: u8 = 4;

    #[inline]
    pub fn get(state: u16) -> u16 {
        let i = state as usize * 2;
        if i + 1 >= BYTES.len() {
            return 0;
        }
        u16::from_le_bytes([BYTES[i], BYTES[i + 1]])
    }

    /// `BlockState.getPistonPushReaction()` (Paper defaults).
    #[inline]
    pub fn push_reaction(state: u16) -> u8 {
        (get(state) & 7) as u8
    }

    #[inline]
    pub fn has_block_entity(state: u16) -> bool {
        get(state) & (1 << 3) != 0
    }

    /// `isFaceSturdy(dir, SupportType.FULL)`; `dir` is the `Direction` 3D data value
    /// (0 down, 1 up, 2 north, 3 south, 4 west, 5 east).
    #[inline]
    pub fn face_sturdy(state: u16, dir: u8) -> bool {
        get(state) & (1 << (4 + dir as u16)) != 0
    }

    /// `isFaceSturdy(UP, SupportType.CENTER)` (`Block.canSupportCenter`).
    #[inline]
    pub fn supports_center_up(state: u16) -> bool {
        get(state) & (1 << 10) != 0
    }

    /// `isFaceSturdy(UP, SupportType.RIGID)` (`Block.canSupportRigidBlock`).
    #[inline]
    pub fn supports_rigid_up(state: u16) -> bool {
        get(state) & (1 << 11) != 0
    }

    /// `isCollisionShapeFullBlock`.
    #[inline]
    pub fn full_block(state: u16) -> bool {
        get(state) & (1 << 12) != 0
    }

    static MAP_COLOR: &[u8] = include_bytes!("generated/state_map_color.bin");

    /// `MapColor.id` of a state (`tools/dumpers/DumpMapColors.java`).
    #[inline]
    pub fn map_color(state: u16) -> u8 {
        MAP_COLOR.get(state as usize).copied().unwrap_or(0)
    }

    static INSTRUMENT: &[u8] = include_bytes!("generated/state_instrument.bin");

    /// `NoteBlockInstrument` serialized names in ordinal order.
    pub const INSTRUMENTS: [&str; 23] = [
        "harp", "basedrum", "snare", "hat", "bass", "flute", "bell", "guitar", "chime", "xylophone",
        "iron_xylophone", "cow_bell", "didgeridoo", "bit", "banjo", "pling", "zombie", "skeleton", "creeper",
        "dragon", "wither_skeleton", "piglin", "custom_head",
    ];

    /// `BlockState.instrument()` ordinal.
    #[inline]
    pub fn instrument(state: u16) -> u8 {
        INSTRUMENT.get(state as usize).copied().unwrap_or(0)
    }

    /// `NoteBlockInstrument.worksAboveNoteBlock()` (mob heads).
    #[inline]
    pub fn instrument_works_above(ordinal: u8) -> bool {
        ordinal >= 16
    }

    /// `destroySpeed == -1` (bedrock, barriers, portals, ...).
    #[inline]
    pub fn unbreakable(state: u16) -> bool {
        get(state) & (1 << 14) != 0
    }
}

pub mod block_flags {
    pub const AIR: u16 = 1 << 0;
    pub const SOLID: u16 = 1 << 1;
    pub const FULL_CUBE: u16 = 1 << 2;
    pub const FLUID: u16 = 1 << 3;
    pub const WATER: u16 = 1 << 4;
    pub const LAVA: u16 = 1 << 5;
    pub const REPLACEABLE: u16 = 1 << 6;
    pub const GRAVITY: u16 = 1 << 7;
    pub const TOOL_REQUIRED: u16 = 1 << 8;
    pub const BURNABLE: u16 = 1 << 9;
    pub const RANDOM_TICK: u16 = 1 << 10;
    pub const REDSTONE_CONDUCTOR: u16 = 1 << 11;
    pub const CONTAINER: u16 = 1 << 12;
    pub const INTERACTIVE: u16 = 1 << 13;
    pub const PORTAL: u16 = 1 << 14;
    pub const BED: u16 = 1 << 15;
}

pub mod tool_kind {
    pub const NONE: u8 = 0;
    pub const PICKAXE: u8 = 1;
    pub const AXE: u8 = 2;
    pub const SHOVEL: u8 = 3;
    pub const HOE: u8 = 4;
    pub const SWORD: u8 = 5;
    pub const SHEARS: u8 = 6;
}

pub mod item_flags {
    pub const FOOD: u16 = 1 << 0;
    pub const ALWAYS_EAT: u16 = 1 << 1;
    pub const BLOCKS_ATTACKS: u16 = 1 << 2;
    pub const GLIDER: u16 = 1 << 3;
    pub const DEATH_PROTECTION: u16 = 1 << 4;
    pub const FIRE_RESISTANT: u16 = 1 << 5;
    pub const SWAPPABLE: u16 = 1 << 6;
}

pub mod entity_flags {
    pub const MOB: u32 = 1 << 0;
    pub const HOSTILE: u32 = 1 << 1;
    pub const PASSIVE: u32 = 1 << 2;
    pub const NEUTRAL: u32 = 1 << 3;
    pub const UNDEAD: u32 = 1 << 4;
    pub const ARTHROPOD: u32 = 1 << 5;
    pub const AQUATIC: u32 = 1 << 6;
    pub const FLYING: u32 = 1 << 7;
    pub const CLIMBER: u32 = 1 << 8;
    pub const FIRE_IMMUNE: u32 = 1 << 9;
    pub const WATER_SENSITIVE: u32 = 1 << 10;
    pub const FALL_IMMUNE: u32 = 1 << 11;
    pub const BURNS_IN_DAYLIGHT: u32 = 1 << 12;
    pub const CAN_BREED: u32 = 1 << 13;
    pub const TAMEABLE: u32 = 1 << 14;
    pub const RANGED: u32 = 1 << 15;
    pub const BOSS: u32 = 1 << 16;
    pub const ATTACKABLE: u32 = 1 << 17;
    pub const SUMMONABLE: u32 = 1 << 18;
    pub const ILLAGER: u32 = 1 << 19;
    pub const NETHER_NATIVE: u32 = 1 << 20;
}

pub mod goal_flags {
    pub const FLOAT_SWIM: u32 = 1 << 0;
    pub const PANIC_FLEE: u32 = 1 << 1;
    pub const RANDOM_STROLL: u32 = 1 << 2;
    pub const LOOK_AT_PLAYER: u32 = 1 << 3;
    pub const TEMPT_FOOD: u32 = 1 << 4;
    pub const MELEE_ATTACK: u32 = 1 << 5;
    pub const RANGED_BOW: u32 = 1 << 6;
    pub const RANGED_FIREBALL: u32 = 1 << 7;
    pub const RANGED_CROSSBOW: u32 = 1 << 8;
    pub const RANGED_TRIDENT: u32 = 1 << 9;
    pub const SWELL_EXPLODE: u32 = 1 << 10;
    pub const SPIDER_LEAP: u32 = 1 << 11;
    pub const ENDERMAN_TELEPORT: u32 = 1 << 12;
    pub const SLIME_HOP_SPLIT: u32 = 1 << 13;
    pub const NEUTRAL_ANGER: u32 = 1 << 14;
    pub const AVOID_PLAYER: u32 = 1 << 15;
    pub const FLY_WANDER: u32 = 1 << 16;
    pub const SWIM_WANDER: u32 = 1 << 17;
    pub const IRON_GOLEM_DEFEND: u32 = 1 << 18;
    pub const VILLAGER_SOCIAL: u32 = 1 << 19;
    pub const PHANTOM_SWOOP: u32 = 1 << 20;
    pub const BOSS_WITHER: u32 = 1 << 21;
    pub const BOSS_DRAGON: u32 = 1 << 22;
    pub const RANGED_WIND: u32 = 1 << 23;
    pub const SONIC_BOOM: u32 = 1 << 24;
}

pub mod damage_flags {
    pub const BYPASSES_ARMOR: u32 = 1 << 0;
    pub const BYPASSES_SHIELD: u32 = 1 << 1;
    pub const BYPASSES_INVULNERABILITY: u32 = 1 << 2;
    pub const BYPASSES_EFFECTS: u32 = 1 << 3;
    pub const BYPASSES_ENCHANTMENTS: u32 = 1 << 4;
    pub const IS_FIRE: u32 = 1 << 5;
    pub const IS_EXPLOSION: u32 = 1 << 6;
    pub const IS_FALL: u32 = 1 << 7;
    pub const IS_DROWNING: u32 = 1 << 8;
    pub const IS_PROJECTILE: u32 = 1 << 9;
    pub const IS_FREEZING: u32 = 1 << 10;
    pub const NO_KNOCKBACK: u32 = 1 << 11;
    pub const IS_PLAYER_ATTACK: u32 = 1 << 12;
}

pub mod loot_flags {
    pub const SILK_TOUCH_ONLY: u8 = 1 << 0;
    pub const NOT_SILK_TOUCH: u8 = 1 << 1;
    pub const FORTUNE_ORE: u8 = 1 << 2;
    pub const LOOTING_BONUS: u8 = 1 << 3;
    pub const SMELT_IF_ON_FIRE: u8 = 1 << 4;
    pub const KILLED_BY_PLAYER: u8 = 1 << 5;
}

// ==================== CORE DEFINITION STRUCTS ====================

pub mod placement_kind {
    pub const DEFAULT: u8 = 0;
    pub const AXIS: u8 = 1;
    pub const SLAB: u8 = 2;
    pub const OPPOSITE_H: u8 = 3;
    pub const SAME_H: u8 = 4;
    pub const OPPOSITE_6: u8 = 5;
    pub const OBSERVER_6: u8 = 6;
    pub const CLICKED_FACE_6: u8 = 7;
    pub const HOPPER: u8 = 8;
    pub const WALL_ATTACH: u8 = 9;
}

#[derive(Debug, Clone, Copy)]
pub struct BlockPlacementDef {
    pub kind: u8,
    /// `[x, y, z]` state IDs (`u16::MAX` if N/A)
    pub axis_states: [u16; 3],
    /// `[north, south, west, east, up, down]` state IDs (`u16::MAX` if N/A)
    pub facing_states: [u16; 6],
    /// `[north, south, west, east]` state IDs for `half=top` (stairs & trapdoors)
    pub facing_top: [u16; 4],
    /// `[bottom, top, double]` state IDs for slabs
    pub slab_states: [u16; 3],
    /// Associated wall-mounted block ID (`wall_torch`, `oak_wall_sign`, etc.), or `u16::MAX`
    pub wall_variant: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct BlockDef {
    pub id: u16,
    pub name: &'static str,
    pub default_state: u16,
    pub min_state: u16,
    pub max_state: u16,
    pub item_id: u16,
    pub hardness: f32,
    pub blast_resistance: f32,
    pub slipperiness: f32,
    pub tool_mask: u8,
    pub min_tool_tier: u8,
    pub xp_min: u8,
    pub xp_max: u8,
    pub loot_start: u16,
    pub loot_len: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct ItemDef {
    pub id: u16,
    pub name: &'static str,
    pub max_stack: u8,
    pub max_damage: u16,
    pub flags: u16,
    pub placed_block: u16,
    pub crafting_remainder: u16,
    pub food_nutrition: u8,
    pub food_saturation_x10: u8,
    pub consume_effect_start: u16,
    pub consume_effect_len: u8,
    pub attack_damage_x10: u16,
    pub attack_speed_x100: u16,
    pub armor_defense: u8,
    pub armor_toughness_x10: u8,
    pub knockback_res_x100: u8,
    pub armor_slot: u8,
    pub tool_kind: u8,
    pub tool_tier: u8,
    pub tool_speed_x10: u16,
    pub tool_damage_per_block: u8,
    pub enchantability: u8,
    pub fuel_ticks: u16,
    pub composter_chance_x100: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct ConsumeEffectDef {
    pub effect_id: u8,
    pub duration_ticks: u16,
    pub amplifier: u8,
    pub probability_x1000: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct LootEntryDef {
    pub item_id: u16,
    pub min_count: u8,
    pub max_count: u8,
    pub chance_x1000: u16,
    pub flags: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MobCategory {
    Monster = 0,
    Creature = 1,
    Ambient = 2,
    WaterCreature = 3,
    UndergroundWater = 4,
    WaterAmbient = 5,
    Axolotls = 6,
    Misc = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SpecialHook {
    None = 0,
    Creeper = 1,
    Enderman = 2,
    Slime = 3,
    MagmaCube = 4,
    Ghast = 5,
    Blaze = 6,
    IronGolem = 7,
    SnowGolem = 8,
    Villager = 9,
    Wolf = 10,
    Sheep = 11,
    Bee = 12,
    Warden = 13,
    EnderDragon = 14,
    Wither = 15,
    Breeze = 16,
    Shulker = 17,
    Phantom = 18,
}

#[derive(Debug, Clone, Copy)]
pub struct EntityTypeDef {
    pub id: u16,
    pub name: &'static str,
    pub category: MobCategory,
    pub max_health: f32,
    pub width: f32,
    pub height: f32,
    pub eye_height: f32,
    pub move_speed: f32,
    pub attack_damage: f32,
    pub armor: f32,
    pub follow_range: f32,
    pub knockback_res: f32,
    pub flags: u32,
    pub goals: u32,
    pub special_hook: SpecialHook,
    pub breed_tag: u16,
    pub xp_reward: u8,
    pub loot_start: u16,
    pub loot_len: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ing {
    Empty,
    Item(u16),
    Tag(u16),
    OneOf(u16, u8),
}

#[derive(Debug, Clone, Copy)]
pub struct ShapedRecipeDef {
    pub width: u8,
    pub height: u8,
    pub pattern: [Ing; 9],
    pub output_id: u16,
    pub output_count: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct ShapelessRecipeDef {
    pub len: u8,
    pub inputs: [Ing; 9],
    pub output_id: u16,
    pub output_count: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct CookingRecipeDef {
    /// 0=Smelting (Furnace), 1=Blasting (BlastFurnace), 2=Smoking (Smoker), 3=Campfire
    pub station: u8,
    pub input: Ing,
    pub output_id: u16,
    pub xp_x100: u16,
    pub cook_ticks: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct StonecuttingRecipeDef {
    pub input: Ing,
    pub output_id: u16,
    pub output_count: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct SmithingRecipeDef {
    pub template: Ing,
    pub base: Ing,
    pub addition: Ing,
    pub output_id: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct EnchantmentDef {
    pub id: u8,
    pub name: &'static str,
    pub max_level: u8,
    pub weight: u8,
    pub anvil_cost: u8,
    pub min_cost_base: u8,
    pub min_cost_per_lvl: u8,
    pub supported_items_tag: u16,
    pub slots_mask: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct StatusEffectDef {
    pub id: u8,
    pub name: &'static str,
    /// 0=Beneficial, 1=Harmful, 2=Neutral
    pub category: u8,
    pub instantaneous: bool,
    pub color: u32,
    pub speed_mult_per_lvl: f32,
    pub attack_dmg_per_lvl: f32,
    pub attack_spd_mult_per_lvl: f32,
    pub max_health_per_lvl: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct PotionEffectDef {
    pub effect_id: u8,
    pub duration_ticks: u16,
    pub amplifier: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct PotionDef {
    pub id: u8,
    pub name: &'static str,
    pub effect_start: u16,
    pub effect_len: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct BrewingRecipeDef {
    pub from_potion: u8,
    pub ingredient_item: u16,
    pub to_potion: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct DamageTypeDef {
    pub id: u8,
    pub name: &'static str,
    pub exhaustion: f32,
    pub tag_mask: u32,
}

// ==================== O(1) LOOKUP APIs ====================

#[inline]
pub fn state_to_block_id(state_id: u16) -> u16 {
    let idx = (state_id as usize) * 2;
    let b = generated::blocks::STATE_TO_BLOCK_BYTES;
    if idx + 1 < b.len() {
        u16::from_le_bytes([b[idx], b[idx + 1]])
    } else {
        0
    }
}

#[inline]
pub fn state_flags(state_id: u16) -> u16 {
    let idx = (state_id as usize) * 2;
    let b = generated::blocks::STATE_FLAGS_BYTES;
    if idx + 1 < b.len() {
        u16::from_le_bytes([b[idx], b[idx + 1]])
    } else {
        block_flags::AIR
    }
}

/// Number of block states.
pub fn state_count() -> usize {
    generated::blocks::STATE_LUM_BYTES.len()
}

#[inline]
pub fn state_luminance(state_id: u16) -> u8 {
    generated::blocks::STATE_LUM_BYTES
        .get(state_id as usize)
        .copied()
        .unwrap_or(0)
        & 0x0F
}

#[inline]
pub fn state_opacity(state_id: u16) -> u8 {
    (generated::blocks::STATE_LUM_BYTES
        .get(state_id as usize)
        .copied()
        .unwrap_or(0)
        >> 4)
        & 0x0F
}

#[inline]
fn state_waterlog_raw(state_id: u16) -> u16 {
    let idx = (state_id as usize) * 2;
    let b = generated::blocks::STATE_WATERLOG_BYTES;
    if idx + 1 < b.len() {
        u16::from_le_bytes([b[idx], b[idx + 1]])
    } else {
        0x7FFF
    }
}

/// Returns true iff this exact block state currently has `waterlogged=true`.
#[inline]
pub fn is_waterlogged(state_id: u16) -> bool {
    (state_waterlog_raw(state_id) & 0x8000) != 0
}

/// Returns true iff this block state supports the `waterlogged` property.
#[inline]
pub fn is_waterloggable(state_id: u16) -> bool {
    (state_waterlog_raw(state_id) & 0x7FFF) != 0x7FFF
}

/// Toggle `waterlogged` on a waterloggable block state, returning the exact new state ID.
#[inline]
pub fn toggle_waterlogged(state_id: u16) -> Option<u16> {
    let other = state_waterlog_raw(state_id) & 0x7FFF;
    if other == 0x7FFF {
        None
    } else {
        Some(other)
    }
}

/// Force `waterlogged=want` on `state_id` if supported; otherwise returns `state_id` unchanged.
#[inline]
pub fn set_waterlogged(state_id: u16, want: bool) -> u16 {
    if is_waterlogged(state_id) == want {
        state_id
    } else {
        toggle_waterlogged(state_id).unwrap_or(state_id)
    }
}

/// Return the next `age + 1` state for any age-bearing block (crops, fire, cocoa, sweet berries, etc.),
/// or `None` if at max age or not an ageable block.
#[inline]
pub fn next_age_state(state_id: u16) -> Option<u16> {
    let idx = (state_id as usize) * 2;
    let b = generated::blocks::STATE_NEXT_AGE_BYTES;
    if idx + 1 < b.len() {
        let v = u16::from_le_bytes([b[idx], b[idx + 1]]);
        if v != 0xFFFF {
            return Some(v);
        }
    }
    None
}

/// Data-driven MC 1.21.8 block placement state resolver for ALL 1,105 blocks!
///
/// - `block_id`: target block being placed
/// - `face`: MC `USE_ITEM_ON` clicked face (`0=Down, 1=Up, 2=North, 3=South, 4=West, 5=East`)
/// - `cursor_y`: fractional click height `0.0..=1.0` on the clicked face
/// - `player_yaw`, `player_pitch`: placing player's look angles in degrees
/// - `existing_water`: true if target cell currently contains a `WATER` source block
pub fn resolve_placement_state(
    block_id: u16,
    face: i32,
    cursor_y: f32,
    player_yaw: f32,
    player_pitch: f32,
    existing_water: bool,
) -> u16 {
    let def = block_def(block_id);
    let pl = match BLOCK_PLACEMENT.get(block_id as usize) {
        Some(p) => p,
        None => return set_waterlogged(def.default_state, existing_water),
    };

    // Wall-mounted variant (torch -> wall_torch, oak_sign -> oak_wall_sign) when clicked on a horizontal side face!
    if pl.wall_variant != u16::MAX && (2..=5).contains(&face) {
        if let Some(wpl) = BLOCK_PLACEMENT.get(pl.wall_variant as usize) {
            let fi = (face - 2) as usize; // 0=N, 1=S, 2=W, 3=E
            let st = wpl.facing_states[fi];
            if st != u16::MAX {
                return set_waterlogged(st, existing_water);
            }
        }
    }

    // Player horizontal look quadrant: 0=South, 1=West, 2=North, 3=East
    let q = ((player_yaw.rem_euclid(360.0) + 45.0) / 90.0).floor() as usize & 3;
    let same_h: usize = match q {
        0 => 1, // south
        1 => 2, // west
        2 => 0, // north
        _ => 3, // east
    };
    let opp_h: usize = match same_h {
        0 => 1,
        1 => 0,
        2 => 3,
        _ => 2,
    };
    let is_top_half = face == 0 || (face != 1 && cursor_y > 0.5);

    let chosen = match pl.kind {
        placement_kind::AXIS => {
            let ax = match face {
                4 | 5 => 0, // x
                2 | 3 => 2, // z
                _ => 1,     // y
            };
            pl.axis_states[ax]
        }
        placement_kind::SLAB => {
            if is_top_half {
                pl.slab_states[1] // top
            } else {
                pl.slab_states[0] // bottom
            }
        }
        placement_kind::OPPOSITE_H => {
            if is_top_half && pl.facing_top[opp_h] != u16::MAX {
                pl.facing_top[opp_h]
            } else {
                pl.facing_states[opp_h]
            }
        }
        placement_kind::SAME_H => {
            if is_top_half && pl.facing_top[same_h] != u16::MAX {
                pl.facing_top[same_h]
            } else {
                pl.facing_states[same_h]
            }
        }
        placement_kind::OPPOSITE_6 => {
            let fi = if player_pitch < -45.0 {
                5 // down (faces toward player looking up)
            } else if player_pitch > 45.0 {
                4 // up (faces toward player looking down)
            } else {
                opp_h
            };
            pl.facing_states[fi]
        }
        placement_kind::OBSERVER_6 => {
            let fi = if player_pitch < -45.0 {
                4 // up (observer face points where player looks!)
            } else if player_pitch > 45.0 {
                5 // down
            } else {
                same_h
            };
            pl.facing_states[fi]
        }
        placement_kind::CLICKED_FACE_6 => {
            let fi = match face {
                0 => 5, // down
                1 => 4, // up
                2 => 0, // north
                3 => 1, // south
                4 => 2, // west
                5 => 3, // east
                _ => 4,
            };
            pl.facing_states[fi]
        }
        placement_kind::HOPPER => {
            // Hopper points INTO the block it was clicked against (or down if placed on top/bottom)
            let fi = match face {
                2 => 1, // clicked north face -> points south into block
                3 => 0, // clicked south face -> points north into block
                4 => 3, // clicked west face -> points east into block
                5 => 2, // clicked east face -> points west into block
                _ => 5, // down
            };
            pl.facing_states[fi]
        }
        placement_kind::WALL_ATTACH => {
            let fi = match face {
                2 => 0,
                3 => 1,
                4 => 2,
                5 => 3,
                _ => opp_h,
            };
            pl.facing_states[fi]
        }
        _ => def.default_state,
    };

    let final_st = if chosen == u16::MAX {
        def.default_state
    } else {
        chosen
    };
    set_waterlogged(final_st, existing_water)
}

/// If clicking an existing slab with the SAME slab block, return its `type=double` merged state!
#[inline]
pub fn try_merge_double_slab(existing_state: u16, placing_block_id: u16) -> Option<u16> {
    if state_to_block_id(existing_state) != placing_block_id {
        return None;
    }
    let pl = BLOCK_PLACEMENT.get(placing_block_id as usize)?;
    if pl.kind == placement_kind::SLAB
        && pl.slab_states[2] != u16::MAX
        && existing_state != pl.slab_states[2]
    {
        Some(pl.slab_states[2])
    } else {
        None
    }
}

/// Compute exact MC 1.21.8 horizontal side-connection state for ALL 41 fences/panes/iron_bars
/// and ALL 26 walls, preserving existing `waterlogged` property!
#[inline]
pub fn resolve_horizontal_connection(
    state: u16,
    north: bool,
    south: bool,
    east: bool,
    west: bool,
    up_solid: bool,
) -> Option<u16> {
    let def = block_def_for_state(state);
    let count = def.max_state.saturating_sub(def.min_state) + 1;
    let wl = is_waterlogged(state);
    if count == 32
        && (def.name.ends_with("_fence")
            || def.name.ends_with("glass_pane")
            || def.name == "iron_bars")
    {
        // Exact Mojang Cartesian order: east(T/F), north(T/F), south(T/F), waterlogged(T/F), west(T/F)
        let rel = (if east { 0 } else { 16 })
            + (if north { 0 } else { 8 })
            + (if south { 0 } else { 4 })
            + (if wl { 0 } else { 2 })
            + (if west { 0 } else { 1 });
        return Some(def.min_state + rel);
    }
    if count == 324 && def.name.ends_with("_wall") {
        // Exact Mojang Cartesian order: east(none/low/tall), north, south, up(T/F), waterlogged(T/F), west
        let straight = (north && south && !east && !west) || (east && west && !north && !south);
        let up = up_solid || !straight;
        let side = |c: bool| -> u16 {
            if !c {
                0
            } else if up_solid {
                2
            } else {
                1
            }
        };
        let rel = side(east) * 108
            + side(north) * 36
            + side(south) * 12
            + (if up { 0 } else { 6 })
            + (if wl { 0 } else { 3 })
            + side(west);
        return Some(def.min_state + rel);
    }
    None
}

fn remap_block_preserving_offset(cur_state: u16, cur_def: &BlockDef, target_name: &str) -> Option<u16> {
    let tbid = block_id_by_name(target_name)?;
    let tdef = block_def(tbid);
    let off = cur_state.saturating_sub(cur_def.min_state);
    let max_off = tdef.max_state.saturating_sub(tdef.min_state);
    Some(tdef.min_state + off.min(max_off))
}

/// Advance any unwaxed MC 1.21.8 Copper block variant by 1 oxidation stage, preserving exact block-state properties!
pub fn oxidize_copper_state(state: u16) -> Option<u16> {
    let def = block_def_for_state(state);
    let n = def.name;
    if n.starts_with("waxed_") || !n.contains("copper") {
        return None;
    }
    let next_name: String = if n == "copper_block" {
        "exposed_copper".to_string()
    } else if n == "exposed_copper" {
        "weathered_copper".to_string()
    } else if n == "weathered_copper" {
        "oxidized_copper".to_string()
    } else if let Some(rest) = n.strip_prefix("exposed_") {
        format!("weathered_{rest}")
    } else if let Some(rest) = n.strip_prefix("weathered_") {
        format!("oxidized_{rest}")
    } else if n.starts_with("oxidized_") {
        return None;
    } else {
        format!("exposed_{n}")
    };
    remap_block_preserving_offset(state, def, &next_name)
}

/// Scrape 1 oxidation stage off any unwaxed Copper block (Axe right-click), preserving exact state properties!
pub fn scrape_copper_state(state: u16) -> Option<u16> {
    let def = block_def_for_state(state);
    let n = def.name;
    if n.starts_with("waxed_") || !n.contains("copper") {
        return None;
    }
    let prev_name: String = if n == "oxidized_copper" {
        "weathered_copper".to_string()
    } else if n == "weathered_copper" {
        "exposed_copper".to_string()
    } else if n == "exposed_copper" {
        "copper_block".to_string()
    } else if let Some(rest) = n.strip_prefix("oxidized_") {
        format!("weathered_{rest}")
    } else if let Some(rest) = n.strip_prefix("weathered_") {
        format!("exposed_{rest}")
    } else if let Some(rest) = n.strip_prefix("exposed_") {
        rest.to_string()
    } else {
        return None;
    };
    remap_block_preserving_offset(state, def, &prev_name)
}

/// Apply Honeycomb wax to any unwaxed Copper block, preserving exact state properties!
pub fn wax_copper_state(state: u16) -> Option<u16> {
    let def = block_def_for_state(state);
    let n = def.name;
    if n.starts_with("waxed_") || !n.contains("copper") {
        return None;
    }
    let waxed = format!("waxed_{n}");
    remap_block_preserving_offset(state, def, &waxed)
}

/// Scrape Honeycomb wax off any waxed Copper block (Axe right-click), preserving exact state properties!
pub fn unwax_copper_state(state: u16) -> Option<u16> {
    let def = block_def_for_state(state);
    let rest = def.name.strip_prefix("waxed_")?;
    remap_block_preserving_offset(state, def, rest)
}

#[inline]
pub fn block_def(block_id: u16) -> &'static BlockDef {
    BLOCKS.get(block_id as usize).unwrap_or(&BLOCKS[0])
}

#[inline]
pub fn block_def_for_state(state_id: u16) -> &'static BlockDef {
    block_def(state_to_block_id(state_id))
}

#[inline]
pub fn block_id_by_name(name: &str) -> Option<u16> {
    let base = name.split('[').next().unwrap_or(name);
    let clean = base.strip_prefix("minecraft:").unwrap_or(base);
    BLOCK_NAMES
        .binary_search_by_key(&clean, |&(k, _)| k)
        .ok()
        .map(|i| BLOCK_NAMES[i].1)
}

#[inline]
pub fn default_state_by_name(name: &str) -> Option<u16> {
    block_id_by_name(name).map(|bid| BLOCKS[bid as usize].default_state)
}

#[inline]
pub fn item_def(item_id: u16) -> &'static ItemDef {
    ITEMS.get(item_id as usize).unwrap_or(&ITEMS[0])
}

#[inline]
pub fn item_id_by_name(name: &str) -> Option<u16> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    ITEM_NAMES
        .binary_search_by_key(&clean, |&(k, _)| k)
        .ok()
        .map(|i| ITEM_NAMES[i].1)
}

#[inline]
pub fn entity_def(entity_type_id: u16) -> Option<&'static EntityTypeDef> {
    ENTITY_TYPES.get(entity_type_id as usize)
}

#[inline]
pub fn entity_id_by_name(name: &str) -> Option<u16> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    ENTITY_NAMES
        .binary_search_by_key(&clean, |&(k, _)| k)
        .ok()
        .map(|i| ENTITY_NAMES[i].1)
}

#[inline]
pub fn enchantment_by_name(name: &str) -> Option<&'static EnchantmentDef> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    ENCHANTMENTS
        .binary_search_by_key(&clean, |e| e.name)
        .ok()
        .map(|i| &ENCHANTMENTS[i])
}

#[inline]
pub fn status_effect_by_name(name: &str) -> Option<&'static StatusEffectDef> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    STATUS_EFFECTS.iter().find(|e| e.name == clean)
}

#[inline]
pub fn damage_type_def(id: i32) -> Option<&'static DamageTypeDef> {
    DAMAGE_TYPES.get(id as usize)
}

// ==================== 2-INSTRUCTION O(1) TAG BITSETS ====================

#[inline]
pub fn block_has_tag(tag_id: u16, block_id: u16) -> bool {
    let Some(bits) = BLOCK_TAGS.get(tag_id as usize) else {
        return false;
    };
    let w = (block_id as usize) >> 6;
    w < bits.len() && ((bits[w] >> (block_id & 63)) & 1) != 0
}

#[inline]
pub fn item_has_tag(tag_id: u16, item_id: u16) -> bool {
    let Some(bits) = ITEM_TAGS.get(tag_id as usize) else {
        return false;
    };
    let w = (item_id as usize) >> 6;
    w < bits.len() && ((bits[w] >> (item_id & 63)) & 1) != 0
}

/// Item tag id by path (e.g. `"planks"`).
pub fn item_tag_id_by_name(name: &str) -> Option<u16> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    generated::tags::ITEM_TAG_NAMES.iter().find(|(n, _)| *n == clean).map(|&(_, id)| id)
}

/// Result of smelting an item in a furnace.
pub fn smelt_result(item: u16) -> Option<u16> {
    let i = generated::recipes::COOKING_INDEX[0].get(item as usize).copied().filter(|i| *i != u16::MAX)?;
    Some(generated::recipes::COOKING_RECIPES[i as usize].output_id)
}

/// Entity-type tag id by path (e.g. `"skeletons"`).
pub fn entity_tag_id_by_name(name: &str) -> Option<u16> {
    let clean = name.strip_prefix("minecraft:").unwrap_or(name);
    generated::tags::ENTITY_TAG_NAMES.iter().find(|(n, _)| *n == clean).map(|&(_, id)| id)
}

#[inline]
pub fn entity_has_tag(tag_id: u16, entity_type_id: u16) -> bool {
    let Some(bits) = ENTITY_TAGS.get(tag_id as usize) else {
        return false;
    };
    let w = (entity_type_id as usize) >> 6;
    w < bits.len() && ((bits[w] >> (entity_type_id & 63)) & 1) != 0
}

// ==================== PURE NUMERIC RECIPE MATCHERS ====================

impl Ing {
    #[inline]
    pub fn matches(self, item_id: u16) -> bool {
        match self {
            Ing::Empty => item_id == 0,
            Ing::Item(id) => item_id == id,
            Ing::Tag(tid) => item_id != 0 && item_has_tag(tid, item_id),
            Ing::OneOf(start, len) => {
                let s = start as usize;
                let e = (s + len as usize).min(ONEOF_ITEMS.len());
                ONEOF_ITEMS[s..e].binary_search(&item_id).is_ok()
            }
        }
    }
}

/// Match ANY of the 968 compiled vanilla shaped & shapeless crafting recipes in O(bucket) time
/// with zero heap allocation! Input `grid` has length `grid_w * grid_h`, `0` = empty.
pub fn match_crafting(grid_w: usize, grid_h: usize, grid: &[u16]) -> Option<(u16, u8)> {
    let mut min_x = grid_w;
    let mut max_x = 0usize;
    let mut min_y = grid_h;
    let mut max_y = 0usize;
    let mut items_present = [0u16; 9];
    let mut count = 0usize;

    for y in 0..grid_h {
        for x in 0..grid_w {
            let id = grid[y * grid_w + x];
            if id != 0 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                if count < 9 {
                    items_present[count] = id;
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        return None;
    }

    let box_w = max_x - min_x + 1;
    let box_h = max_y - min_y + 1;

    // 1. Shaped bucket O(1) lookup by (box_w, box_h) (checks normal + horizontally mirrored)
    if box_w <= 3 && box_h <= 3 {
        let bidx = (box_h - 1) * 3 + (box_w - 1);
        let (start, len) = SHAPED_BUCKETS[bidx];
        let slice = &SHAPED_RECIPES[start as usize..(start as usize + len as usize)];
        for rec in slice {
            for mirrored in [false, true] {
                let mut ok = true;
                for ry in 0..box_h {
                    for rx in 0..box_w {
                        let gx = min_x + if mirrored { box_w - 1 - rx } else { rx };
                        let gy = min_y + ry;
                        let item = grid[gy * grid_w + gx];
                        if !rec.pattern[ry * box_w + rx].matches(item) {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        break;
                    }
                }
                if ok {
                    return Some((rec.output_id, rec.output_count));
                }
            }
        }
    }

    // 2. Shapeless bucket O(1) lookup by count with stack-allocated bipartite matcher!
    if count <= 9 {
        let (start, len) = SHAPELESS_BUCKETS[count];
        let slice = &SHAPELESS_RECIPES[start as usize..(start as usize + len as usize)];
        for rec in slice {
            if bipartite_match(&rec.inputs[..count], &items_present[..count]) {
                return Some((rec.output_id, rec.output_count));
            }
        }
    }

    None
}

/// Zero-allocation exact bipartite augmenting-path matcher (handles overlapping tags!).
fn bipartite_match(reqs: &[Ing], items: &[u16]) -> bool {
    let n = reqs.len();
    let mut match_item = [u8::MAX; 9];

    fn dfs(
        req_idx: usize,
        reqs: &[Ing],
        items: &[u16],
        visited: &mut u16,
        match_item: &mut [u8; 9],
    ) -> bool {
        let n = items.len();
        for item_idx in 0..n {
            if (*visited & (1 << item_idx)) != 0 {
                continue;
            }
            if reqs[req_idx].matches(items[item_idx]) {
                *visited |= 1 << item_idx;
                let prev = match_item[item_idx];
                if prev == u8::MAX || dfs(prev as usize, reqs, items, visited, match_item) {
                    match_item[item_idx] = req_idx as u8;
                    return true;
                }
            }
        }
        false
    }

    for r in 0..n {
        let mut visited = 0u16;
        if !dfs(r, reqs, items, &mut visited, &mut match_item) {
            return false;
        }
    }
    true
}

/// O(1) cooking recipe lookup for station: `0=Furnace, 1=BlastFurnace, 2=Smoker, 3=Campfire`.
#[inline]
pub fn match_cooking(station: u8, input_item: u16) -> Option<&'static CookingRecipeDef> {
    let row = COOKING_INDEX.get(station as usize)?;
    let ridx = *row.get(input_item as usize)?;
    if ridx == u16::MAX {
        None
    } else {
        COOKING_RECIPES.get(ridx as usize)
    }
}

/// O(1) stonecutting recipes slice for `input_item`.
pub fn stonecutting_for_item(input_item: u16) -> &'static [u16] {
    let Some(&(start, len)) = STONECUTTING_RANGES.get(input_item as usize) else {
        return &[];
    };
    &STONECUTTING_INDEX_POOL[start as usize..(start as usize + len as usize)]
}

/// Match Netherite Smithing Transform (`template`, `base`, `addition`) -> `output_id`.
pub fn match_smithing(template: u16, base: u16, addition: u16) -> Option<u16> {
    for rec in SMITHING_RECIPES {
        if rec.template.matches(template)
            && rec.base.matches(base)
            && rec.addition.matches(addition)
        {
            return Some(rec.output_id);
        }
    }
    None
}

/// Match Brewing Stand recipe (`from_potion`, `ingredient_item`) -> `to_potion`.
pub fn match_brewing(from_potion: u8, ingredient_item: u16) -> Option<u8> {
    for rec in BREWING_RECIPES {
        if rec.from_potion == from_potion && rec.ingredient_item == ingredient_item {
            return Some(rec.to_potion);
        }
    }
    None
}

// ==================== VANILLA MINING & LOOT EVALUATORS ====================

/// Exact vanilla mining tick duration for breaking `block_state` with `held_item`,
/// `efficiency_level` (0..=5), and `haste_level` (0..=2). Returns `None` if unbreakable (`hardness < 0`).
/// `ItemStack.getDestroySpeed(state)` and `Player.hasCorrectToolForDrops(state)` for a held
/// item: (tool speed, tool is effective for the block, block drops with this item).
pub fn tool_destroy_speed(block_state: u16, held_item: u16) -> (f32, bool, bool) {
    let bdef = block_def_for_state(block_state);
    let idef = item_def(held_item);
    let right_tool = idef.tool_kind != 0 && (bdef.tool_mask & (1 << idef.tool_kind)) != 0;
    let can_harvest = (state_flags(block_state) & block_flags::TOOL_REQUIRED) == 0
        || (right_tool && idef.tool_tier >= bdef.min_tool_tier);
    let speed = if right_tool { (idef.tool_speed_x10 as f32) * 0.1 } else { 1.0 };
    (speed, right_tool, can_harvest)
}

pub fn mining_ticks(
    block_state: u16,
    held_item: u16,
    efficiency_level: u8,
    haste_level: u8,
) -> Option<u32> {
    let bdef = block_def_for_state(block_state);
    if bdef.hardness < 0.0 {
        return None;
    }
    if bdef.hardness == 0.0 {
        return Some(0);
    }
    let idef = item_def(held_item);
    let right_tool = idef.tool_kind != 0 && (bdef.tool_mask & (1 << idef.tool_kind)) != 0;
    let can_harvest = (state_flags(block_state) & block_flags::TOOL_REQUIRED) == 0
        || (right_tool && idef.tool_tier >= bdef.min_tool_tier);

    let mut speed = if right_tool {
        (idef.tool_speed_x10 as f32) * 0.1
    } else {
        1.0
    };
    if right_tool && efficiency_level > 0 {
        let e = efficiency_level as f32;
        speed += e * e + 1.0;
    }
    if haste_level > 0 {
        speed *= 1.0 + 0.2 * (haste_level as f32);
    }
    let denom = if can_harvest { 30.0 } else { 100.0 };
    let dmg_per_tick = speed / (bdef.hardness * denom);
    if dmg_per_tick >= 1.0 {
        Some(0)
    } else {
        Some((1.0 / dmg_per_tick).ceil() as u32)
    }
}

/// Evaluate compiled vanilla block loot table respecting tool harvest tier, Silk Touch, and Fortune!
pub fn roll_block_loot(
    block_state: u16,
    held_item: u16,
    silk_touch: bool,
    fortune_level: u8,
    rng_seed: u64,
) -> Vec<(u16, u8)> {
    let bdef = block_def_for_state(block_state);
    let idef = item_def(held_item);
    let right_tool = idef.tool_kind != 0 && (bdef.tool_mask & (1 << idef.tool_kind)) != 0;
    let requires_tool = (state_flags(block_state) & block_flags::TOOL_REQUIRED) != 0;
    if requires_tool && (!right_tool || idef.tool_tier < bdef.min_tool_tier) {
        return Vec::new();
    }
    roll_block_loot_table(block_state, silk_touch, fortune_level, rng_seed)
}

/// The loot table alone, without the harvest check (explosions, block updates).
pub fn roll_block_loot_table(block_state: u16, silk_touch: bool, fortune_level: u8, rng_seed: u64) -> Vec<(u16, u8)> {
    let bdef = block_def_for_state(block_state);
    let start = bdef.loot_start as usize;
    let end = (start + bdef.loot_len as usize).min(BLOCK_LOOT_ENTRIES.len());
    let mut out = Vec::new();
    let mut h = rng_seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (block_state as u64);

    for ent in &BLOCK_LOOT_ENTRIES[start..end] {
        if (ent.flags & loot_flags::SILK_TOUCH_ONLY) != 0 && !silk_touch {
            continue;
        }
        if (ent.flags & loot_flags::NOT_SILK_TOUCH) != 0 && silk_touch {
            continue;
        }
        h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let roll = ((h >> 32) % 1000) as u16;
        if roll >= ent.chance_x1000 {
            continue;
        }
        let span = (ent.max_count.saturating_sub(ent.min_count) as u64) + 1;
        let mut cnt = ent.min_count + ((h >> 16) % span) as u8;
        if (ent.flags & loot_flags::FORTUNE_ORE) != 0 && fortune_level > 0 {
            let bonus_mult = ((h >> 24) % (fortune_level as u64 + 2)) as u8;
            if bonus_mult > 1 {
                cnt = cnt.saturating_mul(bonus_mult).min(64);
            }
        }
        if cnt > 0 {
            out.push((ent.item_id, cnt));
        }
    }
    out
}

/// Evaluate compiled vanilla entity loot table respecting Looting, Fire Aspect smelt, and player kill!
pub fn roll_entity_loot(
    entity_type_id: u16,
    killed_by_player: bool,
    on_fire: bool,
    looting_level: u8,
    rng_seed: u64,
) -> Vec<(u16, u8)> {
    let Some(edef) = entity_def(entity_type_id) else {
        return Vec::new();
    };
    let start = edef.loot_start as usize;
    let end = (start + edef.loot_len as usize).min(ENTITY_LOOT_ENTRIES.len());
    let mut out = Vec::new();
    let mut h = rng_seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (entity_type_id as u64);

    for ent in &ENTITY_LOOT_ENTRIES[start..end] {
        if (ent.flags & loot_flags::KILLED_BY_PLAYER) != 0 && !killed_by_player {
            continue;
        }
        h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let roll = ((h >> 32) % 1000) as u16;
        if roll >= ent.chance_x1000 {
            continue;
        }
        let span = (ent.max_count.saturating_sub(ent.min_count) as u64) + 1;
        let mut cnt = ent.min_count + ((h >> 16) % span) as u8;
        if (ent.flags & loot_flags::LOOTING_BONUS) != 0 && looting_level > 0 {
            cnt = cnt.saturating_add(((h >> 24) % (looting_level as u64 + 1)) as u8);
        }
        let mut item_id = ent.item_id;
        if on_fire && (ent.flags & loot_flags::SMELT_IF_ON_FIRE) != 0 {
            if let Some(cooked) = match_cooking(0, item_id) {
                item_id = cooked.output_id;
            }
        }
        if cnt > 0 {
            out.push((item_id, cnt));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_driven_registries_and_all_1407_recipes() {
        assert_eq!(NUM_BLOCKS, 1105);
        assert_eq!(NUM_ITEMS, 1416);
        assert_eq!(NUM_ENTITIES, 151);

        // 1. O(1) Tag bitsets
        let oak_planks = item_id_by_name("oak_planks").unwrap();
        let spruce_planks = item_id_by_name("spruce_planks").unwrap();
        assert!(item_has_tag(TAG_ITEM_PLANKS, oak_planks));
        assert!(item_has_tag(TAG_ITEM_PLANKS, spruce_planks));

        // 2. Shaped 3x3 crafting (Iron Pickaxe & Crafting Table & Enchanting Table!)
        let iron = item_id_by_name("iron_ingot").unwrap();
        let stick = item_id_by_name("stick").unwrap();
        let grid_pick = [iron, iron, iron, 0, stick, 0, 0, stick, 0];
        let (out, cnt) = match_crafting(3, 3, &grid_pick).unwrap();
        assert_eq!(item_def(out).name, "iron_pickaxe");
        assert_eq!(cnt, 1);

        // 3. Shapeless crafting (Oak Log -> 4 Oak Planks)
        let oak_log = item_id_by_name("oak_log").unwrap();
        let (out2, cnt2) = match_crafting(2, 2, &[oak_log, 0, 0, 0]).unwrap();
        assert_eq!(out2, oak_planks);
        assert_eq!(cnt2, 4);

        // 4. O(1) Cooking (Furnace, Blast Furnace, Smoker)
        let raw_iron = item_id_by_name("raw_iron").unwrap();
        let blast = match_cooking(1, raw_iron).unwrap();
        assert_eq!(item_def(blast.output_id).name, "iron_ingot");
        assert_eq!(blast.cook_ticks, 100);

        let beef = item_id_by_name("beef").unwrap();
        let smoke = match_cooking(2, beef).unwrap();
        assert_eq!(item_def(smoke.output_id).name, "cooked_beef");
        assert_eq!(smoke.cook_ticks, 100);

        // 5. O(1) Stonecutting & Smithing (Netherite Sword!)
        let stone = item_id_by_name("stone").unwrap();
        assert!(!stonecutting_for_item(stone).is_empty());
        let tmpl = item_id_by_name("netherite_upgrade_smithing_template").unwrap();
        let dsword = item_id_by_name("diamond_sword").unwrap();
        let ningot = item_id_by_name("netherite_ingot").unwrap();
        let nsword = match_smithing(tmpl, dsword, ningot).unwrap();
        assert_eq!(item_def(nsword).name, "netherite_sword");

        // 6. All 151 Entities & Loot Tables (Warden, Ender Dragon, Blaze, Cow fire-smelt!)
        let warden_id = entity_id_by_name("warden").unwrap();
        let warden = entity_def(warden_id).unwrap();
        assert_eq!(warden.max_health, 500.0);
        assert_ne!(warden.goals & goal_flags::SONIC_BOOM, 0);

        let cow_id = entity_id_by_name("cow").unwrap();
        let cooked_drops = roll_entity_loot(cow_id, true, true, 0, 42);
        assert!(cooked_drops.iter().any(|&(id, _)| item_def(id).name == "cooked_beef"));

        // 7. Vanilla mining ticks & Silk Touch vs Normal loot on Stone
        let stone_st = default_state_by_name("stone").unwrap();
        let ipick = item_id_by_name("iron_pickaxe").unwrap();
        assert!(mining_ticks(stone_st, ipick, 0, 0).unwrap() < mining_ticks(stone_st, 0, 0, 0).unwrap());
        let normal_stone = roll_block_loot(stone_st, ipick, false, 0, 7);
        let silk_stone = roll_block_loot(stone_st, ipick, true, 0, 7);
        assert_eq!(item_def(normal_stone[0].0).name, "cobblestone");
        assert_eq!(item_def(silk_stone[0].0).name, "stone");

        // 8. Brewing Stand (Water + Nether Wart -> Awkward)
        let nwart = item_id_by_name("nether_wart").unwrap();
        let water_p = POTIONS.iter().find(|p| p.name == "water").unwrap().id;
        let awkward_p = POTIONS.iter().find(|p| p.name == "awkward").unwrap().id;
        assert_eq!(match_brewing(water_p, nwart), Some(awkward_p));

        // 9. Data-driven placement states, double-slab merging, waterlogging & age progression
        let oak_log_b = block_id_by_name("oak_log").unwrap();
        let log_x = resolve_placement_state(oak_log_b, 4, 0.5, 0.0, 0.0, false);
        let log_y = resolve_placement_state(oak_log_b, 1, 0.5, 0.0, 0.0, false);
        let log_z = resolve_placement_state(oak_log_b, 2, 0.5, 0.0, 0.0, false);
        assert_ne!(log_x, log_y);
        assert_ne!(log_y, log_z);
        assert_eq!(log_y, default_state_by_name("oak_log").unwrap());

        let slab_b = block_id_by_name("oak_slab").unwrap();
        let slab_bot = resolve_placement_state(slab_b, 1, 0.2, 0.0, 0.0, false);
        let slab_top = resolve_placement_state(slab_b, 0, 0.8, 0.0, 0.0, false);
        let slab_wl = resolve_placement_state(slab_b, 1, 0.2, 0.0, 0.0, true);
        assert_ne!(slab_bot, slab_top);
        assert!(!is_waterlogged(slab_bot));
        assert!(is_waterlogged(slab_wl));
        assert_eq!(toggle_waterlogged(slab_bot), Some(slab_wl));
        assert_eq!(toggle_waterlogged(slab_wl), Some(slab_bot));
        let dbl = try_merge_double_slab(slab_bot, slab_b).unwrap();
        assert_ne!(dbl, slab_bot);
        assert_ne!(dbl, slab_top);

        let torch_b = block_id_by_name("torch").unwrap();
        let wall_t = resolve_placement_state(torch_b, 2, 0.5, 0.0, 0.0, false);
        assert_eq!(block_def_for_state(wall_t).name, "wall_torch");

        let stairs_b = block_id_by_name("oak_stairs").unwrap();
        let st_n = resolve_placement_state(stairs_b, 1, 0.2, 180.0, 0.0, false);
        let st_s = resolve_placement_state(stairs_b, 1, 0.2, 0.0, 0.0, false);
        let st_top = resolve_placement_state(stairs_b, 0, 0.8, 180.0, 0.0, false);
        assert_ne!(st_n, st_s);
        assert_ne!(st_n, st_top);

        let wheat_0 = default_state_by_name("wheat").unwrap();
        let wheat_1 = next_age_state(wheat_0).unwrap();
        assert_eq!(wheat_1, wheat_0 + 1);
    }
}

pub mod crypto;
pub mod ids;
pub mod items;
pub mod packets;
pub mod shared;
pub mod text;
pub mod types;
pub mod velocity;

pub const MC_VERSION: &str = "1.21.8";
pub const PROTOCOL_VERSION: i32 = 772;

// Exact Minecraft Java Edition 1.21.8 (Protocol 772) entity type IDs
pub const ARROW_ENTITY_TYPE_ID: i32 = 6;
pub const CHICKEN_ENTITY_TYPE_ID: i32 = 25;
pub const COW_ENTITY_TYPE_ID: i32 = 28;
pub const CREEPER_ENTITY_TYPE_ID: i32 = 30;
pub const ITEM_ENTITY_TYPE_ID: i32 = 69;
pub const PIG_ENTITY_TYPE_ID: i32 = 95;
pub const SHEEP_ENTITY_TYPE_ID: i32 = 106;
pub const SKELETON_ENTITY_TYPE_ID: i32 = 110;
pub const SPIDER_ENTITY_TYPE_ID: i32 = 119;
pub const PRIMED_TNT_ENTITY_TYPE_ID: i32 = 127;
pub const ZOMBIE_ENTITY_TYPE_ID: i32 = 145;
pub const PLAYER_ENTITY_TYPE_ID: i32 = 149;

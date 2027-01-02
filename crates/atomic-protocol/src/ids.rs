//! Exact Minecraft Java Edition 1.21.8 (Protocol 772) packet, menu, dimension & damage IDs.

pub mod handshake_sb {
    pub const INTENTION: i32 = 0x00;
}

pub mod status_sb {
    pub const STATUS_REQUEST: i32 = 0x00;
    pub const PING_REQUEST: i32 = 0x01;
}

pub mod status_cb {
    pub const STATUS_RESPONSE: i32 = 0x00;
    pub const PONG_RESPONSE: i32 = 0x01;
}

pub mod login_sb {
    pub const HELLO: i32 = 0x00;
    pub const KEY: i32 = 0x01;
    pub const CUSTOM_QUERY_ANSWER: i32 = 0x02;
    pub const LOGIN_ACKNOWLEDGED: i32 = 0x03;
}

pub mod login_cb {
    pub const LOGIN_DISCONNECT: i32 = 0x00;
    pub const HELLO: i32 = 0x01; // Encryption Request
    pub const LOGIN_FINISHED: i32 = 0x02;
    pub const LOGIN_COMPRESSION: i32 = 0x03;
    pub const CUSTOM_QUERY: i32 = 0x04;
}

pub mod config_sb {
    pub const CLIENT_INFORMATION: i32 = 0x00;
    pub const COOKIE_RESPONSE: i32 = 0x01;
    pub const CUSTOM_PAYLOAD: i32 = 0x02;
    pub const FINISH_CONFIGURATION: i32 = 0x03;
    pub const KEEP_ALIVE: i32 = 0x04;
    pub const RESOURCE_PACK: i32 = 0x06;
    pub const SELECT_KNOWN_PACKS: i32 = 0x07;
}

pub mod config_cb {
    pub const COOKIE_REQUEST: i32 = 0x00;
    pub const CUSTOM_PAYLOAD: i32 = 0x01;
    pub const DISCONNECT: i32 = 0x02;
    pub const FINISH_CONFIGURATION: i32 = 0x03;
    pub const KEEP_ALIVE: i32 = 0x04;
    pub const RESET_CHAT: i32 = 0x06;
    pub const REGISTRY_DATA: i32 = 0x07;
    pub const RESOURCE_PACK_PUSH: i32 = 0x09;
    pub const UPDATE_ENABLED_FEATURES: i32 = 0x0C;
    pub const UPDATE_TAGS: i32 = 0x0D;
    pub const SELECT_KNOWN_PACKS: i32 = 0x0E;
}

pub mod play_sb {
    pub const BLOCK_ENTITY_TAG_QUERY: i32 = 0x01;
    pub const BUNDLE_ITEM_SELECTED: i32 = 0x02;
    pub const CHANGE_DIFFICULTY: i32 = 0x03;
    pub const COMMAND_SUGGESTION: i32 = 0x0E;
    pub const CONFIGURATION_ACKNOWLEDGED: i32 = 0x0F;
    pub const ENTITY_TAG_QUERY: i32 = 0x18;
    pub const LOCK_DIFFICULTY: i32 = 0x1C;
    pub const SET_COMMAND_BLOCK: i32 = 0x35;
    pub const SET_COMMAND_MINECART: i32 = 0x36;
    pub const TELEPORT_TO_ENTITY: i32 = 0x3D;
    pub const SEEN_ADVANCEMENTS: i32 = 0x31;
    pub const PLACE_RECIPE: i32 = 0x26;
    pub const RECIPE_BOOK_CHANGE_SETTINGS: i32 = 0x2D;
    pub const RECIPE_BOOK_SEEN_RECIPE: i32 = 0x2E;
    pub const ACCEPT_TELEPORTATION: i32 = 0x00;
    pub const CHAT_COMMAND: i32 = 0x06;
    pub const CHAT: i32 = 0x08;
    pub const CHUNK_BATCH_RECEIVED: i32 = 0x0A;
    pub const CLIENT_COMMAND: i32 = 0x0B;
    pub const CLIENT_TICK_END: i32 = 0x0C;
    pub const CONTAINER_BUTTON_CLICK: i32 = 0x10;
    pub const CONTAINER_CLICK: i32 = 0x11;
    pub const CONTAINER_CLOSE: i32 = 0x12;
    pub const CONTAINER_SLOT_STATE_CHANGED: i32 = 0x13;
    pub const CLIENT_INFORMATION: i32 = 0x0D;
    pub const EDIT_BOOK: i32 = 0x17;
    pub const INTERACT: i32 = 0x19;
    pub const KEEP_ALIVE: i32 = 0x1B;
    pub const MOVE_PLAYER_POS: i32 = 0x1D;
    pub const MOVE_PLAYER_POS_ROT: i32 = 0x1E;
    pub const MOVE_PLAYER_ROT: i32 = 0x1F;
    pub const MOVE_PLAYER_STATUS_ONLY: i32 = 0x20;
    pub const MOVE_VEHICLE: i32 = 0x21;
    pub const PADDLE_BOAT: i32 = 0x22;
    pub const PLAYER_ACTION: i32 = 0x28;
    pub const PLAYER_COMMAND: i32 = 0x29;
    pub const PLAYER_INPUT: i32 = 0x2A;
    pub const PLAYER_LOADED: i32 = 0x2B;
    pub const RENAME_ITEM: i32 = 0x2F;
    pub const RESOURCE_PACK: i32 = 0x30;
    pub const CUSTOM_CLICK_ACTION: i32 = 0x41;
    pub const SELECT_TRADE: i32 = 0x32;
    pub const SET_BEACON: i32 = 0x33;
    pub const SET_CARRIED_ITEM: i32 = 0x34;
    pub const SET_CREATIVE_MODE_SLOT: i32 = 0x37;
    pub const SWING: i32 = 0x3C;
    pub const SIGN_UPDATE: i32 = 0x3B;
    pub const PICK_ITEM_FROM_BLOCK: i32 = 0x23;
    pub const PICK_ITEM_FROM_ENTITY: i32 = 0x24;
    pub const PLAYER_ABILITIES: i32 = 0x27;
    pub const CHAT_COMMAND_SIGNED: i32 = 0x07;
    pub const CHANGE_GAME_MODE: i32 = 0x04;
    pub const PING_REQUEST: i32 = 0x25;
    pub const USE_ITEM_ON: i32 = 0x3F;
    pub const USE_ITEM: i32 = 0x40;
}

pub mod play_cb {
    pub const AWARD_STATS: i32 = 0x03;
    pub const COMMAND_SUGGESTIONS: i32 = 0x0F;
    pub const PLAYER_CHAT: i32 = 0x3A;
    pub const TAG_QUERY: i32 = 0x74;
    pub const BUNDLE_DELIMITER: i32 = 0x00;
    pub const ADD_ENTITY: i32 = 0x01;
    pub const ANIMATE: i32 = 0x02;
    pub const PLAYER_COMBAT_KILL: i32 = 0x3D;
    pub const BLOCK_CHANGED_ACK: i32 = 0x04;
    pub const BLOCK_DESTRUCTION: i32 = 0x05;
    pub const BLOCK_ENTITY_DATA: i32 = 0x06;
    pub const BLOCK_UPDATE: i32 = 0x08;
    pub const BOSS_EVENT: i32 = 0x09;
    pub const CHANGE_DIFFICULTY: i32 = 0x0A;
    pub const CHUNK_BATCH_FINISHED: i32 = 0x0B;
    pub const CHUNK_BATCH_START: i32 = 0x0C;
    pub const CONTAINER_CLOSE: i32 = 0x11;
    pub const CONTAINER_SET_CONTENT: i32 = 0x12;
    pub const CONTAINER_SET_DATA: i32 = 0x13;
    pub const CONTAINER_SET_SLOT: i32 = 0x14;
    pub const BLOCK_EVENT: i32 = 0x07;
    pub const DAMAGE_EVENT: i32 = 0x19;
    pub const COOLDOWN: i32 = 0x16;
    pub const DISCONNECT: i32 = 0x1C;
    pub const ENTITY_EVENT: i32 = 0x1E;
    pub const ENTITY_POSITION_SYNC: i32 = 0x1F;
    pub const EXPLODE: i32 = 0x20;
    pub const FORGET_LEVEL_CHUNK: i32 = 0x21;
    pub const COMMANDS: i32 = 0x10;
    pub const WAYPOINT: i32 = 0x83;
    pub const PLAYER_ROTATION: i32 = 0x42;
    pub const PONG_RESPONSE: i32 = 0x37;
    pub const RECIPE_BOOK_ADD: i32 = 0x43;
    pub const RECIPE_BOOK_REMOVE: i32 = 0x44;
    pub const PLACE_GHOST_RECIPE: i32 = 0x38;
    pub const SELECT_ADVANCEMENTS_TAB: i32 = 0x4E;
    pub const UPDATE_ADVANCEMENTS: i32 = 0x7B;
    pub const RECIPE_BOOK_SETTINGS: i32 = 0x45;
    pub const SERVER_DATA: i32 = 0x4F;
    pub const SET_SIMULATION_DISTANCE: i32 = 0x68;
    pub const UPDATE_RECIPES: i32 = 0x7E;
    pub const GAME_EVENT: i32 = 0x22;
    pub const HORSE_SCREEN_OPEN: i32 = 0x23;
    pub const HURT_ANIMATION: i32 = 0x24;
    pub const KEEP_ALIVE: i32 = 0x26;
    pub const LEVEL_CHUNK_WITH_LIGHT: i32 = 0x27;
    pub const LEVEL_EVENT: i32 = 0x28;
    pub const LIGHT_UPDATE: i32 = 0x2A;
    pub const LOGIN: i32 = 0x2B;
    pub const MAP_ITEM_DATA: i32 = 0x2C;
    pub const MERCHANT_OFFERS: i32 = 0x2D;
    pub const MOVE_ENTITY_POS: i32 = 0x2E;
    pub const MOVE_ENTITY_POS_ROT: i32 = 0x2F;
    pub const MOVE_ENTITY_ROT: i32 = 0x31;
    pub const MOVE_VEHICLE: i32 = 0x32;
    pub const OPEN_BOOK: i32 = 0x33;
    pub const OPEN_SCREEN: i32 = 0x34;
    pub const OPEN_SIGN_EDITOR: i32 = 0x35;
    pub const PLAYER_ABILITIES: i32 = 0x39;
    pub const PLAYER_INFO_REMOVE: i32 = 0x3E;
    pub const PLAYER_INFO_UPDATE: i32 = 0x3F;
    pub const PLAYER_POSITION: i32 = 0x41;
    pub const REMOVE_ENTITIES: i32 = 0x46;
    pub const REMOVE_MOB_EFFECT: i32 = 0x47;
    pub const RESOURCE_PACK_PUSH: i32 = 0x4A;
    pub const RESPAWN: i32 = 0x4B;
    pub const ROTATE_HEAD: i32 = 0x4C;
    pub const SECTION_BLOCKS_UPDATE: i32 = 0x4D;
    pub const SET_CHUNK_CACHE_CENTER: i32 = 0x57;
    pub const SET_CHUNK_CACHE_RADIUS: i32 = 0x58;
    pub const SET_DEFAULT_SPAWN_POSITION: i32 = 0x5A;
    pub const SET_ENTITY_DATA: i32 = 0x5C;
    pub const SET_ENTITY_LINK: i32 = 0x5D;
    pub const SET_ENTITY_MOTION: i32 = 0x5E;
    pub const SET_EQUIPMENT: i32 = 0x5F;
    pub const SET_EXPERIENCE: i32 = 0x60;
    pub const SET_HEALTH: i32 = 0x61;
    pub const SET_HELD_SLOT: i32 = 0x62;
    pub const SET_PASSENGERS: i32 = 0x64;
    pub const SET_TIME: i32 = 0x6A;
    pub const SOUND_ENTITY: i32 = 0x6D;
    pub const SOUND: i32 = 0x6E;
    pub const START_CONFIGURATION: i32 = 0x6F;
    pub const SYSTEM_CHAT: i32 = 0x72;
    pub const TAB_LIST: i32 = 0x73;
    pub const SET_CURSOR_ITEM: i32 = 0x59;
    pub const SET_PLAYER_INVENTORY: i32 = 0x65;
    pub const DISGUISED_CHAT: i32 = 0x1D;
    pub const TAKE_ITEM_ENTITY: i32 = 0x75;
    pub const TELEPORT_ENTITY: i32 = 0x76;
    pub const TICKING_STATE: i32 = 0x78;
    pub const TICKING_STEP: i32 = 0x79;
    pub const CLEAR_TITLES: i32 = 0x0E;
    pub const INITIALIZE_BORDER: i32 = 0x25;
    pub const LEVEL_PARTICLES: i32 = 0x29;
    pub const SET_ACTION_BAR_TEXT: i32 = 0x50;
    pub const SET_BORDER_CENTER: i32 = 0x51;
    pub const SET_BORDER_LERP_SIZE: i32 = 0x52;
    pub const SET_BORDER_SIZE: i32 = 0x53;
    pub const SET_BORDER_WARNING_DELAY: i32 = 0x54;
    pub const SET_BORDER_WARNING_DISTANCE: i32 = 0x55;
    pub const SET_CAMERA: i32 = 0x56;
    pub const SET_DISPLAY_OBJECTIVE: i32 = 0x5B;
    pub const SET_OBJECTIVE: i32 = 0x63;
    pub const RESET_SCORE: i32 = 0x48;
    pub const SET_SCORE: i32 = 0x67;
    pub const SET_PLAYER_TEAM: i32 = 0x66;
    pub const SET_SUBTITLE_TEXT: i32 = 0x69;
    pub const SET_TITLE_TEXT: i32 = 0x6B;
    pub const SET_TITLES_ANIMATION: i32 = 0x6C;
    pub const STOP_SOUND: i32 = 0x70;
    pub const UPDATE_ATTRIBUTES: i32 = 0x7C;
    pub const TRANSFER: i32 = 0x7A;
    pub const PLAYER_LOOK_AT: i32 = 0x40;
    pub const CLEAR_DIALOG: i32 = 0x84;
    pub const SHOW_DIALOG: i32 = 0x85;
    pub const CHUNKS_BIOMES: i32 = 0x0D;
    pub const UPDATE_MOB_EFFECT: i32 = 0x7D;
}

pub mod menu_type {
    pub const GENERIC_9X3: i32 = 2;
    pub const GENERIC_9X6: i32 = 5;
    pub const GENERIC_3X3: i32 = 6;
    pub const ANVIL: i32 = 8;
    pub const BEACON: i32 = 9;
    pub const BLAST_FURNACE: i32 = 10;
    pub const BREWING_STAND: i32 = 11;
    pub const CRAFTING: i32 = 12;
    pub const ENCHANTMENT: i32 = 13;
    pub const FURNACE: i32 = 14;
    pub const GRINDSTONE: i32 = 15;
    pub const HOPPER: i32 = 16;
    pub const LECTERN: i32 = 17;
    pub const LOOM: i32 = 18;
    pub const MERCHANT: i32 = 19;
    pub const SHULKER_BOX: i32 = 20;
    pub const SMITHING: i32 = 21;
    pub const SMOKER: i32 = 22;
    pub const CARTOGRAPHY_TABLE: i32 = 23;
    pub const STONECUTTER: i32 = 24;
}

/// Exact `minecraft:dimension_type` registry indices from `registry_packets.json`.
pub mod dimension_type_id {
    pub const OVERWORLD: i32 = 0;
    pub const OVERWORLD_CAVES: i32 = 1;
    pub const THE_END: i32 = 2;
    pub const THE_NETHER: i32 = 3;
}

/// Exact `minecraft:damage_type` registry indices from `registry_packets.json`.
pub mod damage_type_id {
    pub const ARROW: i32 = 0;
    pub const DROWN: i32 = 6;
    pub const ENDER_PEARL: i32 = 8;
    pub const EXPLOSION: i32 = 9;
    pub const FALL: i32 = 10;
    pub const GENERIC: i32 = 18;
    pub const IN_FIRE: i32 = 21;
    pub const LAVA: i32 = 24;
    pub const MAGIC: i32 = 27;
    pub const MOB_ATTACK: i32 = 28;
    pub const ON_FIRE: i32 = 31;
    pub const OUT_OF_WORLD: i32 = 32;
    pub const PLAYER_ATTACK: i32 = 34;
    pub const SONIC_BOOM: i32 = 36;
    pub const STARVE: i32 = 39;
    pub const THROWN: i32 = 43;
    pub const TRIDENT: i32 = 44;
    pub const WITHER: i32 = 47;
}

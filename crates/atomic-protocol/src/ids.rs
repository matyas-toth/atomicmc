//! Exact Minecraft Java Edition 1.21.8 (Protocol 772) packet IDs.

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
    pub const LOGIN_ACKNOWLEDGED: i32 = 0x03;
}

pub mod login_cb {
    pub const LOGIN_DISCONNECT: i32 = 0x00;
    pub const LOGIN_FINISHED: i32 = 0x02;
    pub const LOGIN_COMPRESSION: i32 = 0x03;
}

pub mod config_sb {
    pub const CLIENT_INFORMATION: i32 = 0x00;
    pub const CUSTOM_PAYLOAD: i32 = 0x02;
    pub const FINISH_CONFIGURATION: i32 = 0x03;
    pub const KEEP_ALIVE: i32 = 0x04;
    pub const SELECT_KNOWN_PACKS: i32 = 0x07;
}

pub mod config_cb {
    pub const CUSTOM_PAYLOAD: i32 = 0x01;
    pub const DISCONNECT: i32 = 0x02;
    pub const FINISH_CONFIGURATION: i32 = 0x03;
    pub const KEEP_ALIVE: i32 = 0x04;
    pub const REGISTRY_DATA: i32 = 0x07;
    pub const UPDATE_TAGS: i32 = 0x0D;
    pub const SELECT_KNOWN_PACKS: i32 = 0x0E;
}

pub mod play_sb {
    pub const ACCEPT_TELEPORTATION: i32 = 0x00;
    pub const CHAT_COMMAND: i32 = 0x06;
    pub const CHAT: i32 = 0x08;
    pub const CHUNK_BATCH_RECEIVED: i32 = 0x0A;
    pub const CLIENT_TICK_END: i32 = 0x0C;
    pub const KEEP_ALIVE: i32 = 0x1B;
    pub const MOVE_PLAYER_POS: i32 = 0x1D;
    pub const MOVE_PLAYER_POS_ROT: i32 = 0x1E;
    pub const MOVE_PLAYER_ROT: i32 = 0x1F;
    pub const MOVE_PLAYER_STATUS_ONLY: i32 = 0x20;
    pub const PLAYER_ACTION: i32 = 0x28;
    pub const PLAYER_LOADED: i32 = 0x2B;
    pub const SET_CARRIED_ITEM: i32 = 0x34;
    pub const SWING: i32 = 0x3C;
    pub const USE_ITEM_ON: i32 = 0x3F;
}

pub mod play_cb {
    pub const ADD_ENTITY: i32 = 0x01;
    pub const BLOCK_CHANGED_ACK: i32 = 0x04;
    pub const BLOCK_UPDATE: i32 = 0x08;
    pub const CHUNK_BATCH_FINISHED: i32 = 0x0B;
    pub const CHUNK_BATCH_START: i32 = 0x0C;
    pub const DISCONNECT: i32 = 0x1C;
    pub const FORGET_LEVEL_CHUNK: i32 = 0x21;
    pub const GAME_EVENT: i32 = 0x22;
    pub const KEEP_ALIVE: i32 = 0x26;
    pub const LEVEL_CHUNK_WITH_LIGHT: i32 = 0x27;
    pub const LOGIN: i32 = 0x2B;
    pub const MOVE_ENTITY_POS: i32 = 0x2E;
    pub const MOVE_ENTITY_POS_ROT: i32 = 0x2F;
    pub const MOVE_ENTITY_ROT: i32 = 0x31;
    pub const PLAYER_ABILITIES: i32 = 0x39;
    pub const PLAYER_INFO_REMOVE: i32 = 0x3E;
    pub const PLAYER_INFO_UPDATE: i32 = 0x3F;
    pub const PLAYER_POSITION: i32 = 0x41;
    pub const REMOVE_ENTITIES: i32 = 0x46;
    pub const ROTATE_HEAD: i32 = 0x4C;
    pub const SET_CHUNK_CACHE_CENTER: i32 = 0x57;
    pub const SET_CHUNK_CACHE_RADIUS: i32 = 0x58;
    pub const SET_DEFAULT_SPAWN_POSITION: i32 = 0x5A;
    pub const SET_ENTITY_DATA: i32 = 0x5C;
    pub const SET_HEALTH: i32 = 0x61;
    pub const SET_HELD_SLOT: i32 = 0x62;
    pub const SET_TIME: i32 = 0x6A;
    pub const SYSTEM_CHAT: i32 = 0x72;
    pub const TELEPORT_ENTITY: i32 = 0x76;
}

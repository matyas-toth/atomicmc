use crate::ids::*;
use crate::types::{build_packet, BlockPos, PacketReader, PacketWriter, ProtoResult};
use crate::{MC_VERSION, PLAYER_ENTITY_TYPE_ID, PROTOCOL_VERSION};
use bytes::Bytes;
use uuid::Uuid;

// ======================== HANDSHAKE ========================

#[derive(Debug, Clone)]
pub struct HandshakePacket {
    pub protocol_version: i32,
    pub server_address: String,
    pub server_port: u16,
    pub next_state: i32, // 1 = Status, 2 = Login, 3 = Transfer
}

impl HandshakePacket {
    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        Ok(Self {
            protocol_version: r.read_varint()?,
            server_address: r.read_str(255)?,
            server_port: r.read_u16()?,
            next_state: r.read_varint()?,
        })
    }

    pub fn encode(&self) -> Bytes {
        build_packet(handshake_sb::INTENTION, None, |w| {
            w.write_varint(self.protocol_version);
            w.write_str(&self.server_address);
            w.write_u16(self.server_port);
            w.write_varint(self.next_state);
        })
    }

    /// Extract clean virtual host (strips BungeeCord/FML null-delimited suffixes & trailing dots).
    pub fn virtual_host(&self) -> &str {
        let raw = self.server_address.split('\0').next().unwrap_or("");
        raw.trim().trim_end_matches('.')
    }
}

// ======================== STATUS ========================

pub fn encode_status_response(motd: &str, online: usize, max_players: usize) -> Bytes {
    let json = serde_json::json!({
        "version": { "name": MC_VERSION, "protocol": PROTOCOL_VERSION },
        "players": { "max": max_players, "online": online, "sample": [] },
        "description": { "text": motd },
        "enforcesSecureChat": false
    })
    .to_string();
    build_packet(status_cb::STATUS_RESPONSE, None, |w| {
        w.write_str(&json);
    })
}

pub fn encode_pong_response(payload: i64) -> Bytes {
    build_packet(status_cb::PONG_RESPONSE, None, |w| {
        w.write_i64(payload);
    })
}

// ======================== LOGIN ========================

#[derive(Debug, Clone)]
pub struct LoginStartPacket {
    pub username: String,
    pub uuid: Uuid,
}

impl LoginStartPacket {
    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        Ok(Self {
            username: r.read_str(16)?,
            uuid: r.read_uuid()?,
        })
    }

    pub fn encode(&self) -> Bytes {
        build_packet(login_sb::HELLO, None, |w| {
            w.write_str(&self.username);
            w.write_uuid(self.uuid);
        })
    }
}

pub fn encode_set_compression(threshold: i32) -> Bytes {
    build_packet(login_cb::LOGIN_COMPRESSION, None, |w| {
        w.write_varint(threshold);
    })
}

pub fn encode_login_success(uuid: Uuid, username: &str, compression: Option<usize>) -> Bytes {
    build_packet(login_cb::LOGIN_FINISHED, compression, |w| {
        w.write_uuid(uuid);
        w.write_str(username);
        w.write_varint(0); // 0 properties
    })
}

pub fn encode_login_disconnect(reason: &str, compression: Option<usize>) -> Bytes {
    let json = serde_json::json!({ "text": reason }).to_string();
    build_packet(login_cb::LOGIN_DISCONNECT, compression, |w| {
        w.write_str(&json);
    })
}

pub fn encode_login_acknowledged(compression: Option<usize>) -> Bytes {
    build_packet(login_sb::LOGIN_ACKNOWLEDGED, compression, |_| {})
}

// ======================== CONFIGURATION ========================

pub fn encode_client_info(view_distance: i8, compression: Option<usize>) -> Bytes {
    build_packet(config_sb::CLIENT_INFORMATION, compression, |w| {
        w.write_str("en_us");
        w.write_i8(view_distance);
        w.write_varint(0); // chat enabled
        w.write_bool(true); // chat colors
        w.write_u8(0x7F); // skin parts
        w.write_varint(1); // right hand
        w.write_bool(false); // text filtering
        w.write_bool(true); // allow server listings
        w.write_varint(0); // particle status: all
    })
}

pub fn encode_known_packs_cb(compression: Option<usize>) -> Bytes {
    build_packet(config_cb::SELECT_KNOWN_PACKS, compression, |w| {
        w.write_varint(1);
        w.write_str("minecraft");
        w.write_str("core");
        w.write_str(MC_VERSION);
    })
}

pub fn encode_known_packs_sb(compression: Option<usize>) -> Bytes {
    build_packet(config_sb::SELECT_KNOWN_PACKS, compression, |w| {
        w.write_varint(1);
        w.write_str("minecraft");
        w.write_str("core");
        w.write_str(MC_VERSION);
    })
}

pub fn encode_brand_cb(brand: &str, compression: Option<usize>) -> Bytes {
    build_packet(config_cb::CUSTOM_PAYLOAD, compression, |w| {
        w.write_str("minecraft:brand");
        w.write_str(brand);
    })
}

pub fn encode_finish_configuration_cb(compression: Option<usize>) -> Bytes {
    build_packet(config_cb::FINISH_CONFIGURATION, compression, |_| {})
}

pub fn encode_finish_configuration_sb(compression: Option<usize>) -> Bytes {
    build_packet(config_sb::FINISH_CONFIGURATION, compression, |_| {})
}

pub fn encode_empty_update_tags(compression: Option<usize>) -> Bytes {
    build_packet(config_cb::UPDATE_TAGS, compression, |w| {
        w.write_varint(0);
    })
}

// ======================== PLAY CLIENTBOUND ========================

pub fn encode_login_play(
    entity_id: i32,
    max_players: i32,
    view_distance: i32,
    simulation_distance: i32,
    seed_hash: i64,
    gamemode: u8,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::LOGIN, compression, |w| {
        w.write_i32(entity_id);
        w.write_bool(false); // is_hardcore
        w.write_varint(1); // dimension count
        w.write_str("minecraft:overworld");
        w.write_varint(max_players);
        w.write_varint(view_distance);
        w.write_varint(simulation_distance);
        w.write_bool(false); // reduced_debug_info
        w.write_bool(true); // enable_respawn_screen
        w.write_bool(false); // do_limited_crafting
        w.write_varint(0); // dimension_type index (overworld)
        w.write_str("minecraft:overworld");
        w.write_i64(seed_hash);
        w.write_u8(gamemode);
        w.write_i8(-1); // previous_gamemode
        w.write_bool(false); // is_debug
        w.write_bool(false); // is_flat
        w.write_bool(false); // has_death_location
        w.write_varint(0); // portal_cooldown
        w.write_varint(63); // sea_level
        w.write_bool(false); // enforces_secure_chat
    })
}

pub fn encode_player_abilities(
    flags: u8,
    flying_speed: f32,
    fov_modifier: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::PLAYER_ABILITIES, compression, |w| {
        w.write_u8(flags);
        w.write_f32(flying_speed);
        w.write_f32(fov_modifier);
    })
}

pub fn encode_sync_player_position(
    teleport_id: i32,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::PLAYER_POSITION, compression, |w| {
        w.write_varint(teleport_id);
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_f64(0.0); // vel_x
        w.write_f64(0.0); // vel_y
        w.write_f64(0.0); // vel_z
        w.write_f32(yaw);
        w.write_f32(pitch);
        w.write_i32(0); // TeleportFlags (all absolute)
    })
}

pub fn encode_default_spawn_position(pos: BlockPos, angle: f32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_DEFAULT_SPAWN_POSITION, compression, |w| {
        w.write_position(pos);
        w.write_f32(angle);
    })
}

pub fn encode_set_center_chunk(cx: i32, cz: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_CHUNK_CACHE_CENTER, compression, |w| {
        w.write_varint(cx);
        w.write_varint(cz);
    })
}

pub fn encode_set_render_distance(radius: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_CHUNK_CACHE_RADIUS, compression, |w| {
        w.write_varint(radius);
    })
}

pub fn encode_game_event(event: u8, value: f32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::GAME_EVENT, compression, |w| {
        w.write_u8(event);
        w.write_f32(value);
    })
}

pub fn encode_chunk_batch_start(compression: Option<usize>) -> Bytes {
    build_packet(play_cb::CHUNK_BATCH_START, compression, |_| {})
}

pub fn encode_chunk_batch_finished(batch_size: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::CHUNK_BATCH_FINISHED, compression, |w| {
        w.write_varint(batch_size);
    })
}

pub fn encode_unload_chunk(cx: i32, cz: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::FORGET_LEVEL_CHUNK, compression, |w| {
        // Minecraft 1.20.2+: Z first then X in ForgetLevelChunk
        w.write_i32(cz);
        w.write_i32(cx);
    })
}

pub fn encode_keep_alive_cb(id: i64, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::KEEP_ALIVE, compression, |w| {
        w.write_i64(id);
    })
}

pub fn encode_keep_alive_sb(id: i64, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::KEEP_ALIVE, compression, |w| {
        w.write_i64(id);
    })
}

pub fn encode_update_time(
    world_age: i64,
    time_of_day: i64,
    increasing: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_TIME, compression, |w| {
        w.write_i64(world_age);
        w.write_i64(time_of_day);
        w.write_bool(increasing);
    })
}

pub fn encode_block_update(pos: BlockPos, block_state_id: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::BLOCK_UPDATE, compression, |w| {
        w.write_position(pos);
        w.write_varint(block_state_id);
    })
}

pub fn encode_block_changed_ack(sequence: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::BLOCK_CHANGED_ACK, compression, |w| {
        w.write_varint(sequence);
    })
}

pub fn encode_system_chat(text: &str, overlay: bool, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SYSTEM_CHAT, compression, |w| {
        w.write_nbt_text(text);
        w.write_bool(overlay);
    })
}

pub fn encode_play_disconnect(reason: &str, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::DISCONNECT, compression, |w| {
        w.write_nbt_text(reason);
    })
}

pub fn encode_player_info_add(
    players: &[(Uuid, &str, u8)],
    compression: Option<usize>,
) -> Bytes {
    // Actions bitmask: 0x01 ADD_PLAYER | 0x04 UPDATE_GAME_MODE | 0x08 UPDATE_LISTED | 0x10 UPDATE_LATENCY
    const ACTIONS: u8 = 0x01 | 0x04 | 0x08 | 0x10;
    build_packet(play_cb::PLAYER_INFO_UPDATE, compression, |w| {
        w.write_u8(ACTIONS);
        w.write_varint(players.len() as i32);
        for (uuid, name, gamemode) in players {
            w.write_uuid(*uuid);
            // ADD_PLAYER
            w.write_str(name);
            w.write_varint(0); // 0 properties
            // UPDATE_GAME_MODE
            w.write_varint(*gamemode as i32);
            // UPDATE_LISTED
            w.write_bool(true);
            // UPDATE_LATENCY
            w.write_varint(1);
        }
    })
}

pub fn encode_player_info_remove(uuids: &[Uuid], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_REMOVE, compression, |w| {
        w.write_varint(uuids.len() as i32);
        for u in uuids {
            w.write_uuid(*u);
        }
    })
}

#[inline]
fn deg_to_angle(deg: f32) -> i8 {
    ((deg.rem_euclid(360.0) / 360.0) * 256.0) as u8 as i8
}

pub fn encode_spawn_entity(
    entity_id: i32,
    entity_uuid: Uuid,
    entity_type_id: i32,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::ADD_ENTITY, compression, |w| {
        w.write_varint(entity_id);
        w.write_uuid(entity_uuid);
        w.write_varint(entity_type_id);
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_i8(deg_to_angle(pitch));
        w.write_i8(deg_to_angle(yaw));
        w.write_i8(deg_to_angle(yaw)); // head yaw
        w.write_varint(0); // data
        w.write_i16(0); // vx
        w.write_i16(0); // vy
        w.write_i16(0); // vz
    })
}

pub fn encode_spawn_player(
    entity_id: i32,
    entity_uuid: Uuid,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    compression: Option<usize>,
) -> Bytes {
    encode_spawn_entity(
        entity_id,
        entity_uuid,
        PLAYER_ENTITY_TYPE_ID,
        x,
        y,
        z,
        yaw,
        pitch,
        compression,
    )
}

pub fn encode_remove_entities(entity_ids: &[i32], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::REMOVE_ENTITIES, compression, |w| {
        w.write_varint(entity_ids.len() as i32);
        for &id in entity_ids {
            w.write_varint(id);
        }
    })
}

pub fn encode_teleport_entity(
    entity_id: i32,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::TELEPORT_ENTITY, compression, |w| {
        w.write_varint(entity_id);
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_f64(0.0); // vx
        w.write_f64(0.0); // vy
        w.write_f64(0.0); // vz
        w.write_f32(yaw);
        w.write_f32(pitch);
        w.write_bool(on_ground);
    })
}

pub fn encode_rotate_head(entity_id: i32, yaw: f32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::ROTATE_HEAD, compression, |w| {
        w.write_varint(entity_id);
        w.write_i8(deg_to_angle(yaw));
    })
}

pub fn encode_set_held_slot(slot: i8, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_HELD_SLOT, compression, |w| {
        w.write_varint(slot as i32);
    })
}

// ======================== PLAY SERVERBOUND (ENCODE & DECODE) ========================

#[derive(Debug, Clone)]
pub struct PlayerActionPacket {
    pub status: i32, // 0 = start dig, 1 = cancel dig, 2 = finish dig
    pub location: BlockPos,
    pub face: u8,
    pub sequence: i32,
}

impl PlayerActionPacket {
    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        Ok(Self {
            status: r.read_varint()?,
            location: r.read_position()?,
            face: r.read_u8()?,
            sequence: r.read_varint()?,
        })
    }

    pub fn encode(&self, compression: Option<usize>) -> Bytes {
        build_packet(play_sb::PLAYER_ACTION, compression, |w| {
            w.write_varint(self.status);
            w.write_position(self.location);
            w.write_u8(self.face);
            w.write_varint(self.sequence);
        })
    }
}

#[derive(Debug, Clone)]
pub struct UseItemOnPacket {
    pub hand: i32,
    pub location: BlockPos,
    pub face: i32,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub cursor_z: f32,
    pub inside_block: bool,
    pub world_border_hit: bool,
    pub sequence: i32,
}

impl UseItemOnPacket {
    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        Ok(Self {
            hand: r.read_varint()?,
            location: r.read_position()?,
            face: r.read_varint()?,
            cursor_x: r.read_f32()?,
            cursor_y: r.read_f32()?,
            cursor_z: r.read_f32()?,
            inside_block: r.read_bool()?,
            world_border_hit: r.read_bool()?,
            sequence: r.read_varint()?,
        })
    }

    pub fn encode(&self, compression: Option<usize>) -> Bytes {
        build_packet(play_sb::USE_ITEM_ON, compression, |w| {
            w.write_varint(self.hand);
            w.write_position(self.location);
            w.write_varint(self.face);
            w.write_f32(self.cursor_x);
            w.write_f32(self.cursor_y);
            w.write_f32(self.cursor_z);
            w.write_bool(self.inside_block);
            w.write_bool(self.world_border_hit);
            w.write_varint(self.sequence);
        })
    }
}

pub fn encode_move_player_pos_rot(
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_sb::MOVE_PLAYER_POS_ROT, compression, |w| {
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_f32(yaw);
        w.write_f32(pitch);
        w.write_i8(if on_ground { 1 } else { 0 });
    })
}

pub fn encode_accept_teleportation(teleport_id: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::ACCEPT_TELEPORTATION, compression, |w| {
        w.write_varint(teleport_id);
    })
}

pub fn encode_chunk_batch_received(chunks_per_tick: f32, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::CHUNK_BATCH_RECEIVED, compression, |w| {
        w.write_f32(chunks_per_tick);
    })
}

pub fn encode_chat_message_sb(msg: &str, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::CHAT, compression, |w| {
        w.write_str(msg);
        w.write_u64(0); // timestamp
        w.write_u64(0); // salt
        w.write_bool(false); // no signature
        w.write_varint(0); // message_count
        w.write_bytes(&[0u8; 3]); // acknowledged bitset (20 bits)
        w.write_u8(0); // checksum
    })
}

pub fn decode_chat_message_sb(data: &[u8]) -> ProtoResult<String> {
    let mut r = PacketReader::new(data);
    r.read_str(256)
}

pub fn decode_chat_command_sb(data: &[u8]) -> ProtoResult<String> {
    let mut r = PacketReader::new(data);
    r.read_str(32767)
}

/// Write raw packet header + payload directly into a `PacketWriter` for custom packets (like chunks).
pub fn write_chunk_header(w: &mut PacketWriter, cx: i32, cz: i32) {
    w.write_varint(play_cb::LEVEL_CHUNK_WITH_LIGHT);
    w.write_i32(cx);
    w.write_i32(cz);
}

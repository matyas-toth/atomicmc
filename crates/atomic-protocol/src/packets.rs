use crate::ids::*;
use crate::items::ItemStack;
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

pub fn encode_login_success_with_props(
    uuid: Uuid,
    username: &str,
    properties: &[(String, String, Option<String>)],
    compression: Option<usize>,
) -> Bytes {
    build_packet(login_cb::LOGIN_FINISHED, compression, |w| {
        w.write_uuid(uuid);
        w.write_str(username);
        w.write_varint(properties.len() as i32);
        for (name, value, sig) in properties {
            w.write_str(name);
            w.write_str(value);
            match sig {
                Some(s) => {
                    w.write_bool(true);
                    w.write_str(s);
                }
                None => w.write_bool(false),
            }
        }
    })
}

#[derive(Debug, Clone)]
pub struct EncryptionRequestPacket {
    pub server_id: String,
    pub public_key: Vec<u8>,
    pub verify_token: Vec<u8>,
    pub should_authenticate: bool,
}

impl EncryptionRequestPacket {
    pub fn encode(&self) -> Bytes {
        build_packet(login_cb::HELLO, None, |w| {
            w.write_str(&self.server_id);
            w.write_varint(self.public_key.len() as i32);
            w.write_bytes(&self.public_key);
            w.write_varint(self.verify_token.len() as i32);
            w.write_bytes(&self.verify_token);
            w.write_bool(self.should_authenticate);
        })
    }

    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        let server_id = r.read_str(20)?;
        let pk_len = r.read_varint()?.max(0) as usize;
        let public_key = r.read_bytes(pk_len)?.to_vec();
        let vt_len = r.read_varint()?.max(0) as usize;
        let verify_token = r.read_bytes(vt_len)?.to_vec();
        let should_authenticate = r.read_bool()?;
        Ok(Self {
            server_id,
            public_key,
            verify_token,
            should_authenticate,
        })
    }
}

#[derive(Debug, Clone)]
pub struct EncryptionResponsePacket {
    pub shared_secret: Vec<u8>,
    pub verify_token: Vec<u8>,
}

impl EncryptionResponsePacket {
    pub fn encode(&self) -> Bytes {
        build_packet(login_sb::KEY, None, |w| {
            w.write_varint(self.shared_secret.len() as i32);
            w.write_bytes(&self.shared_secret);
            w.write_varint(self.verify_token.len() as i32);
            w.write_bytes(&self.verify_token);
        })
    }

    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        let ss_len = r.read_varint()?.max(0) as usize;
        let shared_secret = r.read_bytes(ss_len)?.to_vec();
        let vt_len = r.read_varint()?.max(0) as usize;
        let verify_token = r.read_bytes(vt_len)?.to_vec();
        Ok(Self {
            shared_secret,
            verify_token,
        })
    }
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

// ======================== PLAY CLIENTBOUND ========================

/// `CommonPlayerSpawnInfo`
pub struct SpawnInfo<'a> {
    pub dim_type_id: i32,
    pub dim_name: &'a str,
    pub hashed_seed: i64,
    pub gamemode: u8,
    /// -1 for none.
    pub prev_gamemode: i8,
    pub flat: bool,
    pub last_death: Option<(&'a str, BlockPos)>,
    pub portal_cooldown: i32,
    pub sea_level: i32,
}

impl SpawnInfo<'_> {
    fn write(&self, w: &mut PacketWriter) {
        w.write_varint(self.dim_type_id);
        w.write_str(self.dim_name);
        w.write_i64(self.hashed_seed);
        w.write_u8(self.gamemode);
        w.write_i8(self.prev_gamemode);
        w.write_bool(false); // is_debug
        w.write_bool(self.flat);
        w.write_bool(self.last_death.is_some());
        if let Some((dim, pos)) = self.last_death {
            w.write_str(dim);
            w.write_position(pos);
        }
        w.write_varint(self.portal_cooldown);
        w.write_varint(self.sea_level);
    }
}

/// `ClientboundLoginPacket` apart from the spawn info.
pub struct LoginInfo {
    pub entity_id: i32,
    pub hardcore: bool,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub respawn_screen: bool,
    pub limited_crafting: bool,
    /// Names of dimensions beside those of vanilla.
    pub more_dimensions: Vec<&'static str>,
    /// `enforcesSecureChat`: the client does not warn of messages without a signature, and takes none from players.
    pub secure_chat: bool,
}

pub fn encode_login_play(l: &LoginInfo, spawn: &SpawnInfo, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::LOGIN, compression, |w| {
        w.write_i32(l.entity_id);
        w.write_bool(l.hardcore);
        let vanilla = ["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end"];
        w.write_varint((vanilla.len() + l.more_dimensions.len()) as i32);
        vanilla.iter().chain(&l.more_dimensions).for_each(|name| w.write_str(name));
        w.write_varint(l.max_players);
        w.write_varint(l.view_distance);
        w.write_varint(l.simulation_distance);
        w.write_bool(l.reduced_debug_info);
        w.write_bool(l.respawn_screen);
        w.write_bool(l.limited_crafting);
        spawn.write(w);
        w.write_bool(l.secure_chat);
    })
}

pub fn encode_set_simulation_distance(d: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_SIMULATION_DISTANCE, compression, |w| w.write_varint(d))
}

/// `ClientboundServerDataPacket` without an icon.
pub fn encode_server_data(motd: &crate::text::Text, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SERVER_DATA, compression, |w| {
        motd.write_nbt(w);
        w.write_bool(false);
    })
}

/// `ClientboundSectionBlocksUpdatePacket`: `blocks` holds section-relative positions
/// (`x << 8 | z << 4 | y`) and states.
pub fn encode_section_blocks(section: (i32, i32, i32), blocks: &[(u16, u16)], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SECTION_BLOCKS_UPDATE, compression, |w| {
        let (x, y, z) = (section.0 as i64 & 0x3F_FFFF, section.1 as i64 & 0xF_FFFF, section.2 as i64 & 0x3F_FFFF);
        w.write_i64(x << 42 | z << 20 | y);
        w.write_varint(blocks.len() as i32);
        blocks.iter().for_each(|(p, s)| w.write_varlong((*s as i64) << 12 | *p as i64));
    })
}

/// `ClientboundBlockEntityDataPacket`; `nbt` is the payload of the compound.
pub fn encode_block_entity_data(pos: BlockPos, kind: u8, nbt: &[u8], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::BLOCK_ENTITY_DATA, compression, |w| {
        w.write_position(pos);
        w.write_varint(kind as i32);
        w.write_u8(0x0A);
        w.write_bytes(nbt);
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

/// System chat carrying a (possibly translatable) text component.
pub fn encode_system_chat_text(text: &crate::text::Text, overlay: bool, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SYSTEM_CHAT, compression, |w| {
        text.write_nbt(w);
        w.write_bool(overlay);
    })
}

/// `ClientboundPlayerChatPacket` of a message nobody signed. `index` counts what this client was sent.
pub fn encode_player_chat(
    index: i32,
    sender: Uuid,
    message: &str,
    (sent, salt): (i64, i64),
    chat_type_id: i32,
    sender_name: &crate::text::Text,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::PLAYER_CHAT, compression, |w| {
        w.write_varint(index);
        w.write_uuid(sender);
        w.write_varint(0);
        w.write_bool(false); // signature
        w.write_str(message);
        w.write_i64(sent);
        w.write_i64(salt);
        w.write_varint(0); // last seen
        w.write_bool(false); // unsigned content
        w.write_varint(0); // passes the filter
        w.write_varint(chat_type_id + 1);
        sender_name.write_nbt(w);
        w.write_bool(false);
    })
}

/// `ClientboundDisguisedChatPacket(message, ChatType.Bound(chatType, name, target))`.
/// `chat_type_id` is the index in the `minecraft:chat_type` registry sent during configuration.
pub fn encode_disguised_chat(
    message: &crate::text::Text,
    chat_type_id: i32,
    sender_name: &crate::text::Text,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::DISGUISED_CHAT, compression, |w| {
        message.write_nbt(w);
        w.write_varint(chat_type_id + 1); // Holder: registry reference (id + 1)
        sender_name.write_nbt(w);
        w.write_bool(false); // no target name
    })
}

/// [`encode_disguised_chat`] with a target name (`/msg`, `/teammsg`).
pub fn encode_disguised_chat_to(
    message: &crate::text::Text,
    chat_type_id: i32,
    sender_name: &crate::text::Text,
    target: Option<&crate::text::Text>,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::DISGUISED_CHAT, compression, |w| {
        message.write_nbt(w);
        w.write_varint(chat_type_id + 1);
        sender_name.write_nbt(w);
        w.write_bool(target.is_some());
        if let Some(t) = target {
            t.write_nbt(w);
        }
    })
}

/// `ClientboundSetPlayerInventoryPacket(slot, contents)` (vanilla `Inventory` slot numbering).
pub fn encode_set_player_inventory(slot: i32, item: ItemStack, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_PLAYER_INVENTORY, compression, |w| {
        w.write_varint(slot);
        write_slot(w, item);
    })
}

/// `ClientboundSetCursorItemPacket(contents)`.
pub fn encode_set_cursor_item(item: ItemStack, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_CURSOR_ITEM, compression, |w| {
        write_slot(w, item);
    })
}

/// `ClientboundTickingStatePacket(tickRate, isFrozen)`.
pub fn encode_ticking_state(tick_rate: f32, frozen: bool, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::TICKING_STATE, compression, |w| {
        w.write_f32(tick_rate);
        w.write_bool(frozen);
    })
}

/// `ClientboundTickingStepPacket(tickSteps)`.
pub fn encode_ticking_step(steps: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::TICKING_STEP, compression, |w| {
        w.write_varint(steps);
    })
}

pub fn encode_play_disconnect(reason: &str, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::DISCONNECT, compression, |w| {
        w.write_nbt_text(reason);
    })
}

pub fn encode_play_disconnect_text(reason: &crate::text::Text, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::DISCONNECT, compression, |w| {
        reason.write_nbt(w);
    })
}

/// Name, value and signature of profile properties (skins).
pub type ProfileProperties = Vec<(String, String, Option<String>)>;

/// A player as others list it.
pub struct ListedPlayer<'a> {
    pub uuid: Uuid,
    pub name: &'a str,
    /// How the list shows the name, when it is not just the name.
    pub shown: Option<crate::text::Text>,
    pub gamemode: u8,
    /// Milliseconds.
    pub latency: i32,
    pub properties: &'a ProfileProperties,
    pub hat: bool,
}

/// `ClientboundPlayerInfoUpdatePacket.createPlayerInitializing`
pub fn encode_player_info_add(players: &[ListedPlayer], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_UPDATE, compression, |w| {
        w.write_u8(0xFF);
        w.write_varint(players.len() as i32);
        for p in players {
            w.write_uuid(p.uuid);
            w.write_str(p.name);
            w.write_varint(p.properties.len() as i32);
            for (name, value, signature) in p.properties {
                w.write_str(name);
                w.write_str(value);
                w.write_bool(signature.is_some());
                if let Some(s) = signature {
                    w.write_str(s);
                }
            }
            w.write_bool(false); // chat session
            w.write_varint(p.gamemode as i32);
            w.write_bool(true); // listed
            w.write_varint(p.latency);
            w.write_bool(p.shown.is_some());
            if let Some(name) = &p.shown {
                name.write_nbt(w);
            }
            w.write_varint(0); // list order
            w.write_bool(p.hat);
        }
    })
}

/// `PlayerInfoUpdate` with only `UPDATE_LATENCY` (0x10).
pub fn encode_player_info_latency(players: &[(Uuid, i32)], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_UPDATE, compression, |w| {
        w.write_u8(0x10);
        w.write_varint(players.len() as i32);
        for (uuid, ms) in players {
            w.write_uuid(*uuid);
            w.write_varint(*ms);
        }
    })
}

/// `PlayerInfoUpdate` with only `UPDATE_DISPLAY_NAME` (0x20).
pub fn encode_player_info_names(players: &[(Uuid, Option<crate::text::Text>)], compression: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_UPDATE, compression, |w| {
        w.write_u8(0x20);
        w.write_varint(players.len() as i32);
        for (uuid, name) in players {
            w.write_uuid(*uuid);
            w.write_bool(name.is_some());
            if let Some(name) = name {
                name.write_nbt(w);
            }
        }
    })
}

/// `PlayerInfoUpdate` with only `UPDATE_HAT` (0x80).
pub fn encode_player_info_hat(uuid: Uuid, hat: bool, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_UPDATE, compression, |w| {
        w.write_u8(0x80);
        w.write_varint(1);
        w.write_uuid(uuid);
        w.write_bool(hat);
    })
}

/// `PlayerInfoUpdate` with only `UPDATE_GAME_MODE` (0x04).
pub fn encode_player_info_gamemode(uuid: Uuid, gamemode: u8, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_UPDATE, compression, |w| {
        w.write_u8(0x04);
        w.write_varint(1);
        w.write_uuid(uuid);
        w.write_varint(gamemode as i32);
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

// ======================== SURVIVAL: CONTAINERS, ITEMS, COMBAT, RESPAWN ========================

/// Type id and value of a component from its name and text.
type ComponentEncoder = fn(&str, &str) -> Option<Vec<u8>>;

static COMPONENT_ENCODER: std::sync::OnceLock<ComponentEncoder> = std::sync::OnceLock::new();

/// What a stack keeps as text is put on the wire by whoever can read it.
pub fn set_component_encoder(f: ComponentEncoder) {
    let _ = COMPONENT_ENCODER.set(f);
}

pub fn write_slot(w: &mut PacketWriter, item: ItemStack) {
    if item.is_empty() {
        w.write_varint(0);
        return;
    }
    w.write_varint(item.count as i32);
    w.write_varint(item.item_id);

    let extra = item.extra();
    let enchs = item.all_enchantments();
    let stored_enchs = extra.as_ref().map(|e| e.stored_enchantments.as_slice()).unwrap_or(&[]);
    let has_dmg = item.damage > 0;
    let has_unbreak = extra.as_ref().map(|e| e.unbreakable).unwrap_or(false);
    let encode = |name: &str, value: &str| COMPONENT_ENCODER.get().and_then(|f| f(name, value));
    let own = || extra.iter().flat_map(|e| &e.components);
    let mut others: Vec<Vec<u8>> =
        own().filter(|(k, _)| !k.starts_with('!') && (k != "damage" || item.damage == 0)).filter_map(|(k, v)| encode(k, v)).collect();
    let gone: Vec<Vec<u8>> = own().filter(|(k, _)| k.starts_with('!')).filter_map(|(k, v)| encode(k, v)).collect();
    let styled = extra.as_ref().and_then(|e| e.custom_name.as_deref()).filter(|n| n.starts_with(['{', '['])).and_then(|n| encode("custom_name", n));
    let has_name = styled.is_none() && extra.as_ref().and_then(|e| e.custom_name.as_deref()).is_some();
    others.extend(styled);
    let has_lore = extra.as_ref().map(|e| !e.lore.is_empty()).unwrap_or(false);
    let has_ench = !enchs.is_empty();
    let has_repair = extra.as_ref().map(|e| e.repair_cost > 0).unwrap_or(false);
    let has_stored = !stored_enchs.is_empty();
    let has_dyed = extra.as_ref().and_then(|e| e.dyed_color).is_some();
    let has_potion = item.potion().is_some() && !extra.as_ref().is_some_and(|e| e.components.iter().any(|c| c.0 == "potion_contents"));
    let stew: Vec<(u8, i32)> = extra.as_ref().map(|e| e.stew_effects.clone()).unwrap_or_default();
    let has_stew = !stew.is_empty();
    let charged = extra.as_ref().map(|e| e.charged.clone()).unwrap_or_default();
    let contents = extra.as_ref().map(|e| e.container_items.clone()).unwrap_or_default();

    let add_cnt = (has_stew as i32)
        + (!charged.is_empty() as i32)
        + (!contents.is_empty() as i32)
        + (has_dmg as i32)
        + (has_unbreak as i32)
        + (has_name as i32)
        + (has_lore as i32)
        + (has_ench as i32)
        + (has_repair as i32)
        + (has_stored as i32)
        + (has_dyed as i32)
        + (has_potion as i32)
        + others.len() as i32;
    w.write_varint(add_cnt);
    w.write_varint(gone.len() as i32);
    others.iter().for_each(|b| w.write_bytes(b));

    if has_dmg {
        w.write_varint(3); // minecraft:damage
        w.write_varint(item.damage as i32);
    }
    if has_unbreak {
        w.write_varint(4); // minecraft:unbreakable (empty unit in 1.21.5+)
    }
    if let Some(name) = extra.as_ref().and_then(|e| e.custom_name.as_deref()).filter(|_| has_name) {
        w.write_varint(5); // minecraft:custom_name (network NBT string tag 0x08)
        w.write_u8(0x08);
        let nb = name.as_bytes();
        w.write_u16(nb.len().min(u16::MAX as usize) as u16);
        w.write_bytes(&nb[..nb.len().min(u16::MAX as usize)]);
    }
    if has_lore {
        if let Some(ex) = extra.as_ref() {
            w.write_varint(8); // minecraft:lore
            w.write_varint(ex.lore.len() as i32);
            for line in &ex.lore {
                w.write_u8(0x08);
                let lb = line.as_bytes();
                w.write_u16(lb.len().min(u16::MAX as usize) as u16);
                w.write_bytes(&lb[..lb.len().min(u16::MAX as usize)]);
            }
        }
    }
    if has_ench {
        w.write_varint(10); // minecraft:enchantments
        w.write_varint(enchs.len() as i32);
        for &(eid, lvl) in &enchs {
            w.write_varint(eid as i32);
            w.write_varint(lvl as i32);
        }
    }
    if has_repair {
        if let Some(ex) = extra.as_ref() {
            w.write_varint(16); // minecraft:repair_cost
            w.write_varint(ex.repair_cost as i32);
        }
    }
    if has_stored {
        w.write_varint(34); // minecraft:stored_enchantments
        w.write_varint(stored_enchs.len() as i32);
        for &(eid, lvl) in stored_enchs {
            w.write_varint(eid as i32);
            w.write_varint(lvl as i32);
        }
    }
    if let Some(rgb) = extra.as_ref().and_then(|e| e.dyed_color) {
        w.write_varint(35); // minecraft:dyed_color
        w.write_i32(rgb as i32);
    }
    if !charged.is_empty() {
        w.write_varint(40); // minecraft:charged_projectiles
        w.write_varint(charged.len() as i32);
        for i in &charged {
            write_slot(w, i.item);
        }
    }
    if !contents.is_empty() {
        w.write_varint(66); // minecraft:container (dense up to the last filled slot)
        let n = contents.iter().map(|c| c.slot as usize + 1).max().unwrap_or(0);
        w.write_varint(n as i32);
        for i in 0..n {
            match contents.iter().find(|c| c.slot as usize == i) {
                Some(c) => write_slot(w, c.item),
                None => w.write_varint(0),
            }
        }
    }
    if has_potion {
        w.write_varint(42); // minecraft:potion_contents
        w.write_bool(true);
        w.write_varint(item.potion().unwrap_or(0) as i32);
        w.write_bool(false); // no custom color
        w.write_varint(0); // 0 custom effects
        w.write_bool(false); // no custom name
    }
    if has_stew {
        w.write_varint(44); // minecraft:suspicious_stew_effects
        w.write_varint(stew.len() as i32);
        for (eff, dur) in &stew {
            w.write_varint(*eff as i32);
            w.write_varint(*dur);
        }
    }
    gone.iter().for_each(|b| w.write_bytes(b));
}

fn read_nbt_text_string(r: &mut PacketReader<'_>) -> ProtoResult<String> {
    let tag = r.read_u8()?;
    match tag {
        0x08 => {
            let len = r.read_u16()? as usize;
            let bytes = r.read_bytes(len)?;
            Ok(String::from_utf8_lossy(bytes).into_owned())
        }
        0x0A => {
            // Skip simple compound until TAG_End (0x00), extracting "text" string if present
            let mut extracted = String::new();
            loop {
                let child_tag = r.read_u8()?;
                if child_tag == 0x00 {
                    break;
                }
                let klen = r.read_u16()? as usize;
                let key = String::from_utf8_lossy(r.read_bytes(klen)?).into_owned();
                match child_tag {
                    0x01 => { let _ = r.read_u8()?; }
                    0x02 => { let _ = r.read_u16()?; }
                    0x03 | 0x05 => { let _ = r.read_i32()?; }
                    0x04 | 0x06 => { let _ = r.read_i64()?; }
                    0x08 => {
                        let vlen = r.read_u16()? as usize;
                        let val = String::from_utf8_lossy(r.read_bytes(vlen)?).into_owned();
                        if key == "text" {
                            extracted = val;
                        }
                    }
                    _ => {
                        return Err(crate::types::ProtoError::InvalidData(format!(
                            "unsupported nested nbt tag {child_tag}"
                        )));
                    }
                }
            }
            Ok(extracted)
        }
        _ => Err(crate::types::ProtoError::InvalidData(format!(
            "unsupported nbt text tag {tag}"
        ))),
    }
}

pub fn read_slot(r: &mut PacketReader<'_>) -> ProtoResult<ItemStack> {
    let count = r.read_varint()?;
    if count <= 0 {
        return Ok(ItemStack::EMPTY);
    }
    let item_id = r.read_varint()?;
    let add_count = r.read_varint()?.max(0) as usize;
    let rem_count = r.read_varint()?.max(0) as usize;
    let mut st = ItemStack::new(item_id, count.min(64) as u8);
    for _ in 0..add_count {
        let comp_id = r.read_varint()?;
        match comp_id {
            3 => {
                st.damage = r.read_varint()?.clamp(0, u16::MAX as i32) as u16;
            }
            4 => {
                st.set_unbreakable(true);
            }
            5 => {
                let name = read_nbt_text_string(r)?;
                st.set_custom_name(Some(name));
            }
            8 => {
                let cnt = r.read_varint()?.max(0) as usize;
                let mut lines = Vec::with_capacity(cnt.min(32));
                for _ in 0..cnt {
                    lines.push(read_nbt_text_string(r)?);
                }
                st.modify_extra(|ex| ex.lore = lines);
            }
            10 => {
                let cnt = r.read_varint()?.max(0) as usize;
                for _ in 0..cnt {
                    let eid = r.read_varint()? as u8;
                    let lvl = r.read_varint()? as u8;
                    st.set_enchant(eid, lvl);
                }
            }
            16 => {
                let rc = r.read_varint()?.max(0) as u32;
                st.set_repair_cost(rc);
            }
            34 => {
                let cnt = r.read_varint()?.max(0) as usize;
                for _ in 0..cnt {
                    let eid = r.read_varint()? as u8;
                    let lvl = r.read_varint()? as u8;
                    st.set_stored_enchant(eid, lvl);
                }
            }
            35 => {
                let rgb = r.read_i32()? as u32;
                st.set_dyed_color(Some(rgb));
            }
            42 => {
                if r.read_bool()? {
                    st.set_potion(Some(r.read_varint()?.clamp(0, 254) as u8));
                }
                if r.read_bool()? {
                    let _ = r.read_i32()?;
                }
                let eff_cnt = r.read_varint()?.max(0) as usize;
                if eff_cnt > 0 {
                    return Err(crate::types::ProtoError::InvalidData("custom potion effects".into()));
                }
                if r.read_bool()? {
                    let _ = r.read_str(256)?;
                }
            }
            44 => {
                let n = r.read_varint()?.clamp(0, 64) as usize;
                let mut effs = Vec::with_capacity(n);
                for _ in 0..n {
                    let e = r.read_varint()?.clamp(0, 255) as u8;
                    let d = r.read_varint()?;
                    effs.push((e, d));
                }
                st.modify_extra(|x| x.stew_effects = effs);
            }
            1 | 2 => {
                let _ = r.read_varint()?;
            }
            18 => {
                let _ = r.read_bool()?;
            }
            _ => {
                return Err(crate::types::ProtoError::InvalidData(format!(
                    "unsupported slot component {comp_id}"
                )));
            }
        }
    }
    for _ in 0..rem_count {
        let _ = r.read_varint()?;
    }
    Ok(st)
}

pub fn encode_update_mob_effect(
    entity_id: i32,
    effect_id: u8,
    amplifier: u8,
    duration_ticks: i32,
    flags: u8,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::UPDATE_MOB_EFFECT, compression, |w| {
        w.write_varint(entity_id);
        w.write_varint(effect_id as i32);
        w.write_varint(amplifier as i32);
        w.write_varint(duration_ticks);
        w.write_u8(flags);
    })
}

pub fn encode_remove_mob_effect(
    entity_id: i32,
    effect_id: u8,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::REMOVE_MOB_EFFECT, compression, |w| {
        w.write_varint(entity_id);
        w.write_varint(effect_id as i32);
    })
}

pub fn encode_block_destruction(
    breaker_entity_id: i32,
    pos: BlockPos,
    stage: u8,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::BLOCK_DESTRUCTION, compression, |w| {
        w.write_varint(breaker_entity_id);
        w.write_position(pos);
        w.write_u8(stage);
    })
}

pub fn encode_open_screen(
    window_id: i32,
    window_type: i32,
    title: &crate::text::Text,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::OPEN_SCREEN, compression, |w| {
        w.write_varint(window_id);
        w.write_varint(window_type);
        title.write_nbt(w);
    })
}

pub fn encode_container_close_cb(window_id: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::CONTAINER_CLOSE, compression, |w| {
        w.write_varint(window_id);
    })
}

pub fn encode_container_set_content(
    window_id: i32,
    state_id: i32,
    slots: &[ItemStack],
    carried: ItemStack,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::CONTAINER_SET_CONTENT, compression, |w| {
        w.write_varint(window_id);
        w.write_varint(state_id);
        w.write_varint(slots.len() as i32);
        for &st in slots {
            write_slot(w, st);
        }
        write_slot(w, carried);
    })
}

pub fn encode_container_set_slot(
    window_id: i32,
    state_id: i32,
    slot: i16,
    item: ItemStack,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::CONTAINER_SET_SLOT, compression, |w| {
        w.write_varint(window_id);
        w.write_varint(state_id);
        w.write_i16(slot);
        write_slot(w, item);
    })
}

pub fn encode_container_set_data(
    window_id: i32,
    property: i16,
    value: i16,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::CONTAINER_SET_DATA, compression, |w| {
        w.write_varint(window_id);
        w.write_i16(property);
        w.write_i16(value);
    })
}

pub fn encode_set_health(
    health: f32,
    food: i32,
    saturation: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_HEALTH, compression, |w| {
        w.write_f32(health);
        w.write_varint(food);
        w.write_f32(saturation);
    })
}

pub fn encode_set_experience(
    progress: f32,
    level: i32,
    total_xp: i32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_EXPERIENCE, compression, |w| {
        w.write_f32(progress.clamp(0.0, 1.0));
        w.write_varint(level);
        w.write_varint(total_xp);
    })
}

pub fn encode_damage_event(
    entity_id: i32,
    damage_type: i32,
    cause_entity_id: Option<i32>,
    direct_entity_id: Option<i32>,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::DAMAGE_EVENT, compression, |w| {
        w.write_varint(entity_id);
        w.write_varint(damage_type);
        w.write_varint(cause_entity_id.map(|id| id + 1).unwrap_or(0));
        w.write_varint(direct_entity_id.map(|id| id + 1).unwrap_or(0));
        w.write_bool(false); // no explicit source pos
    })
}

pub fn encode_hurt_animation(entity_id: i32, yaw: f32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::HURT_ANIMATION, compression, |w| {
        w.write_varint(entity_id);
        w.write_f32(yaw);
    })
}

pub fn encode_entity_event(entity_id: i32, status: u8, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::ENTITY_EVENT, compression, |w| {
        w.write_i32(entity_id); // i32 BE, NOT VarInt!
        w.write_u8(status);
    })
}

pub fn encode_set_entity_motion(
    entity_id: i32,
    vx: f64,
    vy: f64,
    vz: f64,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_ENTITY_MOTION, compression, |w| {
        w.write_varint(entity_id);
        w.write_i16((vx.clamp(-3.9, 3.9) * 8000.0) as i16);
        w.write_i16((vy.clamp(-3.9, 3.9) * 8000.0) as i16);
        w.write_i16((vz.clamp(-3.9, 3.9) * 8000.0) as i16);
    })
}

pub fn encode_level_event(
    event_id: i32,
    pos: BlockPos,
    data: i32,
    disable_relative_volume: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::LEVEL_EVENT, compression, |w| {
        w.write_i32(event_id);
        w.write_position(pos);
        w.write_i32(data);
        w.write_bool(disable_relative_volume);
    })
}

pub fn encode_open_sign_editor(pos: BlockPos, front: bool, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::OPEN_SIGN_EDITOR, compression, |w| {
        w.write_position(pos);
        w.write_bool(front);
    })
}

/// `ClientboundSoundPacket` for a registered sound event.
#[allow(clippy::too_many_arguments)]
/// `ClientboundSoundEntityPacket`
pub fn encode_sound_entity(sound: i32, source: i32, eid: i32, volume: f32, pitch: f32, seed: i64, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SOUND_ENTITY, compression, |w| {
        w.write_varint(sound + 1);
        w.write_varint(source);
        w.write_varint(eid);
        w.write_f32(volume);
        w.write_f32(pitch);
        w.write_i64(seed);
    })
}

pub fn encode_sound(
    sound: i32,
    source: i32,
    at: (f64, f64, f64),
    volume: f32,
    pitch: f32,
    seed: i64,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SOUND, compression, |w| {
        w.write_varint(sound + 1); // holder reference
        w.write_varint(source);
        w.write_i32((at.0 * 8.0) as i32);
        w.write_i32((at.1 * 8.0) as i32);
        w.write_i32((at.2 * 8.0) as i32);
        w.write_f32(volume);
        w.write_f32(pitch);
        w.write_i64(seed);
    })
}

/// A sound that is not in the registry of the game, such as one of a resource pack.
pub fn encode_sound_by_name(
    name: &str,
    source: i32,
    at: (f64, f64, f64),
    volume: f32,
    pitch: f32,
    seed: i64,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SOUND, compression, |w| {
        w.write_varint(0);
        w.write_str(name);
        w.write_bool(false);
        w.write_varint(source);
        [at.0, at.1, at.2].iter().for_each(|c| w.write_i32((c * 8.0) as i32));
        w.write_f32(volume);
        w.write_f32(pitch);
        w.write_i64(seed);
    })
}

pub fn encode_take_item_entity(
    collected_id: i32,
    collector_id: i32,
    pickup_count: i32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::TAKE_ITEM_ENTITY, compression, |w| {
        w.write_varint(collected_id);
        w.write_varint(collector_id);
        w.write_varint(pickup_count);
    })
}

pub fn encode_change_difficulty(
    difficulty: u8,
    locked: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::CHANGE_DIFFICULTY, compression, |w| {
        w.write_varint(difficulty as i32); // Protocol 772: VarInt!
        w.write_bool(locked);
    })
}

#[allow(clippy::too_many_arguments)]
/// `data_kept`: 1 attributes, 2 entity data.
pub fn encode_respawn(spawn: &SpawnInfo, data_kept: u8, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::RESPAWN, compression, |w| {
        spawn.write(w);
        w.write_u8(data_kept);
    })
}

/// Send EntityMetadata for a dropped `ItemEntity` (index 8, type 7=Slot in MC 1.21.8).
pub fn encode_item_entity_metadata(
    entity_id: i32,
    item: ItemStack,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, compression, |w| {
        w.write_varint(entity_id);
        w.write_u8(8); // ItemEntity DATA_ITEM index = 8
        w.write_varint(7); // EntityDataSerializer SLOT = 7
        write_slot(w, item);
        w.write_u8(0xFF); // End of metadata
    })
}

/// Encode `SET_ENTITY_DATA (0x5C)` for Entity shared flags (index 0, serializer BYTE=0)
/// and EntityPose (index 6, serializer POSE=20): 0=STANDING, 1=FALL_FLYING, 2=SLEEPING, 3=SWIMMING, 5=CROUCHING.
pub fn encode_entity_pose_flags(
    entity_id: i32,
    shared_flags: u8,
    pose: i32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, compression, |w| {
        w.write_varint(entity_id);
        w.write_u8(0); // Entity DATA_SHARED_FLAGS_ID = 0
        w.write_varint(0); // Serializer BYTE = 0
        w.write_u8(shared_flags);
        w.write_u8(6); // Entity DATA_POSE = 6
        w.write_varint(21); // POSE
        w.write_varint(pose);
        w.write_u8(0xFF); // End of metadata
    })
}

#[derive(Debug, Clone)]
pub struct ContainerClickPacket {
    pub window_id: i32,
    pub state_id: i32,
    pub slot: i16,
    pub button: i8,
    pub mode: i32, // 0=Pickup, 1=QuickMove, 2=Swap, 3=Clone, 4=Throw, 5=QuickCraft, 6=PickupAll
    /// Client-predicted slot contents after the click (`changedSlots`).
    pub changed_slots: Vec<(i16, HashedStack)>,
    /// Client-predicted carried item (`carriedItem`).
    pub carried: HashedStack,
}

/// Vanilla `HashedStack` (1.21.5+): what the client believes a slot holds. Component patches are
/// only known by hash, so stacks with components are kept as `Hashed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashedStack {
    Empty,
    Plain { item_id: i32, count: i32 },
    Hashed { item_id: i32, count: i32 },
}

impl HashedStack {
    fn read(r: &mut PacketReader) -> ProtoResult<Self> {
        if !r.read_bool()? {
            return Ok(HashedStack::Empty);
        }
        let item_id = r.read_varint()?;
        let count = r.read_varint()?;
        let added = r.read_varint()?;
        for _ in 0..added.clamp(0, 256) {
            let _ty = r.read_varint()?;
            let _hash = r.read_i32()?;
        }
        let removed = r.read_varint()?;
        for _ in 0..removed.clamp(0, 256) {
            let _ty = r.read_varint()?;
        }
        Ok(if added == 0 && removed == 0 {
            HashedStack::Plain { item_id, count }
        } else {
            HashedStack::Hashed { item_id, count }
        })
    }

    /// Whether the client's claim certainly equals `stack` (unknown hashes never match).
    pub fn matches(&self, stack: &ItemStack) -> bool {
        match *self {
            HashedStack::Empty => stack.is_empty(),
            HashedStack::Plain { item_id, count } => {
                !stack.is_empty()
                    && stack.item_id == item_id
                    && stack.count as i32 == count
                    && stack.damage == 0
                    && stack.potion_id == 0
                    && stack.enchant_bits == 0
            }
            HashedStack::Hashed { .. } => false,
        }
    }
}

impl ContainerClickPacket {
    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        let window_id = r.read_varint()?;
        let state_id = r.read_varint()?;
        let slot = r.read_i16()?;
        let button = r.read_i8()?;
        let mode = r.read_varint()?;
        let mut changed_slots = Vec::new();
        let mut carried = HashedStack::Empty;
        if let Ok(n) = r.read_varint() {
            for _ in 0..n.clamp(0, 128) {
                let s = r.read_i16()?;
                changed_slots.push((s, HashedStack::read(&mut r)?));
            }
            carried = HashedStack::read(&mut r).unwrap_or(HashedStack::Empty);
        }
        Ok(Self { window_id, state_id, slot, button, mode, changed_slots, carried })
    }

    pub fn encode(&self, compression: Option<usize>) -> Bytes {
        build_packet(play_sb::CONTAINER_CLICK, compression, |w| {
            w.write_varint(self.window_id);
            w.write_varint(self.state_id);
            w.write_i16(self.slot);
            w.write_i8(self.button);
            w.write_varint(self.mode);
            w.write_varint(0); // changed_slots count
            w.write_bool(false); // carried_item OptionalHashedStack absent
        })
    }
}

#[derive(Debug, Clone)]
pub struct InteractPacket {
    pub entity_id: i32,
    pub action: i32, // 0=Interact, 1=Attack, 2=InteractAt
    /// Point of the entity, for InteractAt.
    pub target: Option<[f32; 3]>,
    pub hand: i32,
    pub sneaking: bool,
}

impl InteractPacket {
    pub fn decode(data: &[u8]) -> ProtoResult<Self> {
        let mut r = PacketReader::new(data);
        let entity_id = r.read_varint()?;
        let action = r.read_varint()?;
        let target = if action == 2 { Some([r.read_f32()?, r.read_f32()?, r.read_f32()?]) } else { None };
        let hand = if action == 0 || action == 2 { r.read_varint()? } else { 0 };
        let sneaking = r.read_bool()?;
        Ok(Self {
            entity_id,
            action,
            target,
            hand,
            sneaking,
        })
    }

    pub fn encode_attack(entity_id: i32, sneaking: bool, compression: Option<usize>) -> Bytes {
        build_packet(play_sb::INTERACT, compression, |w| {
            w.write_varint(entity_id);
            w.write_varint(1); // Attack
            w.write_bool(sneaking);
        })
    }
}

pub fn decode_set_creative_slot(data: &[u8]) -> ProtoResult<(i16, ItemStack)> {
    let mut r = PacketReader::new(data);
    let slot = r.read_i16()?;
    let item = read_slot(&mut r)?;
    Ok((slot, item))
}

pub fn encode_set_creative_slot(
    slot: i16,
    item: ItemStack,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_sb::SET_CREATIVE_MODE_SLOT, compression, |w| {
        w.write_i16(slot);
        write_slot(w, item);
    })
}

pub fn decode_use_item(data: &[u8]) -> ProtoResult<(i32, i32, f32, f32)> {
    let mut r = PacketReader::new(data);
    let hand = r.read_varint()?;
    let sequence = r.read_varint()?;
    let yaw = r.read_f32().unwrap_or(0.0);
    let pitch = r.read_f32().unwrap_or(0.0);
    Ok((hand, sequence, yaw, pitch))
}

pub fn encode_use_item(hand: i32, sequence: i32, compression: Option<usize>) -> Bytes {
    encode_use_item_rot(hand, sequence, 0.0, 0.0, compression)
}

pub fn encode_use_item_rot(
    hand: i32,
    sequence: i32,
    yaw: f32,
    pitch: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_sb::USE_ITEM, compression, |w| {
        w.write_varint(hand);
        w.write_varint(sequence);
        w.write_f32(yaw);
        w.write_f32(pitch);
    })
}

pub fn encode_client_command(action: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::CLIENT_COMMAND, compression, |w| {
        w.write_varint(action);
    })
}

pub fn encode_container_close_sb(window_id: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::CONTAINER_CLOSE, compression, |w| {
        w.write_varint(window_id);
    })
}

pub fn encode_set_passengers(
    vehicle_entity_id: i32,
    passengers: &[i32],
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::SET_PASSENGERS, compression, |w| {
        w.write_varint(vehicle_entity_id);
        w.write_varint(passengers.len() as i32);
        for &pid in passengers {
            w.write_varint(pid);
        }
    })
}

pub fn encode_move_vehicle_cb(
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::MOVE_VEHICLE, compression, |w| {
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_f32(yaw);
        w.write_f32(pitch);
    })
}

pub fn decode_move_vehicle_sb(data: &[u8]) -> ProtoResult<(f64, f64, f64, f32, f32, bool)> {
    let mut r = PacketReader::new(data);
    let x = r.read_f64()?;
    let y = r.read_f64()?;
    let z = r.read_f64()?;
    let yaw = r.read_f32()?;
    let pitch = r.read_f32()?;
    let on_ground = r.read_bool().unwrap_or(true);
    Ok((x, y, z, yaw, pitch, on_ground))
}

pub fn encode_move_vehicle_sb(
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_sb::MOVE_VEHICLE, compression, |w| {
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_f32(yaw);
        w.write_f32(pitch);
        w.write_bool(on_ground);
    })
}

pub fn decode_container_button_click(data: &[u8]) -> ProtoResult<(i32, i32)> {
    let mut r = PacketReader::new(data);
    let wid = r.read_varint()?;
    let bid = r.read_varint()?;
    Ok((wid, bid))
}

pub fn encode_container_button_click(
    window_id: i32,
    button_id: i32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_sb::CONTAINER_BUTTON_CLICK, compression, |w| {
        w.write_varint(window_id);
        w.write_varint(button_id);
    })
}

pub fn decode_rename_item(data: &[u8]) -> ProtoResult<String> {
    let mut r = PacketReader::new(data);
    r.read_str(256)
}

pub fn encode_rename_item(name: &str, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::RENAME_ITEM, compression, |w| {
        w.write_str(name);
    })
}

pub fn decode_select_trade(data: &[u8]) -> ProtoResult<i32> {
    let mut r = PacketReader::new(data);
    r.read_varint()
}

pub fn encode_select_trade(slot: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::SELECT_TRADE, compression, |w| {
        w.write_varint(slot);
    })
}

/// `ClientboundHorseScreenOpenPacket`
pub fn encode_horse_screen_open(window: i32, columns: i32, horse: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::HORSE_SCREEN_OPEN, compression, |w| {
        w.write_varint(window);
        w.write_varint(columns);
        w.write_i32(horse);
    })
}

/// Wire representation of one MC 1.21.8 `MerchantOffer` for `MERCHANT_OFFERS (0x2D)`.
#[derive(Debug, Clone)]
pub struct MerchantOfferWire {
    pub cost_a_id: i32,
    pub cost_a_count: i32,
    /// Only a bottle of water will do.
    pub water: bool,
    /// `rewardExp`, not told to clients.
    pub reward_exp: bool,
    pub cost_b: Option<(i32, i32)>,
    pub result: ItemStack,
    pub uses: i32,
    pub max_uses: i32,
    pub xp: i32,
    pub special_price: i32,
    pub price_multiplier: f32,
    pub demand: i32,
}

pub fn encode_merchant_offers(
    window_id: i32,
    offers: &[MerchantOfferWire],
    villager_level: i32,
    experience: i32,
    is_regular_villager: bool,
    can_restock: bool,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::MERCHANT_OFFERS, compression, |w| {
        w.write_varint(window_id);
        w.write_varint(offers.len() as i32);
        for o in offers {
            // ItemCost A
            w.write_varint(o.cost_a_id);
            w.write_varint(o.cost_a_count);
            // DataComponentExactPredicate
            if o.water {
                w.write_varint(1);
                w.write_varint(42);
                w.write_bool(true);
                w.write_varint(0);
                w.write_bool(false);
                w.write_varint(0);
                w.write_bool(false);
            } else {
                w.write_varint(0);
            }
            // Result Slot
            write_slot(w, o.result);
            // Optional ItemCost B
            if let Some((bid, bcnt)) = o.cost_b {
                w.write_bool(true);
                w.write_varint(bid);
                w.write_varint(bcnt);
                w.write_varint(0);
            } else {
                w.write_bool(false);
            }
            w.write_bool(o.uses >= o.max_uses);
            w.write_i32(o.uses);
            w.write_i32(o.max_uses);
            w.write_i32(o.xp);
            w.write_i32(o.special_price);
            w.write_f32(o.price_multiplier);
            w.write_i32(o.demand);
        }
        w.write_varint(villager_level);
        w.write_varint(experience);
        w.write_bool(is_regular_villager);
        w.write_bool(can_restock);
    })
}

pub fn encode_boss_event_add(
    uuid: Uuid,
    title: &str,
    health_ratio: f32,
    color: i32,
    division: i32,
    flags: u8,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::BOSS_EVENT, compression, |w| {
        w.write_uuid(uuid);
        w.write_varint(0); // Add
        w.write_nbt_text(title);
        w.write_f32(health_ratio.clamp(0.0, 1.0));
        w.write_varint(color);
        w.write_varint(division);
        w.write_u8(flags);
    })
}

pub fn encode_boss_event_health(
    uuid: Uuid,
    health_ratio: f32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::BOSS_EVENT, compression, |w| {
        w.write_uuid(uuid);
        w.write_varint(2); // UpdateHealth
        w.write_f32(health_ratio.clamp(0.0, 1.0));
    })
}

pub fn encode_boss_event_remove(uuid: Uuid, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::BOSS_EVENT, compression, |w| {
        w.write_uuid(uuid);
        w.write_varint(1); // Remove
    })
}

pub fn encode_interact_use(entity_id: i32, hand: i32, sneaking: bool, compression: Option<usize>) -> Bytes {
    build_packet(play_sb::INTERACT, compression, |w| {
        w.write_varint(entity_id);
        w.write_varint(0); // Interact
        w.write_varint(hand);
        w.write_bool(sneaking);
    })
}

/// `ClientboundExplodePacket`: center, optional player knockback, explosion particle (a
/// parameterless particle type id) and the sound event (registry reference).
pub fn encode_explode(
    center: (f64, f64, f64),
    knockback: Option<(f64, f64, f64)>,
    particle_id: i32,
    sound_event_id: i32,
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::EXPLODE, compression, |w| {
        w.write_f64(center.0);
        w.write_f64(center.1);
        w.write_f64(center.2);
        match knockback {
            Some(k) => {
                w.write_bool(true);
                w.write_f64(k.0);
                w.write_f64(k.1);
                w.write_f64(k.2);
            }
            None => w.write_bool(false),
        }
        w.write_varint(particle_id);
        // Holder<SoundEvent>: registry id + 1 (0 would mean an inline definition)
        w.write_varint(sound_event_id + 1);
    })
}

/// `SET_ENTITY_DATA` for `ExperienceOrb.DATA_VALUE` (index 8, INT serializer).
pub fn encode_xp_orb_metadata(entity_id: i32, value: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, compression, |w| {
        w.write_varint(entity_id);
        w.write_u8(8);
        w.write_varint(1); // EntityDataSerializers.INT
        w.write_varint(value);
        w.write_u8(0xFF);
    })
}

/// `ClientboundAddEntityPacket` with the type-specific `data` field and initial velocity.
#[allow(clippy::too_many_arguments)]
pub fn encode_spawn_entity_with_data(
    entity_id: i32,
    entity_uuid: Uuid,
    entity_type_id: i32,
    pos: (f64, f64, f64),
    yaw: f32,
    pitch: f32,
    data: i32,
    vel: (f64, f64, f64),
    compression: Option<usize>,
) -> Bytes {
    build_packet(play_cb::ADD_ENTITY, compression, |w| {
        w.write_varint(entity_id);
        w.write_uuid(entity_uuid);
        w.write_varint(entity_type_id);
        w.write_f64(pos.0);
        w.write_f64(pos.1);
        w.write_f64(pos.2);
        w.write_i8(deg_to_angle(pitch));
        w.write_i8(deg_to_angle(yaw));
        w.write_i8(deg_to_angle(yaw));
        w.write_varint(data);
        w.write_i16((vel.0.clamp(-3.9, 3.9) * 8000.0) as i16);
        w.write_i16((vel.1.clamp(-3.9, 3.9) * 8000.0) as i16);
        w.write_i16((vel.2.clamp(-3.9, 3.9) * 8000.0) as i16);
    })
}

/// `ClientboundCooldownPacket`: cooldown group (item id) and duration in ticks.
pub fn encode_cooldown(group: &str, duration: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::COOLDOWN, compression, |w| {
        w.write_str(group);
        w.write_varint(duration);
    })
}

/// `ClientboundOpenBookPacket`.
pub fn encode_open_book(hand: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::OPEN_BOOK, compression, |w| w.write_varint(hand))
}

/// `SET_ENTITY_DATA` with a single BYTE entry.
pub fn encode_entity_byte_metadata(entity_id: i32, index: u8, value: u8, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, compression, |w| {
        w.write_varint(entity_id);
        w.write_u8(index);
        w.write_varint(0); // EntityDataSerializers.BYTE
        w.write_u8(value);
        w.write_u8(0xFF);
    })
}

/// `ClientboundBlockEventPacket` (piston/note block/chest animations).
pub fn encode_block_event(pos: BlockPos, id: u8, param: u8, block_id: i32, compression: Option<usize>) -> Bytes {
    build_packet(play_cb::BLOCK_EVENT, compression, |w| {
        w.write_position(pos);
        w.write_u8(id);
        w.write_u8(param);
        w.write_varint(block_id);
    })
}

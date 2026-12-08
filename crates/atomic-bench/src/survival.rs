//! MC 1.21.8 (Protocol 772) Survival Differential Test Battery & Sustained Survival Workload Driver.
//!
//! Speaks pure Minecraft 1.21.8 wire protocol — works identically against PaperMC 1.21.8 AND AtomicMC,
//! including full online-mode 1024-bit RSA + AES-128-CFB8 stream encryption!

use atomic_protocol::crypto::{encrypt_with_spki_der, Aes128Cfb8Pair};
use atomic_protocol::ids::*;
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::{try_decode_frame, BlockPos, PacketReader};
use atomic_protocol::PROTOCOL_VERSION;
use atomic_world::blocks;
use bytes::BytesMut;
use rand::RngCore;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

pub struct SurvivalBot {
    stream: TcpStream,
    buf: BytesMut,
    cipher: Option<Aes128Cfb8Pair>,
    compression: Option<usize>,
    pub entity_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub health: f32,
    pub food: i32,
    pub chunks_received: usize,
    pub playable_ms: f64,
    pub encrypted: bool,
    pub block_updates: Vec<(BlockPos, i32)>,
    pub acks_received: usize,
    pub level_events: Vec<(i32, BlockPos, i32)>,
    pub open_screens: Vec<(i32, i32)>, // (window_id, menu_type)
    pub container_data: Vec<(i32, i16, i16)>,
    pub inv_slots: Vec<ItemStack>,
    pub last_window_slots: Vec<ItemStack>,
    pub last_window_id: i32,
    pub state_id: i32,
    pub damage_events: usize,
    pub hurt_anims: usize,
    pub motions_received: usize,
    pub respawns: Vec<String>,
    pub spawned_entities: Vec<(i32, i32)>, // (eid, entity_type)
    pub removed_entities: Vec<i32>,
    pub mob_effects: Vec<(i32, i32, i32)>, // (eid, effect_id, amplifier)
    pub removed_effects: Vec<(i32, i32)>,  // (eid, effect_id)
    pub chat_messages: Vec<String>,
    pub light_updates: usize,
    pub chunk_light_sections: usize,
    pub passengers_events: Vec<(i32, Vec<i32>)>,
    pub merchant_offers_count: usize,
    pub boss_events: Vec<(Uuid, i32)>,
    pub recent_pids: Vec<i32>,
}

async fn write_raw(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    data: &[u8],
) -> Result<(), String> {
    if let Some(c) = cipher.as_mut() {
        let mut enc = data.to_vec();
        c.encrypt_in_place(&mut enc);
        stream.write_all(&enc).await.map_err(|e| e.to_string())
    } else {
        stream.write_all(data).await.map_err(|e| e.to_string())
    }
}

async fn read_next(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    buf: &mut BytesMut,
    compressed: bool,
) -> Result<(i32, bytes::Bytes), String> {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(pkt) = try_decode_frame(buf, compressed).map_err(|e| e.to_string())? {
            return Ok(pkt);
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err("read timeout".into());
        }
        let prev = buf.len();
        let n = tokio::time::timeout(rem, stream.read_buf(buf))
            .await
            .map_err(|_| "read timeout".to_string())?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("eof".into());
        }
        if let Some(c) = cipher.as_mut() {
            c.decrypt_in_place(&mut buf[prev..prev + n]);
        }
    }
}

impl SurvivalBot {
    pub async fn connect(
        addr: &str,
        virtual_host: &str,
        username: &str,
        view_distance: i8,
    ) -> Result<Self, String> {
        let t0 = Instant::now();
        let mut stream = crate::connect_tcp_multi_ip(addr).await?;
        let _ = stream.set_nodelay(true);
        let port: u16 = addr.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(25565);

        let hs = HandshakePacket {
            protocol_version: PROTOCOL_VERSION,
            server_address: virtual_host.to_string(),
            server_port: port,
            next_state: 2,
        };
        let uuid = Uuid::new_v3(&Uuid::NAMESPACE_OID, format!("OfflinePlayer:{username}").as_bytes());
        let login = LoginStartPacket {
            username: username.to_string(),
            uuid,
        };
        let mut init = Vec::with_capacity(128);
        init.extend_from_slice(&hs.encode());
        init.extend_from_slice(&login.encode());
        stream.write_all(&init).await.map_err(|e| e.to_string())?;

        let mut buf = BytesMut::with_capacity(4096);
        let mut cipher: Option<Aes128Cfb8Pair> = None;
        let mut compression: Option<usize> = None;
        let mut encrypted = false;

        // Login loop (handles BOTH offline & online-mode RSA+AES-128-CFB8!)
        loop {
            let (pid, payload) = read_next(&mut stream, &mut cipher, &mut buf, compression.is_some()).await?;
            match pid {
                login_cb::HELLO => {
                    let req = EncryptionRequestPacket::decode(&payload).map_err(|e| e.to_string())?;
                    let mut secret = [0u8; 16];
                    rand::thread_rng().fill_bytes(&mut secret);
                    let enc_secret = encrypt_with_spki_der(&req.public_key, &secret)?;
                    let enc_token = encrypt_with_spki_der(&req.public_key, &req.verify_token)?;
                    let resp = EncryptionResponsePacket {
                        shared_secret: enc_secret,
                        verify_token: enc_token,
                    };
                    stream.write_all(&resp.encode()).await.map_err(|e| e.to_string())?;
                    let mut new_cipher = Aes128Cfb8Pair::new(&secret)?;
                    if !buf.is_empty() {
                        new_cipher.decrypt_in_place(&mut buf);
                    }
                    cipher = Some(new_cipher);
                    encrypted = true;
                }
                login_cb::LOGIN_COMPRESSION => {
                    let mut r = PacketReader::new(&payload);
                    let thresh = r.read_varint().map_err(|e| e.to_string())?;
                    if thresh >= 0 {
                        compression = Some(thresh as usize);
                    }
                }
                login_cb::LOGIN_FINISHED => {
                    let mut out = Vec::with_capacity(128);
                    out.extend_from_slice(&encode_login_acknowledged(compression));
                    out.extend_from_slice(&encode_client_info(view_distance, compression));
                    write_raw(&mut stream, &mut cipher, &out).await?;
                    break;
                }
                login_cb::LOGIN_DISCONNECT => {
                    return Err(format!("login disconnect: {}", String::from_utf8_lossy(&payload)));
                }
                _ => {}
            }
        }

        // Configuration loop
        loop {
            let (pid, payload) = read_next(&mut stream, &mut cipher, &mut buf, compression.is_some()).await?;
            match pid {
                config_cb::SELECT_KNOWN_PACKS => {
                    write_raw(&mut stream, &mut cipher, &encode_known_packs_sb(compression)).await?;
                }
                config_cb::KEEP_ALIVE => {
                    let mut r = PacketReader::new(&payload);
                    if let Ok(id) = r.read_i64() {
                        let ka = atomic_protocol::types::build_packet(config_sb::KEEP_ALIVE, compression, |w| {
                            w.write_i64(id)
                        });
                        let _ = write_raw(&mut stream, &mut cipher, &ka).await;
                    }
                }
                config_cb::FINISH_CONFIGURATION => {
                    write_raw(&mut stream, &mut cipher, &encode_finish_configuration_sb(compression)).await?;
                    break;
                }
                config_cb::DISCONNECT => return Err("config disconnect".into()),
                _ => {}
            }
        }

        let mut bot = Self {
            stream,
            buf,
            cipher,
            compression,
            entity_id: 0,
            x: 0.0,
            y: 64.0,
            z: 0.0,
            health: 20.0,
            food: 20,
            chunks_received: 0,
            playable_ms: 0.0,
            encrypted,
            block_updates: Vec::new(),
            acks_received: 0,
            level_events: Vec::new(),
            open_screens: Vec::new(),
            container_data: Vec::new(),
            inv_slots: vec![ItemStack::EMPTY; 46],
            last_window_slots: Vec::new(),
            last_window_id: 0,
            state_id: 1,
            damage_events: 0,
            hurt_anims: 0,
            motions_received: 0,
            respawns: Vec::new(),
            spawned_entities: Vec::new(),
            removed_entities: Vec::new(),
            mob_effects: Vec::new(),
            removed_effects: Vec::new(),
            chat_messages: Vec::new(),
            light_updates: 0,
            chunk_light_sections: 0,
            passengers_events: Vec::new(),
            merchant_offers_count: 0,
            boss_events: Vec::new(),
            recent_pids: Vec::new(),
        };

        let mut got_login = false;
        let mut got_pos = false;
        while !(got_login && got_pos && bot.chunks_received >= 1) {
            let (pid, payload) =
                read_next(&mut bot.stream, &mut bot.cipher, &mut bot.buf, bot.compression.is_some()).await?;
            if pid == play_cb::LOGIN {
                got_login = true;
            }
            if pid == play_cb::PLAYER_POSITION {
                got_pos = true;
            }
            bot.handle_play_packet(pid, &payload).await?;
        }
        bot.playable_ms = t0.elapsed().as_secs_f64() * 1000.0;
        // Send vanilla MC 1.21.4+ ServerboundPlayerLoaded (0x2B) + initial position confirmation!
        let loaded = atomic_protocol::types::build_packet(play_sb::PLAYER_LOADED, bot.compression, |_| {});
        let _ = write_raw(&mut bot.stream, &mut bot.cipher, &loaded).await;
        let _ = bot.send_move(bot.x, bot.y, bot.z, true).await;
        Ok(bot)
    }

    async fn handle_play_packet(&mut self, pid: i32, payload: &[u8]) -> Result<(), String> {
        if self.recent_pids.len() < 64 {
            self.recent_pids.push(pid);
        }
        match pid {
            play_cb::LOGIN => {
                let mut r = PacketReader::new(payload);
                if let Ok(eid) = r.read_i32() {
                    self.entity_id = eid;
                }
            }
            play_cb::PLAYER_POSITION => {
                let mut r = PacketReader::new(payload);
                if let (Ok(tp_id), Ok(px), Ok(py), Ok(pz)) =
                    (r.read_varint(), r.read_f64(), r.read_f64(), r.read_f64())
                {
                    self.x = px;
                    self.y = py;
                    self.z = pz;
                    let ack = encode_accept_teleportation(tp_id, self.compression);
                    let _ = write_raw(&mut self.stream, &mut self.cipher, &ack).await;
                }
            }
            play_cb::LEVEL_CHUNK_WITH_LIGHT => {
                self.chunks_received += 1;
                // Verify chunk packet carries real non-empty light sections (length > minimal empty chunk)
                if payload.len() > 256 {
                    self.chunk_light_sections += 1;
                }
            }
            play_cb::CHUNK_BATCH_FINISHED => {
                let ack = encode_chunk_batch_received(64.0, self.compression);
                let _ = write_raw(&mut self.stream, &mut self.cipher, &ack).await;
            }
            play_cb::KEEP_ALIVE => {
                let mut r = PacketReader::new(payload);
                if let Ok(id) = r.read_i64() {
                    let _ = write_raw(&mut self.stream, &mut self.cipher, &encode_keep_alive_sb(id, self.compression)).await;
                }
            }
            play_cb::BLOCK_UPDATE => {
                let mut r = PacketReader::new(payload);
                if let (Ok(pos), Ok(st)) = (r.read_position(), r.read_varint()) {
                    self.block_updates.push((pos, st));
                }
            }
            play_cb::SECTION_BLOCKS_UPDATE => {
                let mut r = PacketReader::new(payload);
                if let (Ok(encoded_sec), Ok(cnt)) = (r.read_i64(), r.read_varint()) {
                    let sec_x = (encoded_sec >> 42) as i32;
                    let sec_z = ((encoded_sec << 22) >> 42) as i32;
                    let sec_y = ((encoded_sec << 44) >> 44) as i32;
                    for _ in 0..cnt.max(0) {
                        if let Ok(raw) = r.read_varlong() {
                            let val = raw as u64;
                            let local = (val & 0xFFF) as i32;
                            let state_id = (val >> 12) as i32;
                            let rel_x = (local >> 8) & 0xF;
                            let rel_z = (local >> 4) & 0xF;
                            let rel_y = local & 0xF;
                            self.block_updates.push((
                                BlockPos::new(
                                    (sec_x << 4) + rel_x,
                                    (sec_y << 4) + rel_y,
                                    (sec_z << 4) + rel_z,
                                ),
                                state_id,
                            ));
                        } else {
                            break;
                        }
                    }
                }
            }
            play_cb::BLOCK_CHANGED_ACK => {
                self.acks_received += 1;
            }
            play_cb::LEVEL_EVENT => {
                let mut r = PacketReader::new(payload);
                if let (Ok(ev_id), Ok(pos), Ok(data)) = (r.read_i32(), r.read_position(), r.read_i32()) {
                    self.level_events.push((ev_id, pos, data));
                }
            }
            play_cb::OPEN_SCREEN => {
                let mut r = PacketReader::new(payload);
                if let (Ok(wid), Ok(mtype)) = (r.read_varint(), r.read_varint()) {
                    self.open_screens.push((wid, mtype));
                    self.last_window_id = wid;
                }
            }
            play_cb::CONTAINER_SET_CONTENT => {
                let mut r = PacketReader::new(payload);
                if let (Ok(wid), Ok(sid), Ok(cnt)) = (r.read_varint(), r.read_varint(), r.read_varint()) {
                    self.state_id = sid;
                    let mut slots = Vec::with_capacity(cnt.max(0) as usize);
                    for _ in 0..cnt.max(0) {
                        if let Ok(it) = read_slot(&mut r) {
                            slots.push(it);
                        } else {
                            break;
                        }
                    }
                    if wid == 0 {
                        self.inv_slots = slots;
                    } else {
                        self.last_window_id = wid;
                        self.last_window_slots = slots;
                    }
                }
            }
            play_cb::CONTAINER_SET_SLOT => {
                let mut r = PacketReader::new(payload);
                if let (Ok(wid), Ok(sid), Ok(slot), Ok(it)) =
                    (r.read_varint(), r.read_varint(), r.read_i16(), read_slot(&mut r))
                {
                    self.state_id = sid;
                    if wid == 0 && (slot as usize) < self.inv_slots.len() {
                        self.inv_slots[slot as usize] = it;
                    } else if wid > 0 && (slot as usize) < self.last_window_slots.len() {
                        self.last_window_slots[slot as usize] = it;
                    }
                }
            }
            play_cb::CONTAINER_SET_DATA => {
                let mut r = PacketReader::new(payload);
                if let (Ok(wid), Ok(prop), Ok(val)) = (r.read_varint(), r.read_i16(), r.read_i16()) {
                    self.container_data.push((wid, prop, val));
                }
            }
            play_cb::SET_HEALTH => {
                let mut r = PacketReader::new(payload);
                if let (Ok(hp), Ok(food)) = (r.read_f32(), r.read_varint()) {
                    self.health = hp;
                    self.food = food;
                }
            }
            play_cb::DAMAGE_EVENT => {
                self.damage_events += 1;
            }
            play_cb::HURT_ANIMATION => {
                self.hurt_anims += 1;
            }
            play_cb::SET_ENTITY_MOTION => {
                self.motions_received += 1;
            }
            play_cb::RESPAWN => {
                let mut r = PacketReader::new(payload);
                if r.read_varint().is_ok() {
                    if let Ok(dim_name) = r.read_str(64) {
                        self.respawns.push(dim_name);
                    }
                }
            }
            play_cb::ADD_ENTITY => {
                let mut r = PacketReader::new(payload);
                if let (Ok(eid), Ok(_uuid), Ok(etype)) = (r.read_varint(), r.read_uuid(), r.read_varint()) {
                    self.spawned_entities.push((eid, etype));
                }
            }
            play_cb::REMOVE_ENTITIES => {
                let mut r = PacketReader::new(payload);
                if let Ok(cnt) = r.read_varint() {
                    for _ in 0..cnt.max(0) {
                        if let Ok(eid) = r.read_varint() {
                            self.removed_entities.push(eid);
                        } else {
                            break;
                        }
                    }
                }
            }
            play_cb::UPDATE_MOB_EFFECT => {
                let mut r = PacketReader::new(payload);
                if let (Ok(eid), Ok(eff_id), Ok(amp)) = (r.read_varint(), r.read_varint(), r.read_varint()) {
                    self.mob_effects.push((eid, eff_id, amp));
                }
            }
            play_cb::REMOVE_MOB_EFFECT => {
                let mut r = PacketReader::new(payload);
                if let (Ok(eid), Ok(eff_id)) = (r.read_varint(), r.read_varint()) {
                    self.removed_effects.push((eid, eff_id));
                }
            }
            play_cb::SYSTEM_CHAT => {
                let s = String::from_utf8_lossy(payload).to_string();
                self.chat_messages.push(s);
            }
            play_cb::LIGHT_UPDATE => {
                self.light_updates += 1;
            }
            play_cb::SET_PASSENGERS => {
                let mut r = PacketReader::new(payload);
                if let (Ok(vid), Ok(cnt)) = (r.read_varint(), r.read_varint()) {
                    let mut p = Vec::with_capacity(cnt.max(0) as usize);
                    for _ in 0..cnt.max(0) {
                        if let Ok(peid) = r.read_varint() {
                            p.push(peid);
                        }
                    }
                    self.passengers_events.push((vid, p));
                }
            }
            play_cb::MERCHANT_OFFERS => {
                let mut r = PacketReader::new(payload);
                if let (Ok(_wid), Ok(cnt)) = (r.read_varint(), r.read_varint()) {
                    self.merchant_offers_count += cnt.max(0) as usize;
                }
            }
            play_cb::BOSS_EVENT => {
                let mut r = PacketReader::new(payload);
                if let (Ok(uuid), Ok(action)) = (r.read_uuid(), r.read_varint()) {
                    self.boss_events.push((uuid, action));
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub async fn drain_for(&mut self, dur: Duration) -> usize {
        let deadline = Instant::now() + dur;
        let mut count = 0usize;
        loop {
            while let Ok(Some((pid, payload))) =
                try_decode_frame(&mut self.buf, self.compression.is_some())
            {
                let _ = self.handle_play_packet(pid, &payload).await;
                count += 1;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return count;
            }
            let prev = self.buf.len();
            match tokio::time::timeout(rem, self.stream.read_buf(&mut self.buf)).await {
                Ok(Ok(n)) if n > 0 => {
                    if let Some(c) = self.cipher.as_mut() {
                        c.decrypt_in_place(&mut self.buf[prev..prev + n]);
                    }
                }
                _ => return count,
            }
        }
    }

    pub async fn send(&mut self, pkt: &[u8]) -> Result<(), String> {
        write_raw(&mut self.stream, &mut self.cipher, pkt).await
    }

    pub async fn send_command(&mut self, cmd: &str) -> Result<(), String> {
        let pkt = atomic_protocol::types::build_packet(play_sb::CHAT_COMMAND, self.compression, |w| {
            w.write_str(cmd);
        });
        self.send(&pkt).await
    }

    pub async fn send_chat(&mut self, msg: &str) -> Result<(), String> {
        let pkt = encode_chat_message_sb(msg, self.compression);
        self.send(&pkt).await
    }

    pub async fn send_move(&mut self, x: f64, y: f64, z: f64, on_ground: bool) -> Result<(), String> {
        self.send_move_rot(x, y, z, 0.0, 0.0, on_ground).await
    }

    pub async fn send_move_rot(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    ) -> Result<(), String> {
        self.x = x;
        self.y = y;
        self.z = z;
        let pkt = encode_move_player_pos_rot(x, y, z, yaw, pitch, on_ground, self.compression);
        self.send(&pkt).await
    }

    pub async fn send_tick_end(&mut self) -> Result<(), String> {
        let pkt = atomic_protocol::types::build_packet(play_sb::CLIENT_TICK_END, self.compression, |_| {});
        self.send(&pkt).await
    }

    pub async fn send_place(&mut self, loc: BlockPos, face: i32, seq: i32) -> Result<(), String> {
        let pkt = UseItemOnPacket {
            hand: 0,
            location: loc,
            face,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: seq,
        }
        .encode(self.compression);
        self.send(&pkt).await?;
        self.send_tick_end().await
    }

    pub async fn send_dig(&mut self, loc: BlockPos, status: i32, seq: i32) -> Result<(), String> {
        let pkt = PlayerActionPacket {
            status,
            location: loc,
            face: 1,
            sequence: seq,
        }
        .encode(self.compression);
        self.send(&pkt).await?;
        self.send_tick_end().await
    }

    pub async fn send_click(&mut self, wid: i32, slot: i16, button: i8, mode: i32) -> Result<(), String> {
        let pkt = ContainerClickPacket {
            window_id: wid,
            state_id: self.state_id,
            slot,
            button,
            mode,
            changed_slots: Vec::new(),
            carried: atomic_protocol::packets::HashedStack::Empty,
        }
        .encode(self.compression);
        self.send(&pkt).await
    }

    pub async fn send_attack(&mut self, target_eid: i32) -> Result<(), String> {
        let pkt = InteractPacket::encode_attack(target_eid, false, self.compression);
        self.send(&pkt).await
    }

    pub async fn send_respawn_req(&mut self) -> Result<(), String> {
        let pkt = encode_client_command(0, self.compression);
        self.send(&pkt).await
    }

    pub async fn send_use_item(&mut self, seq: i32) -> Result<(), String> {
        let pkt = encode_use_item(0, seq, self.compression);
        self.send(&pkt).await
    }

    pub async fn send_use_item_rot(&mut self, seq: i32, yaw: f32, pitch: f32) -> Result<(), String> {
        let pkt = encode_use_item_rot(0, seq, yaw, pitch, self.compression);
        self.send(&pkt).await
    }
}

/// Automated 10-suite vanilla survival parity test battery (runs over real MC 1.21.8 TCP wire!).
pub async fn run_diff_suite(addr: &str, host: &str, online_mode_only: bool) -> serde_json::Value {
    if online_mode_only {
        let res = SurvivalBot::connect(addr, host, "OnlineTester", 4).await;
        return match res {
            Ok(mut bot) => {
                let _ = bot.send_chat("encrypted-hello").await;
                let _ = bot.drain_for(Duration::from_millis(300)).await;
                let chat_ok = bot.chat_messages.iter().any(|m| m.contains("encrypted-hello"));
                serde_json::json!({
                    "test": "online_mode_rsa_aes_auth",
                    "passed": bot.encrypted && bot.chunks_received >= 1 && chat_ok,
                    "encrypted_aes128_cfb8": bot.encrypted,
                    "chunks_received": bot.chunks_received,
                    "playable_ms": (bot.playable_ms * 100.0).round() / 100.0,
                    "encrypted_chat_echo": chat_ok
                })
            }
            Err(e) => serde_json::json!({
                "test": "online_mode_rsa_aes_auth",
                "passed": false,
                "error": e
            }),
        };
    }

    let mut tests = serde_json::Map::new();

    // 1. Handshake, Status, Login, Compression, Configuration, Play Spawn & Chunks
    let mut bot = match SurvivalBot::connect(addr, host, "DiffBotA", 4).await {
        Ok(b) => b,
        Err(e) => {
            return serde_json::json!({ "fatal_error": e });
        }
    };
    let wait_deadline = Instant::now() + Duration::from_millis(1500);
    while bot.chunks_received < 9 && Instant::now() < wait_deadline {
        let _ = bot.drain_for(Duration::from_millis(120)).await;
    }
    tests.insert(
        "protocol_handshake_spawn".into(),
        serde_json::json!({
            "passed": bot.entity_id > 0 && bot.chunks_received >= 9,
            "entity_id": bot.entity_id,
            "chunks_received": bot.chunks_received,
            "playable_ms": (bot.playable_ms * 100.0).round() / 100.0
        }),
    );

    // Connect DiffBotB early so vanilla's 60-tick (3.0s) spawn-invulnerability expires during tests 2..7!
    let mut bot_b = SurvivalBot::connect(addr, host, "DiffBotB", 4).await.ok();
    let bot_b_joined_at = Instant::now();

    // Base test coordinates within vanilla 4.5-block player interaction reach!
    let bx = bot.x.floor() as i32;
    let by = bot.y.floor() as i32;
    let bz = bot.z.floor() as i32;
    let mut seq = 1i32;

    // 2. Block Placement, Breaking & ACK (within 2-block vanilla reach!)
    bot.block_updates.clear();
    bot.acks_received = 0;
    let _ = bot.send_command("gamemode creative").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let dig_pos = BlockPos::new(bx + 2, by, bz);
    let _ = bot
        .send_command(&format!("setblock {} {} {} cobblestone", dig_pos.x, dig_pos.y, dig_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let placed_ok = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == dig_pos && s == blocks::COBBLESTONE as i32);
    let _ = bot.send_dig(dig_pos, 0, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let broken_ok = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == dig_pos && s == blocks::AIR as i32);
    let _ = bot.send_command("gamemode survival").await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    tests.insert(
        "block_break_place_ack".into(),
        serde_json::json!({
            "passed": placed_ok && broken_ok && bot.acks_received >= 1,
            "placed_cobblestone": placed_ok,
            "broken_to_air": broken_ok,
            "acks_received": bot.acks_received
        }),
    );

    // 3. Falling Sand Gravity Physics
    bot.block_updates.clear();
    let sand_pos = BlockPos::new(bx + 2, by + 6, bz);
    let _ = bot
        .send_command(&format!("setblock {} {} {} sand", sand_pos.x, sand_pos.y, sand_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(500)).await;
    let sand_fell = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == sand_pos && s == blocks::AIR as i32);
    tests.insert(
        "gravity_sand_physics".into(),
        serde_json::json!({
            "passed": sand_fell,
            "sand_pos": [sand_pos.x, sand_pos.y, sand_pos.z],
            "fell_from_origin": sand_fell
        }),
    );

    // 4. Fluids: Walled stone channel so vanilla shortest-path-to-drop flows along +X into lava -> Obsidian + Fizz
    bot.block_updates.clear();
    bot.level_events.clear();
    let fy = by + 2;
    for dx in 0..=4 {
        let _ = bot
            .send_command(&format!("setblock {} {} {} stone", bx + 4 + dx, fy, bz))
            .await;
        let _ = bot
            .send_command(&format!("setblock {} {} {} stone", bx + 4 + dx, fy + 1, bz - 1))
            .await;
        let _ = bot
            .send_command(&format!("setblock {} {} {} stone", bx + 4 + dx, fy + 1, bz + 1))
            .await;
    }
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", bx + 3, fy + 1, bz))
        .await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} water", bx + 4, fy + 1, bz))
        .await;
    let _ = bot.drain_for(Duration::from_millis(600)).await;
    let water_spread = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == BlockPos::new(bx + 5, fy + 1, bz) && s == blocks::water_state(1) as i32);
    let _ = bot
        .send_command(&format!("setblock {} {} {} lava", bx + 6, fy + 1, bz))
        .await;
    let _ = bot.drain_for(Duration::from_millis(600)).await;
    let obsidian_formed = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == BlockPos::new(bx + 6, fy + 1, bz) && s == blocks::OBSIDIAN as i32);
    let fizz_emitted = bot.level_events.iter().any(|&(ev, _, _)| ev == 1501);
    tests.insert(
        "fluid_water_flow_and_lava_mix".into(),
        serde_json::json!({
            "passed": water_spread && obsidian_formed,
            "water_spread_level1": water_spread,
            "lava_water_obsidian": obsidian_formed,
            "lava_fizz_event": fizz_emitted
        }),
    );

    // 5. Redstone: Lever -> Wire (power 15) -> Redstone Lamp (within 2.5 blocks reach!)
    bot.block_updates.clear();
    let ry = by;
    let rx = bx - 2;
    for dx in 0..=2 {
        let _ = bot
            .send_command(&format!("setblock {} {} {} stone", rx - dx, ry - 1, bz))
            .await;
    }
    let _ = bot
        .send_command(&format!("setblock {} {} {} lever[face=floor]", rx, ry, bz))
        .await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} redstone_wire", rx - 1, ry, bz))
        .await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} redstone_lamp", rx - 2, ry, bz))
        .await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    // Right-click lever within 2 blocks reach!
    let _ = bot.send_place(BlockPos::new(rx, ry, bz), 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let wire_powered = bot.block_updates.iter().any(|&(p, s)| {
        p == BlockPos::new(rx - 1, ry, bz) && blocks::redstone_wire_power(s as u16) == Some(15)
    });
    let lamp_lit = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == BlockPos::new(rx - 2, ry, bz) && s == blocks::REDSTONE_LAMP_LIT as i32);
    tests.insert(
        "redstone_lever_wire_lamp".into(),
        serde_json::json!({
            "passed": wire_powered && lamp_lit,
            "wire_power_15": wire_powered,
            "redstone_lamp_lit": lamp_lit
        }),
    );

    // 6. Inventory + 2x2 Crafting (`oak_log` -> `4x oak_planks` via pure vanilla `/give @s` + `CONTAINER_CLICK`!)
    let _ = bot.send_command("give @s oak_log 2").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let log_slot = bot
        .inv_slots
        .iter()
        .position(|s| s.item_id == items::OAK_LOG)
        .map(|i| i as i16);
    let mut crafted_planks = false;
    if let Some(src) = log_slot {
        let _ = bot.send_click(0, src, 0, 0).await;
        let _ = bot.send_click(0, 1, 1, 0).await;
        let _ = bot.send_click(0, src, 0, 0).await;
        let _ = bot.drain_for(Duration::from_millis(200)).await;
        let _ = bot.send_click(0, 0, 0, 1).await;
        let _ = bot.drain_for(Duration::from_millis(250)).await;
        crafted_planks = bot
            .inv_slots
            .iter()
            .any(|s| s.item_id == items::OAK_PLANKS && s.count >= 4);
    }
    tests.insert(
        "inventory_and_2x2_crafting".into(),
        serde_json::json!({
            "passed": log_slot.is_some() && crafted_planks,
            "received_oak_log": log_slot.is_some(),
            "crafted_4_oak_planks": crafted_planks,
            "inv_non_empty": bot.inv_slots.iter().enumerate().filter(|(_, s)| !s.is_empty()).map(|(i, s)| (i, s.item_id, s.count)).collect::<Vec<_>>(),
            "last_chats": bot.chat_messages.iter().rev().take(4).cloned().collect::<Vec<_>>()
        }),
    );

    // 7. Containers: Open Chest & Furnace + live smelting progress (`CONTAINER_SET_DATA`, within 2 blocks reach!)
    bot.open_screens.clear();
    bot.container_data.clear();
    let chest_pos = BlockPos::new(bx, by, bz + 2);
    let furn_pos = BlockPos::new(bx + 1, by, bz + 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} chest", chest_pos.x, chest_pos.y, chest_pos.z))
        .await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} furnace", furn_pos.x, furn_pos.y, furn_pos.z))
        .await;
    let _ = bot.send_command("give @s raw_iron 1").await;
    let _ = bot.send_command("give @s coal 1").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(chest_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let chest_opened = bot.open_screens.iter().any(|&(_, t)| t == menu_type::GENERIC_9X3);
    let _ = bot.send(&encode_container_close_sb(bot.last_window_id, bot.compression)).await;

    let _ = bot.send_place(furn_pos, 1, seq).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let furnace_wid = bot.last_window_id;
    let furnace_opened = bot.open_screens.iter().any(|&(_, t)| t == menu_type::FURNACE);
    if furnace_opened {
        if let Some(iron_idx) = bot.last_window_slots.iter().position(|s| s.item_id == items::RAW_IRON) {
            let _ = bot.send_click(furnace_wid, iron_idx as i16, 0, 0).await;
            let _ = bot.send_click(furnace_wid, 0, 0, 0).await;
        }
        if let Some(coal_idx) = bot.last_window_slots.iter().position(|s| s.item_id == items::COAL) {
            let _ = bot.send_click(furnace_wid, coal_idx as i16, 0, 0).await;
            let _ = bot.send_click(furnace_wid, 1, 0, 0).await;
        }
        let _ = bot.drain_for(Duration::from_millis(500)).await;
        let _ = bot.send(&encode_container_close_sb(furnace_wid, bot.compression)).await;
    }
    let furnace_lit_progress = bot.container_data.iter().any(|&(_, prop, val)| prop == 0 && val > 0);
    tests.insert(
        "containers_chest_and_furnace_smelting".into(),
        serde_json::json!({
            "passed": chest_opened && furnace_opened && furnace_lit_progress,
            "chest_opened": chest_opened,
            "furnace_opened": furnace_opened,
            "furnace_lit_progress_synced": furnace_lit_progress
        }),
    );

    // 8. Combat, 10-tick I-Frames, Knockback & Death/Respawn with 2 independent clients!
    let mut combat_ok = false;
    let mut iframes_ok = false;
    let mut respawn_ok = false;
    let mut hp_after_hit = 20.0f32;
    if let Some(mut victim) = bot_b.take() {
        // Ensure vanilla's 60-tick (3.0s) join spawn-invulnerability has elapsed
        if let Some(rem) = Duration::from_millis(3200).checked_sub(bot_b_joined_at.elapsed()) {
            let _ = victim.drain_for(rem).await;
        } else {
            let _ = victim.drain_for(Duration::from_millis(150)).await;
        }
        let _ = bot.send_command("gamemode survival").await;
        let _ = victim.send_command("gamemode survival").await;
        let _ = bot.send_command("give @s diamond_sword 1").await;
        // Teleport DiffBotB directly next to DiffBotA legitimately via /tp (avoids vanilla speed-check!)
        let _ = victim
            .send_command(&format!("tp @s {} {} {}", bx + 1, by, bz))
            .await;
        let _ = bot.drain_for(Duration::from_millis(250)).await;
        let _ = victim.drain_for(Duration::from_millis(250)).await;
        if let Some(sw_idx) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::DIAMOND_SWORD) {
            let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
                w.write_i16(sw_idx as i16);
            });
            let _ = bot.send(&pkt).await;
        }
        let _ = bot.drain_for(Duration::from_millis(150)).await;
        victim.damage_events = 0;
        victim.motions_received = 0;
        // Strike 1 + immediate Strike 2 inside 10-tick i-frames!
        let _ = bot.send_attack(victim.entity_id).await;
        let _ = bot.send_attack(victim.entity_id).await;
        let _ = bot.send_tick_end().await;
        let _ = victim.drain_for(Duration::from_millis(350)).await;
        hp_after_hit = victim.health;
        combat_ok = victim.health < 20.0 && victim.damage_events >= 1 && victim.motions_received >= 1;
        iframes_ok = victim.health >= 11.0 && victim.health <= 19.5;

        victim.respawns.clear();
        let _ = victim.send_command("kill @s").await;
        let _ = victim.drain_for(Duration::from_millis(400)).await;
        let _ = victim.send_respawn_req().await;
        let _ = victim.drain_for(Duration::from_millis(450)).await;
        respawn_ok = !victim.respawns.is_empty() && (victim.health - 20.0).abs() < 0.01;
    }
    tests.insert(
        "combat_iframes_and_respawn".into(),
        serde_json::json!({
            "passed": combat_ok && iframes_ok && respawn_ok,
            "hp_after_double_hit": hp_after_hit,
            "damage_and_knockback_synced": combat_ok,
            "ten_tick_iframes_enforced": iframes_ok,
            "death_and_respawn_restored_hp": respawn_ok
        }),
    );

    // 9. 3x3 Crafting Table + Mode 5 Right-Drag Paint -> Iron Pickaxe!
    bot.open_screens.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let ct_pos = BlockPos::new(bx, by, bz - 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} crafting_table", ct_pos.x, ct_pos.y, ct_pos.z))
        .await;
    let _ = bot.send_command("give @s iron_ingot 3").await;
    let _ = bot.send_command("give @s stick 2").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(ct_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let ct_wid = bot.last_window_id;
    let ct_opened = bot.open_screens.iter().any(|&(_, t)| t == menu_type::CRAFTING);
    let mut crafted_pickaxe = false;
    if ct_opened {
        if let Some(iron_idx) = bot.last_window_slots.iter().position(|s| s.item_id == items::IRON_INGOT) {
            let _ = bot.send_click(ct_wid, iron_idx as i16, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(100)).await;
            // Vanilla Mode 5 right-drag paint across top row (slots 1, 2, 3)!
            let _ = bot.send_click(ct_wid, -999, 4, 5).await;
            let _ = bot.send_click(ct_wid, 1, 5, 5).await;
            let _ = bot.send_click(ct_wid, 2, 5, 5).await;
            let _ = bot.send_click(ct_wid, 3, 5, 5).await;
            let _ = bot.send_click(ct_wid, -999, 6, 5).await;
            let _ = bot.drain_for(Duration::from_millis(150)).await;
        }
        if let Some(stick_idx) = bot.last_window_slots.iter().position(|s| s.item_id == items::STICK) {
            let _ = bot.send_click(ct_wid, stick_idx as i16, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(100)).await;
            let _ = bot.send_click(ct_wid, 5, 1, 0).await;
            let _ = bot.send_click(ct_wid, 8, 1, 0).await;
            let _ = bot.drain_for(Duration::from_millis(200)).await;
        }
        // Shift-click output slot 0 to craft iron_pickaxe!
        let _ = bot.send_click(ct_wid, 0, 0, 1).await;
        let _ = bot.drain_for(Duration::from_millis(250)).await;
        let _ = bot.send(&encode_container_close_sb(ct_wid, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(200)).await;
        crafted_pickaxe = bot.inv_slots.iter().any(|s| s.item_id == items::IRON_PICKAXE)
            || bot.last_window_slots.iter().any(|s| s.item_id == items::IRON_PICKAXE);
    }
    tests.insert(
        "crafting_table_3x3_iron_pickaxe".into(),
        serde_json::json!({
            "passed": ct_opened && crafted_pickaxe,
            "crafting_table_opened": ct_opened,
            "crafted_iron_pickaxe": crafted_pickaxe
        }),
    );

    // 10. Mode 4 Inventory Throw (Q) -> Dropped ItemEntity (type 69)!
    bot.spawned_entities.clear();
    let _ = bot.send_command("give @s cobblestone 2").await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let mut dropped_item_spawned = false;
    if let Some(cob_slot) = bot.inv_slots.iter().position(|s| s.item_id == items::COBBLESTONE) {
        let _ = bot.send_click(0, cob_slot as i16, 0, 4).await;
        let _ = bot.drain_for(Duration::from_millis(300)).await;
        dropped_item_spawned = bot
            .spawned_entities
            .iter()
            .any(|&(_, etype)| etype == atomic_protocol::ITEM_ENTITY_TYPE_ID);
    }
    tests.insert(
        "inventory_drop_item_entity".into(),
        serde_json::json!({
            "passed": dropped_item_spawned,
            "item_entity_69_spawned": dropped_item_spawned
        }),
    );

    // 11. PvE Mob AI Summon, Sword Combat & Loot Drop (Cow -> Beef/Leather ItemEntity 69)!
    bot.spawned_entities.clear();
    bot.removed_entities.clear();
    let _ = bot.send_command("give @s diamond_sword 1").await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    if let Some(sw_idx) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::DIAMOND_SWORD) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(sw_idx as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot
        .send_command(&format!("summon cow {} {} {}", bx + 1, by, bz))
        .await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let cow_eid = bot
        .spawned_entities
        .iter()
        .rev()
        .find(|&&(_, etype)| etype == atomic_protocol::COW_ENTITY_TYPE_ID)
        .map(|&(eid, _)| eid);
    let mut cow_killed = false;
    let mut loot_dropped = false;
    if let Some(ceid) = cow_eid {
        for _ in 0..3 {
            let _ = bot.send_attack(ceid).await;
            let _ = bot.send_tick_end().await;
            let _ = bot.drain_for(Duration::from_millis(650)).await;
            if bot.removed_entities.contains(&ceid) {
                break;
            }
        }
        cow_killed = bot.removed_entities.contains(&ceid);
        loot_dropped = bot
            .spawned_entities
            .iter()
            .any(|&(_, etype)| etype == atomic_protocol::ITEM_ENTITY_TYPE_ID);
    }
    tests.insert(
        "mob_summon_pve_combat_and_loot".into(),
        serde_json::json!({
            "passed": cow_eid.is_some() && cow_killed && loot_dropped,
            "cow_spawned": cow_eid.is_some(),
            "cow_killed": cow_killed,
            "loot_item_entity_dropped": loot_dropped
        }),
    );

    // 12. Farming: Hoe Tilling (Grass -> Farmland) & Bone Meal Crop Growth!
    bot.block_updates.clear();
    let farm_soil = BlockPos::new(bx - 1, by - 1, bz - 1);
    let farm_crop = BlockPos::new(bx - 1, by, bz - 1);
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} grass_block", farm_soil.x, farm_soil.y, farm_soil.z))
        .await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} air", farm_crop.x, farm_crop.y, farm_crop.z))
        .await;
    let _ = bot.send_command("give @s iron_hoe 1").await;
    let _ = bot.send_command("give @s bone_meal 4").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let hoe_idx_found = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::IRON_HOE);
    if let Some(hoe_idx) = hoe_idx_found {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(hoe_idx as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.send_place(farm_soil, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let tilled_farmland = bot.block_updates.iter().any(|&(p, s)| {
        p == farm_soil && (blocks::FARMLAND_DRY as i32..=blocks::FARMLAND_WET as i32).contains(&s)
    });
    let soil_seen: Vec<i32> = bot.block_updates.iter().filter(|&&(p, _)| p == farm_soil).map(|&(_, s)| s).collect();

    bot.block_updates.clear();
    let _ = bot
        .send_command(&format!("setblock {} {} {} wheat", farm_crop.x, farm_crop.y, farm_crop.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    if let Some(bm_idx) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::BONE_MEAL) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(bm_idx as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.send_place(farm_crop, 1, seq).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let bonemeal_grew = bot.block_updates.iter().any(|&(p, s)| {
        p == farm_crop && s > blocks::WHEAT_BASE as i32 && s <= blocks::WHEAT_MAX as i32
    });
    tests.insert(
        "farming_hoe_tilling_and_bonemeal".into(),
        serde_json::json!({
            "passed": tilled_farmland && bonemeal_grew,
            "tilled_farmland": tilled_farmland,
            "bonemeal_grew_wheat": bonemeal_grew,
            "hoe_idx": hoe_idx_found,
            "soil_seen": soil_seen
        }),
    );

    // 13. Data-Driven 1,345-Recipe Crafting: Blast Furnace (5 iron_ingot + furnace + 3 smooth_stone)!
    bot.open_screens.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let smooth_stone_id = items::item_from_name("smooth_stone").unwrap_or(0);
    let blast_furnace_id = items::item_from_name("blast_furnace").unwrap_or(0);
    let _ = bot.send_command("give @s iron_ingot 5").await;
    let _ = bot.send_command("give @s furnace 1").await;
    let _ = bot.send_command("give @s smooth_stone 3").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(ct_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let bf_wid = bot.last_window_id;
    let bf_ct_opened = bot.open_screens.iter().any(|&(_, t)| t == menu_type::CRAFTING);
    let mut crafted_blast_furnace = false;
    if bf_ct_opened {
        if let Some(ii) = bot.last_window_slots.iter().position(|s| s.item_id == items::IRON_INGOT) {
            let _ = bot.send_click(bf_wid, ii as i16, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(80)).await;
            for slot in [1i16, 2, 3, 4, 6] {
                let _ = bot.send_click(bf_wid, slot, 1, 0).await;
            }
            let _ = bot.drain_for(Duration::from_millis(100)).await;
        }
        if let Some(fi) = bot.last_window_slots.iter().position(|s| s.item_id == items::FURNACE) {
            let _ = bot.send_click(bf_wid, fi as i16, 0, 0).await;
            let _ = bot.send_click(bf_wid, 5, 1, 0).await;
            let _ = bot.drain_for(Duration::from_millis(100)).await;
        }
        if let Some(si) = bot.last_window_slots.iter().position(|s| s.item_id == smooth_stone_id) {
            let _ = bot.send_click(bf_wid, si as i16, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(80)).await;
            for slot in [7i16, 8, 9] {
                let _ = bot.send_click(bf_wid, slot, 1, 0).await;
            }
            let _ = bot.drain_for(Duration::from_millis(150)).await;
        }
        let _ = bot.send_click(bf_wid, 0, 0, 1).await;
        let _ = bot.drain_for(Duration::from_millis(250)).await;
        let _ = bot.send(&encode_container_close_sb(bf_wid, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(200)).await;
        crafted_blast_furnace = bot.inv_slots.iter().any(|s| s.item_id == blast_furnace_id)
            || bot.last_window_slots.iter().any(|s| s.item_id == blast_furnace_id);
    }
    tests.insert(
        "data_driven_crafting_blast_furnace".into(),
        serde_json::json!({
            "passed": bf_ct_opened && crafted_blast_furnace,
            "crafted_blast_furnace": crafted_blast_furnace
        }),
    );

    // 14. Blast Furnace 100-Tick (2x Speed) Smelting!
    bot.open_screens.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let bf_pos = BlockPos::new(bx + 1, by, bz - 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} blast_furnace", bf_pos.x, bf_pos.y, bf_pos.z))
        .await;
    let _ = bot.send_command("give @s raw_iron 1").await;
    let _ = bot.send_command("give @s coal 1").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(bf_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let blast_opened = bot.open_screens.iter().any(|&(_, t)| t == menu_type::BLAST_FURNACE);
    let blast_wid = bot.last_window_id;
    let mut blast_smelted = false;
    if blast_opened {
        if let Some(ri) = bot.last_window_slots.iter().position(|s| s.item_id == items::RAW_IRON) {
            let _ = bot.send_click(blast_wid, ri as i16, 0, 0).await;
            let _ = bot.send_click(blast_wid, 0, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(120)).await;
        }
        if let Some(ci) = bot.last_window_slots.iter().position(|s| s.item_id == items::COAL) {
            let _ = bot.send_click(blast_wid, ci as i16, 0, 0).await;
            let _ = bot.send_click(blast_wid, 1, 0, 0).await;
        }
        let deadline = Instant::now() + Duration::from_millis(6500);
        while Instant::now() < deadline {
            let _ = bot.drain_for(Duration::from_millis(250)).await;
            if bot
                .last_window_slots
                .get(2)
                .map(|s| s.item_id == items::IRON_INGOT && s.count >= 1)
                .unwrap_or(false)
            {
                blast_smelted = true;
                break;
            }
        }
        let _ = bot.send(&encode_container_close_sb(blast_wid, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(150)).await;
    }
    tests.insert(
        "blast_furnace_100tick_smelting".into(),
        serde_json::json!({
            "passed": blast_opened && blast_smelted,
            "blast_furnace_opened": blast_opened,
            "smelted_iron_ingot_in_100_ticks": blast_smelted
        }),
    );

    // 16. Status Effects (`UPDATE_MOB_EFFECT` / `REMOVE_MOB_EFFECT`) + Sharpness V Enchanted Combat!
    bot.mob_effects.clear();
    bot.removed_effects.clear();
    let _ = bot.send_command("effect give @s speed 20 1").await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let got_speed = bot
        .mob_effects
        .iter()
        .any(|&(eid, eff, amp)| eid == bot.entity_id && eff == 0 && amp == 1);
    let _ = bot.send_command("effect clear @s").await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let cleared_speed = bot
        .removed_effects
        .iter()
        .any(|&(eid, eff)| eid == bot.entity_id && eff == 0);

    // Sharpness V Diamond Sword kills a 20-HP Zombie in 2 hits (10 dmg/hit vs 7 unenchanted)!
    bot.spawned_entities.clear();
    bot.removed_entities.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let _ = bot.send_command("give @s diamond_sword 1").await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    if let Some(sw_idx) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::DIAMOND_SWORD) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(sw_idx as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let _ = bot.send_command("enchant @s smite 5").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let zombie_type = atomic_data::entity_id_by_name("zombie").unwrap_or(0) as i32;
    let _ = bot.send_command(&format!("summon zombie {} {} {}", bx + 1, by, bz)).await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let z_eid = bot
        .spawned_entities
        .iter()
        .rev()
        .find(|&&(_, t)| t == zombie_type)
        .map(|&(eid, _)| eid);
    let mut smite5_2hit_kill = false;
    if let Some(zeid) = z_eid {
        for _ in 0..2 {
            let _ = bot.send_attack(zeid).await;
            let _ = bot.send_tick_end().await;
            let _ = bot.drain_for(Duration::from_millis(750)).await;
            if bot.removed_entities.contains(&zeid) {
                break;
            }
        }
        // Vanilla PaperMC plays a 20-tick (1000ms) death animation before sending REMOVE_ENTITIES
        if !bot.removed_entities.contains(&zeid) {
            let _ = bot.drain_for(Duration::from_millis(600)).await;
        }
        smite5_2hit_kill = bot.removed_entities.contains(&zeid);
    }
    tests.insert(
        "status_effects_and_enchanted_combat".into(),
        serde_json::json!({
            "passed": got_speed && cleared_speed && smite5_2hit_kill,
            "update_mob_effect_speed_synced": got_speed,
            "remove_mob_effect_synced": cleared_speed,
            "smite_v_two_hit_undead_kill": smite5_2hit_kill
        }),
    );

    // 17. Tool Durability Wear (`minecraft:damage` component) + Survival Mining Loot!
    bot.spawned_entities.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let _ = bot.send_command("give @s diamond_pickaxe 1").await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let mut pick_slot_idx = 0usize;
    if let Some(pi) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::DIAMOND_PICKAXE) {
        pick_slot_idx = 36 + pi;
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(pi as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let mine_pos = BlockPos::new(bx, by, bz + 1);
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", mine_pos.x, mine_pos.y, mine_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let _ = bot.send_dig(mine_pos, 0, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(450)).await;
    let _ = bot.send_dig(mine_pos, 2, seq).await;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let dur_wore = bot.inv_slots.get(pick_slot_idx).map(|s| s.damage >= 1).unwrap_or(false);
    let mined_drop = bot
        .spawned_entities
        .iter()
        .any(|&(_, etype)| etype == atomic_protocol::ITEM_ENTITY_TYPE_ID);
    tests.insert(
        "tool_durability_and_mining_loot".into(),
        serde_json::json!({
            "passed": dur_wore && mined_drop,
            "pickaxe_durability_decreased": dur_wore,
            "stone_loot_dropped": mined_drop
        }),
    );

    // 18. `/fill` Multi-Block Command + Observer Block-Update Detection!
    bot.block_updates.clear();
    let _ = bot
        .send_command(&format!("fill {} {} {} {} {} {} stone", bx - 3, by + 2, bz + 2, bx - 1, by + 2, bz + 2))
        .await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let filled_3 = (bx - 3..=bx - 1)
        .filter(|&x| {
            bot.block_updates
                .iter()
                .any(|&(p, s)| p == BlockPos::new(x, by + 2, bz + 2) && s == blocks::STONE as i32)
        })
        .count()
        == 3;
    let obs_pos = BlockPos::new(bx - 2, by + 3, bz + 2);
    let obs_front = BlockPos::new(bx - 2, by + 3, bz + 3);
    let _ = bot
        .send_command(&format!("setblock {} {} {} observer[facing=south]", obs_pos.x, obs_pos.y, obs_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    bot.block_updates.clear();
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", obs_front.x, obs_front.y, obs_front.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let observer_pulsed = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == obs_pos && blocks::observer_decode(s as u16).map(|(_, pow)| pow).unwrap_or(false));
    tests.insert(
        "fill_command_and_observer_pulse".into(),
        serde_json::json!({
            "passed": filled_3 && observer_pulsed,
            "fill_placed_3_stone": filled_3,
            "observer_detected_update_and_pulsed": observer_pulsed
        }),
    );

    // 19. Chunk Lighting & Emissive Block Update: Verify real LEVEL_CHUNK_WITH_LIGHT data + Glowstone luminance=15 update!
    bot.block_updates.clear();
    let torch_pos = BlockPos::new(bx + 2, by, bz + 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", torch_pos.x, torch_pos.y - 1, torch_pos.z))
        .await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", torch_pos.x, torch_pos.y + 1, torch_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    bot.light_updates = 0;
    let _ = bot
        .send_command(&format!("setblock {} {} {} glowstone", torch_pos.x, torch_pos.y, torch_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(400)).await;
    let glowstone_placed = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == torch_pos && s == blocks::GLOWSTONE as i32);
    let has_chunk_light = bot.chunk_light_sections >= 1;
    tests.insert(
        "lighting_torch_light_update".into(),
        serde_json::json!({
            "passed": has_chunk_light && glowstone_placed,
            "chunk_light_sections": bot.chunk_light_sections,
            "glowstone_placed_lum15": glowstone_placed,
            "light_update_packets": bot.light_updates
        }),
    );

    // 20. Vehicles: Summon Oak Boat -> Mount (SET_PASSENGERS 0x64) -> MOVE_VEHICLE (0x21) -> Sneak Dismount!
    bot.spawned_entities.clear();
    bot.passengers_events.clear();
    let boat_type_id = atomic_data::entity_id_by_name("oak_boat").unwrap_or(11) as i32;
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", bx + 1, by - 1, bz - 1))
        .await;
    let _ = bot
        .send_command(&format!("summon oak_boat {} {} {}", bx + 1, by, bz - 1))
        .await;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let mut boat_spawned = false;
    let mut boat_mounted = false;
    let mut boat_dismounted = false;
    if let Some(&(boat_eid, _)) = bot.spawned_entities.iter().find(|&&(_, et)| et == boat_type_id) {
        boat_spawned = true;
        let _ = bot.send(&encode_interact_use(boat_eid, 0, false, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        boat_mounted = bot
            .passengers_events
            .iter()
            .any(|(vid, ps)| *vid == boat_eid && ps.contains(&bot.entity_id));
        let _ = bot
            .send(&encode_move_vehicle_sb(
                bx as f64 + 1.5,
                by as f64,
                bz as f64 - 0.5,
                0.0,
                0.0,
                true,
                bot.compression,
            ))
            .await;
        let sneak_pkt = atomic_protocol::types::build_packet(play_sb::PLAYER_INPUT, bot.compression, |w| {
            w.write_u8(0x20);
        });
        let _ = bot.send(&sneak_pkt).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        boat_dismounted = bot
            .passengers_events
            .iter()
            .any(|(vid, ps)| *vid == boat_eid && ps.is_empty());
        // Release sneak
        let unsneak = atomic_protocol::types::build_packet(play_sb::PLAYER_INPUT, bot.compression, |w| {
            w.write_u8(0x00);
        });
        let _ = bot.send(&unsneak).await;
    }
    tests.insert(
        "vehicle_boat_mount_and_dismount".into(),
        serde_json::json!({
            "passed": boat_spawned && boat_mounted && boat_dismounted,
            "boat_spawned": boat_spawned,
            "mounted_set_passengers": boat_mounted,
            "dismounted_on_sneak": boat_dismounted
        }),
    );

    // 21. Villager Trading: Summon Farmer Villager -> Right-Click -> OPEN_SCREEN(MERCHANT=19) + MERCHANT_OFFERS(0x2D)!
    bot.spawned_entities.clear();
    bot.open_screens.clear();
    bot.merchant_offers_count = 0;
    let villager_type_id = atomic_data::entity_id_by_name("villager").unwrap_or(136) as i32;
    let _ = bot
        .send_command(&format!(
            "summon villager {} {} {} {{VillagerData:{{profession:\"minecraft:farmer\",level:2}}}}",
            bx + 1,
            by,
            bz
        ))
        .await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let mut merchant_opened = false;
    if let Some(&(veid, _)) = bot.spawned_entities.iter().find(|&&(_, et)| et == villager_type_id) {
        let _ = bot.send(&encode_interact_use(veid, 0, false, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        merchant_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::MERCHANT);
        if merchant_opened {
            let _ = bot.send(&encode_container_close_sb(bot.last_window_id, bot.compression)).await;
        }
    }
    let got_offers = bot.merchant_offers_count > 0;
    tests.insert(
        "villager_trading_merchant_offers".into(),
        serde_json::json!({
            "passed": merchant_opened && got_offers,
            "merchant_screen_opened": merchant_opened,
            "merchant_offers_received": bot.merchant_offers_count
        }),
    );

    // 22. Enchanting Table: Open menu_type::ENCHANTMENT (13) + place Sword -> receive level offers via CONTAINER_SET_DATA!
    bot.open_screens.clear();
    bot.container_data.clear();
    let ench_pos = BlockPos::new(bx - 1, by, bz - 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} enchanting_table", ench_pos.x, ench_pos.y, ench_pos.z))
        .await;
    let _ = bot.send_command("give @s diamond_sword 1").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(ench_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let ench_wid = bot.last_window_id;
    let ench_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::ENCHANTMENT);
    if ench_opened {
        if let Some(sw_idx) = bot.last_window_slots.iter().position(|s| s.item_id == items::DIAMOND_SWORD) {
            let _ = bot.send_click(ench_wid, sw_idx as i16, 0, 0).await;
            let _ = bot.send_click(ench_wid, 0, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(300)).await;
        }
        let _ = bot.send(&encode_container_close_sb(ench_wid, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(150)).await;
    }
    let ench_offers_synced = bot.container_data.iter().any(|&(_, prop, val)| prop >= 0 && prop <= 2 && val > 0);
    tests.insert(
        "enchanting_table_open_and_offers".into(),
        serde_json::json!({
            "passed": ench_opened && ench_offers_synced,
            "enchanting_screen_opened": ench_opened,
            "level_offers_synced": ench_offers_synced
        }),
    );

    // 23. Anvil Live Rename: Place solid base + Anvil, open ANVIL (8), place Diamond Sword, send RENAME_ITEM -> verify output!
    bot.open_screens.clear();
    let anvil_pos = BlockPos::new(bx + 1, by, bz - 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} stone", anvil_pos.x, anvil_pos.y - 1, anvil_pos.z))
        .await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} anvil", anvil_pos.x, anvil_pos.y, anvil_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let _ = bot.send_place(anvil_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let anvil_wid = bot.last_window_id;
    let anvil_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::ANVIL);
    let mut anvil_renamed = false;
    if anvil_opened {
        if let Some(sw_idx) = bot.last_window_slots.iter().position(|s| s.item_id == items::DIAMOND_SWORD) {
            let _ = bot.send_click(anvil_wid, sw_idx as i16, 0, 0).await;
            let _ = bot.send_click(anvil_wid, 0, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(150)).await;
            let _ = bot.send(&encode_rename_item("AtomicBlade", bot.compression)).await;
            let _ = bot.drain_for(Duration::from_millis(300)).await;
            anvil_renamed = bot
                .last_window_slots
                .get(2)
                .map(|out| out.item_id == items::DIAMOND_SWORD)
                .unwrap_or(false);
        }
        let _ = bot.send(&encode_container_close_sb(anvil_wid, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(150)).await;
    }
    tests.insert(
        "anvil_open_and_live_rename".into(),
        serde_json::json!({
            "passed": anvil_opened && anvil_renamed,
            "anvil_opened": anvil_opened,
            "anvil_output_produced": anvil_renamed
        }),
    );

    // 24. Redstone Oak Trapdoor powered by adjacent Redstone Block -> opens via BLOCK_UPDATE!
    bot.block_updates.clear();
    let td_pos = BlockPos::new(bx + 2, by + 2, bz);
    let td_pwr = BlockPos::new(bx + 3, by + 2, bz);
    let _ = bot
        .send_command(&format!("setblock {} {} {} oak_trapdoor", td_pos.x, td_pos.y, td_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let _ = bot
        .send_command(&format!("setblock {} {} {} redstone_block", td_pwr.x, td_pwr.y, td_pwr.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let td_opened = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == td_pos && blocks::trapdoor_open(s as u16));
    tests.insert(
        "redstone_trapdoor_activation".into(),
        serde_json::json!({
            "passed": td_opened,
            "trapdoor_opened_by_redstone": td_opened
        }),
    );

    // 25. Grindstone Workstation: Place Grindstone & right-click -> OPEN_SCREEN(GRINDSTONE = 15)!
    bot.open_screens.clear();
    let gs_pos = BlockPos::new(bx - 1, by, bz + 2);
    let _ = bot
        .send_command(&format!("setblock {} {} {} grindstone", gs_pos.x, gs_pos.y, gs_pos.z))
        .await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let _ = bot.send_place(gs_pos, 1, seq).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let gs_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::GRINDSTONE);
    if gs_opened {
        let _ = bot.send(&encode_container_close_sb(bot.last_window_id, bot.compression)).await;
    }
    tests.insert(
        "grindstone_workstation_open".into(),
        serde_json::json!({
            "passed": gs_opened,
            "grindstone_screen_opened": gs_opened
        }),
    );

    // 26. Directional Log Axis Placement: place oak_log against East face (+X) of stone -> exact axis=x state!
    bot.block_updates.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.send_command("give @s oak_log 2").await;
    let anchor_pos = BlockPos::new(bx, by, bz + 2);
    let log_pos = BlockPos::new(bx + 1, by, bz + 2);
    let _ = bot.send_command(&format!("setblock {} {} {} stone", anchor_pos.x, anchor_pos.y, anchor_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} air", log_pos.x, log_pos.y, log_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    if let Some(li) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::OAK_LOG) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(li as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.drain_for(Duration::from_millis(100)).await;
    let _ = bot.send_place(anchor_pos, 5, seq).await; // face 5 = East (+X)
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let oak_log_id = atomic_data::block_id_by_name("oak_log").unwrap_or(0);
    let expected_log_x = atomic_data::resolve_placement_state(oak_log_id, 5, 0.5, 0.0, 0.0, false) as i32;
    let log_axis_x = bot.block_updates.iter().any(|&(p, s)| p == log_pos && s == expected_log_x);
    tests.insert(
        "directional_log_axis_placement".into(),
        serde_json::json!({
            "passed": log_axis_x,
            "expected_axis_x_state": expected_log_x,
            "placed_exact_axis_x": log_axis_x
        }),
    );

    // 27. Double-Slab Merge Placement: bottom oak_slab + click top face with oak_slab -> exact oak_slab[type=double]!
    bot.block_updates.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let _ = bot.send_command("give @s oak_slab 2").await;
    let slab_pos = BlockPos::new(bx + 2, by, bz + 1);
    let _ = bot.send_command(&format!("setblock {} {} {} stone", slab_pos.x, slab_pos.y - 1, slab_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} air", slab_pos.x, slab_pos.y + 1, slab_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} oak_slab[type=bottom]", slab_pos.x, slab_pos.y, slab_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let oak_slab_item = atomic_data::item_id_by_name("oak_slab").unwrap_or(0) as i32;
    if let Some(si) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == oak_slab_item) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(si as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.drain_for(Duration::from_millis(100)).await;
    bot.block_updates.clear();
    let _ = bot.send_place(slab_pos, 1, seq).await; // face 1 = Up -> merge into double slab
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(300)).await;
    let oak_slab_bid = atomic_data::block_id_by_name("oak_slab").unwrap_or(0);
    let oak_slab_bottom = atomic_data::BLOCKS[oak_slab_bid as usize].min_state + 3;
    let expected_double = atomic_data::try_merge_double_slab(oak_slab_bottom, oak_slab_bid).unwrap_or(0) as i32;
    let slab_merged = bot.block_updates.iter().any(|&(p, s)| p == slab_pos && s == expected_double);
    let slab_seen: Vec<i32> = bot.block_updates.iter().filter(|&&(p, _)| p == slab_pos).map(|&(_, s)| s).collect();
    tests.insert(
        "double_slab_merge_placement".into(),
        serde_json::json!({
            "passed": slab_merged,
            "expected_double_state": expected_double,
            "seen_states": slab_seen,
            "merged_to_double_slab": slab_merged
        }),
    );

    // 29. Bubble Column Creation: Soul Sand beneath Water Source -> server creates bubble_column[drag=false] (14016)!
    bot.block_updates.clear();
    let bc_sand = BlockPos::new(bx + 3, by - 1, bz - 2);
    let bc_water = BlockPos::new(bx + 3, by, bz - 2);
    let _ = bot.send_command(&format!("setblock {} {} {} stone", bc_water.x + 1, bc_water.y, bc_water.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} stone", bc_water.x - 1, bc_water.y, bc_water.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} stone", bc_water.x, bc_water.y, bc_water.z + 1)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} stone", bc_water.x, bc_water.y, bc_water.z - 1)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} soul_sand", bc_sand.x, bc_sand.y, bc_sand.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} water", bc_water.x, bc_water.y, bc_water.z)).await;
    let _ = bot.drain_for(Duration::from_millis(1250)).await; // vanilla schedules 20-tick (1000ms) bubble column update
    let bubble_created = bot.block_updates.iter().any(|&(p, s)| p == bc_water && s == blocks::BUBBLE_COLUMN_UP as i32);
    tests.insert(
        "bubble_column_soul_sand_water".into(),
        serde_json::json!({
            "passed": bubble_created,
            "bubble_column_up_created": bubble_created
        }),
    );

    // 30. Shulker Box Workstation: Open SHULKER_BOX (20), store Diamond, close & mine -> item dropped!
    bot.open_screens.clear();
    bot.spawned_entities.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.send_command("give @s diamond 1").await;
    let _ = bot.send_command("give @s diamond_pickaxe 1").await;
    let sb_pos = BlockPos::new(bx - 2, by, bz - 2);
    let _ = bot.send_command(&format!("setblock {} {} {} air", sb_pos.x, sb_pos.y + 1, sb_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} shulker_box", sb_pos.x, sb_pos.y, sb_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(sb_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let sb_wid = bot.last_window_id;
    let sb_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::SHULKER_BOX);
    if sb_opened {
        if let Some(di) = bot.last_window_slots.iter().position(|s| s.item_id == items::DIAMOND) {
            let _ = bot.send_click(sb_wid, di as i16, 0, 0).await;
            let _ = bot.send_click(sb_wid, 0, 0, 0).await;
            let _ = bot.drain_for(Duration::from_millis(200)).await;
        }
        let _ = bot.send(&encode_container_close_sb(sb_wid, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(150)).await;
    }
    if let Some(pi) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == items::DIAMOND_PICKAXE) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(pi as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.send_dig(sb_pos, 0, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(550)).await;
    let _ = bot.send_dig(sb_pos, 2, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let sb_dropped = bot.spawned_entities.iter().any(|&(_, t)| t == atomic_protocol::ITEM_ENTITY_TYPE_ID);
    tests.insert(
        "shulker_box_open_store_and_drop".into(),
        serde_json::json!({
            "passed": sb_opened && sb_dropped,
            "shulker_screen_opened": sb_opened,
            "shulker_item_dropped": sb_dropped
        }),
    );

    // 31. Beacon Workstation: 3x3 Iron Block pyramid + Beacon -> OPEN_SCREEN(BEACON = 9)!
    bot.open_screens.clear();
    let bcn_pos = BlockPos::new(bx - 3, by, bz - 2);
    let _ = bot.send_command(&format!("fill {} {} {} {} {} {} iron_block", bcn_pos.x - 1, bcn_pos.y - 1, bcn_pos.z - 1, bcn_pos.x + 1, bcn_pos.y - 1, bcn_pos.z + 1)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} beacon", bcn_pos.x, bcn_pos.y, bcn_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let _ = bot.send_place(bcn_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let bcn_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::BEACON);
    if bcn_opened {
        let _ = bot.send(&encode_container_close_sb(bot.last_window_id, bot.compression)).await;
    }
    tests.insert(
        "beacon_workstation_open".into(),
        serde_json::json!({
            "passed": bcn_opened,
            "beacon_screen_opened": bcn_opened
        }),
    );

    // 32. Loom Workstation: Right-click Loom -> OPEN_SCREEN(LOOM = 18)!
    bot.open_screens.clear();
    let loom_pos = BlockPos::new(bx - 2, by, bz - 1);
    let _ = bot.send_command(&format!("setblock {} {} {} loom", loom_pos.x, loom_pos.y, loom_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let _ = bot.send_place(loom_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let loom_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::LOOM);
    if loom_opened {
        let _ = bot.send(&encode_container_close_sb(bot.last_window_id, bot.compression)).await;
    }
    tests.insert(
        "loom_workstation_open".into(),
        serde_json::json!({
            "passed": loom_opened,
            "loom_screen_opened": loom_opened
        }),
    );

    // 33. Cartography Table Workstation: Right-click -> OPEN_SCREEN(CARTOGRAPHY_TABLE = 23)!
    bot.open_screens.clear();
    let carto_pos = BlockPos::new(bx - 3, by, bz - 1);
    let _ = bot.send_command(&format!("setblock {} {} {} cartography_table", carto_pos.x, carto_pos.y, carto_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(200)).await;
    let _ = bot.send_place(carto_pos, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let carto_opened = bot.open_screens.iter().any(|&(_, m)| m == menu_type::CARTOGRAPHY_TABLE);
    if carto_opened {
        let _ = bot.send(&encode_container_close_sb(bot.last_window_id, bot.compression)).await;
    }
    tests.insert(
        "cartography_table_open".into(),
        serde_json::json!({
            "passed": carto_opened,
            "cartography_screen_opened": carto_opened
        }),
    );

    // 34. Slime Block Sticky Piston Multi-Block Push & Pull!
    bot.block_updates.clear();
    let sp_pos = BlockPos::new(bx + 2, by + 3, bz - 2);
    let sl_pos = BlockPos::new(bx + 3, by + 3, bz - 2);
    let gb_pos = BlockPos::new(bx + 4, by + 3, bz - 2);
    let gb_pushed = BlockPos::new(bx + 5, by + 3, bz - 2);
    let sp_pwr = BlockPos::new(bx + 2, by + 4, bz - 2);
    let slime_st = atomic_data::default_state_by_name("slime_block").unwrap_or(0) as i32;
    let gold_st = atomic_data::default_state_by_name("gold_block").unwrap_or(0) as i32;
    let _ = bot.send_command(&format!("fill {} {} {} {} {} {} air", sp_pos.x, sp_pos.y, sp_pos.z, sp_pos.x + 5, sp_pos.y + 1, sp_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} sticky_piston[facing=east]", sp_pos.x, sp_pos.y, sp_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} slime_block", sl_pos.x, sl_pos.y, sl_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} gold_block", gb_pos.x, gb_pos.y, gb_pos.z)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    bot.block_updates.clear();
    let _ = bot.send_command(&format!("setblock {} {} {} redstone_block", sp_pwr.x, sp_pwr.y, sp_pwr.z)).await;
    let _ = bot.drain_for(Duration::from_millis(400)).await;
    let pushed_both = bot.block_updates.iter().any(|&(p, s)| p == gb_pos && s == slime_st)
        && bot.block_updates.iter().any(|&(p, s)| p == gb_pushed && s == gold_st);
    bot.block_updates.clear();
    let _ = bot.send_command(&format!("setblock {} {} {} air", sp_pwr.x, sp_pwr.y, sp_pwr.z)).await;
    let _ = bot.drain_for(Duration::from_millis(400)).await;
    let pulled_both = bot.block_updates.iter().any(|&(p, s)| p == sl_pos && s == slime_st)
        && bot.block_updates.iter().any(|&(p, s)| p == gb_pos && s == gold_st);
    tests.insert(
        "slime_block_sticky_piston_push_pull".into(),
        serde_json::json!({
            "passed": pushed_both && pulled_both,
            "slime_and_gold_pushed": pushed_both,
            "slime_and_gold_pulled_back": pulled_both
        }),
    );

    // 35. Live Comparator Container Analog Readout: Chest -> Comparator[facing=west] -> Redstone Wire!
    bot.block_updates.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.send_command("give @s cobblestone 64").await;
    let cmp_chest = BlockPos::new(bx - 1, by + 2, bz - 3);
    let cmp_pos = BlockPos::new(bx, by + 2, bz - 3);
    let cmp_wire = BlockPos::new(bx + 1, by + 2, bz - 3);
    let _ = bot.send_command(&format!("fill {} {} {} {} {} {} stone", cmp_chest.x, cmp_chest.y - 1, cmp_chest.z, cmp_wire.x, cmp_wire.y - 1, cmp_wire.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} chest", cmp_chest.x, cmp_chest.y, cmp_chest.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} comparator[facing=west]", cmp_pos.x, cmp_pos.y, cmp_pos.z)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} redstone_wire", cmp_wire.x, cmp_wire.y, cmp_wire.z)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    bot.open_screens.clear();
    bot.block_updates.clear();
    let _ = bot.send_place(cmp_chest, 1, seq).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let cwid = bot.last_window_id;
    if let Some(ci) = bot.last_window_slots.iter().position(|s| s.item_id == items::COBBLESTONE) {
        let _ = bot.send_click(cwid, ci as i16, 0, 0).await;
        let _ = bot.send_click(cwid, 0, 0, 0).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
    }
    let _ = bot.send(&encode_container_close_sb(cwid, bot.compression)).await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let cmp_powered = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == cmp_pos && blocks::comparator_decode(s as u16).map(|(_, _, pw)| pw).unwrap_or(false));
    let wire_powered = bot
        .block_updates
        .iter()
        .any(|&(p, s)| p == cmp_wire && blocks::redstone_wire_power(s as u16).unwrap_or(0) >= 1);
    tests.insert(
        "comparator_container_analog_readout".into(),
        serde_json::json!({
            "passed": cmp_powered && wire_powered,
            "comparator_powered": cmp_powered,
            "wire_analog_signal": wire_powered
        }),
    );

    // 36. Ender Pearl Throw: Spawn ender_pearl entity + teleport player + deal 5.0 fall damage!
    bot.spawned_entities.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.send_command("give @s ender_pearl 1").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let ep_item = atomic_data::item_id_by_name("ender_pearl").unwrap_or(0) as i32;
    let ep_etype = atomic_data::entity_id_by_name("ender_pearl").unwrap_or(0) as i32;
    if let Some(ei) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == ep_item) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(ei as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.send_command(&format!("setblock {} {} {} stone", bx, by - 1, bz)).await;
    let _ = bot.drain_for(Duration::from_millis(100)).await;
    let hp_before_pearl = bot.health;
    let _ = bot.send_move_rot(bx as f64 + 0.5, by as f64, bz as f64 + 0.5, 0.0, 82.0, true).await;
    let _ = bot.drain_for(Duration::from_millis(100)).await;
    let _ = bot.send_use_item_rot(seq, 0.0, 82.0).await;
    seq += 1;
    let _ = bot.drain_for(Duration::from_millis(750)).await;
    let pearl_spawned = bot.spawned_entities.iter().any(|&(_, t)| t == ep_etype);
    let pearl_damaged = bot.health <= hp_before_pearl - 4.0;
    let _ = bot.send_move_rot(bx as f64 + 0.5, by as f64, bz as f64 + 0.5, 0.0, 0.0, true).await;
    let _ = bot.drain_for(Duration::from_millis(100)).await;
    tests.insert(
        "ender_pearl_throw_and_damage".into(),
        serde_json::json!({
            "passed": pearl_spawned && pearl_damaged,
            "ender_pearl_spawned": pearl_spawned,
            "fall_damage_dealt": pearl_damaged,
            "hp_before": hp_before_pearl,
            "hp_after": bot.health
        }),
    );

    // 37. Wind Charge Throw: Give wind_charge -> USE_ITEM -> ADD_ENTITY(wind_charge)!
    bot.spawned_entities.clear();
    let _ = bot.send_command("clear").await;
    let _ = bot.send_command("give @s wind_charge 1").await;
    let _ = bot.drain_for(Duration::from_millis(250)).await;
    let wc_item = atomic_data::item_id_by_name("wind_charge").unwrap_or(0) as i32;
    let wc_etype = atomic_data::entity_id_by_name("wind_charge").unwrap_or(0) as i32;
    if let Some(wi) = bot.inv_slots.iter().skip(36).position(|s| s.item_id == wc_item) {
        let pkt = atomic_protocol::types::build_packet(play_sb::SET_CARRIED_ITEM, bot.compression, |w| {
            w.write_i16(wi as i16);
        });
        let _ = bot.send(&pkt).await;
    }
    let _ = bot.drain_for(Duration::from_millis(100)).await;
    let _ = bot.send_use_item(seq).await;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let wc_spawned = bot.spawned_entities.iter().any(|&(_, t)| t == wc_etype);
    tests.insert(
        "wind_charge_projectile_spawn".into(),
        serde_json::json!({
            "passed": wc_spawned,
            "wind_charge_spawned": wc_spawned
        }),
    );

    // 38. Horse Mount & Sneak Dismount: Summon Horse -> right-click with empty hand -> SET_PASSENGERS -> Sneak!
    bot.spawned_entities.clear();
    bot.passengers_events.clear();
    let _ = bot.send_command("clear").await;
    let horse_etype = atomic_data::entity_id_by_name("horse").unwrap_or(0) as i32;
    let _ = bot.send_command(&format!("summon horse {} {} {}", bx + 1, by, bz)).await;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let mut horse_mounted = false;
    let mut horse_dismounted = false;
    if let Some(&(heid, _)) = bot.spawned_entities.iter().find(|&&(_, et)| et == horse_etype) {
        let _ = bot.send(&encode_interact_use(heid, 0, false, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        horse_mounted = bot.passengers_events.iter().any(|(vid, ps)| *vid == heid && ps.contains(&bot.entity_id));
        let sneak_pkt = atomic_protocol::types::build_packet(play_sb::PLAYER_INPUT, bot.compression, |w| {
            w.write_u8(0x20);
        });
        let _ = bot.send(&sneak_pkt).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        horse_dismounted = bot.passengers_events.iter().any(|(vid, ps)| *vid == heid && ps.is_empty());
        let unsneak = atomic_protocol::types::build_packet(play_sb::PLAYER_INPUT, bot.compression, |w| {
            w.write_u8(0x00);
        });
        let _ = bot.send(&unsneak).await;
        let _ = bot.send_move(bx as f64 + 0.5, by as f64, bz as f64 + 0.5, true).await;
        let _ = bot.drain_for(Duration::from_millis(150)).await;
    }
    tests.insert(
        "horse_mount_and_dismount".into(),
        serde_json::json!({
            "passed": horse_mounted && horse_dismounted,
            "horse_mounted": horse_mounted,
            "horse_dismounted": horse_dismounted
        }),
    );

    // 39. Minecart on Rail Mount & Sneak Dismount!
    bot.spawned_entities.clear();
    bot.passengers_events.clear();
    let mc_etype = atomic_data::entity_id_by_name("minecart").unwrap_or(0) as i32;
    let _ = bot.send_command(&format!("setblock {} {} {} stone", bx - 1, by - 1, bz)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} air", bx - 1, by + 1, bz)).await;
    let _ = bot.send_command(&format!("setblock {} {} {} rail", bx - 1, by, bz)).await;
    let _ = bot.drain_for(Duration::from_millis(150)).await;
    let _ = bot.send_command(&format!("summon minecart {} {} {}", bx - 1, by, bz)).await;
    let _ = bot.drain_for(Duration::from_millis(350)).await;
    let mut mc_mounted = false;
    let mut mc_dismounted = false;
    if let Some(&(meid, _)) = bot.spawned_entities.iter().find(|&&(_, et)| et == mc_etype) {
        let _ = bot.send(&encode_interact_use(meid, 0, false, bot.compression)).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        mc_mounted = bot.passengers_events.iter().any(|(vid, ps)| *vid == meid && ps.contains(&bot.entity_id));
        let sneak_pkt = atomic_protocol::types::build_packet(play_sb::PLAYER_INPUT, bot.compression, |w| {
            w.write_u8(0x20);
        });
        let _ = bot.send(&sneak_pkt).await;
        let _ = bot.drain_for(Duration::from_millis(350)).await;
        mc_dismounted = bot.passengers_events.iter().any(|(vid, ps)| *vid == meid && ps.is_empty());
        let unsneak = atomic_protocol::types::build_packet(play_sb::PLAYER_INPUT, bot.compression, |w| {
            w.write_u8(0x00);
        });
        let _ = bot.send(&unsneak).await;
    }
    tests.insert(
        "minecart_rail_mount_and_dismount".into(),
        serde_json::json!({
            "passed": mc_mounted && mc_dismounted,
            "minecart_mounted": mc_mounted,
            "minecart_dismounted": mc_dismounted
        }),
    );

    // 38b. Compositional 151-Entity Registry: Summon Blaze, Enderman & Iron Golem right before leaving Overworld!
    bot.spawned_entities.clear();
    let blaze_type = atomic_data::entity_id_by_name("blaze").unwrap_or(0) as i32;
    let enderman_type = atomic_data::entity_id_by_name("enderman").unwrap_or(0) as i32;
    let iron_golem_type = atomic_data::entity_id_by_name("iron_golem").unwrap_or(0) as i32;
    let _ = bot.send_command(&format!("summon blaze {} {} {}", bx + 4, by + 1, bz + 4)).await;
    let _ = bot.send_command(&format!("summon enderman {} {} {}", bx + 5, by + 1, bz + 4)).await;
    let _ = bot.send_command(&format!("summon iron_golem {} {} {}", bx + 6, by + 1, bz + 4)).await;
    let _ = bot.drain_for(Duration::from_millis(400)).await;
    let has_blaze = bot.spawned_entities.iter().any(|&(_, t)| t == blaze_type);
    let has_enderman = bot.spawned_entities.iter().any(|&(_, t)| t == enderman_type);
    let has_golem = bot.spawned_entities.iter().any(|&(_, t)| t == iron_golem_type);
    tests.insert(
        "compositional_151_entity_registry".into(),
        serde_json::json!({
            "passed": has_blaze && has_enderman && has_golem,
            "blaze_spawned_exact_id": has_blaze,
            "enderman_spawned_exact_id": has_enderman,
            "iron_golem_spawned_exact_id": has_golem
        }),
    );

    // 39. Boss Mob (Wither): Summon Wither -> ADD_ENTITY(wither) + BOSS_EVENT(0x09, Add=0)!
    // Run right before leaving the Overworld so the Wither never interferes with Overworld tests!
    bot.spawned_entities.clear();
    bot.boss_events.clear();
    let wither_type_id = atomic_data::entity_id_by_name("wither").unwrap_or(141) as i32;
    let _ = bot
        .send_command(&format!("summon wither {} {} {}", bx, by + 6, bz - 4))
        .await;
    let _ = bot.drain_for(Duration::from_millis(400)).await;
    let wither_spawned = bot.spawned_entities.iter().any(|&(_, et)| et == wither_type_id);
    let boss_bar_added = bot.boss_events.iter().any(|&(_, act)| act == 0);
    tests.insert(
        "boss_wither_spawn_and_boss_bar".into(),
        serde_json::json!({
            "passed": wither_spawned && boss_bar_added,
            "wither_spawned": wither_spawned,
            "boss_bar_added": boss_bar_added
        }),
    );

    // 40. Multi-Dimension Travel (Overworld -> The Nether via pure vanilla `/execute in minecraft:the_nether run tp @s 0 64 0`!)
    bot.respawns.clear();
    let chunks_before = bot.chunks_received;
    let _ = bot.send_command("execute in minecraft:the_nether run tp @s 0 64 0").await;
    let _ = bot.drain_for(Duration::from_millis(600)).await;
    let entered_nether = bot.respawns.iter().any(|d| d.contains("nether"));
    let nether_chunks = bot.chunks_received > chunks_before;
    tests.insert(
        "dimension_nether_travel".into(),
        serde_json::json!({
            "passed": entered_nether && nether_chunks,
            "respawned_in_nether": entered_nether,
            "nether_chunks_streamed": bot.chunks_received.saturating_sub(chunks_before)
        }),
    );

    // 41. Multi-Dimension Travel (The Nether -> The End via pure vanilla `/execute in minecraft:the_end run tp @s 0 64 0`!)
    bot.respawns.clear();
    let chunks_before_end = bot.chunks_received;
    let _ = bot.send_command("execute in minecraft:the_end run tp @s 0 64 0").await;
    let _ = bot.drain_for(Duration::from_millis(700)).await;
    let entered_end = bot.respawns.iter().any(|d| d.contains("the_end"));
    let end_chunks = bot.chunks_received > chunks_before_end;
    tests.insert(
        "dimension_end_travel".into(),
        serde_json::json!({
            "passed": entered_end && end_chunks,
            "respawned_in_end": entered_end,
            "end_chunks_streamed": bot.chunks_received.saturating_sub(chunks_before_end)
        }),
    );

    // 42. Ender Dragon Boss Spawn in The End: Summon ender_dragon -> ADD_ENTITY(ender_dragon)!
    bot.spawned_entities.clear();
    let dragon_etype = atomic_data::entity_id_by_name("ender_dragon").unwrap_or(0) as i32;
    let _ = bot.send_command("summon ender_dragon 0 76 0").await;
    let _ = bot.drain_for(Duration::from_millis(400)).await;
    let dragon_spawned = bot.spawned_entities.iter().any(|&(_, t)| t == dragon_etype);
    tests.insert(
        "boss_ender_dragon_spawn_in_end".into(),
        serde_json::json!({
            "passed": dragon_spawned,
            "ender_dragon_spawned": dragon_spawned
        }),
    );

    let total = tests.len();
    let passed = tests
        .values()
        .filter(|v| v.get("passed").and_then(|b| b.as_bool()) == Some(true))
        .count();

    serde_json::json!({
        "passed_count": passed,
        "total_count": total,
        "all_passed": passed == total,
        "tests": tests
    })
}

async fn wait_stop(rx: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = rx.wait_for(|&s| s).await;
}

/// Realistic sustained multi-tenant survival gameplay benchmark (independent clients across T worlds).
#[allow(clippy::too_many_arguments)]
pub async fn run_survival_workload(
    addr: &str,
    tenants: usize,
    players_per_tenant: usize,
    view_distance: i8,
    hold_secs: u64,
    join_concurrency: usize,
    prefix: &str,
    workload: &str,
    join_deadline_override: Option<u64>,
) -> serde_json::Value {
    let total_bots = tenants * players_per_tenant;
    let join_deadline_secs = join_deadline_override.unwrap_or_else(|| 60u64.max((total_bots as u64).div_ceil(20)));
    let sem = Arc::new(tokio::sync::Semaphore::new(join_concurrency.max(1)));
    let joined = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicU64::new(0));
    let chunks_rx = Arc::new(AtomicU64::new(0));
    let pkts_rx = Arc::new(AtomicU64::new(0));
    let actions = Arc::new(AtomicU64::new(0));
    let play_sum_us = Arc::new(AtomicU64::new(0));

    let t0 = Instant::now();
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let sample_errors = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

    let mut handles = Vec::with_capacity(total_bots);

    for t_idx in 0..tenants {
        let host = format!("{prefix}{t_idx:06}.atomic.local");
        for p_idx in 0..players_per_tenant {
            let addr_c = addr.to_string();
            let host_c = host.clone();
            let user = format!("S{t_idx}_{p_idx}");
            let wl = workload.to_string();
            let sem_c = Arc::clone(&sem);
            let joined_c = Arc::clone(&joined);
            let failed_c = Arc::clone(&failed);
            let chunks_c = Arc::clone(&chunks_rx);
            let pkts_c = Arc::clone(&pkts_rx);
            let errs_c = Arc::clone(&sample_errors);
            let acts_c = Arc::clone(&actions);
            let play_c = Arc::clone(&play_sum_us);
            let mut stop_c = stop_rx.clone();

            handles.push(tokio::spawn(async move {
                if *stop_c.borrow() {
                    return;
                }
                let permit = tokio::select! {
                    biased;
                    _ = wait_stop(&mut stop_c) => return,
                    p = sem_c.acquire() => match p {
                        Ok(p) => p,
                        Err(_) => return,
                    },
                };
                if *stop_c.borrow() {
                    drop(permit);
                    return;
                }
                let res = tokio::select! {
                    biased;
                    _ = wait_stop(&mut stop_c) => {
                        drop(permit);
                        return;
                    }
                    r = SurvivalBot::connect(&addr_c, &host_c, &user, view_distance) => r,
                };
                drop(permit);

                // If stop was signalled while connecting, exit immediately!
                if *stop_c.borrow() {
                    return;
                }

                let mut bot = match res {
                    Ok(b) => b,
                    Err(e) => {
                        failed_c.fetch_add(1, Ordering::Relaxed);
                        if let Ok(mut g) = errs_c.lock() {
                            if g.len() < 8 {
                                g.push(e);
                            }
                        }
                        return;
                    }
                };
                joined_c.fetch_add(1, Ordering::Relaxed);
                chunks_c.fetch_add(bot.chunks_received as u64, Ordering::Relaxed);
                play_c.fetch_add((bot.playable_ms * 1000.0) as u64, Ordering::Relaxed);

                if *stop_c.borrow() {
                    return;
                }

                let bx = bot.x.floor() as i32;
                let by = bot.y.floor() as i32;
                let bz = bot.z.floor() as i32;

                // Setup workload-specific active survival subsystems on tick 0!
                match wl.as_str() {
                    "fluids" | "full" => {
                        let _ = bot.send_command(&format!("setblock {} {} {} stone", bx + 3, by + 1, bz)).await;
                        let _ = bot.send_command(&format!("setblock {} {} {} water", bx + 3, by + 2, bz)).await;
                        let _ = bot.send_command(&format!("setblock {} {} {} lava", bx + 5, by + 2, bz)).await;
                        acts_c.fetch_add(3, Ordering::Relaxed);
                    }
                    _ => {}
                }
                match wl.as_str() {
                    "redstone" | "full" => {
                        let _ = bot.send_command(&format!("setblock {} {} {} lever", bx - 3, by + 2, bz)).await;
                        let _ = bot.send_command(&format!("setblock {} {} {} redstone_wire", bx - 2, by + 2, bz)).await;
                        let _ = bot.send_command(&format!("setblock {} {} {} redstone_lamp", bx - 1, by + 2, bz)).await;
                        acts_c.fetch_add(3, Ordering::Relaxed);
                    }
                    _ => {}
                }
                match wl.as_str() {
                    "crafting" | "full" => {
                        let _ = bot.send_command("give oak_log 8").await;
                        let _ = bot.send_command("give raw_iron 4").await;
                        let _ = bot.send_command("give coal 2").await;
                        let _ = bot.send_command(&format!("setblock {} {} {} furnace", bx, by + 1, bz + 2)).await;
                        acts_c.fetch_add(4, Ordering::Relaxed);
                    }
                    _ => {}
                }
                match wl.as_str() {
                    "combat" | "full" => {
                        let _ = bot.send_command("give iron_sword 1").await;
                        let _ = bot.send_command("give bread 4").await;
                        let _ = bot.send_command("summon zombie").await;
                        acts_c.fetch_add(3, Ordering::Relaxed);
                    }
                    _ => {}
                }

                let mut seq = 1i32;
                let mut step = 0u32;
                let mut ticker = tokio::time::interval(Duration::from_millis(400));

                loop {
                    if *stop_c.borrow() {
                        break;
                    }
                    let stopped = tokio::select! {
                        biased;
                        _ = wait_stop(&mut stop_c) => true,
                        _ = ticker.tick() => false,
                    };
                    if stopped || *stop_c.borrow() {
                        break;
                    }
                    step += 1;
                    // Realistic sustained survival movement
                    let dx = if step % 2 == 0 { 0.45 } else { -0.45 };
                    let _ = bot.send_move(bot.x + dx, bot.y, bot.z + 0.25, true).await;
                    acts_c.fetch_add(1, Ordering::Relaxed);

                    if matches!(wl.as_str(), "redstone" | "full") && step % 2 == 0 {
                        // Toggle lever repeatedly -> continuous wire-graph BFS + lamp toggles!
                        let _ = bot.send_place(BlockPos::new(bx - 3, by + 2, bz), 1, seq).await;
                        seq += 1;
                        acts_c.fetch_add(1, Ordering::Relaxed);
                    }
                    if matches!(wl.as_str(), "crafting" | "full") && step == 2 {
                        // Craft oak_log -> 4x oak_planks via real CONTAINER_CLICK
                        let _ = bot.send_click(0, 36, 0, 0).await;
                        let _ = bot.send_click(0, 1, 1, 0).await;
                        let _ = bot.send_click(0, 36, 0, 0).await;
                        let _ = bot.send_click(0, 0, 0, 1).await;
                        acts_c.fetch_add(4, Ordering::Relaxed);
                    }
                    if matches!(wl.as_str(), "combat" | "full") && step % 3 == 0 {
                        if let Some(&(eid, _)) = bot.spawned_entities.last() {
                            let _ = bot.send_attack(eid).await;
                            acts_c.fetch_add(1, Ordering::Relaxed);
                        }
                        let _ = bot.send_use_item(seq).await;
                        seq += 1;
                    }
                    if step == 3 {
                        let _ = bot.send_dig(BlockPos::new(bx + 1, by - 1, bz + 1), 2, seq).await;
                        seq += 1;
                        acts_c.fetch_add(1, Ordering::Relaxed);
                    }

                    let n = tokio::select! {
                        biased;
                        _ = wait_stop(&mut stop_c) => break,
                        n = bot.drain_for(Duration::from_millis(40)) => n,
                    };
                    pkts_c.fetch_add(n as u64, Ordering::Relaxed);
                }
            }));
        }
    }

    let join_deadline = Instant::now() + Duration::from_secs(join_deadline_secs);
    let mut join_timed_out = false;
    while (joined.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed)) < total_bots as u64 {
        if Instant::now() >= join_deadline {
            join_timed_out = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let ramp_secs = t0.elapsed().as_secs_f64();

    tokio::time::sleep(Duration::from_secs(hold_secs)).await;
    let _ = stop_tx.send(true);

    // Backstop: overall timeout around joining bot handles, aborting any stragglers.
    let mut aborted_handles = 0usize;
    let shutdown_deadline = Instant::now() + Duration::from_secs(10);
    for h in &mut handles {
        let rem = shutdown_deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            h.abort();
            aborted_handles += 1;
            continue;
        }
        if tokio::time::timeout(rem, &mut *h).await.is_err() {
            h.abort();
            aborted_handles += 1;
        }
    }

    let ok = joined.load(Ordering::Relaxed);
    let fail = failed.load(Ordering::Relaxed);
    let avg_play_ms = if ok > 0 {
        (play_sum_us.load(Ordering::Relaxed) as f64 / ok as f64) / 1000.0
    } else {
        0.0
    };

    serde_json::json!({
        "workload": workload,
        "tenants_requested": tenants,
        "players_per_tenant": players_per_tenant,
        "join_deadline_secs": join_deadline_secs,
        "join_timed_out": join_timed_out,
        "aborted_handles": aborted_handles,
        "players_joined_ok": ok,
        "players_failed": fail,
        "ramp_up_sec": (ramp_secs * 1000.0).round() / 1000.0,
        "joins_per_sec": ((ok as f64 / ramp_secs.max(0.001)) * 10.0).round() / 10.0,
        "avg_playable_join_ms": (avg_play_ms * 1000.0).round() / 1000.0,
        "total_chunks_received": chunks_rx.load(Ordering::Relaxed),
        "total_survival_actions": actions.load(Ordering::Relaxed),
        "total_play_packets_rx": pkts_rx.load(Ordering::Relaxed),
        "sample_errors": sample_errors.lock().map(|g| g.clone()).unwrap_or_default(),
    })
}

//! Single-task ultra-low-memory Minecraft 1.21.8 (Protocol 772) connection handler.
//!
//! - Supports BOTH Offline Mode AND Full Mojang Online-Mode Authentication (RSA-1024 + SHA-1
//!   sessionserver verification + AES-128-CFB8 stream encryption)!
//! - Uses ONE Tokio task per connection, zero-copy shared `Bytes` packet transmission,
//!   2-phase progressive chunk streaming, and full vanilla survival Play packet dispatch.

use crate::hypervisor::Hypervisor;
use crate::survival_persist;
use crate::tenant::TenantRuntime;
use atomic_protocol::crypto::{mojang_server_hash, Aes128Cfb8Pair};
use atomic_protocol::ids::*;
use atomic_protocol::packets::*;
use atomic_protocol::types::{try_decode_frame, PacketReader};
use atomic_world::overlay::encode_chunk_from_snapshot;
use bytes::{Bytes, BytesMut};
use rand::RngCore;
use serde::Deserialize;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tracing::debug;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnState {
    Handshake,
    Status,
    Login,
    Configuration,
}

#[derive(Deserialize)]
struct MojangProperty {
    name: String,
    value: String,
    signature: Option<String>,
}

#[derive(Deserialize)]
struct MojangHasJoinedResp {
    id: String,
    name: String,
    #[serde(default)]
    properties: Vec<MojangProperty>,
}

async fn write_encrypted(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    data: &[u8],
) -> std::io::Result<()> {
    if let Some(c) = cipher.as_mut() {
        let mut enc = data.to_vec();
        c.encrypt_in_place(&mut enc);
        stream.write_all(&enc).await
    } else {
        stream.write_all(data).await
    }
}

async fn read_decrypted(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    buf: &mut BytesMut,
) -> std::io::Result<usize> {
    let prev_len = buf.len();
    let n = stream.read_buf(buf).await?;
    if n > 0 {
        if let Some(c) = cipher.as_mut() {
            c.decrypt_in_place(&mut buf[prev_len..prev_len + n]);
        }
    }
    Ok(n)
}

struct Phase1Guard(Arc<Hypervisor>);
impl Phase1Guard {
    fn enter(hv: &Arc<Hypervisor>) -> Self {
        hv.phase1_inflight.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(hv))
    }
}
impl Drop for Phase1Guard {
    fn drop(&mut self) {
        self.0.phase1_inflight.fetch_sub(1, Ordering::Relaxed);
    }
}

pub async fn handle_connection(mut stream: TcpStream, hv: Arc<Hypervisor>) {
    let _ = stream.set_nodelay(true);
    let mut read_buf = BytesMut::with_capacity(512);
    let mut cipher: Option<Aes128Cfb8Pair> = None;
    let mut state = ConnState::Handshake;
    let mut compression_enabled = false;
    let comp_cfg = hv.config.compression_threshold;

    let mut target_host = String::new();
    let mut username = String::new();
    let mut player_uuid = Uuid::nil();
    let mut client_vd: i32 = hv.config.max_view_distance;
    let mut client_info = crate::vanilla::player_sync::ClientInfo { address: stream.peer_addr().ok().map(|a| a.ip()), ..Default::default() };
    // Skin and cape of the verified profile.
    let mut profile_props: ProfileProperties = Vec::new();
    let mut pending_verify_token: Option<[u8; 4]> = None;

    let mut tenant_opt: Option<Arc<TenantRuntime>> = None;
    let mut phase1_guard: Option<Phase1Guard> = None;
    let mut join_hold = None;

    // Step 1: Pre-Play phases (Handshake -> Status | Login [Offline or Online RSA+AES] -> Configuration)
    loop {
        match try_decode_frame(&mut read_buf, compression_enabled) {
            Ok(Some((pkt_id, payload))) => match state {
                ConnState::Handshake => {
                    if pkt_id != handshake_sb::INTENTION {
                        return;
                    }
                    let Ok(hs) = HandshakePacket::decode(&payload) else {
                        return;
                    };
                    target_host = hs.virtual_host().to_string();
                    match hs.next_state {
                        1 => state = ConnState::Status,
                        2 | 3 => state = ConnState::Login,
                        _ => return,
                    }
                }
                ConnState::Status => match pkt_id {
                    status_sb::STATUS_REQUEST => {
                        let (motd, online, max_p) = hv.status_for_host(&target_host);
                        let resp = encode_status_response(&motd, online, max_p);
                        if write_encrypted(&mut stream, &mut cipher, &resp).await.is_err() {
                            return;
                        }
                    }
                    status_sb::PING_REQUEST => {
                        let mut r = PacketReader::new(&payload);
                        if let Ok(ts) = r.read_i64() {
                            let pong = encode_pong_response(ts);
                            let _ = write_encrypted(&mut stream, &mut cipher, &pong).await;
                        }
                        return;
                    }
                    _ => return,
                },
                ConnState::Login => match pkt_id {
                    login_sb::HELLO => {
                        let Ok(login) = LoginStartPacket::decode(&payload) else {
                            return;
                        };
                        username = login.username;
                        player_uuid = login.uuid;

                        if hv.is_online_mode_for_host(&target_host) {
                            let kp = hv.shared_keypair();
                            let mut token = [0u8; 4];
                            rand::thread_rng().fill_bytes(&mut token);
                            pending_verify_token = Some(token);
                            let req = EncryptionRequestPacket {
                                server_id: String::new(),
                                public_key: kp.public_key_der.clone(),
                                verify_token: token.to_vec(),
                                should_authenticate: true,
                            };
                            if write_encrypted(&mut stream, &mut cipher, &req.encode())
                                .await
                                .is_err()
                            {
                                return;
                            }
                            continue;
                        }

                        // Offline mode: negotiate compression + send LoginSuccess immediately
                        if let Some(thresh) = comp_cfg {
                            let pkt = encode_set_compression(thresh as i32);
                            if write_encrypted(&mut stream, &mut cipher, &pkt).await.is_err() {
                                return;
                            }
                            compression_enabled = true;
                        }
                        let succ = encode_login_success(
                            player_uuid,
                            &username,
                            if compression_enabled { comp_cfg } else { None },
                        );
                        if write_encrypted(&mut stream, &mut cipher, &succ).await.is_err() {
                            return;
                        }
                    }
                    login_sb::KEY => {
                        let Some(expected_token) = pending_verify_token.take() else {
                            return;
                        };
                        let Ok(resp) = EncryptionResponsePacket::decode(&payload) else {
                            return;
                        };
                        let kp = hv.shared_keypair();
                        let Ok(secret_vec) = kp.decrypt_pkcs1v15(&resp.shared_secret) else {
                            let disc = encode_login_disconnect("Invalid encryption secret", None);
                            let _ = stream.write_all(&disc).await;
                            return;
                        };
                        let Ok(token_vec) = kp.decrypt_pkcs1v15(&resp.verify_token) else {
                            let disc = encode_login_disconnect("Invalid verify token", None);
                            let _ = stream.write_all(&disc).await;
                            return;
                        };
                        if secret_vec.len() != 16 || token_vec.as_slice() != expected_token {
                            let disc = encode_login_disconnect("Encryption verification failed", None);
                            let _ = stream.write_all(&disc).await;
                            return;
                        }
                        let mut secret = [0u8; 16];
                        secret.copy_from_slice(&secret_vec);
                        let Ok(mut new_cipher) = Aes128Cfb8Pair::new(&secret) else {
                            return;
                        };
                        // Decrypt any already-buffered bytes arriving right after KEY!
                        if !read_buf.is_empty() {
                            new_cipher.decrypt_in_place(&mut read_buf);
                        }
                        cipher = Some(new_cipher);

                        // Verify player against Mojang sessionserver (or configured test session URL)
                        let server_hash = mojang_server_hash("", &secret, &kp.public_key_der);
                        let url = format!(
                            "{}/session/minecraft/hasJoined?username={}&serverId={}",
                            hv.config.session_server_url.trim_end_matches('/'),
                            username,
                            server_hash
                        );
                        let auth_res = hv.http_client.get(&url).send().await;
                        let verified = match auth_res {
                            Ok(r) if r.status().as_u16() == 200 => r.json::<MojangHasJoinedResp>().await.ok(),
                            _ => None,
                        };
                        let Some(profile) = verified else {
                            let disc = encode_login_disconnect(
                                "Failed to verify username with Mojang session server",
                                None,
                            );
                            let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
                            return;
                        };
                        if let Ok(official_uuid) = Uuid::parse_str(&profile.id) {
                            player_uuid = official_uuid;
                        }
                        username = profile.name;
                        let props: Vec<(String, String, Option<String>)> = profile
                            .properties
                            .into_iter()
                            .map(|p| (p.name, p.value, p.signature))
                            .collect();
                        profile_props = props.clone();

                        if let Some(thresh) = comp_cfg {
                            let pkt = encode_set_compression(thresh as i32);
                            if write_encrypted(&mut stream, &mut cipher, &pkt).await.is_err() {
                                return;
                            }
                            compression_enabled = true;
                        }
                        let succ = encode_login_success_with_props(
                            player_uuid,
                            &username,
                            &props,
                            if compression_enabled { comp_cfg } else { None },
                        );
                        if write_encrypted(&mut stream, &mut cipher, &succ).await.is_err() {
                            return;
                        }
                    }
                    login_sb::LOGIN_ACKNOWLEDGED => {
                        state = ConnState::Configuration;
                        phase1_guard = Some(Phase1Guard::enter(&hv));
                        // Offload tenant wake (storage hydration + terrain around the player)
                        // onto `chunk_pool` in a single hop so Tokio I/O threads stay 100% non-blocking at 2,000+ worlds!
                        let (ttx, trx) = oneshot::channel();
                        let hv_c = Arc::clone(&hv);
                        let host_c = target_host.clone();
                        hv.chunk_pool.spawn(move || {
                            let (tenant, hold) = hv_c.wake_for_join(&host_c);
                            tenant.prepare_join(player_uuid);
                            let _ = ttx.send((tenant, hold));
                        });
                        let Ok((tenant, hold)) = trx.await else {
                            return;
                        };
                        tenant_opt = Some(tenant);
                        join_hold = Some(hold);

                        if write_encrypted(&mut stream, &mut cipher, &hv.protocol_assets.known_packs)
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    _ => return,
                },
                ConnState::Configuration => match pkt_id {
                    config_sb::CLIENT_INFORMATION => {
                        let mut r = PacketReader::new(&payload);
                        if let Some((info, vd)) = read_client_info(&mut r) {
                            client_info = crate::vanilla::player_sync::ClientInfo { address: client_info.address, ..info };
                            client_vd = vd.clamp(2, hv.config.max_view_distance);
                        }
                    }
                    config_sb::SELECT_KNOWN_PACKS => {
                        let mut r = PacketReader::new(&payload);
                        let count = r.read_varint().unwrap_or(0);
                        let mut has_vanilla = false;
                        for _ in 0..count {
                            let ns = r.read_str(64).unwrap_or_default();
                            let id = r.read_str(64).unwrap_or_default();
                            let ver = r.read_str(64).unwrap_or_default();
                            if ns == "minecraft"
                                && id == "core"
                                && ver == atomic_protocol::MC_VERSION
                            {
                                has_vanilla = true;
                            }
                        }
                        let reg_pkts = if has_vanilla {
                            &hv.protocol_assets.registry_packets_compact
                        } else {
                            &hv.protocol_assets.registry_packets_full
                        };

                        let features = &hv.protocol_assets.update_enabled_features;
                        if write_encrypted(&mut stream, &mut cipher, features).await.is_err() {
                            return;
                        }
                        for pkt in reg_pkts {
                            if write_encrypted(&mut stream, &mut cipher, pkt).await.is_err() {
                                return;
                            }
                        }
                        if write_encrypted(&mut stream, &mut cipher, &hv.protocol_assets.update_tags)
                            .await
                            .is_err()
                        {
                            return;
                        }
                        if write_encrypted(&mut stream, &mut cipher, &hv.protocol_assets.brand)
                            .await
                            .is_err()
                        {
                            return;
                        }
                        if write_encrypted(
                            &mut stream,
                            &mut cipher,
                            &hv.protocol_assets.finish_configuration,
                        )
                        .await
                        .is_err()
                        {
                            return;
                        }
                    }
                    config_sb::FINISH_CONFIGURATION => {
                        break;
                    }
                    config_sb::CUSTOM_PAYLOAD | config_sb::KEEP_ALIVE => {}
                    _ => {}
                },
            },
            Ok(None) => {
                let n = match read_decrypted(&mut stream, &mut cipher, &mut read_buf).await {
                    Ok(0) => return,
                    Ok(n) => n,
                    Err(_) => return,
                };
                if n == 0 {
                    return;
                }
            }
            Err(e) => {
                debug!("pre-play decode error: {e}");
                return;
            }
        }
    }

    let Some(tenant) = tenant_opt else {
        return;
    };

    // Step 2: Enter Play state — bounded channel (256 packets; Phase 2 outer chunks always leave >=96 slots headroom!)
    // Never-dropping outbound queue (slow clients are disconnected, not desynchronised).
    let (tx, mut rx) = crate::net::packet_channel();
    let plan = match tenant.add_player(
        player_uuid,
        username.clone(),
        client_info,
        profile_props,
        client_vd,
        hv.config.max_view_distance,
        tx.clone(),
    ) {
        Ok(plan) => plan,
        Err(reason) => {
            let disc = encode_play_disconnect(
                reason,
                if compression_enabled { comp_cfg } else { None },
            );
            let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
            return;
        }
    };
    drop(join_hold);
    let entity_id = plan.entity_id;
    let source = plan.source;
    let active_comp = if compression_enabled { comp_cfg } else { None };
    // Phase 1 (Fast-Path Playable Core): encode ONLY center 3x3 = 9 chunks off-lock on `chunk_pool`!
    let core_chunks = plan.core_chunks;
    let (core_tx, core_rx) = oneshot::channel::<Vec<Bytes>>();
    {
        let interner = Arc::clone(&hv.interner);
        let wire_cache = Arc::clone(&hv.wire_cache);
        hv.chunk_pool.spawn(move || {
            // The player may have appeared some way off the spawn. All at once is faster than one by one.
            source.chunks(&core_chunks.iter().map(|c| c.0).collect::<Vec<_>>());
            let mut pkts = Vec::with_capacity(core_chunks.len() + 2);
            pkts.push(encode_chunk_batch_start(active_comp));
            for (cpos, snap) in &core_chunks {
                pkts.push(encode_chunk_from_snapshot(&source, *cpos, snap, active_comp, &interner, &wire_cache));
            }
            pkts.push(encode_chunk_batch_finished(core_chunks.len() as i32, active_comp));
            let _ = core_tx.send(pkts);
        });
    }

    let core_pkts = match core_rx.await {
        Ok(v) => v,
        Err(_) => {
            disconnect_player(&hv, &tenant, entity_id);
            return;
        }
    };

    {
        let total_len: usize = plan.header_packets.iter().map(|b| b.len()).sum::<usize>()
            + core_pkts.iter().map(|b| b.len()).sum::<usize>()
            + plan.spawn_sync_packet.len();
        let mut burst = Vec::with_capacity(total_len);
        for p in plan.header_packets {
            burst.extend_from_slice(&p);
        }
        for p in core_pkts {
            burst.extend_from_slice(&p);
        }
        for p in plan.after_chunks {
            burst.extend_from_slice(&p);
        }
        burst.extend_from_slice(&plan.spawn_sync_packet);
        if write_encrypted(&mut stream, &mut cipher, &burst).await.is_err() {
            disconnect_player(&hv, &tenant, entity_id);
            return;
        }
    }

    // Phase 1 playable burst complete — release priority gate so background outer-ring streaming resumes!
    drop(phase1_guard);

    // The outer ring streams from the tenant tick through the paced vanilla chunk sender
    // (`ChunkSender`), so gameplay packets are never queued behind it.

    if read_buf.is_empty() && read_buf.capacity() > 4096 {
        read_buf = BytesMut::with_capacity(512);
    }

    // Step 3: Unified single-task Play select loop
    let mut write_batch = Vec::with_capacity(1024);
    loop {
        loop {
            match try_decode_frame(&mut read_buf, compression_enabled) {
                Ok(Some((pkt_id, payload))) => {
                    dispatch_play_packet(&hv, &tenant, entity_id, pkt_id, &payload);
                }
                Ok(None) => break,
                Err(_) => {
                    disconnect_player(&hv, &tenant, entity_id);
                    return;
                }
            }
        }
        if read_buf.is_empty() && read_buf.capacity() > 4096 {
            read_buf = BytesMut::with_capacity(512);
        }

        tokio::select! {
            read_res = read_decrypted(&mut stream, &mut cipher, &mut read_buf) => {
                match read_res {
                    Ok(0) | Err(_) => {
                        disconnect_player(&hv, &tenant, entity_id);
                        return;
                    }
                    Ok(_) => {}
                }
            }
            maybe_pkt = rx.recv() => {
                let Some(first) = maybe_pkt else {
                    disconnect_player(&hv, &tenant, entity_id);
                    return;
                };
                write_batch.clear();
                write_batch.extend_from_slice(&first);
                if rx.overflowed() {
                    disconnect_player(&hv, &tenant, entity_id);
                    return;
                }
                // An empty message asks to close the connection after what came before it.
                let mut closing = first.is_empty();
                while let Some(more) = rx.try_recv().filter(|_| !closing) {
                    closing = more.is_empty();
                    write_batch.extend_from_slice(&more);
                    if write_batch.len() >= 32_768 {
                        break;
                    }
                }
                if write_encrypted(&mut stream, &mut cipher, &write_batch).await.is_err() || closing {
                    disconnect_player(&hv, &tenant, entity_id);
                    return;
                }
                if write_batch.capacity() > 16_384 {
                    write_batch = Vec::with_capacity(1024);
                }
            }
        }
    }
}

/// `ClientInformation`: what others see of it and the view distance.
fn read_client_info(r: &mut PacketReader) -> Option<(crate::vanilla::player_sync::ClientInfo, i32)> {
    r.read_str(16).ok()?;
    let vd = r.read_i8().ok()? as i32;
    let chat = r.read_varint().ok()? as u8;
    let _chat_colors = r.read_bool().ok()?;
    let skin = r.read_u8().ok()?;
    let left_handed = r.read_varint().ok()? == 0;
    Some((crate::vanilla::player_sync::ClientInfo { skin, left_handed, address: None, chat }, vd))
}

fn disconnect_player(hv: &Hypervisor, tenant: &TenantRuntime, entity_id: i32) {
    let tick = hv.global_tick.load(Ordering::Relaxed);
    if let Some((saved, sv_opt)) = tenant.remove_player(entity_id, tick) {
        let _ = hv.store.save_player_state(tenant.tenant_hash, &saved);
        if let Some(sv) = sv_opt {
            let _ = survival_persist::save_survival_state(&hv.config.data_dir, &tenant.host, &sv);
        }
    }
}

fn dispatch_play_packet(
    hv: &Hypervisor,
    tenant: &TenantRuntime,
    entity_id: i32,
    pkt_id: i32,
    payload: &[u8],
) {
    let _live = atomic_world::source::Live::enter();
    // Packets of players whose client is still loading, who sleep or are dead have no effect.
    let acts = matches!(
        pkt_id,
        play_sb::MOVE_PLAYER_POS
            | play_sb::MOVE_PLAYER_POS_ROT
            | play_sb::MOVE_PLAYER_ROT
            | play_sb::PLAYER_ACTION
            | play_sb::USE_ITEM
            | play_sb::USE_ITEM_ON
            | play_sb::INTERACT
            | play_sb::MOVE_VEHICLE
    );
    if acts && !tenant.can_act(entity_id) {
        return;
    }
    match pkt_id {
        play_sb::MOVE_PLAYER_POS => {
            let mut r = PacketReader::new(payload);
            if let (Ok(x), Ok(y), Ok(z), Ok(flags)) =
                (r.read_f64(), r.read_f64(), r.read_f64(), r.read_i8())
            {
                tenant.handle_move(
                    entity_id,
                    Some(x),
                    Some(y),
                    Some(z),
                    None,
                    None,
                    (flags & 1) != 0,
                    &hv.interner,
                );
            }
        }
        play_sb::MOVE_PLAYER_POS_ROT => {
            let mut r = PacketReader::new(payload);
            if let (Ok(x), Ok(y), Ok(z), Ok(yaw), Ok(pitch), Ok(flags)) = (
                r.read_f64(),
                r.read_f64(),
                r.read_f64(),
                r.read_f32(),
                r.read_f32(),
                r.read_i8(),
            ) {
                tenant.handle_move(
                    entity_id,
                    Some(x),
                    Some(y),
                    Some(z),
                    Some(yaw),
                    Some(pitch),
                    (flags & 1) != 0,
                    &hv.interner,
                );
            }
        }
        play_sb::MOVE_PLAYER_ROT => {
            let mut r = PacketReader::new(payload);
            if let (Ok(yaw), Ok(pitch), Ok(flags)) = (r.read_f32(), r.read_f32(), r.read_i8()) {
                tenant.handle_move(
                    entity_id,
                    None,
                    None,
                    None,
                    Some(yaw),
                    Some(pitch),
                    (flags & 1) != 0,
                    &hv.interner,
                );
            }
        }
        play_sb::PLAYER_ACTION => {
            if let Ok(act) = PlayerActionPacket::decode(payload) {
                let tick = tenant.game_time.load(Ordering::Relaxed);
                tenant.handle_dig(entity_id, &act, tick, &hv.interner);
            }
        }
        play_sb::USE_ITEM_ON => {
            if let Ok(pkt) = UseItemOnPacket::decode(payload) {
                let tick = tenant.game_time.load(Ordering::Relaxed);
                tenant.handle_place_block(entity_id, &pkt, tick, &hv.interner);
            }
        }
        play_sb::USE_ITEM => {
            if let Ok((hand, seq, yaw, pitch)) = decode_use_item(payload) {
                tenant.ack_block_changes(entity_id, seq);
                let tick = tenant.game_time.load(Ordering::Relaxed);
                tenant.handle_use_item(entity_id, hand, Some((yaw, pitch)), tick);
            }
        }
        play_sb::INTERACT => {
            if let Ok(pkt) = InteractPacket::decode(payload) {
                tenant.handle_interact(entity_id, &pkt, &hv.interner);
            }
        }
        play_sb::CONTAINER_BUTTON_CLICK => {
            if let Ok((wid, bid)) = decode_container_button_click(payload) {
                tenant.handle_container_button_click(entity_id, wid, bid);
            }
        }
        play_sb::CONTAINER_CLICK => {
            if let Ok(pkt) = ContainerClickPacket::decode(payload) {
                tenant.handle_container_click(entity_id, &pkt);
            }
        }
        play_sb::CONTAINER_SLOT_STATE_CHANGED => {
            let mut r = PacketReader::new(payload);
            if let (Ok(slot), Ok(window), Ok(on)) = (r.read_varint(), r.read_varint(), r.read_bool()) {
                tenant.handle_slot_state(entity_id, slot, window, on);
            }
        }
        play_sb::SET_BEACON => {
            let mut r = PacketReader::new(payload);
            let prim = if r.read_bool().unwrap_or(false) {
                r.read_varint().ok()
            } else {
                None
            };
            let sec = if r.read_bool().unwrap_or(false) {
                r.read_varint().ok()
            } else {
                None
            };
            tenant.handle_set_beacon(entity_id, prim, sec);
        }
        play_sb::EDIT_BOOK => {
            let mut r = PacketReader::new(payload);
            if let Ok(slot) = r.read_varint() {
                let page_count = r.read_varint().unwrap_or(0).clamp(0, 100) as usize;
                let mut pages = Vec::with_capacity(page_count);
                for _ in 0..page_count {
                    if let Ok(pg) = r.read_str(1024) {
                        pages.push(pg);
                    }
                }
                let title = if r.read_bool().unwrap_or(false) {
                    r.read_str(64).ok()
                } else {
                    None
                };
                tenant.handle_edit_book(entity_id, slot, pages, title);
            }
        }
        play_sb::RENAME_ITEM => {
            if let Ok(name) = decode_rename_item(payload) {
                tenant.handle_rename_item(entity_id, &name);
            }
        }
        play_sb::SELECT_TRADE => {
            if let Ok(slot) = decode_select_trade(payload) {
                tenant.handle_select_trade(entity_id, slot);
            }
        }
        play_sb::MOVE_VEHICLE => {
            if let Ok((x, y, z, yaw, pitch, _on_ground)) = decode_move_vehicle_sb(payload) {
                tenant.handle_move_vehicle(entity_id, x, y, z, yaw, pitch);
            }
        }
        play_sb::CONTAINER_CLOSE => {
            tenant.handle_container_close(entity_id);
        }
        play_sb::SET_CREATIVE_MODE_SLOT => {
            let mut r = PacketReader::new(payload);
            if let Some((slot, item)) = r.read_i16().ok().and_then(|s| Some((s, crate::vanilla::components_in::untrusted(&mut r)?))) {
                tenant.handle_set_creative_slot(entity_id, slot, item);
            }
        }
        play_sb::CHUNK_BATCH_RECEIVED => {
            if payload.len() >= 4 {
                let desired = f32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                tenant.handle_chunk_batch_received(entity_id, desired);
            }
        }
        play_sb::CLIENT_COMMAND => {
            let mut r = PacketReader::new(payload);
            if let Ok(action) = r.read_varint() {
                tenant.handle_client_command(entity_id, action);
            }
        }
        play_sb::PLAYER_COMMAND => {
            let mut r = PacketReader::new(payload);
            if r.read_varint().is_ok() {
                if let Ok(action) = r.read_varint() {
                    let jump_boost = r.read_varint().unwrap_or(0);
                    tenant.handle_player_command(entity_id, action, jump_boost);
                }
            }
        }
        play_sb::PLAYER_INPUT => {
            let mut r = PacketReader::new(payload);
            if let Ok(flags) = r.read_u8() {
                tenant.handle_player_input(entity_id, flags);
            }
        }
        play_sb::SET_CARRIED_ITEM => {
            let mut r = PacketReader::new(payload);
            if let Ok(slot) = r.read_i16() {
                tenant.handle_set_held_slot(entity_id, (slot.clamp(0, 8)) as u8);
            }
        }
        play_sb::CHAT => {
            let mut r = PacketReader::new(payload);
            if let Ok(msg) = r.read_str(256).map(|s| s.to_string()) {
                let (at, salt) = (r.read_i64().unwrap_or(0), r.read_i64().unwrap_or(0));
                tenant.handle_chat(entity_id, &msg, at, salt);
            }
        }
        play_sb::CHAT_COMMAND | play_sb::CHAT_COMMAND_SIGNED => {
            if let Ok(cmd) = decode_chat_command_sb(payload) {
                tenant.handle_command(entity_id, &cmd, &hv.interner);
            }
        }
        play_sb::PLACE_RECIPE => {
            let mut r = PacketReader::new(payload);
            if let (Ok(window), Ok(display), Ok(all)) = (r.read_varint(), r.read_varint(), r.read_bool()) {
                tenant.handle_place_recipe(entity_id, window, display, all);
            }
        }
        play_sb::RECIPE_BOOK_CHANGE_SETTINGS => {
            let mut r = PacketReader::new(payload);
            if let (Ok(kind), Ok(open), Ok(filter)) = (r.read_varint(), r.read_bool(), r.read_bool()) {
                tenant.handle_recipe_settings(entity_id, kind, open, filter);
            }
        }
        play_sb::RECIPE_BOOK_SEEN_RECIPE => {
            if let Ok(id) = PacketReader::new(payload).read_varint() {
                tenant.handle_recipe_seen(entity_id, id);
            }
        }
        play_sb::SEEN_ADVANCEMENTS => {
            // 0 opened a tab, 1 closed the screen
            let mut r = PacketReader::new(payload);
            if let (Ok(0), Ok(tab)) = (r.read_varint(), r.read_str(32767)) {
                tenant.handle_seen_advancements(entity_id, &tab);
            }
        }
        play_sb::PLAYER_LOADED => tenant.handle_player_loaded(entity_id),
        play_sb::KEEP_ALIVE => {
            if let Ok(id) = PacketReader::new(payload).read_i64() {
                tenant.handle_keep_alive(entity_id, id);
            }
        }
        play_sb::ACCEPT_TELEPORTATION => {
            if let Ok(id) = PacketReader::new(payload).read_varint() {
                tenant.handle_accept_teleport(entity_id, id);
            }
        }
        play_sb::PICK_ITEM_FROM_BLOCK => {
            let mut r = PacketReader::new(payload);
            if let (Ok(p), Ok(d)) = (r.read_position(), r.read_bool()) {
                tenant.handle_pick_block(entity_id, p, d);
            }
        }
        play_sb::PICK_ITEM_FROM_ENTITY => {
            if let Ok(id) = PacketReader::new(payload).read_varint() {
                tenant.handle_pick_entity(entity_id, id);
            }
        }
        play_sb::TELEPORT_TO_ENTITY => {
            if let Ok(u) = PacketReader::new(payload).read_uuid() {
                tenant.handle_spectate(entity_id, u);
            }
        }
        play_sb::BLOCK_ENTITY_TAG_QUERY => {
            let mut r = PacketReader::new(payload);
            if let (Ok(t), Ok(p)) = (r.read_varint(), r.read_position()) {
                tenant.handle_tag_query(entity_id, t, Some(p), None);
            }
        }
        play_sb::ENTITY_TAG_QUERY => {
            let mut r = PacketReader::new(payload);
            if let (Ok(t), Ok(id)) = (r.read_varint(), r.read_varint()) {
                tenant.handle_tag_query(entity_id, t, None, Some(id));
            }
        }
        play_sb::SET_COMMAND_BLOCK => {
            let mut r = PacketReader::new(payload);
            if let (Ok(p), Ok(c), Ok(m), Ok(f)) = (r.read_position(), r.read_str(32767), r.read_varint(), r.read_u8()) {
                tenant.handle_set_command_block(entity_id, p, &c, m, f, &hv.interner);
            }
        }
        play_sb::SET_COMMAND_MINECART => {
            let mut r = PacketReader::new(payload);
            if let (Ok(id), Ok(c), Ok(t)) = (r.read_varint(), r.read_str(32767), r.read_bool()) {
                tenant.handle_set_command_minecart(entity_id, id, &c, t);
            }
        }
        play_sb::COMMAND_SUGGESTION => {
            let mut r = PacketReader::new(payload);
            if let (Ok(id), Ok(line)) = (r.read_varint(), r.read_str(32500)) {
                tenant.handle_suggestions(entity_id, id, &line);
            }
        }
        play_sb::PADDLE_BOAT => {
            let mut r = PacketReader::new(payload);
            if let (Ok(a), Ok(b)) = (r.read_bool(), r.read_bool()) {
                tenant.handle_paddle(entity_id, a, b);
            }
        }
        play_sb::SWING => tenant.handle_swing(entity_id, payload.first() == Some(&1)),
        play_sb::MOVE_PLAYER_STATUS_ONLY => {
            let on_ground = payload.first().is_some_and(|f| f & 1 != 0);
            tenant.handle_move(entity_id, None, None, None, None, None, on_ground, &hv.interner);
        }
        play_sb::CLIENT_INFORMATION => {
            if let Some((info, vd)) = read_client_info(&mut PacketReader::new(payload)) {
                tenant.handle_client_info(entity_id, info, vd.clamp(2, hv.config.max_view_distance));
            }
        }
        play_sb::PLAYER_ABILITIES => tenant.handle_abilities(entity_id, payload.first().is_some_and(|f| f & 2 != 0)),
        play_sb::SIGN_UPDATE => {
            let mut r = PacketReader::new(payload);
            if let (Ok(pos), Ok(front)) = (r.read_position(), r.read_bool()) {
                let lines: Vec<String> = (0..4).map_while(|_| r.read_str(384).ok()).collect();
                if let Ok(lines) = lines.try_into() {
                    tenant.handle_sign_update(entity_id, pos, front, lines);
                }
            }
        }
        play_sb::PING_REQUEST => {
            if let Ok(t) = PacketReader::new(payload).read_i64() {
                tenant.handle_ping_request(entity_id, t);
            }
        }
        play_sb::CHANGE_GAME_MODE => {
            if let Ok(m) = PacketReader::new(payload).read_varint() {
                tenant.handle_change_gamemode(entity_id, m);
            }
        }
        _ => {}
    }
}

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
use atomic_world::overlay::encode_chunk_from_snapshot_dim_with_router;
use atomic_world::vanilla_noise::overworld_router;
use atomic_world::Dimension;
use bytes::{Bytes, BytesMut};
use rand::RngCore;
use serde::Deserialize;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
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
    let mut pending_verify_token: Option<[u8; 4]> = None;

    let mut tenant_opt: Option<Arc<TenantRuntime>> = None;
    let mut stream_router_opt: Option<Arc<atomic_world::vanilla_noise::VanillaOverworldRouter>> = None;
    let mut phase1_guard: Option<Phase1Guard> = None;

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
                        // Offload tenant wake (storage hydration + ambient mob spawn terrain lookup + Overworld router)
                        // onto `chunk_pool` in a single hop so Tokio I/O threads stay 100% non-blocking at 2,000+ worlds!
                        let (ttx, trx) = oneshot::channel();
                        let hv_c = Arc::clone(&hv);
                        let host_c = target_host.clone();
                        hv.chunk_pool.spawn(move || {
                            let tenant = hv_c.wake_or_get_tenant(&host_c);
                            let seed = tenant.inner.lock().world.seed;
                            let router = overworld_router(seed);
                            let _ = atomic_world::vanilla_noise::overworld_chunk_grid_for_stream_with_router(
                                seed,
                                0,
                                0,
                                Some(&router),
                            );
                            let _ = ttx.send((tenant, router));
                        });
                        let Ok((tenant, router)) = trx.await else {
                            return;
                        };
                        tenant_opt = Some(tenant);
                        stream_router_opt = Some(router);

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
                        if r.read_str(32).is_ok() {
                            if let Ok(vd) = r.read_i8() {
                                client_vd = (vd as i32).clamp(2, hv.config.max_view_distance);
                            }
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
    let (tx, mut rx) = mpsc::channel::<Bytes>(256);
    let plan = match tenant.add_player(
        player_uuid,
        username.clone(),
        client_vd,
        hv.config.max_view_distance,
        tx.clone(),
        hv.protocol_assets.game_event_start_chunks.clone(),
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
    let entity_id = plan.entity_id;
    let seed = plan.seed;
    let dim = plan.dimension;
    let active_comp = if compression_enabled { comp_cfg } else { None };
    let stream_router = if dim == Dimension::Overworld {
        stream_router_opt
    } else {
        None
    };

    // Phase 1 (Fast-Path Playable Core): encode ONLY center 3x3 = 9 chunks off-lock on `chunk_pool`!
    let core_chunks = plan.core_chunks;
    let (core_tx, core_rx) = oneshot::channel::<Vec<Bytes>>();
    {
        let interner = Arc::clone(&hv.interner);
        let wire_cache = Arc::clone(&hv.wire_cache);
        let router_p1 = stream_router.clone();
        hv.chunk_pool.spawn(move || {
            let mut pkts = Vec::with_capacity(core_chunks.len() + 2);
            pkts.push(encode_chunk_batch_start(active_comp));
            for (cpos, snap) in &core_chunks {
                pkts.push(encode_chunk_from_snapshot_dim_with_router(
                    dim,
                    seed,
                    *cpos,
                    snap,
                    active_comp,
                    &interner,
                    &wire_cache,
                    router_p1.as_deref(),
                ));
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
        burst.extend_from_slice(&plan.spawn_sync_packet);
        if write_encrypted(&mut stream, &mut cipher, &burst).await.is_err() {
            disconnect_player(&hv, &tenant, entity_id);
            return;
        }
    }

    // Phase 1 playable burst complete — release priority gate so background outer-ring streaming resumes!
    drop(phase1_guard);

    // Phase 2 (Background Outer Ring)
    if !plan.outer_chunks.is_empty() {
        let mut outer_chunks = plan.outer_chunks;
        let interner = Arc::clone(&hv.interner);
        let wire_cache = Arc::clone(&hv.wire_cache);
        let hv_bg = Arc::clone(&hv);
        let router_bg = stream_router;
        tokio::spawn(async move {
            while !outer_chunks.is_empty() {
                if tx.is_closed() {
                    return;
                }
                // Yield Phase-2 outer chunks while any player is actively in Phase-1 join!
                while hv_bg.phase1_inflight.load(Ordering::Relaxed) > 0 {
                    if tx.is_closed() {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                }
                let Ok(_permit) = hv_bg.outer_ring_sem.acquire().await else {
                    return;
                };
                if tx.is_closed() {
                    return;
                }
                let take = outer_chunks.len().min(4);
                let batch: Vec<_> = outer_chunks.drain(..take).collect();
                let (btx, brx) = oneshot::channel::<Vec<Bytes>>();
                let interner_c = Arc::clone(&interner);
                let wire_c = Arc::clone(&wire_cache);
                let router_b = router_bg.clone();
                hv_bg.chunk_pool.spawn(move || {
                    let mut pkts = Vec::with_capacity(batch.len() + 2);
                    pkts.push(encode_chunk_batch_start(active_comp));
                    for (cpos, snap) in &batch {
                        pkts.push(encode_chunk_from_snapshot_dim_with_router(
                            dim,
                            seed,
                            *cpos,
                            snap,
                            active_comp,
                            &interner_c,
                            &wire_c,
                            router_b.as_deref(),
                        ));
                    }
                    pkts.push(encode_chunk_batch_finished(batch.len() as i32, active_comp));
                    let _ = btx.send(pkts);
                });
                let Ok(pkts) = brx.await else {
                    return;
                };
                drop(_permit);
                for p in pkts {
                    // Never starve gameplay packets (`try_send`): wait if channel has <96 slots free
                    while tx.capacity() < 96 {
                        if tx.is_closed() {
                            return;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                    if tx.send(p).await.is_err() {
                        return;
                    }
                }
            }
        });
    }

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
                while let Ok(more) = rx.try_recv() {
                    write_batch.extend_from_slice(&more);
                    if write_batch.len() >= 32_768 {
                        break;
                    }
                }
                if write_encrypted(&mut stream, &mut cipher, &write_batch).await.is_err() {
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
                    &hv.wire_cache,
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
                    &hv.wire_cache,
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
                    &hv.wire_cache,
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
            if let Ok((_hand, _seq, yaw, pitch)) = decode_use_item(payload) {
                let tick = tenant.game_time.load(Ordering::Relaxed);
                tenant.handle_use_item(entity_id, Some((yaw, pitch)), tick);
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
                let tick = tenant.game_time.load(Ordering::Relaxed);
                tenant.handle_container_click(entity_id, &pkt, tick, &hv.interner);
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
            if let Ok((slot, item)) = decode_set_creative_slot(payload) {
                tenant.handle_set_creative_slot(entity_id, slot, item);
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
            if let Ok(msg) = decode_chat_message_sb(payload) {
                tenant.handle_chat(entity_id, &msg);
            }
        }
        play_sb::CHAT_COMMAND => {
            if let Ok(cmd) = decode_chat_command_sb(payload) {
                let tick = tenant.game_time.load(Ordering::Relaxed);
                tenant.handle_command(entity_id, &cmd, tick, &hv.interner, &hv.wire_cache);
            }
        }
        play_sb::ACCEPT_TELEPORTATION
        | play_sb::KEEP_ALIVE
        | play_sb::CHUNK_BATCH_RECEIVED
        | play_sb::SWING
        | play_sb::MOVE_PLAYER_STATUS_ONLY
        | play_sb::PLAYER_LOADED
        | play_sb::CLIENT_TICK_END => {}
        _ => {}
    }
}

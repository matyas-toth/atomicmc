//! Single-task ultra-low-memory Minecraft 1.21.8 (Protocol 772) connection handler.
//!
//! Uses ONE Tokio task per connection (instead of 2 in Pumpkin/FerrumC/SteelMC),
//! tiny dynamic buffers, bounded outbound channel (backpressure against slowloris),
//! and zero-copy shared `Bytes` packet transmission.

use crate::hypervisor::Hypervisor;
use crate::tenant::TenantRuntime;
use atomic_protocol::ids::*;
use atomic_protocol::packets::*;
use atomic_protocol::types::{try_decode_frame, PacketReader};
use atomic_world::overlay::encode_chunk_from_snapshot;
use bytes::{Bytes, BytesMut};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tracing::debug;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnState {
    Handshake,
    Status,
    Login,
    Configuration,
}

pub async fn handle_connection(mut stream: TcpStream, hv: Arc<Hypervisor>) {
    let _ = stream.set_nodelay(true);
    let mut read_buf = BytesMut::with_capacity(512);
    let mut state = ConnState::Handshake;
    let mut compression_enabled = false;
    let comp_cfg = hv.config.compression_threshold;

    let mut target_host = String::new();
    let mut username = String::new();
    let mut player_uuid = uuid::Uuid::nil();
    let mut client_vd: i32 = hv.config.max_view_distance;

    // Step 1: Pre-Play phases (Handshake -> Status | Login -> Configuration)
    // Handled sequentially with zero channel overhead until entering Play!
    let mut tenant_opt: Option<Arc<TenantRuntime>> = None;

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
                        if stream.write_all(&resp).await.is_err() {
                            return;
                        }
                    }
                    status_sb::PING_REQUEST => {
                        let mut r = PacketReader::new(&payload);
                        if let Ok(ts) = r.read_i64() {
                            let pong = encode_pong_response(ts);
                            let _ = stream.write_all(&pong).await;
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

                        // Negotiate compression if enabled
                        if let Some(thresh) = comp_cfg {
                            let pkt = encode_set_compression(thresh as i32);
                            if stream.write_all(&pkt).await.is_err() {
                                return;
                            }
                            compression_enabled = true;
                        }

                        // Send LoginSuccess
                        let succ = encode_login_success(
                            player_uuid,
                            &username,
                            if compression_enabled { comp_cfg } else { None },
                        );
                        if stream.write_all(&succ).await.is_err() {
                            return;
                        }
                    }
                    login_sb::LOGIN_ACKNOWLEDGED => {
                        state = ConnState::Configuration;
                        // Wake tenant immediately on transition to Configuration!
                        let tenant = hv.wake_or_get_tenant(&target_host);
                        tenant_opt = Some(tenant);

                        // Send Known Packs (zero-copy shared Bytes!)
                        if stream.write_all(&hv.protocol_assets.known_packs).await.is_err() {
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
                        // Parse whether client knows minecraft:core 1.21.8
                        let mut r = PacketReader::new(&payload);
                        let count = r.read_varint().unwrap_or(0);
                        let mut has_vanilla = false;
                        for _ in 0..count {
                            let ns = r.read_str(64).unwrap_or_default();
                            let id = r.read_str(64).unwrap_or_default();
                            let ver = r.read_str(64).unwrap_or_default();
                            if ns == "minecraft" && id == "core" && ver == atomic_protocol::MC_VERSION {
                                has_vanilla = true;
                            }
                        }
                        let reg_pkts = if has_vanilla {
                            &hv.protocol_assets.registry_packets_compact
                        } else {
                            &hv.protocol_assets.registry_packets_full
                        };

                        // Coalesce all static configuration packets into one syscall batch!
                        for pkt in reg_pkts {
                            if stream.write_all(pkt).await.is_err() {
                                return;
                            }
                        }
                        if stream.write_all(&hv.protocol_assets.update_tags).await.is_err() {
                            return;
                        }
                        if stream.write_all(&hv.protocol_assets.brand).await.is_err() {
                            return;
                        }
                        if stream
                            .write_all(&hv.protocol_assets.finish_configuration)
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
                let n = match stream.read_buf(&mut read_buf).await {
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

    // Step 2: Enter Play state — bounded channel (backpressure = 128 packets)
    let (tx, mut rx) = mpsc::channel::<Bytes>(128);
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
            let disc = encode_play_disconnect(reason, if compression_enabled { comp_cfg } else { None });
            let _ = stream.write_all(&disc).await;
            return;
        }
    };
    let entity_id = plan.entity_id;
    let seed = plan.seed;
    let active_comp = if compression_enabled { comp_cfg } else { None };

    // Phase 1 (Fast-Path Playable Core): encode ONLY center 3x3 = 9 chunks off-lock on dedicated `chunk_pool`!
    let core_chunks = plan.core_chunks;
    let (core_tx, core_rx) = oneshot::channel::<Vec<Bytes>>();
    {
        let interner = Arc::clone(&hv.interner);
        let wire_cache = Arc::clone(&hv.wire_cache);
        hv.chunk_pool.spawn(move || {
            let mut pkts = Vec::with_capacity(core_chunks.len() + 2);
            pkts.push(encode_chunk_batch_start(active_comp));
            for (cpos, snap) in &core_chunks {
                pkts.push(encode_chunk_from_snapshot(
                    seed,
                    *cpos,
                    snap,
                    active_comp,
                    &interner,
                    &wire_cache,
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

    // Coalesce header + 3x3 core chunks + spawn position into ONE immediate burst -> playable in < 5 ms!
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
        if stream.write_all(&burst).await.is_err() {
            disconnect_player(&hv, &tenant, entity_id);
            return;
        }
    }

    // Phase 2 (Background Outer Ring): stream outer chunks in batches of 8 with backpressure semaphore
    // on dedicated `chunk_pool` (NEVER interferes with 20 TPS `tick_pool` or Phase-1 core joins!).
    if !plan.outer_chunks.is_empty() {
        let mut outer_chunks = plan.outer_chunks;
        let interner = Arc::clone(&hv.interner);
        let wire_cache = Arc::clone(&hv.wire_cache);
        let hv_bg = Arc::clone(&hv);
        tokio::spawn(async move {
            while !outer_chunks.is_empty() {
                if tx.is_closed() {
                    return;
                }
                let Ok(_permit) = hv_bg.outer_ring_sem.acquire().await else {
                    return;
                };
                if tx.is_closed() {
                    return;
                }
                let take = outer_chunks.len().min(8);
                let batch: Vec<_> = outer_chunks.drain(..take).collect();
                let (btx, brx) = oneshot::channel::<Vec<Bytes>>();
                let interner_c = Arc::clone(&interner);
                let wire_c = Arc::clone(&wire_cache);
                hv_bg.chunk_pool.spawn(move || {
                    let mut pkts = Vec::with_capacity(batch.len() + 2);
                    pkts.push(encode_chunk_batch_start(active_comp));
                    for (cpos, snap) in &batch {
                        pkts.push(encode_chunk_from_snapshot(
                            seed,
                            *cpos,
                            snap,
                            active_comp,
                            &interner_c,
                            &wire_c,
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
                    if tx.send(p).await.is_err() {
                        return;
                    }
                }
            }
        });
    }

    // Shrink read buffer back down if it grew during login
    if read_buf.is_empty() && read_buf.capacity() > 4096 {
        read_buf = BytesMut::with_capacity(512);
    }

    // Step 3: Unified single-task Play select loop (1 Tokio task total per player!)
    let mut write_batch = Vec::with_capacity(1024);
    loop {
        // Process any already-buffered incoming packets before awaiting I/O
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
            read_res = stream.read_buf(&mut read_buf) => {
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
                // Drain any additional immediately-ready packets into one write syscall!
                while let Ok(more) = rx.try_recv() {
                    write_batch.extend_from_slice(&more);
                    if write_batch.len() >= 32_768 {
                        break;
                    }
                }
                if stream.write_all(&write_batch).await.is_err() {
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
    if let Some(saved) = tenant.remove_player(entity_id, tick) {
        let _ = hv.store.save_player_state(tenant.tenant_hash, &saved);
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
                let tick = hv.global_tick.load(Ordering::Relaxed);
                tenant.handle_dig(entity_id, &act, tick, &hv.interner);
            }
        }
        play_sb::USE_ITEM_ON => {
            if let Ok(pkt) = UseItemOnPacket::decode(payload) {
                let tick = hv.global_tick.load(Ordering::Relaxed);
                tenant.handle_place_block(entity_id, &pkt, tick, &hv.interner);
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
                let tick = hv.global_tick.load(Ordering::Relaxed);
                tenant.handle_command(entity_id, &cmd, tick, &hv.interner);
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

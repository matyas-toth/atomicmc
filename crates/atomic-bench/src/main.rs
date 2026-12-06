//! High-concurrency Minecraft Java Edition 1.21.8 (Protocol 772) Protocol Bot & Benchmark Harness.
//!
//! Speaks exact Minecraft 1.21.8 wire protocol — verified against BOTH PaperMC 1.21.8 and AtomicMC!

mod survival;

use atomic_protocol::ids::*;
use atomic_protocol::packets::*;
use atomic_protocol::types::{try_decode_frame, BlockPos, PacketReader};
use atomic_protocol::PROTOCOL_VERSION;
use bytes::BytesMut;
use clap::{Parser, Subcommand};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

#[derive(Parser, Debug)]
#[command(name = "atomic-bench", about = "MC 1.21.8 Protocol Bot Swarm & Verification Harness")]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Connect a real MC 1.21.8 bot to any server (PaperMC or AtomicMC) to verify protocol compatibility
    Probe {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value = "probe.atomic.local")]
        host: String,
        #[arg(long, default_value = "ProbeBot")]
        username: String,
        #[arg(long, default_value_t = 4)]
        view_distance: i8,
        #[arg(long, default_value_t = 2)]
        hold_secs: u64,
    },
    /// Send Status Ping (Server List Ping) without waking a sleeping tenant
    Ping {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value = "t000001.atomic.local")]
        host: String,
    },
    /// Verify tenant isolation, block persistence across hibernation, and falling-sand ticking
    Verify {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value = "127.0.0.1:25580")]
        metrics_addr: String,
    },
    /// Measure playable cold-start wake-on-join latency across N sleeping worlds
    ColdStart {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value_t = 100)]
        worlds: usize,
        #[arg(long, default_value = "t")]
        prefix: String,
        #[arg(long, default_value_t = 4)]
        view_distance: i8,
    },
    /// Density stress test: N concurrent active players across T isolated Minecraft servers simultaneously
    Density {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value_t = 500)]
        tenants: usize,
        #[arg(long, default_value_t = 1)]
        players_per_tenant: usize,
        #[arg(long, default_value_t = 4)]
        view_distance: i8,
        #[arg(long, default_value_t = 15)]
        hold_secs: u64,
        #[arg(long, default_value_t = 64)]
        join_concurrency: usize,
        #[arg(long, default_value = "d")]
        prefix: String,
    },
    /// Serverless wake/hibernate churn benchmark across large catalog of dormant worlds
    Churn {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value_t = 32)]
        workers: usize,
        #[arg(long, default_value_t = 10000)]
        tenant_pool: usize,
        #[arg(long, default_value_t = 10)]
        duration_secs: u64,
        #[arg(long, default_value = "t")]
        prefix: String,
        #[arg(long, default_value_t = 4)]
        view_distance: i8,
    },
    /// Run 10-suite vanilla survival differential test battery over MC 1.21.8 TCP wire
    Diff {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value = "diff.atomic.local")]
        host: String,
        /// Only run the encrypted online-mode RSA-1024 + AES-128-CFB8 auth test
        #[arg(long, default_value_t = false)]
        online_mode: bool,
    },
    /// Realistic sustained survival gameplay benchmark across T simultaneous worlds
    Survival {
        #[arg(long, default_value = "127.0.0.1:25565")]
        addr: String,
        #[arg(long, default_value_t = 100)]
        tenants: usize,
        #[arg(long, default_value_t = 1)]
        players_per_tenant: usize,
        #[arg(long, default_value_t = 4)]
        view_distance: i8,
        #[arg(long, default_value_t = 12)]
        hold_secs: u64,
        #[arg(long, default_value_t = 64)]
        join_concurrency: usize,
        #[arg(long, default_value = "surv-")]
        prefix: String,
        /// baseline | fluids | redstone | crafting | combat | full
        #[arg(long, default_value = "full")]
        workload: String,
        /// Optional override for join deadline seconds (default: max(60, tenants / 20))
        #[arg(long)]
        join_deadline_secs: Option<u64>,
    },
}

struct BotSession {
    stream: TcpStream,
    buf: BytesMut,
    compression: Option<usize>,
    pub entity_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub chunks_received: usize,
    pub playable_ms: f64,
    pub chat_messages: Vec<String>,
    pub block_updates: Vec<(BlockPos, i32)>,
    pub spawned_entities: usize,
}

static CLIENT_IP_COUNTER: AtomicU64 = AtomicU64::new(0);

async fn connect_tcp_multi_ip(addr: &str) -> Result<TcpStream, String> {
    let target: std::net::SocketAddr = addr.parse().map_err(|e| format!("bad addr: {e}"))?;
    if target.ip().is_loopback() && target.is_ipv4() {
        // Round-robin local loopback source IPs (127.0.0.2..127.0.0.17) just like distinct remote player IPs
        // so Windows's 16,384 per-IP ephemeral port table never artificially bottlenecks loopback benchmarks!
        let idx = (CLIENT_IP_COUNTER.fetch_add(1, Ordering::Relaxed) % 16) as u8;
        let local_ip = std::net::Ipv4Addr::new(127, 0, 0, 2 + idx);
        let sock = tokio::net::TcpSocket::new_v4().map_err(|e| format!("socket: {e}"))?;
        sock.bind(std::net::SocketAddr::from((local_ip, 0)))
            .map_err(|e| format!("bind {local_ip}: {e}"))?;
        sock.connect(target)
            .await
            .map_err(|e| format!("tcp connect: {e}"))
    } else {
        TcpStream::connect(addr)
            .await
            .map_err(|e| format!("tcp connect: {e}"))
    }
}

impl BotSession {
    async fn connect(
        addr: &str,
        virtual_host: &str,
        username: &str,
        view_distance: i8,
    ) -> Result<Self, String> {
        let t0 = Instant::now();
        let mut stream = connect_tcp_multi_ip(addr).await?;
        let _ = stream.set_nodelay(true);

        let port: u16 = addr
            .rsplit(':')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(25565);

        // 1. Handshake (Login) + LoginStart
        let hs = HandshakePacket {
            protocol_version: PROTOCOL_VERSION,
            server_address: virtual_host.to_string(),
            server_port: port,
            next_state: 2,
        };
        let uuid = Uuid::new_v3(
            &Uuid::NAMESPACE_OID,
            format!("OfflinePlayer:{username}").as_bytes(),
        );
        let login = LoginStartPacket {
            username: username.to_string(),
            uuid,
        };
        let mut init = Vec::with_capacity(128);
        init.extend_from_slice(&hs.encode());
        init.extend_from_slice(&login.encode());
        stream
            .write_all(&init)
            .await
            .map_err(|e| format!("write login: {e}"))?;

        let mut buf = BytesMut::with_capacity(4096);
        let mut compression: Option<usize> = None;

        // 2. Login loop (handle optional SetCompression -> LoginSuccess)
        loop {
            let (pid, payload) = read_next_packet(&mut stream, &mut buf, compression.is_some()).await?;
            match pid {
                login_cb::LOGIN_COMPRESSION => {
                    let mut r = PacketReader::new(&payload);
                    let thresh = r.read_varint().map_err(|e| e.to_string())?;
                    if thresh >= 0 {
                        compression = Some(thresh as usize);
                    }
                }
                login_cb::LOGIN_FINISHED => {
                    // Send LoginAcknowledged + ClientInformation
                    let mut out = Vec::with_capacity(128);
                    out.extend_from_slice(&encode_login_acknowledged(compression));
                    out.extend_from_slice(&encode_client_info(view_distance, compression));
                    stream
                        .write_all(&out)
                        .await
                        .map_err(|e| format!("write config start: {e}"))?;
                    break;
                }
                login_cb::LOGIN_DISCONNECT => {
                    return Err(format!("login disconnect: {:?}", String::from_utf8_lossy(&payload)));
                }
                _ => {}
            }
        }

        // 3. Configuration loop (respond to KnownPacks, KeepAlive, FinishConfiguration)
        loop {
            let (pid, payload) = read_next_packet(&mut stream, &mut buf, compression.is_some()).await?;
            match pid {
                config_cb::SELECT_KNOWN_PACKS => {
                    let pkt = encode_known_packs_sb(compression);
                    stream
                        .write_all(&pkt)
                        .await
                        .map_err(|e| format!("write known packs: {e}"))?;
                }
                config_cb::KEEP_ALIVE => {
                    let mut r = PacketReader::new(&payload);
                    if let Ok(id) = r.read_i64() {
                        let ka = atomic_protocol::types::build_packet(
                            config_sb::KEEP_ALIVE,
                            compression,
                            |w| w.write_i64(id),
                        );
                        let _ = stream.write_all(&ka).await;
                    }
                }
                config_cb::FINISH_CONFIGURATION => {
                    let pkt = encode_finish_configuration_sb(compression);
                    stream
                        .write_all(&pkt)
                        .await
                        .map_err(|e| format!("write finish config: {e}"))?;
                    break;
                }
                config_cb::DISCONNECT => {
                    return Err("config disconnect".into());
                }
                _ => {}
            }
        }

        // 4. Enter Play & wait until we receive LoginPlay + SynchronizePlayerPosition + initial chunks!
        let mut entity_id = 0i32;
        let mut x = 0.0f64;
        let mut y = 64.0f64;
        let mut z = 0.0f64;
        let mut got_login_play = false;
        let mut got_pos = false;
        let mut chunks_received = 0usize;
        let mut chat_messages = Vec::new();
        let mut block_updates = Vec::new();
        let mut spawned_entities = 0usize;

        let deadline = Instant::now() + Duration::from_secs(15);
        while !(got_login_play && got_pos && chunks_received >= 1) {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(format!(
                    "timeout entering play (login={got_login_play}, pos={got_pos}, chunks={chunks_received})"
                ));
            }
            let (pid, payload) = tokio::time::timeout(
                rem,
                read_next_packet(&mut stream, &mut buf, compression.is_some()),
            )
            .await
            .map_err(|_| "timeout waiting for play packet".to_string())??;

            match pid {
                play_cb::LOGIN => {
                    let mut r = PacketReader::new(&payload);
                    entity_id = r.read_i32().unwrap_or(0);
                    got_login_play = true;
                }
                play_cb::PLAYER_POSITION => {
                    let mut r = PacketReader::new(&payload);
                    let tp_id = r.read_varint().unwrap_or(0);
                    x = r.read_f64().unwrap_or(0.0);
                    y = r.read_f64().unwrap_or(64.0);
                    z = r.read_f64().unwrap_or(0.0);
                    got_pos = true;
                    let ack = encode_accept_teleportation(tp_id, compression);
                    let _ = stream.write_all(&ack).await;
                }
                play_cb::LEVEL_CHUNK_WITH_LIGHT => {
                    chunks_received += 1;
                }
                play_cb::CHUNK_BATCH_FINISHED => {
                    let ack = encode_chunk_batch_received(64.0, compression);
                    let _ = stream.write_all(&ack).await;
                }
                play_cb::KEEP_ALIVE => {
                    let mut r = PacketReader::new(&payload);
                    if let Ok(id) = r.read_i64() {
                        let _ = stream.write_all(&encode_keep_alive_sb(id, compression)).await;
                    }
                }
                play_cb::ADD_ENTITY => {
                    spawned_entities += 1;
                }
                play_cb::SYSTEM_CHAT => {
                    if let Some(txt) = extract_nbt_text(&payload) {
                        chat_messages.push(txt);
                    }
                }
                play_cb::BLOCK_UPDATE => {
                    let mut r = PacketReader::new(&payload);
                    if let (Ok(bp), Ok(st)) = (r.read_position(), r.read_varint()) {
                        block_updates.push((bp, st));
                    }
                }
                play_cb::DISCONNECT => {
                    return Err("play disconnect during join".into());
                }
                _ => {}
            }
        }

        let playable_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(Self {
            stream,
            buf,
            compression,
            entity_id,
            x,
            y,
            z,
            chunks_received,
            playable_ms,
            chat_messages,
            block_updates,
            spawned_entities,
        })
    }

    async fn send_move(&mut self, dx: f64, dz: f64, yaw: f32) -> Result<(), String> {
        self.x += dx;
        self.z += dz;
        let pkt = encode_move_player_pos_rot(
            self.x,
            self.y,
            self.z,
            yaw,
            0.0,
            true,
            self.compression,
        );
        self.stream.write_all(&pkt).await.map_err(|e| e.to_string())
    }

    async fn send_chat(&mut self, msg: &str) -> Result<(), String> {
        let pkt = encode_chat_message_sb(msg, self.compression);
        self.stream.write_all(&pkt).await.map_err(|e| e.to_string())
    }

    async fn send_command(&mut self, cmd: &str) -> Result<(), String> {
        let pkt = atomic_protocol::types::build_packet(play_sb::CHAT_COMMAND, self.compression, |w| {
            w.write_str(cmd);
        });
        self.stream.write_all(&pkt).await.map_err(|e| e.to_string())
    }

    async fn send_place_block(&mut self, pos: BlockPos, face: i32, seq: i32) -> Result<(), String> {
        let pkt = UseItemOnPacket {
            hand: 0,
            location: pos,
            face,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: seq,
        }
        .encode(self.compression);
        self.stream.write_all(&pkt).await.map_err(|e| e.to_string())
    }

    async fn send_dig(&mut self, pos: BlockPos, seq: i32) -> Result<(), String> {
        let pkt = PlayerActionPacket {
            status: 0,
            location: pos,
            face: 1,
            sequence: seq,
        }
        .encode(self.compression);
        self.stream.write_all(&pkt).await.map_err(|e| e.to_string())
    }

    async fn drain_for(&mut self, dur: Duration) -> Result<usize, String> {
        let deadline = Instant::now() + dur;
        let mut rx_packets = 0usize;
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            match tokio::time::timeout(
                rem,
                read_next_packet(&mut self.stream, &mut self.buf, self.compression.is_some()),
            )
            .await
            {
                Ok(Ok((pid, payload))) => {
                    rx_packets += 1;
                    match pid {
                        play_cb::KEEP_ALIVE => {
                            let mut r = PacketReader::new(&payload);
                            if let Ok(id) = r.read_i64() {
                                let _ = self
                                    .stream
                                    .write_all(&encode_keep_alive_sb(id, self.compression))
                                    .await;
                            }
                        }
                        play_cb::CHUNK_BATCH_FINISHED => {
                            let _ = self
                                .stream
                                .write_all(&encode_chunk_batch_received(64.0, self.compression))
                                .await;
                        }
                        play_cb::LEVEL_CHUNK_WITH_LIGHT => {
                            self.chunks_received += 1;
                        }
                        play_cb::SYSTEM_CHAT => {
                            if let Some(txt) = extract_nbt_text(&payload) {
                                self.chat_messages.push(txt);
                            }
                        }
                        play_cb::BLOCK_UPDATE => {
                            let mut r = PacketReader::new(&payload);
                            if let (Ok(bp), Ok(st)) = (r.read_position(), r.read_varint()) {
                                self.block_updates.push((bp, st));
                            }
                        }
                        play_cb::ADD_ENTITY => {
                            self.spawned_entities += 1;
                        }
                        _ => {}
                    }
                }
                Ok(Err(e)) => return Err(e),
                Err(_) => break,
            }
        }
        Ok(rx_packets)
    }
}

async fn read_next_packet(
    stream: &mut TcpStream,
    buf: &mut BytesMut,
    compression_enabled: bool,
) -> Result<(i32, bytes::Bytes), String> {
    loop {
        if let Some(pkt) = try_decode_frame(buf, compression_enabled).map_err(|e| e.to_string())? {
            return Ok(pkt);
        }
        let n = stream.read_buf(buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("EOF".into());
        }
    }
}

/// Extract text string from our network NBT compound (TAG_Compound -> TAG_String "text").
fn extract_nbt_text(payload: &[u8]) -> Option<String> {
    if payload.len() < 10 || payload[0] != 0x0A || payload[1] != 0x08 {
        return None;
    }
    let key_len = u16::from_be_bytes([payload[2], payload[3]]) as usize;
    let val_len_off = 4 + key_len;
    if val_len_off + 2 > payload.len() {
        return None;
    }
    let val_len = u16::from_be_bytes([payload[val_len_off], payload[val_len_off + 1]]) as usize;
    let start = val_len_off + 2;
    if start + val_len > payload.len() {
        return None;
    }
    std::str::from_utf8(&payload[start..start + val_len])
        .ok()
        .map(|s| s.to_string())
}

async fn status_ping(addr: &str, host: &str) -> Result<(String, f64), String> {
    let t0 = Instant::now();
    let mut stream = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    let port: u16 = addr
        .rsplit(':')
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(25565);

    let hs = HandshakePacket {
        protocol_version: PROTOCOL_VERSION,
        server_address: host.to_string(),
        server_port: port,
        next_state: 1,
    };
    let req = atomic_protocol::types::build_packet(status_sb::STATUS_REQUEST, None, |_| {});
    let mut out = Vec::new();
    out.extend_from_slice(&hs.encode());
    out.extend_from_slice(&req);
    stream.write_all(&out).await.map_err(|e| e.to_string())?;

    let mut buf = BytesMut::with_capacity(1024);
    let (pid, payload) = read_next_packet(&mut stream, &mut buf, false).await?;
    if pid != status_cb::STATUS_RESPONSE {
        return Err(format!("unexpected status pid {pid}"));
    }
    let mut r = PacketReader::new(&payload);
    let json_str = r.read_str(32767).map_err(|e| e.to_string())?;
    Ok((json_str, t0.elapsed().as_secs_f64() * 1000.0))
}

async fn fetch_metrics(metrics_addr: &str) -> Result<serde_json::Value, String> {
    let mut s = TcpStream::connect(metrics_addr)
        .await
        .map_err(|e| e.to_string())?;
    s.write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.map_err(|e| e.to_string())?;
    let txt = String::from_utf8_lossy(&raw);
    let body = txt.split("\r\n\r\n").nth(1).unwrap_or("{}");
    serde_json::from_str(body).map_err(|e| e.to_string())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Probe {
            addr,
            host,
            username,
            view_distance,
            hold_secs,
        } => {
            let mut bot = BotSession::connect(&addr, &host, &username, view_distance)
                .await
                .expect("probe connect failed");
            let _ = bot.drain_for(Duration::from_millis(500)).await;
            let _ = bot.send_move(1.0, 0.5, 45.0).await;
            let _ = bot.drain_for(Duration::from_secs(hold_secs)).await;
            let res = serde_json::json!({
                "ok": true,
                "addr": addr,
                "host": host,
                "entity_id": bot.entity_id,
                "spawn_pos": [bot.x, bot.y, bot.z],
                "playable_ms": (bot.playable_ms * 1000.0).round() / 1000.0,
                "chunks_received": bot.chunks_received,
                "spawned_entities": bot.spawned_entities,
                "chat_count": bot.chat_messages.len(),
            });
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
        Command::Ping { addr, host } => {
            let (json, ms) = status_ping(&addr, &host).await.expect("status ping failed");
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "latency_ms": (ms * 1000.0).round() / 1000.0,
                    "response": serde_json::from_str::<serde_json::Value>(&json).unwrap_or_default()
                })
            );
        }
        Command::Verify { addr, metrics_addr } => {
            // 1. Status ping without waking sleeping tenant
            let m0 = fetch_metrics(&metrics_addr).await.unwrap();
            let active0 = m0["active_tenants"].as_u64().unwrap_or(999);
            let (ping_json, ping_ms) = status_ping(&addr, "sleeping-test.atomic.local")
                .await
                .expect("status ping failed");
            let m1 = fetch_metrics(&metrics_addr).await.unwrap();
            let active1 = m1["active_tenants"].as_u64().unwrap_or(999);
            assert_eq!(active0, active1, "Status ping must NOT wake sleeping tenant!");

            // 2. Tenant Isolation Test (Alpha vs Beta on SAME port)
            let mut bot_a1 = BotSession::connect(&addr, "alpha.atomic.local", "Alice", 3)
                .await
                .expect("Alice connect");
            let mut bot_a2 = BotSession::connect(&addr, "alpha.atomic.local", "Alex", 3)
                .await
                .expect("Alex connect");
            let mut bot_b = BotSession::connect(&addr, "beta.atomic.local", "Bob", 3)
                .await
                .expect("Bob connect");

            bot_a1.drain_for(Duration::from_millis(100)).await.unwrap();
            bot_a2.drain_for(Duration::from_millis(100)).await.unwrap();
            bot_b.drain_for(Duration::from_millis(100)).await.unwrap();

            // Chat isolation
            bot_a1.send_chat("SECRET_ALPHA_MSG").await.unwrap();
            bot_a2.drain_for(Duration::from_millis(150)).await.unwrap();
            bot_b.drain_for(Duration::from_millis(150)).await.unwrap();
            let alex_got_chat = bot_a2
                .chat_messages
                .iter()
                .any(|m| m.contains("SECRET_ALPHA_MSG"));
            let bob_got_chat = bot_b
                .chat_messages
                .iter()
                .any(|m| m.contains("SECRET_ALPHA_MSG"));
            assert!(alex_got_chat, "Same-tenant player Alex MUST receive Alice's chat!");
            assert!(!bob_got_chat, "Different-tenant player Bob MUST NOT receive Alice's chat!");

            // Block isolation + mutation broadcast
            bot_a1.send_command("setblock 3 95 3 diamond_block").await.unwrap();
            bot_a2.drain_for(Duration::from_millis(150)).await.unwrap();
            bot_b.drain_for(Duration::from_millis(150)).await.unwrap();
            let alex_saw_block = bot_a2
                .block_updates
                .iter()
                .any(|(p, st)| *p == BlockPos::new(3, 95, 3) && *st == 4340);
            let bob_saw_block = bot_b
                .block_updates
                .iter()
                .any(|(p, st)| *p == BlockPos::new(3, 95, 3) && *st == 4340);
            assert!(alex_saw_block, "Same-tenant player Alex MUST see diamond_block update!");
            assert!(!bob_saw_block, "Different-tenant player Bob MUST NOT see alpha's block update!");

            // Confirm via /getblock in Beta that (3, 95, 3) is still AIR (0)
            bot_b.chat_messages.clear();
            bot_b.send_command("getblock 3 95 3").await.unwrap();
            bot_b.drain_for(Duration::from_millis(150)).await.unwrap();
            assert!(
                bot_b.chat_messages.iter().any(|m| m.contains("BLOCK 3 95 3 = 0")),
                "Beta world must be isolated (AIR at 3,95,3), got: {:?}",
                bot_b.chat_messages
            );

            // 3. Real Scheduled Block Tick Physics Test (Falling Sand!)
            bot_a1.send_command("setblock 5 100 5 sand").await.unwrap();
            bot_a1.drain_for(Duration::from_millis(350)).await.unwrap();
            bot_a1.chat_messages.clear();
            bot_a1.send_command("getblock 5 100 5").await.unwrap();
            bot_a1.drain_for(Duration::from_millis(150)).await.unwrap();
            let sand_fell = bot_a1
                .chat_messages
                .iter()
                .any(|m| m.contains("BLOCK 5 100 5 = 0"));
            assert!(sand_fell, "Sand placed in midair MUST fall via scheduled ticks!");

            // 4. Hibernation + Persistence Test
            drop(bot_a1);
            drop(bot_a2);
            drop(bot_b);

            // Wait for hibernation grace period (up to 3s)
            let mut hibernated = false;
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let m = fetch_metrics(&metrics_addr).await.unwrap();
                if m["active_tenants"].as_u64().unwrap_or(1) == 0 {
                    hibernated = true;
                    break;
                }
            }
            assert!(hibernated, "All empty tenants MUST hibernate to 0 active tenants!");

            // Wake alpha.atomic.local again and verify diamond_block at (3,95,3) persisted!
            let mut bot_rejoin = BotSession::connect(&addr, "alpha.atomic.local", "Alice", 3)
                .await
                .expect("Alice rejoin after hibernation");
            let wake_playable_ms = bot_rejoin.playable_ms;
            bot_rejoin.chat_messages.clear();
            bot_rejoin.send_command("getblock 3 95 3").await.unwrap();
            bot_rejoin.drain_for(Duration::from_millis(150)).await.unwrap();
            let persisted = bot_rejoin
                .chat_messages
                .iter()
                .any(|m| m.contains("BLOCK 3 95 3 = 4340"));
            assert!(
                persisted,
                "Diamond block at (3,95,3) MUST persist across hibernation! got: {:?}",
                bot_rejoin.chat_messages
            );

            let res = serde_json::json!({
                "ok": true,
                "status_ping_no_wake": true,
                "status_ping_ms": (ping_ms * 1000.0).round() / 1000.0,
                "status_ping_motd_preview": ping_json.chars().take(80).collect::<String>(),
                "chat_tenant_isolation": true,
                "block_tenant_isolation": true,
                "falling_sand_tick_physics": true,
                "auto_hibernation_to_zero_active": true,
                "block_persisted_across_hibernation": true,
                "wake_on_join_playable_ms": (wake_playable_ms * 1000.0).round() / 1000.0,
            });
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
        Command::ColdStart {
            addr,
            worlds,
            prefix,
            view_distance,
        } => {
            let mut latencies = Vec::with_capacity(worlds);
            let mut chunks_total = 0usize;
            for i in 0..worlds {
                let host = format!("{prefix}{i:06}.atomic.local");
                let user = format!("CS{i}");
                let bot = BotSession::connect(&addr, &host, &user, view_distance)
                    .await
                    .expect("cold-start connect failed");
                latencies.push(bot.playable_ms);
                chunks_total += bot.chunks_received;
                drop(bot);
            }
            latencies.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let pct = |p: f64| -> f64 {
                let idx = ((latencies.len() as f64 - 1.0) * p).round() as usize;
                (latencies[idx.min(latencies.len() - 1)] * 1000.0).round() / 1000.0
            };
            let avg = latencies.iter().sum::<f64>() / latencies.len().max(1) as f64;
            let res = serde_json::json!({
                "worlds_tested": worlds,
                "view_distance": view_distance,
                "avg_chunks_per_join": chunks_total as f64 / worlds.max(1) as f64,
                "playable_cold_start_ms": {
                    "min": pct(0.0),
                    "p50": pct(0.50),
                    "avg": (avg * 1000.0).round() / 1000.0,
                    "p95": pct(0.95),
                    "p99": pct(0.99),
                    "max": pct(1.0),
                }
            });
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
        Command::Density {
            addr,
            tenants,
            players_per_tenant,
            view_distance,
            hold_secs,
            join_concurrency,
            prefix,
        } => {
            let total_bots = tenants * players_per_tenant;
            let sem = Arc::new(tokio::sync::Semaphore::new(join_concurrency.max(1)));
            let joined = Arc::new(AtomicU64::new(0));
            let failed = Arc::new(AtomicU64::new(0));
            let chunks_rx = Arc::new(AtomicU64::new(0));
            let packets_rx = Arc::new(AtomicU64::new(0));
            let actions_sent = Arc::new(AtomicU64::new(0));
            let playable_sum_us = Arc::new(AtomicU64::new(0));

            let t_start = Instant::now();
            let barrier = Arc::new(tokio::sync::Notify::new());
            let mut handles = Vec::with_capacity(total_bots);

            for t_idx in 0..tenants {
                let host = format!("{prefix}{t_idx:06}.atomic.local");
                for p_idx in 0..players_per_tenant {
                    let addr_c = addr.clone();
                    let host_c = host.clone();
                    let user = format!("B{t_idx}_{p_idx}");
                    let sem_c = Arc::clone(&sem);
                    let joined_c = Arc::clone(&joined);
                    let failed_c = Arc::clone(&failed);
                    let chunks_c = Arc::clone(&chunks_rx);
                    let pkts_c = Arc::clone(&packets_rx);
                    let acts_c = Arc::clone(&actions_sent);
                    let play_c = Arc::clone(&playable_sum_us);
                    let bar_c = Arc::clone(&barrier);

                    handles.push(tokio::spawn(async move {
                        let permit = sem_c.acquire().await.unwrap();
                        let bot_res = BotSession::connect(&addr_c, &host_c, &user, view_distance).await;
                        drop(permit);
                        let mut bot = match bot_res {
                            Ok(b) => b,
                            Err(_) => {
                                failed_c.fetch_add(1, Ordering::Relaxed);
                                return;
                            }
                        };
                        joined_c.fetch_add(1, Ordering::Relaxed);
                        chunks_c.fetch_add(bot.chunks_received as u64, Ordering::Relaxed);
                        play_c.fetch_add((bot.playable_ms * 1000.0) as u64, Ordering::Relaxed);

                        // Realistic active gameplay loop while all tenants run concurrently!
                        let mut seq = 1i32;
                        let mut step = 0u32;
                        let notified = bar_c.notified();
                        tokio::pin!(notified);
                        let mut ticker = tokio::time::interval(Duration::from_millis(500));
                        loop {
                            tokio::select! {
                                _ = &mut notified => break,
                                _ = ticker.tick() => {
                                    step += 1;
                                    // Walk smoothly
                                    let dx = if step % 2 == 0 { 0.35 } else { -0.35 };
                                    let _ = bot.send_move(dx, 0.15, (step as f32 * 15.0) % 360.0).await;
                                    acts_c.fetch_add(1, Ordering::Relaxed);
                                    // Periodically place & break a block + chat (real world mutations!)
                                    if step == 2 {
                                        let pos = BlockPos::new(2, 72, 2);
                                        let _ = bot.send_place_block(pos, 1, seq).await;
                                        seq += 1;
                                        acts_c.fetch_add(1, Ordering::Relaxed);
                                    } else if step == 4 {
                                        let pos = BlockPos::new(2, 73, 2);
                                        let _ = bot.send_dig(pos, seq).await;
                                        seq += 1;
                                        let _ = bot.send_chat("hi").await;
                                        acts_c.fetch_add(2, Ordering::Relaxed);
                                    }
                                    if let Ok(n) = bot.drain_for(Duration::from_millis(50)).await {
                                        pkts_c.fetch_add(n as u64, Ordering::Relaxed);
                                    }
                                }
                            }
                        }
                    }));
                }
            }

            // Wait until all joins settle (or timeout)
            let join_deadline = Instant::now() + Duration::from_secs(60);
            while (joined.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed)) < total_bots as u64 {
                if Instant::now() >= join_deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let ramp_secs = t_start.elapsed().as_secs_f64();

            // Hold ALL tenants active simultaneously for `hold_secs`!
            tokio::time::sleep(Duration::from_secs(hold_secs)).await;
            barrier.notify_waiters();
            for h in handles {
                let _ = h.await;
            }

            let ok = joined.load(Ordering::Relaxed);
            let fail = failed.load(Ordering::Relaxed);
            let avg_play_ms = if ok > 0 {
                (playable_sum_us.load(Ordering::Relaxed) as f64 / ok as f64) / 1000.0
            } else {
                0.0
            };

            let res = serde_json::json!({
                "tenants_requested": tenants,
                "players_per_tenant": players_per_tenant,
                "total_players_requested": total_bots,
                "players_joined_ok": ok,
                "players_failed": fail,
                "ramp_up_sec": (ramp_secs * 1000.0).round() / 1000.0,
                "joins_per_sec": ((ok as f64 / ramp_secs.max(0.001)) * 10.0).round() / 10.0,
                "avg_playable_join_ms": (avg_play_ms * 1000.0).round() / 1000.0,
                "total_chunks_received": chunks_rx.load(Ordering::Relaxed),
                "total_actions_sent": actions_sent.load(Ordering::Relaxed),
                "total_play_packets_rx": packets_rx.load(Ordering::Relaxed),
            });
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
        Command::Churn {
            addr,
            workers,
            tenant_pool,
            duration_secs,
            prefix,
            view_distance,
        } => {
            let stop_at = Instant::now() + Duration::from_secs(duration_secs);
            let sessions_ok = Arc::new(AtomicU64::new(0));
            let sessions_err = Arc::new(AtomicU64::new(0));
            let latency_us_sum = Arc::new(AtomicU64::new(0));
            let mut handles = Vec::with_capacity(workers);

            for w in 0..workers {
                let addr_c = addr.clone();
                let pref = prefix.clone();
                let ok_c = Arc::clone(&sessions_ok);
                let err_c = Arc::clone(&sessions_err);
                let lat_c = Arc::clone(&latency_us_sum);

                handles.push(tokio::spawn(async move {
                    let mut i = w;
                    while Instant::now() < stop_at {
                        let t_id = i % tenant_pool.max(1);
                        let host = format!("{pref}{t_id:06}.atomic.local");
                        let user = format!("W{w}_{i}");
                        match BotSession::connect(&addr_c, &host, &user, view_distance).await {
                            Ok(mut bot) => {
                                let _ = bot.send_place_block(BlockPos::new(1, 75, 1), 1, 1).await;
                                let _ = bot.drain_for(Duration::from_millis(20)).await;
                                ok_c.fetch_add(1, Ordering::Relaxed);
                                lat_c.fetch_add((bot.playable_ms * 1000.0) as u64, Ordering::Relaxed);
                            }
                            Err(_) => {
                                err_c.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        i += workers;
                    }
                }));
            }
            for h in handles {
                let _ = h.await;
            }
            let ok = sessions_ok.load(Ordering::Relaxed);
            let err = sessions_err.load(Ordering::Relaxed);
            let avg_ms = if ok > 0 {
                (latency_us_sum.load(Ordering::Relaxed) as f64 / ok as f64) / 1000.0
            } else {
                0.0
            };
            let res = serde_json::json!({
                "workers": workers,
                "tenant_pool": tenant_pool,
                "duration_secs": duration_secs,
                "wake_sessions_completed": ok,
                "errors": err,
                "wakes_per_sec": ((ok as f64 / duration_secs as f64) * 10.0).round() / 10.0,
                "avg_playable_wake_ms": (avg_ms * 1000.0).round() / 1000.0,
            });
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
        Command::Diff {
            addr,
            host,
            online_mode,
        } => {
            let res = survival::run_diff_suite(&addr, &host, online_mode).await;
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
        Command::Survival {
            addr,
            tenants,
            players_per_tenant,
            view_distance,
            hold_secs,
            join_concurrency,
            prefix,
            workload,
            join_deadline_secs,
        } => {
            let res = survival::run_survival_workload(
                &addr,
                tenants,
                players_per_tenant,
                view_distance,
                hold_secs,
                join_concurrency,
                &prefix,
                &workload,
                join_deadline_secs,
            )
            .await;
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        }
    }
}

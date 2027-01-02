//! Single-task ultra-low-memory Minecraft 1.21.8 (Protocol 772) connection handler.
//!
//! - Supports BOTH Offline Mode AND Full Mojang Online-Mode Authentication (RSA-1024 + SHA-1
//!   sessionserver verification + AES-128-CFB8 stream encryption)!
//! - Uses ONE Tokio task per connection, zero-copy shared `Bytes` packet transmission,
//!   2-phase progressive chunk streaming, and full vanilla survival Play packet dispatch.

use crate::hypervisor::Hypervisor;
use crate::messages::{Message, Name, say, shown};
use crate::tenant::{Control, TenantRuntime};
use crate::transfers::{Arrival, TransferRequest};
use atomic_plugin_api::{Admission, Login, Moved, Player, PlayerId, TransferError};
use atomic_protocol::crypto::{mojang_server_hash, Aes128Cfb8Pair};
use atomic_protocol::ids::*;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, try_decode_frame, PacketReader};
use atomic_protocol::velocity::{self, Refused};
use atomic_world::overlay::encode_chunk_from_snapshot;
use bytes::{Bytes, BytesMut};
use rand::RngCore;
use serde::Deserialize;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, watch};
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
        stream.write_all(&enc).await?;
    } else {
        stream.write_all(data).await?;
    }
    crate::usage::sent(data.len());
    Ok(())
}

async fn read_decrypted(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    buf: &mut BytesMut,
) -> std::io::Result<usize> {
    let prev_len = buf.len();
    let n = stream.read_buf(buf).await?;
    crate::usage::received(n);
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

/// `ReadTimeoutHandler`: how long a client may say nothing before it plays. Keep alives watch it after that.
const PRE_PLAY_TIMEOUT: Duration = Duration::from_secs(30);
/// Nobody has this cookie. The game says so, and many bots say nothing.
const COOKIE: &str = "atomicmc:login";
/// Between two signs of life while a client is busy with the resource pack, and how many of them there are at most.
const PACK_BEAT: Duration = Duration::from_secs(10);
const PACK_BEATS: u32 = 60;
/// How long a replaced connection has to say goodbye before it is dropped where it stands.
const REPLACED_GRACE: Duration = Duration::from_secs(1);

/// A connection as another login of the same player sees it.
pub struct LiveSession {
    /// Another one for every connection since the server started.
    pub number: u64,
    /// A plugin keeps the name for this connection, see [`Request::HoldName`](atomic_plugin_api::Request::HoldName).
    pub holds_name: AtomicBool,
    /// What it was told of the resource pack.
    pub pack: parking_lot::Mutex<crate::packs::Offer>,
    replaced: watch::Sender<bool>,
    done: watch::Sender<bool>,
}

impl Default for LiveSession {
    fn default() -> Self {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        Self { number, holds_name: AtomicBool::new(false), pack: Default::default(), replaced: Default::default(), done: Default::default() }
    }
}

struct ManagedSession<'a>(&'a Hypervisor, Uuid, Arc<LiveSession>);

impl<'a> ManagedSession<'a> {
    /// The newest login wins (duplicate_login), unless a plugin keeps the name for the old one. It waits until the old
    /// connection has saved its player.
    async fn claim(hv: &'a Hypervisor, uuid: Uuid, session: &Arc<LiveSession>) -> Option<Self> {
        loop {
            let old = match hv.managed_sessions.lock().entry(uuid) {
                Entry::Occupied(old) => Arc::clone(old.get()),
                Entry::Vacant(free) => {
                    free.insert(Arc::clone(session));
                    return Some(Self(hv, uuid, Arc::clone(session)));
                }
            };
            if old.holds_name.load(Ordering::Relaxed) {
                return None;
            }
            old.replaced.send_replace(true);
            let _ = old.done.subscribe().wait_for(|done| *done).await;
        }
    }
}

impl Drop for ManagedSession<'_> {
    fn drop(&mut self) {
        self.0.managed_sessions.lock().remove(&self.1);
        self.2.done.send_replace(true);
    }
}

/// Takes the player out of the world and saves them, however the connection ends.
struct PlayerSession<'a> {
    hv: &'a Hypervisor,
    tenant: Arc<TenantRuntime>,
    entity_id: i32,
}

impl Drop for PlayerSession<'_> {
    fn drop(&mut self) {
        disconnect_player(self.hv, &self.tenant, self.entity_id);
    }
}

pub(crate) fn valid_player_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Proxies also let players of Bedrock in, with a dot in front of the name.
pub(crate) fn valid_forwarded_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

pub(crate) fn offline_uuid(name: &str) -> Uuid {
    use md5::{Digest, Md5};
    let mut bytes: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}")).into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

async fn prepare_instance(
    hv: &Arc<Hypervisor>,
    host: String,
    player: Uuid,
    at: Option<Arrival>,
) -> Option<(Arc<TenantRuntime>, crate::hypervisor::JoinGuard)> {
    let (tx, rx) = oneshot::channel();
    let hv = Arc::clone(hv);
    // Storage hydration and terrain generation stay off the Tokio I/O pool.
    Arc::clone(&hv).chunk_pool.spawn(move || {
        let Some((tenant, hold)) = hv.wake_for_join(&host) else { return };
        tenant.prepare_join(player, at.as_ref());
        let _ = tx.send((tenant, hold));
    });
    rx.await.ok()
}

/// Say during the login why somebody cannot come in.
async fn refuse_login(stream: &mut TcpStream, cipher: &mut Option<Aes128Cfb8Pair>, why: &str) {
    let _ = write_encrypted(stream, cipher, &encode_login_disconnect(why, None)).await;
}

/// The end of every login: from here on, packets are compressed and the client has its profile.
async fn accept_login(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    comp: Option<usize>,
    uuid: Uuid,
    username: &str,
    props: &[(String, String, Option<String>)],
) -> std::io::Result<()> {
    if let Some(thresh) = comp {
        write_encrypted(stream, cipher, &encode_set_compression(thresh as i32)).await?;
    }
    write_encrypted(stream, cipher, &encode_login_success_with_props(uuid, username, props, comp)).await
}

/// Say why somebody cannot come in, and wait until they have hung up. The client has just begun to tell of itself. If the
/// connection were closed with something unread, it would be reset, and the reason lost with it.
async fn turn_away(stream: &mut TcpStream, cipher: &mut Option<Aes128Cfb8Pair>, why: &Text, comp: Option<usize>) {
    let packet = build_packet(config_cb::DISCONNECT, comp, |w| why.write_nbt(w));
    if write_encrypted(stream, cipher, &packet).await.is_err() || stream.shutdown().await.is_err() {
        return;
    }
    let rest = async {
        let mut unread = [0u8; 512];
        while matches!(stream.read(&mut unread).await, Ok(1..)) {}
    };
    let _ = tokio::time::timeout(REPLACED_GRACE, rest).await;
}

/// Wait until there is room for one more player. What the client says meanwhile is kept for later. If it hangs up, there is
/// nobody to answer, and its place goes to the next one.
async fn wait_for_place(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    read_buf: &mut BytesMut,
    hv: &Hypervisor,
    first: bool,
) -> Result<(), Option<&'static str>> {
    /// Far more than a client says before it is asked.
    const MOST_UNREAD: usize = 64 * 1024;
    let mut place = std::pin::pin!(hv.joins.place(hv.join_limits(), first));
    loop {
        tokio::select! {
            biased;
            there_is = &mut place => return there_is.then_some(()).ok_or(Some("Too many players are joining right now. Try again in a moment")),
            read = read_decrypted(stream, cipher, read_buf), if read_buf.len() < MOST_UNREAD => {
                if !matches!(read, Ok(1..)) {
                    return Err(None);
                }
            }
        }
    }
}

/// Whether a client has the data of this version, so that it need not be sent.
fn knows_packs(payload: &[u8]) -> bool {
    let mut reader = PacketReader::new(payload);
    let count = reader.read_varint().unwrap_or(0).clamp(0, 64);
    let mut part = || reader.read_str(64).unwrap_or_default();
    (0..count).map(|_| [part(), part(), part()]).any(|pack| pack == ["minecraft", "core", atomic_protocol::MC_VERSION])
}

async fn send_configuration_assets(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    hv: &Hypervisor,
    payload: &[u8],
) -> std::io::Result<()> {
    let assets = &hv.protocol_assets;
    let registries = if knows_packs(payload) { &assets.registry_packets_compact } else { &assets.registry_packets_full };
    write_encrypted(stream, cipher, &assets.update_enabled_features).await?;
    for packet in registries {
        write_encrypted(stream, cipher, packet).await?;
    }
    write_encrypted(stream, cipher, &assets.update_tags).await?;
    write_encrypted(stream, cipher, &assets.brand).await
}

async fn configure_transfer(
    stream: &mut TcpStream,
    cipher: &mut Option<Aes128Cfb8Pair>,
    read_buf: &mut BytesMut,
    hv: &Hypervisor,
    compression: Option<usize>,
    client: &mut crate::vanilla::player_sync::ClientInfo,
    view_distance: &mut i32,
) -> std::io::Result<()> {
    write_encrypted(stream, cipher, &build_packet(play_cb::START_CONFIGURATION, compression, |_| {})).await?;
    let mut acknowledged = false;
    let mut sent_assets = false;
    loop {
        let frame = try_decode_frame(read_buf, compression.is_some())
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        let Some((id, payload)) = frame else {
            if read_decrypted(stream, cipher, read_buf).await? == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            continue;
        };
        if !acknowledged {
            // Play packets sent before the client saw START_CONFIGURATION can still arrive.
            if id == play_sb::CONFIGURATION_ACKNOWLEDGED && payload.is_empty() {
                acknowledged = true;
                let reset_chat = build_packet(config_cb::RESET_CHAT, compression, |_| {});
                write_encrypted(stream, cipher, &reset_chat).await?;
                write_encrypted(stream, cipher, &hv.protocol_assets.known_packs).await?;
            }
            continue;
        }
        match id {
            config_sb::CLIENT_INFORMATION => {
                if let Some((info, vd)) = read_client_info(&mut PacketReader::new(&payload)) {
                    *client = crate::vanilla::player_sync::ClientInfo { address: client.address, ..info };
                    *view_distance = vd.clamp(2, hv.config.max_view_distance);
                }
            }
            config_sb::SELECT_KNOWN_PACKS if !sent_assets => {
                send_configuration_assets(stream, cipher, hv, &payload).await?;
                write_encrypted(stream, cipher, &hv.protocol_assets.finish_configuration).await?;
                sent_assets = true;
            }
            config_sb::FINISH_CONFIGURATION if sent_assets && payload.is_empty() => return Ok(()),
            _ => {}
        }
    }
}

/// Say how a transfer went, to whoever asked for it.
fn answer(mut request: TransferRequest, result: Result<Moved, TransferError>, tx: &crate::net::PacketTx, comp: Option<usize>) {
    match (request.answer.take(), result) {
        (Some(back), result) => {
            back.send(result);
        }
        (None, Err(why)) => {
            let text = shown("instance", &Message::from(why.to_string()).error());
            let _ = tx.try_send(encode_system_chat_text(&text, false, comp));
        }
        (None, Ok(_)) => {}
    }
}

/// Get the destination of a transfer ready, if the player may go there. Commands and plugins both come through here.
async fn admit(
    hv: &Arc<Hypervisor>,
    layout: &crate::layout::Layout,
    source: &TenantRuntime,
    wanted: &TransferRequest,
    player: Uuid,
    name: &str,
    address: Option<std::net::IpAddr>,
) -> Result<(Arc<TenantRuntime>, crate::hypervisor::JoinGuard), TransferError> {
    let next = hv.destination(wanted, player, name, source.address()).await?;
    let place = layout.place(&next.storage_id).ok_or(TransferError::Unknown)?;
    // Whoever cannot stay comes in like somebody who joins the Network.
    if !wanted.closing && !layout.open_to(player, &place.service, &place.instance, &next) {
        return Err(TransferError::Private);
    }
    if next.storage_id == source.host {
        return Err(TransferError::AlreadyThere);
    }
    let ready = prepare_instance(hv, next.storage_id.clone(), player, wanted.at.clone()).await.ok_or(TransferError::Unavailable)?;
    let g = ready.0.inner.lock();
    g.check_join(player, name, address).map_err(|e| e.0)?;
    // The player stays where they are if there is nobody and nothing to arrive at.
    wanted.at.as_ref().map(|at| g.arrival_at(at)).transpose()?;
    drop(g);
    Ok(ready)
}

pub async fn handle_connection(stream: TcpStream, hv: Arc<Hypervisor>) {
    let session = Arc::new(LiveSession::default());
    let mut replaced = session.replaced.subscribe();
    let expired = async {
        let _ = replaced.wait_for(|replaced| *replaced).await;
        tokio::time::sleep(REPLACED_GRACE).await;
    };
    tokio::select! {
        () = serve_connection(stream, hv, &session) => {}
        () = expired => {}
    }
}

async fn serve_connection(mut stream: TcpStream, hv: Arc<Hypervisor>, session: &Arc<LiveSession>) {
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
    // The question to the Velocity proxy that has no answer yet.
    let mut pending_query: Option<i32> = None;

    let mut tenant_opt: Option<Arc<TenantRuntime>> = None;
    let mut phase1_guard: Option<Phase1Guard> = None;
    let mut join_hold = None;
    let mut login_complete = false;
    // What the client says of itself, for plugins that decide who comes in.
    let mut protocol = 0;
    let (mut brand, mut language, mut answers_cookies) = (None, None, false);
    let mut configuration_sent = false;
    // How often a client that is busy with the resource pack was asked whether it is still there.
    let mut pack_waits: Option<u32> = None;
    let mut _managed_session = None;

    // Step 1: Pre-Play phases (Handshake -> Status | Login [Offline or Online RSA+AES] -> Configuration)
    loop {
        // No client of the game begins like this.
        if matches!(state, ConnState::Handshake) && read_buf.starts_with(b"GET ") {
            let pack = hv.layout.as_ref().and_then(|layout| layout.now().pack.clone());
            return crate::packs::serve(&mut stream, &read_buf, pack).await;
        }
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
                    protocol = hs.protocol_version;
                    session.pack.lock().address = crate::packs::address(&target_host, hs.server_port);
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
                        if login_complete || pending_verify_token.is_some() || pending_query.is_some() {
                            return;
                        }
                        let Ok(login) = LoginStartPacket::decode(&payload) else {
                            return;
                        };
                        username = login.username;
                        player_uuid = login.uuid;

                        // Asking for the list of servers is no login, so nobody waits because of it. Everybody behind a
                        // Velocity proxy has its address, and it has a limit of its own.
                        let address = client_info.address.filter(|_| hv.config.velocity.is_none());
                        let too_soon = address.and_then(|ip| hv.joins.log_in(ip, hv.join_limits(), Instant::now()).err());
                        if let Some(seconds) = too_soon {
                            debug!("{username:?} was refused, because the last login from the same address was a moment ago");
                            let why = format!(
                                "Somebody joined from your connection a moment ago. Try again in {seconds} second{}",
                                if seconds == 1 { "" } else { "s" }
                            );
                            let _ = write_encrypted(&mut stream, &mut cipher, &encode_login_disconnect(&why, None)).await;
                            return;
                        }

                        if hv.config.velocity.is_some() {
                            // An id nobody can guess, so that no answer can be ready before the question.
                            let id = rand::thread_rng().next_u32() as i32;
                            pending_query = Some(id);
                            if write_encrypted(&mut stream, &mut cipher, &velocity::encode_request(id)).await.is_err() {
                                return;
                            }
                            continue;
                        }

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

                        if hv.layout.is_some() {
                            if !valid_player_name(&username) {
                                let disc = encode_login_disconnect("Invalid username", None);
                                let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
                                return;
                            }
                            player_uuid = offline_uuid(&username);
                        }
                        // Offline mode: negotiate compression + send LoginSuccess immediately
                        if accept_login(&mut stream, &mut cipher, comp_cfg, player_uuid, &username, &[]).await.is_err() {
                            return;
                        }
                        compression_enabled = comp_cfg.is_some();
                        login_complete = true;
                    }
                    login_sb::CUSTOM_QUERY_ANSWER => {
                        let (Some(id), Some(secret)) = (pending_query.take(), &hv.config.velocity) else {
                            return;
                        };
                        let player = match velocity::read_answer(&payload, id, secret) {
                            Ok(player) if valid_forwarded_name(&player.username) => player,
                            Ok(_) => return refuse_login(&mut stream, &mut cipher, "Invalid username").await,
                            Err(Refused::NoAnswer) => {
                                return refuse_login(&mut stream, &mut cipher, "This server only lets players in through its Velocity proxy").await;
                            }
                            Err(why) => {
                                match why {
                                    Refused::Content => tracing::warn!("Velocity sent something about a player that this server cannot read"),
                                    _ => tracing::warn!("Somebody was refused, because the forwarding secret of Velocity is not the one of this server"),
                                }
                                return refuse_login(&mut stream, &mut cipher, "The proxy could not prove who you are").await;
                            }
                        };
                        (player_uuid, username, profile_props) = (player.uuid, player.username, player.properties);
                        client_info.address = Some(player.address);
                        if accept_login(&mut stream, &mut cipher, comp_cfg, player_uuid, &username, &profile_props).await.is_err() {
                            return;
                        }
                        compression_enabled = comp_cfg.is_some();
                        login_complete = true;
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
                            let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
                            return;
                        };
                        let Ok(token_vec) = kp.decrypt_pkcs1v15(&resp.verify_token) else {
                            let disc = encode_login_disconnect("Invalid verify token", None);
                            let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
                            return;
                        };
                        if secret_vec.len() != 16 || token_vec.as_slice() != expected_token {
                            let disc = encode_login_disconnect("Encryption verification failed", None);
                            let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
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
                        let Ok(official_uuid) = Uuid::parse_str(&profile.id) else {
                            return;
                        };
                        player_uuid = official_uuid;
                        username = profile.name;
                        profile_props = profile
                            .properties
                            .into_iter()
                            .map(|p| (p.name, p.value, p.signature))
                            .collect();

                        if accept_login(&mut stream, &mut cipher, comp_cfg, player_uuid, &username, &profile_props).await.is_err() {
                            return;
                        }
                        compression_enabled = comp_cfg.is_some();
                        login_complete = true;
                    }
                    login_sb::LOGIN_ACKNOWLEDGED => {
                        if !login_complete {
                            return;
                        }
                        state = ConnState::Configuration;
                        let comp = if compression_enabled { comp_cfg } else { None };
                        // Answers come in the order of the questions, so the one about the cookie is there with the other.
                        if hv.layout.as_ref().is_some_and(|layout| layout.asks_at_the_door()) {
                            let request = build_packet(config_cb::COOKIE_REQUEST, comp, |w| w.write_str(COOKIE));
                            if write_encrypted(&mut stream, &mut cipher, &request).await.is_err() {
                                return;
                            }
                        }
                        if write_encrypted(&mut stream, &mut cipher, &hv.protocol_assets.known_packs).await.is_err() {
                            return;
                        }
                    }
                    _ => return,
                },
                ConnState::Configuration => match pkt_id {
                    // By now the client has said everything it says of itself. Until then it costs next to nothing: no
                    // place in the queue, and no Instance wakes up.
                    config_sb::SELECT_KNOWN_PACKS if tenant_opt.is_none() => {
                        let comp = if compression_enabled { comp_cfg } else { None };
                        let mut admission = Admission::welcome();
                        if let Some(layout) = hv.layout.as_ref().filter(|layout| layout.asks_at_the_door()) {
                            let login = Login {
                                player: Player { id: PlayerId(player_uuid), name: username.clone() },
                                address: client_info.address.map(|a| a.to_canonical().to_string()),
                                host: target_host.clone(),
                                protocol,
                                proxied: hv.config.velocity.is_some(),
                                // Ids of names nobody asked Mojang about are made of the name, which is version 3.
                                verified: cipher.is_some() || (hv.config.velocity.is_some() && player_uuid.get_version_num() == 4),
                                brand: brand.take(),
                                language: language.take(),
                                knows_packs: knows_packs(&payload),
                                answers_cookies,
                            };
                            admission = layout.admit(login).await;
                        }
                        if let Some(why) = admission.refuse {
                            debug!("{username:?} was refused by a plugin: {}", why.plain());
                            return turn_away(&mut stream, &mut cipher, &crate::plugins::values::text(&why), comp).await;
                        }
                        // Those who were refused are not worth a question. The others need not wait for the answer yet.
                        let skin = hv.layout.as_ref().and_then(|layout| crate::wardrobe::look_for(layout, player_uuid, &username, &profile_props));
                        if let Err(why) = wait_for_place(&mut stream, &mut cipher, &mut read_buf, &hv, admission.first).await {
                            if let Some(why) = why {
                                turn_away(&mut stream, &mut cipher, &why.into(), comp).await;
                            }
                            return;
                        }
                        if let Some(skin) = skin {
                            skin.wait().await;
                        }
                        if hv.layout.is_some() {
                            _managed_session = ManagedSession::claim(&hv, player_uuid, session).await;
                            if _managed_session.is_none() {
                                return turn_away(&mut stream, &mut cipher, &"Somebody with this name is playing already".into(), comp).await;
                            }
                        }
                        if let Some(layout) = &hv.layout {
                            layout.permissions.joined(player_uuid, &username);
                        }
                        phase1_guard = Some(Phase1Guard::enter(&hv));
                        let ready = match hv.entry_host(&target_host, player_uuid, &username, admission.to).await {
                            Ok(host) => prepare_instance(&hv, host, player_uuid, None).await.ok_or("The server is being changed right now. Try again in a moment"),
                            Err(_) => Err("There is no place for you right now. Try again in a moment"),
                        };
                        let (tenant, hold) = match ready {
                            Ok(ready) => ready,
                            Err(why) => return turn_away(&mut stream, &mut cipher, &why.into(), comp).await,
                        };
                        tenant_opt = Some(tenant);
                        join_hold = Some(hold);
                        if send_configuration_assets(&mut stream, &mut cipher, &hv, &payload).await.is_err() {
                            return;
                        }
                        let pack = hv.layout.as_ref().and_then(|layout| layout.now().pack.clone());
                        let next = match pack {
                            Some(pack) => {
                                pack_waits = Some(0);
                                pack.offer(session, false, comp)
                            }
                            None => {
                                configuration_sent = true;
                                hv.protocol_assets.finish_configuration.clone()
                            }
                        };
                        if write_encrypted(&mut stream, &mut cipher, &next).await.is_err() {
                            return;
                        }
                    }
                    config_sb::RESOURCE_PACK if pack_waits.is_some() => {
                        let mut r = PacketReader::new(&payload);
                        let action = r.read_uuid().and_then(|_| r.read_varint());
                        let Some(answer) = action.ok().and_then(crate::packs::State::of) else { continue };
                        session.pack.lock().state = answer;
                        if hv.layout.as_ref().and_then(|layout| layout.now().pack.clone()).is_some_and(|p| p.refuses(answer)) {
                            let comp = if compression_enabled { comp_cfg } else { None };
                            return turn_away(&mut stream, &mut cipher, &"You need the resource pack of this server to play here".into(), comp).await;
                        }
                        (pack_waits, configuration_sent) = (None, true);
                        if write_encrypted(&mut stream, &mut cipher, &hv.protocol_assets.finish_configuration).await.is_err() {
                            return;
                        }
                    }
                    config_sb::CLIENT_INFORMATION => {
                        let mut r = PacketReader::new(&payload);
                        language = PacketReader::new(&payload).read_str(16).ok();
                        if let Some((info, vd)) = read_client_info(&mut r) {
                            client_info = crate::vanilla::player_sync::ClientInfo { address: client_info.address, ..info };
                            client_vd = vd.clamp(2, hv.config.max_view_distance);
                        }
                    }
                    config_sb::FINISH_CONFIGURATION if configuration_sent => {
                        break;
                    }
                    config_sb::CUSTOM_PAYLOAD => {
                        let mut r = PacketReader::new(&payload);
                        if r.read_str(64).is_ok_and(|channel| channel == "minecraft:brand") {
                            brand = r.read_str(128).ok();
                        }
                    }
                    config_sb::COOKIE_RESPONSE => {
                        answers_cookies |= PacketReader::new(&payload).read_str(64).is_ok_and(|key| key == COOKIE);
                    }
                    _ => {}
                },
            },
            Ok(None) => {
                let read = read_decrypted(&mut stream, &mut cipher, &mut read_buf);
                let patience = if pack_waits.is_some() { PACK_BEAT } else { PRE_PLAY_TIMEOUT };
                match (tokio::time::timeout(patience, read).await, &mut pack_waits) {
                    (Ok(Ok(1..)), _) => {}
                    // Somebody reads the question, or the download takes its time.
                    (Err(_), Some(beats)) if *beats < PACK_BEATS => {
                        *beats += 1;
                        let comp = if compression_enabled { comp_cfg } else { None };
                        let beat = build_packet(config_cb::KEEP_ALIVE, comp, |w| w.write_i64(i64::from(*beats)));
                        if write_encrypted(&mut stream, &mut cipher, &beat).await.is_err() {
                            return;
                        }
                    }
                    _ => return,
                }
            }
            Err(e) => {
                debug!("pre-play decode error: {e}");
                return;
            }
        }
    }

    let Some(mut tenant) = tenant_opt else {
        return;
    };

    let mut fallback = None;
    // The transfer under way, and the Instance it began in.
    let mut request: Option<TransferRequest> = None;
    let mut origin: Option<String> = None;
    // Why the destination did not take the player in the end.
    let mut refusal: Option<(TransferError, &'static str)> = None;
    let mut replaced = session.replaced.subscribe();
    'session: loop {
        // Step 2: Enter Play state — bounded channel (256 packets; Phase 2 outer chunks always leave >=96 slots headroom!)
        // Never-dropping outbound queue (slow clients are disconnected, not desynchronised).
        let (tx, mut rx) = crate::net::packet_channel();
        let (requests, mut requested) = tokio::sync::mpsc::unbounded_channel::<TransferRequest>();
        let busy = Arc::new(AtomicBool::new(false));
        let control = hv.layout.as_ref().filter(|layout| layout.network).map(|_| Control { requests, busy: Arc::clone(&busy), session: Arc::clone(session) });
        let from = request.as_ref().filter(|_| refusal.is_none()).and_then(|_| origin.clone());
        let plan = match tenant.add_player(
            player_uuid,
            username.clone(),
            client_info,
            profile_props.clone(),
            client_vd,
            hv.config.max_view_distance,
            tx.clone(),
            control,
            from,
            // Whoever comes back is where they were.
            request.as_ref().filter(|_| refusal.is_none()).and_then(|r| r.at.as_ref()),
        ) {
            Ok(plan) => plan,
            Err((why, reason)) => {
                if let Some((source, hold)) = fallback.take() {
                    refusal = Some((why, reason));
                    tenant = source;
                    join_hold = Some(hold);
                    continue 'session;
                }
                let disc = encode_play_disconnect(
                    reason,
                    if compression_enabled { comp_cfg } else { None },
                );
                let _ = write_encrypted(&mut stream, &mut cipher, &disc).await;
                return;
            }
        };
        drop(join_hold.take());
        drop(fallback.take());
        let entity_id = plan.entity_id;
        let player_session = PlayerSession { hv: &hv, tenant: Arc::clone(&tenant), entity_id };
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
                return;
            }
        }

        // Phase 1 playable burst complete — release priority gate so background outer-ring streaming resumes!
        drop(phase1_guard.take());
        if let Some(request) = request.take() {
            let address = tenant.address().unwrap_or_default();
            if let Some((why, reason)) = refusal.take() {
                // The last places went while the client was on its way. It is back where it was.
                if request.answer.is_none() {
                    let _ = tx.try_send(encode_system_chat_text(&shown("instance", &say!("Could not switch Instance: {}", reason).error()), false, active_comp));
                }
                if request.answer.is_some() {
                    answer(request, Err(why), &tx, active_comp);
                }
            } else {
                if request.answer.is_none() {
                    let _ = tx.try_send(encode_system_chat_text(&shown("instance", &say!("Joined Instance {}", Name(&address))), false, active_comp));
                }
                tracing::info!(player = %username, instance = %address, "Player switched Instance");
                answer(request, Ok(Moved { to: address }), &tx, active_comp);
            }
        }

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
                    Ok(Some((play_sb::RESOURCE_PACK, payload))) => {
                        let mut r = PacketReader::new(&payload);
                        let action = r.read_uuid().and_then(|_| r.read_varint());
                        let Some(answer) = action.ok().and_then(crate::packs::State::of) else { continue };
                        session.pack.lock().state = answer;
                        if hv.layout.as_ref().and_then(|layout| layout.now().pack.clone()).is_some_and(|p| p.refuses(answer)) {
                            let why = encode_play_disconnect("You need the resource pack of this server to play here", active_comp);
                            let _ = write_encrypted(&mut stream, &mut cipher, &why).await;
                            return;
                        }
                    }
                    Ok(Some((pkt_id, payload))) => {
                        dispatch_play_packet(&hv, &tenant, entity_id, pkt_id, &payload);
                    }
                    Ok(None) => break,
                    Err(_) => {
                        return;
                    }
                }
            }
            if read_buf.is_empty() && read_buf.capacity() > 4096 {
                read_buf = BytesMut::with_capacity(512);
            }

            let mut wanted = None;
            tokio::select! {
                Some(new) = requested.recv() => wanted = Some(new),
                read_res = read_decrypted(&mut stream, &mut cipher, &mut read_buf) => {
                    match read_res {
                        Ok(0) | Err(_) => {
                            return;
                        }
                        Ok(_) => {}
                    }
                }
                () = async { let _ = replaced.wait_for(|replaced| *replaced).await; } => {
                    let reason = Text::tr("multiplayer.disconnect.duplicate_login", vec![]);
                    let _ = write_encrypted(&mut stream, &mut cipher, &encode_play_disconnect_text(&reason, active_comp)).await;
                    return;
                }
                maybe_pkt = rx.recv() => {
                    let Some(first) = maybe_pkt else {
                        return;
                    };
                    write_batch.clear();
                    write_batch.extend_from_slice(&first);
                    if rx.overflowed() {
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
                        return;
                    }
                    if write_batch.capacity() > 16_384 {
                        write_batch = Vec::with_capacity(1024);
                    }
                }
            }
            if let (Some(wanted), Some(layout)) = (wanted, &hv.layout) {
                // The one to go to may have come here.
                let here = |tenant: &TenantRuntime, at: &Arrival| {
                    let g = &mut *tenant.inner.lock();
                    tenant.bring_to(g, entity_id, at)
                };
                let (next_tenant, next_hold) = match admit(&hv, layout, &tenant, &wanted, player_uuid, &username, client_info.address).await {
                    Ok(next) => next,
                    Err(why) if wanted.closing => {
                        let reason = format!("{} was closed. {why}", tenant.address().unwrap_or_default());
                        let _ = write_encrypted(&mut stream, &mut cipher, &encode_play_disconnect(&reason, active_comp)).await;
                        return;
                    }
                    Err(why) => {
                        let result = match &wanted.at {
                            Some(at) if why == TransferError::AlreadyThere => here(&tenant, at),
                            _ => Err(why),
                        };
                        busy.store(false, Ordering::Release);
                        answer(wanted, result, &tx, active_comp);
                        continue;
                    }
                };
                // Everything that was said before the client goes on its way, such as an effect of the same click.
                write_batch.clear();
                while let Some(more) = rx.try_recv() {
                    write_batch.extend_from_slice(&more);
                }
                let written = write_encrypted(&mut stream, &mut cipher, &write_batch).await;
                if let Some(player) = tenant.inner.lock().players.get_mut(&entity_id) {
                    client_info = player.client;
                    player.leaves_to = next_tenant.address();
                }
                let switch = configure_transfer(
                    &mut stream, &mut cipher, &mut read_buf, &hv, active_comp, &mut client_info, &mut client_vd,
                );
                let switched = tokio::time::timeout(Duration::from_secs(30), switch).await;
                if written.is_err() || !matches!(switched, Ok(Ok(()))) {
                    if let Some(player) = tenant.inner.lock().players.get_mut(&entity_id) {
                        player.leaves_to = None;
                    }
                    answer(wanted, Err(TransferError::PlayerLeft), &tx, active_comp);
                    return;
                }
                fallback = hv.wake_for_join(&tenant.host);
                origin = tenant.address();
                drop(player_session);
                tenant = next_tenant;
                join_hold = Some(next_hold);
                phase1_guard = Some(Phase1Guard::enter(&hv));
                request = Some(wanted);
                continue 'session;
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
    // What counts as doing something, for `/setidletimeout`; moving does too, when it leads anywhere.
    if matches!(
        pkt_id,
        play_sb::PLAYER_ACTION
            | play_sb::USE_ITEM
            | play_sb::USE_ITEM_ON
            | play_sb::INTERACT
            | play_sb::SWING
            | play_sb::SET_CARRIED_ITEM
            | play_sb::CHAT
            | play_sb::CHAT_COMMAND
            | play_sb::CHAT_COMMAND_SIGNED
            | play_sb::PLAYER_INPUT
            | play_sb::PLAYER_COMMAND
            | play_sb::CLIENT_COMMAND
            | play_sb::CONTAINER_CLICK
            | play_sb::CONTAINER_BUTTON_CLICK
            | play_sb::PLACE_RECIPE
            | play_sb::SIGN_UPDATE
    ) {
        tenant.did_something(entity_id);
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
        play_sb::BUNDLE_ITEM_SELECTED => {
            let mut r = PacketReader::new(payload);
            if let (Ok(slot), Ok(index)) = (r.read_varint(), r.read_varint()) {
                tenant.handle_select_bundle_item(entity_id, slot, index);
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
                // Characters take up to 3 bytes each.
                let text = |r: &mut PacketReader, max: usize| r.read_str(max * 3).ok().filter(|s| s.encode_utf16().count() <= max);
                let pages = r.read_varint().ok().filter(|n| (0..=100).contains(n)).and_then(|n| (0..n).map(|_| text(&mut r, 1024)).collect());
                let title = match r.read_bool() {
                    Ok(true) => text(&mut r, 32).map(Some),
                    Ok(false) => Some(None),
                    Err(_) => None,
                };
                if let (Some(pages), Some(title)) = (pages, title) {
                    tenant.handle_edit_book(entity_id, slot, pages, title);
                }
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
                tenant.handle_move_vehicle(entity_id, [x, y, z], yaw, pitch);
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
        play_sb::CUSTOM_CLICK_ACTION => tenant.handle_custom_click(entity_id, payload),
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

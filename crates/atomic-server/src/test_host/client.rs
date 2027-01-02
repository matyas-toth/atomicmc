//! A player for tests: logs in over TCP like the game does, and remembers what it is shown.

use atomic_core::vanilla::nbt::{Tag, read_payload};
use atomic_protocol::ids::{config_cb, config_sb, handshake_sb, login_cb, login_sb, play_cb, play_sb};
use atomic_protocol::types::{BlockPos, PacketReader, PacketWriter, build_packet, try_decode_frame};
use atomic_protocol::{MC_VERSION, PROTOCOL_VERSION};
use bytes::BytesMut;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const COMPRESSION: usize = 256;

/// Something a player was told.
#[derive(Clone, Debug, Serialize)]
pub struct Message {
    /// `chat`, `action_bar`, `title`, `subtitle` or `kick`.
    pub kind: &'static str,
    pub text: String,
}

/// The list at the right edge, as the client has it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Sidebar {
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Default)]
struct Objective {
    title: String,
    scores: BTreeMap<String, (i32, Option<String>)>,
}

#[derive(Default)]
pub struct Seen {
    pub messages: Vec<Message>,
    /// How many Instances it has been in.
    pub logins: u32,
    pub closed: bool,
    /// Commands the client knows.
    pub commands: Vec<String>,
    /// The number and title of the open screen.
    pub window: Option<(i32, String)>,
    pub suggestions: BTreeMap<i32, Vec<String>>,
    /// Where each entity is, unless it is gone, and how often it was made.
    pub entities: BTreeMap<i32, (Option<[f64; 3]>, u32)>,
    /// What stands on text displays.
    pub texts: BTreeMap<i32, String>,
    /// Ticks in which displays go to a new place.
    pub glides: BTreeMap<i32, i32>,
    objectives: BTreeMap<String, Objective>,
    shown: String,
    /// Boss bars: their name, and how full they are.
    pub bars: BTreeMap<uuid::Uuid, (String, f32)>,
    /// The open dialog.
    pub dialog: Option<Tag>,
    /// Where the resource pack of the server is.
    pub pack: Option<String>,
    pong: i64,
    playing: bool,
}

impl Seen {
    pub fn sidebar(&self) -> Option<Sidebar> {
        let o = self.objectives.get(&self.shown)?;
        let mut lines: Vec<_> = o.scores.iter().collect();
        lines.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(b.0)));
        let line = |(who, (_, text)): (&String, &(i32, Option<String>))| text.clone().unwrap_or_else(|| who.clone());
        Some(Sidebar { title: o.title.clone(), lines: lines.into_iter().map(line).collect() })
    }
}

struct Shared {
    seen: Mutex<Seen>,
    news: Condvar,
    out: Mutex<TcpStream>,
    bare: bool,
}

pub struct Client {
    shared: Arc<Shared>,
    next: std::cell::Cell<i32>,
    /// Yaw and pitch of the last [`look`](Self::look).
    look: Mutex<[f32; 2]>,
}

impl Shared {
    fn send(&self, id: i32, write: impl FnOnce(&mut PacketWriter)) {
        let packet = build_packet(id, Some(COMPRESSION), write);
        // A connection that is gone is noticed when it is read.
        let _ = self.out.lock().expect("no panics").write_all(&packet);
    }
}

fn text(shared: &Shared, r: &mut PacketReader) -> Option<String> {
    let kind = r.read_u8().ok()?;
    let tag = read_payload(kind, r)?;
    if let Err(why) = readable(&tag) {
        // The game closes the connection as well.
        say(shared, "kick", Some(format!("The game cannot read {why} in {}", atomic_core::vanilla::nbt::to_snbt(&tag))));
        let _ = shared.out.lock().expect("no panics").shutdown(std::net::Shutdown::Both);
        return None;
    }
    Some(plain(&tag))
}

/// Whether the codecs of the game would take a component.
fn readable(t: &Tag) -> Result<(), String> {
    let c = match t {
        Tag::Compound(c) => c,
        Tag::List(l) if l.is_empty() => return Err("an empty list".into()),
        Tag::List(l) => return l.iter().try_for_each(readable),
        // A bare word or, among the arguments of a translation, a number.
        _ => return Ok(()),
    };
    // Lists of different things wrap the plain ones into a compound without a name.
    if !["text", "translate", "keybind", "score", "selector", "nbt", ""].iter().any(|k| c.get(k).is_some()) {
        return Err(format!("the part {}", atomic_core::vanilla::nbt::to_snbt(t)));
    }
    if let Some(color) = c.get("color").and_then(Tag::as_str) {
        let digits = color.strip_prefix('#');
        let hex = digits.is_some_and(|d| (1..=6).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_hexdigit()));
        const NAMES: &str = " black dark_blue dark_green dark_aqua dark_red dark_purple gold gray dark_gray blue green aqua red light_purple yellow white ";
        if !hex && !NAMES.contains(&format!(" {color} ")) {
            return Err(format!("the color {color:?}"));
        }
    }
    if let Some(Tag::Compound(click)) = c.get("click_event") {
        let part = |k: &str| click.get(k).and_then(Tag::as_str);
        if let Some(command) = part("command").filter(|s| s.chars().any(|c| c == '\u{a7}' || c < ' ' || c == '\u{7f}')) {
            return Err(format!("the command {command:?}"));
        }
        let bad = |u: &&str| !(u.starts_with("https://") || u.starts_with("http://")) || u.contains([' ', '"', '<', '>', '[', ']', '{', '}', '|', '\\', '^', '`']);
        if let Some(url) = part("url").filter(bad) {
            return Err(format!("the link {url:?}"));
        }
    }
    if let Some(Tag::Compound(hover)) = c.get("hover_event") {
        if let Some(value) = hover.get("value").filter(|_| hover.get("action").and_then(Tag::as_str) == Some("show_text")) {
            readable(value)?;
        }
    }
    ["extra", "with"].iter().filter_map(|k| c.get(k)).try_for_each(readable)
}

/// The words of a component. What the game would translate appears as `key(arguments)`.
fn plain(t: &Tag) -> String {
    let all = |l: &[Tag]| l.iter().map(plain).collect::<Vec<_>>();
    let c = match t {
        Tag::Compound(c) => c,
        Tag::List(l) => return all(l).concat(),
        Tag::String(s) => return s.clone(),
        other => return atomic_core::vanilla::nbt::to_snbt(other),
    };
    let part = |k: &str| c.get(k).and_then(Tag::as_str).unwrap_or_default().to_string();
    let list = |k: &str| if let Some(Tag::List(l)) = c.get(k) { all(l) } else { Vec::new() };
    let with = list("with");
    let with = if with.is_empty() { String::new() } else { format!("({})", with.join(", ")) };
    format!("{}{}{with}{}", part("text"), part("translate"), list("extra").concat())
}

fn information(w: &mut PacketWriter) {
    w.write_str("en_us");
    w.write_i8(2);
    w.write_varint(0);
    w.write_bool(true);
    w.write_u8(0x7F);
    w.write_varint(1);
    w.write_bool(false);
    w.write_bool(true);
    w.write_varint(0);
}

impl Client {
    /// Join, and return once the player is in the world.
    ///
    /// With `bare` it says nothing about itself, like the simplest bots.
    pub fn join(server: SocketAddr, name: &str, bare: bool) -> Result<Self, String> {
        let mut stream = TcpStream::connect(server).map_err(|e| e.to_string())?;
        let _ = stream.set_nodelay(true);
        let hello = build_packet(handshake_sb::INTENTION, None, |w| {
            w.write_varint(PROTOCOL_VERSION);
            w.write_str("localhost");
            w.write_u16(server.port());
            w.write_varint(2);
        });
        let login = build_packet(login_sb::HELLO, None, |w| {
            w.write_str(name);
            w.write_uuid(uuid::Uuid::nil());
        });
        stream.write_all(&hello).and_then(|()| stream.write_all(&login)).map_err(|e| e.to_string())?;
        let out = stream.try_clone().map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared { seen: Mutex::default(), news: Condvar::new(), out: Mutex::new(out), bare });
        let reader = Arc::clone(&shared);
        std::thread::spawn(move || {
            listen(&reader, stream);
            let mut seen = reader.seen.lock().expect("no panics");
            (seen.closed, seen.playing) = (true, false);
            reader.news.notify_all();
        });
        let client = Self { shared, next: std::cell::Cell::new(1), look: Mutex::default() };
        client.wait(Duration::from_secs(20), |seen| seen.playing || seen.closed);
        let seen = client.seen();
        if seen.closed {
            let why = seen.messages.last().map_or("the connection was closed", |m| &m.text).to_string();
            return Err(why);
        }
        if !seen.playing {
            return Err("the server did not let the player in within 20 seconds".into());
        }
        drop(seen);
        client.sync();
        Ok(client)
    }

    /// Whether the player is on the way from one Instance to another.
    pub fn travels(&self) -> bool {
        let seen = self.seen();
        !seen.closed && !seen.playing
    }

    pub fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.shared.seen.lock().expect("no panics")
    }

    /// What an open dialog says, and what its buttons are.
    pub fn dialog(&self) -> Option<(String, Vec<String>, Vec<String>)> {
        let seen = self.seen();
        let Some(Tag::Compound(d)) = &seen.dialog else { return None };
        let list = |k: &str, part: &str| -> Vec<String> {
            let Some(Tag::List(l)) = d.get(k) else { return Vec::new() };
            l.iter().filter_map(|t| t.as_compound()?.get(part).map(plain)).collect()
        };
        Some((d.get("title").map(plain).unwrap_or_default(), list("body", "contents"), list("actions", "label")))
    }

    /// Press a button of the open dialog, with answers in the form of SNBT.
    pub fn press(&self, button: &str, answers: &BTreeMap<String, serde_json::Value>) -> Result<(), String> {
        let d = self.seen().dialog.take();
        let Some(Tag::Compound(d)) = d else { return Err("No dialog is open".into()) };
        let Some(Tag::List(l)) = d.get("actions") else { return Err("The dialog has no buttons".into()) };
        let named = |t: &&Tag| t.as_compound().and_then(|c| c.get("label")).is_some_and(|l| plain(l).contains(button));
        let action = l.iter().find(named).and_then(|t| t.as_compound()?.get("action")?.as_compound().cloned());
        let action = action.ok_or_else(|| format!("There is no button {button:?}"))?;
        let Some(Tag::Compound(mut all)) = action.get("additions").cloned() else { return Err("It has no payload".into()) };
        for (name, value) in answers {
            all.put(name.clone(), match value {
                serde_json::Value::Bool(b) => Tag::Byte(i8::from(*b)),
                serde_json::Value::Number(n) => Tag::Float(n.as_f64().unwrap_or_default() as f32),
                other => Tag::String(other.as_str().unwrap_or_default().into()),
            });
        }
        let mut body = vec![10];
        Tag::Compound(all).write_payload(&mut body);
        self.act(play_sb::CUSTOM_CLICK_ACTION, |w| {
            w.write_str(action.get("id").and_then(Tag::as_str).unwrap_or_default());
            w.write_varint(body.len() as i32);
            w.write_bytes(&body);
        });
        Ok(())
    }

    /// Press and let go of the keys that move a player, a bit for each.
    pub fn keys(&self, keys: u8) {
        self.act(play_sb::PLAYER_INPUT, |w| w.write_u8(keys));
    }

    /// Returns whether it came true in time.
    fn wait(&self, limit: Duration, done: impl Fn(&Seen) -> bool) -> bool {
        let until = Instant::now() + limit;
        let mut seen = self.seen();
        while !done(&seen) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            seen = self.shared.news.wait_timeout(seen, left).expect("no panics").0;
        }
        true
    }

    /// Wait until the server has dealt with everything this client sent, and this client with the answers. When the
    /// player is on the way to another Instance, only until it arrives there.
    pub fn sync(&self) {
        let id = i64::from(self.number());
        let logins = {
            let seen = self.seen();
            if seen.closed || !seen.playing {
                return;
            }
            seen.logins
        };
        self.shared.send(play_sb::PING_REQUEST, |w| w.write_i64(id));
        self.wait(Duration::from_secs(5), |seen| seen.pong >= id || seen.closed || !seen.playing || seen.logins != logins);
    }

    fn number(&self) -> i32 {
        self.next.replace(self.next.get() + 1)
    }

    fn act(&self, id: i32, write: impl FnOnce(&mut PacketWriter)) {
        self.shared.send(id, write);
        self.sync();
    }

    pub fn command(&self, line: &str) {
        self.act(play_sb::CHAT_COMMAND, |w| w.write_str(line.strip_prefix('/').unwrap_or(line)));
    }

    pub fn chat(&self, message: &str) {
        self.act(play_sb::CHAT, |w| {
            w.write_str(message);
            w.write_i64(0);
            w.write_i64(0);
            w.write_bool(false);
            w.write_varint(0);
            (0..4).for_each(|_| w.write_u8(0));
        });
    }

    pub fn suggest(&self, line: &str) -> Vec<String> {
        let id = self.number();
        self.act(play_sb::COMMAND_SUGGESTION, |w| {
            w.write_varint(id);
            w.write_str(line);
        });
        self.seen().suggestions.remove(&id).unwrap_or_default()
    }

    pub fn hold(&self, slot: i16) {
        self.act(play_sb::SET_CARRIED_ITEM, |w| w.write_i16(slot));
    }

    pub fn use_item(&self, hand: i32) {
        let (sequence, look) = (self.number(), *self.look.lock().expect("no panics"));
        self.act(play_sb::USE_ITEM, |w| {
            w.write_varint(hand);
            w.write_varint(sequence);
            look.iter().for_each(|v| w.write_f32(*v));
        });
    }

    pub fn swing(&self) {
        self.act(play_sb::SWING, |w| w.write_varint(0));
    }

    pub fn use_block(&self, pos: BlockPos, face: i32, hand: i32) {
        let sequence = self.number();
        self.act(play_sb::USE_ITEM_ON, |w| {
            w.write_varint(hand);
            w.write_position(pos);
            w.write_varint(face);
            (0..3).for_each(|_| w.write_f32(0.5));
            w.write_bool(false);
            w.write_bool(false);
            w.write_varint(sequence);
        });
    }

    /// 0 begins to dig, 2 is done with it, 3 and 4 throw a stack or one item, 5 lets go of the use button.
    pub fn dig(&self, status: i32, pos: BlockPos) {
        let sequence = self.number();
        self.act(play_sb::PLAYER_ACTION, |w| {
            w.write_varint(status);
            w.write_position(pos);
            w.write_u8(1);
            w.write_varint(sequence);
        });
    }

    /// 0 uses an entity, 1 hits it.
    pub fn interact(&self, entity: i32, action: i32, sneak: bool) {
        self.act(play_sb::INTERACT, |w| {
            w.write_varint(entity);
            w.write_varint(action);
            if action == 0 {
                w.write_varint(0);
            }
            w.write_bool(sneak);
        });
    }

    pub fn click(&self, slot: i16, button: i8, mode: i32) {
        let window = self.seen().window.as_ref().map_or(0, |w| w.0);
        self.act(play_sb::CONTAINER_CLICK, |w| {
            w.write_varint(window);
            w.write_varint(0);
            w.write_i16(slot);
            w.write_i8(button);
            w.write_varint(mode);
            w.write_varint(0);
            w.write_bool(false);
        });
    }

    pub fn close_menu(&self) {
        let window = self.seen().window.take().map_or(0, |w| w.0);
        self.act(play_sb::CONTAINER_CLOSE, |w| w.write_varint(window));
    }

    pub fn move_to(&self, to: [f64; 3]) {
        self.act(play_sb::MOVE_PLAYER_POS, |w| {
            to.iter().for_each(|v| w.write_f64(*v));
            w.write_u8(1);
        });
    }

    pub fn look(&self, yaw: f32, pitch: f32) {
        *self.look.lock().expect("no panics") = [yaw, pitch];
        self.act(play_sb::MOVE_PLAYER_ROT, |w| {
            w.write_f32(yaw);
            w.write_f32(pitch);
            w.write_u8(1);
        });
    }

    pub fn respawn(&self) {
        self.act(play_sb::CLIENT_COMMAND, |w| w.write_varint(0));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.shared.out.lock().expect("no panics").shutdown(std::net::Shutdown::Both);
        // The server saves the player when it notices.
        self.wait(Duration::from_secs(5), |seen| seen.closed);
    }
}

#[derive(PartialEq)]
enum Stage {
    Login,
    Configuration,
    Play,
}

fn listen(shared: &Shared, mut stream: TcpStream) {
    let mut buffer = BytesMut::new();
    let mut chunk = vec![0; 1 << 16];
    let mut stage = Stage::Login;
    let mut compressed = false;
    loop {
        match try_decode_frame(&mut buffer, compressed) {
            Ok(Some((id, payload))) => {
                let mut r = PacketReader::new(&payload);
                let on = match stage {
                    Stage::Login => login(shared, id, &mut r, &mut stage, &mut compressed),
                    Stage::Configuration => configuration(shared, id, &mut r, &mut stage),
                    Stage::Play => play(shared, id, &mut r, &mut stage),
                };
                shared.news.notify_all();
                if on.is_none() {
                    return;
                }
            }
            Ok(None) => match stream.read(&mut chunk) {
                Ok(n @ 1..) => buffer.extend_from_slice(&chunk[..n]),
                _ => return,
            },
            Err(_) => return,
        }
    }
}

fn say(shared: &Shared, kind: &'static str, text: Option<String>) {
    if let Some(text) = text {
        shared.seen.lock().expect("no panics").messages.push(Message { kind, text });
    }
}

/// `None` ends the connection.
fn login(shared: &Shared, id: i32, r: &mut PacketReader, stage: &mut Stage, compressed: &mut bool) -> Option<()> {
    match id {
        login_cb::LOGIN_COMPRESSION => *compressed = true,
        login_cb::LOGIN_FINISHED => {
            shared.send(login_sb::LOGIN_ACKNOWLEDGED, |_| {});
            if !shared.bare {
                shared.send(config_sb::CUSTOM_PAYLOAD, |w| ["minecraft:brand", "vanilla"].iter().for_each(|s| w.write_str(s)));
                shared.send(config_sb::CLIENT_INFORMATION, information);
            }
            *stage = Stage::Configuration;
        }
        login_cb::LOGIN_DISCONNECT => {
            say(shared, "kick", r.read_str(262_144).ok());
            return None;
        }
        _ => {}
    }
    Some(())
}

fn configuration(shared: &Shared, id: i32, r: &mut PacketReader, stage: &mut Stage) -> Option<()> {
    match id {
        config_cb::COOKIE_REQUEST if !shared.bare => {
            let key = r.read_str(32767).ok()?;
            shared.send(config_sb::COOKIE_RESPONSE, |w| {
                w.write_str(&key);
                w.write_bool(false);
            });
        }
        config_cb::SELECT_KNOWN_PACKS if shared.bare => shared.send(config_sb::SELECT_KNOWN_PACKS, |w| w.write_varint(0)),
        config_cb::SELECT_KNOWN_PACKS => shared.send(config_sb::SELECT_KNOWN_PACKS, |w| {
            w.write_varint(1);
            ["minecraft", "core", MC_VERSION].iter().for_each(|s| w.write_str(s));
        }),
        config_cb::KEEP_ALIVE => {
            let id = r.read_i64().ok()?;
            shared.send(config_sb::KEEP_ALIVE, |w| w.write_i64(id));
        }
        config_cb::RESOURCE_PACK_PUSH => {
            let id = r.read_uuid().ok()?;
            shared.seen.lock().expect("no panics").pack = Some(r.read_str(32767).ok()?);
            for action in [3, 4, 0] {
                shared.send(config_sb::RESOURCE_PACK, |w| {
                    w.write_uuid(id);
                    w.write_varint(action);
                });
            }
        }
        config_cb::FINISH_CONFIGURATION => {
            shared.send(config_sb::FINISH_CONFIGURATION, |_| {});
            *stage = Stage::Play;
        }
        config_cb::DISCONNECT => {
            say(shared, "kick", text(shared, r));
            return None;
        }
        _ => {}
    }
    Some(())
}

fn play(shared: &Shared, id: i32, r: &mut PacketReader, stage: &mut Stage) -> Option<()> {
    let seen = || shared.seen.lock().expect("no panics");
    match id {
        play_cb::LOGIN => {
            shared.send(play_sb::PLAYER_LOADED, |_| {});
            let mut seen = seen();
            seen.logins += 1;
            seen.playing = true;
            seen.window = None;
            // As `Gui.onDisconnected` does, which also runs on the way to another Instance.
            seen.bars.clear();
            seen.dialog = None;
            seen.objectives.clear();
            seen.shown.clear();
        }
        play_cb::START_CONFIGURATION => {
            seen().playing = false;
            shared.send(play_sb::CONFIGURATION_ACKNOWLEDGED, |_| {});
            *stage = Stage::Configuration;
        }
        play_cb::ADD_ENTITY => {
            let id = r.read_varint().ok()?;
            r.read_uuid().ok()?;
            r.read_varint().ok()?;
            let at = [r.read_f64().ok()?, r.read_f64().ok()?, r.read_f64().ok()?];
            let mut seen = seen();
            let one = seen.entities.entry(id).or_default();
            *one = (Some(at), one.1 + 1);
        }
        play_cb::SET_ENTITY_DATA => {
            let id = r.read_varint().ok()?;
            while let Ok(index @ 0..=0xFE) = r.read_u8() {
                match r.read_varint().ok()? {
                    0 | 8 => drop(r.read_u8().ok()?),
                    1 => {
                        let value = r.read_varint().ok()?;
                        if index == 10 {
                            seen().glides.insert(id, value);
                        }
                    }
                    3 => drop(r.read_f32().ok()?),
                    33 => (0..3).try_for_each(|_| r.read_f32().ok().map(drop))?,
                    34 => (0..4).try_for_each(|_| r.read_f32().ok().map(drop))?,
                    5 => {
                        let text = text(shared, r)?;
                        if index == 23 {
                            seen().texts.insert(id, text);
                        }
                    }
                    // Displays have nothing else.
                    _ => break,
                }
            }
        }
        play_cb::MOVE_ENTITY_POS | play_cb::MOVE_ENTITY_POS_ROT => {
            let id = r.read_varint().ok()?;
            let by = [r.read_i16().ok()?, r.read_i16().ok()?, r.read_i16().ok()?];
            if let Some((Some(at), _)) = seen().entities.get_mut(&id) {
                (0..3).for_each(|i| at[i] = ((at[i] * 4096.0).round() + f64::from(by[i])) / 4096.0);
            }
        }
        play_cb::ENTITY_POSITION_SYNC | play_cb::TELEPORT_ENTITY => {
            let id = r.read_varint().ok()?;
            let to = [r.read_f64().ok()?, r.read_f64().ok()?, r.read_f64().ok()?];
            if let Some((Some(at), _)) = seen().entities.get_mut(&id) {
                *at = to;
            }
        }
        play_cb::REMOVE_ENTITIES => {
            for _ in 0..r.read_varint().ok()? {
                let id = r.read_varint().ok()?;
                let mut seen = seen();
                seen.texts.remove(&id);
                if let Some(one) = seen.entities.get_mut(&id) {
                    one.0 = None;
                }
            }
        }
        play_cb::KEEP_ALIVE => {
            let id = r.read_i64().ok()?;
            shared.send(play_sb::KEEP_ALIVE, |w| w.write_i64(id));
        }
        play_cb::PLAYER_POSITION => {
            let id = r.read_varint().ok()?;
            shared.send(play_sb::ACCEPT_TELEPORTATION, |w| w.write_varint(id));
        }
        play_cb::CHUNK_BATCH_FINISHED => shared.send(play_sb::CHUNK_BATCH_RECEIVED, |w| w.write_f32(64.0)),
        play_cb::PONG_RESPONSE => seen().pong = r.read_i64().ok()?,
        play_cb::SYSTEM_CHAT => {
            let text = text(shared, r);
            say(shared, if r.read_bool().unwrap_or(false) { "action_bar" } else { "chat" }, text);
        }
        play_cb::PLAYER_CHAT => {
            r.read_varint().ok()?;
            r.read_uuid().ok()?;
            r.read_varint().ok()?;
            r.read_bool().ok()?;
            let message = r.read_str(256).ok()?;
            r.read_i64().ok()?;
            r.read_i64().ok()?;
            r.read_varint().ok()?;
            r.read_bool().ok()?;
            r.read_varint().ok()?;
            r.read_varint().ok()?;
            let name = text(shared, r).unwrap_or_default();
            say(shared, "chat", Some(format!("<{name}> {message}")));
        }
        play_cb::DISGUISED_CHAT => {
            let message = text(shared, r)?;
            r.read_varint().ok()?;
            let name = text(shared, r)?;
            say(shared, "chat", Some(format!("<{name}> {message}")));
        }
        play_cb::TAB_LIST => {
            text(shared, r)?;
            text(shared, r)?;
        }
        play_cb::BOSS_EVENT => {
            let id = r.read_uuid().ok()?;
            let what = r.read_varint().ok()?;
            // Only a new bar and a new name have a text.
            let title = if matches!(what, 0 | 3) { Some(text(shared, r)?) } else { None };
            let mut seen = seen();
            match (what, title) {
                (1, _) => drop(seen.bars.remove(&id)),
                (2, _) => seen.bars.entry(id).or_default().1 = r.read_f32().ok()?,
                (0, Some(title)) => drop(seen.bars.insert(id, (title, r.read_f32().ok()?))),
                (3, Some(title)) => seen.bars.entry(id).or_default().0 = title,
                _ => {}
            }
        }
        play_cb::CLEAR_DIALOG => seen().dialog = None,
        play_cb::SHOW_DIALOG => {
            if r.read_varint().ok()? == 0 {
                let kind = r.read_u8().ok()?;
                seen().dialog = read_payload(kind, r);
            }
        }
        play_cb::SET_TITLE_TEXT => say(shared, "title", text(shared, r)),
        play_cb::SET_SUBTITLE_TEXT => say(shared, "subtitle", text(shared, r)),
        play_cb::DISCONNECT => {
            say(shared, "kick", text(shared, r));
            return None;
        }
        play_cb::OPEN_SCREEN => {
            let id = r.read_varint().ok()?;
            r.read_varint().ok()?;
            seen().window = Some((id, text(shared, r).unwrap_or_default()));
        }
        play_cb::CONTAINER_CLOSE => seen().window = None,
        play_cb::COMMANDS => {
            let nodes = atomic_core::vanilla::brigadier::root_names(&r.read_bytes(r.remaining()).ok()?[..]);
            seen().commands = nodes;
        }
        play_cb::COMMAND_SUGGESTIONS => {
            let id = r.read_varint().ok()?;
            r.read_varint().ok()?;
            r.read_varint().ok()?;
            let mut list = Vec::new();
            for _ in 0..r.read_varint().ok()? {
                list.push(r.read_str(32767).ok()?);
                if r.read_bool().ok()? {
                    text(shared, r)?;
                }
            }
            seen().suggestions.insert(id, list);
        }
        play_cb::SET_OBJECTIVE => {
            let name = r.read_str(32767).ok()?;
            let method = r.read_u8().ok()?;
            let title = if method == 1 { None } else { text(shared, r) };
            let mut seen = seen();
            match title {
                None => drop(seen.objectives.remove(&name)),
                Some(title) => seen.objectives.entry(name).or_default().title = title,
            }
        }
        play_cb::SET_DISPLAY_OBJECTIVE => {
            let slot = r.read_varint().ok()?;
            let name = r.read_str(32767).ok()?;
            if slot == 1 {
                seen().shown = name;
            }
        }
        play_cb::SET_SCORE => {
            let (who, name) = (r.read_str(32767).ok()?, r.read_str(32767).ok()?);
            let value = r.read_varint().ok()?;
            let shown = if r.read_bool().ok()? { text(shared, r) } else { None };
            seen().objectives.entry(name).or_default().scores.insert(who, (value, shown));
        }
        play_cb::RESET_SCORE => {
            let who = r.read_str(32767).ok()?;
            let name = if r.read_bool().ok()? { Some(r.read_str(32767).ok()?) } else { None };
            for (n, o) in &mut seen().objectives {
                if name.as_ref().is_none_or(|name| name == n) {
                    o.scores.remove(&who);
                }
            }
        }
        _ => {}
    }
    Some(())
}

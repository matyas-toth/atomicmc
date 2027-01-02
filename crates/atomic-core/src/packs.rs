//! The resource pack of the server: put together from the folders in `packs/`, kept in memory, and handed out over HTTP on
//! the port of the game, so that nobody has to host it somewhere.

use crate::conn::LiveSession;
use atomic_protocol::ids::{config_cb, play_cb};
use atomic_protocol::text::Text;
use atomic_protocol::types::build_packet;
use bytes::Bytes;
use flate2::{Compression, Crc, write::DeflateEncoder};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

pub const FOLDER: &str = "packs";
/// Clients take no larger one.
const MOST: usize = 250 << 20;
/// The same for every pack, so that a new one takes the place of the last one.
const ID: Uuid = Uuid::from_u128(0x6174_6f6d_6963_4000_8000_0000_0070_6163);

/// `[resource_pack]` in `server.toml` or `network.toml`.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Who does not want it cannot play.
    pub required: bool,
    /// What the client says when it asks for it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    /// Where the finished file is, if it is not to come from the server itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The address players reach the server at, if it is not the one they typed, such as behind a proxy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { required: true, prompt: String::new(), url: None, address: None }
    }
}

pub struct Pack {
    zip: Bytes,
    pub sha1: String,
    pub files: usize,
    settings: Settings,
}

impl std::fmt::Display for Pack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} files, {} KiB, {}", self.files, self.zip.len().div_ceil(1024), &self.sha1[..8])
    }
}

/// What a connection has to do with the pack.
#[derive(Default)]
pub struct Offer {
    /// Host and port the client has typed.
    pub address: String,
    /// The pack it was told of last.
    pub sent: Option<String>,
    pub state: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    None,
    Asked,
    Loaded,
    Declined,
    Failed,
}

impl State {
    /// `ServerboundResourcePackPacket.Action`; `None` while the client is still at it.
    pub fn of(action: i32) -> Option<Self> {
        match action {
            0 => Some(Self::Loaded),
            1 => Some(Self::Declined),
            3 | 4 => None,
            _ => Some(Self::Failed),
        }
    }
}

impl Pack {
    fn link(&self, address: &str) -> String {
        if let Some(url) = &self.settings.url {
            return url.clone();
        }
        format!("http://{}/pack/{}.zip", self.settings.address.as_deref().unwrap_or(address), self.sha1)
    }

    /// The packet that tells a client of it, while it plays or before that.
    pub fn offer(&self, to: &LiveSession, playing: bool, comp: Option<usize>) -> Bytes {
        let mut offer = to.pack.lock();
        (offer.sent, offer.state) = (Some(self.sha1.clone()), State::Asked);
        build_packet(if playing { play_cb::RESOURCE_PACK_PUSH } else { config_cb::RESOURCE_PACK_PUSH }, comp, |w| {
            w.write_uuid(ID);
            w.write_str(&self.link(&offer.address));
            w.write_str(&self.sha1);
            w.write_bool(self.settings.required);
            w.write_bool(!self.settings.prompt.is_empty());
            if !self.settings.prompt.is_empty() {
                Text::lit(self.settings.prompt.clone()).write_nbt(w);
            }
        })
    }

    /// Whether somebody has to go because of their answer.
    pub fn refuses(&self, state: State) -> bool {
        self.settings.required && state == State::Declined
    }
}

/// How a client writes the address of a server, with a port behind it.
pub fn address(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// All files of a folder, by their path with `/`.
fn walk(folder: &Path, at: &str, out: &mut BTreeMap<String, PathBuf>) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("{}: {e}", folder.display());
    for entry in std::fs::read_dir(folder).map_err(bad)? {
        let entry = entry.map_err(bad)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "Thumbs.db" {
            continue;
        }
        let path = if at.is_empty() { name } else { format!("{at}/{name}") };
        if entry.file_type().map_err(bad)?.is_dir() {
            walk(&entry.path(), &path, out)?;
        } else {
            out.insert(path, entry.path());
        }
    }
    Ok(())
}

/// Which list or table of a file is put together when several packs have it. `None` if the last one wins.
fn joins(path: &str) -> Option<Option<&'static str>> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts[..] {
        ["assets", _, "font", ..] if path.ends_with(".json") => Some(Some("providers")),
        ["assets", _, "atlases", ..] if path.ends_with(".json") => Some(Some("sources")),
        ["assets", _, "lang", _] | ["assets", _, "sounds.json"] => Some(None),
        _ => None,
    }
}

fn join(list: Option<&str>, old: Value, new: Value) -> Value {
    let (Value::Object(mut all), Value::Object(new)) = (old, new) else { return Value::Null };
    for (key, value) in new {
        match (all.get_mut(&key), value) {
            (Some(Value::Array(old)), Value::Array(new)) if list == Some(key.as_str()) => old.extend(new),
            (_, value) => drop(all.insert(key, value)),
        }
    }
    Value::Object(all)
}

/// Every file of the finished pack. Folders count in the order of their names, and later ones more than earlier ones.
fn put_together(folders: &[PathBuf]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut joined: BTreeMap<String, Value> = BTreeMap::new();
    for folder in folders {
        let mut files = BTreeMap::new();
        walk(folder, "", &mut files)?;
        for (path, file) in files {
            if !path.starts_with("assets/") && !matches!(path.as_str(), "pack.mcmeta" | "pack.png") {
                continue;
            }
            let bad = |why: String| format!("{}: {why}", file.display());
            if path.starts_with("assets/")
                && !path.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"/._-".contains(&b))
            {
                return Err(bad("clients only take names of lower case letters, digits, - and _".into()));
            }
            let bytes = std::fs::read(&file).map_err(|e| bad(e.to_string()))?;
            if path.ends_with(".json") || path.ends_with(".mcmeta") {
                let value: Value = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
                if let Some(list) = joins(&path) {
                    let all = joined.remove(&path).map_or(value.clone(), |old| join(list, old, value));
                    joined.insert(path, all);
                    continue;
                }
                out.insert(path, value.to_string().into_bytes());
            } else {
                out.insert(path, bytes);
            }
        }
    }
    out.extend(joined.into_iter().map(|(path, value)| (path, value.to_string().into_bytes())));
    if out.keys().any(|k| k.starts_with("assets/")) && !out.contains_key("pack.mcmeta") {
        // 64 is 1.21.8. Newer clients, which come through a proxy, want to know how far it goes.
        let about = json!({ "pack": {
            "description": "", "pack_format": 64, "supported_formats": [46, 9999], "min_format": 46, "max_format": 9999,
        } });
        out.insert("pack.mcmeta".into(), about.to_string().into_bytes());
    }
    Ok(out)
}

/// The same bytes for the same files, so that clients keep a pack that did not change.
fn zip(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let mut crc = Crc::new();
        crc.update(data);
        let packed = (!name.ends_with(".png") && !name.ends_with(".ogg")).then(|| {
            let mut e = DeflateEncoder::new(Vec::new(), Compression::default());
            e.write_all(data).and_then(|()| e.finish()).unwrap_or_default()
        });
        let packed = packed.filter(|p| !p.is_empty() && p.len() < data.len());
        let (method, body) = packed.as_ref().map_or((0u16, data), |p| (8, p));
        let mut about = Vec::new();
        for v in [20u16, 0x0800, method, 0, 0x21] {
            about.extend(v.to_le_bytes());
        }
        for v in [crc.sum(), body.len() as u32, data.len() as u32] {
            about.extend(v.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend(0u16.to_le_bytes());
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&about);
        list.extend([0u8; 10]);
        list.extend((out.len() as u32).to_le_bytes());
        list.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(about);
        out.extend(name.as_bytes());
        out.extend(body);
    }
    let (at, count) = (out.len() as u32, (files.len() as u16).to_le_bytes());
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count);
    out.extend(count);
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// What tells whether anything in the folders is different: path, size and time of every file.
type Print = Vec<(String, u64, Option<SystemTime>)>;

fn print(folders: &[PathBuf]) -> Result<Print, String> {
    let mut all = BTreeMap::new();
    for folder in folders {
        walk(folder, &folder.to_string_lossy(), &mut all)?;
    }
    let one = |(name, path): (String, PathBuf)| {
        let about = std::fs::metadata(path).ok();
        (name, about.as_ref().map_or(0, |a| a.len()), about.and_then(|a| a.modified().ok()))
    };
    Ok(all.into_iter().map(one).collect())
}

/// The pack of a server, or `None` if there is nothing in `packs/`.
pub fn load(root: &Path, settings: &Settings) -> Result<Option<Arc<Pack>>, String> {
    static LAST: Mutex<Option<(Print, Bytes, String, usize)>> = Mutex::new(None);
    let folder = root.join(FOLDER);
    let Ok(entries) = std::fs::read_dir(&folder) else { return Ok(None) };
    let mut folders: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path()).filter(|p| p.is_dir())).collect();
    folders.sort();
    let now = print(&folders)?;
    if now.is_empty() {
        return Ok(None);
    }
    let mut last = LAST.lock();
    if last.as_ref().is_none_or(|l| l.0 != now) {
        let files = put_together(&folders)?;
        if files.len() > usize::from(u16::MAX) {
            return Err(format!("{}: a pack has at most 65535 files", folder.display()));
        }
        let zip = zip(&files);
        if zip.len() > MOST {
            return Err(format!(
                "{}: the pack has {} MiB, and clients take at most 250",
                folder.display(),
                zip.len() >> 20
            ));
        }
        let sha1 = Sha1::digest(&zip).iter().map(|b| format!("{b:02x}")).collect();
        *last = Some((now, zip.into(), sha1, files.len()));
    }
    let (_, zip, sha1, files) = last.as_ref().expect("made above");
    Ok(Some(Arc::new(Pack { zip: zip.clone(), sha1: sha1.clone(), files: *files, settings: settings.clone() })))
}

/// Answer somebody who speaks HTTP on the port of the game. There is nothing here but the pack.
pub async fn serve(stream: &mut TcpStream, begun: &[u8], pack: Option<Arc<Pack>>) {
    let mut request = begun.to_vec();
    let all = async {
        while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 8192 {
            if !matches!(stream.read_buf(&mut request).await, Ok(1..)) {
                return false;
            }
        }
        true
    };
    if !tokio::time::timeout(Duration::from_secs(10), all).await.unwrap_or(false) {
        return;
    }
    let path = request.split(|b| *b == b' ').nth(1).unwrap_or_default();
    // The second one is for people, who cannot know the checksum: the file to put somewhere else with `url`.
    let found = pack.filter(|p| path == format!("/pack/{}.zip", p.sha1).as_bytes() || path == b"/pack.zip");
    let (status, body) = found.map_or(("404 Not Found", Bytes::new()), |p| ("200 OK", p.zip.clone()));
    let cache = if path == b"/pack.zip" { "no-cache" } else { "max-age=31536000" };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    for piece in body.chunks(64 * 1024) {
        // Slow is fine, standing still is not.
        if !matches!(tokio::time::timeout(Duration::from_secs(30), stream.write_all(piece)).await, Ok(Ok(()))) {
            return;
        }
        crate::usage::sent(piece.len());
    }
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn packs_are_put_together() {
        let root = std::env::temp_dir().join(format!("atomic-packs-{}", Uuid::new_v4()));
        assert!(load(&root, &Settings::default()).unwrap().is_none());
        write(&root, "packs/a/assets/minecraft/font/default.json", r#"{"providers":[{"type":"a"}]}"#);
        write(&root, "packs/b/assets/minecraft/font/default.json", r#"{"providers":[{"type":"b"}]}"#);
        write(&root, "packs/a/assets/x/lang/en_us.json", r#"{"one":"1","two":"2"}"#);
        write(&root, "packs/b/assets/x/lang/en_us.json", r#"{"two":"zwei"}"#);
        write(&root, "packs/a/assets/x/items/a.json", r#"{"model":1}"#);
        write(&root, "packs/b/assets/x/items/a.json", r#"{"model":2}"#);
        write(&root, "packs/a/notes.txt", "not for clients");
        let files = put_together(&[root.join("packs/a"), root.join("packs/b")]).unwrap();
        let text = |path: &str| String::from_utf8(files[path].clone()).unwrap();
        assert_eq!(text("assets/minecraft/font/default.json"), r#"{"providers":[{"type":"a"},{"type":"b"}]}"#);
        assert_eq!(text("assets/x/lang/en_us.json"), r#"{"one":"1","two":"zwei"}"#);
        assert_eq!(text("assets/x/items/a.json"), r#"{"model":2}"#);
        assert!(files.contains_key("pack.mcmeta") && !files.contains_key("notes.txt"));

        let one = load(&root, &Settings::default()).unwrap().unwrap();
        let again = load(&root, &Settings::default()).unwrap().unwrap();
        assert_eq!((one.sha1.as_str(), one.files), (again.sha1.as_str(), 4));
        assert_eq!(one.link("play.example.com:25565"), format!("http://play.example.com:25565/pack/{}.zip", one.sha1));
        write(&root, "packs/b/assets/x/items/B.json", "{}");
        assert!(load(&root, &Settings::default()).err().unwrap().contains("lower case"));
        std::fs::remove_file(root.join("packs/b/assets/x/items/B.json")).unwrap();
        write(&root, "packs/b/assets/x/items/b.json", "{");
        assert!(load(&root, &Settings::default()).err().unwrap().contains("b.json"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn addresses_have_a_port() {
        assert_eq!(address("play.example.com", 25565), "play.example.com:25565");
        assert_eq!(address("::1", 1), "[::1]:1");
    }

    #[test]
    fn nothing_but_tables_is_joined() {
        assert_eq!(join(None, json!({"a": 1}), json!({"b": 2})), json!({"a": 1, "b": 2}));
        assert_eq!(join(None, json!({}), json!([])), Value::Null);
    }
}

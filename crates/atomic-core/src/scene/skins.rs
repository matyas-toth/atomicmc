//! Skins for NPCs and players. Clients only show those that Mojang has signed: the ones of players as they are, and
//! images after mineskin.org has put them on an account. What was found once stays in `state/skins`.

use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Everybody sees their own skin.
pub const VIEWER: &str = "viewer";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skin {
    /// The name or address it was made from, for whoever looks into the folder.
    pub from: String,
    pub value: String,
    pub signature: String,
    /// When it was found, in seconds since 1970. Older files do not say.
    #[serde(default)]
    pub at: u64,
}

/// Which skin is good enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// Any that was found before.
    Known,
    /// Not older than this, for players who come in. An older one is better than none, and nobody is asked while those
    /// who know do not answer.
    Within(Duration),
    /// Not older than [`RECENT`], for players who choose one. Otherwise the one there is now.
    Recent,
    /// The one there is now.
    Anew,
}

type Done = Box<dyn FnOnce(Result<Arc<Skin>, String>) + Send>;

struct Job {
    file: PathBuf,
    source: String,
    slim: bool,
    want: Want,
}

static KNOWN: LazyLock<Mutex<FxHashMap<PathBuf, Arc<Skin>>>> = LazyLock::new(Mutex::default);
static JOBS: LazyLock<Mutex<Option<UnboundedSender<(Job, Done)>>>> = LazyLock::new(Mutex::default);

/// Many players who choose the same skin ask Mojang once.
const RECENT: Duration = Duration::from_secs(300);
/// What is wrong is not asked for again so soon.
const PATIENCE: Duration = Duration::from_secs(300);
/// So long nobody is asked for those who come in, after there was no good answer.
const PAUSE: Duration = Duration::from_secs(60);
/// How many names are asked for at the same time. Images come one after the other, because mineskin.org does not like
/// haste.
const NAMES_AT_ONCE: usize = 8;

/// Whether this can be a skin.
pub fn check(v: &str) -> Result<String, String> {
    let name = (1..=16).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let address =
        (v.starts_with("https://") || v.starts_with("http://")) && v.len() <= 1000 && !v.contains(char::is_whitespace);
    if name || address {
        Ok(v.into())
    } else {
        Err(format!(
            "A skin is the name of a player, the address of an image such as https://…/skin.png, or {VIEWER}, not {v}"
        ))
    }
}

pub fn is_address(source: &str) -> bool {
    source.contains("://")
}

fn file(root: &Path, source: &str, slim: bool) -> PathBuf {
    let key = if is_address(source) { format!("{source}\n{slim}") } else { source.to_ascii_lowercase() };
    root.join("state/skins").join(format!("{:016x}.json", xxhash_rust::xxh3::xxh3_64(key.as_bytes())))
}

fn look_up(file: &Path) -> Option<Arc<Skin>> {
    if let Some(skin) = KNOWN.lock().get(file) {
        return Some(skin.clone());
    }
    let skin: Arc<Skin> = Arc::new(serde_json::from_slice(&std::fs::read(file).ok()?).ok()?);
    KNOWN.lock().insert(file.into(), skin.clone());
    Some(skin)
}

/// A skin that was found before.
pub fn known(root: &Path, source: &str, slim: bool) -> Option<Arc<Skin>> {
    look_up(&file(root, source, slim))
}

/// What those who look for skins share.
struct Finder {
    client: reqwest::Client,
    names: Semaphore,
    images: Semaphore,
    failed: Mutex<FxHashMap<PathBuf, (Instant, String)>>,
    /// Until when those who know names are left alone.
    paused: Mutex<Option<Instant>>,
}

impl Finder {
    fn new() -> reqwest::Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .user_agent(concat!("AtomicMC/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let (names, images) = (Semaphore::new(NAMES_AT_ONCE), Semaphore::new(1));
        Ok(Self { client, names, images, failed: Mutex::default(), paused: Mutex::default() })
    }

    /// What is known already, if that is enough.
    fn at_hand(&self, job: &Job) -> Option<Result<Arc<Skin>, String>> {
        let known = look_up(&job.file);
        let fresh = |age: Duration| {
            known.as_ref().is_some_and(|k| crate::panel::now_epoch().saturating_sub(k.at) <= age.as_secs())
        };
        let enough = match job.want {
            Want::Known => true,
            Want::Within(age) => fresh(age),
            Want::Recent if fresh(RECENT) => true,
            Want::Recent => return None,
            Want::Anew => return None,
        };
        if let Some(skin) = known.clone().filter(|_| enough) {
            return Some(Ok(skin));
        }
        let failed = self.failed.lock().get(&job.file).filter(|f| f.0.elapsed() < PATIENCE).map(|f| f.1.clone());
        let paused = || {
            let paused = matches!(job.want, Want::Within(_)) && self.paused.lock().is_some_and(|p| p > Instant::now());
            paused.then(|| "nobody is asked right now, because there was no good answer a moment ago".into())
        };
        let why = failed.or_else(paused)?;
        Some(known.ok_or(why))
    }

    async fn find(&self, job: &Job) -> Result<Arc<Skin>, String> {
        let image = is_address(&job.source);
        let _turn = if image { &self.images } else { &self.names }.acquire().await;
        if let Some(found) = self.at_hand(job) {
            return found;
        }
        let asked = if image {
            ask_mineskin(&self.client, &job.source, job.slim).await.map_err(Trouble::Here)
        } else {
            ask_mojang(&self.client, &job.source).await
        };
        match asked {
            Ok((value, signature)) => {
                let skin = Arc::new(Skin { from: job.source.clone(), value, signature, at: crate::panel::now_epoch() });
                if let Err(why) = write(&job.file, &skin) {
                    tracing::error!("Could not keep a skin in {}: {why}", job.file.display());
                }
                KNOWN.lock().insert(job.file.clone(), skin.clone());
                self.failed.lock().remove(&job.file);
                Ok(skin)
            }
            Err(trouble) => {
                let why = match trouble {
                    Trouble::Here(why) => why,
                    Trouble::Everywhere(why) => {
                        *self.paused.lock() = Some(Instant::now() + PAUSE);
                        why
                    }
                };
                let mut failed = self.failed.lock();
                failed.retain(|_, f| f.0.elapsed() < PATIENCE);
                failed.insert(job.file.clone(), (Instant::now(), why.clone()));
                // Somebody who comes in rather wears what they wore last time.
                let old = look_up(&job.file).filter(|_| matches!(job.want, Want::Within(_)));
                old.ok_or(why)
            }
        }
    }
}

/// What went wrong: only with this one, or with all of them.
enum Trouble {
    Here(String),
    Everywhere(String),
}

pub(crate) fn write(file: &Path, skin: &Skin) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(skin).map_err(|e| e.to_string())?;
    crate::disk::replace(file, &text).map_err(|e| e.to_string())
}

/// Find a skin beside the game.
pub fn find(root: &Path, source: &str, slim: bool, want: Want, done: Done) {
    let job = Job { file: file(root, source, slim), source: source.into(), slim, want };
    let mut jobs = JOBS.lock();
    let sender = jobs.get_or_insert_with(|| {
        let (sender, mut work) = unbounded_channel::<(Job, Done)>();
        let run = move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            let (runtime, finder) = match (runtime, Finder::new()) {
                (Ok(runtime), Ok(finder)) => (runtime, Arc::new(finder)),
                _ => {
                    while let Some((job, done)) = work.blocking_recv() {
                        done(look_up(&job.file).ok_or_else(|| "there is no way into the internet".into()));
                    }
                    return;
                }
            };
            runtime.block_on(async move {
                while let Some((job, done)) = work.recv().await {
                    if let Some(found) = finder.at_hand(&job) {
                        done(found);
                        continue;
                    }
                    let finder = finder.clone();
                    tokio::spawn(async move {
                        let found = finder.find(&job).await;
                        done(found);
                    });
                }
            });
        };
        if let Err(e) = std::thread::Builder::new().name("atomic-skins".into()).spawn(run) {
            tracing::error!("Could not start a thread to find skins: {e}");
        }
        sender
    });
    let _ = sender.send((job, done));
}

/// Where to ask; another address is for tests and for those who have such a service of their own.
fn service(variable: &str, usual: &str) -> String {
    std::env::var(variable)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| usual.into())
        .trim_end_matches('/')
        .to_string()
}

#[derive(Deserialize)]
struct Profile {
    id: String,
    #[serde(default)]
    properties: Vec<Property>,
}

#[derive(Deserialize)]
struct Property {
    name: String,
    value: String,
    signature: Option<String>,
}

/// Only what went wrong, without the address, which can have a key in it.
fn trouble(who: &str) -> impl Fn(reqwest::Error) -> String + '_ {
    move |e| {
        let why = if e.is_timeout() {
            "takes too long to answer"
        } else if e.is_connect() {
            "cannot be reached"
        } else {
            "gives an answer nobody understands"
        };
        format!("{who} {why}")
    }
}

async fn ask_mojang(client: &reqwest::Client, name: &str) -> Result<(String, String), Trouble> {
    let mojang = |e| Trouble::Everywhere(trouble("Mojang")(e));
    let refused = |code: u16| {
        Trouble::Everywhere(match code {
            429 => "Mojang was asked too often. Try again in some minutes".into(),
            code => format!("Mojang answers with {code}"),
        })
    };
    let get = |address: String| client.get(address).timeout(Duration::from_secs(10)).send();
    let first = service("ATOMICMC_PROFILES_URL", "https://api.mojang.com/users/profiles/minecraft");
    let mut answer = get(format!("{first}/{name}")).await.map_err(mojang)?;
    if answer.status() == 403 {
        // It does that now and then, and the other address does not.
        answer = get(format!("https://api.minecraftservices.com/minecraft/profile/lookup/name/{name}"))
            .await
            .map_err(mojang)?;
    }
    let profile: Profile = match answer.status().as_u16() {
        200 => answer.json().await.map_err(mojang)?,
        204 | 404 => return Err(Trouble::Here(format!("there is no player {name}"))),
        code => return Err(refused(code)),
    };
    let second = service("ATOMICMC_SESSIONS_URL", "https://sessionserver.mojang.com/session/minecraft/profile");
    let answer = get(format!("{second}/{}?unsigned=false", profile.id)).await.map_err(mojang)?;
    let profile: Profile = match answer.status().as_u16() {
        200 => answer.json().await.map_err(mojang)?,
        // Some names lead to an id without a profile. That says nothing about the others.
        204 | 404 => return Err(Trouble::Here(format!("{name} has no skin"))),
        code => return Err(refused(code)),
    };
    let textures = profile.properties.into_iter().find(|p| p.name == "textures");
    textures.and_then(|p| Some((p.value, p.signature?))).ok_or_else(|| Trouble::Here(format!("{name} has no skin")))
}

async fn ask_mineskin(client: &reqwest::Client, url: &str, slim: bool) -> Result<(String, String), String> {
    let mineskin = trouble("mineskin.org");
    let address = service("ATOMICMC_MINESKIN_URL", "https://api.mineskin.org");
    // It looks at the image itself if nobody says what arms it has.
    let variant = if slim { "slim" } else { "unknown" };
    let body = serde_json::json!({ "url": url, "visibility": "unlisted", "variant": variant });
    for last in [false, false, true] {
        let mut question = client.post(format!("{address}/v2/generate")).json(&body);
        if let Some(key) = std::env::var("ATOMICMC_MINESKIN_KEY").ok().filter(|k| !k.is_empty()) {
            question = question.bearer_auth(key);
        }
        let answer = question.send().await.map_err(&mineskin)?;
        let code = answer.status().as_u16();
        let answer: serde_json::Value = answer.json().await.map_err(&mineskin)?;
        if code == 429 && !last {
            let wait = answer.pointer("/rateLimit/next/relative").and_then(serde_json::Value::as_u64);
            tokio::time::sleep(Duration::from_millis(wait.unwrap_or(10_000).clamp(500, 60_000))).await;
            continue;
        }
        let text = |path: &str| answer.pointer(path).and_then(serde_json::Value::as_str).map(String::from);
        return match (text("/skin/texture/data/value"), text("/skin/texture/data/signature")) {
            (Some(value), Some(signature)) => Ok((value, signature)),
            _ => {
                let why = text("/errors/0/message").unwrap_or_else(|| format!("it answers with {code}"));
                Err(format!(
                    "mineskin.org cannot make a skin of this image: {}",
                    why.chars().take(200).collect::<String>()
                ))
            }
        };
    }
    Err("mineskin.org has too much to do. Try again in some minutes".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_addresses() {
        assert!(check("Notch").is_ok() && check(VIEWER).is_ok() && check("https://a.b/c.png?d=e").is_ok());
        assert!(
            check("two words").is_err()
                && check("https://a b").is_err()
                && check("ftp://a").is_err()
                && check("").is_err()
        );
        let f = |s: &str, slim: bool| file(Path::new("r"), s, slim);
        assert_eq!(f("Notch", false), f("notch", true));
        assert_ne!(f("http://a/B", false), f("http://a/b", false));
        assert_ne!(f("http://a/b", false), f("http://a/b", true));
    }

    #[test]
    fn a_kept_skin_needs_no_internet() {
        let root = std::env::temp_dir().join(format!("atomic-skins-{}", uuid::Uuid::new_v4()));
        let skin = Skin { from: "Notch".into(), value: "v".into(), signature: "s".into(), at: 0 };
        crate::disk::replace(&file(&root, "Notch", false), &serde_json::to_vec(&skin).unwrap()).unwrap();
        let (say, hear) = std::sync::mpsc::channel();
        find(&root, "notch", false, Want::Known, Box::new(move |found| say.send(found).unwrap()));
        assert_eq!(*hear.recv().unwrap().unwrap(), skin);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(known(&root, "NOTCH", false).is_some());
    }
}

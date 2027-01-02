//! Plugins of a Network.
//!
//! Every Instance runs a copy of its own of each plugin that reaches it, whatever the plugin is installed on. A copy
//! runs on the thread that has the Instance at the moment, under its lock, so nothing is shared and nothing waits.
//! What copies have in common goes through [`storage`], messages or background jobs.
//!
//! - [`engine`] runs WebAssembly and carries messages.
//! - [`copies`] has the copies of one Instance and hands events, commands and timers to them.
//! - [`change`] loads and unloads them while the server runs.
//! - [`serve`] does what they ask for.
//! - [`background`] runs jobs, and checks plugins before the server starts.
//! - [`door`] asks plugins who may come onto the server.

pub mod background;
mod change;
pub mod copies;
mod door;
pub mod engine;
mod events;
pub mod files;
mod screen;
mod serve;
pub mod storage;
pub mod values;
pub mod window;
mod zones;

pub use change::{AllLists, Change, Lists};
pub use events::listens;
pub use screen::Sidebar;
pub(crate) use serve::refused;

use crate::disk::Disk;
use crate::layout::{Layout, Structure};
use crate::permissions::{At, Place, in_order};
use atomic_plugin_api::{Error, ErrorCode, PlayerInfo, Scope, Stats, Timings};
use background::Pool;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use storage::Storage;
use uuid::Uuid;

/// A plugin as the configuration enables it.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginConfig {
    pub name: String,
    pub scope: Scope,
    /// The Service it is installed on, or that of its Instance.
    pub service: Option<String>,
    /// `storage_id` of the Instance it is installed on.
    pub instance: Option<String>,
    pub file: PathBuf,
    /// `[plugin.<name>.config]`
    pub config: Value,
    /// Places where it does not run, although it is installed for them. In order.
    pub off: Vec<At>,
    /// Where it may send players. A plugin of the Network needs no such list.
    pub transfers: Vec<String>,
}

impl PluginConfig {
    /// Whether it runs in an Instance.
    pub fn reaches(&self, place: &Place) -> bool {
        self.may_see(place) && !self.off.iter().any(|at| at.covers(Some(place)))
    }

    /// Whether an Instance is within the place it is installed on, also if it is switched off there.
    pub(crate) fn may_see(&self, place: &Place) -> bool {
        match self.scope {
            Scope::Network => true,
            Scope::Service => self.service.as_ref() == Some(&place.service),
            Scope::Instance => self.instance.as_ref() == Some(&place.id),
        }
    }

    /// Where it is installed.
    pub(crate) fn at(&self) -> At {
        match (&self.scope, &self.service, &self.instance) {
            (Scope::Service, Some(service), _) => At::Service(service.clone()),
            (Scope::Instance, _, Some(id)) => At::Instance(id.clone()),
            _ => At::Network,
        }
    }

    /// Whether this is the same plugin at the same place, whatever its settings are.
    pub(crate) fn same_place(&self, other: &Self) -> bool {
        self.name == other.name && self.scope == other.scope && self.service == other.service && self.instance == other.instance
    }

    /// `state/plugins/...`
    fn storage_file(&self, state: &Path) -> PathBuf {
        let folder = state.join("plugins");
        let folder = match (&self.scope, &self.service, &self.instance) {
            (Scope::Service, Some(service), _) => folder.join("service").join(service),
            (Scope::Instance, _, Some(id)) => folder.join("instance").join(id),
            _ => folder.join("network"),
        };
        folder.join(format!("{}.jsonl", self.name))
    }

    /// `plugin shop (Instance survival/main)`, for messages.
    pub(crate) fn title(&self) -> String {
        match (&self.scope, &self.service, &self.instance) {
            (Scope::Service, Some(service), _) => format!("plugin {} of Service {service}", self.name),
            (Scope::Instance, _, Some(id)) => format!("plugin {} of Instance {id}", self.name),
            _ => format!("plugin {}", self.name),
        }
    }
}

#[derive(Clone)]
pub struct Plugin {
    pub config: PluginConfig,
    module: engine::Module,
    storage: Arc<Storage>,
    /// What it keeps until the server stops.
    memory: Arc<Storage>,
    /// What is in the folder next to its file.
    files: Arc<files::Files>,
    /// Tells whether the file is still the same.
    pub(crate) print: u64,
    /// The set it was loaded for. It stays the same while later sets keep the plugin.
    pub(crate) number: u64,
}

impl Plugin {
    fn store(&self, memory: bool) -> &Storage {
        if memory { &self.memory } else { &self.storage }
    }

    /// Whether copies of the other one can go on as copies of this one.
    fn is_same_load(&self, other: &Self) -> bool {
        self.number == other.number && self.config.same_place(&other.config)
    }
}

/// The Services and Instances as plugins get to see them.
#[derive(Clone)]
pub(crate) struct Map {
    pub places: Arc<Vec<Arc<Place>>>,
    pub structure: Arc<Structure>,
}

impl Map {
    pub fn of(structure: Arc<Structure>) -> Self {
        Self { places: in_order(crate::layout::places(&structure.services)), structure }
    }
}

impl Layout {
    pub(crate) fn map(&self) -> Map {
        Map { places: self.permissions.all_places(), structure: self.now() }
    }
}

/// All plugins that run. Another load makes another set, which may keep some of them as they are.
#[derive(Default)]
pub struct Set {
    pub number: u64,
    pub plugins: Vec<Arc<Plugin>>,
    /// Which of them decide about logins. [`Layout::check_plugins`] finds out.
    logins: OnceLock<Vec<usize>>,
}

/// Something for a copy of a plugin, which it gets in the next tick of its Instance.
pub enum Letter {
    Complete { plugin: String, number: u64, op: u64, result: Result<Value, Error> },
    Message { plugin: String, topic: String, from: String, payload: Value, answer: Option<Return> },
}

/// Where the result of an operation goes.
#[derive(Clone)]
pub struct Return {
    pub room: Weak<Room>,
    pub plugin: String,
    /// [`Plugin::number`], so that a plugin loaded anew does not get what the last one waited for.
    pub number: u64,
    pub op: u64,
}

impl Return {
    pub fn send(self, result: Result<Value, Error>) {
        if let Some(room) = self.room.upgrade() {
            room.letters.lock().push(Letter::Complete { plugin: self.plugin, number: self.number, op: self.op, result });
        }
    }
}

/// What others may know of an Instance that is awake, without waiting for its tick.
pub struct Room {
    pub id: String,
    place: RwLock<Arc<Place>>,
    pub players: Mutex<Vec<(Uuid, String)>>,
    pub letters: Mutex<Vec<Letter>>,
}

impl Room {
    pub(crate) fn new(place: Arc<Place>) -> Arc<Self> {
        Arc::new(Self { id: place.id.clone(), place: RwLock::new(place), players: Mutex::default(), letters: Mutex::default() })
    }

    /// Where the Instance is, by the names it has at this moment.
    pub fn place(&self) -> Arc<Place> {
        self.place.read().clone()
    }

    pub(crate) fn rename(&self, place: Arc<Place>) {
        *self.place.write() = place;
    }
}

impl Drop for Room {
    /// Whoever still waits for an answer hears that there will be none.
    fn drop(&mut self) {
        for letter in self.letters.get_mut().drain(..) {
            if let Letter::Message { answer: Some(answer), .. } = letter {
                answer.send(Err(Error::new(ErrorCode::Unavailable, "The Instance fell asleep")));
            }
        }
    }
}

/// How long the latest ticks of an Instance took.
#[derive(Default)]
pub struct Pace {
    /// Microseconds, with the latest ticks counting most.
    average: AtomicU64,
}

impl Pace {
    pub fn add(&self, took: std::time::Duration) {
        let us = took.as_micros() as u64;
        let old = self.average.load(Ordering::Relaxed);
        self.average.store(if old == 0 { us } else { (old * 19 + us) / 20 }, Ordering::Relaxed);
    }

    pub fn mspt(&self) -> f64 {
        (self.average.load(Ordering::Relaxed) as f64 / 10.0).round() / 100.0
    }
}

/// Where the time of the latest tick of an Instance went. Only measured while a plugin asks for it.
#[derive(Default)]
pub struct Watch {
    /// Ticks until nobody seems to be interested any more.
    left: AtomicU64,
    latest: Mutex<Option<Timings>>,
}

impl Watch {
    /// Whether to measure the tick that begins.
    pub fn goes_on(&self) -> bool {
        let left = self.left.load(Ordering::Relaxed);
        if left == 1 {
            *self.latest.lock() = None;
        }
        self.left.store(left.saturating_sub(1), Ordering::Relaxed);
        left > 0
    }

    pub fn put(&self, tick: u64, took: std::time::Duration, t: &crate::tenant::SubsystemTimings) {
        let parts = [
            ("plugins", t.plugins_ns),
            ("players", t.vitals_ns),
            ("mobs", t.mob_ai_ns),
            ("tracking", t.tracking_ns),
            ("items", t.items_ns),
            ("tnt", t.tnt_ns),
            ("block_entities", t.furnaces_ns),
            ("fluids", t.fluids_ns),
            ("redstone", t.redstone_ns),
            ("block_updates", t.env_scheduled_ns.saturating_sub(t.fluids_ns + t.redstone_ns)),
            ("random_ticks", t.env_random_ns),
            ("spawning", t.env_spawning_ns),
            ("environment", t.environment_ns.saturating_sub(t.env_scheduled_ns + t.env_random_ns + t.env_spawning_ns)),
            ("chunks", t.chunk_prepare_ns + t.chunk_snapshot_ns + t.chunk_encode_ns + t.chunk_enqueue_ns),
            ("saving", t.save_snapshot_ns),
        ];
        let total = took.as_nanos() as u64;
        let other = total.saturating_sub(parts.iter().map(|p| p.1).sum());
        let ms = |ns: u64| (ns as f64 / 1_000.0).round() / 1_000.0;
        let parts = parts.into_iter().chain([("other", other)]).map(|(name, ns)| (name.to_string(), ms(ns))).collect();
        *self.latest.lock() = Some(Timings { tick, total: ms(total), parts });
    }

    /// Asking keeps it going for two more seconds.
    pub fn latest(&self) -> Option<Timings> {
        self.left.store(40, Ordering::Relaxed);
        self.latest.lock().clone()
    }
}

pub struct PluginHost {
    engine: engine::Engine,
    state: PathBuf,
    disk: Arc<Disk>,
    set: RwLock<Arc<Set>>,
    /// On the disk and in memory, by the file.
    storages: Mutex<BTreeMap<PathBuf, (Arc<Storage>, Arc<Storage>)>>,
    rooms: Mutex<BTreeMap<String, Weak<Room>>>,
    pool: Pool,
    door: door::Door,
    /// What the configuration files said when they were read last.
    lists: Mutex<AllLists>,
    /// One load at a time, of plugins or of everything.
    pub(crate) loading: Mutex<()>,
    trace: Mutex<Option<Vec<Trace>>>,
}

/// One message to a plugin, for tests and tools.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Trace {
    pub plugin: String,
    pub scope: Scope,
    pub instance: String,
    pub what: String,
    pub thread: String,
    pub us: u64,
    pub outcome: String,
}

const TRACE_LIMIT: usize = 100_000;

impl PluginHost {
    /// `state` is the folder of the Network's own data.
    pub fn new(state: &Path, disk: Arc<Disk>) -> Self {
        Self {
            engine: engine::Engine::new(),
            state: state.into(),
            disk,
            set: RwLock::default(),
            storages: Mutex::default(),
            rooms: Mutex::default(),
            pool: Pool::default(),
            door: door::Door::default(),
            lists: Mutex::default(),
            loading: Mutex::new(()),
            trace: Mutex::new(None),
        }
    }

    pub fn set(&self) -> Arc<Set> {
        self.set.read().clone()
    }

    /// Whether another set of plugins took over since.
    pub(crate) fn number(&self) -> u64 {
        self.set.read().number
    }

    fn storage(&self, config: &PluginConfig) -> Result<(Arc<Storage>, Arc<Storage>), String> {
        let path = config.storage_file(&self.state);
        let mut all = self.storages.lock();
        if let Some(both) = all.get(&path) {
            return Ok(both.clone());
        }
        let both = (Arc::new(Storage::open(&path, self.disk.clone())?), Arc::new(Storage::in_memory()));
        all.insert(path, both.clone());
        Ok(both)
    }

    /// Everything in order, or the first thing that is not. Nothing changes until [`Self::put`].
    pub(crate) fn prepare(&self, configs: Vec<PluginConfig>) -> Result<Set, String> {
        let number = self.number() + 1;
        let mut plugins: Vec<Arc<Plugin>> = Vec::with_capacity(configs.len());
        let mut modules: Vec<(PathBuf, Arc<Vec<u8>>)> = Vec::new();
        for config in configs {
            let bad = |e: String| format!("{}: {e}", config.title());
            let wasm = match modules.iter().find(|m| m.0 == config.file) {
                Some(m) => m.1.clone(),
                None => {
                    let wasm = std::fs::read(&config.file).map_err(|e| bad(format!("cannot read {}: {e}", config.file.display())))?;
                    modules.push((config.file.clone(), Arc::new(wasm)));
                    modules[modules.len() - 1].1.clone()
                }
            };
            let module = self.engine.load(&wasm).map_err(|e| bad(format!("{}: {e}", config.file.display())))?;
            let (storage, memory) = self.storage(&config).map_err(bad)?;
            let files = files::read(&config.file, &config.name).map_err(bad)?;
            let print = {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut h = DefaultHasher::new();
                wasm.hash(&mut h);
                files.hash(&mut h);
                h.finish()
            };
            plugins.push(Arc::new(Plugin { module, storage, memory, files: Arc::new(files), config, print, number }));
        }
        Ok(Set { number, plugins, logins: OnceLock::new() })
    }

    pub(crate) fn put(&self, set: Set) {
        *self.set.write() = Arc::new(set);
    }

    /// An Instance is awake.
    pub(crate) fn enter(&self, room: &Arc<Room>) {
        let mut rooms = self.rooms.lock();
        let known = rooms.entry(room.id.clone()).or_default();
        if known.as_ptr() != Arc::as_ptr(room) {
            *known = Arc::downgrade(room);
        }
    }

    /// The Instance if it is awake.
    pub(crate) fn room(&self, id: &str) -> Option<Arc<Room>> {
        self.rooms.lock().get(id).and_then(Weak::upgrade)
    }

    /// Where somebody is.
    pub(crate) fn find_player(&self, id: Uuid) -> Option<Arc<Room>> {
        self.rooms.lock().values().filter_map(Weak::upgrade).find(|r| r.players.lock().iter().any(|p| p.0 == id))
    }

    /// An Instance is gone for good.
    pub(crate) fn forget_room(&self, id: &str) {
        self.rooms.lock().remove(id);
    }

    /// Everybody on the Network.
    pub(crate) fn online(&self) -> u32 {
        self.rooms.lock().values().filter_map(Weak::upgrade).map(|r| r.players.lock().len() as u32).sum()
    }

    /// Begin to write down every message to a plugin.
    pub fn start_trace(&self) {
        *self.trace.lock() = Some(Vec::new());
    }

    /// What was written down since the last time.
    pub fn take_trace(&self) -> Vec<Trace> {
        self.trace.lock().as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn trace(&self, entry: impl FnOnce() -> Trace) {
        if let Some(all) = self.trace.lock().as_mut().filter(|t| t.len() < TRACE_LIMIT) {
            all.push(entry());
        }
    }

    pub(crate) fn disk(&self) -> &Disk {
        &self.disk
    }

    pub fn settle(&self) {
        self.disk.settle();
    }
}

fn gone(what: &str) -> Error {
    Error::new(ErrorCode::Gone, what)
}

/// An Instance as it was at one moment, for a background job.
#[derive(Clone, Default)]
pub struct Frozen {
    pub stats: Stats,
    pub players: Vec<PlayerInfo>,
}

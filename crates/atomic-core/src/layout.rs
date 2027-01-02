//! A Network: its Services, their Instances, and what all of them share.

use crate::hypervisor::Hypervisor;
use crate::instances::{Made, OpenInstance};
use crate::panel::TenantSettings;
use crate::permissions::{Permissions, Place, of_destination};
use crate::plugins::{AllLists, PluginConfig, PluginHost};
use crate::looks::Format;
use crate::messages::Message;
use crate::worlds::config::WorldConfig;
use crate::worlds::places::SpawnPlace;
use atomic_world::source::LevelType;
use parking_lot::{Mutex, RwLock};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use uuid::Uuid;

/// What commands change in the configuration file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CommandSettings {
    pub difficulty: u8,
    pub whitelist: bool,
    pub gamemode: u8,
    pub spawn: Option<SpawnPlace>,
}

impl CommandSettings {
    pub(crate) fn of(settings: &TenantSettings, gamemode: u8) -> Self {
        Self { difficulty: settings.difficulty, whitelist: settings.whitelist_enabled, gamemode, spawn: settings.spawn }
    }

    pub(crate) fn apply(self, settings: &mut TenantSettings, gamemode: &mut u8) {
        settings.difficulty = self.difficulty;
        settings.whitelist_enabled = self.whitelist;
        settings.spawn = self.spawn;
        *gamemode = self.gamemode;
    }
}

/// The settings a sleeping Instance wakes up with, and those its configuration file has.
pub struct Commanded {
    pub(crate) current: CommandSettings,
    pub(crate) written: CommandSettings,
    /// The game mode comes from the command line, whatever the file says.
    pub(crate) fixed_gamemode: bool,
}

impl Commanded {
    pub fn new(configured: CommandSettings) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self { current: configured, written: configured, fixed_gamemode: false }))
    }

    /// A command line option holds for this run and stays out of the file.
    pub fn override_gamemode(&mut self, gamemode: u8) {
        self.current.gamemode = gamemode;
        self.written.gamemode = gamemode;
        self.fixed_gamemode = true;
    }
}

/// Writes what differs between the two settings into a configuration file.
pub type StoreSettings = fn(&Path, &CommandSettings, &CommandSettings) -> Result<(), String>;

#[derive(Clone)]
pub struct Instance {
    pub storage_id: String,
    /// Where the first World and what belongs to the whole Instance is saved.
    pub worlds: PathBuf,
    /// Where the other Worlds have their folders.
    pub more_worlds: PathBuf,
    /// Those Worlds, as they were when the configuration was read.
    pub world_configs: BTreeMap<String, WorldConfig>,
    /// What the server knows about them by now. Stays the same when the configuration is read again.
    pub known_worlds: Arc<Mutex<BTreeMap<String, WorldConfig>>>,
    /// NPCs and holograms of the Worlds when the configuration was read: texts of files such as `farms/npcs.toml`.
    pub scenes: BTreeMap<String, String>,
    /// What the server knows of them by now. Stays the same when the configuration is read again.
    pub known_scenes: Arc<Mutex<BTreeMap<String, String>>>,
    pub config: PathBuf,
    pub motd: String,
    pub max_players: u16,
    pub level_type: LevelType,
    pub seed: Option<u64>,
    /// Only for those who have the permission to join it.
    pub private: bool,
    /// How a line in the chat looks.
    pub chat_format: Format,
    /// What stands above and below the list of players.
    pub tab_top: Format,
    pub tab_bottom: Format,
    /// Everybody who joins comes in at the spawn of the Instance, not only new players.
    pub always_spawn_on_join: bool,
    /// Books fill in `selector`, `score` and `nbt` when somebody opens them.
    pub resolve_selectors_in_books: bool,
    /// What players run and say goes into the log.
    pub log_commands: bool,
    pub log_chat: bool,
    pub settings: TenantSettings,
    /// Stays the same when the configuration is read again.
    pub commanded: Arc<Mutex<Commanded>>,
    /// A plugin made it. There is nothing for those of the configuration.
    pub made: Option<Made>,
}

impl Instance {
    /// What its first World is made as. Without terrain that is generated there is only a place to stand.
    pub(crate) fn first_level(&self) -> LevelType {
        match self.level_type {
            LevelType::Normal if !self.settings.features.world_generation => LevelType::Empty,
            level => level,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Routing {
    Fixed(String),
    FewestPlayers,
    Random,
    /// A plugin chooses, see [`Hypervisor::route`].
    Plugin { plugin: String, handler: String },
}

#[derive(Clone)]
pub struct Service {
    pub routing: Routing,
    /// Only for those who may go to one of its Instances.
    pub private: bool,
    pub instances: BTreeMap<String, Arc<Instance>>,
}

/// What `network reload` can change while the server runs.
#[derive(Clone, Default)]
pub struct Structure {
    pub entry_service: String,
    /// Shown in the list of servers instead of the message of an Instance.
    pub motd: Option<String>,
    pub joins: crate::joins::Limits,
    /// The resource pack, if there is one.
    pub pack: Option<Arc<crate::packs::Pack>>,
    pub skins: crate::wardrobe::Settings,
    pub services: BTreeMap<String, Service>,
}

/// Everything the configuration says at one moment.
pub struct Configured {
    pub network: bool,
    pub structure: Structure,
    pub plugins: Vec<PluginConfig>,
    /// What the files say about plugins, word for word.
    pub lists: AllLists,
    /// What only counts when the server starts, and is not what it started with.
    pub restart: Vec<String>,
    /// Makes the files ready for this, such as the folders of a new Instance. Nothing is touched before.
    pub settle: Box<dyn FnOnce() -> Result<(), String>>,
    /// Makes ranks out of old lists of operators, or only says how.
    pub carry_over: Box<dyn FnOnce(&Permissions, bool) -> Result<Vec<Message>, String>>,
}

/// Files as they would be after a change, to try it out before anything is written.
pub type Edited = BTreeMap<PathBuf, String>;

/// Reads the configuration again and changes nothing. Edited files are taken instead of those on the disk.
pub type Source = Box<dyn Fn(&Edited) -> Result<Configured, String> + Send + Sync>;

pub struct Layout {
    pub network: bool,
    /// The folder of the server.
    pub root: PathBuf,
    structure: RwLock<Arc<Structure>>,
    pub store_settings: StoreSettings,
    pub permissions: Permissions,
    pub plugins: PluginHost,
    pub(crate) source: Option<Source>,
    /// For Instances that plugins make. Without it they cannot.
    pub open_instance: Option<OpenInstance>,
    /// Service and name of Instances that are being made or taken away.
    pub(crate) making: Mutex<BTreeSet<(String, String)>>,
    /// Ids of Instances that ended with the last run of the server.
    pub ended: Vec<String>,
    /// Instances wake up behind this, so that none does while everything changes.
    pub(crate) gate: RwLock<()>,
    pub(crate) server: OnceLock<Weak<Hypervisor>>,
}

/// Every Instance of these Services as a place for permissions.
pub fn places(services: &BTreeMap<String, Service>) -> Vec<Place> {
    let all = services.iter().flat_map(|(service, s)| s.instances.iter().map(move |i| (service, i)));
    all.map(|(service, (name, i))| Place { id: i.storage_id.clone(), service: service.clone(), instance: name.clone() }).collect()
}

impl Structure {
    pub fn instance(&self, id: &str) -> Option<&Arc<Instance>> {
        self.services.values().flat_map(|service| service.instances.values()).find(|instance| instance.storage_id == id)
    }
}

impl Layout {
    pub fn new(
        network: bool, root: PathBuf, structure: Structure, store_settings: StoreSettings, permissions: Permissions, plugins: PluginHost,
        source: Option<Source>,
    ) -> Self {
        permissions.know_services(structure.services.keys().cloned().collect());
        let structure = RwLock::new(Arc::new(structure));
        Self {
            network,
            root,
            structure,
            store_settings,
            permissions,
            plugins,
            source,
            open_instance: None,
            making: Mutex::default(),
            ended: Vec::new(),
            gate: RwLock::new(()),
            server: OnceLock::new(),
        }
    }

    /// The Services and Instances as they are at this moment.
    pub fn now(&self) -> Arc<Structure> {
        self.structure.read().clone()
    }

    pub(crate) fn put(&self, structure: Arc<Structure>) {
        self.permissions.know_services(structure.services.keys().cloned().collect());
        *self.structure.write() = structure;
    }

    pub(crate) fn command_settings(&self, instance: &Instance) -> CommandSettings {
        instance.commanded.lock().current
    }

    /// Keep what commands changed, also in the configuration file. If the file cannot be written, the next change
    /// tries again.
    pub(crate) fn keep_command_settings(&self, instance: &Instance, now: CommandSettings) {
        let mut commanded = instance.commanded.lock();
        if commanded.written != now {
            match (self.store_settings)(&instance.config, &commanded.written, &now) {
                Ok(()) => commanded.written = now,
                Err(error) => tracing::warn!("Could not store changed settings in {}: {error}", instance.config.display()),
            }
        }
        commanded.current = now;
    }

    pub fn instance(&self, id: &str) -> Option<Arc<Instance>> {
        self.now().instance(id).cloned()
    }

    pub fn place(&self, id: &str) -> Option<Arc<Place>> {
        self.permissions.places().find(|p| p.id == id)
    }

    pub fn address(&self, id: &str) -> Option<String> {
        self.place(id).map(|p| p.address())
    }

    /// Whether a player may go to an Instance, as far as it is private.
    pub fn open_to(&self, player: Uuid, service: &str, name: &str, instance: &Instance) -> bool {
        !instance.private || {
            let place = Place { id: instance.storage_id.clone(), service: service.into(), instance: name.into() };
            self.permissions.has(player, &of_destination(service, name), Some(&place))
        }
    }

    /// Services and Instances a player may go to.
    pub fn destinations(&self, player: Uuid) -> Vec<String> {
        let mut all = Vec::new();
        for (name, service) in &self.now().services {
            let open = service.instances.iter().filter(|(i, instance)| self.open_to(player, name, i, instance));
            let open: Vec<String> = open.map(|(i, _)| format!("{name}/{i}")).collect();
            // Its plugin may make an Instance for whoever comes.
            let makes_some = matches!(service.routing, Routing::Plugin { .. }) && !service.private;
            if !open.is_empty() || makes_some {
                all.push(name.clone());
                all.extend(open);
            }
        }
        all
    }

    /// The Instance behind an address: an exact one, or the one its Service picks among those that are open. Plugins are
    /// not asked here.
    pub fn route(
        &self,
        address: &str,
        players: impl Fn(&Instance) -> usize,
        open: impl Fn(&str, &str, &Instance) -> bool,
    ) -> Option<Arc<Instance>> {
        let now = self.now();
        if let Some((service, instance)) = address.split_once('/') {
            return now.services.get(service)?.instances.get(instance).cloned();
        }
        let service = now.services.get(address)?;
        let any_open = service.instances.iter().any(|(name, i)| open(address, name, i));
        let choice = service.instances.iter().filter(|(name, i)| !any_open || open(address, name, i)).map(|(_, i)| i);
        let chosen = match &service.routing {
            Routing::Fixed(name) => service.instances.get(name),
            Routing::FewestPlayers => choice.min_by_key(|instance| players(instance)),
            Routing::Random => {
                use rand::seq::IteratorRandom;
                choice.choose(&mut rand::thread_rng())
            }
            Routing::Plugin { .. } => None,
        };
        chosen.cloned()
    }
}

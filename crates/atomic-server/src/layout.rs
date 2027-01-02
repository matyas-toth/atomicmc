use crate::migrate::{self, Operators};
use crate::velocity;
use atomic_core::disk::Disk;
use atomic_core::features::Features;
use atomic_core::instances::{self, Made, TEMPLATES};
use atomic_core::joins::Limits;
use atomic_core::packs;
use atomic_core::wardrobe;
use atomic_core::layout::{self, Commanded, CommandSettings, Configured, Edited, Instance, Layout, Routing, Service, Structure};
use atomic_core::looks::{DEFAULT_CHAT, Format};
use atomic_core::panel::TenantSettings;
use atomic_core::permissions::Permissions;
use atomic_core::permissions::At;
use atomic_core::plugins::{AllLists, Lists, PluginConfig, PluginHost};
use atomic_core::worlds::config::{Spot, put};
use atomic_core::worlds::places::SpawnPlace;
use atomic_plugin_api::Scope;
use atomic_world::{DimensionKind, World};
use atomic_world::source::LevelType;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const STANDALONE_ID: &str = "standalone";
/// Every `storage_id` there ever was, one in each line.
const STORAGE_IDS: &str = "state/storage-ids.txt";
const UPGRADE_MARKER: &str = "state/upgrade-in-progress";
const BACKUP_CONFIG: &str = "state/standalone-server.toml";
const GAMEMODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SpawnTable {
    world: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dimension: Option<String>,
    x: f64,
    y: f64,
    z: f64,
    #[serde(default)]
    yaw: f32,
    #[serde(default)]
    pitch: f32,
}

impl SpawnTable {
    fn place(&self) -> Result<SpawnPlace> {
        let kind = match self.dimension.as_deref() {
            None => DimensionKind::Overworld,
            Some(name) => DimensionKind::from_name(name).ok_or("the dimension of spawn is overworld, the_nether or the_end")?,
        };
        if !World::valid_name(&self.world) {
            return Err(format!("{:?} cannot be the World of spawn", self.world).into());
        }
        let at = Spot { x: self.x, y: self.y, z: self.z, yaw: self.yaw, pitch: self.pitch };
        if !at.is_possible() {
            return Err("spawn is outside of the World".into());
        }
        Ok(SpawnPlace { dim: World::named(&self.world).dimension(kind), at })
    }
}

/// `spawn` as `/setspawn` writes it.
fn spawn_table(s: SpawnPlace) -> toml_edit::Value {
    let mut table = toml_edit::InlineTable::new();
    table.insert("world", s.dim.world.name().into());
    if !s.dim.is_overworld() {
        table.insert("dimension", s.dim.kind.registry_name().trim_start_matches("minecraft:").into());
    }
    s.at.to_toml().into_iter().for_each(|(k, v)| drop(table.insert(k.as_str(), v)));
    table.into()
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Gameplay {
    motd: String,
    max_players: u16,
    gamemode: String,
    difficulty: String,
    view_distance: i32,
    level_type: String,
    seed: Option<i64>,
    whitelist: bool,
    pvp: bool,
    /// Whether the food bar goes down.
    hunger: bool,
    hardcore: bool,
    /// Who hovers in survival for a few seconds is not kicked.
    allow_flight: bool,
    spawn_monsters: bool,
    spawn_animals: bool,
    allow_nether: bool,
    spawn_protection: u16,
    /// How a line in the chat looks.
    chat_format: String,
    /// Above and below the list of players.
    tab_format_top: String,
    tab_format_bottom: String,
    /// Everybody who joins comes in at the spawn, not only new players.
    always_spawn_on_join: bool,
    /// Books fill in `selector`, `score` and `nbt` when somebody opens them.
    resolve_selectors_in_books: bool,
    /// What players run and say goes into the log.
    log_commands: bool,
    log_chat: bool,
    /// Parts of the game that do not run at all when they are off.
    feature_world_generation: bool,
    feature_combat: bool,
    feature_weather: bool,
    feature_time_cycle: bool,
    feature_mob_ai: bool,
    feature_advancements: bool,
    feature_player_visibility: bool,
    feature_join_messages: bool,
    /// Where new players come in. `/setspawn` writes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    spawn: Option<SpawnTable>,
    /// From before there were ranks, see [`migrate`].
    #[serde(skip_serializing)]
    operators: Option<Vec<String>>,
}

impl Default for Gameplay {
    fn default() -> Self {
        Self {
            motd: "An AtomicMC Server".into(),
            max_players: 20,
            gamemode: "survival".into(),
            difficulty: "normal".into(),
            view_distance: 4,
            level_type: "normal".into(),
            seed: None,
            whitelist: false,
            pvp: true,
            hunger: true,
            hardcore: false,
            allow_flight: false,
            spawn_monsters: true,
            spawn_animals: true,
            allow_nether: true,
            spawn_protection: 0,
            chat_format: DEFAULT_CHAT.into(),
            tab_format_top: String::new(),
            tab_format_bottom: String::new(),
            always_spawn_on_join: false,
            resolve_selectors_in_books: false,
            log_commands: true,
            log_chat: true,
            feature_world_generation: true,
            feature_combat: true,
            feature_weather: true,
            feature_time_cycle: true,
            feature_mob_ai: true,
            feature_advancements: true,
            feature_player_visibility: true,
            feature_join_messages: true,
            spawn: None,
            operators: None,
        }
    }
}

impl Gameplay {
    fn instance(self, storage_id: String, worlds: PathBuf, config: PathBuf, private: bool) -> Result<Instance> {
        let index = |names: [&str; 4], kind: &str, name: &str| match names.iter().position(|n| *n == name) {
            Some(index) => Ok(index as u8),
            None => Err(format!("unknown {kind} {name:?}")),
        };
        let gamemode = index(GAMEMODES, "gamemode", &self.gamemode)?;
        let difficulty = index(DIFFICULTIES, "difficulty", &self.difficulty)?;
        let level_type = LevelType::from_name(&self.level_type).ok_or("level_type must be normal, flat or empty")?;
        if !(2..=32).contains(&self.view_distance) || self.max_players == 0 {
            return Err("view_distance must be 2–32 and max_players must be positive".into());
        }
        let more_worlds = worlds.parent().map(Path::to_path_buf).unwrap_or_default();
        let world_configs = atomic_core::worlds::load::list(&more_worlds)?;
        let scenes = atomic_core::scene::read_all(&worlds, &more_worlds, world_configs.keys().cloned())?;
        Ok(Instance {
            storage_id,
            known_scenes: Arc::new(parking_lot::Mutex::new(scenes.clone())),
            scenes,
            known_worlds: Arc::new(parking_lot::Mutex::new(world_configs.clone())),
            world_configs,
            more_worlds,
            chat_format: Format::chat(&self.chat_format)?,
            tab_top: Format::tab("tab_format_top", &self.tab_format_top)?,
            tab_bottom: Format::tab("tab_format_bottom", &self.tab_format_bottom)?,
            always_spawn_on_join: self.always_spawn_on_join,
            resolve_selectors_in_books: self.resolve_selectors_in_books,
            log_commands: self.log_commands,
            log_chat: self.log_chat,
            worlds,
            config,
            motd: self.motd,
            max_players: self.max_players,
            level_type,
            seed: self.seed.map(|seed| seed as u64),
            private,
            settings: TenantSettings {
                view_distance: self.view_distance,
                pvp: self.pvp,
                hunger: self.hunger,
                hardcore: self.hardcore,
                allow_flight: self.allow_flight,
                spawn_monsters: self.spawn_monsters,
                spawn_animals: self.spawn_animals,
                allow_nether: self.allow_nether,
                spawn_protection: self.spawn_protection,
                features: Features {
                    world_generation: self.feature_world_generation,
                    combat: self.feature_combat,
                    weather: self.feature_weather,
                    time_cycle: self.feature_time_cycle,
                    mob_ai: self.feature_mob_ai,
                    advancements: self.feature_advancements,
                    player_visibility: self.feature_player_visibility,
                    join_messages: self.feature_join_messages,
                },
                ..TenantSettings::default()
            },
            commanded: Commanded::new(CommandSettings {
                difficulty,
                whitelist: self.whitelist,
                gamemode,
                spawn: self.spawn.as_ref().map(SpawnTable::place).transpose()?,
            }),
            made: None,
        })
    }
}

/// `[plugin.<name>]`: what the server lets a plugin do, and its own settings.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PluginTable {
    /// Services and Instances it may send players to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    transfers: Vec<String>,
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    config: serde_json::Map<String, serde_json::Value>,
}

type PluginTables = BTreeMap<String, PluginTable>;

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Standalone {
    bind: SocketAddrV4,
    metrics_bind: SocketAddrV4,
    online_mode: bool,
    plugins: Vec<String>,
    /// Those that do not run here, wherever they are installed. `plugins unload` writes it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    plugins_off: Vec<String>,
    scripts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    velocity: Option<velocity::Settings>,
    joins: Limits,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_pack: Option<packs::Settings>,
    skins: wardrobe::Settings,
    logs: crate::log::Settings,
    gameplay: Gameplay,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    plugin: PluginTables,
}

impl Default for Standalone {
    fn default() -> Self {
        Self {
            bind: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 25565),
            metrics_bind: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 25580),
            online_mode: false,
            plugins: Vec::new(),
            plugins_off: Vec::new(),
            scripts: Vec::new(),
            velocity: None,
            joins: Limits::default(),
            resource_pack: None,
            skins: Default::default(),
            logs: Default::default(),
            gameplay: Gameplay::default(),
            plugin: PluginTables::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Network {
    bind: SocketAddrV4,
    metrics_bind: SocketAddrV4,
    #[serde(default)]
    online_mode: bool,
    entry_service: String,
    /// Shown in the list of servers. The entry Instance has one of its own otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    motd: Option<String>,
    /// From before there were ranks, see [`migrate`].
    #[serde(default, skip_serializing)]
    operators: Vec<String>,
    #[serde(default)]
    plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    plugins_off: Vec<String>,
    #[serde(default)]
    scripts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    velocity: Option<velocity::Settings>,
    #[serde(default)]
    joins: Limits,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resource_pack: Option<packs::Settings>,
    #[serde(default)]
    skins: wardrobe::Settings,
    #[serde(default)]
    logs: crate::log::Settings,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    plugin: PluginTables,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ServiceFile {
    routing: Route,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instance: Option<String>,
    /// `plugin/router`, for the plugin that chooses the Instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handler: Option<String>,
    /// Only for those with the permission to join one of its Instances.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    private: bool,
    #[serde(default)]
    plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    plugins_off: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    plugin: PluginTables,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Route {
    Fixed,
    FewestPlayers,
    Random,
    Plugin,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct InstanceFile {
    storage_id: Option<String>,
    /// The server made it from this one for a plugin. Nobody writes this by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    /// Only for those with the permission to join it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    private: bool,
    plugins: Vec<String>,
    /// Those that do not run here, wherever they are installed. `plugins unload` writes it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    plugins_off: Vec<String>,
    scripts: Vec<String>,
    gameplay: Gameplay,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    plugin: PluginTables,
}

/// A Network as its files describe it.
pub struct Loaded {
    pub network: bool,
    pub entry_service: String,
    pub motd: Option<String>,
    pub services: BTreeMap<String, Service>,
    pub plugins: Vec<PluginConfig>,
    pub lists: AllLists,
    pub operators: Operators,
    pub bind: SocketAddrV4,
    pub metrics_bind: SocketAddrV4,
    pub online_mode: bool,
    pub velocity: Option<velocity::Settings>,
    pub joins: Limits,
    pub pack: Option<Arc<packs::Pack>>,
    pub skins: wardrobe::Settings,
    pub logs: crate::log::Settings,
    missing: Missing,
    /// Ids of Instances that ended with the last run of the server.
    ended: Vec<String>,
    /// What is wrong with Instances that plugins made. The server starts without them.
    notes: Vec<String>,
}

/// What the files do not have yet, although the server needs it.
#[derive(Default)]
struct Missing {
    storage_ids: Vec<(PathBuf, String)>,
    folders: Vec<PathBuf>,
    /// The list of all of them, if there are new ones.
    known_ids: Option<(PathBuf, String)>,
}

impl Missing {
    fn add(self) -> Result<()> {
        for (path, id) in self.storage_ids {
            record_storage_id(&path, &id)?;
        }
        for folder in self.folders {
            fs::create_dir_all(folder)?;
        }
        if let Some((path, ids)) = self.known_ids {
            fs::rename(write_temp(&path, &ids)?, path)?;
        }
        Ok(())
    }
}

/// Options of the command line, which count more than the files.
pub struct Adjust {
    /// Those about each Instance, also of Instances that are made later.
    pub instance: Box<dyn Fn(&mut Instance) + Send + Sync>,
    pub server: Box<dyn Fn(&mut Loaded) + Send + Sync>,
}

impl Adjust {
    pub fn nothing() -> Self {
        Self { instance: Box::new(|_| {}), server: Box::new(|_| {}) }
    }

    pub fn apply(&self, loaded: &mut Loaded) {
        for instance in loaded.services.values_mut().flat_map(|service| service.instances.values_mut()) {
            (self.instance)(Arc::get_mut(instance).expect("nobody else has it yet"));
        }
        (self.server)(loaded);
    }
}

impl Loaded {
    /// The settings that only count when the server starts.
    fn at_start(&self) -> [(&'static str, String); 5] {
        [
            ("bind", self.bind.to_string()),
            ("metrics_bind", self.metrics_bind.to_string()),
            ("online_mode", self.online_mode.to_string()),
            ("velocity", self.velocity.as_ref().map_or_else(|| "off".into(), ToString::to_string)),
            ("logs", self.logs.to_string()),
        ]
    }

    fn configured(self, root: PathBuf, started: &[(&'static str, String); 5]) -> Configured {
        let now = self.at_start();
        let restart = started.iter().zip(&now).filter(|(old, new)| old != new);
        let restart = restart.map(|((name, old), (_, new))| format!("{name} {old} → {new}")).collect();
        let Self { network, entry_service, motd, joins, pack, skins, services, plugins, lists, operators, missing, .. } = self;
        Configured {
            network,
            structure: Structure { entry_service, motd, joins, pack, skins, services },
            plugins,
            lists,
            restart,
            settle: Box::new(|| missing.add().map_err(|e| e.to_string())),
            carry_over: Box::new(move |permissions, preview| {
                if preview {
                    return Ok(migrate::plan(&operators, permissions).into_iter().map(Into::into).collect());
                }
                let done = migrate::apply(&root, &operators, permissions).map_err(|e| e.to_string())?;
                Ok(done.into_iter().map(Into::into).collect())
            }),
        }
    }
    pub fn permissions(&self, root: &Path, disk: &Arc<Disk>) -> Result<Permissions> {
        let places = layout::places(&self.services);
        // Whether a name says which id its player has.
        let online_mode = self.velocity.as_ref().map_or(self.online_mode, |velocity| velocity.online_mode);
        Ok(Permissions::open(&root.join("state/permissions"), places, online_mode, disk.clone())?)
    }

    /// Everything the Network shares: its permissions, carried over from old lists of operators if there are any, and
    /// its plugins, all of them checked. `adjust` was applied to this already and is for the times it is read again.
    pub fn open(self, root: &Path, adjust: Adjust) -> Result<Arc<Layout>> {
        let disk = Arc::new(Disk::start()?);
        let permissions = self.permissions(root, &disk)?;
        for line in migrate::apply(root, &self.operators, &permissions)? {
            tracing::info!("{line}");
        }
        let (again, started) = (root.to_owned(), self.at_start());
        let adjust = Arc::new(adjust);
        let (own, templates) = (adjust.clone(), root.join(TEMPLATES));
        let open: instances::OpenInstance = Box::new(move |folder: &Path, new: Option<(&str, &str)>, private: bool| {
            let (mut instance, ..) = open_made(&templates, folder, new, private, &Edited::new()).map_err(|e| e.to_string())?;
            (own.instance)(&mut instance);
            Ok(instance)
        });
        let source = Box::new(move |files: &Edited| {
            let mut loaded = read_all(&again, files).map_err(|e| e.to_string())?;
            adjust.apply(&mut loaded);
            Ok(loaded.configured(again.clone(), &started))
        });
        let structure = Structure { entry_service: self.entry_service, motd: self.motd, joins: self.joins, pack: self.pack, skins: self.skins, services: self.services };
        let plugins = PluginHost::new(&root.join("state"), disk);
        let mut layout = Layout::new(self.network, root.to_owned(), structure, store_settings, permissions, plugins, Some(source));
        (layout.open_instance, layout.ended) = (Some(open), self.ended);
        self.notes.iter().for_each(|note| tracing::warn!("{note}"));
        let layout = Arc::new(layout);
        layout.start_plugins(self.plugins, self.lists)?;
        Ok(layout)
    }
}

/// Where something is installed.
struct Site<'a> {
    scope: Scope,
    service: Option<&'a str>,
    instance: Option<&'a str>,
    /// Folders to look for the file, the nearest first.
    folders: Vec<PathBuf>,
    /// The file that enables it.
    config: &'a Path,
    /// What does not run in all of this place, so its file need not be there either.
    off: &'a [&'a [String]],
}

impl Site<'_> {
    fn plugins(&self, enabled: &[String], tables: &PluginTables) -> Result<Vec<PluginConfig>> {
        let bad = |e: String| format!("{}: {e}", self.config.display());
        if let Some(name) = tables.keys().find(|n| !enabled.contains(n)) {
            let hint = format!("[plugin.{name}] is there, but {name:?} is not in the list of plugins. Add it, or remove the table");
            return Err(bad(hint).into());
        }
        let one = |name: &String| {
            validate_name(name).map_err(|_| bad(format!("{name:?} is no plugin name. Use lower case letters, digits, - and _")))?;
            if enabled.iter().filter(|n| *n == name).count() > 1 {
                return Err(bad(format!("the plugin {name} is listed twice")).into());
            }
            let files = self.folders.iter().map(|f| f.join(format!("{name}.wasm")));
            let file = files.clone().find(|f| f.is_file()).ok_or_else(|| {
                let all: Vec<_> = files.map(|f| f.display().to_string()).collect();
                bad(format!("the plugin {name} is enabled, but there is no {}", all.join(" and no ")))
            })?;
            let table = tables.get(name).cloned().unwrap_or_default();
            Ok(PluginConfig {
                name: name.clone(),
                scope: self.scope,
                service: self.service.map(Into::into),
                instance: self.instance.map(Into::into),
                file,
                config: table.config.into(),
                off: Vec::new(),
                transfers: table.transfers,
            })
        };
        enabled.iter().filter(|n| !self.off.iter().any(|off| off.contains(n))).map(one).collect()
    }
}

fn validate_name(name: &str) -> Result<()> {
    let reserved = matches!(name, "con" | "prn" | "aux" | "nul")
        || (name.len() == 4
            && (name.starts_with("com") || name.starts_with("lpt"))
            && name.as_bytes()[3].is_ascii_digit());
    if name.is_empty()
        || name.len() > 48
        || reserved
        || !name.as_bytes()[0].is_ascii_lowercase() && !name.as_bytes()[0].is_ascii_digit()
        || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    {
        return Err(format!("invalid Service or Instance directory name {name:?}").into());
    }
    Ok(())
}

fn validate_storage_id(id: &str) -> Result<()> {
    for part in id.split('.') {
        validate_name(part)?;
    }
    if id.len() > 100 {
        return Err(format!("storage_id is too long: {id:?}").into());
    }
    Ok(())
}

pub fn valid_player(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Take a setting out of a file and leave everything else as it is.
pub fn remove_setting(path: &Path, table: Option<&str>, key: &str) -> Result<()> {
    let source = fs::read_to_string(path)?;
    let mut document: toml_edit::DocumentMut = source.strip_prefix('\u{feff}').unwrap_or(&source).parse()?;
    match table {
        Some(table) => {
            if let Some(table) = document.get_mut(table).and_then(toml_edit::Item::as_table_like_mut) {
                table.remove(key);
            }
        }
        None => drop(document.remove(key)),
    }
    rewrite(path, &source, &document.to_string())
}

/// Write what commands changed into `[gameplay]`. Comments, order and everything else in the file
/// stay as the owner has them, including edits made since the server started.
fn store_settings(path: &Path, before: &CommandSettings, now: &CommandSettings) -> std::result::Result<(), String> {
    use toml_edit::{DocumentMut, Item, Table};

    let store = || -> Result<()> {
        let source = fs::read_to_string(path)?;
        let mut document: DocumentMut = source.strip_prefix('\u{feff}').unwrap_or(&source).parse()?;
        let gameplay = document
            .entry("gameplay")
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or("gameplay must be a table")?;
        if before.difficulty != now.difficulty {
            put(gameplay, "difficulty", Some(DIFFICULTIES[usize::from(now.difficulty)].into()));
        }
        if before.gamemode != now.gamemode {
            put(gameplay, "gamemode", Some(GAMEMODES[usize::from(now.gamemode)].into()));
        }
        if before.whitelist != now.whitelist {
            put(gameplay, "whitelist", Some(now.whitelist.into()));
        }
        if before.spawn != now.spawn {
            put(gameplay, "spawn", now.spawn.map(spawn_table));
        }
        rewrite(path, &source, &document.to_string())
    };
    store().map_err(|error| error.to_string())
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    read_edited(path, &Edited::new())
}

/// The file, or what it would be.
fn read_edited<T: DeserializeOwned>(path: &Path, files: &Edited) -> Result<T> {
    let source = match files.get(path) {
        Some(text) => text.clone(),
        None => fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?,
    };
    toml::from_str(&source).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn write_temp(path: &Path, contents: &str) -> Result<PathBuf> {
    let temp = path.with_extension("toml.tmp");
    let mut file = File::create(&temp)?;
    std::io::Write::write_all(&mut file, contents.as_bytes())?;
    file.sync_all()?;
    Ok(temp)
}

/// Replace a configuration file, with the line endings it had.
fn rewrite(path: &Path, before: &str, contents: &str) -> Result<()> {
    let mut contents = contents.replace("\r\n", "\n");
    if before.contains("\r\n") {
        contents = contents.replace('\n', "\r\n");
    }
    fs::rename(write_temp(path, &contents)?, path)?;
    Ok(())
}

/// Write the generated `storage_id` above whatever the owner has in the file. The saves belong to
/// this id, so the directories around the file can be renamed afterwards.
fn record_storage_id(path: &Path, id: &str) -> Result<()> {
    let record = || -> Result<()> {
        let source = fs::read_to_string(path)?;
        let source = source.strip_prefix('\u{feff}').unwrap_or(&source);
        let header = "# Identifies the saves of this Instance. Keep it when renaming directories.";
        rewrite(path, source, &format!("{header}\nstorage_id = \"{id}\"\n\n{source}"))
    };
    record().map_err(|error| format!("{}: cannot record storage_id: {error}", path.display()).into())
}

fn write_new(path: &Path, config: &impl Serialize) -> Result<()> {
    let temp = write_temp(path, &toml::to_string_pretty(config)?)?;
    if path.try_exists()? {
        return Err(format!("{} already exists", path.display()).into());
    }
    fs::rename(temp, path)?;
    Ok(())
}

fn folders(root: &Path, names: &[&str]) -> Result<()> {
    for name in names {
        fs::create_dir_all(root.join(name))?;
    }
    Ok(())
}

pub fn lock(root: &Path) -> Result<File> {
    folders(root, &["state"])?;
    let path = root.join("state/layout.lock");
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)?;
    file.try_lock().map_err(|error| {
        format!("Cannot lock {}. Stop the server using this directory first. {error}", path.display())
    })?;
    Ok(file)
}

/// Read the configuration for the start of the server. A new folder gets one, and new Instances what they need.
pub fn load(root: &Path) -> Result<Loaded> {
    let any = root.join("server.toml").try_exists()? || root.join("network.toml").try_exists()? || root.join(UPGRADE_MARKER).try_exists()?;
    if !any {
        begin(root)?;
    }
    let ended = instances::tidy(root);
    let mut loaded = read_all(root, &Edited::new())?;
    loaded.ended = ended;
    std::mem::take(&mut loaded.missing).add()?;
    Ok(loaded)
}

/// Read the configuration and change nothing.
fn read_all(root: &Path, files: &Edited) -> Result<Loaded> {
    let server = root.join("server.toml");
    let network = root.join("network.toml");
    if root.join(UPGRADE_MARKER).try_exists()? {
        return Err("Layout upgrade is incomplete. Run atomic-server upgrade to resume it.".into());
    }
    let standalone = server.try_exists()?;
    let network_exists = network.try_exists()?;
    if standalone && network_exists {
        return Err(
            "Both server.toml and network.toml exist. Keep only the configuration for the layout you want to open."
                .into(),
        );
    }
    let loaded = if network_exists {
        load_network(root, read_edited(&network, files)?, files)?
    } else if standalone {
        load_standalone(root, &server, files)?
    } else {
        return Err("There is neither a server.toml nor a network.toml".into());
    };
    velocity::check(loaded.velocity.as_ref(), loaded.online_mode)?;
    Ok(loaded)
}

/// The configuration of a new server.
fn begin(root: &Path) -> Result<()> {
    for folder in ["services", "worlds", "state"] {
        let path = root.join(folder);
        if path.try_exists()?
            && fs::read_dir(path)?.any(|entry| entry.map_or(true, |entry| entry.file_name() != "layout.lock"))
        {
            return Err(format!(
                "Found existing data in {folder}/. Restore server.toml or network.toml before starting."
            )
            .into());
        }
    }
    write_new(&root.join("server.toml"), &Standalone::default())
}

fn load_standalone(root: &Path, server: &Path, files: &Edited) -> Result<Loaded> {
    let config: Standalone = read_edited(server, files)?;
    let server = server.to_owned();
    let site = Site {
        scope: Scope::Instance,
        service: Some("survival"),
        instance: Some(STANDALONE_ID),
        folders: vec![root.join("plugins")],
        config: &server,
        off: &[&config.plugins_off],
    };
    let plugins = site.plugins(&config.plugins, &config.plugin)?;
    let lists = AllLists::from([(At::Instance(STANDALONE_ID.into()), Lists { on: config.plugins, off: config.plugins_off })]);
    let mut operators = Operators::default();
    operators.found(STANDALONE_ID, &server, &root.join("worlds/survival"), config.gameplay.operators.as_deref())?;
    let instance = config
        .gameplay
        .instance(STANDALONE_ID.into(), root.join("worlds/survival"), server.clone(), false)
        .map_err(|error| format!("{}: {error}", server.display()))?;
    let folders = ["plugins", "scripts", "datapacks", "worlds/survival", "schematics", "imports", "holograms", "state", "logs"].map(|f| root.join(f)).to_vec();
    let instances = BTreeMap::from([("main".into(), Arc::new(instance))]);
    let service = Service { routing: Routing::Fixed("main".into()), private: false, instances };
    Ok(Loaded {
        network: false,
        entry_service: "survival".into(),
        motd: None,
        services: BTreeMap::from([("survival".into(), service)]),
        plugins,
        lists,
        operators,
        bind: config.bind,
        metrics_bind: config.metrics_bind,
        online_mode: config.online_mode,
        velocity: config.velocity,
        joins: config.joins,
        pack: packs::load(root, &config.resource_pack.unwrap_or_default())?,
        skins: config.skins,
        logs: config.logs,
        missing: Missing { folders, ..Missing::default() },
        ended: Vec::new(),
        notes: Vec::new(),
    })
}

fn configured_directories(root: &Path, config_file: &str) -> Result<BTreeMap<String, PathBuf>> {
    let mut paths = BTreeMap::new();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(paths),
        Err(e) => return Err(format!("{}: {e}", root.display()).into()),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() || !path.join(config_file).try_exists()? {
            continue;
        }
        let name = entry.file_name().into_string().map_err(|_| "Configuration directory name must be UTF-8")?;
        validate_name(&name)?;
        paths.insert(name, path);
    }
    Ok(paths)
}

/// A renamed Instance keeps the id of its first name, and the saves of a removed one stay. A new one of that name cannot
/// have the same id.
fn unused_storage_id(ids: &BTreeSet<String>, name: &str) -> String {
    std::iter::once(name.to_owned())
        .chain((2..).map(|n| format!("{name}.{n}")))
        .find(|id| !ids.contains(id))
        .expect("unbounded candidates")
}

fn load_network(root: &Path, config: Network, files: &Edited) -> Result<Loaded> {
    let network_file = root.join("network.toml");
    let shared = root.join("plugins");
    let site = Site { scope: Scope::Network, service: None, instance: None, folders: vec![shared.clone()], config: &network_file, off: &[&config.plugins_off] };
    let mut plugins = site.plugins(&config.plugins, &config.plugin)?;
    let mut lists = AllLists::new();
    // Where plugins are off: the place, its Service and the names.
    let mut switched: Vec<(At, String, Vec<String>)> = Vec::new();
    let mut operators = Operators { switchers: config.operators, ..Operators::default() };
    let mut services = BTreeMap::new();
    let mut found = Vec::new();
    let mut ids = BTreeSet::new();
    for (name, path) in configured_directories(&root.join("services"), "service.toml")? {
        let service: ServiceFile = read_edited(&path.join("service.toml"), files)?;
        let mut instances = Vec::new();
        for (instance_name, instance_path) in configured_directories(&path.join("instances"), "instance.toml")? {
            let instance_file = instance_path.join("instance.toml");
            let file: InstanceFile = read_edited(&instance_file, files)?;
            if let Some(id) = &file.storage_id {
                validate_storage_id(id)?;
                if !ids.insert(id.clone()) {
                    return Err(format!(
                        "{}: duplicate storage_id {id:?}. Remove the line from a copied Instance to give it its own saves.",
                        instance_file.display()
                    )
                    .into());
                }
            }
            instances.push((instance_name, instance_path, file));
        }
        found.push((name, service, instances));
    }
    let mut missing = Missing::default();
    let known_file = root.join(STORAGE_IDS);
    let known: BTreeSet<String> = match fs::read_to_string(&known_file) {
        Ok(text) => text.lines().map(Into::into).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(format!("{}: {e}", known_file.display()).into()),
    };
    for (name, file, configured) in found {
        let mut instances = BTreeMap::new();
        let service_path = root.join("services").join(&name);
        let service_file = service_path.join("service.toml");
        let near = vec![service_path.join("plugins"), shared.clone()];
        let site = Site { scope: Scope::Service, service: Some(&name), instance: None, folders: near.clone(), config: &service_file, off: &[&config.plugins_off, &file.plugins_off] };
        plugins.extend(site.plugins(&file.plugins, &file.plugin)?);
        let service_off = file.plugins_off;
        switched.push((At::Service(name.clone()), name.clone(), service_off.clone()));
        lists.insert(At::Service(name.clone()), Lists { on: file.plugins, off: service_off.clone() });
        let private = file.private;
        for (instance_name, instance_path, file) in configured {
            let instance_file = instance_path.join("instance.toml");
            let id = match file.storage_id {
                Some(id) => id,
                None => {
                    let first = format!("{name}.{instance_name}");
                    // Somebody may have written the file anew. The saves next to it tell whose it is.
                    let saves = atomic_core::panel::tenant_root_dir(&instance_path.join("worlds/survival"), &first);
                    let id = if !ids.contains(&first) && saves.try_exists()? {
                        first
                    } else {
                        unused_storage_id(&ids.union(&known).cloned().collect(), &first)
                    };
                    ids.insert(id.clone());
                    missing.storage_ids.push((instance_file.clone(), id.clone()));
                    id
                }
            };
            let nearest = [instance_path.join("plugins")].into_iter().chain(near.clone()).collect();
            let site = Site {
                scope: Scope::Instance,
                service: Some(&name),
                instance: Some(&id),
                folders: nearest,
                config: &instance_file,
                off: &[&config.plugins_off, &service_off, &file.plugins_off],
            };
            plugins.extend(site.plugins(&file.plugins, &file.plugin)?);
            switched.push((At::Instance(id.clone()), name.clone(), file.plugins_off.clone()));
            lists.insert(At::Instance(id.clone()), Lists { on: file.plugins, off: file.plugins_off });
            let worlds = instance_path.join("worlds/survival");
            operators.found(&id, &instance_file, &worlds, file.gameplay.operators.as_deref())?;
            let instance = file
                .gameplay
                .instance(id, worlds, instance_file.clone(), private || file.private)
                .map_err(|error| format!("{}: {error}", instance_file.display()))?;
            missing.folders.extend(["plugins", "scripts", "datapacks", "worlds/survival"].map(|f| instance_path.join(f)));
            instances.insert(instance_name, Arc::new(instance));
        }
        // Plugins fill one that has none.
        if instances.is_empty() && !matches!(file.routing, Route::Plugin) {
            return Err(format!("Service {name:?} has no configured Instances. Only a Service with routing = \"plugin\" can do without").into());
        }
        let routing = match (file.routing, file.instance, file.handler) {
            (Route::Fixed, Some(target), None) if instances.contains_key(&target) => Routing::Fixed(target),
            (Route::Fixed, _, None) => {
                return Err(format!("Service {name:?} needs an existing Instance in the instance setting").into());
            }
            (Route::FewestPlayers, None, None) => Routing::FewestPlayers,
            (Route::Random, None, None) => Routing::Random,
            (Route::Plugin, None, Some(both)) => match both.split_once('/') {
                Some((plugin, handler)) if !plugin.is_empty() && !handler.is_empty() => Routing::Plugin { plugin: plugin.into(), handler: handler.into() },
                _ => return Err(format!("Service {name:?}: handler is the name of a plugin and that of its router, such as \"bedwars/arena\"").into()),
            },
            (Route::Plugin, None, None) => return Err(format!("Service {name:?} needs a handler for plugin routing, such as \"bedwars/arena\"").into()),
            (_, Some(_), _) => return Err(format!("Service {name:?} can only set instance with fixed routing").into()),
            (_, _, Some(_)) => return Err(format!("Service {name:?} can only set handler with plugin routing").into()),
        };
        missing.folders.extend(["plugins", "instances"].map(|f| service_path.join(f)));
        services.insert(name, Service { routing, private, instances });
    }
    // Ids of those that plugins make are never used twice, so nobody has to remember them.
    let (configured, mut notes) = (ids.clone(), Vec::new());
    for persistent in [false, true] {
        for (service, name, folder) in instances::folders(root, persistent).into_iter().filter(|f| f.2.join(instances::CONFIG).is_file()) {
            let mut add = || -> Result<()> {
                let Some(to) = services.get_mut(&service) else { return Err(format!("there is no Service {service}").into()) };
                let (mut instance, template, off) = open_made(&root.join(TEMPLATES), &folder, None, to.private, files)?;
                instance.made = Some(Made { template: template.ok_or("it was not made from a Template")?, persistent });
                if to.instances.contains_key(&name) || !ids.insert(instance.storage_id.clone()) {
                    return Err("there is another Instance with its name or storage_id".into());
                }
                let at = At::Instance(instance.storage_id.clone());
                lists.insert(at.clone(), Lists { on: Vec::new(), off: off.clone() });
                switched.push((at, service.clone(), off));
                to.instances.insert(name.clone(), Arc::new(instance));
                Ok(())
            };
            if let Err(why) = add() {
                notes.push(format!("{service}/{name} in {} stays closed: {why}", folder.display()));
            }
        }
    }
    lists.insert(At::Network, Lists { on: config.plugins, off: config.plugins_off });
    for plugin in &mut plugins {
        let inside = |at: &At, service: &str| match plugin.scope {
            Scope::Network => true,
            Scope::Service => plugin.service.as_deref() == Some(service) && matches!(at, At::Instance(_)),
            Scope::Instance => false,
        };
        let off = switched.iter().filter(|(at, service, names)| inside(at, service) && names.contains(&plugin.name));
        plugin.off = off.map(|s| s.0.clone()).collect();
        plugin.off.sort();
    }
    if !services.contains_key(&config.entry_service) {
        return Err(format!("entry_service {:?} does not name a configured Service", config.entry_service).into());
    }
    if !configured.is_subset(&known) {
        let all: String = configured.union(&known).map(|id| format!("{id}\n")).collect();
        missing.known_ids = Some((known_file, all));
    }
    missing.folders.extend(["plugins", "scripts", "schematics", "imports", "holograms", "templates", "state", "runtime", "logs"].map(|f| root.join(f)));
    Ok(Loaded {
        network: true,
        entry_service: config.entry_service,
        motd: config.motd,
        services,
        plugins,
        lists,
        operators,
        bind: config.bind,
        metrics_bind: config.metrics_bind,
        online_mode: config.online_mode,
        velocity: config.velocity,
        joins: config.joins,
        pack: packs::load(root, &config.resource_pack.unwrap_or_default())?,
        skins: config.skins,
        logs: config.logs,
        missing,
        ended: Vec::new(),
        notes,
    })
}

/// An Instance that is not from the configuration, its Template and its `plugins_off`. With an id and the name of a
/// Template, its file is written first.
fn open_made(
    templates: &Path,
    folder: &Path,
    new: Option<(&str, &str)>,
    private: bool,
    files: &Edited,
) -> Result<(Instance, Option<String>, Vec<String>)> {
    let path = folder.join(instances::CONFIG);
    if let Some((id, template)) = new {
        let from = templates.join(template).join(instances::CONFIG);
        let source = match fs::read_to_string(&from) {
            Ok(source) => source,
            // The settings are those of any new Instance then.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", from.display()).into()),
        };
        let source = source.strip_prefix('\u{feff}').unwrap_or(&source);
        let file: InstanceFile = toml::from_str(source).map_err(|e| format!("{}: {e}", from.display()))?;
        if !file.plugins.is_empty() || !file.plugins_off.is_empty() || !file.plugin.is_empty() {
            let why = "a Template cannot have plugins of its own. Enable them for the Service, and all of its Instances have them";
            return Err(format!("{}: {why}", from.display()).into());
        }
        let mut document: toml_edit::DocumentMut = source.parse()?;
        document.remove("storage_id");
        document.remove("template");
        let header = "# The server made this from a Template, for a plugin.";
        fs::write(&path, format!("{header}\nstorage_id = \"{id}\"\ntemplate = \"{template}\"\n\n{document}"))?;
    }
    let file: InstanceFile = read_edited(&path, files)?;
    let id = file.storage_id.ok_or_else(|| format!("{} has no storage_id", path.display()))?;
    validate_storage_id(&id)?;
    let instance = file.gameplay.instance(id, folder.join("worlds/survival"), path.clone(), private || file.private);
    Ok((instance.map_err(|e| format!("{}: {e}", path.display()))?, file.template, file.plugins_off))
}

pub fn upgrade(root: &Path, preview: bool) -> Result<()> {
    let from = root.join("server.toml");
    let to = root.join("network.toml");
    let backup = root.join(BACKUP_CONFIG);
    let marker = root.join(UPGRADE_MARKER);
    let service = root.join("services/survival");
    let instance = service.join("instances/main");
    let resuming = marker.try_exists()?;
    if !resuming && (to.try_exists()? || backup.try_exists()? || service.try_exists()?) {
        return Err("Upgrade requires a standalone server and an unused services/survival path.".into());
    }
    if !backup.try_exists()? {
        // Operators keep their rights, whatever happens to the files.
        let loaded = load(root).or_else(|e| if resuming { load_standalone(root, &from, &Edited::new()) } else { Err(e) })?;
        let disk = Arc::new(Disk::start()?);
        let permissions = loaded.permissions(root, &disk)?;
        let plan = if preview { migrate::plan(&loaded.operators, &permissions) } else { migrate::apply(root, &loaded.operators, &permissions)? };
        plan.iter().for_each(|line| println!("{line}"));
    }
    let config: Standalone = read(if backup.try_exists()? { &backup } else { &from })?;
    config.gameplay.clone().instance(STANDALONE_ID.into(), instance.join("worlds/survival"), from.clone(), false)?;
    println!("Upgrade standalone into survival/main. Keep the existing worlds, player data and listener settings.");
    if preview {
        return Ok(());
    }
    if resuming && to.try_exists()? {
        if from.try_exists()? || !backup.try_exists()? {
            return Err(
                "Conflicting layout files during upgrade. Check server.toml, network.toml and the upgrade backup."
                    .into(),
            );
        }
        load_network(root, read(&to)?, &Edited::new())?;
        fs::remove_file(marker)?;
        return Ok(());
    }
    if !resuming {
        File::create(&marker)?.sync_all()?;
    }
    fs::create_dir_all(&instance)?;
    let service_config = service.join("service.toml");
    if !service_config.try_exists()? {
        write_new(
            &service_config,
            &ServiceFile {
                routing: Route::Fixed,
                instance: Some("main".into()),
                handler: None,
                private: false,
                plugins: Vec::new(),
                plugins_off: Vec::new(),
                plugin: PluginTables::new(),
            },
        )?;
    }
    let network = Network {
        bind: config.bind,
        metrics_bind: config.metrics_bind,
        online_mode: config.online_mode,
        velocity: config.velocity,
        entry_service: "survival".into(),
        motd: None,
        operators: Vec::new(),
        plugins: Vec::new(),
        plugins_off: Vec::new(),
        scripts: Vec::new(),
        joins: config.joins,
        resource_pack: config.resource_pack,
        skins: config.skins,
        logs: config.logs,
        plugin: PluginTables::new(),
    };
    let instance_config = instance.join("instance.toml");
    if !instance_config.try_exists()? {
        write_new(
            &instance_config,
            &InstanceFile {
                storage_id: Some(STANDALONE_ID.into()),
                template: None,
                private: false,
                plugins: config.plugins,
                plugins_off: config.plugins_off,
                scripts: config.scripts,
                gameplay: config.gameplay,
                plugin: config.plugin,
            },
        )?;
    }
    for name in ["worlds", "plugins", "scripts", "datapacks"] {
        let source = root.join(name);
        let target = instance.join(name);
        if source.try_exists()? {
            if target.try_exists()? {
                return Err(format!(
                    "Upgrade has both {} and {}. Resolve the duplicate before resuming.",
                    source.display(),
                    target.display()
                )
                .into());
            }
            fs::rename(source, target)?;
        }
    }
    if !backup.try_exists()? {
        fs::rename(from, backup)?;
    }
    write_new(&to, &network)?;
    load_network(root, network, &Edited::new())?;
    fs::remove_file(marker)?;
    println!("Network layout is ready. Original settings are in {BACKUP_CONFIG}.");
    Ok(())
}

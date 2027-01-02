//! `atomic-server test-host`: a server for tests. It reads one JSON object per line and answers each with one.
//! Time only passes when it is told to, and its players log in over TCP like the game does.
//!
//! `docs/sdk/testing.md` lists what it can do. The crate `atomic-test` speaks to it for Rust.

mod client;

use atomic_core::conn::handle_connection;
use atomic_core::layout::Layout;
use atomic_core::plugins::values;
use atomic_core::tenant::TenantRuntime;
use atomic_core::{Hypervisor, HypervisorConfig};
use atomic_plugin_api::{BlockPos, Dimension, World};
use client::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Answer = Result<Value, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestPlugin {
    /// Path of the .wasm file.
    file: PathBuf,
    /// Its name in the configuration; the name of the file unless it is given.
    name: Option<String>,
    /// `network`, a Service, or an Instance such as `survival/main`.
    #[serde(default = "network")]
    on: String,
    #[serde(default)]
    config: serde_json::Map<String, Value>,
    #[serde(default)]
    transfers: Vec<String>,
}

fn network() -> String {
    "network".into()
}

fn one() -> u32 {
    1
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Do {
    /// Start a Network. Either from `root`, a folder with configuration files, or from `instances` and `plugins`.
    Start {
        root: Option<PathBuf>,
        #[serde(default)]
        instances: Vec<String>,
        #[serde(default)]
        plugins: Vec<TestPlugin>,
        /// More for the `[gameplay]` of an Instance, by address.
        #[serde(default)]
        gameplay: BTreeMap<String, serde_json::Map<String, Value>>,
        /// Files to put into the folder on top, by path.
        #[serde(default)]
        files: BTreeMap<String, String>,
    },
    /// Stop the server and start it again in the same folder.
    Restart,
    Stop,
    /// With `bare`, the client says nothing about itself, like a simple bot.
    Join { player: String, #[serde(default)] bare: bool },
    Leave { player: String },
    Tick {
        #[serde(default = "one")]
        count: u32,
    },
    /// Tick until the transfers, jobs and messages that are under way are done.
    Settle,
    Command { player: String, line: String },
    Chat { player: String, message: String },
    /// Complete a line.
    Suggest { player: String, line: String },
    Hold { player: String, slot: u8 },
    /// Use what is in the hand.
    UseItem { player: String },
    /// Press the attack button at nothing, which only swings the arm.
    LeftClick { player: String },
    /// Let go of the use button: a drawn bow shoots.
    ReleaseItem { player: String },
    /// Press the key that swaps both hands.
    SwapHands { player: String },
    /// The keys that are held down from now on: `forward`, `back`, `left`, `right`, `jump`, `sneak` and `sprint`.
    Keys { player: String, keys: Vec<String> },
    /// Press a button of the open dialog.
    Press { player: String, button: String, #[serde(default)] answers: BTreeMap<String, Value> },
    /// Turn the head.
    Look { player: String, yaw: f32, pitch: f32 },
    /// Click a block with the use button.
    UseBlock { player: String, pos: [i32; 3], #[serde(default = "top")] face: i32 },
    /// Break a block: at once in creative mode, by digging otherwise.
    BreakBlock { player: String, pos: [i32; 3] },
    /// Throw what is in the hand.
    Drop { player: String, #[serde(default)] all: bool },
    UseEntity { player: String, entity: i32, #[serde(default)] sneak: bool },
    AttackEntity { player: String, entity: i32, #[serde(default)] sneak: bool },
    /// The NPCs and holograms a player sees.
    Figures { player: String },
    /// Click a slot of the open menu.
    Click { player: String, slot: i16, #[serde(default)] right: bool, #[serde(default)] shift: bool },
    CloseMenu { player: String },
    Move { player: String, to: [f64; 3] },
    Respawn { player: String },
    /// Everything about a player.
    Player { player: String },
    /// What a player was told since the last time.
    Messages { player: String },
    /// Run a line in the console of the server.
    Console { line: String },
    /// Run a vanilla command in an Instance as a command block would.
    Run { instance: String, line: String },
    Block { instance: String, #[serde(default)] world: World, #[serde(default)] dimension: Dimension, pos: [i32; 3] },
    Entities { instance: String },
    /// Every message to a plugin since the last time.
    Trace,
    Stats { instance: String },
}

fn top() -> i32 {
    1
}

struct Server {
    root: PathBuf,
    /// Removes the folder at the end, if it is not somebody else's.
    own: bool,
    hv: Arc<Hypervisor>,
    layout: Arc<Layout>,
    address: SocketAddr,
    clients: BTreeMap<String, Client>,
    listener: tokio::task::JoinHandle<()>,
    runtime: tokio::runtime::Runtime,
    _lock: fs::File,
}

fn toml_string(value: &Value) -> Result<String, String> {
    toml::Value::try_from(value).map(|v| v.to_string()).map_err(|e| e.to_string())
}

/// The part of a configuration file that enables plugins.
fn enable(plugins: &[&TestPlugin], out: &mut String) -> Result<Vec<(String, PathBuf)>, String> {
    let name = |p: &TestPlugin| {
        let stem = p.file.file_stem().and_then(|s| s.to_str()).unwrap_or_default().replace('_', "-");
        p.name.clone().unwrap_or(stem)
    };
    let names: Vec<String> = plugins.iter().map(|p| name(p)).collect();
    let _ = writeln!(out, "plugins = {}", toml_string(&json!(names))?);
    let mut tables = String::new();
    for (name, p) in names.iter().zip(plugins) {
        let table = json!({ "plugin": { name: { "transfers": p.transfers, "config": p.config } } });
        tables += &toml::to_string(&table).map_err(|e| e.to_string())?;
    }
    out.push('\0');
    out.push_str(&tables);
    Ok(names.into_iter().zip(plugins.iter().map(|p| p.file.clone())).collect())
}

/// Write the files of a Network for a test. The first Instance is where players arrive.
fn write_network(
    root: &Path, instances: &[String], plugins: &[TestPlugin], gameplay: &BTreeMap<String, serde_json::Map<String, Value>>,
) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let first = instances.first().ok_or("Give `instances`, such as [\"lobby/main\"], or a `root` folder")?;
    let mut services: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for address in instances {
        let (service, instance) = address.split_once('/').ok_or(format!("{address:?} is no Instance. Write lobby/main"))?;
        services.entry(service).or_default().push(instance);
    }
    for p in plugins {
        let known = p.on == "network" || services.contains_key(p.on.as_str()) || instances.contains(&p.on);
        if !known {
            return Err(format!("{} is on {:?}, which is neither network nor one of the instances", p.file.display(), p.on));
        }
    }
    // Settings come first, then tables; `enable` puts a mark between its two halves.
    let put = |path: &Path, on: &str, settings: &str, tables: &str| -> Result<(), String> {
        let here: Vec<&TestPlugin> = plugins.iter().filter(|p| p.on == on).collect();
        let mut enabled = String::new();
        let files = enable(&here, &mut enabled)?;
        let (list, own) = enabled.split_once('\0').unwrap_or((&enabled, ""));
        let folder = path.parent().unwrap_or(root).join("plugins");
        fs::create_dir_all(&folder).map_err(io)?;
        for (name, file) in files {
            fs::copy(&file, folder.join(format!("{name}.wasm"))).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        fs::write(path, format!("{settings}{list}{tables}{own}")).map_err(io)
    };
    let entry = first.split('/').next().unwrap_or_default();
    let settings = format!("bind = \"127.0.0.1:0\"\nmetrics_bind = \"127.0.0.1:0\"\nentry_service = \"{entry}\"\n");
    put(&root.join("network.toml"), "network", &settings, "")?;
    for (service, names) in &services {
        let folder = root.join("services").join(service);
        fs::create_dir_all(&folder).map_err(io)?;
        let routing = format!("routing = \"fixed\"\ninstance = \"{}\"\n", names[0]);
        put(&folder.join("service.toml"), service, &routing, "")?;
        for name in names {
            let address = format!("{service}/{name}");
            let folder = folder.join("instances").join(name);
            fs::create_dir_all(&folder).map_err(io)?;
            // Terrain is the same in every run.
            let seed = atomic_storage::AtomicStore::tenant_hash(&format!("{service}.{name}")) as i64;
            let mut play = json!({ "level_type": "flat", "difficulty": "peaceful", "view_distance": 2, "seed": seed });
            for (key, value) in gameplay.get(&address).into_iter().flatten() {
                play[key] = value.clone();
            }
            let play = toml::to_string(&json!({ "gameplay": play })).map_err(|e| e.to_string())?;
            put(&folder.join("instance.toml"), &address, "", &play)?;
        }
    }
    Ok(())
}

impl Server {
    fn open(root: PathBuf, own: bool) -> Result<Self, String> {
        let text = |e: Box<dyn std::error::Error>| e.to_string();
        let lock = crate::layout::lock(&root).map_err(text)?;
        let mut loaded = crate::layout::load(&root).map_err(text)?;
        // Clients of tests connect without a proxy.
        loaded.velocity = None;
        let online_mode = loaded.online_mode;
        // Tests decide when there is a tick, and nobody could join in between. They do not ask Mojang for anything.
        let server = |loaded: &mut crate::layout::Loaded| {
            loaded.joins.max_per_tick = 0;
            loaded.skins.on_join = false;
        };
        let adjust = crate::layout::Adjust { server: Box::new(server), ..crate::layout::Adjust::nothing() };
        adjust.apply(&mut loaded);
        let layout = loaded.open(&root, adjust).map_err(text)?;
        layout.plugins.start_trace();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        let config = HypervisorConfig {
            data_dir: root.join("state"),
            storage_shards: 1,
            max_view_distance: 32,
            spawn_ambient_mobs: false,
            online_mode,
            ..HypervisorConfig::default()
        };
        atomic_world::chunk_store::keep_in(&root.join("state/pregenerated"));
        let hv = Hypervisor::with_layout(config, Some(Arc::clone(&layout))).map_err(|e| e.to_string())?;
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let accept = Arc::clone(&hv);
        let listener = runtime.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(handle_connection(stream, Arc::clone(&accept)));
            }
        });
        Ok(Self { root, own, hv, layout, address, clients: BTreeMap::new(), listener, runtime, _lock: lock })
    }

    fn stop(self) -> Result<(PathBuf, bool), String> {
        let Self { root, own, hv, clients, listener, runtime, .. } = self;
        drop(clients);
        listener.abort();
        hv.stop();
        runtime.shutdown_timeout(Duration::from_secs(2));
        Ok((root, own))
    }

    fn client(&self, name: &str) -> Result<&Client, String> {
        self.clients.get(name).ok_or_else(|| format!("{name} has not joined"))
    }

    fn act(&self, name: &str, action: impl FnOnce(&Client)) -> Answer {
        action(self.client(name)?);
        Ok(Value::Null)
    }

    fn instance(&self, address: &str) -> Result<Arc<TenantRuntime>, String> {
        let place = self.layout.permissions.place(address).ok_or_else(|| format!("There is no Instance {address}"))?;
        let awake = self.hv.active_tenants.iter().find(|t| t.host == place.id).map(|t| Arc::clone(t.value()));
        awake.ok_or_else(|| format!("{address} is asleep, because nobody is there"))
    }

    fn tick(&self, count: u32) {
        for _ in 0..count {
            self.hv.tick_all_active();
            self.wait_for_terrain();
        }
        self.clients.values().for_each(Client::sync);
    }

    /// A tick takes no time here, so land that is read or generated next to the game would come many ticks later than it
    /// does for players, and is empty until then.
    fn wait_for_terrain(&self) {
        let until = Instant::now() + Duration::from_secs(20);
        let waits = |t: &TenantRuntime| t.inner.lock().worlds.all().any(|w| w.source.asked_for() > 0);
        while self.hv.active_tenants.iter().any(|t| waits(t.value())) && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Jobs under way, with their Instance.
    fn jobs(&self) -> BTreeSet<(String, u64)> {
        let of = |t: &TenantRuntime| t.inner.lock().jobs().into_iter().map(|op| (t.host.clone(), op)).collect::<Vec<_>>();
        self.hv.active_tenants.iter().flat_map(|t| of(t.value())).collect()
    }

    /// Whether messages, players or large edits are on their way.
    fn busy(&self) -> bool {
        let here = self.hv.active_tenants.iter().any(|t| {
            let g = t.inner.lock();
            t.has_letters() || g.players.values().any(|p| p.control.as_ref().is_some_and(|c| c.busy.load(std::sync::atomic::Ordering::Acquire)))
        });
        let edits = self.hv.active_tenants.iter().any(|t| t.is_editing());
        here || edits || self.layout.is_making() || atomic_core::worlds::make::busy() || self.clients.iter().any(|(name, c)| c.travels() || !c.seen().closed && self.find(name).is_none())
    }

    fn settle(&self) -> Answer {
        let until = Instant::now() + Duration::from_secs(20);
        self.tick(1);
        // Plugins may start jobs again and again. Only those that are under way now are waited for.
        let jobs = self.jobs();
        loop {
            while self.busy() || !jobs.is_disjoint(&self.jobs()) {
                if Instant::now() > until {
                    return Err("Something is still under way after 20 seconds".into());
                }
                std::thread::sleep(Duration::from_millis(2));
                self.tick(1);
            }
            // Plugins hear of it in the next tick. What they do then may take a while again, such as sending players to
            // the arena that was just made.
            self.tick(2);
            if !self.busy() {
                return Ok(Value::Null);
            }
        }
    }

    /// The Instance a player is in.
    fn find(&self, name: &str) -> Option<Arc<TenantRuntime>> {
        let has = |t: &TenantRuntime| t.inner.lock().players.values().any(|p| p.username.eq_ignore_ascii_case(name));
        self.hv.active_tenants.iter().map(|t| Arc::clone(t.value())).find(|t| has(t))
    }

    fn player(&self, name: &str) -> Answer {
        let client = self.client(name)?;
        client.sync();
        let dialog = client.dialog();
        let seen = client.seen();
        let Some(tenant) = self.find(name) else {
            return Ok(json!({ "name": name, "online": !seen.closed }));
        };
        let g = tenant.inner.lock();
        let p = g.players.values().find(|p| p.username.eq_ignore_ascii_case(name)).ok_or("The player just left")?;
        let menu = seen.window.as_ref().map(|(_, title)| json!({ "title": title, "slots": tenant.menu_items(&g, p) }));
        let inventory: Vec<_> = (0..=40).filter_map(values::slot).map(|i| values::item(&p.inventory.slots[i])).collect();
        Ok(json!({
            "name": p.username,
            "online": true,
            "id": p.uuid.to_string(),
            "instance": self.layout.address(&tenant.host),
            "position": values::position(p),
            "gamemode": values::gamemode(p.gamemode),
            "health": p.vitals.health,
            "food": p.vitals.food,
            "level": p.vitals.xp_level,
            "experience": p.vitals.xp_progress,
            "held_slot": p.held_slot,
            "inventory": inventory,
            "menu": menu,
            "sidebar": seen.sidebar(),
            "bars": seen.bars.values().map(|(title, progress)| json!({ "title": title, "progress": progress })).collect::<Vec<_>>(),
            "dialog": dialog.map(|(title, text, buttons)| json!({ "title": title, "text": text, "buttons": buttons })),
            "resource_pack": seen.pack,
            "commands": seen.commands,
            "shown_name": tenant.shown_name(p),
        }))
    }

    /// Dig through the block however long it takes.
    fn break_block(&self, name: &str, pos: BlockPos) -> Answer {
        let (client, at) = (self.client(name)?, values::pos(pos));
        let tenant = self.find(name).ok_or("The player is on the way")?;
        let creative = tenant.inner.lock().players.values().any(|p| p.username.eq_ignore_ascii_case(name) && p.gamemode == 1);
        client.dig(0, at);
        if !creative {
            // Say at once that it is done. The server goes on until it really is, which takes its time.
            client.dig(2, at);
            let until = Instant::now() + Duration::from_secs(10);
            let digs = || tenant.with_player(name, |p, _| p.dig.destroying.is_some() || p.dig.delayed.is_some());
            while digs() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
                self.tick(1);
            }
        }
        self.tick(1);
        Ok(Value::Null)
    }

    fn run(&mut self, what: Do) -> Answer {
        match what {
            Do::Start { .. } | Do::Restart | Do::Stop => unreachable!("handled by the caller"),
            Do::Join { player, bare } => {
                // Whoever is here already with this name goes, unless the server refuses the new one.
                let client = Client::join(self.address, &player, bare)?;
                self.clients.insert(player, client);
                self.tick(2);
                Ok(Value::Null)
            }
            Do::Leave { player } => {
                let id = self.find(&player).and_then(|t| {
                    t.inner.lock().players.values().find(|p| p.username.eq_ignore_ascii_case(&player)).map(|p| p.uuid)
                });
                drop(self.clients.remove(&player).ok_or_else(|| format!("{player} has not joined"))?);
                // The connection ends on a thread of its own, which may be slower than any number of ticks. It saves the
                // player before others can have the name.
                let until = Instant::now() + Duration::from_secs(5);
                let leaves = || self.find(&player).is_some() || id.is_some_and(|id| self.hv.has_session(id));
                while leaves() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
                self.tick(1);
                Ok(Value::Null)
            }
            Do::Tick { count } => {
                self.tick(count.min(1_000_000));
                Ok(Value::Null)
            }
            Do::Settle => self.settle(),
            Do::Command { player, line } => self.act(&player, |c| c.command(&line)),
            Do::Chat { player, message } => self.act(&player, |c| c.chat(&message)),
            Do::Suggest { player, line } => Ok(json!(self.client(&player)?.suggest(&line))),
            Do::Hold { player, slot } => self.act(&player, |c| c.hold(i16::from(slot))),
            Do::UseItem { player } => self.act(&player, |c| c.use_item(0)),
            Do::LeftClick { player } => self.act(&player, |c| c.swing()),
            Do::ReleaseItem { player } => self.act(&player, |c| c.dig(5, atomic_protocol::types::BlockPos::new(0, 0, 0))),
            Do::SwapHands { player } => self.act(&player, |c| c.dig(6, atomic_protocol::types::BlockPos::new(0, 0, 0))),
            Do::Keys { player, keys } => {
                let mut bits = 0;
                for key in &keys {
                    let all = ["forward", "back", "left", "right", "jump", "sneak", "sprint"];
                    bits |= 1 << all.iter().position(|k| k == key).ok_or_else(|| format!("There is no key {key:?}"))?;
                }
                self.act(&player, |c| c.keys(bits))
            }
            Do::Press { player, button, answers } => {
                self.client(&player)?.press(&button, &answers)?;
                self.act(&player, |_| {})
            }
            Do::Look { player, yaw, pitch } => self.act(&player, |c| c.look(yaw, pitch)),
            Do::UseBlock { player, pos: [x, y, z], face } => {
                self.act(&player, |c| c.use_block(atomic_protocol::types::BlockPos::new(x, y, z), face, 0))
            }
            Do::BreakBlock { player, pos: [x, y, z] } => self.break_block(&player, BlockPos::new(x, y, z)),
            Do::Drop { player, all } => {
                self.act(&player, |c| c.dig(if all { 3 } else { 4 }, atomic_protocol::types::BlockPos::new(0, 0, 0)))
            }
            Do::UseEntity { player, entity, sneak } => self.act(&player, |c| c.interact(entity, 0, sneak)),
            Do::AttackEntity { player, entity, sneak } => self.act(&player, |c| c.interact(entity, 1, sneak)),
            Do::Figures { player } => {
                self.client(&player)?.sync();
                let tenant = self.find(&player).ok_or("The player is on the way")?;
                let g = tenant.inner.lock();
                let p = g.players.values().find(|p| p.username.eq_ignore_ascii_case(&player)).ok_or("The player just left")?;
                let mut all = tenant.seen_figures(&g, p);
                let seen = self.client(&player)?.seen();
                let known = &seen.entities;
                for one in &mut all {
                    let anchor = one.as_object_mut().and_then(|o| o.remove("anchor")).unwrap_or_default();
                    let Ok((id, at)) = serde_json::from_value::<(i32, [f64; 3])>(anchor) else { continue };
                    // What the server believes and what it said have to be the same.
                    let Some((Some(there), spawned)) = known.get(&id) else {
                        return Err(format!("The client of {player} does not know the entity {id} of {one}"));
                    };
                    if (0..3).any(|i| (there[i] - at[i]).abs() > 0.001) {
                        return Err(format!("The client of {player} has {one} at {there:?} instead of {at:?}"));
                    }
                    one["spawned"] = json!(spawned);
                    one["glide"] = json!(seen.glides.get(&id).copied().unwrap_or(0));
                    let texts = one.as_object_mut().and_then(|o| o.remove("texts")).unwrap_or_default();
                    let texts = serde_json::from_value::<Vec<i32>>(texts).unwrap_or_default();
                    let lines = texts.iter().filter_map(|id| seen.texts.get(id)).flat_map(|t| t.split('\n'));
                    one["lines"] = lines.collect::<Vec<_>>().into();
                }
                Ok(json!(all))
            }
            Do::Click { player, slot, right, shift } => self.act(&player, |c| c.click(slot, i8::from(right), i32::from(shift))),
            Do::CloseMenu { player } => self.act(&player, Client::close_menu),
            Do::Move { player, to } => self.act(&player, |c| c.move_to(to)),
            Do::Respawn { player } => self.act(&player, Client::respawn),
            Do::Player { player } => self.player(&player),
            Do::Messages { player } => {
                let client = self.client(&player)?;
                client.sync();
                let messages = std::mem::take(&mut client.seen().messages);
                Ok(json!(messages))
            }
            Do::Console { line } => {
                if line.trim() == "stop" {
                    return Err("Use {\"do\":\"stop\"}".into());
                }
                let lines = crate::console::run(&self.hv, &line).lines;
                self.tick(1);
                Ok(json!(lines))
            }
            Do::Run { instance, line } => {
                let result = self.instance(&instance)?.run_as_server(&line);
                self.clients.values().for_each(Client::sync);
                Ok(json!({ "success": result.0, "result": result.1 }))
            }
            Do::Block { instance, world, dimension, pos: [x, y, z] } => {
                let tenant = self.instance(&instance)?;
                let mut g = tenant.inner.lock();
                let dim = values::dimension(&g, world, dimension).map_err(|e| e.message)?;
                let world = g.world_for_mut(dim);
                Ok(json!(values::block(world.get_block(atomic_protocol::types::BlockPos::new(x, y, z)))))
            }
            Do::Entities { instance } => {
                let tenant = self.instance(&instance)?;
                let g = tenant.inner.lock();
                let all: Vec<_> = g.entity_views().iter().filter_map(|e| values::entity(&g, e.eid)).collect();
                Ok(json!(all))
            }
            Do::Trace => Ok(json!(self.layout.plugins.take_trace())),
            Do::Stats { instance } => {
                let tenant = self.instance(&instance)?;
                let g = tenant.inner.lock();
                Ok(json!(tenant.stats(&g)))
            }
        }
    }
}

fn start(what: Do) -> Result<Server, String> {
    let Do::Start { root, instances, plugins, gameplay, files } = what else { return Err("The first thing is to `start`".into()) };
    let own = root.is_none();
    let root = root.unwrap_or_else(|| std::env::temp_dir().join(format!("atomic-test-{}", uuid::Uuid::new_v4())));
    let open = || {
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        if !instances.is_empty() || own && files.is_empty() {
            write_network(&root, &instances, &plugins, &gameplay)?;
        }
        for (path, text) in &files {
            let to = root.join(path);
            fs::create_dir_all(to.parent().unwrap_or(&root)).and_then(|()| fs::write(&to, text)).map_err(|e| format!("{path}: {e}"))?;
        }
        Server::open(root.clone(), own)
    };
    open().inspect_err(|_| {
        if own {
            let _ = fs::remove_dir_all(&root);
        }
    })
}

/// The state of the host between two lines.
fn answer(server: &mut Option<Server>, what: Do) -> Answer {
    match what {
        Do::Start { .. } => {
            if server.is_some() {
                return Err("The server runs already. `stop` it first".into());
            }
            let new = start(what)?;
            let root = new.root.display().to_string();
            *server = Some(new);
            Ok(json!({ "root": root }))
        }
        Do::Stop => {
            let (root, own) = server.take().ok_or("The server does not run")?.stop()?;
            if own {
                let _ = fs::remove_dir_all(root);
            }
            Ok(Value::Null)
        }
        Do::Restart => {
            let (root, own) = server.take().ok_or("The server does not run")?.stop()?;
            *server = Some(Server::open(root, own)?);
            Ok(Value::Null)
        }
        other => server.as_mut().ok_or("The first thing is to `start`")?.run(other),
    }
}

pub fn run() -> crate::layout::Result<()> {
    // What plugins log is worth seeing in a test. Answers go to stdout, so this goes to stderr.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "atomic_core=info".into()))
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .event_format(crate::log::Lines { time: false })
        .init();
    let mut server = None;
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let mut id = None;
        let result = serde_json::from_str::<Value>(&line).map_err(|e| e.to_string()).and_then(|mut value| {
            id = value.as_object_mut().and_then(|o| o.remove("id"));
            let what = serde_json::from_value(value).map_err(|e| e.to_string())?;
            answer(&mut server, what)
        });
        let mut reply = match result {
            Ok(value) => json!({ "ok": value }),
            Err(why) => json!({ "error": why }),
        };
        if let Some(id) = id {
            reply["id"] = id;
        }
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    if server.is_some() {
        let _ = answer(&mut server, Do::Stop);
    }
    Ok(())
}

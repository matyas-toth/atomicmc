//! Test AtomicMC plugins against the real server.
//!
//! A test starts a server of its own with fresh worlds, lets players join over TCP, and looks at what they get to
//! see. Time only passes when the test says so, so nothing has to be waited for by guessing.
//!
//! ```no_run
//! use atomic_test::{Plugin, TestServer};
//!
//! let server = TestServer::new().instance("survival/main").plugin(Plugin::this()).start();
//! let alice = server.join("Alice");
//! alice.command("hello");
//! alice.expect("Hello, Alice!");
//! ```
//!
//! It needs the server itself: set `ATOMIC_SERVER` to the path of the program, or put it into the `PATH` as
//! `atomic-server`. Everything here goes through `atomic-server test-host`, which any language can use the same way.
//!
//! Whatever goes wrong panics with an explanation, as it should in a test.

pub use atomic_plugin_api::{Block, BlockPos, Click, Dimension, Entity, FigureKind, GameMode, Item, Position, Stats, World};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

/// A plugin for a test server.
#[derive(Clone, Debug)]
pub struct Plugin {
    file: PathBuf,
    name: Option<String>,
    on: String,
    config: Value,
    transfers: Vec<String>,
}

impl Plugin {
    /// A finished `.wasm` file.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self { file: path.into(), name: None, on: "network".into(), config: json!({}), transfers: Vec::new() }
    }

    /// The plugin this test belongs to. It is built first.
    pub fn this() -> Self {
        let folder = std::env::var("CARGO_MANIFEST_DIR").expect("run the test with cargo");
        Self::build(folder)
    }

    /// Build the plugin in a folder with a `Cargo.toml`. Several tests share one build.
    pub fn build(folder: impl AsRef<Path>) -> Self {
        static BUILT: Mutex<BTreeMap<PathBuf, PathBuf>> = Mutex::new(BTreeMap::new());
        let folder = folder.as_ref().canonicalize().unwrap_or_else(|e| panic!("{}: {e}", folder.as_ref().display()));
        let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
        let file = built.entry(folder.clone()).or_insert_with(|| build(&folder));
        Self::file(file.clone())
    }

    /// Its name in the configuration. That of the file unless it is set.
    pub fn named(mut self, name: &str) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Where it is installed: `network`, a Service such as `survival`, or an Instance such as `survival/main`.
    /// The whole Network unless it is set.
    pub fn on(mut self, place: &str) -> Self {
        self.on = place.into();
        self
    }

    /// `[plugin.<name>.config]`, for instance with `serde_json::json!({ "price": 5 })`.
    pub fn config(mut self, config: Value) -> Self {
        self.config = config;
        self
    }

    /// Where it may send players.
    pub fn transfers(mut self, destinations: &[&str]) -> Self {
        self.transfers = destinations.iter().map(|d| (*d).into()).collect();
        self
    }
}

fn build(folder: &Path) -> PathBuf {
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "--release", "--lib", "--target", "wasm32-unknown-unknown", "--message-format", "json-render-diagnostics"])
        .current_dir(folder)
        .stderr(Stdio::inherit())
        .output()
        .expect("cannot run cargo");
    assert!(
        output.status.success(),
        "The plugin in {} could not be built. If the target is missing: rustup target add wasm32-unknown-unknown",
        folder.display()
    );
    let text = String::from_utf8_lossy(&output.stdout);
    let messages = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let files = messages.flat_map(|m| m["filenames"].as_array().cloned().unwrap_or_default());
    let files: Vec<String> = files.filter_map(|f| f.as_str().map(String::from)).collect();
    let own = |f: &&String| f.ends_with(".wasm") && !f.replace('\\', "/").contains("/deps/");
    let file = files.iter().filter(own).next_back();
    PathBuf::from(file.unwrap_or_else(|| panic!("{} makes no .wasm file. Its [lib] needs crate-type = [\"cdylib\"]", folder.display())))
}

/// Describes a server for a test.
#[derive(Clone, Debug, Default)]
#[must_use = "nothing happens before `.start()`"]
pub struct TestServer {
    instances: Vec<String>,
    plugins: Vec<Plugin>,
    gameplay: BTreeMap<String, Value>,
    files: BTreeMap<String, String>,
    root: Option<PathBuf>,
}

impl TestServer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an Instance such as `survival/main`: flat, peaceful, without animals. Players arrive in the first one.
    pub fn instance(mut self, address: &str) -> Self {
        self.instances.push(address.into());
        self
    }

    /// `[gameplay]` settings of an Instance, on top of those for tests.
    pub fn gameplay(mut self, address: &str, settings: Value) -> Self {
        self.gameplay.insert(address.into(), settings);
        self
    }

    pub fn plugin(mut self, plugin: Plugin) -> Self {
        self.plugins.push(plugin);
        self
    }

    /// Put a file into the folder of the server.
    pub fn write(mut self, path: &str, text: &str) -> Self {
        self.files.insert(path.into(), text.into());
        self
    }

    /// Use a folder with a `network.toml` or `server.toml`, which stays afterwards.
    pub fn root(mut self, folder: impl Into<PathBuf>) -> Self {
        self.root = Some(folder.into());
        self
    }

    /// Start it, or panic with the reason why it cannot start.
    pub fn start(self) -> Server {
        self.try_start().unwrap_or_else(|why| panic!("The server did not start: {why}"))
    }

    /// Start it, or give back what it says is wrong, such as a mistake in the configuration of a plugin.
    pub fn try_start(mut self) -> Result<Server, String> {
        if self.instances.is_empty() && self.root.is_none() {
            self.instances.push("survival/main".into());
        }
        let program = std::env::var_os("ATOMIC_SERVER").unwrap_or_else(|| "atomic-server".into());
        let mut child = Command::new(&program)
            .arg("test-host")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| {
                panic!("Cannot run {}: {e}. Set ATOMIC_SERVER to the path of atomic-server", program.to_string_lossy())
            });
        let errors = child.stderr.take().expect("piped");
        // Through the output of the test, so that it only appears when the test fails.
        let log = std::sync::Arc::new(Mutex::new(VecDeque::new()));
        let writer = log.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(errors).lines().map_while(Result::ok) {
                writer.lock().unwrap_or_else(|e| e.into_inner()).push_back(line);
            }
        });
        let input = child.stdin.take().expect("piped");
        let output = BufReader::new(child.stdout.take().expect("piped"));
        let server = Server { host: RefCell::new(Host { child, input, output }), log };
        let plugins: Vec<Value> = self
            .plugins
            .iter()
            .map(|p| json!({ "file": p.file, "name": p.name, "on": p.on, "config": p.config, "transfers": p.transfers }))
            .collect();
        let start = json!({
            "do": "start",
            "root": self.root,
            "instances": self.instances,
            "plugins": plugins,
            "gameplay": self.gameplay,
            "files": self.files,
        });
        server.ask(start)?;
        Ok(server)
    }
}

struct Host {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

/// A running server. It stops when it is dropped.
pub struct Server {
    host: RefCell<Host>,
    log: std::sync::Arc<Mutex<VecDeque<String>>>,
}

impl Server {
    /// Send the test host a line of its own, see `docs/sdk/testing.md`.
    pub fn ask(&self, message: Value) -> Result<Value, String> {
        let mut host = self.host.borrow_mut();
        let mut line = String::new();
        let sent = writeln!(host.input, "{message}").and_then(|()| host.input.flush());
        let answered = sent.and_then(|()| host.output.read_line(&mut line));
        self.print_log();
        if !matches!(answered, Ok(1..)) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            self.print_log();
            panic!("The server is gone. It was asked {message}");
        }
        let answer: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        match answer.get("error") {
            Some(why) => Err(why.as_str().unwrap_or_default().into()),
            None => Ok(answer["ok"].clone()),
        }
    }

    fn print_log(&self) {
        for line in self.log.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            println!("{line}");
        }
    }

    #[track_caller]
    fn get<T: DeserializeOwned>(&self, message: Value) -> T {
        let what = message.to_string();
        let value = self.ask(message).unwrap_or_else(|why| panic!("{why} (asked {what})"));
        serde_json::from_value(value).unwrap_or_else(|e| panic!("{e} (asked {what})"))
    }

    /// Let somebody join, or panic with the reason why the server refuses them.
    #[track_caller]
    pub fn join(&self, name: &str) -> Player<'_> {
        self.try_join(name).unwrap_or_else(|why| panic!("{name} could not join: {why}"))
    }

    pub fn try_join(&self, name: &str) -> Result<Player<'_>, String> {
        self.ask(json!({ "do": "join", "player": name }))?;
        Ok(Player { server: self, name: name.into() })
    }

    /// Like [`try_join`](Self::try_join), but with a client that says nothing about itself, like a simple bot: no brand,
    /// no language, no data of the game, and no answer when it is asked for a cookie. Since 1.11.
    pub fn try_join_bare(&self, name: &str) -> Result<Player<'_>, String> {
        self.ask(json!({ "do": "join", "player": name, "bare": true }))?;
        Ok(Player { server: self, name: name.into() })
    }

    /// Let time pass. 20 ticks are a second in the game.
    #[track_caller]
    pub fn tick(&self, count: u32) {
        self.get::<()>(json!({ "do": "tick", "count": count }));
    }

    /// Tick until the transfers, background jobs and messages that are under way are done.
    #[track_caller]
    pub fn settle(&self) {
        self.get::<()>(json!({ "do": "settle" }));
    }

    /// Tick until something is true, for up to 20 seconds.
    #[track_caller]
    pub fn wait_until(&self, what: &str, done: impl Fn() -> bool) {
        let begun = std::time::Instant::now();
        while !done() {
            assert!(begun.elapsed().as_secs() < 20, "Waited 20 seconds in vain until {what}");
            self.tick(1);
        }
    }

    /// Run a line in the console of the server, such as `rank grant Alice admin`, and get what it says.
    #[track_caller]
    pub fn console(&self, line: &str) -> Vec<String> {
        self.get(json!({ "do": "console", "line": line }))
    }

    /// Run a vanilla command in an Instance where somebody is. Gives back whether it worked.
    #[track_caller]
    pub fn run(&self, instance: &str, line: &str) -> bool {
        self.get::<Value>(json!({ "do": "run", "instance": instance, "line": line }))["success"] == true
    }

    /// A block of the overworld of the first World of an Instance where somebody is.
    #[track_caller]
    pub fn block(&self, instance: &str, pos: BlockPos) -> Block {
        self.get(json!({ "do": "block", "instance": instance, "pos": [pos.x, pos.y, pos.z] }))
    }

    /// A block of the overworld of a World in an Instance where somebody is.
    #[track_caller]
    pub fn block_in(&self, instance: &str, world: World, pos: BlockPos) -> Block {
        self.get(json!({ "do": "block", "instance": instance, "world": world, "pos": [pos.x, pos.y, pos.z] }))
    }

    /// Everything that moves in an Instance, players among them.
    #[track_caller]
    pub fn entities(&self, instance: &str) -> Vec<Entity> {
        self.get(json!({ "do": "entities", "instance": instance }))
    }

    #[track_caller]
    pub fn stats(&self, instance: &str) -> Stats {
        self.get(json!({ "do": "stats", "instance": instance }))
    }

    /// Every message to a plugin since the last time: who heard what, where, and how long it took.
    #[track_caller]
    pub fn trace(&self) -> Vec<Trace> {
        self.get(json!({ "do": "trace" }))
    }

    /// Stop the server and start it again with the same worlds. Everybody has to join again.
    #[track_caller]
    pub fn restart(&self) {
        self.get::<()>(json!({ "do": "restart" }));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let host = self.host.get_mut();
        let _ = writeln!(host.input, "{}", json!({ "do": "stop" })).and_then(|()| host.input.flush());
        let mut line = String::new();
        let _ = host.output.read_line(&mut line);
        let _ = host.child.kill();
        let _ = host.child.wait();
        self.print_log();
    }
}

/// One message to a plugin.
#[derive(Clone, Debug, Deserialize)]
pub struct Trace {
    pub plugin: String,
    pub scope: String,
    pub instance: String,
    /// Such as `before blockbreak`, `command 0` or `job render`.
    pub what: String,
    pub thread: String,
    /// Microseconds.
    pub us: u64,
    /// The answer of the plugin as JSON, `error: ...` or `crash: ...`.
    pub outcome: String,
}

/// Something a player was shown.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Message {
    /// `chat`, `action_bar`, `title`, `subtitle` or `kick`.
    pub kind: String,
    pub text: String,
}

/// An open menu.
#[derive(Clone, Debug, Deserialize)]
pub struct Menu {
    pub title: String,
    pub slots: Vec<Option<Item>>,
}

impl Menu {
    /// The slot of the first item whose name contains this.
    pub fn find(&self, name: &str) -> Option<u16> {
        let named = |i: &Item| i.id.contains(name) || i.components.get("minecraft:custom_name").is_some_and(|n| n.contains(name));
        self.slots.iter().position(|s| s.as_ref().is_some_and(named)).map(|i| i as u16)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Sidebar {
    pub title: String,
    pub lines: Vec<String>,
}

/// A bar at the top of the screen. Since 1.12.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Bar {
    pub title: String,
    pub progress: f32,
}

/// An open dialog. Since 1.12.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Dialog {
    pub title: String,
    pub text: Vec<String>,
    pub buttons: Vec<String>,
}

/// How somebody is at one moment.
#[derive(Clone, Debug, Deserialize)]
pub struct State {
    pub instance: String,
    pub position: Position,
    pub gamemode: GameMode,
    pub health: f32,
    pub food: i32,
    /// The number on the experience bar, and how full it is. Since 1.8.
    #[serde(default)]
    pub level: i32,
    #[serde(default)]
    pub experience: f32,
    pub held_slot: u8,
    /// 0–8 hotbar, 9–35 main part, 36–39 boots to helmet, 40 off hand.
    pub inventory: Vec<Option<Item>>,
    pub menu: Option<Menu>,
    pub sidebar: Option<Sidebar>,
    /// Boss bars. Since 1.12.
    #[serde(default)]
    pub bars: Vec<Bar>,
    /// Since 1.12.
    #[serde(default)]
    pub dialog: Option<Dialog>,
    /// Where the resource pack is that the client was told of. Since 1.12.
    #[serde(default)]
    pub resource_pack: Option<String>,
    /// The commands the client knows.
    pub commands: Vec<String>,
    /// The name with the prefix and suffix of the rank.
    pub shown_name: String,
}

impl State {
    /// How many of an item the player has.
    pub fn count(&self, id: &str) -> u32 {
        self.inventory.iter().flatten().filter(|i| i.is(id)).map(|i| i.count).sum()
    }
}

/// An NPC or a hologram, as a player sees it. Since 1.4.
#[derive(Clone, Debug, Deserialize)]
pub struct Figure {
    pub kind: FigureKind,
    /// Of one that is saved in a World. What a plugin only shows has none.
    pub name: Option<String>,
    pub position: Position,
    /// The page the player sees, from 1.
    pub page: u32,
    /// What the lines with text say to this player, from top to bottom, without colors.
    pub lines: Vec<String>,
    /// The entity that is clicked.
    pub entity: i32,
    /// How often the client had to make it. More than once means a flicker, unless the player was away meanwhile.
    #[serde(default)]
    pub spawned: u32,
    /// In how many ticks the client moves a hologram to the place it was last sent to.
    #[serde(default)]
    pub glide: u32,
}

/// A player who has joined.
pub struct Player<'a> {
    server: &'a Server,
    pub name: String,
}

impl Player<'_> {
    #[track_caller]
    fn act(&self, what: &str, more: Value) {
        let mut message = Map::from_iter([("do".to_string(), what.into()), ("player".to_string(), self.name.as_str().into())]);
        message.extend(more.as_object().cloned().unwrap_or_default());
        self.server.get::<()>(message.into());
    }

    /// Everything about the player right now. Panics when they are not in the world.
    #[track_caller]
    pub fn state(&self) -> State {
        self.server.get(json!({ "do": "player", "player": self.name }))
    }

    /// The Instance the player is in.
    #[track_caller]
    pub fn instance(&self) -> String {
        self.state().instance
    }

    #[track_caller]
    pub fn command(&self, line: &str) {
        self.act("command", json!({ "line": line }));
    }

    #[track_caller]
    pub fn chat(&self, message: &str) {
        self.act("chat", json!({ "message": message }));
    }

    /// What the server proposes for the end of a line, such as `/pay `.
    #[track_caller]
    pub fn suggest(&self, line: &str) -> Vec<String> {
        self.server.get(json!({ "do": "suggest", "player": self.name, "line": line }))
    }

    /// What the player was told since the last time.
    #[track_caller]
    pub fn messages(&self) -> Vec<Message> {
        self.server.get(json!({ "do": "messages", "player": self.name }))
    }

    /// Whether a message contains this. Forgets all messages.
    #[track_caller]
    pub fn heard(&self, text: &str) -> bool {
        self.messages().iter().any(|m| m.text.contains(text))
    }

    /// Panic unless one of the messages since the last time contains this.
    #[track_caller]
    pub fn expect(&self, text: &str) {
        let messages = self.messages();
        assert!(messages.iter().any(|m| m.text.contains(text)), "{} should have been told {text:?}, but heard {messages:#?}", self.name);
    }

    /// Select a slot of the hotbar, from 0 to 8.
    #[track_caller]
    pub fn hold(&self, slot: u8) {
        self.act("hold", json!({ "slot": slot }));
    }

    /// Press the use button with what is in the hand, looking at nothing.
    #[track_caller]
    pub fn use_item(&self) {
        self.act("use_item", json!({}));
    }

    /// Press the attack button at nothing. What is within reach in front of them is for [`break_block`](Self::break_block)
    /// and [`attack`](Self::attack). Since 1.11.
    #[track_caller]
    pub fn left_click(&self) {
        self.act("left_click", json!({}));
    }

    /// Let go of the use button, which shoots a bow that was drawn with [`use_item`](Self::use_item) some
    /// [ticks](Server::tick) before. Since 1.8.
    #[track_caller]
    pub fn release_item(&self) {
        self.act("release_item", json!({}));
    }

    /// Press the key that swaps both hands. Since 1.12.
    #[track_caller]
    pub fn swap_hands(&self) {
        self.act("swap_hands", json!({}));
    }

    /// Hold down these keys from now on, and let go of all others: `forward`, `back`, `left`, `right`, `jump`, `sneak` and
    /// `sprint`. Nobody moves because of that. Since 1.12.
    #[track_caller]
    pub fn keys(&self, keys: &[&str]) {
        self.act("keys", json!({ "keys": keys }));
    }

    /// Press the button of the open dialog whose label contains this, with answers such as `json!({ "name": "Bob" })`.
    /// Since 1.12.
    #[track_caller]
    pub fn press(&self, button: &str, answers: Value) {
        self.act("press", json!({ "button": button, "answers": answers }));
    }

    /// Turn the head: a yaw of 0 is south, 90 west, and a pitch of 90 straight down. Since 1.8.
    #[track_caller]
    pub fn look(&self, yaw: f32, pitch: f32) {
        self.act("look", json!({ "yaw": yaw, "pitch": pitch }));
    }

    /// Click the top of a block with the use button, which places a block from the hand on it.
    #[track_caller]
    pub fn use_block(&self, pos: BlockPos) {
        self.act("use_block", json!({ "pos": [pos.x, pos.y, pos.z] }));
    }

    /// Break a block within reach. Outside creative mode this takes as long as it takes.
    #[track_caller]
    pub fn break_block(&self, pos: BlockPos) {
        self.act("break_block", json!({ "pos": [pos.x, pos.y, pos.z] }));
    }

    /// Throw away one of what is in the hand.
    #[track_caller]
    pub fn drop_item(&self) {
        self.act("drop", json!({}));
    }

    #[track_caller]
    pub fn use_entity(&self, entity: &Entity) {
        self.act("use_entity", json!({ "entity": entity.id }));
    }

    #[track_caller]
    pub fn attack(&self, entity: &Entity) {
        self.act("attack_entity", json!({ "entity": entity.id }));
    }

    /// The NPCs and holograms the player sees. What somebody just did shows after a [`tick`](Server::tick). Since 1.4.
    #[track_caller]
    pub fn figures(&self) -> Vec<Figure> {
        self.server.get(json!({ "do": "figures", "player": self.name }))
    }

    /// The first NPC or hologram the player sees that has this name, or this text in one of its lines. Since 1.4.
    #[track_caller]
    pub fn figure(&self, text: &str) -> Figure {
        let all = self.figures();
        let found = all.iter().find(|f| f.name.as_deref() == Some(text) || f.lines.iter().any(|l| l.contains(text)));
        found.cloned().unwrap_or_else(|| panic!("{} sees no {text:?}, but {all:#?}", self.name))
    }

    /// Click an NPC or a hologram within reach. Since 1.4.
    #[track_caller]
    pub fn click_figure(&self, figure: &Figure, click: Click) {
        let what = if matches!(click, Click::Left | Click::ShiftLeft) { "attack_entity" } else { "use_entity" };
        let sneak = matches!(click, Click::ShiftLeft | Click::ShiftRight);
        self.act(what, json!({ "entity": figure.entity, "sneak": sneak }));
    }

    /// Click a slot of the open menu, or of the inventory below it.
    #[track_caller]
    pub fn click(&self, slot: u16) {
        self.act("click", json!({ "slot": slot }));
    }

    #[track_caller]
    pub fn shift_click(&self, slot: u16) {
        self.act("click", json!({ "slot": slot, "shift": true }));
    }

    #[track_caller]
    pub fn close_menu(&self) {
        self.act("close_menu", json!({}));
    }

    /// Walk somewhere near. The server puts back who moves too far at once; use `/tp` for that.
    #[track_caller]
    pub fn move_to(&self, x: f64, y: f64, z: f64) {
        self.act("move", json!({ "to": [x, y, z] }));
    }

    /// Come back after dying.
    #[track_caller]
    pub fn respawn(&self) {
        self.act("respawn", json!({}));
    }

    /// Leave the server.
    #[track_caller]
    pub fn leave(self) {
        self.act("leave", json!({}));
    }
}

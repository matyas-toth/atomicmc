//! `network reload`: what `docs/reload.md` promises.

use atomic_test::{BlockPos, Click, Player, Plugin, Server, TestServer, World};
use std::cell::RefCell;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const PLAY: &str = "[gameplay]\nlevel_type = \"flat\"\ndifficulty = \"peaceful\"\nview_distance = 2\n";

/// The server may be saving something at this moment, which is over soon.
fn patiently(act: impl Fn() -> std::io::Result<()>) {
    let until = Instant::now() + Duration::from_secs(5);
    while let Err(e) = act() {
        let busy = matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::DirectoryNotEmpty);
        assert!(busy && Instant::now() < until, "{e}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Folder {
    /// A Network with `lobby/main` and `survival/main`.
    fn network() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let this = Self(std::env::temp_dir().join(format!("atomic-reload-{}-{count}", std::process::id())));
        let network = "bind = \"127.0.0.1:0\"\nmetrics_bind = \"127.0.0.1:0\"\nentry_service = \"lobby\"\n";
        this.write("network.toml", network);
        this.instance("lobby", "main");
        this.instance("survival", "main");
        this
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn edit(&self, path: &str, from: &str, to: &str) {
        let text = self.read(path);
        assert!(text.contains(from), "{path} has no {from}: {text}");
        self.write(path, &text.replace(from, to));
    }

    fn instance(&self, service: &str, name: &str) {
        let file = format!("services/{service}/service.toml");
        if !self.0.join(&file).exists() {
            self.write(&file, &format!("routing = \"fixed\"\ninstance = \"{name}\"\n"));
        }
        self.write(&format!("services/{service}/instances/{name}/instance.toml"), PLAY);
    }

    /// Worlds are saved in the background, so a save may take a moment to show up.
    fn wait_for(&self, path: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        while !self.has(path) {
            assert!(Instant::now() < until, "{path} did not show up");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn rename(&self, from: &str, to: &str) {
        patiently(|| fs::rename(self.0.join(from), self.0.join(to)));
    }

    fn remove(&self, path: &str) {
        patiently(|| fs::remove_dir_all(self.0.join(path)));
    }

    /// Put a folder in the place of another. A save that comes late makes the old one again, so it may have to go twice.
    fn replace(&self, from: &str, to: &str) {
        patiently(|| {
            if self.has(to) {
                fs::remove_dir_all(self.0.join(to))?;
            }
            fs::rename(self.0.join(from), self.0.join(to))
        });
    }

    fn has(&self, path: &str) -> bool {
        self.0.join(path).exists()
    }

    fn start(&self) -> Server {
        TestServer::new().root(&self.0).start()
    }
}

const MAIN: &str = "services/survival/instances/main/instance.toml";

fn reload(server: &Server) -> String {
    let said = server.console("network reload").join("\n");
    server.settle();
    said
}

fn plugin(name: &str) -> PathBuf {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let _ = Plugin::build(repository.join("plugins").join(name));
    repository.join("plugins/target/wasm32-unknown-unknown/release").join(format!("{}.wasm", name.replace('-', "_")))
}

#[test]
fn settings_change_while_people_play() {
    let folder = Folder::network();
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    alice.command("instance survival");
    server.settle();
    assert_eq!(alice.instance(), "survival/main");
    assert_eq!(server.console("network reload"), ["Nothing has changed in the files"]);

    // What a command did is in the file, and no edit.
    assert!(server.run("survival/main", "difficulty easy"));
    server.tick(2);
    folder.edit(MAIN, "view_distance = 2", "view_distance = 5 # more\nmax_players = 7\npvp = false\nwhitelist = true\nseed = 5");
    folder.edit("network.toml", "metrics_bind = \"127.0.0.1:0\"", "metrics_bind = \"127.0.0.1:9\"\nmotd = \"Hello\"");
    let before = folder.read(MAIN);

    let preview = server.console("network reload --preview").join("\n");
    for line in [
        "motd that of the entry Instance → \"Hello\"",
        "survival/main: view_distance 2 → 5",
        "survival/main: max_players 20 → 7",
        "survival/main: pvp on → off",
        "survival/main: whitelist off → on",
        "survival/main: seed random → 5 (only for a world that does not exist yet)",
        "Needs a restart of the server: metrics_bind 127.0.0.1:0 → 127.0.0.1:9",
        "This was a preview",
    ] {
        assert!(preview.contains(line), "{line} is missing in:\n{preview}");
    }
    assert!(!preview.contains("difficulty"), "{preview}");
    assert_eq!(server.stats("survival/main").max_players, 20);

    let said = reload(&server);
    assert!(said.contains("survival/main: max_players 20 → 7") && !said.contains("preview"), "{said}");
    assert_eq!(server.stats("survival/main").max_players, 7);
    assert!(!server.run("survival/main", "difficulty easy"), "it is easy already");
    assert!(!server.run("survival/main", "whitelist on"), "it is on already");
    bob.command("instance survival");
    server.settle();
    bob.expect("whitelist");
    assert_eq!((alice.instance().as_str(), bob.instance().as_str()), ("survival/main", "lobby/main"));

    // An edit wins over what a command did before.
    folder.edit(MAIN, "difficulty = \"easy\"", "difficulty = \"hard\"");
    assert!(reload(&server).contains("survival/main: difficulty easy → hard"));
    assert!(!server.run("survival/main", "difficulty hard"), "it is hard already");
    // And a command wins over an old edit, also after a restart.
    assert!(server.run("survival/main", "difficulty normal"));
    server.tick(2);
    let file = folder.read(MAIN);
    assert_eq!(file, before.replace("difficulty = \"easy\"", "difficulty = \"normal\""), "comments and order stay");
    // The restart is still due.
    assert_eq!(server.console("network reload").len(), 1);
}

#[test]
fn a_mistake_changes_nothing() {
    let folder = Folder::network();
    let server = folder.start();
    let alice = server.join("Alice");
    folder.edit(MAIN, "view_distance = 2", "view_distance = 3\nmax_players = 9");
    let mistakes = [
        ("services/lobby/instances/main/instance.toml", "peaceful", "very hard", "very hard"),
        ("services/lobby/service.toml", "routing = \"fixed\"", "routing = fixed", "service.toml"),
        ("network.toml", "\"lobby\"", "\"hub\"", "hub"),
        ("network.toml", "entry_service", "plugins = [\"nope\"]\nentry_service", "nope"),
    ];
    for (file, from, to, says) in mistakes {
        let good = folder.read(file);
        folder.edit(file, from, to);
        for line in ["network reload --preview", "network reload"] {
            let said = server.console(line).join("\n");
            assert!(said.starts_with("Nothing changed. ") && said.contains(says), "{said}");
        }
        folder.write(file, &good);
    }
    alice.command("instance survival");
    server.settle();
    assert_eq!(server.stats("survival/main").max_players, 20);
    reload(&server);
    assert_eq!(server.stats("survival/main").max_players, 9);
}

#[test]
fn instances_come_and_go() {
    let folder = Folder::network();
    let server = folder.start();
    let alice = server.join("Alice");
    let arena = "services/games/instances/arena/instance.toml";
    folder.instance("games", "arena");
    assert!(server.console("network reload --preview").contains(&"  New Instance games/arena".to_string()));
    assert!(!folder.read(arena).contains("storage_id"), "a preview touches no file");
    alice.command("instance games");
    server.settle();
    assert_eq!(alice.instance(), "lobby/main");

    assert!(reload(&server).contains("New Instance games/arena"));
    assert!(folder.read(arena).contains("storage_id = \"games.arena\""));
    assert!(alice.suggest("instance g").contains(&"games/arena".to_string()));
    alice.command("instance games/arena");
    server.settle();
    assert_eq!(alice.instance(), "games/arena");
    assert!(server.run("games/arena", "give Alice diamond 3"));

    // Away with it, while somebody is there.
    fs::create_dir_all(folder.0.join("away")).unwrap();
    folder.rename("services/games", "away/games");
    assert!(server.console("network reload --preview").join("\n").contains("Removed Instance games/arena. 1 player goes to lobby"));
    assert_eq!(alice.instance(), "games/arena");
    alice.messages();
    reload(&server);
    assert_eq!(alice.instance(), "lobby/main");
    alice.expect("games/arena was closed");
    assert_eq!(alice.state().count("diamond"), 0);
    alice.command("instance games/arena");
    server.settle();
    assert_eq!(alice.instance(), "lobby/main");
    server.tick(40);

    // It comes back with everything, although the last save was after the folder was gone.
    let last = "state/removed/tenants/games.arena";
    folder.wait_for(last);
    assert!(!folder.has("services/games"));
    folder.rename("away/games", "services/games");
    assert!(reload(&server).contains("New Instance games/arena"));
    alice.command("instance games/arena");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 3);
    assert!(!folder.has("state/removed"));

    // A new one with the same name does not get anything of the old one.
    let ground = alice.state().position.block().offset(2, -1, 0);
    assert!(server.run("games/arena", &format!("setblock {} {} {} gold_block", ground.x, ground.y, ground.z)));
    folder.rename("services/games", "away/games");
    reload(&server);
    server.tick(40);
    folder.instance("games", "arena");
    reload(&server);
    assert!(folder.read(arena).contains("storage_id = \"games.arena.2\""));
    alice.command("instance games/arena");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 0);
    assert!(server.block("games/arena", ground).is("grass_block"));
    alice.command("instance lobby");
    server.settle();
    server.tick(40);
    folder.replace("away/games", "services/games");
    let said = reload(&server);
    assert!(said.contains("New Instance games/arena") && said.contains("Removed Instance games/arena"), "{said}");
    alice.command("instance games/arena");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 3);
    assert!(server.block("games/arena", ground).is("gold_block"));

    // Without its instance.toml it is off, and everything else stays where it is.
    folder.rename(arena, "arena.toml");
    assert!(reload(&server).contains("Service \"games\" has no configured Instances"));
    folder.instance("games", "other");
    folder.edit("services/games/service.toml", "\"arena\"", "\"other\"");
    reload(&server);
    server.tick(40);
    assert_eq!(alice.instance(), "lobby/main");
    // `games.arena.2` may have been saved while its folder was being replaced. That save is kept in `state/removed`.
    assert!(folder.has("services/games/instances/arena/worlds/survival/tenants/games.arena"));
    assert!(!folder.has("state/removed/tenants/games.arena"));
}

#[test]
fn a_renamed_instance_keeps_its_saves_and_its_players() {
    let folder = Folder::network();
    let layouts = "[plugin.scoreboard.config.layouts.survival]\ntitle = \"S\"\nlines = [\"{instance}\"]\n";
    folder.edit("network.toml", "entry_service", "plugins = [\"scoreboard\"]\nentry_service");
    folder.write("network.toml", &format!("{}{layouts}[plugin.scoreboard.config.layouts.old]\ntitle = \"O\"\nlines = [\"{{instance}}\"]\n", folder.read("network.toml")));
    fs::create_dir_all(folder.0.join("plugins")).unwrap();
    fs::copy(plugin("scoreboard"), folder.0.join("plugins/scoreboard.wasm")).unwrap();
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    alice.command("instance survival");
    server.settle();
    server.tick(25);
    server.settle();
    assert_eq!(alice.state().sidebar.unwrap().lines, ["survival/main"]);
    assert!(server.run("survival/main", "give Alice diamond 3"));

    folder.rename("services/survival/instances/main", "services/survival/instances/first");
    // Before the reload nobody can wake up an Instance without its files, and those who are there play on.
    server.tick(100);
    assert!(server.console("network reload").join("").contains("survival"), "service.toml still names main");
    folder.edit("services/survival/service.toml", "\"main\"", "\"first\"");
    let said = reload(&server);
    assert!(said.contains("survival/main is survival/first now"), "{said}");
    assert!(said.contains("survival: routing fixed to main → fixed to first"), "{said}");
    assert_eq!(alice.instance(), "survival/first");
    server.tick(25);
    server.settle();
    assert_eq!(alice.state().sidebar.unwrap().lines, ["survival/first"], "plugins know the new name");

    // The whole Service, too.
    folder.rename("services/survival", "services/old");
    server.console("perm user allow Alice some.thing --service survival");
    let said = reload(&server);
    assert!(said.contains("survival/first is old/first now"), "{said}");
    assert!(said.contains("Rules for the Service survival do not move to old"), "{said}");
    assert_eq!(alice.instance(), "old/first");
    bob.command("instance old");
    server.settle();
    assert_eq!(bob.instance(), "old/first");
    alice.leave();
    bob.leave();
    server.tick(40);
    assert!(!folder.has("services/survival"), "nothing is left behind");
    let save = "services/old/instances/first/worlds/survival/tenants/survival.main";
    assert!(folder.has(save));

    server.restart();
    let alice = server.join("Alice");
    alice.command("instance old");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 3);
}

#[test]
fn an_instance_without_its_files_stays_asleep() {
    let folder = Folder::network();
    let server = folder.start();
    let alice = server.join("Alice");
    alice.command("instance survival");
    server.settle();
    assert!(server.run("survival/main", "give Alice diamond 3"));
    alice.command("instance lobby");
    server.settle();
    server.tick(40);
    folder.rename("services/survival", "services/moved");
    alice.messages();
    alice.command("instance survival");
    server.settle();
    assert_eq!(alice.instance(), "lobby/main");
    assert!(!folder.has("services/survival"), "no second, empty world");
    reload(&server);
    alice.command("instance moved");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 3);
}

#[test]
fn a_moved_folder_misses_nothing_without_a_reload() {
    let folder = Folder::network();
    folder.write("services/survival/instances/main/worlds/farms/world.toml", "type = \"flat\"\n");
    let server = folder.start();
    let alice = server.join("Alice");
    let (farms, at) = (World::named("farms").unwrap(), BlockPos::new(1, -60, 1));
    alice.command("instance survival");
    server.settle();
    assert!(server.run("survival/main", "give Alice diamond 1"));
    assert!(server.run("survival/main", "execute in atomicmc:farms run tp Alice 0.5 -60 0.5"));
    server.tick(40);

    // All of this is saved after the folder is gone.
    folder.rename("services/survival", "services/moved");
    assert!(server.run("survival/main", "give Alice diamond 2"));
    assert!(server.run("survival/main", &format!("execute in atomicmc:farms run setblock {at} gold_block")));
    alice.command("instance lobby");
    server.settle();
    server.tick(40);
    folder.wait_for("state/removed/tenants/survival.main/.atomic/survival.json");
    folder.wait_for("state/removed/open/survival.main/farms/blocks.dat");
    assert!(!folder.has("services/survival"), "no second one in the old place");

    server.restart();
    let alice = server.join("Alice");
    alice.command("instance moved");
    server.settle();
    assert_eq!((alice.instance().as_str(), alice.state().count("diamond")), ("moved/main", 3));
    assert_eq!(alice.state().position.world, farms);
    assert!(server.block_in("moved/main", farms, at).is("gold_block"));

    // What is saved from now on is newer than what was brought home.
    assert!(server.run("moved/main", "give Alice diamond 4"));
    alice.command("instance lobby");
    server.settle();
    server.tick(40);
    server.restart();
    let alice = server.join("Alice");
    alice.command("instance moved");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 7);
    assert!(server.block_in("moved/main", farms, at).is("gold_block"));
}

#[test]
fn a_folder_that_is_back_before_anybody_noticed_goes_on() {
    let folder = Folder::network();
    let server = folder.start();
    let alice = server.join("Alice");
    alice.command("instance survival");
    server.settle();
    assert!(server.run("survival/main", "give Alice diamond 1"));
    folder.rename("services/survival", "away");
    assert!(server.run("survival/main", "give Alice diamond 1"));
    server.tick(200);
    folder.wait_for("state/removed/tenants/survival.main/.atomic/survival.json");
    folder.rename("away", "services/survival");
    assert!(server.run("survival/main", "give Alice diamond 1"));
    alice.command("instance lobby");
    server.settle();
    server.tick(40);
    // The older save does not come back over the newer one.
    alice.command("instance survival");
    server.settle();
    assert_eq!(alice.state().count("diamond"), 3);
    assert!(!folder.has("state/removed"));
}

#[test]
fn players_reload_with_the_permission_and_the_entry_can_move() {
    let folder = Folder::network();
    let server = folder.start();
    let alice = server.join("Alice");
    alice.command("network reload");
    alice.expect("command.unknown.command");
    server.console("perm user allow Alice atomicmc.network.manage");
    server.tick(2);
    assert!(alice.suggest("network reload ").contains(&"--preview".to_string()));

    folder.edit("network.toml", "\"lobby\"", "\"survival\"");
    folder.edit("services/survival/service.toml", "routing", "private = true\nrouting");
    alice.messages();
    alice.command("network reload");
    let said = RefCell::new(String::new());
    server.wait_until("the answer", || {
        alice.messages().iter().for_each(|m| *said.borrow_mut() += &m.text);
        said.borrow().contains("survival/main: private off → on")
    });
    assert!(said.borrow().contains("entry_service lobby → survival"));
    let bob = server.join("Bob");
    assert_eq!(bob.instance(), "survival/main", "whoever joins comes in");
    bob.command("instance lobby");
    server.settle();
    bob.command("instance survival");
    server.settle();
    assert_eq!(bob.instance(), "lobby/main", "but it is private otherwise");

    // Everybody ends up in the entry Service, although it is private.
    folder.rename("services/lobby", "lobby");
    reload(&server);
    assert_eq!((alice.instance().as_str(), bob.instance().as_str()), ("survival/main", "survival/main"));

    // If there is no room for somebody, that is said.
    folder.rename("lobby", "services/lobby");
    folder.edit(MAIN, "view_distance = 2", "view_distance = 2\nmax_players = 1");
    reload(&server);
    alice.command("instance lobby");
    server.settle();
    assert_eq!(alice.instance(), "lobby/main");
    folder.remove("services/lobby");
    server.console("network reload");
    server.tick(5);
    server.wait_until("Alice to be gone", || server.stats("survival/main").network_players == 1);
}

#[test]
fn plugins_belong_to_it() {
    let folder = Folder::network();
    let server = folder.start();
    let alice = server.join("Alice");
    alice.command("instance survival");
    server.settle();
    fs::create_dir_all(folder.0.join("services/survival/plugins")).unwrap();
    fs::copy(plugin("scoreboard"), folder.0.join("services/survival/plugins/scoreboard.wasm")).unwrap();
    let table = "plugins = [\"scoreboard\"]\n\n[plugin.scoreboard.config.layouts.survival]\ntitle = \"S\"\nlines = [\"one\"]\n";
    let file = "services/survival/service.toml";
    folder.write(file, &format!("{}{table}", folder.read(file)));
    // A new Instance at the same time. `plugins reload` does not do half of it.
    folder.instance("games", "arena");
    assert!(server.console("plugins reload")[0].contains("network reload"));
    assert!(reload(&server).contains("New plugin scoreboard of Service survival"));
    let lines = || {
        server.tick(25);
        server.settle();
        alice.state().sidebar.map(|s| s.lines).unwrap_or_default()
    };
    assert_eq!(lines(), ["one"]);
    folder.edit(file, "\"one\"", "\"two\"");
    let said = reload(&server);
    assert_eq!(said, "  The plugin scoreboard of Service survival has other settings\n  All plugins start anew");
    assert_eq!(lines(), ["two"]);
    // Something else does not make plugins start anew.
    server.trace();
    folder.edit(MAIN, "view_distance = 2", "view_distance = 3");
    reload(&server);
    assert_eq!(stopped(&server), [""; 0]);
}

fn said(p: &Player, line: &str) -> String {
    p.messages();
    p.command(line);
    p.messages().into_iter().map(|m| m.text).collect::<Vec<_>>().join("\n")
}

/// Copies that were told to stop since the last look.
fn stopped(server: &Server) -> Vec<String> {
    server.trace().into_iter().filter(|t| t.what == "stop").map(|t| t.plugin).collect()
}

/// The probe between two others, all in the folder of the Network.
fn three_plugins() -> Folder {
    let folder = Folder::network();
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let _ = Plugin::build(repository.join("plugins/tests/probe"));
    fs::create_dir_all(folder.0.join("plugins")).unwrap();
    for name in ["economy", "scoreboard"] {
        fs::copy(plugin(name), folder.0.join(format!("plugins/{name}.wasm"))).unwrap();
    }
    let probe = repository.join("plugins/target/wasm32-unknown-unknown/release/probe.wasm");
    fs::copy(probe, folder.0.join("plugins/probe.wasm")).unwrap();
    let table = "\n[plugin.scoreboard.config.layouts.lobby]\ntitle = \"S\"\nlines = [\"one\"]\n";
    let text = folder.read("network.toml");
    folder.write("network.toml", &format!("{text}plugins = [\"economy\", \"probe\", \"scoreboard\"]\n{table}"));
    folder
}

#[test]
fn one_plugin_goes_and_comes_while_the_others_go_on() {
    let folder = three_plugins();
    let server = folder.start();
    let alice = server.join("Alice");
    assert!(said(&alice, "probe remember").contains("seen 1"));
    server.tick(25);
    server.settle();
    assert!(alice.state().sidebar.is_some());
    server.trace();

    // One before the probe goes: the probe moves up in the list and keeps its memory and what it waits for.
    alice.messages();
    alice.command("probe job 300");
    alice.command("probe wait 10");
    alice.command("probe menu");
    assert_eq!(server.console("plugins unload economy --network"), ["Unloaded economy from the Network"]);
    server.tick(2);
    let state = alice.state();
    assert!(!state.commands.contains(&"balance".into()) && state.commands.contains(&"probe".into()));
    assert!(state.menu.is_some() && state.sidebar.is_some(), "those of others stay");
    server.tick(12);
    server.settle();
    let heard: Vec<String> = alice.messages().into_iter().map(|m| m.text).collect();
    // It goes on before the game itself does, so it counts one tick less.
    assert!(heard.iter().any(|m| m == "waited 9") && heard.iter().any(|m| m.starts_with("job ok")), "{heard:?}");
    assert!(said(&alice, "probe remember").contains("seen 2"));
    assert_eq!(stopped(&server), ["economy"]);
    assert!(server.console("plugins").contains(&"economy is switched off for the Network".to_string()));

    // And comes back, in front of the others as the configuration has it.
    assert_eq!(server.console("plugins load economy --network"), ["Loaded economy for the Network"]);
    server.tick(2);
    assert_eq!(stopped(&server), [""; 0]);
    assert!(server.console("plugins")[0].starts_with("economy"));
    assert!(alice.state().commands.contains(&"balance".into()));
    assert!(said(&alice, "balance").contains("100"));
    assert!(said(&alice, "probe remember").contains("seen 3"));

    // What it showed goes with it, and only that.
    alice.command("probe menu");
    server.console("plugins unload scoreboard --network");
    server.tick(2);
    assert!(alice.state().sidebar.is_none() && alice.state().menu.is_some());
    server.console("plugins unload probe --network");
    server.tick(2);
    assert!(alice.state().menu.is_none() && !alice.state().commands.contains(&"probe".into()));
    // It stays that way after a reload of all and a restart, and the files are not needed.
    fs::remove_file(folder.0.join("plugins/scoreboard.wasm")).unwrap();
    assert_eq!(server.console("plugins reload"), ["Loaded economy"]);
    assert_eq!(server.console("network reload"), ["Nothing has changed in the files"]);
    drop(alice);
    server.restart();
    assert_eq!(server.console("plugins").len(), 3);
    let text = folder.read("network.toml");
    assert!(text.contains("plugins = [\"economy\", \"probe\", \"scoreboard\"]\nplugins_off = [\"scoreboard\", \"probe\"]"), "{text}");
}

#[test]
fn one_plugin_is_reloaded_with_its_settings() {
    let folder = three_plugins();
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    bob.command("instance survival");
    server.settle();
    for p in [&alice, &bob] {
        assert!(said(p, "probe remember").contains("seen 1"));
    }
    server.trace();
    folder.edit("network.toml", "\"one\"", "\"two\"");
    assert_eq!(server.console("plugins reload scoreboard"), ["Reloaded scoreboard for the Network"]);
    server.tick(25);
    server.settle();
    assert_eq!(alice.state().sidebar.unwrap().lines, ["two"]);
    assert_eq!(stopped(&server), ["scoreboard"; 2], "once in each Instance");
    for p in [&alice, &bob] {
        assert!(said(p, "probe remember").contains("seen 2"));
    }

    // What an old copy began is not for the new one.
    alice.messages();
    alice.command("probe job 200");
    server.console("plugins reload probe");
    server.tick(2);
    std::thread::sleep(Duration::from_millis(400));
    server.settle();
    server.tick(3);
    assert!(!alice.heard("job ok"));
    assert!(said(&alice, "probe remember").contains("seen 1"));

    // A mistake changes nothing.
    folder.write("network.toml", &format!("{}\n[plugin.probe.config]\nbrokn = 1\n", folder.read("network.toml")));
    let lines = server.console("plugins reload probe");
    assert!(lines[0].starts_with("Nothing changed") && lines[0].contains("brokn"), "{lines:?}");
    assert!(said(&alice, "probe remember").contains("seen 2"));
}

/// A command of a player that answers later.
fn change(server: &Server, p: &Player, line: &str, says: &str) {
    p.messages();
    p.command(line);
    let heard = RefCell::new(Vec::new());
    server.wait_until(&format!("{line}: {says}"), || {
        heard.borrow_mut().extend(p.messages().into_iter().map(|m| m.text));
        let heard = heard.borrow();
        assert!(heard.len() < 3, "{line}: {heard:?}");
        heard.iter().any(|m| m.contains(says))
    });
    server.tick(2);
}

#[test]
fn plugins_are_changed_where_somebody_is() {
    let folder = three_plugins();
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    bob.command("instance survival");
    server.settle();
    server.console("op Alice");
    server.tick(2);
    for p in [&alice, &bob] {
        assert!(said(p, "probe remember").contains("seen 1"));
    }
    let before = [folder.read("network.toml"), folder.read(MAIN)];
    assert_eq!(alice.suggest("plugins unload "), ["economy", "probe", "scoreboard"]);
    assert_eq!(alice.suggest("plugins load "), [""; 0]);

    // Only here, although it is installed for the Network.
    change(&server, &alice, "plugins unload probe", "Unloaded probe from Instance lobby/main");
    assert_eq!(alice.suggest("plugins load "), ["probe"]);
    assert_eq!(alice.suggest("plugins reload "), ["economy", "scoreboard"]);
    assert!(said(&alice, "plugins").contains("probe (switched off)"));
    assert!(!alice.state().commands.contains(&"probe".into()));
    assert!(said(&bob, "probe remember").contains("seen 2"), "it goes on elsewhere");
    // It still sees the Instance it does not run in.
    assert!(said(&bob, "probe reach").contains("lobby/main:1"));
    assert!(folder.read("services/lobby/instances/main/instance.toml").contains("plugins_off = [\"probe\"]"));
    assert_eq!([folder.read("network.toml"), folder.read(MAIN)], before);
    change(&server, &alice, "plugins unload probe", "Nothing changed. probe does not run in Instance lobby/main");
    change(&server, &alice, "plugins reload probe", "probe does not run in Instance lobby/main");
    change(&server, &alice, "plugins load economy", "economy is loaded already");
    change(&server, &alice, "plugins load nope", "there is no");
    alice.command("plugins reload --network");
    alice.expect("The name of the plugin comes first");

    // A wider place counts more, and switching it on there does so everywhere in it.
    change(&server, &alice, "plugins unload probe --instance survival/main", "Unloaded probe from Instance survival/main");
    change(&server, &alice, "plugins load probe --service survival", "Loaded probe for Service survival");
    assert!(said(&bob, "probe remember").contains("seen 1"));
    change(&server, &alice, "plugins unload probe --network", "Unloaded probe from the Network");
    change(&server, &alice, "plugins load probe", "probe is switched off for the Network. /plugins load probe --network switches");
    assert_eq!(server.console("network reload"), ["Nothing has changed in the files"]);
    change(&server, &alice, "plugins load probe --network", "Loaded probe for the Network");
    assert!(said(&alice, "probe remember").contains("seen 1") && said(&bob, "probe remember").contains("seen 1"));
    assert_eq!([folder.read("network.toml"), folder.read(MAIN)], before, "all is as it was");

    // Something that is in no list is added to that of the place.
    fs::rename(folder.0.join("plugins/economy.wasm"), folder.0.join("plugins/money.wasm")).unwrap();
    assert!(server.console("plugins load money")[0].contains("--instance"), "the console has to say where");
    change(&server, &alice, "plugins unload economy --network", "Unloaded economy");
    assert_eq!(alice.suggest("plugins load "), ["money"]);
    change(&server, &alice, "plugins load money", "Loaded money for Instance lobby/main");
    assert!(alice.state().commands.contains(&"balance".into()) && !bob.state().commands.contains(&"balance".into()));
    assert!(folder.read("services/lobby/instances/main/instance.toml").contains("plugins = [\"money\"]"));
    change(&server, &alice, "plugins load money --network", "money is installed for Instance lobby/main, so it cannot be for the Network");
    change(&server, &alice, "plugins reload", "Loaded probe, scoreboard, money");
}

#[test]
fn plugins_are_only_changed_where_one_may() {
    let folder = three_plugins();
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    bob.command("plugins unload probe");
    bob.expect("command.unknown.command");
    server.console("perm user allow Alice atomicmc.plugins.manage --instance lobby/main");
    server.tick(2);
    let needs = "You need the permission atomicmc.plugins.manage for";
    change(&server, &alice, "plugins unload probe --network", &format!("{needs} the Network"));
    change(&server, &alice, "plugins unload probe --instance survival/main", &format!("{needs} Instance survival/main"));
    change(&server, &alice, "plugins reload probe", &format!("{needs} the Network"));
    change(&server, &alice, "plugins reload", "you need the permission atomicmc.plugins.manage for the Network");
    change(&server, &alice, "plugins unload probe", "Unloaded probe from Instance lobby/main");
    change(&server, &alice, "plugins load probe", "Loaded probe for Instance lobby/main");
    // Everywhere but in one Instance is not the whole Network.
    server.console("perm user allow Bob atomicmc.plugins.manage --network");
    server.console("perm user deny Bob atomicmc.plugins.manage --instance survival/main");
    server.tick(2);
    change(&server, &bob, "plugins unload probe --network", &format!("{needs} the Network"));
    change(&server, &bob, "plugins unload probe --service survival", &format!("{needs} Service survival"));
    change(&server, &bob, "plugins reload scoreboard", &format!("{needs} the Network"));
    change(&server, &bob, "plugins unload probe --service lobby", "Unloaded probe from Service lobby");
}

#[test]
fn loading_does_not_reach_beyond_its_place() {
    let folder = three_plugins();
    let text = folder.read("network.toml");
    folder.write("network.toml", &text.replace("\"economy\", ", ""));
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    alice.command("instance survival");
    server.settle();
    server.console("perm user allow Alice atomicmc.plugins.manage --instance survival/main");
    server.tick(2);
    // The owner has installed it for the Network, and did not reload yet.
    folder.write("network.toml", &text);
    change(&server, &alice, "plugins load economy", "Nothing changed. The files have other changes: economy is installed for the Network");
    assert!(!bob.state().commands.contains(&"balance".into()));

    // The same with a place where it is not switched off any more.
    let lobby = "services/lobby/instances/main/instance.toml";
    for place in ["survival/main", "lobby/main"] {
        server.console(&format!("plugins unload probe --instance {place}"));
    }
    server.tick(2);
    let off = folder.read(lobby);
    folder.write(lobby, &off.replace("plugins_off = [\"probe\"]\n", ""));
    change(&server, &alice, "plugins load probe", "Nothing changed. The files have other changes");
    assert!(!bob.state().commands.contains(&"probe".into()));
    // While it runs somewhere else, too.
    folder.write(lobby, &off);
    change(&server, &alice, "plugins load probe", "Loaded probe for Instance survival/main");
    folder.write(lobby, &off.replace("plugins_off = [\"probe\"]\n", ""));
    change(&server, &alice, "plugins unload probe", "Unloaded probe from Instance survival/main");
    assert!(!bob.state().commands.contains(&"probe".into()));
    assert_eq!(server.console("plugins load economy --network"), ["Loaded economy for the Network"]);
}

#[test]
fn a_new_file_is_read_and_the_places_are_named() {
    let folder = three_plugins();
    let server = folder.start();
    let alice = server.join("Alice");
    for place in ["survival/main", "lobby/main"] {
        server.console(&format!("plugins unload probe --instance {place}"));
    }
    server.tick(2);
    fs::copy(folder.0.join("plugins/economy.wasm"), folder.0.join("plugins/probe.wasm")).unwrap();
    server.console("plugins unload economy --network");
    assert_eq!(server.console("plugins load probe --instance lobby/main"), ["Loaded probe for Instance lobby/main"]);
    server.tick(2);
    let commands = alice.state().commands;
    assert!(commands.contains(&"balance".into()) && !commands.contains(&"probe".into()), "the new file runs");
    server.console("plugins unload probe --network");

    // Installed in one Instance only, it does not run in the whole Network.
    // Out of both lists there.
    folder.edit("network.toml", "\"economy\", ", "");
    let text = folder.read(MAIN);
    folder.write(MAIN, &format!("plugins = [\"economy\"]\n{text}"));
    server.console("plugins reload");
    server.console("plugins unload economy --network");
    assert_eq!(server.console("plugins load economy --network"), ["Loaded economy for Instance survival/main"]);
}

#[test]
fn files_are_put_back_if_one_cannot_be_written() {
    let folder = three_plugins();
    let server = folder.start();
    let files = ["services/lobby/instances/main/instance.toml", MAIN];
    for place in ["survival/main", "lobby/main"] {
        server.console(&format!("plugins unload probe --instance {place}"));
    }
    let before = files.map(|f| folder.read(f));
    // A folder in the place of the file that is written first makes the second one fail.
    let blocked = folder.0.join(format!("{MAIN}.tmp"));
    fs::create_dir_all(&blocked).unwrap();
    let said = server.console("plugins load probe --network");
    assert!(said[0].starts_with("Nothing changed") && said[0].contains("instance.toml"), "{said:?}");
    assert_eq!(files.map(|f| folder.read(f)), before);
    fs::remove_dir_all(blocked).unwrap();
    assert_eq!(server.console("plugins load probe --network"), ["Loaded probe for the Network"]);
}

#[test]
fn figures_stay_with_their_plugin() {
    let folder = three_plugins();
    let server = folder.start();
    let alice = server.join("Alice");
    let does = |line: &str| {
        let said = said(&alice, line);
        assert!(said.contains("ok"), "{line}: {said}");
        server.tick(6);
    };
    alice.command("probe figures");
    server.tick(6);
    let before = alice.figure("Board");

    // The probe moves up in the list, to where the economy was, and the scoreboard to where the probe was.
    server.console("plugins unload economy --network");
    server.tick(2);
    does("probe change Still mine");
    let after = alice.figure("Still mine");
    assert_eq!((after.entity, after.spawned), (before.entity, 1));
    alice.click_figure(&alice.figure("Moo"), Click::Right);
    alice.expect("cow Right 1");
    server.console("plugins unload scoreboard --network");
    server.tick(6);
    assert_eq!(alice.figures().len(), 2, "those of others stay");

    // And back again.
    server.console("plugins load economy --network");
    server.console("plugins load scoreboard --network");
    server.tick(2);
    does("probe change Mine again");
    assert_eq!(alice.figure("Mine again").entity, before.entity);
    server.console("plugins unload economy --network");
    server.console("plugins unload probe --network");
    server.tick(6);
    assert_eq!(alice.figures().len(), 0);
}

#[test]
fn a_plugin_can_be_loaded_after_it_was_taken_out_of_the_list() {
    let folder = three_plugins();
    let server = folder.start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    server.console("rank grant Alice admin");
    alice.command("instance survival");
    server.settle();
    change(&server, &alice, "plugins unload probe", "Unloaded probe from Instance survival/main");
    folder.edit("network.toml", "\"probe\", ", "");
    // Both lists of the same file change.
    change(&server, &alice, "plugins load probe", "Loaded probe for Instance survival/main");
    let file = folder.read(MAIN);
    assert!(file.contains("plugins = [\"probe\"]") && !file.contains("plugins_off"), "{file}");
    // It runs there once, though the one of the Network goes on elsewhere until a reload.
    server.trace();
    assert!(said(&alice, "probe remember").contains("seen 1"));
    let plugins = server.console("plugins");
    assert_eq!(plugins.iter().filter(|l| l.starts_with("probe")).count(), 2, "{plugins:?}");
    assert!(bob.state().commands.contains(&"probe".into()));
    server.console("plugins unload probe --instance survival/main");
    server.tick(2);
    assert!(!alice.state().commands.contains(&"probe".into()), "there was only one");
    assert_eq!(stopped(&server), ["probe"]);

    // The locks are free: a reload works, and commands are saved.
    server.console("plugins load probe --instance survival/main");
    server.console("plugins reload");
    server.tick(2);
    assert!(!bob.state().commands.contains(&"probe".into()) && alice.state().commands.contains(&"probe".into()));
    alice.command("difficulty hard");
    server.settle();
    folder.wait_for(MAIN);
    assert!(folder.read(MAIN).contains("difficulty = \"hard\""));
}

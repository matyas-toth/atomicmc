//! The gate of `plugins/auth`: nobody gets past it without a password, whatever they try.

use atomic_test::{Player, Plugin, Server, TestServer};
use serde_json::json;
use std::path::{Path, PathBuf};

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(name)
}

fn network(config: serde_json::Value) -> TestServer {
    TestServer::new()
        .instance("auth/main")
        .instance("lobby/main")
        .instance("survival/main")
        .gameplay("auth/main", json!({ "feature_player_visibility": false, "always_spawn_on_join": true, "level_type": "empty" }))
        .plugin(Plugin::build(folder("auth")).config(config))
        .plugin(Plugin::build(folder("tests/probe")))
}

/// Passwords are checked beside the game, and the way to the lobby takes a moment as well.
#[track_caller]
fn arrives(server: &Server, player: &Player, at: &str) {
    server.wait_until(&format!("{} is in {at}", player.name), || {
        // Nobody can say where a player is who is on the way.
        server.settle();
        player.instance() == at
    });
}

#[track_caller]
fn hears(server: &Server, player: &Player, text: &str) {
    server.wait_until(&format!("{} hears {text:?}", player.name), || {
        server.tick(1);
        player.heard(text)
    });
}

#[test]
fn a_new_player_registers_and_logs_in_the_next_time() {
    let server = network(json!({})).start();
    let alice = server.join("Alice");
    server.tick(25);
    assert_eq!(alice.instance(), "auth/main");
    let said: Vec<String> = alice.messages().into_iter().map(|m| format!("{}: {}", m.kind, m.text)).collect();
    for part in ["title: REGISTER", "subtitle: /register <password> <password>", "chat:   Welcome, Alice!"] {
        assert!(said.iter().any(|s| s == part), "{part} is missing in {said:#?}");
    }

    // What does not work.
    for (line, answer) in [
        ("login secret-1", "You have no account yet"),
        ("register", "Type /register <password> <password>"),
        ("register secret-1", "Type your password twice"),
        ("register secret-1 secret-2", "The two passwords are not the same"),
        ("register a b c", "A password cannot have spaces"),
        ("register abc abc", "Too short: at least 6 characters"),
        ("register 123456 123456", "Too easy to guess"),
        ("reg alice alice", "Too short"),
    ] {
        alice.messages();
        alice.command(line);
        alice.expect(answer);
        assert_eq!(alice.instance(), "auth/main", "{line}");
    }
    alice.command("reg s3cret! s3cret!");
    arrives(&server, &alice, "lobby/main");
    alice.command("login s3cret!");
    alice.expect("You are logged in already");
    alice.command("instance survival");
    arrives(&server, &alice, "survival/main");

    // Another connection has to log in again, wherever the player was.
    alice.leave();
    server.settle();
    let alice = server.join("Alice");
    server.tick(2);
    assert_eq!(alice.instance(), "auth/main");
    hears(&server, &alice, "Welcome back, Alice!");
    alice.command("register another-1 another-1");
    alice.expect("You have an account already");
    alice.command("login wrong-1");
    hears(&server, &alice, "Wrong password. 2 attempts left");
    assert_eq!(alice.instance(), "auth/main");
    alice.command("l s3cret!");
    arrives(&server, &alice, "lobby/main");

    // The account is still there after a restart, and nobody is logged in.
    drop(alice);
    server.restart();
    let alice = server.join("Alice");
    server.tick(2);
    assert_eq!(alice.instance(), "auth/main");
    alice.command("login s3cret!");
    arrives(&server, &alice, "lobby/main");
}

#[test]
fn a_window_asks_for_the_password() {
    let server = network(json!({ "window": true, "texts": { "Register": "Regisztrálok", "The two passwords are not the same": "Nem egyezik" } })).start();
    let alice = server.join("Alice");
    server.tick(25);
    let window = alice.state().dialog.expect("a window");
    assert_eq!((window.title.as_str(), window.buttons[0].as_str()), ("REGISTER", "Regisztrálok"));
    alice.press("Regisztrálok", json!({ "password": "s3cret!", "again": "s3cret" }));
    server.tick(2);
    let window = alice.state().dialog.expect("once more");
    assert!(window.text.iter().any(|t| t == "Nem egyezik"), "{window:?}");
    alice.press("Regisztrálok", json!({ "password": "s3cret!", "again": "s3cret!" }));
    arrives(&server, &alice, "lobby/main");
    alice.leave();
    server.settle();
    let alice = server.join("Alice");
    server.tick(25);
    assert_eq!(alice.state().dialog.expect("a window").title, "LOG IN");
    // The commands work all the same.
    alice.command("login s3cret!");
    arrives(&server, &alice, "lobby/main");
}

#[test]
fn nobody_can_do_anything_before() {
    let server = network(json!({})).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    // Whoever only has the name of an admin is no admin.
    server.console("op Alice");
    server.tick(5);
    let mut commands = alice.state().commands;
    commands.sort();
    assert_eq!(commands, ["l", "login", "reg", "register"]);
    for line in ["instance lobby", "instance", "help", "msg Bob hi", "gamemode creative", "tp 0 100 0", "logout", "auth reset Bob", "op Bob", "say hi"] {
        alice.messages();
        alice.command(line);
        server.tick(3);
        assert!(alice.heard("command.unknown.command"), "{line}");
        assert_eq!(alice.instance(), "auth/main", "{line}");
    }
    assert!(alice.suggest("/instance ").is_empty() && alice.suggest("/msg ").is_empty() && alice.suggest("/gamemode ").is_empty());

    // Not a step, neither in the air nor anywhere else, and nobody sees anybody.
    let at = alice.state().position;
    for (x, y, z) in [(at.x + 0.3, at.y, at.z), (at.x, at.y - 0.5, at.z), (at.x + 3.0, at.y + 2.0, at.z)] {
        alice.move_to(x, y, z);
        server.tick(1);
        let now = alice.state().position;
        assert_eq!((now.x, now.y, now.z), (at.x, at.y, at.z));
    }
    server.tick(100);
    assert_eq!(alice.state().position.y, at.y, "nobody falls, and nobody is kicked for flying");
    bob.messages();
    alice.chat("s3cret!");
    server.tick(2);
    alice.expect("Type /register <password> <password>, with the slash");
    let said = bob.messages();
    assert!(!said.iter().any(|m| m.text.contains("Alice") || m.text.contains("s3cret")), "{said:#?}");

    alice.command("register s3cret! s3cret!");
    arrives(&server, &alice, "lobby/main");
    assert!(!bob.heard("Alice"));
    let commands = alice.state().commands;
    assert!(commands.contains(&"gamemode".into()) && commands.contains(&"instance".into()), "{commands:?}");
    // In the lobby one can walk again.
    let at = alice.state().position;
    alice.move_to(at.x + 0.3, at.y, at.z);
    server.tick(1);
    assert!((alice.state().position.x - at.x - 0.3).abs() < 1e-6);
}

#[test]
fn guessing_and_waiting_end_at_the_door() {
    let server = network(json!({ "seconds": 10, "attempts": 2 })).start();
    let alice = server.join("Alice");
    alice.command("register s3cret! s3cret!");
    arrives(&server, &alice, "lobby/main");

    // Nobody can throw out who is playing by joining with the same name, nor with another spelling.
    // They always hear why, though their client is still talking when the connection ends.
    for _ in 0..20 {
        let why = server.try_join("Alice").err().expect("the name is taken");
        assert!(why.contains("playing already"), "{why}");
    }
    assert_eq!(alice.instance(), "lobby/main");
    let other = server.join("ALICE");
    hears(&server, &other, "This name is registered as Alice");
    alice.leave();
    server.settle();

    let thief = server.join("Alice");
    server.tick(2);
    thief.command("login wrong-1");
    hears(&server, &thief, "Wrong password. One attempt left");
    // The owner can still get in: this one is not logged in, so the newest connection counts.
    let alice = server.join("Alice");
    server.tick(2);
    alice.command("login wrong-2");
    hears(&server, &alice, "One attempt left");
    alice.command("login wrong-3");
    hears(&server, &alice, "Wrong password, too many times");

    let slow = server.join("Slow");
    server.tick(205);
    slow.expect("You took too long");
}

#[test]
fn passwords_can_be_changed_and_removed() {
    let server = network(json!({})).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    alice.command("register s3cret! s3cret!");
    arrives(&server, &alice, "lobby/main");
    bob.command("register hunter-2 hunter-2");
    arrives(&server, &bob, "lobby/main");

    alice.command("changepassword s3cret!");
    alice.expect("Type /changepassword <old password> <new password>");
    alice.command("changepassword wrong-1 n3w-one!");
    hears(&server, &alice, "That is not your old password");
    alice.command("changepassword s3cret! abc");
    hears(&server, &alice, "Too short");
    alice.command("changepassword s3cret! n3w-one!");
    hears(&server, &alice, "Your password is changed");

    // Out through the same door.
    alice.command("logout");
    arrives(&server, &alice, "auth/main");
    server.tick(2);
    alice.command("login s3cret!");
    hears(&server, &alice, "Wrong password");
    alice.command("login n3w-one!");
    arrives(&server, &alice, "lobby/main");

    // Somebody forgot theirs. Only the team can help.
    alice.command("auth reset Bob");
    alice.expect("command.unknown.command");
    server.console("op Alice");
    server.tick(2);
    alice.command("auth reset Bob");
    alice.expect("The password of Bob is gone");
    bob.leave();
    server.settle();
    let bob = server.join("Bob");
    server.tick(2);
    bob.command("login hunter-2");
    bob.expect("You have no account yet");
    bob.command("register hunter-3 hunter-3");
    arrives(&server, &bob, "lobby/main");
}

#[test]
fn whoever_comes_in_elsewhere_goes_to_the_gate() {
    // The first Instance is the one people join. Here it is not the gate.
    let server = TestServer::new().instance("lobby/main").instance("auth/main").plugin(Plugin::build(folder("auth"))).start();
    let alice = server.join("Alice");
    alice.command("list");
    alice.chat("hi");
    arrives(&server, &alice, "auth/main");
    let said = alice.messages();
    assert!(!said.iter().any(|m| m.text.contains("commands.list") || m.text.contains("Alice: hi")), "{said:#?}");
    server.tick(2);
    alice.command("register s3cret! s3cret!");
    arrives(&server, &alice, "lobby/main");
    // Loaded anew, the plugin still knows who is logged in.
    server.console("plugins reload auth");
    server.settle();
    server.tick(45);
    assert_eq!(alice.instance(), "lobby/main");
}

#[test]
fn passwords_do_not_get_into_files() {
    let root = std::env::temp_dir().join(format!("atomic-auth-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("plugins")).unwrap();
    let _ = Plugin::build(folder("auth"));
    std::fs::copy(folder("target/wasm32-unknown-unknown/release/auth.wasm"), root.join("plugins/auth.wasm")).unwrap();
    for service in ["auth", "lobby"] {
        std::fs::create_dir_all(root.join(format!("services/{service}/instances/main"))).unwrap();
        std::fs::write(root.join(format!("services/{service}/service.toml")), "routing = \"fixed\"\ninstance = \"main\"\n").unwrap();
        // The log has commands here, unlike in the example.
        std::fs::write(root.join(format!("services/{service}/instances/main/instance.toml")), "[gameplay]\nlevel_type = \"empty\"\n").unwrap();
    }
    let network = "bind = \"127.0.0.1:0\"\nmetrics_bind = \"127.0.0.1:0\"\nentry_service = \"auth\"\nplugins = [\"auth\"]\n";
    std::fs::write(root.join("network.toml"), network).unwrap();
    let server = TestServer::new().root(&root).start();
    let alice = server.join("Alice");
    alice.command("register pw-Tr0ub4dor pw-Tr0ub4dor");
    arrives(&server, &alice, "lobby/main");
    alice.command("login pw-Tr0ub4dor");
    alice.command("changepassword pw-Tr0ub4dor pw-Tr0ub4dor-2");
    hears(&server, &alice, "Your password is changed");
    let trace = format!("{:?}", server.trace());
    drop(alice);
    drop(server);

    let mut files = vec![root.clone()];
    let (mut seen, mut accounts) = (0, false);
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(!text.contains("Tr0ub4dor"), "{} has the password", path.display());
        (seen, accounts) = (seen + 1, accounts || text.contains("account/alice"));
    }
    assert!(seen > 3 && accounts, "{seen} files");
    assert!(!trace.contains("Tr0ub4dor"));
    let _ = std::fs::remove_dir_all(&root);
}

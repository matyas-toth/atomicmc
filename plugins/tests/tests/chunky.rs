//! The `chunky` plugin on the real server.

use atomic_test::{Player, Plugin, Server, TestServer};
use serde_json::{Value, json};

const HERE: &str = "survival/main";

fn chunky() -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/../chunky"))
}

/// A server with terrain.
fn start(config: Value) -> Server {
    let normal = json!({ "level_type": "normal", "seed": 77 });
    TestServer::new().instance(HERE).gameplay(HERE, normal).plugin(chunky().config(config)).start()
}

fn admin<'a>(server: &'a Server, name: &str) -> Player<'a> {
    let player = server.join(name);
    server.console(&format!("rank grant {name} admin"));
    player.messages();
    player
}

fn lines(player: &Player) -> Vec<String> {
    player.messages().into_iter().map(|m| m.text).collect()
}

/// Wait for a line of the plugin, and give it back.
fn hear(server: &Server, player: &Player, text: &str) -> String {
    let found = std::cell::RefCell::new(None);
    server.wait_until(text, || {
        *found.borrow_mut() = lines(player).into_iter().find(|l| l.contains(text));
        found.borrow().is_some()
    });
    found.into_inner().unwrap()
}

fn awake(server: &Server) -> bool {
    server.ask(json!({ "do": "stats", "instance": HERE })).is_ok()
}

#[test]
fn it_generates_what_is_picked_and_keeps_it() {
    let server = start(json!({}));
    let alice = server.join("Alice");
    alice.command("chunky start");
    server.tick(2);
    assert!(!lines(&alice).iter().any(|l| l.contains("generating")), "not without the permission");
    let alice = {
        alice.leave();
        admin(&server, "Alice")
    };
    alice.command("chunky world survival");
    alice.command("chunky center 2000 -2000");
    alice.command("chunky radius 40");
    alice.command("chunky shape square");
    alice.expect("survival: a square of 40 blocks around 2000 -2000, 36 chunks");
    alice.command("chunky start");
    let done = hear(&server, &alice, "survival is done: ");
    assert!(done.contains("36 new chunks"), "{done}");
    alice.command("chunky progress");
    alice.expect("There are no tasks");

    // It is still there after a restart.
    drop(alice);
    server.restart();
    let alice = admin(&server, "Alice");
    alice.command("chunky start survival square 2000 -2000 56");
    let done = hear(&server, &alice, "survival is done: ");
    assert!(done.contains("28 new chunks") && done.contains("36 were there already"), "{done}");
    alice.command("chunky start survival/the_end circle 0 0 20");
    hear(&server, &alice, "survival/the_end is done: ");
}

#[test]
fn it_goes_on_without_players_and_after_a_restart() {
    let server = start(json!({}));
    let alice = admin(&server, "Alice");
    alice.command("chunky start survival square 3000 3000 250");
    hear(&server, &alice, "generating a square of 250 blocks");
    // `chunky › survival: 64 of 1,089 chunks (5.88%), ...`
    let done = |player: &Player| {
        player.command("chunky progress");
        let line = hear(&server, player, " chunks (");
        assert!(line.contains(" of 1,089 chunks"), "{line}");
        line.split(" of ").next().unwrap().rsplit(' ').next().unwrap().replace(',', "").parse::<u32>().unwrap()
    };
    server.wait_until("the first chunks are there", || done(&alice) > 0);
    let before = done(&alice);
    alice.leave();
    // Far longer than an Instance stays awake for nothing.
    server.tick(60);
    assert!(awake(&server), "it stays awake");

    server.restart();
    assert!(!awake(&server));
    let alice = admin(&server, "Alice");
    assert!(done(&alice) >= before, "it goes on where it was");
    let after = done(&alice);
    server.wait_until("there are more", || done(&alice) > after);

    alice.command("chunky pause");
    hear(&server, &alice, "survival is paused");
    server.settle();
    alice.command("chunky progress");
    let first = hear(&server, &alice, " chunks (");
    server.tick(40);
    alice.command("chunky progress");
    let second = hear(&server, &alice, " chunks (");
    assert!(first.contains("paused") && first == second, "{first} {second}");
    alice.command("chunky start");
    hear(&server, &alice, "survival is paused. Use /chunky continue survival");

    alice.command("chunky continue survival");
    hear(&server, &alice, "survival goes on");
    alice.command("chunky continue survival");
    hear(&server, &alice, "survival is not paused");
    alice.command("chunky cancel");
    hear(&server, &alice, "survival is cancelled");
    alice.command("chunky progress");
    hear(&server, &alice, "There are no tasks");
    alice.leave();
    server.wait_until("it falls asleep when there is nothing to do", || !awake(&server));
}

#[test]
fn it_rests_while_players_are_there() {
    let server = start(json!({ "rest_at_players": 2 }));
    let alice = admin(&server, "Alice");
    let bob = server.join("Bob");
    server.tick(2);
    alice.command("chunky start survival circle 5000 0 30");
    hear(&server, &alice, "generating a circle of 30 blocks");
    server.tick(60);
    alice.command("chunky progress");
    let line = hear(&server, &alice, " chunks (");
    assert!(line.contains(": 0 of ") && line.contains("resting"), "{line}");
    bob.leave();
    hear(&server, &alice, "survival is done: ");
}

#[test]
fn it_says_what_is_wrong() {
    let server = TestServer::new().instance(HERE).plugin(chunky()).start();
    let alice = admin(&server, "Alice");
    for (line, answer) in [
        ("start", "No terrain is generated there"),
        ("start survival square 29999000 0 5000", "beyond the edge of the world"),
        ("start survival square 5", "Type z as well"),
        ("center 5", "Type both x and z"),
        ("pause", "Nothing is being generated"),
        ("continue", "Nothing is paused"),
    ] {
        alice.command(&format!("chunky {line}"));
        hear(&server, &alice, answer);
    }
    let all = alice.suggest("chunky start sur");
    assert!(all.iter().any(|s| s == "survival") && all.iter().any(|s| s == "survival/the_nether"), "{all:?}");
    let why = TestServer::new().plugin(chunky().config(json!({ "speed": 5 }))).try_start().err().expect("it must not start");
    assert!(why.contains("speed"), "{why}");
}

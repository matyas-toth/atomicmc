//! The `essentials` plugin on the real server.

use atomic_test::{Player, Plugin, Server, TestServer};
use serde_json::{Value, json};

const HERE: &str = "survival/main";
const LOBBY: &str = "lobby/main";

fn essentials(config: Value) -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/../essentials")).config(config)
}

/// Without waiting, for what is not about waiting.
fn quick() -> Value {
    json!({ "countdown": 0, "cooldown": 0 })
}

fn one(config: Value) -> Server {
    TestServer::new().instance(HERE).plugin(essentials(config).on(HERE)).start()
}

#[track_caller]
fn stands_at(server: &Server, p: &Player, x: f64, y: f64, z: f64) {
    server.tick(2);
    let at = p.state().position;
    let near = |a: f64, b: f64| (a - b).abs() < 0.1;
    assert!(near(at.x, x) && near(at.y, y) && near(at.z, z), "{at:?} instead of {x} {y} {z}: {:#?}", p.messages());
}

fn tp(server: &Server, name: &str, to: &str) {
    assert!(server.run(HERE, &format!("tp {name} {to}")));
    server.tick(2);
}

fn said(p: &Player) -> Vec<String> {
    p.messages().into_iter().map(|m| m.text).collect()
}

#[test]
fn homes_are_kept_and_limited() {
    let server = one(json!({ "countdown": 0, "cooldown": 0, "max_homes": 2, "home_limits": { "vip": 3 } }));
    let alice = server.join("Alice");
    alice.command("home");
    alice.expect("home › You have no home yet. /sethome makes one here");
    tp(&server, "Alice", "20.5 -60 0.5");
    alice.command("sethome");
    alice.expect("Your home home is here now");
    tp(&server, "Alice", "40.5 -60 0.5");
    alice.command("home");
    stands_at(&server, &alice, 20.5, -60.0, 0.5);

    tp(&server, "Alice", "60.5 -60 0.5");
    alice.command("sethome Farm");
    alice.expect("Your home farm is here now");
    alice.command("sethome third");
    alice.expect("more than 2 homes");
    alice.command("sethome farm");
    alice.expect("is here now");
    server.console("perm user allow Alice essentials.homes.vip");
    alice.command("sethome third");
    alice.expect("Your home third is here now");
    alice.command("sethome ../etc");
    alice.expect("A name has");
    assert_eq!(alice.suggest("/home "), ["farm", "home", "third"]);
    alice.messages();
    alice.command("home");
    assert_eq!(said(&alice), ["home › 3 homes", "  farm: 60 -60 0", "  home: 20 -60 0", "  third: 60 -60 0"]);

    alice.leave();
    server.restart();
    let alice = server.join("Alice");
    tp(&server, "Alice", "0.5 -60 0.5");
    alice.command("home farm");
    stands_at(&server, &alice, 60.5, -60.0, 0.5);
    alice.command("delhome farm");
    alice.expect("Your home farm is deleted");
    alice.command("home farm");
    alice.expect("There is no home named farm");
    let bob = server.join("Bob");
    assert!(bob.suggest("/home ").is_empty(), "they are Alice's");
}

#[test]
fn nobody_lands_in_lava_or_falls() {
    let server = one(quick());
    let alice = server.join("Alice");
    tp(&server, "Alice", "20.5 -60 0.5");
    alice.command("sethome");
    tp(&server, "Alice", "0.5 -60 0.5");
    // The floor is gone down to the bedrock.
    assert!(server.run(HERE, "fill 20 -63 0 20 -61 0 air"));
    alice.command("home");
    stands_at(&server, &alice, 20.5, -63.0, 0.5);
    tp(&server, "Alice", "0.5 -60 0.5");
    assert!(server.run(HERE, "fill 20 -63 0 20 -61 0 stone"));
    assert!(server.run(HERE, "setblock 20 -60 0 lava"));
    alice.command("home");
    server.tick(2);
    let at = alice.state().position;
    assert!(server.block(HERE, at.block()).is_air() && alice.state().health == 20.0, "{at:?}");
    assert!((at.x - 20.5).abs() < 9.0, "nearby: {at:?}");
    // Somebody filled it up.
    tp(&server, "Alice", "0.5 -60 0.5");
    assert!(server.run(HERE, "fill 10 -60 -10 30 -50 10 stone"));
    alice.command("home");
    stands_at(&server, &alice, 20.5, -49.0, 0.5);
    // Nothing at all to stand on.
    tp(&server, "Alice", "0.5 -60 0.5");
    assert!(server.run(HERE, "fill 10 -64 -10 30 -49 10 air"));
    alice.command("home");
    alice.expect("no safe place");
    stands_at(&server, &alice, 0.5, -60.0, 0.5);
}

#[test]
fn the_countdown_wants_patience() {
    let server = one(json!({ "countdown": 2, "cooldown": 10 }));
    let alice = server.join("Alice");
    tp(&server, "Alice", "20.5 -60 0.5");
    alice.command("sethome");
    tp(&server, "Alice", "0.5 -60 0.5");
    alice.messages();

    alice.command("home");
    server.tick(10);
    alice.expect("Teleport in 2");
    alice.move_to(1.8, -60.0, 0.5);
    server.tick(40);
    alice.expect("because you moved");
    stands_at(&server, &alice, 1.8, -60.0, 0.5);

    alice.command("home");
    server.tick(10);
    assert!(server.run(HERE, "damage Alice 1"));
    server.tick(40);
    alice.expect("because you got hurt");

    alice.command("home");
    server.tick(15);
    alice.command("spawn");
    server.tick(15);
    alice.expect("somewhere else instead");
    server.tick(40);
    alice.expect("spawn › You are at the spawn now");
    alice.command("home");
    alice.expect("more seconds");
    server.console("perm user allow Alice essentials.instant");
    alice.command("home");
    stands_at(&server, &alice, 20.5, -60.0, 0.5);
}

#[test]
fn back_leads_to_deaths_and_teleports() {
    let server = one(quick());
    let alice = server.join("Alice");
    alice.command("back");
    alice.expect("nowhere to go back to");
    tp(&server, "Alice", "20.5 -60 0.5");
    tp(&server, "Alice", "40.5 -60 0.5");
    alice.command("back");
    stands_at(&server, &alice, 20.5, -60.0, 0.5);
    alice.command("back");
    stands_at(&server, &alice, 40.5, -60.0, 0.5);

    assert!(server.run(HERE, "kill Alice"));
    server.tick(2);
    alice.command("back");
    alice.expect("You are dead");
    alice.respawn();
    server.tick(2);
    alice.command("back");
    stands_at(&server, &alice, 40.5, -60.0, 0.5);

    server.console("perm user deny Alice essentials.back.death");
    tp(&server, "Alice", "60.5 -60 0.5");
    assert!(server.run(HERE, "kill Alice"));
    server.tick(2);
    alice.respawn();
    server.tick(2);
    alice.command("back");
    stands_at(&server, &alice, 40.5, -60.0, 0.5);
}

#[test]
fn others_are_asked_first() {
    let server = one(json!({ "countdown": 0, "cooldown": 0, "request_seconds": 2 }));
    let (alice, bob, carol) = (server.join("Alice"), server.join("Bob"), server.join("Carol"));
    tp(&server, "Alice", "20.5 -60 0.5");
    tp(&server, "Bob", "40.5 -60 0.5");
    tp(&server, "Carol", "60.5 -60 0.5");
    alice.command("tpa Alice");
    alice.expect("That is you");
    alice.command("tpaccept");
    alice.expect("Nobody has asked you");

    alice.command("tpa Bob");
    bob.expect("tpa › Alice wants to come to you  Accept  Deny");
    alice.command("tpa Bob");
    alice.expect("asked Bob already");
    alice.command("tpahere Bob");
    alice.expect("asked Bob already");
    bob.command("tpdeny");
    alice.expect("Bob has denied");
    bob.command("tpaccept Alice");
    bob.expect("There is no request named Alice");
    stands_at(&server, &alice, 20.5, -60.0, 0.5);

    alice.command("tpa Bob");
    carol.command("tpahere Bob");
    bob.expect("Carol wants you to come to them");
    bob.command("tpaccept Alice");
    alice.expect("Bob has accepted");
    stands_at(&server, &alice, 40.5, -60.0, 0.5);
    bob.command("tpaccept");
    stands_at(&server, &bob, 60.5, -60.0, 0.5);
    bob.command("tpaccept");
    bob.expect("Nobody has asked you");

    alice.command("tpa Bob");
    std::thread::sleep(std::time::Duration::from_millis(2100));
    bob.command("tpaccept");
    bob.expect("Nobody has asked you");
}

#[test]
fn warps_are_made_by_some_and_used_by_all() {
    let server = one(json!({ "countdown": 0, "cooldown": 0, "warp_permissions": true }));
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    server.console("op Alice");
    tp(&server, "Alice", "20.5 -60 0.5");
    alice.command("setwarp Market");
    alice.expect("The warp market is here now");
    assert!(!bob.state().commands.iter().any(|c| c == "setwarp"));
    bob.command("warp");
    bob.expect("There are no warps");
    bob.command("warp market");
    bob.expect("There is no warp named market");
    server.console("perm user allow Bob essentials.warp.to.market");
    bob.messages();
    bob.command("warps");
    assert_eq!(said(&bob), ["warp › 1 warp", "  market: 20 -60 0"]);
    bob.command("warp market");
    stands_at(&server, &bob, 20.5, -60.0, 0.5);
    alice.command("delwarp market");
    bob.command("warp market");
    bob.expect("There is no warp named market");
}

#[test]
fn the_spawn_is_that_of_the_instance() {
    let server = one(quick());
    let alice = server.join("Alice");
    server.console("op Alice");
    tp(&server, "Alice", "90.5 -60 0.5");
    alice.command("spawn");
    server.tick(2);
    assert!(alice.state().position.x.abs() < 20.0, "the spawn of the World");
    tp(&server, "Alice", "70.5 -60 0.5");
    alice.command("setspawn");
    tp(&server, "Alice", "0.5 -60 0.5");
    alice.command("spawn");
    stands_at(&server, &alice, 70.5, -60.0, 0.5);
}

#[test]
fn everything_reaches_other_instances() {
    let server = TestServer::new().instance(LOBBY).instance(HERE).plugin(essentials(quick())).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    alice.command("instance survival");
    server.settle();
    tp(&server, "Alice", "20.5 -60 0.5");
    alice.command("sethome");
    bob.command("tpa Alice");
    server.settle();
    alice.expect("Bob wants to come to you");
    alice.command("tpaccept");
    server.settle();
    assert_eq!(bob.instance(), HERE);
    stands_at(&server, &bob, 20.5, -60.0, 0.5);
    bob.expect("tpa › You are with Alice now");

    bob.command("back");
    server.settle();
    assert_eq!(bob.instance(), LOBBY);
    alice.command("tpahere Bob");
    server.settle();
    bob.command("tpaccept");
    server.settle();
    assert_eq!(bob.instance(), HERE);
    bob.command("tpa Alice");
    bob.command("instance lobby");
    server.settle();
    alice.command("tpaccept");
    server.settle();
    assert_eq!(bob.instance(), HERE, "wherever Bob is when it is accepted");

    // The floor of the home goes while she is away. Bob stays, so that the Instance is awake.
    alice.command("instance lobby");
    server.settle();
    assert!(server.run(HERE, "fill 20 -63 0 20 -61 0 air"));
    alice.command("home");
    server.settle();
    assert_eq!(alice.instance(), HERE);
    stands_at(&server, &alice, 20.5, -63.0, 0.5);
    alice.command("back");
    server.settle();
    assert_eq!(alice.instance(), LOBBY, "putting her right is no teleport of its own");
    // Without any place, she comes in at the spawn, and back leads to the lobby all the same.
    assert!(server.run(HERE, "fill 10 -64 -10 30 -49 10 air"));
    alice.command("home");
    server.settle();
    server.tick(2);
    alice.expect("home › There is no safe place to stand there");
    assert_eq!(alice.instance(), HERE);
    alice.command("back");
    server.settle();
    assert_eq!(alice.instance(), LOBBY);
    // The next teleport counts again.
    alice.command("instance survival");
    server.settle();
    tp(&server, "Alice", "50.5 -60 0.5");
    tp(&server, "Alice", "70.5 -60 0.5");
    alice.command("back");
    stands_at(&server, &alice, 50.5, -60.0, 0.5);
}

#[test]
fn parts_can_be_switched_off() {
    let server = one(json!({ "warps": false, "back": false, "requests": false }));
    let alice = server.join("Alice");
    let commands = alice.state().commands;
    let has = |name: &str| commands.iter().any(|c| c == name);
    assert!(has("home") && has("spawn"));
    assert!(!has("warp") && !has("back") && !has("tpa") && !has("tpaccept"));
    let why = TestServer::new().plugin(essentials(json!({ "countdown": 61 }))).try_start().err().expect("it must not start");
    assert!(why.contains("countdown"), "{why}");
}

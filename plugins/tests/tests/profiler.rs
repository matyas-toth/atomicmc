//! The `profiler` plugin on the real server.

use atomic_test::{Plugin, Server, TestServer};
use serde_json::json;

const HERE: &str = "survival/main";

fn profiler() -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/../profiler"))
}

#[test]
fn it_tells_where_the_time_goes() {
    let server = TestServer::new().instance(HERE).plugin(profiler()).start();
    let alice = server.join("Alice");
    alice.command("tps");
    assert!(!alice.heard("TPS from"), "not without the permission");
    server.console("rank grant Alice admin");

    for _ in 0..3 {
        assert!(server.run(HERE, "execute at @p run summon cow ~3 ~ ~3"));
    }
    server.tick(100);
    alice.command("tps");
    alice.expect("TPS from last 1m, 5m, 15m: ");
    alice.command("mspt");
    alice.expect("Server tick times");

    alice.command("profiler");
    // When counting the entities takes long, it goes on in the next ticks.
    server.tick(80);
    let lines: Vec<String> = alice.messages().into_iter().map(|m| m.text).collect();
    let has = |text: &str| assert!(lines.iter().any(|l| l.contains(text)), "no {text} in {lines:#?}");
    has("Profile of the last 5 s");
    has("ms per tick");
    has("% Mobs");
    has("Slowest tick, ");
    has("3 ");
    has("Entities: ");

    alice.command("profiler 2");
    alice.expect("Profile of the last 2 s");
}

#[test]
fn it_works_right_away() {
    let server = TestServer::new().instance(HERE).plugin(profiler()).start();
    let alice = server.join("Alice");
    server.console("rank grant Alice admin");
    alice.command("tps");
    alice.expect("20.0, 20.0, 20.0");
    alice.command("mspt");
    alice.command("profiler");
}

#[test]
fn a_crowd_of_entities_does_not_crash_it() {
    let server = TestServer::new().instance(HERE).plugin(profiler()).start();
    let alice = server.join("Alice");
    server.console("rank grant Alice admin");
    assert!(server.run(HERE, "execute at Alice run summon armor_stand ~ ~ ~ {Marker:1b,NoGravity:1b}"));
    // Each of them brings another one.
    for _ in 0..13 {
        assert!(
            server.run(HERE, "execute at @e[type=armor_stand] run summon armor_stand ~ ~ ~ {Marker:1b,NoGravity:1b}")
        );
    }
    server.tick(5);
    alice.messages();
    alice.command("profiler 5");
    server.tick(80);
    let lines: Vec<String> = alice.messages().into_iter().map(|m| m.text).collect();
    let all =
        lines.iter().find_map(|l| l.strip_prefix("Entities: ")).unwrap_or_else(|| panic!("it counts them: {lines:#?}"));
    let all: u32 = all.split(',').next().unwrap().parse().unwrap();
    assert!(all > 8000, "{all}");
}

#[test]
fn tnt_has_a_line_of_its_own() {
    let server = TestServer::new().instance(HERE).plugin(profiler()).start();
    let alice = server.join("Alice");
    server.console("rank grant Alice admin");
    alice.command("gamemode creative");
    assert!(server.run(HERE, "execute at Alice run fill ~20 ~ ~-2 ~24 ~4 ~2 tnt"));
    assert!(server.run(HERE, "execute at Alice run setblock ~19 ~ ~ redstone_block"));
    server.tick(120);
    alice.messages();
    alice.command("profiler 5");
    let lines: Vec<String> = alice.messages().into_iter().map(|m| m.text).collect();
    assert!(lines.iter().any(|l| l.contains("% TNT")), "{lines:#?}");
}

/// Of Alice on a server in offline mode.
fn bars(server: &Server) -> usize {
    let there = |bar: &&&str| {
        server.run(HERE, &format!("bossbar get profiler:{bar}/10920508-d5d8-3eed-93d2-92f193afe7d7 players"))
    };
    ["cpu", "ram", "network"].iter().filter(there).count()
}

#[test]
fn it_tells_what_the_server_uses() {
    let server = TestServer::new().instance(HERE).plugin(profiler()).start();
    let alice = server.join("Alice");
    server.console("rank grant Alice admin");
    // Ticks of tests take no time, but this is measured by the clock.
    server.tick(20);
    std::thread::sleep(std::time::Duration::from_millis(100));
    server.tick(20);
    alice.messages();
    alice.command("profiler");
    let lines: Vec<String> = alice.messages().into_iter().map(|m| m.text).collect();
    for name in ["CPU: ", "RAM: "] {
        let line = lines.iter().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no {name} in {lines:#?}"));
        assert!(line.contains("server ") && line.contains("whole system ") && line.matches('%').count() == 2, "{line}");
    }
    assert!(lines.iter().any(|l| l.starts_with("Network: sent ") && l.contains("received ")), "{lines:#?}");
}

#[test]
fn the_bars_are_toggled_and_remembered() {
    let server = TestServer::new().instance(HERE).plugin(profiler().config(json!({ "interval": 5 }))).start();
    let alice = server.join("Alice");
    alice.command("usagebar");
    server.tick(2);
    assert_eq!(bars(&server), 0, "not without the permission");

    server.console("rank grant Alice admin");
    alice.command("usagebar");
    alice.expect("for Alice");
    server.tick(12);
    assert_eq!(bars(&server), 3);

    alice.leave();
    // Who leaves is only gone once the connection is closed, which ticks do not wait for.
    server.wait_until("the bars are gone", || bars(&server) == 0);
    server.restart();
    let alice = server.join("Alice");
    server.tick(3);
    assert_eq!(bars(&server), 3, "they come back");
    alice.command("usagebar");
    server.tick(2);
    assert_eq!(bars(&server), 0, "and go away");
}

#[test]
fn settings_that_make_no_sense_are_refused() {
    for (name, config) in [("interval", json!({ "interval": 0 })), ("bandwidth", json!({ "bandwidth": 0 }))] {
        let why = TestServer::new().plugin(profiler().config(config)).try_start().err().expect("it must not start");
        assert!(why.contains(name), "{why}");
    }
}

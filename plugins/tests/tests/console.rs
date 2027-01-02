//! Commands of plugins in the console of the server.

use atomic_test::{Click, Plugin, Server, TestServer};
use serde_json::json;

const HERE: &str = "survival/main";

fn plugin(name: &str) -> Plugin {
    Plugin::build(format!("{}/../{name}", env!("CARGO_MANIFEST_DIR")))
}

fn probe() -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/probe"))
}

/// Type a line, and look for something in the answer.
#[track_caller]
fn answers(server: &Server, line: &str, expected: &str) {
    let said = server.console(line);
    assert!(said.iter().any(|l| l.contains(expected)), "{line}: {said:#?} instead of {expected:?}");
}

#[test]
fn the_console_runs_what_plugins_offer_to_it() {
    let server = TestServer::new().instance("lobby/main").instance(HERE).plugin(probe()).start();
    // Nobody is online, so the Instance wakes up for this.
    let said = server.console("probe who --instance survival/main");
    assert_eq!(said[0], "Console true true");
    assert!(said[1].contains("Only somebody in the game can do this"), "{said:#?}");
    assert_eq!(said[2..], ["Somebody died"]);
    // It stays awake until the plugin is done.
    server.ask(json!({ "do": "trace" })).unwrap();
    server.tick(60);
    let trace = server.ask(json!({ "do": "trace" })).unwrap().to_string();
    assert!(trace.contains("operation"), "{trace}");

    answers(&server, "/pb who --instance survival/main", "Console true true");
    answers(&server, "probe who", "Say which Instance, such as `probe who --instance lobby/main`");
    answers(&server, "probe who --instance nowhere/main", "There is no Instance nowhere/main");
    answers(&server, "probe who Nobody --instance survival/main", "Nobody is not online");
    answers(&server, "probe ticks --instance survival/main", "This command only works in the game");
    answers(&server, "probe nonsense --instance survival/main", "Expected ");
    answers(&server, "nonsense --instance survival/main", "Unknown console command: nonsense");
    answers(&server, "nonsense", "Unknown console command: nonsense");
    // Of the server, and only for players.
    answers(&server, "instance lobby --instance survival/main", "Unknown console command");

    let alice = server.join("Alice");
    alice.command("probe who");
    alice.expect("Alice false false");
    answers(&server, &format!("probe who Alice --instance {}", alice.instance()), "Alice false false");
}

#[test]
fn the_plugins_that_come_with_the_server_answer() {
    let server = ["economy", "pregen", "profiler", "tpsbar"]
        .iter()
        .fold(TestServer::new().instance(HERE), |server, name| server.plugin(plugin(name)))
        .start();
    // A server with one Instance need not name it.
    answers(&server, "tps", "TPS from last 1m, 5m, 15m: ");
    answers(&server, "mspt", "Server tick times");
    answers(&server, "balance", "Say whose money");
    answers(&server, "tpsbar", "Say for whom");
    answers(&server, "pregen selection", "survival: ");
    answers(&server, "pregen center", "Only somebody in the game can do this");
    answers(&server, "pregen world survival/the_nether", "survival/the_nether: ");

    let alice = server.join("Alice");
    answers(&server, "eco set Alice 70", "Alice has ");
    answers(&server, "balance Alice", "70");
    answers(&server, "pay Alice 5", "This command only works in the game");
    answers(&server, "tpsbar Alice", "Tpsbar toggled on for Alice");
    answers(&server, "usagebar Alice", "Usage bars toggled on for Alice");
    // The player did not ask for any of it.
    assert!(!alice.heard("Alice has "));
}

#[test]
fn an_npc_does_it_as_the_console() {
    let server = TestServer::new().instance(HERE).plugin(plugin("economy")).start();
    let alice = server.join("Alice");
    answers(&server, "eco set Alice 70", "Alice has $70");
    answers(&server, "npc create banker", "banker");
    answers(&server, "npc action add right console eco give {NAME} 5 --id banker", "eco give");
    server.tick(6);
    let banker = alice.figures().into_iter().next().expect("it stands at the spawn");
    alice.click_figure(&banker, Click::Right);
    server.tick(2);
    answers(&server, "balance Alice", "Alice has $75");
}

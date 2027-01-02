//! `plugins/antibot`: who is checked, who is refused, and what it takes to get through the check.

use atomic_test::{Player, Plugin, Server, TestServer};
use serde_json::{Value, json};
use std::path::Path;

fn network(config: Value) -> Server {
    TestServer::new()
        .instance("lobby/main")
        .instance("check/main")
        .gameplay("check/main", json!({ "feature_player_visibility": false, "always_spawn_on_join": true, "level_type": "empty" }))
        .plugin(Plugin::build(Path::new(env!("CARGO_MANIFEST_DIR")).join("../antibot")).config(config))
        .start()
}

/// All tests come from this machine, so neighbors and blocks count for everybody.
fn place(server: &Server, player: &Player) -> String {
    server.settle();
    player.instance()
}

/// Fall as the game does, and land on whatever is there.
fn fall(server: &Server, player: &Player) {
    let from = player.state().position;
    let floor = ["stone", "smooth_stone", "smooth_stone_slab", "white_carpet", "soul_sand", "enchanting_table", "daylight_detector"];
    let heights = [0.0, 1.0, 0.5, 0.0625, 0.875, 0.75, 0.375];
    let pos = atomic_test::BlockPos::new(from.x.floor() as i32, 100, from.z.floor() as i32);
    let block = server.block("check/main", pos);
    let onto = 100.0 + heights[floor.iter().position(|f| block.is(f)).unwrap_or_else(|| panic!("{block:?} is no floor"))];
    let (mut y, mut speed) = (from.y, 0.0);
    while y > onto {
        y = f64::max(y + speed, onto);
        speed = (speed - 0.08) * f64::from(0.98_f32);
        player.move_to(from.x, y, from.z);
        server.tick(1);
    }
    server.tick(2);
}

fn looks(item: &atomic_test::Item) -> String {
    item.components.get("minecraft:item_model").map_or(item.id.clone(), |m| m.trim_matches('"').to_string())
}

/// The slots of the right item, and of the one that only is what the sample is.
fn slots(player: &Player) -> (u16, u16) {
    let menu = player.state().menu.expect("there are items to choose from");
    let sample = menu.slots[4].clone().expect("there is a sample");
    let find = |same: &dyn Fn(&atomic_test::Item) -> bool| (18..36).find(|i| menu.slots[*i].as_ref().is_some_and(same)).expect("it is there") as u16;
    (find(&|i| looks(i) == looks(&sample)), find(&|i| i.id == sample.id))
}

fn find_twice(server: &Server, player: &Player) {
    for _ in 0..2 {
        server.tick(10);
        player.click(slots(player).0);
        server.tick(2);
    }
}

#[test]
fn players_only_fall_and_bots_have_more_to_do() {
    let server = network(json!({}));
    let alice = server.join("Alice");
    assert_eq!(place(&server, &alice), "check/main");
    fall(&server, &alice);
    assert_eq!(place(&server, &alice), "lobby/main");
    let bot = server.try_join_bare("Robby").unwrap();
    assert_eq!(place(&server, &bot), "check/main");
    bot.command("instance lobby");
    assert_eq!(place(&server, &bot), "check/main");
    // It neither falls nor does anything else.
    server.tick(20 * 41);
    bot.expect("You took too long");
    let why = server.try_join_bare("Robby").err().expect("it has to wait");
    assert!(why.contains("You did not pass the check. Try again in"), "{why}");
    // Somebody else with the same address waits as well. Real servers have more than one.
    assert!(server.try_join("Bob").is_err());
}

#[test]
fn who_falls_and_finds_the_item_goes_on_and_is_known() {
    let server = network(json!({ "suspicious": 0 }));
    let alice = server.join("Alice");
    assert_eq!(place(&server, &alice), "check/main");
    fall(&server, &alice);
    // Escape does not help.
    alice.close_menu();
    server.tick(5);
    find_twice(&server, &alice);
    assert_eq!(place(&server, &alice), "lobby/main");
    alice.leave();
    server.restart();
    let alice = server.join("Alice");
    assert_eq!(place(&server, &alice), "lobby/main");
    let bob = server.join("Bob");
    assert_eq!(place(&server, &bob), "check/main");
}

#[test]
fn a_wrong_fall_and_wrong_items_are_mistakes() {
    let server = network(json!({ "suspicious": 0, "mistakes": 2, "block_seconds": 1 }));
    let eve = server.join("Eve");
    let from = eve.state().position;
    // As fast as a stone, but not as the game falls.
    eve.move_to(from.x, from.y - 1.0, from.z);
    server.tick(2);
    let again = eve.state().position;
    assert!(again.y > 110.0, "she begins anew: {again:?}");
    fall(&server, &eve);
    server.tick(10);
    eve.click(slots(&eve).1);
    server.tick(2);
    eve.expect("You did not pass the check");

    std::thread::sleep(std::time::Duration::from_secs(1));
    let eve = server.join("Eve");
    // Right through the floor.
    let from = eve.state().position;
    let (mut y, mut speed) = (from.y, 0.0);
    while y > 99.0 && eve.state().position.y > 99.0 && !eve.heard("You did not pass") {
        y += speed;
        speed = (speed - 0.08) * f64::from(0.98_f32);
        eve.move_to(from.x, y, from.z);
        server.tick(1);
    }
    server.tick(2);
    assert!(eve.state().menu.is_none(), "she did not land");
}

#[test]
fn many_at_once_are_an_attack() {
    let server = network(json!({ "attack_joins": 5, "block_seconds": 0, "check_all": false }));
    let admin = server.join("Admin");
    server.console("rank grant Admin admin");
    for name in ["Ann", "Ben", "Cleo"] {
        assert_eq!(place(&server, &server.join(name)), "lobby/main");
    }
    // The fifth within ten seconds.
    let dan = server.join("Dan");
    assert_eq!(place(&server, &dan), "check/main");
    let why = server.try_join_bare("Robby").err().expect("it looks like a bot");
    assert!(why.contains("under attack"), "{why}");
    server.tick(25);
    admin.expect("An attack of bots begins");
    admin.command("antibot status");
    admin.expect("There is an attack");
    admin.command("antibot off");
    assert_eq!(place(&server, &server.join("Fay")), "lobby/main");
}

#[test]
fn a_network_without_the_service_does_not_start() {
    let bad = TestServer::new()
        .instance("lobby/main")
        .plugin(Plugin::build(Path::new(env!("CARGO_MANIFEST_DIR")).join("../antibot")))
        .try_start();
    let why = bad.err().expect("there is no check");
    assert!(why.contains("There is no Service \"check\""), "{why}");
}

#[test]
fn the_console_switches_it() {
    let server = network(json!({}));
    // Nobody is online, and each line may find the Instance asleep.
    for (line, expected) in [
        ("status", "Logins: 0 known, 0 new"),
        ("on", "Every new player is checked now"),
        ("status", "somebody switched it on"),
        ("auto", "when there is an attack"),
    ] {
        let said = server.console(&format!("antibot {line} --instance lobby/main"));
        assert!(said.iter().any(|l| l.contains(expected)), "{line}: {said:#?}");
        server.tick(300);
    }
}

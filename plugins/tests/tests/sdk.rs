//! Every part of the SDK, tried by the plugin in `probe` on the real server.

use atomic_test::{BlockPos, Click, Dimension, Player, Plugin, Server, TestServer, World};
use serde_json::json;

fn probe() -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/probe"))
}

fn network() -> TestServer {
    TestServer::new().instance("lobby/main").instance("survival/main").instance("survival/two")
}

/// Run a command, and get all lines it is answered with.
#[track_caller]
fn said(p: &Player, line: &str) -> Vec<String> {
    p.messages();
    p.command(line);
    p.messages().into_iter().map(|m| m.text).collect()
}

#[track_caller]
fn answers(p: &Player, line: &str, expected: &str) {
    let said = said(p, line);
    assert!(said.iter().any(|l| l.contains(expected)), "{line}: {said:#?} instead of {expected:?}");
}

fn log(p: &Player) -> String {
    said(p, "probe log").join("\n")
}

fn go(server: &Server, p: &Player, to: &str) {
    p.command(&format!("instance {to}"));
    server.settle();
    assert_eq!(p.instance(), to);
}

#[test]
fn worlds_are_made_told_apart_and_taken_away() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    answers(&alice, "probe worlds", "survival flat 0 -60 0 1");
    alice.command("probe make arena empty");
    server.settle();
    let arena = World::named("arena").unwrap();
    assert_eq!((alice.state().position.world, alice.state().position.block()), (arena, BlockPos::new(0, 64, 0)));
    answers(&alice, "probe worlds", "arena empty 0 64 0 1");
    answers(&alice, "probe mark", "arena Overworld false");
    assert!(server.block_in("lobby/main", arena, BlockPos::new(0, 63, 0)).is("gold_block"));

    // The probe hears where something happens.
    alice.command("probe make copy arena");
    server.settle();
    let copy = World::named("copy").unwrap();
    assert_eq!(alice.state().position.world, copy);
    assert!(server.block_in("lobby/main", copy, BlockPos::new(0, 63, 0)).is("gold_block"));
    answers(&alice, "probe reset copy", "ok");
    assert!(alice.state().position.world.is_first());
    assert!(server.block_in("lobby/main", copy, BlockPos::new(0, 63, 0)).is("stone"));
    answers(&alice, "probe unmake copy", "ok");
    answers(&alice, "probe unmake copy", "Gone");
    answers(&alice, "probe unmake survival", "Invalid");
    answers(&alice, "probe make Arena empty", "cannot be the name of a World");
    alice.messages();
    alice.command("probe make arena empty");
    server.settle();
    assert!(alice.messages().iter().any(|m| m.text.contains("There is a World arena already")));
    alice.command("probe make other nothing.schem");
    server.settle();
    assert!(alice.messages().iter().any(|m| m.text.contains("There is no nothing.schem")));
    // Another Instance has none of it.
    go(&server, &alice, "survival/main");
    assert_eq!(said(&alice, "probe worlds").len(), 1);
}

#[test]
fn commands_are_parsed_checked_and_completed() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    answers(&alice, "probe args 3 HARD 1d12h oak_log[axis=x] diamond", "3 hard 129600s minecraft:oak_log[axis=x] minecraft:diamond None None");
    answers(&alice, "pb args 3 easy 5m stone stone alice 0.5", r#"3 easy 300s minecraft:stone minecraft:stone Some("Alice") Some(0.5)"#);
    answers(&alice, "probe args 9 easy", "Expected a number from 1 to 5, not 9");
    answers(&alice, "probe args 1 easy 5m stone stone nobody", "nobody is not here");
    answers(&alice, "probe args 1", "Usage: /probe args 1 <mode> <time> <block> <item> [<who>] [<x>]");
    answers(&alice, "probe at 0 -61 0", r#"0 -61 0 None ok Block("minecraft:grass_block[snowy=false]")"#);
    answers(&alice, "probe at ~ ~-1 ~ the_nether", "Some(TheNether)");
    answers(&alice, "probe fail", "this failed on purpose");
    answers(&alice, "help probe args", "/probe args <n> <mode>");
    assert_eq!(alice.suggest("/probe args 1 "), ["easy", "hard"]);
    assert_eq!(alice.suggest("/probe args 1 h"), ["hard"]);
    assert_eq!(alice.suggest("/probe args 1 easy 5m stone stone A"), ["Alice"]);
    assert!(alice.suggest("/probe s").contains(&"send".into()));

    // What the plugin proposes itself, and what only some may see.
    assert_eq!(alice.suggest("/warp "), ["mine", "farm"]);
    assert_eq!(alice.suggest("/warp f"), ["farm"]);
    answers(&alice, "warp vault", "There is no warp named vault");
    answers(&alice, "probe secret", "Expected ");
    assert!(!alice.suggest("/probe se").contains(&"secret".into()));
    server.console("perm user allow Alice probe.secret");
    assert_eq!(alice.suggest("/warp v"), ["vault"]);
    answers(&alice, "probe secret", "you found it");
    alice.command("warp vault");
    server.tick(2);
    assert_eq!(alice.state().position.x, 9.5);
    server.console("perm user unset Alice probe.secret");
    answers(&alice, "probe secret", "Expected ");
}

#[test]
fn events_come_before_and_after() {
    let server = network().plugin(probe()).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    server.tick(2);
    assert!(log(&alice).contains(r#"PlayerJoin { player: Player { id"#));

    bob.messages();
    alice.chat("secret");
    alice.expect("Do not say that");
    alice.chat("a duck");
    alice.command("me waves");
    alice.expect("No /me here");
    let heard: Vec<_> = bob.messages().into_iter().map(|m| m.text).collect();
    assert_eq!(heard, ["Alice: a ****"]);
    // A plugin that shows it itself. It is heard of afterwards like any other.
    alice.chat("own words");
    let heard: Vec<_> = bob.messages().into_iter().map(|m| m.text).collect();
    assert_eq!(heard, ["* words *"]);
    // Clients never get text they cannot read, whatever a plugin says.
    alice.messages();
    alice.chat("odd");
    server.tick(2);
    let heard: Vec<_> = alice.messages().into_iter().filter(|m| m.text == "odd text with links").map(|m| m.kind).collect();
    assert_eq!(heard.len(), 4, "{heard:?}");
    assert_eq!(alice.state().sidebar.unwrap().title, "odd text with links");
    bob.expect("Alice: odd");

    let ground = alice.state().position.block().offset(0, -1, 0);
    alice.break_block(ground);
    assert!(server.block("lobby/main", ground).is_air());
    for item in ["stone", "tnt", "lava_bucket", "water_bucket"] {
        assert!(server.run("lobby/main", &format!("item replace entity Alice weapon.mainhand with {item}")));
        alice.use_block(ground.offset(2, 0, 0));
        alice.use_item();
        let placed = server.block("lobby/main", ground.offset(2, 1, 0));
        match item {
            "stone" => assert!(placed.is("stone")),
            _ => assert!(!placed.is("tnt") && !placed.is("lava"), "{placed}"),
        }
        assert!(server.run("lobby/main", &format!("setblock {} air", ground.offset(2, 1, 0))) || !placed.is("stone"));
    }
    assert!(server.run("lobby/main", "item replace entity Alice weapon.mainhand with snowball 2"));
    alice.drop_item();
    alice.use_item();
    server.tick(2);
    let log = log(&alice);
    for part in [
        "BlockBreak {", "block: Block(\"minecraft:grass_block", "BlockPlace {", "Block(\"minecraft:stone\")", "ItemDrop {", "ItemUse {",
        "minecraft:snowball", "message: \"a ****\"", "message: \"own words\", hidden: true",
    ] {
        assert!(log.contains(part), "{part} is missing in {log}");
    }
    assert!(!log.contains("minecraft:tnt\")") && !log.contains("secret\""), "{log}");
}

#[track_caller]
fn set(server: &Server, x: i32, z: i32, block: &str) {
    assert!(server.run("lobby/main", &format!("setblock {x} -60 {z} {block}")), "{block}");
}

fn at(server: &Server, x: i32, z: i32) -> String {
    server.block("lobby/main", BlockPos::new(x, -60, z)).name().into()
}

#[test]
fn players_can_be_kept_out() {
    let server = network().plugin(probe().config(json!({ "border": 14 }))).start();
    let alice = server.join("Alice");
    assert!(server.run("lobby/main", "tp Alice 11.5 -60 0.5"));
    server.tick(2);
    log(&alice);
    alice.move_to(11.7, -60.0, 0.5);
    server.tick(2);
    assert!(!log(&alice).contains("PlayerMove"), "within a block");
    alice.move_to(12.5, -60.0, 0.5);
    alice.move_to(13.5, -60.0, 0.5);
    alice.move_to(14.5, -60.0, 0.5);
    alice.expect("No way through");
    assert_eq!(alice.state().position.x, 13.5);
    server.tick(2);
    alice.move_to(12.5, -60.0, 0.5);
    assert_eq!(alice.state().position.x, 12.5);
    server.tick(2);
    let log = log(&alice);
    assert_eq!(log.matches("PlayerMove {").count(), 3, "{log}");
    assert!(log.contains("from: BlockPos { x: 12, y: -60, z: 0 }, to: BlockPos { x: 13, y: -60, z: 0 }"), "{log}");
}

#[test]
fn pistons_liquids_and_fire_can_be_stopped() {
    let server = network().plugin(probe().config(json!({ "border": 14 }))).start();
    let alice = server.join("Alice");
    assert!(server.run("lobby/main", "gamerule doFireTick true"));
    server.run("lobby/main", "difficulty hard");
    // Nights and fires are long, and the dead light nothing.
    assert!(server.run("lobby/main", "gamemode creative Alice"));

    // Two sticky pistons: one pushes and pulls, the other may not.
    for x in [6, 12] {
        set(&server, x, 4, "sticky_piston[facing=east]");
        set(&server, x + 1, 4, "stone");
        set(&server, x - 1, 4, "redstone_block");
    }
    server.tick(8);
    assert_eq!([at(&server, 7, 4), at(&server, 8, 4)], ["minecraft:piston_head", "minecraft:stone"]);
    assert_eq!([at(&server, 13, 4), at(&server, 14, 4)], ["minecraft:stone", "minecraft:air"]);
    set(&server, 5, 4, "air");
    server.tick(8);
    assert_eq!([at(&server, 7, 4), at(&server, 8, 4)], ["minecraft:stone", "minecraft:air"]);
    let heard = log(&alice);
    let place = |x: i32| format!("BlockPos {{ x: {x}, y: -60, z: 4 }}");
    let moves = |on: bool, a, b| format!("extends: {on}, blocks: [{}], to: [{}], breaks: []", place(a), place(b));
    for part in [moves(true, 7, 8), moves(false, 8, 7), moves(true, 13, 14)] {
        assert!(heard.contains(&part), "{part} is missing in {heard}");
    }

    set(&server, 12, -4, "water");
    server.tick(60);
    assert_eq!([at(&server, 13, -4), at(&server, 14, -4)], ["minecraft:water", "minecraft:air"]);
    assert_eq!(at(&server, 9, -4), "minecraft:water");
    let heard = log(&alice);
    assert!(heard.contains("LiquidFlow {") && heard.contains("liquid: Block(\"minecraft:water[level=1]\")"), "{heard}");

    // Wool burns where it may.
    for x in [5, 15] {
        assert!(server.run("lobby/main", &format!("fill {x} -60 8 {} -58 10 white_wool", x + 2)));
        assert!(server.run("lobby/main", &format!("fill {x} -57 8 {} -57 10 fire", x + 2)));
    }
    server.tick(1500);
    let wool = |x: i32| (0..27).filter(|i| server.block("lobby/main", BlockPos::new(x + i % 3, -60 + i / 9, 8 + i / 3 % 3)).is("white_wool")).count();
    assert_eq!(wool(15), 27);
    assert!(wool(5) < 27);
    let heard = log(&alice);
    for part in ["burns: true, cause: Fire", "burns: false, cause: Fire", "ok"] {
        assert!(heard.contains(part), "{part} is missing in {heard}");
    }

    // Lightning, a dispenser and a player light nothing behind the border.
    for (x, lit) in [(2, true), (16, false)] {
        assert!(server.run("lobby/main", &format!("tp Alice {x} -60 -10")));
        assert!(server.run("lobby/main", "item replace entity Alice weapon.mainhand with flint_and_steel"));
        server.tick(2);
        alice.use_block(BlockPos::new(x + 1, -61, -10));
        assert_eq!(at(&server, x + 1, -10) == "minecraft:fire", lit);
        set(&server, x, -14, "dispenser[facing=west]{Items:[{Slot:0b,id:\"minecraft:flint_and_steel\",count:1}]}");
        set(&server, x + 1, -14, "redstone_block");
        server.tick(6);
        assert_eq!(at(&server, x - 1, -14) == "minecraft:fire", lit);
        assert!(server.run("lobby/main", &format!("summon lightning_bolt {x} -60 -20")));
        server.tick(2);
        assert_eq!(at(&server, x, -20) == "minecraft:fire", lit);
    }
    let heard = log(&alice);
    for part in ["cause: Player, from: None, player: Some(", "cause: Dispenser", "cause: Lightning", "error Unavailable"] {
        assert!(heard.contains(part), "{part} is missing in {heard}");
    }
}

/// What the guard heard since it was last asked, `before` first.
#[track_caller]
fn teleports(server: &Server, p: &Player) -> Vec<String> {
    server.tick(2);
    said(p, "guard")
}

#[test]
fn teleports_can_be_stopped() {
    let guard = probe().named("guard").on("lobby/main").config(json!({ "guard": 14.0 }));
    let server = network().plugin(probe()).plugin(guard).start();
    let alice = server.join("Alice");
    let bob = server.join("Bob");
    let run = |line: &str| assert!(server.run("lobby/main", line), "{line}");
    let x = || alice.state().position.x;
    run("gamemode creative Alice");
    alice.messages();

    // Commands, for one or several, and to other dimensions.
    run("tp Alice 2.5 -60 0.5");
    assert_eq!(x(), 2.5);
    run("tp Alice 20.5 -60 0.5");
    alice.expect("No way in");
    assert_eq!(x(), 2.5);
    run("execute in the_nether run tp Alice 20.5 100 0.5");
    assert_eq!((x(), alice.state().position.dimension), (2.5, Dimension::Overworld));
    let heard = teleports(&server, &alice);
    let ends = |line: &str, end: &str| assert!(heard.iter().any(|l| l.starts_with(line)), "{line}{end}: {heard:#?}");
    ends("before Command 2.5 to 20.5, error Unavailable", "");
    ends("after Command", " to 2.5");
    assert!(!heard.iter().any(|l| l.starts_with("after") && l.ends_with("to 20.5")), "{heard:#?}");

    // Ender pearls fall at her feet, chorus fruit goes up to eight blocks. Walking is no teleport.
    for (steps, may) in [(vec![0.5], true), (vec![13.0, 20.0, 27.0], false)] {
        for (item, cause, takes) in [("ender_pearl", "EnderPearl", 10), ("chorus_fruit", "ChorusFruit", 40)] {
            run("tp Alice 6.5 -60 0.5");
            steps.iter().for_each(|x| alice.move_to(*x, -60.0, 0.5));
            run("gamemode survival Alice");
            run(&format!("item replace entity Alice weapon.mainhand with {item}"));
            teleports(&server, &alice);
            let from = x();
            alice.use_item();
            server.tick(takes);
            let heard = teleports(&server, &alice);
            assert_eq!(heard.iter().filter(|l| l.starts_with(&format!("before {cause} {from} to "))).count(), 1, "{heard:#?}");
            assert_eq!(heard.iter().any(|l| l.starts_with(&format!("after {cause}"))), may, "{heard:#?}");
            assert_eq!(x() != from, may);
            assert_eq!(alice.state().count(item), 0);
            run("gamemode creative Alice");
        }
    }

    // Plugins, NPCs and spectators.
    for to in [13.0, 20.5] {
        bob.move_to(to, -60.0, 0.5);
    }
    run("tp Alice 2.5 -60 0.5");
    teleports(&server, &alice);
    answers(&alice, "probe leap 3.5", "ok ()");
    answers(&alice, "probe leap 20.5", "error Forbidden: A plugin does not allow this teleport");
    alice.command("probe to Bob");
    server.settle();
    alice.expect("to Err(Denied)");
    assert_eq!(x(), 3.5);
    run("gamemode spectator Alice");
    run("spectate Bob Alice");
    run("gamemode creative Alice");
    assert_eq!(x(), 3.5);
    for to in ["4.5", "20.5"] {
        server.console("npc create guide --instance lobby/main");
        server.console(&format!("npc action add any teleport {to} -60 0.5 --id guide --instance lobby/main"));
        server.tick(6);
        let one = alice.figures().into_iter().find(|f| f.name.as_deref() == Some("guide")).unwrap();
        alice.click_figure(&one, Click::Right);
        server.tick(2);
        server.console("npc remove guide --instance lobby/main");
        assert_eq!(x(), 4.5);
        // Clients send one click in several packets, so the server takes what comes at once for one.
        std::thread::sleep(std::time::Duration::from_millis(130));
    }
    let heard = teleports(&server, &alice);
    for part in [
        "after Plugin 2.5 to 3.5", "before Plugin 3.5 to 20.5", "before Spectate 3.5 to 20.5", "after Action 3.5 to 4.5", "before Action 4.5 to 20.5",
    ] {
        assert!(heard.iter().any(|l| l.starts_with(part)), "{part}: {heard:#?}");
    }
    assert!(!heard.iter().any(|l| l.starts_with("after") && l.contains("to 20.5")), "{heard:#?}");
}

#[test]
fn portals_can_be_stopped() {
    let guard = probe().named("guard").on("lobby/main").config(json!({ "guard": 14.0 }));
    let server = network().plugin(guard).start();
    let alice = server.join("Alice");
    let run = |line: &str| assert!(server.run("lobby/main", line), "{line}");
    let state = || (alice.state().position.x, alice.state().position.dimension);
    run("gamemode creative Alice");

    // The end is a hundred blocks out.
    run("tp Alice 2.5 -60 0.5");
    run("setblock 2 -60 0 end_portal");
    // Its terrain may have to be made first.
    server.wait_until("the end portal asks", || said(&alice, "guard").iter().any(|l| l.starts_with("before EndPortal 2.5 to 100.5")));
    assert_eq!(state(), (2.5, Dimension::Overworld));
    run("setblock 2 -60 0 air");

    for (exit, may) in [(20, false), (7, true)] {
        run("tp Alice 2.5 -60 5.5");
        server.tick(60);
        run(&format!("setblock 2 -60 0 end_gateway{{exit_portal:[I;{exit},-60,0],ExactTeleport:1b,Age:1000L}}"));
        teleports(&server, &alice);
        run("tp Alice 2.5 -60 0.5");
        server.tick(5);
        let heard = teleports(&server, &alice);
        assert!(heard.iter().any(|l| l.starts_with(&format!("before EndGateway 2.5 to {exit}.5"))), "{heard:#?}");
        assert_eq!(heard.iter().any(|l| l.starts_with("after EndGateway")), may, "{heard:#?}");
        assert_eq!(state().0, if may { 7.5 } else { 2.5 });
        run("setblock 2 -60 0 air");
    }

    // The one on the other side is made up to 16 blocks from -25.
    run("tp Alice -199.0 -60 5.5");
    run("fill -201 -61 8 -198 -57 8 obsidian");
    run("fill -200 -60 8 -199 -58 8 nether_portal");
    server.tick(12);
    run("tp Alice -199.0 -60 8.5");
    server.wait_until("she is in the nether", || state().1 == Dimension::TheNether);
    let heard = teleports(&server, &alice);
    assert!(heard.iter().any(|l| l.starts_with("after NetherPortal -199 to -")), "{heard:#?}");
}

#[test]
fn fights_and_deaths() {
    let half = probe().on("lobby/main").config(json!({ "damage": 0.5 }));
    let safe = probe().on("survival/main").config(json!({ "damage": 0.0 }));
    let server = network().plugin(half).plugin(safe).start();
    let alice = server.join("Alice");
    assert!(server.run("lobby/main", "summon cow ~3 ~ ~"));
    assert!(server.run("lobby/main", "damage Alice 6 minecraft:generic"));
    server.tick(2);
    assert_eq!(alice.state().health, 17.0);
    answers(&alice, "probe tried", "error Unavailable: The game cannot be changed while damage");
    let cow = server.entities("lobby/main").into_iter().find(|e| e.is("cow")).expect("the cow lives");
    assert!(server.run("lobby/main", "tp Alice @e[type=cow,limit=1]"));
    server.tick(1);
    alice.messages();
    alice.attack(&cow);
    alice.expect("Leave the cow alone");
    assert!(server.run("lobby/main", "damage @e[type=cow,limit=1] 100 minecraft:player_attack by Alice"));
    alice.command("probe die");
    server.tick(3);
    assert_eq!(alice.state().health, 0.0);
    alice.respawn();
    server.tick(2);
    let log = log(&alice);
    for part in ["PlayerDamage {", "amount: 3.0, cause: \"minecraft:generic\"", "EntityDeath {", "minecraft:cow", "killer: Some(Player", "PlayerDeath {", "PlayerRespawn {"] {
        assert!(log.contains(part), "{part} is missing in {log}");
    }
    go(&server, &alice, "survival/main");
    assert!(server.run("survival/main", "damage Alice 6 minecraft:generic") || alice.state().health == 20.0);
    assert_eq!(alice.state().health, 20.0);
}

#[test]
fn a_plugin_can_keep_somebody_alive() {
    let server = network().plugin(probe().config(json!({ "immortal": true }))).start();
    let alice = server.join("Alice");
    server.run("lobby/main", "gamemode survival Alice");
    server.run("lobby/main", "effect give Alice poison 60");
    log(&alice);
    alice.messages();
    assert!(server.run("lobby/main", "damage Alice 100 fall"));
    server.tick(1);
    alice.expect("saved from minecraft:fall");
    assert_eq!(alice.state().health, 1.0);
    let heard = log(&alice);
    assert!(heard.contains("PlayerDamage {") && !heard.contains("PlayerDeath"), "{heard}");
    answers(&alice, "probe refused", "Unavailable");
    assert!(server.run("lobby/main", "kill Alice"));
    alice.expect("saved from minecraft:generic_kill");

    answers(&alice, "probe restore", "ok ()");
    server.tick(60);
    let state = alice.state();
    assert_eq!((state.health, state.food), (20.0, 20), "the poison is gone, too");
}

#[test]
fn eating_shooting_and_a_whole_kit() {
    let hungry = json!({ "difficulty": "easy", "spawn_monsters": false });
    let server = network().gameplay("lobby/main", hungry).plugin(probe()).start();
    let alice = server.join("Alice");
    server.run("lobby/main", "gamemode survival Alice");
    server.run("lobby/main", "effect give Alice hunger 5 255");
    server.tick(100);
    server.run("lobby/main", "effect clear Alice");
    let hungry = alice.state().food;
    assert!(hungry < 20);
    for (item, left) in [("bread", 3), ("golden_apple", 2)] {
        assert!(server.run("lobby/main", &format!("item replace entity Alice weapon.mainhand with {item} 3")));
        alice.messages();
        log(&alice);
        alice.use_item();
        server.tick(34);
        assert_eq!(alice.state().count(item), left, "{item}");
        let heard = log(&alice);
        assert_eq!(heard.contains("ItemConsume {"), item != "bread", "{heard}");
    }
    assert!(alice.state().food > hungry);
    // Something else is in the hand when it comes to that.
    server.run("lobby/main", "effect give Alice hunger 5 255");
    server.tick(100);
    assert!(server.run("lobby/main", "item replace entity Alice weapon.mainhand with cookie 3"));
    alice.use_item();
    server.tick(34);
    assert_eq!((alice.state().count("diamond"), alice.state().count("cookie")), (1, 0));

    let arrows = || server.entities("lobby/main").iter().filter(|e| e.is("arrow")).count();
    server.run("lobby/main", "clear Alice");
    server.run("lobby/main", "item replace entity Alice weapon.mainhand with bow");
    server.run("lobby/main", "give Alice arrow 5");
    alice.look(0.0, -60.0);
    alice.use_item();
    server.tick(6);
    alice.messages();
    alice.release_item();
    alice.expect("Draw it further");
    assert_eq!((arrows(), alice.state().count("arrow")), (0, 5));
    alice.use_item();
    server.tick(22);
    alice.release_item();
    assert_eq!((arrows(), alice.state().count("arrow")), (1, 4));
    server.tick(1);
    let heard = log(&alice);
    assert!(heard.contains("ItemShoot {") && heard.contains("power: 1.0"), "{heard}");

    // Everything the player had is replaced at once.
    let lines = said(&alice, "probe kit");
    assert!(lines.iter().any(|l| l.contains("65 dirt do not fit into one slot")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("41 slots")) && lines.iter().any(|l| l.contains("There is no item nonsense")), "{lines:?}");
    assert!(lines.iter().any(|l| l == "Quick"), "{lines:?}");
    let state = alice.state();
    assert_eq!((state.level, state.experience), (7, 0.5));
    assert!(state.inventory[0].as_ref().unwrap().is("stone_sword") && state.inventory[1].is_none());
    assert_eq!((state.count("dirt"), state.inventory.iter().flatten().count()), (64, 2));

    // The bow does not work for two seconds, unless somebody is made as new.
    let shoots = || {
        let before = arrows();
        alice.use_item();
        server.tick(22);
        alice.release_item();
        arrows() > before
    };
    server.run("lobby/main", "item replace entity Alice weapon.mainhand with bow");
    server.run("lobby/main", "give Alice arrow 5");
    assert!(!shoots());
    server.tick(20);
    assert!(shoots());
    alice.command("probe kit");
    server.run("lobby/main", "item replace entity Alice weapon.mainhand with bow");
    server.run("lobby/main", "give Alice arrow 5");
    alice.command("probe restore");
    assert!(shoots());
}

#[test]
fn zones_notice_who_comes_and_goes() {
    let server = network().plugin(probe()).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    let to = |p: &Player, x: f64, y: f64| {
        assert!(server.run("lobby/main", &format!("tp {} {x} {y} 0.5", p.name)));
        server.tick(2);
    };
    let news = |p: &Player| p.messages().into_iter().filter(|m| m.text == "in" || m.text == "out").map(|m| m.text).collect::<Vec<_>>().join(" ");
    server.run("lobby/main", "gamemode creative @a");
    // They fall through before anybody watches.
    to(&bob, 3.5, -55.0);
    bob.move_to(3.5, -59.0, 0.5);
    server.tick(2);
    to(&alice, 3.5, -57.0);
    bob.move_to(1.5, -59.0, 0.5);
    alice.command("probe zone");
    server.tick(1);
    assert_eq!((news(&alice), news(&bob)), ("in".into(), String::new()), "who is there already comes in");
    to(&alice, 3.5, -55.0);
    assert_eq!(news(&alice), "out");

    // From above to below within one tick, and beside it.
    alice.move_to(3.5, -59.0, 0.5);
    server.tick(1);
    assert_eq!(news(&alice), "in out");
    server.tick(3);
    bob.move_to(0.5, -59.0, 0.5);
    server.tick(1);
    assert_eq!((news(&alice), news(&bob)), (String::new(), String::new()));
    // A teleport does not go through anything.
    to(&alice, 3.5, -55.0);
    to(&alice, 3.5, -59.0);
    assert_eq!(news(&alice), "");

    // Another Instance has none of it, and in the end nobody is watched any more.
    to(&alice, 3.5, -57.0);
    assert_eq!(news(&alice), "in");
    go(&server, &alice, "survival/main");
    assert_eq!(news(&alice), "");
    go(&server, &alice, "lobby/main");
    to(&alice, 0.5, -57.0);
    alice.messages();
    alice.command("probe nozone");
    to(&alice, 3.5, -57.0);
    assert_eq!(news(&alice), "");
}

#[test]
fn tasks_begin_at_once_and_after_a_crash() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    server.tick(3);
    answers(&alice, "probe woke", "Some(1)");
    // In the handler of an event that is denied, with nothing happening afterwards.
    assert!(server.run("lobby/main", "item replace entity Alice weapon.mainhand with stick"));
    alice.messages();
    alice.drop_item();
    alice.expect("at once");
    assert_eq!(alice.state().count("stick"), 1);

    alice.command("probe crash");
    server.tick(3);
    answers(&alice, "probe woke", "Some(2)");
}

#[test]
fn memory_is_shared_until_the_server_stops() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    answers(&alice, "probe memory", r#"memory 1 Some(1) ["m/count"] [("m/count", 1)] []"#);
    go(&server, &alice, "survival/main");
    answers(&alice, "probe memory", "memory 2 Some(2)");
    server.console("plugins reload");
    server.tick(2);
    answers(&alice, "probe memory", "memory 3 Some(3)");
    server.restart();
    let alice = server.join("Alice");
    answers(&alice, "probe memory", "memory 1 Some(1)");
}

#[test]
fn operators_do_not_hear_the_commands_of_plugins() {
    let server = TestServer::new().instance("survival/main").start();
    let alice = server.join("Alice");
    server.console("rank grant Alice admin");
    server.tick(2);
    alice.messages();
    assert!(server.run("survival/main", "bossbar add test:bar \"Test\""));
    assert!(server.run("survival/main", "time set 5"));
    assert!(server.run("survival/main", "execute as Alice run time set 6"));
    server.tick(2);
    let heard: Vec<String> = alice.messages().into_iter().map(|m| m.text).collect();
    assert!(!heard.iter().any(|m| m.contains("admin") || m.contains("Test")), "{heard:?}");
}

#[test]
fn players_items_blocks_and_vanilla_commands() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    answers(&alice, "probe items", "0 0 Alice false false true ");
    let items = said(&alice, "probe items");
    assert!(items.iter().any(|l| l.contains("error Invalid: There is no item nonsense")), "{items:?}");
    assert!(items.iter().any(|l| l.contains("error Invalid: The component lore of stone cannot be read")), "{items:?}");
    let state = alice.state();
    // Twice 20, without 17 the first time and 21 the second.
    assert_eq!((state.count("ender_pearl"), state.count("diamond_sword")), (2, 2));
    let sword = state.inventory.iter().flatten().find(|i| i.is("diamond_sword")).unwrap();
    assert!(sword.components["minecraft:enchantments"].contains("sharpness"), "{sword:?}");

    let built = said(&alice, "probe build");
    assert!(built[0].starts_with("18 true [Block(\"minecraft:oak_log[axis=x]\"), Block(\"minecraft:stone\")] true"), "{built:?}");
    assert!(built[1].contains("more than 32768 blocks") && built[2].contains("There is no block stoone"), "{built:?}");

    alice.messages();
    alice.command("probe show");
    let shown: Vec<_> = alice.messages().into_iter().map(|m| (m.kind, m.text)).collect();
    for (kind, text) in [("action_bar", "above"), ("title", "Big"), ("subtitle", "small")] {
        assert!(shown.contains(&(kind.into(), text.into())), "{shown:?}");
    }
    let sidebar = alice.state().sidebar.unwrap();
    assert_eq!((sidebar.title.as_str(), sidebar.lines), ("Side", vec!["one".to_string(), "2".into()]));
    alice.command("probe hide");
    assert!(alice.state().sidebar.is_none());

    answers(&alice, "probe life", "7 9 Creative default");
    answers(&alice, "probe vanilla time set 5000", "success: true, result: 5000");
    answers(&alice, "probe vanilla op Alice", "success: false");
    answers(&alice, "probe vanilla nonsense", "success: false");
    alice.command("probe nether");
    server.tick(3);
    assert_eq!(serde_json::to_value(alice.state().position.dimension).unwrap(), "the_nether");

    alice.command("probe kick");
    assert!(server.try_join("Alice").is_ok());
}

#[test]
fn menus_only_have_buttons() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    assert!(server.run("lobby/main", "give Alice apple 3"));
    alice.command("probe menu");
    alice.click(0);
    alice.shift_click(0);
    // The slot of the apples in the inventory below the menu.
    alice.click(9 + 27);
    alice.click(5);
    let state = alice.state();
    let menu = state.menu.clone().unwrap();
    assert_eq!((menu.title.as_str(), menu.slots.len()), ("Probe", 9));
    assert_eq!(menu.slots[1].as_ref().map(|i| (i.is("dirt"), i.count)), Some((true, 2)));
    assert_eq!((state.inventory[0].as_ref().map(|i| i.count), state.count("stone")), (Some(3), 0));
    alice.click(8);
    server.tick(1);
    assert!(alice.state().menu.is_none());
    let heard: Vec<_> = alice.messages().into_iter().map(|m| m.text).collect();
    for part in ["Left 1", "ShiftLeft 2", "closed"] {
        assert!(heard.iter().any(|h| h == part), "{heard:?}");
    }
    alice.command("probe menu");
    alice.close_menu();
    server.tick(1);
    alice.expect("closed");
}

#[test]
fn waiting_jobs_and_timers() {
    let server = network().plugin(probe()).start();
    let alice = server.join("Alice");
    alice.command("probe wait 15");
    server.tick(14);
    assert!(!alice.heard("waited"));
    server.tick(1);
    // It goes on at the beginning of the fifteenth tick, before the game itself.
    alice.expect("waited 14");
    let ticks = |p: &Player| said(p, "probe ticks")[0].trim_start_matches("ticks ").parse::<u32>().unwrap();
    let before = ticks(&alice);
    server.tick(100);
    assert_eq!(ticks(&alice), before + 10);

    // Long enough that even a busy machine is done with the ticks before.
    const JOB: u32 = 2000;
    alice.command(&format!("probe job {JOB}"));
    let begun = std::time::Instant::now();
    server.tick(20);
    assert!(begun.elapsed().as_millis() < JOB.into(), "the game does not wait for a job");
    server.settle();
    alice.expect(
        "job ok \"1 players in lobby/main; error Unavailable: A background job cannot touch the game. Do it with the result of the job; \
         error Unavailable: The plugin probe waits for this call itself\"",
    );
    alice.command("probe badjob");
    server.settle();
    alice.expect("job error Failed: the job failed on purpose");
    // Only so many at once.
    (0..9).for_each(|_| alice.command("probe job 200"));
    alice.expect("job error Busy");
    server.settle();
}

#[test]
fn storage_lasts_and_is_shared_within_its_scope() {
    let server = network().plugin(probe()).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    answers(&alice, "probe keys", r#"["a/1", "a/3"] [("a/1", 1), ("a/3", 4)]"#);
    answers(&alice, "probe count", "count 1");
    go(&server, &bob, "survival/two");
    answers(&bob, "probe count", "count 2");
    // The memory of a copy is its own.
    answers(&alice, "probe remember", "seen 1");
    answers(&alice, "probe remember", "seen 2");
    answers(&bob, "probe remember", "seen 1");
    server.restart();
    let alice = server.join("Alice");
    answers(&alice, "probe count", "count 3");
    answers(&alice, "probe stopped", "ok Some(true)");

    let local = |on: &str| probe().on(on);
    let server = network().plugin(local("lobby/main")).plugin(local("survival")).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    answers(&alice, "probe count", "count 1");
    go(&server, &alice, "survival/main");
    answers(&alice, "probe count", "count 1");
    go(&server, &bob, "survival/two");
    answers(&bob, "probe count", "count 2");
}

#[test]
fn a_plugin_reaches_as_far_as_it_is_installed() {
    let server = network().plugin(probe().on("lobby/main")).plugin(probe().on("survival")).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    // An Instance.
    let lines = said(&alice, "probe reach");
    assert!(lines.iter().all(|l| l.contains("error Forbidden")) && lines.len() == 2, "{lines:?}");
    answers(&alice, "probe send survival/main hi", "error Forbidden");
    // A Service.
    go(&server, &bob, "survival/main");
    let lines = said(&bob, "probe reach");
    assert!(lines[0].contains(r#"instances ok ["survival/main:1", "survival/two:0"]"#), "{lines:?}");
    assert!(lines[1].contains(r#"players ok ["Bob@survival/main"]"#), "{lines:?}");
    answers(&bob, "probe send lobby/main hi", "error Gone: No Instance lobby/main is within reach");
    answers(&bob, "probe send survival/two hi", "error Unavailable: survival/two is asleep");
    let carol = server.join("Carol");
    go(&server, &carol, "survival/two");
    bob.command("probe send survival/two hi there");
    server.settle();
    bob.expect("answer ok \"survival/two heard hi there\"");
    carol.expect("survival/main says hi there");
    assert!(!alice.heard("says"));
    drop(server);

    // The Network.
    let server = network().plugin(probe()).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    go(&server, &bob, "survival/two");
    let lines = said(&alice, "probe reach");
    assert!(lines[0].contains(r#"["lobby/main:1", "survival/main:0", "survival/two:1"]"#), "{lines:?}");
    assert!(lines[1].contains("Alice@lobby/main") && lines[1].contains("Bob@survival/two"), "{lines:?}");
    alice.command("probe send survival/two hello");
    server.settle();
    alice.expect("answer ok");
    bob.expect("lobby/main says hello");
}

#[test]
fn transfers_say_how_they_went() {
    let server = network()
        .plugin(probe().on("lobby/main").transfers(&["survival/main"]))
        .plugin(probe().on("survival"))
        .write("services/secret/service.toml", "routing = \"fixed\"\ninstance = \"main\"\nprivate = true\n")
        .write("services/secret/instances/main/instance.toml", "[gameplay]\nlevel_type = \"flat\"\n")
        .start();
    let alice = server.join("Alice");
    let tries = |to: &str, expected: &str| {
        alice.messages();
        alice.command(&format!("probe go {to}"));
        server.settle();
        alice.expect(&format!("transfer Err({expected})"));
    };
    tries("survival/two", "Forbidden");
    tries("secret", "Forbidden");
    tries("nowhere", "Forbidden");
    alice.command("probe go survival/main");
    server.settle();
    assert_eq!(alice.instance(), "survival/main");
    // The copy in the Instance the player left hears that it worked.
    let bob = server.join("Bob");
    answers(&bob, "probe went", "Ok(Moved { to: \\\"survival/main\\\" })");
    // A plugin of a Service reaches its own Instances without any configuration.
    alice.command("probe go survival/two");
    server.settle();
    assert_eq!(alice.instance(), "survival/two");
    tries("survival/two", "AlreadyThere");
    tries("lobby", "Forbidden");
    drop(server);

    let server = network()
        .plugin(probe())
        .write("services/secret/service.toml", "routing = \"fixed\"\ninstance = \"main\"\nprivate = true\n")
        .write("services/secret/instances/main/instance.toml", "[gameplay]\nlevel_type = \"flat\"\n")
        .start();
    let alice = server.join("Alice");
    let tries = |to: &str, expected: &str| {
        alice.messages();
        alice.command(&format!("probe go {to}"));
        server.settle();
        alice.expect(&format!("transfer Err({expected})"));
    };
    tries("secret", "Private");
    tries("nowhere", "Unknown");
    // Two at once.
    let bob = server.join("Bob");
    alice.command("probe twice survival/two survival/main");
    server.settle();
    assert_eq!(alice.instance(), "survival/two");
    answers(&bob, "probe went", "Err(Busy)");
}

#[test]
fn exports_know_who_calls() {
    let other = probe().named("other").on("survival/main").config(json!({ "extra_command": "extra" }));
    // Two plugins with the same command do not go together.
    let refused = network().plugin(probe()).plugin(other).try_start().err().unwrap();
    assert!(refused.contains("another plugin has the command"), "{refused}");
    let server = network().plugin(probe().on("survival")).start();
    let alice = server.join("Alice");
    go(&server, &alice, "survival/main");
    // A plugin that calls itself would wait for itself.
    answers(&alice, "probe echo hi", "error Unavailable: The plugin probe is off, or waits for this call itself");
    let lines = said(&alice, "probe nobody");
    assert!(lines[0].contains("error Gone: No plugin other reaches this Instance"), "{lines:?}");
    assert!(lines[1].contains("error Gone: The plugin probe exports no nothing"), "{lines:?}");
}

#[test]
fn a_plugin_that_crashes_does_not_take_the_server_along() {
    let server = network().plugin(probe().config(json!({ "crash_on": "stone" }))).start();
    let alice = server.join("Alice");
    answers(&alice, "probe remember", "seen 1");
    answers(&alice, "probe remember", "seen 2");
    server.trace();
    // It would go on for ever. How long the whole answer takes depends on the machine, the limit does not.
    answers(&alice, "probe spin", "The plugin probe crashed");
    let trace = server.trace();
    assert!(trace.iter().any(|t| t.outcome == "crash: it took longer than 250 ms and was stopped"), "{trace:#?}");
    // It starts afresh.
    answers(&alice, "probe remember", "seen 1");
    let at = BlockPos::new(1, -60, 1);
    assert!(server.run("lobby/main", &format!("setblock {at} stone")));
    assert!(server.run("lobby/main", "tp Alice 0.5 -60 0.5"));
    assert!(server.run("lobby/main", "gamemode creative Alice"));
    server.tick(2);
    alice.break_block(at);
    assert!(server.block("lobby/main", at).is("stone"), "what could not be decided does not happen");
    alice.expect("Something went wrong");
    // After the third time within a minute it stays off, here only.
    answers(&alice, "probe crash", "The plugin probe crashed");
    answers(&alice, "probe remember", "This plugin is switched off");
    alice.break_block(at);
    assert!(server.block("lobby/main", at).is_air());
    let bob = server.join("Bob");
    go(&server, &bob, "survival/main");
    answers(&bob, "probe remember", "seen 1");
    let said_by = server.console("plugins reload");
    assert_eq!(said_by, ["Loaded probe"]);
    answers(&alice, "probe remember", "seen 1");
}

#[test]
fn mistakes_stop_the_start_and_leave_a_running_server_alone() {
    let refused = |server: TestServer| server.try_start().err().expect("this must not start");
    let why = refused(network().plugin(probe().config(json!({ "brokn": true }))));
    assert!(why.contains("[plugin.probe.config]: unknown field `brokn`"), "{why}");
    let why = refused(network().plugin(probe().config(json!({ "broken": true }))));
    assert!(why.contains("plugin probe in lobby/main") && why.contains("panicked"), "{why}");
    let why = refused(network().plugin(probe().config(json!({ "extra_command": "give" }))));
    assert!(why.contains("/give is a command of the server already"), "{why}");
    let why = refused(network().plugin(probe().on("lobby/main").transfers(&["nowhere"])));
    assert!(why.contains("no Service or Instance \"nowhere\""), "{why}");
    let why = refused(network().plugin(probe()).plugin(probe().on("lobby")));
    assert!(why.contains("enabled twice for this Instance"), "{why}");
    let why = refused(network().write("services/lobby/service.toml", "routing = \"fixed\"\ninstance = \"main\"\nplugins = [\"gone\"]\n"));
    assert!(why.contains("the plugin gone is enabled, but there is no"), "{why}");

    let folder = std::env::temp_dir().join(format!("atomic-reload-{}", std::process::id()));
    let start = network().plugin(probe()).root(&folder).start();
    let alice = start.join("Alice");
    let config = folder.join("network.toml");
    let good = std::fs::read_to_string(&config).unwrap();
    assert!(good.trim_end().ends_with("[plugin.probe.config]"), "{good}");
    std::fs::write(&config, format!("{good}\nbrokn = 1\n")).unwrap();
    let lines = start.console("plugins reload");
    assert!(lines[0].starts_with("Nothing changed") && lines[0].contains("brokn"), "{lines:?}");
    answers(&alice, "probe remember", "seen 1");
    std::fs::write(&config, format!("{good}\nextra_command = \"fresh\"\n")).unwrap();
    assert!(!alice.state().commands.contains(&"fresh".into()));
    alice.command("probe menu");
    assert_eq!(start.console("plugins reload"), ["Loaded probe"]);
    // On the same connection: the new command is there, and what the old plugin showed is gone.
    let state = alice.state();
    assert!(state.commands.contains(&"fresh".into()) && state.menu.is_none());
    answers(&alice, "fresh", "extra");
    answers(&alice, "probe remember", "seen 1");
    drop(alice);
    drop(start);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_plugin_of_the_network_hears_events_like_one_of_the_instance() {
    let breaks = |plugin: Plugin| {
        let server = network().plugin(plugin).start();
        let alice = server.join("Alice");
        assert!(server.run("lobby/main", "gamemode creative Alice"));
        server.tick(5);
        server.trace();
        let ground = alice.state().position.block().offset(0, -1, 0);
        for i in 0..40 {
            alice.break_block(ground.offset(i % 5 - 2, 0, i % 4 - 2));
        }
        let trace = server.trace();
        let mine: Vec<_> = trace.iter().filter(|t| t.what.contains("blockbreak")).collect();
        assert!(mine.len() >= 40, "before and after: {}", mine.len());
        assert!(mine.iter().all(|t| t.instance == "lobby/main"));
        let mut us: Vec<u64> = mine.iter().map(|t| t.us).collect();
        us.sort_unstable();
        // Which thread of a pool takes a tick is chance, so their numbers do not count.
        let pool = |name: &str| name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-').to_string();
        let mut threads: Vec<_> = mine.iter().map(|t| pool(&t.thread)).collect();
        threads.sort();
        threads.dedup();
        (mine[0].scope.clone(), us[us.len() / 2], threads)
    };
    let crash_on = json!({ "crash_on": "bedrock" });
    let local = breaks(probe().on("lobby/main").config(crash_on.clone()));
    let wide = breaks(probe().config(crash_on));
    println!("installed on the Instance: {local:?}; on the Network: {wide:?}");
    assert_eq!((local.0.as_str(), wide.0.as_str()), ("instance", "network"));
    // The same function on the same kinds of threads; how long it takes only differs by chance.
    assert_eq!(local.2, wide.2);
    assert!(wide.1 < local.1 * 4 + 200, "{} µs instead of {}", wide.1, local.1);
}

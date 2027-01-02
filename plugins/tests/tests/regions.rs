//! The `regions` plugin on the real server.

use atomic_test::{BlockPos, Entity, Player, Plugin, Server, TestServer};
use serde_json::json;

const HERE: &str = "survival/main";

fn plugin(name: &str) -> Plugin {
    Plugin::build(format!("{}/../{name}", env!("CARGO_MANIFEST_DIR")))
}

fn start() -> Server {
    // Monsters do not stay in a peaceful world, and everybody heals at once.
    TestServer::new()
        .instance(HERE)
        .gameplay(HERE, json!({ "difficulty": "easy", "spawn_monsters": false }))
        .plugin(plugin("regions"))
        .start()
}

/// Nobody in particular, in creative mode at a place on the ground.
fn visitor<'a>(server: &'a Server, name: &str, x: i32, z: i32) -> Player<'a> {
    let player = server.join(name);
    server.run(HERE, &format!("gamemode creative {name}"));
    go(server, name, x, z);
    player
}

fn go(server: &Server, name: &str, x: i32, z: i32) {
    server.run(HERE, &format!("tp {name} {x}.5 -60 {z}.5"));
    server.tick(3);
}

/// A region from 0 to 9, from the ground up, and somebody next to it.
fn with_region(server: &Server) -> Player<'_> {
    let alice = visitor(server, "Alice", -2, 4);
    run(server, "region define base 0 -64 0 9 100 9", "is protected now");
    alice
}

/// In the console.
fn run(server: &Server, line: &str, answer: &str) {
    let said = server.console(line);
    assert!(said.iter().any(|l| l.contains(answer)), "{line} should answer {answer:?}, not {said:?}");
}

fn flag(server: &Server, region: &str, flag: &str, value: &str) {
    run(server, &format!("region flag {region} {flag} {value}"), &format!("→ {value}"));
}

fn at(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos::new(x, y, z)
}

fn is(server: &Server, pos: BlockPos, name: &str) -> bool {
    server.block(HERE, pos).is(name)
}

fn only(server: &Server, kind: &str) -> Entity {
    let all = server.entities(HERE);
    all.into_iter().find(|e| e.is(kind)).unwrap_or_else(|| panic!("there is no {kind}"))
}

fn there(server: &Server, kind: &str) -> usize {
    server.entities(HERE).iter().filter(|e| e.is(kind)).count()
}

#[test]
fn only_members_build() {
    let server = start();
    let alice = with_region(&server);
    let ground = at(0, -61, 4);
    alice.break_block(ground);
    alice.expect("This place is protected");
    assert!(is(&server, ground, "grass_block"));
    alice.break_block(at(-1, -61, 4));
    assert!(is(&server, at(-1, -61, 4), "air"), "outside is free");

    // A block that is placed from outside, against one that is outside.
    server.run(HERE, "setblock -1 -61 4 stone");
    server.run(HERE, "setblock 0 -61 4 stone");
    server.run(HERE, "item replace entity Alice hotbar.0 with stone 64");
    server.run(HERE, "tp Alice 1.5 -60 6.5");
    server.tick(2);
    alice.use_block(at(0, -61, 4));
    server.tick(1);
    assert!(is(&server, at(0, -60, 4), "air"));

    run(&server, "region addmember base Alice", "Alice is a member of base now");
    run(&server, "region addmember base Alice", "already a member");
    alice.use_block(at(0, -61, 4));
    server.tick(1);
    assert!(is(&server, at(0, -60, 4), "stone"));

    alice.leave();
    server.restart();
    let alice = server.join("Alice");
    server.run(HERE, "gamemode creative Alice");
    alice.break_block(at(0, -60, 4));
    assert!(is(&server, at(0, -60, 4), "air"), "the region and its member are still there");
    run(&server, "region removemember base Alice", "no member of base any more");
    alice.break_block(ground);
    assert!(is(&server, ground, "stone"));
    run(&server, "region remove base", "not protected any more");
    alice.break_block(ground);
    assert!(is(&server, ground, "air"));
}

#[test]
fn owners_choose_members_and_admins_pass() {
    let server = start();
    let alice = with_region(&server);
    let bob = visitor(&server, "Bob", -2, 5);
    alice.command("region addmember base Bob");
    assert!(!alice.heard("is a member"), "she does not own it");
    alice.command("region define mine -5 -64 -5 -4 0 -4");
    assert!(!alice.heard("protected now"));
    run(&server, "region addowner base Alice", "Alice is an owner of base now");
    alice.command("region addmember base Bob");
    alice.expect("Bob is a member of base now");
    bob.break_block(at(0, -61, 5));
    assert!(is(&server, at(0, -61, 5), "air"));
    alice.command("region addowner base Bob");
    assert!(!alice.heard("Bob is an owner"), "only those who manage regions do that");

    let carol = visitor(&server, "Carol", -2, 3);
    server.console("rank grant Carol admin");
    carol.break_block(at(0, -61, 3));
    assert!(is(&server, at(0, -61, 3), "air"));
    carol.command("rg bypass");
    carol.expect("Regions count for you");
    carol.break_block(at(0, -61, 2));
    assert!(is(&server, at(0, -61, 2), "grass_block"));
    carol.command("rg bypass");
    carol.break_block(at(0, -61, 2));
    assert!(is(&server, at(0, -61, 2), "air"));
}

#[test]
fn worldedit_selects() {
    let server = TestServer::new().instance(HERE).plugin(plugin("regions")).plugin(plugin("worldedit")).start();
    let alice = visitor(&server, "Alice", -2, 4);
    server.console("rank grant Alice admin");
    alice.command("rg define base");
    alice.expect("Select two corners");
    alice.command("//pos1 9,-50,9");
    alice.command("//pos2 0,-64,0");
    alice.command("rg define base");
    alice.expect("base is protected now, 10 x 15 x 10");
    alice.command("rg define base");
    alice.expect("There is a region base already");
    alice.command("rg define Base!");
    alice.expect("lower case");
    alice.command("rg define global");
    alice.expect("always there");
    alice.command("//pos1 20,-64,20");
    alice.command("rg select base");
    alice.expect("base is selected");
    alice.command("//size");
    alice.expect("10 x 15 x 10");
    assert_eq!(alice.suggest("rg flag base pv"), ["pvp"]);
    assert_eq!(alice.suggest("rg flag base pvp d"), ["deny"]);
    go(&server, "Alice", 5, 5);
    alice.command("rg");
    alice.messages();
    alice.command("rg info");
    alice.expect("0 -64 0 to 9 -50 9 in survival/overworld");
}

#[test]
fn flags_and_priorities_decide() {
    let server = start();
    let alice = with_region(&server);
    server.run(HERE, "setblock 0 -60 4 chest");
    server.run(HERE, "setblock 0 -60 5 oak_door");
    server.run(HERE, "setblock 0 -60 3 crafting_table");
    let open = |pos| {
        alice.use_block(pos);
        server.tick(1);
        let open = alice.state().menu.is_some();
        alice.close_menu();
        open
    };
    assert!(!open(at(0, -60, 4)));
    assert!(open(at(0, -60, 3)), "it is for the player alone");
    flag(&server, "base", "containers", "allow");
    assert!(open(at(0, -60, 4)));
    let door = || server.block(HERE, at(0, -60, 5)).property("open") == Some("true");
    alice.use_block(at(0, -60, 5));
    assert!(!door());
    flag(&server, "base", "use", "allow");
    alice.use_block(at(0, -60, 5));
    assert!(door());

    // A part of it where everybody builds, and one in there where nobody does.
    run(&server, "region define garden 0 -64 0 4 100 9", "is protected now");
    flag(&server, "garden", "build", "allow");
    alice.break_block(at(0, -61, 4));
    assert!(is(&server, at(0, -61, 4), "air"));
    flag(&server, "base", "build", "deny");
    alice.break_block(at(0, -61, 5));
    assert!(is(&server, at(0, -61, 5), "grass_block"), "no wins among equals");
    run(&server, "region priority garden 5", "0 → 5");
    alice.break_block(at(0, -61, 5));
    assert!(is(&server, at(0, -61, 5), "air"));

    // The whole dimension, where no region is.
    flag(&server, "global", "build", "deny");
    alice.break_block(at(-1, -61, 4));
    assert!(is(&server, at(-1, -61, 4), "grass_block"));
    flag(&server, "global", "build", "none");
    alice.break_block(at(-1, -61, 4));
    assert!(is(&server, at(-1, -61, 4), "air"));
    run(&server, "region flag global entry deny", "everywhere");
    run(&server, "region flag base pvp maybe", "allow, deny or none");
}

#[test]
fn a_neighbour_cannot_reach_in() {
    let server = start();
    let alice = with_region(&server);
    let place = |item: &str, on: BlockPos| {
        server.run(HERE, &format!("item replace entity Alice hotbar.0 with {item}"));
        alice.use_block(on);
        server.tick(1);
    };
    server.run(HERE, "setblock 0 -60 4 chest[facing=north]");
    alice.look(180.0, 0.0);
    place("chest", at(-1, -61, 4));
    assert!(is(&server, at(-1, -60, 4), "air"), "one chest with that in the region");
    place("chest", at(-1, -61, 2));
    assert!(is(&server, at(-1, -60, 2), "chest"));
    alice.look(-90.0, 0.0);
    place("red_bed", at(-1, -61, 6));
    assert!(is(&server, at(-1, -60, 6), "air"), "its head would be inside");
    alice.look(0.0, 0.0);
    place("red_bed", at(-1, -61, 6));
    assert!(is(&server, at(-1, -60, 6), "red_bed"));
}

#[test]
fn nobody_fights_where_it_is_forbidden() {
    let server = start();
    let alice = visitor(&server, "Alice", 3, 3);
    let bob = visitor(&server, "Bob", 4, 3);
    ["Alice", "Bob"].iter().for_each(|p| assert!(server.run(HERE, &format!("gamemode survival {p}"))));
    run(&server, "region define base 0 -64 0 9 100 9", "is protected now");
    server.tick(80);
    let hit = || {
        let target =
            server.entities(HERE).into_iter().find(|e| e.player.as_ref().is_some_and(|p| p.name == "Bob")).unwrap();
        let before = bob.state().health;
        alice.attack(&target);
        server.tick(1);
        let hurt = bob.state().health < before;
        server.tick(20);
        hurt
    };
    assert!(hit());
    flag(&server, "base", "pvp", "deny");
    alice.messages();
    assert!(!hit());
    alice.expect("Nobody can fight here");
    server.run(HERE, "damage Bob 2 minecraft:cactus");
    assert!(bob.state().health < 20.0);
    server.tick(15);
    let before = bob.state().health;
    flag(&server, "base", "damage", "deny");
    server.run(HERE, "damage Bob 2 minecraft:cactus");
    assert!(bob.state().health >= before);
}

#[test]
fn things_and_animals_are_safe() {
    let server = start();
    let alice = with_region(&server);
    for line in [
        "summon item_frame 0 -59 4 {Facing:4b,Item:{id:\"minecraft:diamond\",count:1}}",
        "summon pig 0.5 -60 6.5 {NoAI:1b}",
        "summon zombie 0.5 -60 1.5 {NoAI:1b}",
        "summon armor_stand 1.5 -60 4.5",
    ] {
        assert!(server.run(HERE, line), "{line}");
    }
    server.tick(2);
    alice.attack(&only(&server, "item_frame"));
    alice.attack(&only(&server, "pig"));
    alice.expect("This place is protected");
    alice.attack(&only(&server, "zombie"));
    server.tick(2);
    assert!(server.run(HERE, "execute if data entity @e[type=item_frame,limit=1] Item"));
    assert!(server.run(HERE, "execute if entity @e[type=pig,nbt={Health:10.0f}]"));
    assert!(!server.run(HERE, "execute if entity @e[type=zombie,nbt={Health:20.0f}]"), "anybody may fight monsters");

    // An arrow from outside.
    server.run(HERE, "gamemode survival Alice");
    server.run(HERE, "kill @e[type=item_frame]");
    server.run(HERE, "item replace entity Alice hotbar.0 with bow");
    server.run(HERE, "item replace entity Alice hotbar.1 with arrow 64");
    let shoot = || {
        server.run(HERE, "tp Alice -2.5 -60 6.5");
        server.tick(2);
        alice.look(-90.0, 20.0);
        alice.use_item();
        server.tick(25);
        alice.release_item();
        assert_eq!(there(&server, "arrow"), 1);
        server.tick(20);
    };
    shoot();
    assert!(server.run(HERE, "execute if entity @e[type=pig,nbt={Health:10.0f}]"));
    flag(&server, "base", "animals", "allow");
    shoot();
    assert!(!server.run(HERE, "execute if entity @e[type=pig,nbt={Health:10.0f}]"));

    server.run(HERE, "gamemode creative Alice");
    let blast = || {
        assert!(server.run(HERE, "summon tnt 0.5 -60 4.5 {fuse:1}"));
        server.tick(5);
    };
    blast();
    assert!(is(&server, at(0, -61, 4), "grass_block"));
    assert!(!is(&server, at(-1, -61, 4), "grass_block"), "outside it breaks the ground");
    assert_eq!(there(&server, "armor_stand"), 1);
    flag(&server, "base", "explosions", "allow");
    blast();
    assert!(!is(&server, at(0, -61, 4), "grass_block"));
    assert_eq!(there(&server, "armor_stand"), 0);
}

#[test]
fn nature_stays_outside() {
    let server = start();
    let _alice = with_region(&server);
    let water = |x: i32| is(&server, at(x, -60, 8), "water");
    server.run(HERE, "setblock -2 -60 8 water");
    server.tick(60);
    assert!(water(-1) && !water(0));
    server.run(HERE, "setblock 5 -60 5 water");
    server.tick(60);
    assert!(is(&server, at(6, -60, 5), "water"), "inside it flows");
    flag(&server, "base", "liquids", "allow");
    server.run(HERE, "setblock -2 -60 8 air");
    server.tick(100);
    server.run(HERE, "setblock -2 -60 8 water");
    server.tick(60);
    assert!(water(0));

    let push = || {
        server.run(HERE, "setblock -2 -58 2 piston[facing=east]");
        server.run(HERE, "setblock -1 -58 2 stone");
        server.run(HERE, "setblock -2 -57 2 redstone_block");
        server.tick(5);
        let inside = is(&server, at(0, -58, 2), "stone");
        server.run(HERE, "fill -2 -58 2 0 -57 2 air");
        inside
    };
    assert!(!push());
    flag(&server, "base", "pistons", "allow");
    assert!(push());

    server.run(HERE, "fill 0 -60 0 9 -60 9 air");
    server.run(HERE, "summon snow_golem 7.5 -60 7.5 {NoAI:0b}");
    server.run(HERE, "summon snow_golem -7.5 -60 -7.5");
    server.tick(40);
    let snow = |from: i32, to: i32| {
        (from..=to).flat_map(|x| (from..=to).map(move |z| at(x, -60, z))).any(|p| is(&server, p, "snow"))
    };
    assert!(snow(-16, -1), "a golem leaves snow");
    assert!(!snow(0, 9));
}

#[test]
fn mobs_spawn_elsewhere() {
    let mobs = json!({ "difficulty": "hard", "spawn_monsters": true });
    let server = TestServer::new().instance(HERE).gameplay(HERE, mobs).plugin(plugin("regions")).start();
    let _alice = with_region(&server);
    server.run(HERE, "gamerule doDaylightCycle false");
    server.run(HERE, "time set midnight");
    flag(&server, "global", "mob-spawning", "deny");
    server.run(HERE, "kill @e[type=!player]");
    server.tick(400);
    let monsters = || server.entities(HERE).iter().filter(|e| e.player.is_none() && !e.is("item")).count();
    assert_eq!(monsters(), 0);
    flag(&server, "global", "mob-spawning", "none");
    server.tick(400);
    assert!(monsters() > 0);

    server.run(HERE, "gamerule doMobSpawning false");
    server.run(HERE, "kill @e[type=!player]");
    server.tick(30);
    let spawner = "setblock 5 -60 5 spawner{SpawnData:{entity:{id:\"minecraft:pig\"}},SpawnRange:2,Delay:0,MinSpawnDelay:10,MaxSpawnDelay:20}";
    flag(&server, "base", "mob-spawning", "deny");
    assert!(server.run(HERE, spawner));
    server.tick(100);
    assert_eq!(there(&server, "pig"), 0);
    flag(&server, "base", "mob-spawning", "allow");
    server.tick(100);
    assert!(there(&server, "pig") > 0);
}

#[test]
fn a_border_can_be_closed() {
    let server = start();
    let alice = with_region(&server);
    flag(&server, "base", "greeting", "Welcome to the base");
    flag(&server, "base", "farewell", "Come back soon");
    let inside = || alice.state().position.x >= 0.0;
    alice.messages();
    alice.move_to(-0.5, -60.0, 4.5);
    alice.move_to(0.5, -60.0, 4.5);
    server.tick(2);
    alice.expect("Welcome to the base");
    alice.move_to(-0.5, -60.0, 4.5);
    server.tick(2);
    alice.expect("Come back soon");

    flag(&server, "base", "entry", "deny");
    alice.move_to(0.5, -60.0, 4.5);
    server.tick(2);
    alice.expect("You may not enter base");
    assert!(!inside());
    go(&server, "Alice", 3, 4);
    assert!(inside(), "a command gets anybody in");
    alice.move_to(4.5, -60.0, 4.5);
    server.tick(2);
    assert!(alice.state().position.x > 4.0, "and there they can walk");

    flag(&server, "base", "exit", "deny");
    go(&server, "Alice", 0, 4);
    alice.move_to(-0.5, -60.0, 4.5);
    server.tick(2);
    alice.expect("You may not leave base");
    assert!(inside());
    run(&server, "region addmember base Alice", "is a member");
    alice.move_to(-0.5, -60.0, 4.5);
    server.tick(2);
    assert!(!inside());
}

#[test]
fn feet_do_not_trample() {
    let server = start();
    let alice = with_region(&server);
    server.run(HERE, "gamemode survival Alice");
    let fall = || {
        server.run(HERE, "fill 3 -61 3 6 -61 6 farmland[moisture=7]");
        server.run(HERE, "effect give Alice resistance 100 4 true");
        server.run(HERE, "tp Alice 4.5 -54 4.5");
        server.tick(2);
        for y in (-60..-54).rev() {
            alice.move_to(4.5, f64::from(y) - if y == -60 { 0.0625 } else { 0.0 }, 4.5);
            server.tick(1);
        }
        server.tick(3);
        !is(&server, at(4, -61, 4), "farmland")
    };
    assert!(!fall());
    flag(&server, "base", "build", "allow");
    assert!(fall());
}

#[test]
fn essentials_respects_borders() {
    let server = TestServer::new()
        .instance(HERE)
        .plugin(plugin("regions"))
        .plugin(plugin("essentials").config(json!({ "countdown": 0, "cooldown": 0 })).on(HERE))
        .start();
    let alice = with_region(&server);
    server.run(HERE, "gamemode survival Alice");
    go(&server, "Alice", 5, 5);
    alice.command("sethome");
    alice.expect("Your home home is here now");
    go(&server, "Alice", -5, 5);

    // Who does not belong to a region still comes in, as long as it is open.
    alice.command("home");
    server.tick(3);
    assert!(alice.state().position.x > 0.0, "{:#?}", alice.messages());
    go(&server, "Alice", -5, 5);

    flag(&server, "base", "entry", "deny");
    alice.command("home");
    server.tick(3);
    assert!(alice.state().position.x < 0.0, "{:#?}", alice.messages());

    run(&server, "region addmember base Alice", "Alice");
    alice.command("home");
    server.tick(3);
    assert!(alice.state().position.x > 0.0, "{:#?}", alice.messages());
}

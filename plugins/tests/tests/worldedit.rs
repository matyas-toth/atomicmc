//! The `worldedit` plugin on the real server.

use atomic_test::{BlockPos, Player, Plugin, Server, TestServer};
use serde_json::json;

const HERE: &str = "survival/main";

fn worldedit() -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/../worldedit"))
}

fn start() -> Server {
    TestServer::new().instance(HERE).plugin(worldedit()).start()
}

/// Alice as an admin, in the air.
fn alice(server: &Server) -> Player<'_> {
    let alice = server.join("Alice");
    server.console("rank grant Alice admin");
    server.run(HERE, "gamemode creative Alice");
    server.run(HERE, "tp Alice 0.5 200 0.5 0 0");
    server.tick(5);
    alice
}

fn at(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos::new(x, y, z)
}

fn is(server: &Server, p: BlockPos, name: &str) {
    let b = server.block(HERE, p);
    assert!(b.is(name), "{b:?} at {p:?} instead of {name}");
}

/// Run a command and wait for an answer.
fn ask(server: &Server, alice: &Player, line: &str, answer: &str) -> String {
    alice.messages();
    alice.command(line);
    let mut heard = Vec::new();
    // By the clock: a test server ticks as fast as it can, while large edits and formulas are worked out next to it.
    let begun = std::time::Instant::now();
    while begun.elapsed().as_secs() < 20 {
        heard.extend(alice.messages().into_iter().map(|m| m.text));
        if let Some(m) = heard.iter().find(|m| m.contains(answer)) {
            return m.clone();
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        server.tick(1);
    }
    panic!("{line} should answer {answer:?}, not {heard:#?}");
}

fn select(server: &Server, alice: &Player, a: &str, b: &str) {
    ask(server, alice, &format!("//pos1 {a}"), "First position");
    ask(server, alice, &format!("//pos2 {b}"), "Second position");
}

#[test]
fn regions_change_and_come_back() {
    let server = start();
    let bob = server.join("Bob");
    bob.command("//set stone");
    assert!(!bob.heard("selection"), "not without the permission");
    let alice = alice(&server);
    ask(&server, &alice, "//set stone", "Make a selection first");

    select(&server, &alice, "-40,150,-40", "40,180,40");
    ask(&server, &alice, "//size", "203,391 blocks");
    ask(&server, &alice, "//set stone", "203,391 blocks changed");
    is(&server, at(-40, 150, -40), "stone");
    is(&server, at(40, 180, 40), "stone");
    is(&server, at(41, 180, 40), "air");
    ask(&server, &alice, "//replace stone 50%dirt,50%glass", "203,391 blocks changed");
    ask(&server, &alice, "//count dirt", " blocks");
    ask(&server, &alice, "//distr", "% ");
    ask(&server, &alice, "//undo", "1 edit undone");
    is(&server, at(0, 160, 0), "stone");
    ask(&server, &alice, "//undo", "1 edit undone: 203,391");
    is(&server, at(0, 160, 0), "air");
    ask(&server, &alice, "//redo 2", "2 edits redone");
    assert!(!server.block(HERE, at(0, 160, 0)).is("stone"));
    ask(&server, &alice, "//undo 5", "2 edits undone");
    ask(&server, &alice, "//undo", "nothing left to undo");
    ask(&server, &alice, "//set stoone", "stoone");
}

#[test]
fn the_clipboard_goes_places() {
    let server = start();
    let alice = alice(&server);
    server.run(HERE, "setblock 0 200 0 minecraft:oak_stairs[facing=east]");
    server.run(HERE, "setblock 1 200 0 minecraft:chest{Items:[{Slot:0b,id:\"minecraft:diamond\",count:3}]}");
    server.run(HERE, "summon minecraft:armor_stand 0.5 201 0.5 {NoGravity:1b}");
    select(&server, &alice, "0,200,0", "1,201,1");
    ask(&server, &alice, "//copy -e", "8 blocks copied");
    ask(&server, &alice, "//size -c", "2 x 2 x 2");
    ask(&server, &alice, "//rotate 90", "turned");
    server.run(HERE, "tp Alice 10.5 200 0.5");
    server.tick(5);
    ask(&server, &alice, "//paste -a -e", "2 blocks pasted");
    assert_eq!(server.block(HERE, at(10, 200, 0)).property("facing"), Some("south"));
    is(&server, at(10, 200, 1), "chest");
    assert!(server.run(HERE, "execute if data block 10 200 1 Items[0].id"));
    let stands = |n| assert_eq!(server.entities(HERE).iter().filter(|e| e.is("armor_stand")).count(), n);
    stands(2);
    ask(&server, &alice, "//undo", "1 edit undone");
    is(&server, at(10, 200, 1), "air");
    stands(1);

    ask(&server, &alice, "//schem save test/house", "is saved");
    ask(&server, &alice, "clearclipboard", "is empty");
    ask(&server, &alice, "//paste", "nothing in the clipboard");
    ask(&server, &alice, "//schem list", "test/house");
    ask(&server, &alice, "//schem load test/house", "is in the clipboard");
    ask(&server, &alice, "//paste", "blocks pasted");
    is(&server, at(10, 200, 1), "chest");
    ask(&server, &alice, "//schem load ../../server", "");
    ask(&server, &alice, "remove armorstands 50", "gone");
    ask(&server, &alice, "//undo", "1 edit undone");
}

#[test]
fn everything_does_something() {
    let server = start();
    let alice = alice(&server);
    let fresh = |alice: &Player| {
        ask(&server, alice, "//gmask", "no mask");
        select(&server, alice, "0,150,0", "20,170,20");
        ask(&server, alice, "//set 60%stone,20%dirt,20%air", "changed");
        select(&server, alice, "0,150,0", "20,185,20");
    };
    fresh(&alice);
    for (line, answer) in [
        ("//overlay grass_block", "changed"),
        ("//lay moss_block", "changed"),
        ("//walls oak_log[axis=y]", "changed"),
        ("//faces glass", "changed"),
        ("//center gold_block", "changed"),
        ("//naturalize", "changed"),
        ("//hollow 2 air", "changed"),
        ("//smooth 3", "changed"),
        ("//line stone 2", "changed"),
        ("//move 3 up -s", "changed"),
        ("//stack 2 north -a", "changed"),
        ("//deform y-=0.3*sin(x*5)", "changed"),
        ("//generate stone (x*x+y*y+z*z) < 0.5", "changed"),
        ("//generatebiome desert x*x+z*z < 0.5", "changed"),
        ("//setbiome minecraft:plains", "changed"),
        ("biomeinfo", "plains"),
        ("//fall", "changed"),
        ("//naturalize", "changed"),
        ("//flora 30", "changed"),
        ("//forest birch 10", "changed"),
        ("//caves 8 100", "changed"),
        ("//ores", "changed"),
        ("//ore stone,dirt gold_ore 8 10 100 180", "changed"),
        ("//regen", "changed"),
        ("//expand 5 up", "x 41 x"),
        ("//expand 2 3 north", "x"),
        ("//contract 5 up", "x"),
        ("//shift 5 north", "x"),
        ("//outset 2 -h", "x"),
        ("//inset 2 -h", "x"),
        ("//expand vert", "x 384 x"),
        ("//chunk", "1 chunk"),
        ("listchunks", "1 chunk"),
        ("//sphere stone 5", "changed"),
        ("//trim stone", "goes from"),
        ("//hsphere glass 6,3,6 -r", "changed"),
        ("//cyl stone 5 3", "changed"),
        ("//hcyl stone 8 3", "changed"),
        ("//cone stone 6 9", "changed"),
        ("//pyramid stone 6", "changed"),
        ("//hpyramid stone 8", "changed"),
        ("//cyl air 12 12", "changed"),
        ("replacenear 12 stone grass_block", "changed"),
        ("//cyl dirt 12 -1", "changed"),
        ("//feature oak", "changed"),
        ("forestgen 5", "changed"),
        ("pumpkins", "changed"),
        ("//cyl air 4 -2", "changed"),
        ("//fill water 5 2", "changed"),
        ("//fillr water 4 2", "changed"),
        ("fixwater 5", "changed"),
        ("fixlava 5", "no liquid"),
        ("//drain 8", "changed"),
        ("snow 10 -s", "changed"),
        ("thaw 10", "changed"),
        ("green 10", "changed"),
        ("ex 10", "changed"),
        ("removeabove 3 5", "changed"),
        ("removebelow 3 5", "changed"),
        ("removenear stone 5", "changed"),
        ("replacenear 5 dirt sand", "changed"),
        ("replacenear 5 sand", "changed"),
        ("butcher", "gone"),
        ("remove items 10", "gone"),
        ("//calc 2+3*4", "= 14"),
        ("biomelist", "desert"),
        ("chunkinfo", "Chunk"),
        ("//limit 100", "100 blocks"),
        ("//limit", "no limit"),
        ("//fast", "cannot be undone"),
        ("//fast", "again"),
        ("toggleplace", "first position"),
        ("toggleplace", "you stand"),
        ("//sel cyl", "middle"),
        ("//sel", "Nothing is selected"),
        ("//sel cuboid", "corner"),
        ("we flora", "//flora"),
        ("//wand", "Left click"),
        ("//undo 100", "undone"),
    ] {
        println!("{line}: {}", ask(&server, &alice, line, answer));
    }
}

/// What once stopped the game, and even the whole server.
#[test]
fn bad_formulas_only_fail() {
    let server = start();
    let alice = alice(&server);
    ask(&server, &alice, "//pos1 0,150,0", "First");
    ask(&server, &alice, "//pos2 28,178,28", "Second");
    ask(&server, &alice, "//set stone", "blocks changed");
    let begun = std::time::Instant::now();
    for c in ["//g stone while(1){}", "//set =while(1){}", "//replace =while(1){} dirt", "//deform while(1){}"] {
        alice.command(c);
        let mut heard = Vec::new();
        while !heard.iter().any(|m: &String| m.contains("takes too long")) {
            let tick = std::time::Instant::now();
            server.tick(1);
            assert!(tick.elapsed().as_secs() < 5, "{c} holds the game up for {:?}", tick.elapsed());
            assert!(begun.elapsed().as_secs() < 30, "no answer to {c}, but {heard:?}");
            heard.extend(alice.messages().into_iter().map(|m| m.text));
        }
    }
    is(&server, at(0, 150, 0), "stone");
    // The selection is still there, and nothing waits behind.
    for c in [format!("//g dirt x{}", "+x".repeat(8000)), format!("//set =1{}", "!".repeat(8000))] {
        alice.command(&c);
        let begun = std::time::Instant::now();
        // They take their time, and that is fine.
        let mut heard = Vec::new();
        while !heard.iter().any(|m: &String| m.contains("blocks changed")) {
            heard.extend(alice.messages().into_iter().map(|m| m.text.chars().take(200).collect()));
            assert!(begun.elapsed().as_secs() < 20, "no answer to {}, but {heard:?}", &c[..10]);
            std::thread::sleep(std::time::Duration::from_millis(5));
            server.tick(1);
        }
    }
    is(&server, at(0, 150, 0), "stone");
    ask(&server, &alice, "//undo 3", "ndo");
    is(&server, at(0, 150, 0), "air");
}

/// Thousands may be there, and what is left explodes in the order it was lit.
#[test]
fn lit_tnt_goes_and_comes_back() {
    let server = start();
    let alice = alice(&server);
    let there = |what: &str| server.run(HERE, &format!("execute if entity @e[type=tnt,{what}]"));
    for i in 0..1000 {
        let place = format!("{} 200 {}", i % 10, i / 10 % 10);
        assert!(
            server.run(HERE, &format!("summon tnt {place} {{fuse:9000s,NoGravity:1b,explosion_power:{}f}}", 1 + i % 7))
        );
    }
    assert!(server.run(HERE, "summon tnt 60 200 0 {fuse:9000s,NoGravity:1b,Tags:[far]}"));
    ask(&server, &alice, "remove tnt 30", "1000 entities are gone");
    assert!(!there("distance=..30,x=0,y=200,z=0") && there("tag=far"));
    ask(&server, &alice, "//undo", "undone");
    assert!(there("distance=..30,x=0,y=200,z=0,nbt={explosion_power:7f}"));
    assert!(!there("nbt={fuse:80s}"), "the fuse is not a new one");
    ask(&server, &alice, "remove tnt 30", "1000 entities are gone");
}

#[test]
fn limits_and_masks_hold() {
    let config = json!({ "limit": 1000, "max_radius": 20 });
    let server = TestServer::new().instance(HERE).plugin(worldedit().config(config)).start();
    let bob = server.join("Bob");
    server.console("rank create builder");
    for p in ["selection.pos", "region.set", "generation.sphere", "global-mask", "history.undo"] {
        server.console(&format!("perm rank allow builder worldedit.{p}"));
    }
    server.console("rank grant Bob builder");
    ask(&server, &bob, "//pos1 0,150,0", "First");
    ask(&server, &bob, "//pos2 9,159,10", "Second");
    ask(&server, &bob, "//set stone", "The limit is 1000");
    is(&server, at(0, 150, 0), "air");
    ask(&server, &bob, "//sphere stone 21", "The largest radius is 20");
    ask(&server, &bob, "//pos2 9,159,9", "Second");
    ask(&server, &bob, "//gmask %50", "keep to this mask");
    ask(&server, &bob, "//set stone", "blocks changed");
    ask(&server, &bob, "//gmask stone", "keep to this mask");
    ask(&server, &bob, "//set 100%dirt", "blocks changed");
    ask(&server, &bob, "//undo 1 Alice", "worldedit.history.others");
    bob.command("//replace stone dirt");
    server.settle();
    assert!(!bob.heard("changed"), "not without the permission");
}

#[test]
fn clicks_select_and_paint() {
    let server = start();
    let alice = alice(&server);
    server.run(HERE, "fill -5 199 -5 5 199 5 stone");
    server.run(HERE, "tp Alice 0.5 200 0.5 0 60");
    server.run(HERE, "clear Alice");
    ask(&server, &alice, "//wand", "Left click");
    alice.hold(0);
    alice.messages();
    alice.break_block(at(1, 199, 1));
    alice.expect("First position set to (1, 199, 1)");
    is(&server, at(1, 199, 1), "stone");
    alice.use_block(at(3, 199, 3));
    alice.expect("Second position set to (3, 199, 3) (9 blocks)");
    ask(&server, &alice, "//set gold_block", "9 blocks changed");

    server.run(HERE, "give Alice stick");
    alice.hold(1);
    ask(&server, &alice, "brush sphere diamond_block 1", "sphere");
    ask(&server, &alice, "mask gold_block", "changed");
    alice.use_block(at(2, 199, 2));
    server.tick(5);
    is(&server, at(2, 199, 2), "diamond_block");
    is(&server, at(2, 200, 2), "air");
    ask(&server, &alice, "brush save mine", "is saved");
    ask(&server, &alice, "brush none", "ordinary");
    ask(&server, &alice, "brush load mine", "is in your hand");
    ask(&server, &alice, "mask", "changed");
    // From afar. A click right after the one on a block counts as the same.
    std::thread::sleep(std::time::Duration::from_millis(100));
    server.run(HERE, "setblock 0 201 20 stone");
    alice.use_item();
    server.settle();
    is(&server, at(0, 202, 20), "diamond_block");
    ask(&server, &alice, "//undo 1", "undone");

    ask(&server, &alice, "tool cycler", "property");
    server.run(HERE, "setblock 4 200 4 minecraft:oak_stairs[facing=east]");
    alice.use_block(at(4, 200, 4));
    server.tick(3);
    assert_eq!(server.block(HERE, at(4, 200, 4)).property("facing"), Some("south"));
    ask(&server, &alice, "tool info", "blocks");
    alice.use_block(at(4, 200, 4));
    alice.expect("oak_stairs");
}

#[test]
fn every_brush_paints() {
    let server = start();
    let alice = alice(&server);
    select(&server, &alice, "-20,190,-20", "20,199,20");
    ask(&server, &alice, "//set stone", "changed");
    select(&server, &alice, "-1,200,1", "1,201,3");
    ask(&server, &alice, "//set stone", "changed");
    ask(&server, &alice, "clearhistory", "final");
    server.run(HERE, "give Alice stick");
    ask(&server, &alice, "//copy", "copied");
    for (line, clicks) in [
        ("sphere dirt 2 -h", 1),
        ("cyl dirt 2 3", 1),
        ("cube dirt 1", 1),
        ("clipboard -a", 1),
        ("smooth 3 2", 1),
        ("blendball 3", 1),
        ("erode 3", 1),
        ("pull 3", 1),
        ("morph 3 3 1 3 1", 1),
        ("raise 2", 1),
        ("lower 2", 1),
        ("gravity 3", 1),
        ("ex 3", 1),
        ("butcher 5", 1),
        ("splatter dirt 4 3 5", 1),
        ("scatter dirt 4 5 1 -o", 1),
        ("shatter dirt 5 4", 1),
        ("rock dirt 4", 1),
        ("surface dirt 4", 1),
        ("overlay dirt 4", 1),
        ("paint dirt 4 50", 1),
        ("stencil dirt 4", 1),
        ("height 4 none 3", 1),
        ("cliff 4", 1),
        ("flatten 4", 1),
        ("layer 4 grass_block dirt stone", 1),
        ("forest 5 20 oak", 1),
        ("feature oak", 1),
        ("snow 4", 1),
        ("biome desert 3", 1),
        ("deform 3 y-=0.5", 1),
        ("recursive dirt 3", 1),
        ("line dirt 1", 2),
        ("spline dirt 1", 3),
        ("polyline dirt", 3),
        ("catenary dirt 1.5", 2),
        ("sweep 5", 3),
        ("populateschem 5 3 -r", 1),
        ("command 1 setblock {x} {y} {z} gold_block", 1),
    ] {
        println!("{line}");
        ask(&server, &alice, &format!("brush {line}"), ": ");
        alice.messages();
        for i in 0..clicks {
            alice.use_block(at(3 * i, 201, 2));
            server.tick(2);
        }
        if line.starts_with("spline") || line.starts_with("poly") || line.starts_with("sweep") {
            alice.use_block(at(3 * (clicks - 1), 201, 2));
        }
        server.settle();
        let said = alice.messages();
        assert!(said.iter().all(|m| !m.text.contains("There is") && !m.text.contains("needs")), "{line}: {said:?}");
        // There is no fire and no monster, nothing floats, and opening a small dome gives it back.
        let nothing = ["ex", "butcher", "command", "gravity", "morph"];
        let answer = if nothing.iter().any(|n| line.starts_with(n)) { "undo" } else { "1 edit undone" };
        println!("{line}: {}", ask(&server, &alice, "//undo 10", answer));
    }
}

#[test]
fn it_gets_people_around() {
    let server = start();
    let alice = alice(&server);
    for (y, name) in [(150, "stone"), (155, "stone"), (199, "stone"), (210, "stone")] {
        server.run(HERE, &format!("fill -3 {y} -3 3 {y} 3 {name}"));
    }
    server.run(HERE, "fill -3 200 5 3 205 6 stone");
    let height = || alice.state().position.y;
    let goes = |line: &str, y: f64| {
        alice.command(line);
        server.settle();
        assert_eq!(height(), y, "{line}: {:?}", alice.messages());
    };
    goes("descend", 156.0);
    goes("descend", 151.0);
    goes("ascend 2", 200.0);
    goes("ceil", 208.0);
    is(&server, at(0, 207, 0), "glass");
    goes("descend", 200.0);
    goes("up 4", 204.0);
    is(&server, at(0, 203, 0), "glass");
    goes("descend", 200.0);
    server.run(HERE, "setblock 0 203 0 air");
    goes("/up 4 -f", 204.0);
    is(&server, at(0, 203, 0), "air");
    ask(&server, &alice, "up 7", "something above you");
    ask(&server, &alice, "up 7 -f", "something above you");
    server.run(HERE, "tp Alice 0.5 200 0.5 0 0");
    server.tick(3);
    ask(&server, &alice, "thru", "no way through");
    // The ground behind it, however deep it is.
    server.run(HERE, "fill -3 197 7 3 197 9 stone");
    server.run(HERE, "tp Alice 0.5 200 1.5 0 0");
    server.tick(3);
    ask(&server, &alice, "thru", "other side");
    assert_eq!(alice.state().position.block(), at(0, 198, 7));
    server.run(HERE, "tp Alice 0.5 200 0.5 0 0");
    server.tick(3);
    goes("jumpto", 206.0);
    goes("jumpto 1,199,1", 200.0);
    assert_eq!(alice.state().position.block(), at(1, 200, 1));
    ask(&server, &alice, "unstuck", "not stuck");
    server.run(HERE, "fill 1 200 1 1 202 1 stone");
    goes("/unstuck", 203.0);
    goes("j 1,-999,1", -60.0);
}

#[test]
fn a_compass_travels() {
    let server = start();
    let alice = alice(&server);
    server.run(HERE, "fill -3 199 -9 3 199 50 stone");
    server.run(HERE, "fill -3 200 5 3 205 6 stone");
    server.run(HERE, "fill -3 200 40 3 210 40 stone");
    server.run(HERE, "item replace entity Alice weapon.mainhand with compass 9");
    let back = |mode: &str| {
        server.run(HERE, &format!("gamemode {mode} Alice"));
        server.run(HERE, "tp Alice 0.5 200 -5.5 0 0");
        // Real clients do not click within the same tick as something else either.
        server.tick(5);
    };
    let here = || alice.state().position.block();
    for mode in ["creative", "survival"] {
        // Within reach, where the button would break the block.
        back(mode);
        server.run(HERE, "tp Alice 0.5 200 3.5 0 0");
        server.tick(5);
        alice.break_block(at(0, 201, 5));
        assert_eq!(here(), at(0, 206, 5), "{mode}");
        is(&server, at(0, 201, 5), "stone");
        // From afar.
        back(mode);
        alice.left_click();
        server.settle();
        assert_eq!(here(), at(0, 206, 5), "{mode}");
        // To the ground behind the wall.
        back(mode);
        std::thread::sleep(std::time::Duration::from_millis(100));
        alice.use_item();
        server.settle();
        assert_eq!(here(), at(0, 200, 7), "{mode}");
    }
    back("creative");
    // Throwing something swings the arm as well.
    alice.drop_item();
    alice.left_click();
    server.settle();
    assert_eq!(here(), at(0, 200, -6));

    // Not further than 50 blocks.
    alice.look(180.0, 0.0);
    server.run(HERE, "setblock 0 201 -58 stone");
    server.tick(5);
    alice.messages();
    alice.left_click();
    server.settle();
    alice.expect("no block in sight");

    back("creative");
    ask(&server, &alice, "tool none", "ordinary");
    alice.left_click();
    server.settle();
    assert_eq!(here(), at(0, 200, -6));
    ask(&server, &alice, "//wand -n", "Left click jumps");
    alice.left_click();
    server.settle();
    assert_eq!(here(), at(0, 206, 5));

    // Without the permission it is an ordinary one.
    back("creative");
    server.console("rank revoke Alice admin");
    alice.left_click();
    server.settle();
    assert_eq!(here(), at(0, 200, -6));
}

#[test]
fn edits_outlive_the_server() {
    let server = start();
    {
        let alice = alice(&server);
        select(&server, &alice, "-30,150,-30", "30,180,30");
        ask(&server, &alice, "//set 50%stone,50%chest", "changed");
        ask(&server, &alice, "//set gold_block", "115,351 blocks changed");
        ask(&server, &alice, "//setbiome desert", "changed");
        server.run(HERE, "setblock 0 160 0 dirt");
    }
    server.settle();
    server.restart();
    let alice = server.join("Alice");
    server.run(HERE, "tp Alice 0.5 200 0.5 0 0");
    server.tick(5);
    is(&server, at(-30, 150, -30), "gold_block");
    is(&server, at(30, 180, 30), "gold_block");
    is(&server, at(0, 160, 0), "dirt");
    ask(&server, &alice, "biomeinfo -p", "plains");
    server.run(HERE, "tp Alice 0.5 181 0.5 0 0");
    server.tick(5);
    ask(&server, &alice, "biomeinfo -p", "desert");
}

#[test]
fn light_follows_the_blocks() {
    let server = start();
    let alice = alice(&server);
    // As masks see it.
    let light = |x: i32, y: i32, z: i32| {
        select(&server, &alice, &format!("{x},{y},{z}"), &format!("{x},{y},{z}"));
        (0..16).find(|l| ask(&server, &alice, &format!("//count #light[{l}][{l}]"), "block") == "1 block")
    };
    select(&server, &alice, "-20,150,-20", "20,170,20");
    ask(&server, &alice, "//faces stone", "changed");
    server.settle();
    assert_eq!(light(0, 160, 0), Some(0), "a closed box is dark");
    select(&server, &alice, "-20,150,-20", "20,170,20");
    ask(&server, &alice, "//center glowstone", "changed");
    server.settle();
    assert_eq!([light(0, 158, 0), light(3, 160, 0)], [Some(13), Some(12)], "and glowstone lights it");
    ask(&server, &alice, "//undo 2", "undone");
    server.settle();
    assert_eq!(light(0, 160, 0), Some(15), "the sun shines in the open");
}

#[test]
fn other_plugins_join_in() {
    let probe = Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/probe"));
    let server = TestServer::new().instance(HERE).plugin(worldedit()).plugin(probe).start();
    let alice = alice(&server);
    ask(&server, &alice, "probe meadow", "nothing selected");
    select(&server, &alice, "9,150,0", "0,150,9");
    ask(&server, &alice, "probe meadow", "100 blocks changed");
    ask(&server, &alice, "probe fence =x<5", "undo 1");
    ask(&server, &alice, "//set stone", "50 blocks changed");
    ask(&server, &alice, "//gmask grass_block", "keep to this mask");
    ask(&server, &alice, "//set dirt", "0 blocks changed");
    ask(&server, &alice, "probe fence", "undo 2");
    ask(&server, &alice, "//undo 9", "2 edits undone");

    // A plugin has sessions of its own.
    assert_eq!(ask(&server, &alice, "probe edit", "edits"), "edits 50000 true true 179 1");
    ask(&server, &alice, "probe edit", "edits ");
    ask(&server, &alice, "//undo", "nothing left to undo");
}

#[test]
fn it_completes_lines() {
    let server = start();
    let alice = alice(&server);
    let has = |line: &str, all: &[&str]| {
        let found = alice.suggest(line);
        assert!(all.iter().all(|a| found.iter().any(|f| f == a)), "{line}: {found:?}");
    };
    has("//set sto", &["stone", "stone_bricks"]);
    has("//set 50%stone,30%dio", &["50%stone,30%diorite"]);
    has("//replace !oak_l", &["!oak_log"]);
    has("//replace stone #cl", &["#clipboard"]);
    has("//set stone -", &["-m"]);
    has("//setbiome des", &["desert"]);
    has("//stack 3 no", &["north"]);
    has("brush sp", &["sphere", "splatter", "spline"]);
    has("brush sphere diamond_b", &["diamond_block"]);
    has("//schem ", &["save", "load"]);
}

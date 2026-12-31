//! Plays The Bridge in `examples/thebridge`: from the lobby through the queue into an arena, and back again.

use atomic_test::{BlockPos, Click, GameMode, Player, Plugin, Server, TestServer, World};
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The example as it comes, with the plugin in its folder, but without the login in front of it.
fn example(change: impl Fn(&Path)) -> (Server, Folder) {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("atomic-thebridge-{}-{count}", std::process::id()));
    copy(&repository().join("examples/thebridge"), &root);
    std::fs::create_dir_all(root.join("plugins")).unwrap();
    let _ = Plugin::build(repository().join("plugins/thebridge"));
    let built = repository().join("plugins/target/wasm32-unknown-unknown/release/thebridge.wasm");
    std::fs::copy(built, root.join("plugins/thebridge.wasm")).unwrap();
    edit(&root, "entry_service = \"auth\"", "entry_service = \"lobby\"");
    edit(&root, "plugins = [\"auth\", \"thebridge\"]", "plugins = [\"thebridge\"]");
    let text = std::fs::read_to_string(root.join("network.toml")).unwrap();
    let (begin, end) = (text.find("[plugin.auth.config]").unwrap(), text.find("[plugin.thebridge.config]").unwrap());
    edit(&root, &text[begin..end], "");
    change(&root);
    (TestServer::new().root(&root).start(), Folder(root))
}

fn edit(root: &Path, from: &str, to: &str) {
    let path = root.join("network.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{from}");
    std::fs::write(&path, text.replace(from, to)).unwrap();
}

fn arena() -> World {
    World::named("arena").unwrap()
}

#[track_caller]
fn has(player: &Player, slot: usize, id: &str) {
    let item = player.state().inventory[slot].clone();
    assert!(item.as_ref().is_some_and(|i| i.is(id)), "{} should have {id} in slot {slot}, but has {item:?}", player.name);
}

/// Put somebody anywhere in the arena.
#[track_caller]
fn put(server: &Server, player: &Player, x: f64, y: f64, z: f64) {
    let line = format!("execute in atomicmc:arena run tp {} {x} {y} {z}", player.name);
    assert!(server.run(&player.instance(), &line), "{line}");
    server.tick(2);
}

/// Two players in an arena, red first, with the cages just open.
#[track_caller]
fn begin<'a>(server: &Server, a: Player<'a>, b: Player<'a>) -> (Player<'a>, Player<'a>) {
    a.command("play");
    b.command("play");
    server.settle();
    let address = a.instance();
    assert!(address.starts_with("bridge/solo-"), "{address}");
    assert_eq!(b.instance(), address);
    server.tick(4);
    let red = a.state().count("red_terracotta") > 0;
    let (red, blue) = if red { (a, b) } else { (b, a) };
    // Both stand in glass, and nothing gets them out before it is time.
    let at = red.state().position;
    assert_eq!((at.world, at.block()), (arena(), BlockPos::new(-38, 97, 0)), "{at:?}");
    assert_eq!(blue.state().position.block(), BlockPos::new(38, 97, 0));
    assert!(server.block_in(&address, arena(), BlockPos::new(-38, 96, 0)).is("red_stained_glass"));
    server.tick(110);
    assert!(server.block_in(&address, arena(), BlockPos::new(-38, 96, 0)).is_air());
    red.expect("GO!");
    (red, blue)
}

const RED_GOAL: [f64; 3] = [-27.5, 81.0, 0.5];
const BLUE_GOAL: [f64; 3] = [28.5, 81.0, 0.5];

/// Jump into a goal, and wait until the next round has begun.
#[track_caller]
fn score(server: &Server, who: &Player, [x, y, z]: [f64; 3]) {
    put(server, who, x, y, z);
    server.tick(115);
}

#[test]
fn a_whole_match_from_the_lobby_and_back() {
    let (server, folder) = example(|_| {});
    let alice = server.join("Alice");
    server.tick(25);
    let state = alice.state();
    assert_eq!((state.position.world, state.position.block()), (World::named("lobby").unwrap(), BlockPos::new(0, 85, 8)));
    assert_eq!((state.gamemode, state.level), (GameMode::Adventure, 1));
    has(&alice, 0, "compass");
    let bar = alice.state().sidebar.unwrap();
    assert!(bar.title == "THE BRIDGE" && bar.lines.iter().any(|l| l.contains("0/100 EXP")), "{bar:?}");

    // With the compass into the queue, and out of it again.
    alice.hold(0);
    alice.use_item();
    let menu = alice.state().menu.expect("the compass opens a menu");
    alice.messages();
    alice.click(menu.find("The Bridge Solo").unwrap());
    server.tick(21);
    alice.expect("Waiting for players 1/2");
    has(&alice, 8, "red_dye");
    alice.hold(8);
    alice.use_item();
    alice.expect("You left the queue");
    server.tick(21);
    assert!(!alice.heard("Waiting for players") && alice.state().inventory[8].is_none());

    // The one in the gate does the same.
    let bob = server.join("Bob");
    server.tick(5);
    assert!(server.run("lobby/main", "execute in atomicmc:lobby run tp Bob 0.5 85 -6.5"));
    server.tick(10);
    let npc = bob.figure("The Bridge Solo");
    bob.messages();
    bob.click_figure(&npc, Click::Right);
    server.tick(21);
    bob.expect("Waiting for players 1/2");
    assert!(bob.figure("The Bridge Solo").lines.iter().any(|l| l.contains("1 waiting, 0 playing")));

    // Everybody can chat, with a rank and without one.
    bob.chat("hello");
    alice.expect("[1✫] Bob: hello");
    for line in ["rank create vip", "rank prefix set vip \"&6[VIP] \"", "rank grant Bob vip"] {
        server.console(line);
    }
    bob.chat("hello");
    alice.expect("[1✫] [VIP] Bob: hello");
    server.console("rank revoke Bob vip");

    let (red, blue) = begin(&server, alice, bob);
    let at = red.instance();
    assert_eq!(red.state().gamemode, GameMode::Survival);
    assert_eq!((red.state().count("red_terracotta"), red.state().count("golden_apple")), (128, 8));
    for (slot, id) in [(0, "iron_sword"), (1, "bow"), (2, "diamond_pickaxe"), (3, "red_terracotta"), (8, "arrow"), (38, "leather_chestplate")] {
        has(&red, slot, id);
    }
    has(&blue, 3, "blue_terracotta");

    // Blocks: on the bridge, but not at the goals. What belongs to the island stays.
    put(&server, &red, 0.5, 85.0, 0.5);
    red.hold(3);
    red.use_block(BlockPos::new(2, 84, 0));
    server.tick(1);
    assert!(server.block_in(&at, arena(), BlockPos::new(2, 85, 0)).is("red_terracotta"));
    red.hold(2);
    red.break_block(BlockPos::new(2, 85, 0));
    red.break_block(BlockPos::new(2, 84, 0));
    assert!(server.block_in(&at, arena(), BlockPos::new(2, 84, 0)).is_air());
    assert_eq!(red.state().count("blue_terracotta"), 0, "nothing is dropped");
    put(&server, &red, 25.5, 85.0, 3.5);
    red.hold(3);
    red.messages();
    red.use_block(BlockPos::new(26, 84, 4));
    red.expect("You can't place blocks here");
    red.break_block(BlockPos::new(26, 84, 4));
    red.expect("You can't break this");

    // A fight. Nobody sees the screen of the dead.
    put(&server, &red, 0.5, 85.0, 0.5);
    put(&server, &blue, 1.5, 85.0, 0.5);
    red.hold(0);
    let me = |p: &Player| server.entities(&at).into_iter().find(|e| e.player.as_ref().is_some_and(|q| q.name == p.name)).unwrap();
    red.attack(&me(&blue));
    server.tick(1);
    let hurt = blue.state().health;
    assert!(hurt < 20.0 && hurt > 10.0, "{hurt}");
    blue.hold(5);
    blue.use_item();
    server.tick(34);
    assert!(blue.state().health == 20.0 && blue.state().count("golden_apple") == 7, "an apple heals at once: {:?}", blue.state());
    blue.messages();
    for _ in 0..12 {
        if blue.state().position.x > 30.0 {
            break;
        }
        put(&server, &blue, 1.5, 85.0, 0.5);
        red.attack(&me(&blue));
        server.tick(12);
    }
    blue.expect(&format!("{} was killed by {}", blue.name, red.name));
    let state = blue.state();
    assert_eq!((state.health, state.position.block(), state.count("golden_apple")), (20.0, BlockPos::new(38, 89, 0), 8));

    // Who is hit and falls counts for the other one. Falling alone counts for nobody.
    put(&server, &blue, 1.5, 85.0, 0.5);
    red.attack(&me(&blue));
    server.tick(1);
    blue.messages();
    put(&server, &blue, 5.5, 65.0, 0.5);
    blue.expect(&format!("{} was knocked into the void by {}", blue.name, red.name));
    put(&server, &blue, 5.5, 65.0, 0.5);
    blue.expect("fell into the void");
    put(&server, &blue, 28.5, 81.0, 0.5);
    blue.expect("jumped into their own goal");
    let bar = red.state().sidebar.unwrap();
    assert!(bar.lines.iter().any(|l| l == "Kills: 2"), "{bar:?}");

    // The bow keeps its arrow and needs a while.
    let arrows = || server.entities(&at).iter().filter(|e| e.is("arrow")).count();
    let shoot = || {
        red.use_item();
        server.tick(22);
        red.release_item();
        server.tick(1);
    };
    red.hold(1);
    red.look(-90.0, -40.0);
    shoot();
    assert_eq!((arrows(), red.state().count("arrow")), (1, 1));
    shoot();
    assert_eq!(arrows(), 1, "too early");
    server.tick(50);
    shoot();
    assert_eq!(arrows(), 2);

    // Five goals. Whatever was built or broken stays between the rounds, and arrows do not.
    red.messages();
    score(&server, &red, BLUE_GOAL);
    let said: Vec<String> = red.messages().into_iter().map(|m| m.text).collect();
    assert!(said.iter().any(|s| s.starts_with(&format!("  {} (", red.name)) && s.ends_with("scored! (1st goal)")), "{said:#?}");
    assert!(said.iter().any(|s| s == "Cages open in 3"), "{said:#?}");
    assert_eq!(arrows(), 0);
    assert!(server.block_in(&at, arena(), BlockPos::new(2, 84, 0)).is_air());
    score(&server, &blue, RED_GOAL);
    let bar = red.state().sidebar.unwrap();
    assert!(bar.lines.iter().any(|l| l.starts_with("[R] ●")) && bar.lines.iter().any(|l| l == "Goals: 1"), "{bar:?}");
    for _ in 0..4 {
        score(&server, &red, BLUE_GOAL);
    }
    let said: Vec<String> = red.messages().into_iter().map(|m| m.text).collect();
    for part in ["VICTORY!", "THE BRIDGE SOLO  5 - 1", "+185 EXP", "LEVEL UP! [1✫] → [2✫]"] {
        assert!(said.iter().any(|s| s.contains(part)), "{part} is missing in {said:#?}");
    }
    // Nobody stays down in a goal, also when they jump in once more.
    assert_eq!(red.state().position.block(), BlockPos::new(-38, 89, 0));
    let [x, y, z] = BLUE_GOAL;
    put(&server, &red, x, y, z);
    assert_eq!(red.state().position.block(), BlockPos::new(-38, 89, 0));
    let said: Vec<String> = blue.messages().into_iter().map(|m| m.text).collect();
    assert!(said.iter().any(|s| s == "DEFEAT") && said.iter().any(|s| s.contains("+40 EXP")), "{said:#?}");

    // One wants to play again, the other one is sent back after a while. Then the arena is gone.
    red.hold(3);
    red.use_item();
    server.settle();
    assert_eq!((red.instance().as_str(), red.state().level), ("lobby/main", 2));
    server.tick(21);
    red.expect("Waiting for players 1/2");
    server.tick(150);
    server.settle();
    assert_eq!(blue.instance(), "lobby/main");
    server.settle();
    assert!(!folder.0.join("runtime").join(&at).exists() && !blue.suggest("/instance ").contains(&at));

    // Everybody sees it.
    server.tick(45);
    let board = blue.figure("LEADERBOARD");
    assert!(board.lines.iter().any(|l| l.contains(&format!("1. {} - 2✫", red.name))), "{board:?}");
    red.messages();
    red.command("bridge stats");
    red.expect("Wins: 1 (0 lost, 0 drawn)");
    red.chat("gg");
    server.tick(1);
    blue.expect(&format!("[2✫] {}: gg", red.name));

    // It is still there after a restart. The queue is not.
    let (red, blue) = (red.name.clone(), blue.name.clone());
    server.tick(40);
    server.restart();
    let (red, blue) = (server.join(&red), server.join(&blue));
    server.tick(45);
    assert_eq!(red.state().level, 2);
    assert!(blue.figure("LEADERBOARD").lines.iter().any(|l| l.contains("- 2✫")) && !red.heard("Waiting for players"));
}

#[test]
fn whoever_leaves_loses_and_whoever_comes_can_watch() {
    let (server, folder) = example(|_| {});
    let carol = server.join("Carol");
    let (red, blue) = begin(&server, server.join("Alice"), server.join("Bob"));
    let at = red.instance();

    // Without a name, `bridge` is the match that goes on.
    carol.command("instance bridge");
    server.settle();
    assert_eq!((carol.instance(), carol.state().gamemode), (at.clone(), GameMode::Spectator));
    carol.expect("You are watching");
    carol.command("leave");
    server.settle();
    assert_eq!(carol.instance(), "lobby/main");
    carol.command("bridge watch");
    let menu = carol.state().menu.expect("a list of matches");
    carol.click(menu.find("ender_eye").unwrap());
    server.settle();
    assert_eq!(carol.instance(), at);

    red.messages();
    let gone = blue.name.clone();
    blue.leave();
    server.tick(5);
    let said: Vec<String> = red.messages().into_iter().map(|m| m.text).collect();
    assert!(said.iter().any(|s| s == &format!("{gone} left the match")) && said.iter().any(|s| s == "VICTORY!"), "{said:#?}");
    assert!(said.iter().any(|s| s.contains("+100 EXP")), "{said:#?}");
    // Everybody is gone before the time is over.
    red.leave();
    carol.command("leave");
    server.settle();
    server.tick(30);
    server.settle();
    assert!(!folder.0.join("runtime").join(&at).exists());
    carol.command("bridge stats Alice");
    carol.command("bridge stats Bob");
    let said: Vec<String> = carol.messages().into_iter().map(|m| m.text).collect();
    assert!(said.iter().any(|s| s == "Wins: 1 (0 lost, 0 drawn)") && said.iter().any(|s| s == "Wins: 0 (1 lost, 0 drawn)"), "{said:#?}");
}

#[test]
fn the_queue_is_one_for_all_lobbies_and_makes_as_many_arenas_as_it_needs() {
    let (server, _folder) = example(|root| {
        edit(root, "max_arenas = 50", "max_arenas = 2");
        let service = root.join("services/lobby");
        copy(&service.join("instances/main"), &service.join("instances/other"));
        std::fs::write(service.join("service.toml"), "routing = \"fewest_players\"\n").unwrap();
    });
    let players: Vec<Player> = (0..6).map(|i| server.join(&format!("P{i}"))).collect();
    let lobbies: Vec<String> = players.iter().map(Player::instance).collect();
    assert_eq!(lobbies.iter().filter(|l| *l == "lobby/other").count(), 3, "{lobbies:?}");
    for p in &players {
        p.command("play");
        server.tick(1);
    }
    server.settle();
    let places: Vec<String> = players.iter().map(Player::instance).collect();
    let arenas = places.iter().filter(|p| p.starts_with("bridge/")).count();
    assert_eq!(arenas, 4, "two arenas are all there may be: {places:?}");
    assert_eq!((&places[0], &places[2]), (&places[1], &places[3]), "first come, first served");
    assert_ne!(places[0], places[2]);
    let mut maps: Vec<String> = [0, 2].map(|i| players[i].state().sidebar.unwrap().lines.into_iter().find(|l| l.starts_with("Map")).unwrap()).into();
    maps.sort();
    assert_eq!(maps, ["Map: Ember", "Map: Skyreach"]);
    server.tick(21);
    players[4].expect("All arenas are taken. You are number 1");

    // As soon as one is free, it goes on.
    players[0].command("leave");
    players[1].command("leave");
    server.settle();
    server.tick(30);
    server.settle();
    server.tick(30);
    server.settle();
    let places: Vec<String> = players.iter().map(Player::instance).collect();
    assert!(places[4].starts_with("bridge/") && places[4] == places[5], "{places:?}");
}

#[test]
fn nobody_waits_forever_for_somebody_who_is_gone() {
    let (server, folder) = example(|_| {});
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    // Out of the queue with the connection.
    bob.command("play");
    bob.leave();
    alice.command("play");
    server.settle();
    server.tick(25);
    assert_eq!(alice.instance(), "lobby/main");
    alice.expect("Waiting for players 1/2");

    // Gone on the way into the arena.
    let bob = server.join("Bob");
    bob.command("play");
    bob.leave();
    server.settle();
    server.tick(260);
    server.settle();
    server.tick(30);
    assert_eq!(alice.instance(), "lobby/main");
    alice.expect("The other player did not come");
    server.tick(21);
    alice.expect("Waiting for players 1/2");
    let runtime = folder.0.join("runtime/bridge");
    server.wait_until("the arena is gone", || std::fs::read_dir(&runtime).map_or(0, |d| d.count()) == 0);
}

#[test]
fn an_admin_looks_at_a_map_alone_and_a_reload_does_not_end_a_match() {
    let (server, _folder) = example(|_| {});
    let alice = server.join("Alice");
    alice.command("bridge test ember");
    server.settle();
    assert_eq!(alice.instance(), "lobby/main", "not for everybody");
    server.console("rank grant Alice admin");
    alice.command("bridge test ember");
    server.settle();
    server.tick(115);
    assert!(alice.state().sidebar.unwrap().lines.iter().any(|l| l == "Map: Ember"));
    for _ in 0..5 {
        score(&server, &alice, BLUE_GOAL);
    }
    alice.expect("VICTORY!");
    alice.command("leave");
    server.settle();
    alice.command("bridge stats");
    alice.expect("Wins: 0");

    let (red, blue) = begin(&server, alice, server.join("Bob"));
    score(&server, &red, BLUE_GOAL);
    server.console("plugins reload thebridge");
    server.tick(10);
    let bar = red.state().sidebar.unwrap();
    assert!(bar.lines.iter().any(|l| l.starts_with("[R] ●")), "{bar:?}");
    server.tick(115);
    for _ in 0..4 {
        score(&server, &red, BLUE_GOAL);
    }
    red.expect("VICTORY!");
    blue.expect("DEFEAT");
}

/// The lines of `/bridge stats`.
fn stats(player: &Player) -> Vec<String> {
    player.messages();
    player.command("bridge stats");
    player.messages().into_iter().map(|m| m.text).collect()
}

#[test]
fn a_reload_neither_takes_nor_gives_anything_twice() {
    let (server, folder) = example(|_| {});
    let (red, blue) = begin(&server, server.join("Alice"), server.join("Bob"));
    let at = red.instance();
    // Three goals and a kill, and then the plugin is loaded anew.
    put(&server, &red, 0.5, 85.0, 0.5);
    put(&server, &blue, 1.5, 85.0, 0.5);
    let victim = server.entities(&at).into_iter().find(|e| e.player.as_ref().is_some_and(|p| p.name == blue.name)).unwrap();
    red.hold(0);
    red.attack(&victim);
    server.tick(1);
    put(&server, &blue, 5.5, 65.0, 0.5);
    for _ in 0..3 {
        score(&server, &red, BLUE_GOAL);
    }
    server.console("plugins reload thebridge");
    server.tick(125);
    let bar = red.state().sidebar.unwrap();
    assert!(bar.lines.iter().any(|l| l == "Goals: 3") && bar.lines.iter().any(|l| l == "Kills: 1"), "{bar:?}");
    score(&server, &red, BLUE_GOAL);
    red.messages();
    let [x, y, z] = BLUE_GOAL;
    put(&server, &red, x, y, z);
    let said: Vec<String> = red.messages().into_iter().map(|m| m.text).collect();
    // 100 for the win, 5 goals and a kill.
    assert!(said.iter().any(|s| s.contains("+180 EXP")), "{said:#?}");

    // Once more, after the end. Nothing begins again: everybody goes back, and the arena is gone.
    server.console("plugins reload thebridge");
    server.settle();
    server.tick(5);
    server.settle();
    assert_eq!((red.instance().as_str(), blue.instance().as_str()), ("lobby/main", "lobby/main"));
    server.wait_until("the arena is gone", || !folder.0.join("runtime").join(&at).exists());
    let (won, lost) = (stats(&red), stats(&blue));
    for (said, part) in [(&won, "Wins: 1 (0 lost, 0 drawn)"), (&won, "80/255 EXP"), (&won, "Goals: 5"), (&lost, "Wins: 0 (1 lost, 0 drawn)")] {
        assert!(said.iter().any(|s| s.contains(part)), "{part} is missing in {said:#?}");
    }
}

#[test]
fn a_new_round_begins_in_the_cage_for_everybody() {
    let (server, _folder) = example(|_| {});
    let (red, blue) = begin(&server, server.join("Alice"), server.join("Bob"));
    let at = red.instance();
    let go = |who: &Player, [x, y, z]: [f64; 3]| assert!(server.run(&at, &format!("execute in atomicmc:arena run tp {} {x} {y} {z}", who.name)));
    let (red_cage, blue_cage) = (BlockPos::new(-38, 97, 0), BlockPos::new(38, 97, 0));
    // One scores, and the other one falls in the same tick.
    let below = [5.5, 60.0, 0.5];
    for (scores, falls) in [(&red, &blue), (&blue, &red)] {
        go(scores, if scores.name == red.name { BLUE_GOAL } else { RED_GOAL });
        go(falls, below);
        server.tick(3);
        assert_eq!((red.state().position.block(), blue.state().position.block()), (red_cage, blue_cage), "{} fell", falls.name);
        server.tick(115);
    }
    // Both score in the same tick. One of them counts.
    go(&red, BLUE_GOAL);
    go(&blue, RED_GOAL);
    server.tick(3);
    assert_eq!((red.state().position.block(), blue.state().position.block()), (red_cage, blue_cage));
    let bar = red.state().sidebar.unwrap();
    assert_eq!(bar.lines.iter().filter(|l| l.starts_with("[R] ●") || l.starts_with("[B] ●")).count(), 2, "{bar:?}");
}

#[test]
fn nobody_gets_a_second_match_while_the_first_one_is_made() {
    let (server, _folder) = example(|_| {});
    let (alice, bob, carol) = (server.join("Alice"), server.join("Bob"), server.join("Carol"));
    alice.command("play");
    bob.command("play");
    alice.command("play");
    alice.command("play");
    carol.command("play");
    server.settle();
    server.tick(25);
    server.settle();
    assert!(alice.instance().starts_with("bridge/") && alice.instance() == bob.instance(), "{} {}", alice.instance(), bob.instance());
    assert_eq!(carol.instance(), "lobby/main");
    carol.expect("Waiting for players 1/2");
    // Whoever is called back may queue again at once.
    bob.leave();
    server.settle();
    alice.command("play");
    server.settle();
    server.tick(25);
    server.settle();
    assert!(alice.instance().starts_with("bridge/") && alice.instance() == carol.instance(), "{} {}", alice.instance(), carol.instance());
}

#[test]
fn a_hotbar_only_has_to_be_put_in_order_once() {
    let (server, _folder) = example(|_| {});
    let (red, blue) = begin(&server, server.join("Alice"), server.join("Bob"));
    // The sword and the blocks change places: take one, click the other one, put it back.
    for slot in [36, 39, 36] {
        red.click(slot);
    }
    server.tick(1);
    has(&red, 0, "red_terracotta");
    has(&red, 3, "iron_sword");
    put(&server, &red, 0.5, 60.0, 5.5);
    has(&red, 0, "red_terracotta");
    has(&red, 3, "iron_sword");
    assert_eq!(red.state().count("red_terracotta"), 128);

    // Also in the next match.
    let name = red.name.clone();
    red.command("leave");
    server.settle();
    blue.command("leave");
    server.settle();
    server.tick(30);
    server.settle();
    let (red, blue) = begin(&server, red, blue);
    let again = if red.name == name { red } else { blue };
    has(&again, 3, "iron_sword");
}

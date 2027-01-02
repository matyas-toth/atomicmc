//! Resource packs, rigs, dialogs, boss bars, files and keys, on the real server.

use atomic_test::{Click, FigureKind, Player, Plugin, TestServer};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpStream;

fn probe() -> Plugin {
    Plugin::build(concat!(env!("CARGO_MANIFEST_DIR"), "/probe"))
}

#[track_caller]
fn said(p: &Player, line: &str) -> Vec<String> {
    p.messages();
    p.command(line);
    p.messages().into_iter().map(|m| m.text).collect()
}

/// What a client would download: status and body.
fn get(url: &str) -> (String, Vec<u8>) {
    let (host, path) = url.strip_prefix("http://").and_then(|u| u.split_once('/')).expect("an address");
    let mut s = TcpStream::connect(host).unwrap();
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").expect("a head") + 4;
    (String::from_utf8_lossy(&all[..end]).lines().next().unwrap_or_default().into(), all.split_off(end))
}

#[test]
fn a_pack_is_put_together_and_handed_out() {
    let server = TestServer::new()
        .instance("lobby/main")
        .instance("survival/main")
        .write("packs/a/assets/probe/lang/en_us.json", "{\"a\": \"1\"}")
        .write("packs/b/assets/probe/lang/en_us.json", "{\"b\": \"2\"}")
        .write("packs/b/assets/probe/texts/hello.txt", "hello")
        .plugin(probe())
        .start();
    let alice = server.join("Alice");
    let url = alice.state().resource_pack.expect("a pack");
    let (status, zip) = get(&url);
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(zip.starts_with(b"PK") && zip.windows(28).any(|w| w == b"assets/probe/texts/hello.txt"));
    let root = url.split("/pack/").next().unwrap();
    assert_eq!(get(&format!("{root}/pack.zip")).1, zip, "the same file under an address people can know");
    assert!(get(&format!("{root}/network.toml")).0.contains("404"), "nothing else is there");
    let said = said(&alice, "probe pack");
    assert!(said.iter().any(|m| m == "pack true") && said.iter().any(|m| m == "\u{e000}"), "{said:?}");

    // Another Instance has the same one, so nobody is asked twice.
    alice.command("instance survival");
    server.wait_until("Alice is there", || {
        server.settle();
        alice.instance() == "survival/main"
    });
    assert_eq!(alice.state().resource_pack.as_deref(), Some(url.as_str()));
}

#[test]
fn without_packs_nothing_is_offered() {
    let server = TestServer::new().plugin(probe()).start();
    let alice = server.join("Alice");
    assert_eq!(alice.state().resource_pack, None);
    assert!(said(&alice, "probe pack").contains(&"pack false".to_string()));
}

#[test]
fn rigs_move_and_can_be_clicked() {
    let server = TestServer::new().plugin(probe()).start();
    let (alice, bob) = (server.join("Alice"), server.join("Bob"));
    let said = said(&alice, "probe rig");
    assert!(
        said.iter().any(|m| m == "ok rig") && said.iter().any(|m| m.contains("has to come before")),
        "a parent that is not there is a mistake: {said:?}"
    );
    server.tick(6);
    for p in [&alice, &bob] {
        let rig = p.figures().into_iter().find(|f| f.kind == FigureKind::Rig).expect("everybody sees it");
        assert_eq!(rig.spawned, 1);
    }
    let rig = || alice.figures().into_iter().find(|f| f.kind == FigureKind::Rig).expect("a rig");
    alice.click_figure(&rig(), Click::Right);
    server.tick(1);
    alice.expect("blub");
    alice.command("probe glide 3.5");
    server.tick(25);
    let now = rig();
    assert_eq!((now.position.x, now.spawned), (3.5, 1), "it went there without being made anew");
    alice.command("probe unrig");
    server.tick(6);
    assert!(alice.figures().is_empty() && bob.figures().is_empty());
}

#[test]
fn bars_and_dialogs() {
    let server = TestServer::new().plugin(probe()).start();
    let alice = server.join("Alice");
    alice.command("probe bar 0.5");
    alice.command("probe bar 0.25");
    let bars = alice.state().bars;
    assert_eq!((bars.len(), bars[0].title.as_str(), bars[0].progress), (1, "Storm", 0.25));
    alice.command("probe bar");
    assert!(alice.state().bars.is_empty());

    alice.command("probe ask");
    let d = alice.state().dialog.expect("a window");
    assert_eq!(
        (d.title.as_str(), d.buttons.as_slice()),
        ("Name your boat", ["Done".to_string(), "Never mind".into()].as_slice())
    );
    alice.press("Done", json!({ "name": "Nemo", "flag": false, "sail": "red", "speed": 7 }));
    server.tick(1);
    alice.expect("Nemo false red 7");
    assert!(alice.state().dialog.is_none());
    alice.command("probe ask");
    alice.command("probe unask");
    assert!(alice.state().dialog.is_none());

    // What the window does not offer is no answer, and what is left out is as it was.
    for wrong in [json!({ "sail": "gold" }), json!({ "speed": 99 }), json!({ "name": "a".repeat(21) }), json!({ "flag": "yes" })] {
        alice.command("probe ask");
        alice.messages();
        alice.press("Done", wrong.clone());
        server.tick(2);
        assert!(!alice.messages().iter().any(|m| m.kind == "chat"), "{wrong}");
    }
    alice.command("probe ask");
    alice.press("Done", json!({ "name": "Dory", "nonsense": 1 }));
    server.tick(1);
    alice.expect("Dory true blue 3");
}

#[test]
fn files_of_a_plugin() {
    let server = TestServer::new()
        .plugin(probe())
        .write("plugins/probe/hello.txt", "Hello there")
        .write("plugins/probe/fish/carp.toml", "price = 5\n")
        .write("plugins/probe/fish/bad.toml", "price = \"a lot\"\n")
        .start();
    let alice = server.join("Alice");
    let said = said(&alice, "probe files");
    assert_eq!(said[0], "ok [\"fish/bad.toml\", \"fish/carp.toml\", \"hello.txt\"]");
    assert_eq!(said[1], "ok \"Hello there\"");
    assert_eq!(said[2], "ok Fish { price: 5 }");
    assert!(said[3].starts_with("error Invalid: fish/bad.toml: "), "{}", said[3]);
    assert!(said[4].starts_with("error Gone"), "nothing outside its folder: {}", said[4]);
}

#[test]
fn keys_and_commands_elsewhere() {
    let server = TestServer::new().plugin(probe()).start();
    let alice = server.join("Alice");
    alice.command("probe log");
    alice.messages();
    alice.keys(&["forward", "jump"]);
    alice.keys(&[]);
    server.tick(1);
    let said = said(&alice, "probe log");
    let keys: Vec<&String> = said.iter().filter(|l| l.starts_with("PlayerInput")).collect();
    assert_eq!(keys.len(), 2, "{said:?}");
    assert!(keys[0].contains("forward: true") && keys[0].contains("jump: true") && keys[0].contains("sneak: false"));

    server.console("perm user allow Alice probe.keys");
    server.tick(2);
    server.run("survival/main", "item replace entity Alice weapon.offhand with stone");
    alice.swap_hands();
    server.tick(1);
    alice.expect("pressed F");
    assert!(alice.state().inventory[40].as_ref().is_some_and(|i| i.is("stone")), "nothing was swapped");

    // In the Nether, though nobody is there.
    alice.command("probe elsewhere execute if dimension minecraft:the_nether");
    alice.expect("success: true");
}

//! Keeps `docs/sdk` honest: every example compiles, and everything the SDK has is in the reference.
//!
//! Examples in Markdown say after `rust,` what surrounds them:
//! - nothing: a whole file
//! - `setup`: inside `fn setup(app: &mut App) -> Result<()>`
//! - `handler`: inside a function that has `player: &Player` and gives back `Result<()>`
//! - `test`: a whole file of tests with `atomic_test`

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    // Cargo does not like the long form of paths on Windows.
    PathBuf::from(here.display().to_string().trim_start_matches(r"\\?\"))
}

fn read(path: &str) -> String {
    let path = repository().join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace("\r\n", "\n")
}

struct Example {
    place: String,
    language: String,
    surroundings: String,
    text: String,
}

fn examples() -> Vec<Example> {
    let mut all = Vec::new();
    let mut files: Vec<String> = ["docs/README.md", "docs/plugins.md", "docs/permissions.md", "docs/example-network.md"].map(String::from).to_vec();
    for entry in std::fs::read_dir(repository().join("docs/sdk")).unwrap().map(Result::unwrap) {
        let name = entry.file_name().into_string().unwrap();
        files.extend(name.ends_with(".md").then(|| format!("docs/sdk/{name}")));
    }
    for file in files {
        let mut open: Option<Example> = None;
        for (number, line) in read(&file).lines().enumerate() {
            match (&mut open, line.strip_prefix("```")) {
                (None, Some(info)) => {
                    let (language, surroundings) = info.split_once(',').unwrap_or((info, ""));
                    let place = format!("{file}:{}", number + 1);
                    open = Some(Example { place, language: language.into(), surroundings: surroundings.into(), text: String::new() });
                }
                (Some(_), Some("")) => all.extend(open.take()),
                (Some(e), _) => {
                    e.text += line;
                    e.text.push('\n');
                }
                (None, None) => {}
            }
        }
        assert!(open.is_none(), "{file}: a code block has no end");
    }
    all
}

#[test]
fn every_example_compiles() {
    let root = repository();
    let folder = root.join("plugins/target/documentation");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    let path = |p: &str| root.join(p).display().to_string().replace('\\', "/");
    let manifest = format!(
        "[package]\nname = \"documentation\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n\
         atomic-sdk = {{ path = \"{}\" }}\natomic-test = {{ path = \"{}\" }}\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n",
        path("crates/atomic-sdk"),
        path("crates/atomic-test"),
    );
    std::fs::write(folder.join("Cargo.toml"), manifest).unwrap();

    let mut main = String::from("#![allow(unused, dead_code)]\n");
    let mut count = 0;
    for (i, e) in examples().iter().filter(|e| e.language == "rust").enumerate() {
        // Comments about a whole file are not allowed in the middle of one.
        let text = e.text.replace("//!", "//");
        // One example goes on where the last one ended.
        let continues = text.contains("WITHDRAW") && !text.contains("const WITHDRAW");
        let prelude = "use atomic_sdk::prelude::*;\n";
        let code = match e.surroundings.as_str() {
            "" => {
                let own = text.contains("use atomic_sdk::prelude::*;");
                format!("{}{text}", if own { "" } else { prelude })
            }
            "setup" => format!("{prelude}pub fn setup(app: &mut App) -> Result<()> {{\n{text}\nOk(())\n}}"),
            "handler" => format!("{prelude}pub fn handler(player: &Player) -> Result<()> {{\n{text}\nOk(())\n}}"),
            "test" => text,
            other => panic!("{}: what is {other:?}?", e.place),
        };
        let before = "#[derive(Serialize, Deserialize)]\npub struct Withdraw { pub player: PlayerId, pub amount: u64 }\n\
                      const WITHDRAW: Export<Withdraw, u64> = Export::new(\"economy\", \"withdraw\");\n";
        let code = if continues { code.replacen(prelude, &format!("{prelude}{before}"), 1) } else { code };
        let file = format!("example_{i:03}.rs");
        std::fs::write(folder.join("src").join(&file), format!("// {}\n{code}\n", e.place)).unwrap();
        writeln!(main, "// {}\nmod example_{i:03};", e.place).unwrap();
        count += 1;
    }
    std::fs::write(folder.join("src/lib.rs"), main).unwrap();
    let output = std::process::Command::new(env!("CARGO"))
        .args(["check", "--tests", "--target-dir"])
        .arg(root.join("plugins/target/documentation-build"))
        .current_dir(&folder)
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "The first line of each file says where the example is.\n{errors}");
    println!("{count} examples compile");
    assert!(count > 40);
}

#[test]
fn configurations_and_messages_can_be_read() {
    for e in examples() {
        match e.language.as_str() {
            "toml" => {
                if let Err(why) = e.text.parse::<toml::Table>() {
                    panic!("{}: {why}", e.place);
                }
            }
            "json" => {
                if let Err(why) = serde_json::from_str::<serde_json::Value>(&e.text) {
                    panic!("{}: {why}", e.place);
                }
            }
            _ => {}
        }
    }
}

/// The names after `begin` in a file.
fn names(text: &str, begin: &str) -> BTreeSet<String> {
    text.match_indices(begin)
        .map(|(i, _)| text[i + begin.len()..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect())
        .collect()
}

/// The part of a file between two lines.
fn part<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let begin = text.find(from).unwrap_or_else(|| panic!("no {from:?}"));
    let end = text[begin..].find(to).unwrap_or_else(|| panic!("no {to:?} after {from:?}"));
    &text[begin..begin + end]
}

#[test]
fn the_reference_is_complete() {
    let reference = read("docs/sdk/reference.md");
    let sdk = |file: &str| read(&format!("crates/atomic-sdk/src/{file}.rs"));
    let mut missing = Vec::new();
    let mut check = |what: &str, names: BTreeSet<String>, hidden: &[&str], form: &dyn Fn(&str) -> Vec<String>| {
        assert!(!names.is_empty(), "{what}: this test looks in the wrong place");
        for name in names.iter().filter(|n| !hidden.contains(&n.as_str())) {
            if !form(name).iter().any(|f| reference.contains(f)) {
                missing.push(format!("{what}: {name}"));
            }
        }
    };
    let method = |n: &str| vec![format!(".{n}("), format!("`.{n}`")];
    let app = sdk("app");
    check("App", names(part(&app, "impl App {", "/// Work for the background"), "pub fn "), &[], &|n| vec![format!("app.{n}(") , format!("app.{n}::<")]);
    check("PlayerExt", names(part(&sdk("player"), "pub trait PlayerExt", "\n}\n"), "    fn "), &[], &|n| vec![format!("player.{n}(")]);
    check("DimensionExt", names(part(&sdk("world"), "pub trait DimensionExt", "\n}\n"), "    fn "), &[], &|n| vec![format!("dimension.{n}(")]);
    check("Area", names(part(&sdk("world"), "impl Area {", "\n}\n"), "pub fn "), &[], &|n| vec![format!(".{n}("), format!("Area::{n}(")]);
    let figures = sdk("figures");
    check("FigureExt", names(part(&figures, "pub trait FigureExt", "\n}\n"), "    fn "), &[], &|n| vec![format!("figure.{n}(")]);
    check("Shown", names(&figures[figures.find("impl<T: FigureType> Shown<T>").unwrap()..figures.find("pub struct FigureClick").unwrap()], "pub fn "), &[], &|n| vec![format!("shown.{n}(")]);
    check("npcs", names(part(&figures, "macro_rules! saved", "\nsaved!"), "pub fn "), &[], &|n| vec![format!("npcs::{n}(")]);
    check("Zone", names(part(&sdk("world"), "impl Zone {", "\n}\n"), "pub fn "), &[], &|n| vec![format!("zone.{n}("), format!(".{n}(")]);
    for module in ["server", "network", "storage", "memory", "files"] {
        let text = sdk(module);
        let end = text.find("/// See [`transaction`].").unwrap_or(text.len());
        check(module, names(&text[..end], "\npub fn "), &["log"], &|n| vec![format!("{module}::{n}(")  , format!("{module}::{n}::<")]);
    }
    check("arg", names(&sdk("arg"), "\npub fn "), &[], &|n| vec![format!("arg::{n}(")]);
    let plain = sdk("arg").replace("\n    ", "\n").lines().filter(|l| l.contains(": ArgKind::") && l.contains("=>")).map(|l| l.split(':').next().unwrap().trim().to_string()).collect();
    check("arg", plain, &[], &|n| vec![format!("arg::{n}(")]);
    check("Command", names(part(&sdk("commands"), "impl<'a, A: Args> Command", "/// Who ran a command"), "pub fn "), &[], &method);
    check("CommandContext", names(part(&sdk("commands"), "impl CommandContext", "\n}\n"), "pub fn "), &[], &|n| vec![format!("cx.{n}(")]);
    check("Menu", names(&sdk("menu"), "pub fn "), &["new"], &method);
    check("Dialog and Answer", names(&sdk("dialog"), "pub fn "), &["new"], &method);
    check("Before", names(part(&sdk("events"), "impl<E: EventType> Before<E>", "\n}\n"), "pub fn "), &[], &|n| vec![format!("e.{n}(")]);
    let types = read("crates/atomic-plugin-api/src/types.rs");
    let text = part(&types, "impl Text {", "\n}\n");
    check("Text", names(text, "pub fn "), &["new", "to_json"], &|n| vec![format!(".{n}("), format!("Text::{n}(")]);
    check("Item", names(part(&types, "impl Item {", "\n}\n"), "pub fn "), &["new"], &method);
    check("Block", names(part(&types, "impl Block {", "\n}\n"), "pub fn "), &[], &method);
    for kind in ["Position", "BlockPos"] {
        let part = part(&types, &format!("impl {kind} {{"), "\n}\n");
        check(kind, names(part, " fn "), &["new"], &method);
    }
    for kind in ["PlayerInfo", "Stats", "Timings", "Usage", "Load", "Snapshot", "InstanceInfo", "RankInfo", "Entity", "Position"] {
        let fields = part(&types, &format!("pub struct {kind} {{"), "\n}\n");
        check(kind, names(&fields[1..], "    pub "), &[], &|n| vec![format!("`{n}`"), format!("`{n}:"), format!(".{n}`")]);
    }
    let events = read("crates/atomic-plugin-api/src/event.rs");
    let list = part(&events, "\nevents! {", "\nimpl Event {");
    let kinds: BTreeSet<String> =
        list.lines().filter_map(|l| l.strip_prefix("    ")?.strip_suffix(" {")).filter(|l| !l.starts_with(' ')).map(String::from).collect();
    assert_eq!(kinds.len(), 29);
    check("event", kinds.clone(), &[], &|n| vec![format!("| `{n}` |")]);
    for kind in &kinds {
        let row = reference.lines().find(|l| l.starts_with(&format!("| `{kind}` |"))).unwrap_or_default();
        for field in names(part(list, &format!("\n    {kind} {{"), "\n    }"), "\n        ").into_iter().filter(|f| !f.is_empty()) {
            assert!(row.contains(&format!("`{field}")), "{kind} has a field {field} that is not in the reference");
        }
    }
    let figure = read("crates/atomic-plugin-api/src/figure.rs");
    check("Line", names(part(&figure, "impl Line {", "\n}\n"), "pub fn "), &[], &|n| vec![format!("Line::{n}("), format!(".{n}(")]);
    // Settings are in a file of their own.
    let guide = read("docs/sdk/figures.md");
    for kind in ["Npc", "Hologram"] {
        let fields = part(&figure, &format!("pub struct {kind} {{"), "\n}\n");
        for name in names(fields, "\n    pub ") {
            assert!(guide.contains(&format!("`.{name}(")) || guide.contains(&format!("`{name}")), "docs/sdk/figures.md does not mention {name} of {kind}");
        }
    }
    for list in ["ClickDo", "Pose", "EquipmentSlot", "Billboard", "Alignment", "Origin", "ClickOrder", "LookAt"] {
        for name in figure_variants(&figure, list) {
            assert!(guide.contains(&name), "docs/sdk/figures.md does not mention {list}::{name}");
        }
    }
    let host = read("crates/atomic-plugin-api/src/host.rs");
    check("TransferError", variants(&host, "pub enum TransferError {"), &[], &|n| vec![format!("`{n}`")]);
    check("ErrorCode", variants(&read("crates/atomic-plugin-api/src/lib.rs"), "pub enum ErrorCode {"), &[], &|n| vec![format!("| `{n}` |")]);
    check("GameMode", variants(&types, "pub enum GameMode {"), &[], &|n| vec![format!("`{n}`"), format!("GameMode::{n}")]);
    check("Click", variants(&host, "pub enum Click {"), &[], &|n| vec![format!("`{n}`"), format!("Click::{n}")]);
    check("prelude", names(&sdk("lib"), "macro_rules! "), &["plugin"], &|n| vec![format!("`{n}!`")]);
    assert!(missing.is_empty(), "docs/sdk/reference.md does not mention:\n{}", missing.join("\n"));

    let version = part(&read("crates/atomic-plugin-api/src/lib.rs"), "pub const VERSION", ";").split('"').nth(1).unwrap().to_string();
    assert!(reference.contains(&format!("SDK version {version}")), "the reference is about another version than {version}");
}

fn variants(text: &str, begin: &str) -> BTreeSet<String> {
    let lines = part(text, begin, "\n}\n").lines().skip(1).map(str::trim);
    lines.filter(|l| l.ends_with(',') && l.starts_with(char::is_uppercase)).map(|l| l.trim_end_matches(',').to_string()).collect()
}

fn figure_variants(text: &str, name: &str) -> Vec<String> {
    let lines = part(text, &format!("pub enum {name} {{"), "\n}\n").lines().skip(1).map(str::trim);
    lines.filter(|l| l.starts_with(char::is_uppercase)).map(|l| l.split([',', '(']).next().unwrap().to_string()).collect()
}

#[test]
fn links_lead_somewhere() {
    let anchor = |heading: &str| -> String {
        let heading = heading.trim_start_matches('#').trim().replace(['`', '*'], "").to_lowercase();
        heading.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect::<String>().replace(' ', "-")
    };
    let root = repository();
    let mut files = vec![root.join("README.md"), root.join("server_architecture.md")];
    for folder in ["docs", "docs/sdk"] {
        files.extend(std::fs::read_dir(root.join(folder)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "md")));
    }
    let mut broken = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        for (i, _) in text.match_indices("](") {
            let link = text[i + 2..].split(')').next().unwrap();
            if link.contains("://") {
                continue;
            }
            let (path, place) = link.split_once('#').unwrap_or((link, ""));
            let to = if path.is_empty() { file.clone() } else { file.parent().unwrap().join(path) };
            let there = to.exists()
                && (place.is_empty() || std::fs::read_to_string(&to).unwrap().lines().filter(|l| l.starts_with('#')).any(|l| anchor(l) == place));
            if !there {
                broken.push(format!("{}: {link}", file.display()));
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

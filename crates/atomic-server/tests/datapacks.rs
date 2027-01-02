//! Data packs on a running server, from their files to what their functions do.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const INSTANCE: &str = "survival/main";

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    root: PathBuf,
}

impl Server {
    /// With a pack `test` that has these functions and tags.
    fn start(functions: &[(&str, &str)], tags: &[(&str, &[&str])]) -> Self {
        Self::start_with(functions, tags, json!({}))
    }

    /// And with these settings in `[gameplay]`.
    fn start_with(functions: &[(&str, &str)], tags: &[(&str, &[&str])], gameplay: Value) -> Self {
        let pack = |path: &str| format!("services/survival/instances/main/datapacks/test/{path}");
        let mut files = serde_json::Map::new();
        files.insert(pack("pack.mcmeta"), json!(r#"{"pack":{"pack_format":81,"description":"Test"}}"#));
        for (name, text) in functions {
            files.insert(pack(&format!("data/t/function/{name}.mcfunction")), json!(text));
        }
        for (name, values) in tags {
            let (space, name) = name.split_once(':').unwrap();
            files.insert(
                pack(&format!("data/{space}/tags/function/{name}.json")),
                json!(json!({ "values": values }).to_string()),
            );
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_atomic-server"))
            .arg("test-host")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut server = Self { child, input, output, root: PathBuf::new() };
        let started = server.ask(json!({ "do": "start", "instances": [INSTANCE], "files": files, "gameplay": { INSTANCE: gameplay } }));
        server.root = started["root"].as_str().unwrap().into();
        server.ask(json!({ "do": "join", "player": "Ann" }));
        server.ask(json!({ "do": "console", "line": "op Ann" }));
        server.run("scoreboard objectives add s dummy");
        server
    }

    fn ask(&mut self, message: Value) -> Value {
        writeln!(self.input, "{message}").unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert!(answer.get("error").is_none(), "{message}: {answer}");
        answer["ok"].clone()
    }

    fn tick(&mut self, count: u32) {
        self.ask(json!({ "do": "tick", "count": count }));
    }

    /// As a command block would; whether it worked, and its result.
    fn run(&mut self, line: &str) -> (bool, i64) {
        let r = self.ask(json!({ "do": "run", "instance": INSTANCE, "line": line }));
        (r["success"].as_bool().unwrap(), r["result"].as_i64().unwrap())
    }

    fn score(&mut self, who: &str) -> Option<i64> {
        let (there, n) = self.run(&format!("scoreboard players get {who} s"));
        there.then_some(n)
    }

    /// What Ann is told after a command of hers.
    fn told(&mut self, line: &str) -> Vec<String> {
        self.ask(json!({ "do": "messages", "player": "Ann" }));
        self.ask(json!({ "do": "command", "player": "Ann", "line": line }));
        let l = self.ask(json!({ "do": "messages", "player": "Ann" }));
        l.as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_string()).collect()
    }

    fn until(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < end, "{what} never happened");
            std::thread::sleep(Duration::from_millis(10));
            self.tick(1);
        }
    }

    fn pack(&self) -> PathBuf {
        self.root.join("services/survival/instances/main/datapacks/test")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = writeln!(self.input, "{}", json!({ "do": "stop" }));
        let _ = self.output.read_line(&mut String::new());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

#[test]
fn functions_return_to_whoever_called_them() {
    let mut s = Server::start(
        &[
            ("five", "scoreboard players add fives s 1\nreturn 5\nscoreboard players set never s 1"),
            ("void", "scoreboard players add voids s 1"),
            ("zero", "return 0"),
            ("fail", "return fail"),
            ("chain", "return run function t:five\nscoreboard players set never s 1"),
            (
                "nothing",
                "return run execute if score nobody s matches 1 run function t:five\nscoreboard players set never s 1",
            ),
            (
                "if",
                "execute if function t:five run scoreboard players add if s 1\n\
                 execute if function t:zero run scoreboard players add if s 10\n\
                 execute if function t:void run scoreboard players add if s 100\n\
                 execute unless function t:five run scoreboard players add unless s 1\n\
                 execute unless function t:zero run scoreboard players add unless s 10\n\
                 execute unless function t:void run scoreboard players add unless s 100\n\
                 scoreboard players operation after s = unless s",
            ),
            (
                "store",
                "execute store result score result s run function t:five\n\
                 execute store success score success s run function t:five\n\
                 execute store success score failed s run function t:fail\n\
                 scoreboard players set kept s 7\n\
                 execute store result score kept s run function t:void\n\
                 execute store result score outer s run execute if function t:five store result score inner s run function t:chain",
            ),
            (
                "count",
                "scoreboard players remove n s 1\nexecute if score n s matches 1.. run function t:count\nscoreboard players add back s 1",
            ),
            ("endless", "scoreboard players add endless s 1\nfunction t:endless"),
            ("each", "scoreboard players add each s 1\nreturn 1"),
            ("once", "execute as @e[type=marker] run return run function t:each"),
            ("no", "say a\nop Ann\nsay b"),
        ],
        &[("t:all", &["t:five", "t:chain", "t:void"])],
    );
    assert_eq!(s.run("function t:five"), (true, 5));
    assert_eq!(s.run("function t:chain"), (true, 5));
    assert_eq!(s.run("function t:nothing"), (false, 0));
    assert_eq!((s.score("never"), s.score("fives")), (None, Some(2)));
    s.run("function t:if");
    assert_eq!((s.score("if"), s.score("unless"), s.score("after")), (Some(1), Some(110), Some(110)));
    s.run("function t:store");
    let scores = ["result", "success", "failed", "kept", "outer", "inner"].map(|n| s.score(n).unwrap());
    assert_eq!(scores, [5, 1, 0, 7, 5, 5]);

    // A `return` ends its own function, not the others of a tag or for other entities.
    assert_eq!(s.run("function #t:all"), (true, 10));
    for _ in 0..3 {
        s.run("summon marker 0 100 0");
    }
    s.run("execute as @e[type=marker] run function t:each");
    assert_eq!(s.score("each"), Some(3));
    s.run("function t:once");
    assert_eq!(s.score("each"), Some(4));

    // Deep enough to bring down a server that called itself for it.
    s.run("scoreboard players set n s 10000");
    s.run("function t:count");
    assert_eq!((s.score("n"), s.score("back")), (Some(0), Some(10000)));
    s.run("function t:endless");
    assert!(s.score("endless").is_some_and(|n| (10_000..=65_536).contains(&n)));

    let one = "commands.function.scheduled.single(t:five)";
    assert_eq!(s.told("function t:five"), [one, "commands.function.result(t:five, 5)"]);
    assert_eq!(s.told("function t:void"), ["commands.function.scheduled.single(t:void)"]);
    assert_eq!(s.told("function t:no"), ["arguments.function.unknown(t:no)"]);
    assert_eq!(s.told("execute if function t:five run seed").len(), 1);
}

#[test]
fn macros_are_filled_in() {
    let mut s = Server::start(&[("set", "$scoreboard players set $(who) s $(n)")], &[]);
    s.run("function t:set {who:\"a b\",n:1}");
    assert_eq!(s.score("a"), None);
    s.run("function t:set {who:a,n:4}");
    s.run("data modify storage t:x deep.er set value {who:b,n:9}");
    s.run("function t:set with storage t:x deep.er");
    assert_eq!((s.score("a"), s.score("b")), (Some(4), Some(9)));
    let missing = "commands.function.instantiationFailure(t:set, commands.function.error.missing_argument(t:set, n))";
    assert_eq!(s.told("function t:set {who:a}"), [missing]);
    assert_eq!(
        s.told("function t:set with storage t:x deep.er.n"),
        ["commands.function.error.argument_not_compound(INT)"]
    );
}

#[test]
fn time_runs_functions_and_packs_come_and_go() {
    let mut s = Server::start(
        &[
            ("load", "scoreboard objectives add s dummy\nscoreboard players add loads s 1"),
            ("tick", "scoreboard players add ticks s 1"),
            ("later", "scoreboard players add later s 1"),
        ],
        &[("minecraft:load", &["t:load"]), ("minecraft:tick", &["t:tick"])],
    );
    s.tick(1);
    assert_eq!(s.score("loads"), Some(1));
    let ticks = |s: &mut Server| {
        let before = s.score("ticks").unwrap_or(0);
        s.tick(3);
        s.score("ticks").unwrap_or(0) - before
    };
    assert_eq!(ticks(&mut s), 3);
    s.told("tick freeze");
    assert_eq!(ticks(&mut s), 0);
    s.told("tick unfreeze");

    for line in [
        "schedule function t:later 3t",
        "schedule function t:later 2t",
        "schedule function t:later 2t append",
        "schedule function t:later 4t append",
    ] {
        assert!(s.run(line).0, "{line}");
    }
    let mut seen = Vec::new();
    for _ in 0..5 {
        s.tick(1);
        seen.push(s.score("later").unwrap_or(0));
    }
    assert_eq!(seen, [0, 1, 1, 2, 2]);
    assert_eq!(s.told("schedule function t:later 0"), ["commands.schedule.same_tick"]);

    // What is scheduled and which packs are on is still known after a restart.
    s.run("schedule function t:later 30t");
    s.ask(json!({ "do": "restart" }));
    s.ask(json!({ "do": "join", "player": "Ann" }));
    s.until("the function after the restart", |s| s.score("later") == Some(3));

    let pack = s.pack();
    write(&pack.join("data/t/function/tick.mcfunction"), "scoreboard players add ticks s 10");
    write(&pack.join("data/t/function/new.mcfunction"), "return 8");
    assert_eq!(s.told("reload"), ["commands.reload.success"]);
    s.until("the reload", |s| s.run("function t:new") == (true, 8));
    assert_eq!(ticks(&mut s), 30);

    assert!(s.told("datapack disable \"file/test\"")[0].starts_with("commands.datapack.modify.disable"));
    s.until("switching it off", |s| !s.run("function t:new").0);
    assert_eq!(ticks(&mut s), 0);
    assert!(s.told("datapack list available")[0].starts_with("commands.datapack.list.available.success(1, "));
    s.ask(json!({ "do": "restart" }));
    s.ask(json!({ "do": "join", "player": "Ann" }));
    assert_eq!(ticks(&mut s), 0);
    s.told("datapack enable \"file/test\"");
    s.until("switching it on", |s| s.run("function t:new").0);
    assert_eq!(ticks(&mut s), 30);
}

#[test]
fn the_limit_counts_what_vanilla_counts() {
    let mut s = Server::start(
        &[
            ("empty", ""),
            ("one", "return 1"),
            ("plain", "scoreboard players add plain s 1\nfunction t:plain"),
            ("calls", "scoreboard players add calls s 1\nfunction t:empty\nfunction t:calls"),
            ("tests", "scoreboard players add tests s 1\nexecute if function t:each run function t:tests"),
            ("each", "scoreboard players add each s 1\nreturn 1"),
            (
                "parts",
                "scoreboard players add parts s 1\n\
                 execute as @e[type=marker,limit=1] if score parts s matches 1.. run function t:parts",
            ),
            // What comes after a condition that failed counts as well.
            (
                "failed",
                "scoreboard players add failed s 1\n\
                 execute if function t:zero if score failed s matches 1.. if score failed s matches 1.. run say no\n\
                 function t:failed",
            ),
            (
                "nobody",
                "scoreboard players add nobody s 1\n\
                 execute as @e[type=cow] at @s positioned ~ ~1 ~ if score nobody s matches 1.. run say no\n\
                 function t:nobody",
            ),
            ("zero", "return 0"),
            ("returns", "scoreboard players add returns s 1\nreturn run function t:returns"),
            (
                "boom",
                "scoreboard players add boom s 1\nexecute as @e[type=marker] as @e[type=marker] as @e[type=marker] run function t:boom",
            ),
        ],
        &[],
    );
    for _ in 0..40 {
        s.run("summon marker 0 100 0");
    }
    // All measured on Paper 1.21.8.
    let times = [
        ("plain", 32768),
        ("calls", 21845),
        ("tests", 16384),
        ("parts", 16384),
        ("returns", 32768),
        ("failed", 13107),
        ("nobody", 10923),
    ];
    for (name, times) in times {
        s.run(&format!("function t:{name}"));
        assert_eq!(s.score(name), Some(times), "{name}");
    }
    // Far more calls than there is room for: the line ends, and the server goes on.
    s.run("function t:boom");
    assert!(s.score("boom").is_some_and(|n| n < 20), "{:?}", s.score("boom"));
    assert_eq!(s.run("function t:one"), (true, 1));
}

#[test]
fn players_trigger_and_talk_in_functions() {
    let mut s = Server::start(&[("do", "trigger buy set 3\nteammsg hello")], &[]);
    for line in [
        "scoreboard objectives add buy trigger",
        "scoreboard players enable Ann buy",
        "team add red",
        "team join red Ann",
    ] {
        s.run(line);
    }
    let told = s.told("execute as @a run function t:do");
    assert_eq!(s.run("scoreboard players get Ann buy"), (true, 3));
    assert!(told.iter().any(|m| m.contains("hello")), "{told:?}");
}

#[test]
fn texts_say_what_they_stand_for() {
    let mut s = Server::start(
        &[
            (
                "tell",
                "execute as @e[tag=b] run tellraw @a [\"<\",{selector:\"@s\"},\"> \",{score:{name:\"@s\",objective:\"s\"}},\" \",{storage:\"t:x\",nbt:\"l[]\",separator:\"/\"}]",
            ),
            ("each", "title @a title {score:{name:\"*\",objective:\"s\"}}"),
            ("many", "tellraw @a {score:{name:\"@e[tag=a]\",objective:\"s\"}}\nscoreboard players set after s 1"),
        ],
        &[],
    );
    for line in [
        "summon pig 0 100 0 {NoAI:1b,Tags:[a],CustomName:\"Babe\"}",
        "summon marker 0 100 0 {Tags:[a,b],CustomName:\"Mark\"}",
        "scoreboard players set @e[tag=b] s 4",
        "scoreboard players set Ann s 9",
        "data merge storage t:x {l:[1,\"b\",3b]}",
    ] {
        assert!(s.run(line).0, "{line}");
    }
    assert_eq!(s.told("function t:tell").last().unwrap(), "<Mark> 4 1/b/3b");
    assert!(s.told("function t:each").contains(&"9".to_string()));
    // Two at once have no score together. The function goes on.
    s.told("function t:many");
    assert_eq!(s.score("after"), Some(1));
}

/// What is stored in the game is filled in when it gets there, not when somebody looks at it.
#[test]
fn stored_texts_say_what_they_stood_for() {
    let mut s = Server::start(&[], &[]);
    let score = "{score:{name:\"Bob\",objective:\"s\"}}";
    for line in [
        "scoreboard players set Bob s 4",
        &format!("setblock 0 100 0 oak_sign{{front_text:{{messages:[{score},\"\",\"\",\"\"]}}}}"),
        &format!("summon text_display 0 100 0 {{Tags:[t],text:[\"Top: \",{score}]}}"),
        "scoreboard players set Bob s 5",
    ] {
        assert!(s.run(line).0, "{line}");
    }
    assert!(s.run("execute if data block 0 100 0 front_text{messages:[\"4\"]}").0);
    assert!(s.run("execute if entity @e[tag=t,nbt={text:{text:\"Top: \",extra:[\"4\"]}}]").0);
    s.run(&format!("data modify entity @e[tag=t,limit=1] text set value {score}"));
    assert!(s.run("execute if entity @e[tag=t,nbt={text:\"5\"}]").0);
    // Names of items only when a function asks for it.
    s.run(&format!("item replace entity Ann hotbar.0 with stone[custom_name={score}]"));
    assert!(s.run(&format!("execute as Ann if data entity @s SelectedItem.components{{\"minecraft:custom_name\":{score}}}")).0);
    s.run(&format!("execute as Ann run item modify entity @s hotbar.0 {{function:\"set_name\",entity:\"this\",name:{score}}}"));
    assert!(s.run("execute as Ann if data entity @s SelectedItem.components{\"minecraft:custom_name\":\"5\"}").0);
}

/// Like on Paper, books only do that where it is allowed.
#[test]
fn books_say_what_they_stand_for_when_allowed() {
    const BOOK: &str = "components:{\"minecraft:written_book_content\"";
    for allowed in [false, true] {
        let mut s = Server::start_with(&[], &[], json!({ "resolve_selectors_in_books": allowed }));
        let pages = "pages:[{selector:\"@p\"},{score:{name:\"*\",objective:\"s\"}}]";
        s.run("scoreboard players set Ann s 7");
        s.run(&format!("item replace entity Ann hotbar.0 with written_book[written_book_content={{title:\"T\",author:\"A\",{pages}}}]"));
        s.run(&format!("setblock 0 100 0 lectern[has_book=true]{{Book:{{id:\"written_book\",{BOOK}:{{title:\"T\",author:\"A\",{pages}}}}}}}}}"));
        let read = format!("execute as Ann if data entity @s SelectedItem.{BOOK}:{{resolved:1b,pages:[{{raw:\"7\"}}]}}}}").replace(".components:", ".components");
        assert!(!s.run(&read).0, "nobody has opened it");
        s.ask(json!({ "do": "use_item", "player": "Ann" }));
        assert_eq!(s.run(&read).0, allowed);
        let lectern = format!("execute if data block 0 100 0 Book.{BOOK}:{{resolved:1b}}}}").replace(".components:", ".components");
        assert_eq!(s.run(&lectern).0, allowed);
    }
}

/// `@s` is found wherever its entity is among the others, also after some of them are gone.
#[test]
fn scores_of_many_entities() {
    let mut s = Server::start(
        &[
            ("all", "execute as @e[type=marker] at @s run function t:one"),
            (
                "one",
                "scoreboard players add @s s 1\nexecute if entity @s[tag=odd] run scoreboard players add odd s 1\n\
                 execute store result score @s copy run scoreboard players get @s s\n\
                 scoreboard players operation sum s += @s copy",
            ),
        ],
        &[],
    );
    s.run("scoreboard objectives add copy dummy");
    for i in 0..60 {
        let tag = if i % 2 == 1 { "odd" } else { "even" };
        s.run(&format!("summon marker 0 100 0 {{Tags:[{tag}]}}"));
    }
    s.run("function t:all");
    assert_eq!((s.score("odd"), s.score("sum")), (Some(30), Some(60)));
    s.run("scoreboard players reset @e[type=marker,tag=even]");
    s.run("kill @e[type=marker,tag=even]");
    s.run("function t:all");
    assert_eq!((s.score("odd"), s.score("sum")), (Some(60), Some(120)));
}

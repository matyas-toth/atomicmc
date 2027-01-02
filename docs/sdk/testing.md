# Testing plugins

`atomic-server test-host` is the real server in a form for tests. Worlds are fresh, time only passes when the test says so, and players log in over the network like the game does. There are two ways to use it: from Rust with the crate `atomic-test`, and from anything else with lines of JSON.

## From Rust

`atomic-server plugin new` sets all of this up. By hand, add to `Cargo.toml`:

```toml
[dev-dependencies]
atomic-test = { git = "https://github.com/matyas-toth/atomicmc", branch = "master" }
serde_json = "1"
```

```rust,test
use atomic_test::{Plugin, TestServer};
use serde_json::json;

#[test]
fn the_shop_needs_money() {
    let server = TestServer::new()
        .instance("lobby/main")
        .instance("survival/main")
        .plugin(Plugin::this().on("survival/main").config(json!({ "price": 5 })))
        .start();
    let alice = server.join("Alice");
    alice.command("instance survival");
    server.settle();
    assert_eq!(alice.instance(), "survival/main");

    alice.command("shop");
    let menu = alice.state().menu.expect("the shop opens a menu");
    alice.click(menu.find("diamond").expect("it sells diamonds"));
    alice.expect("not enough");
    assert_eq!(alice.state().count("diamond"), 0);
}
```

`cargo test` runs it. The environment variable `ATOMIC_SERVER` has the path of the server; without it, `atomic-server` has to be in the `PATH`. What the server logs appears with the output of a test that fails.

### Describing the server

| Function | What it does |
| --- | --- |
| `TestServer::new()` | |
| `.instance("survival/main")` | Adds an Instance: flat, peaceful, without animals. Players arrive in the first one. |
| `.gameplay("survival/main", json!({"difficulty": "hard"}))` | Other `[gameplay]` settings. |
| `.plugin(plugin)` | |
| `.write(path, text)` | Puts a file into the folder of the server. |
| `.root(folder)` | Uses an existing folder with a `network.toml` or `server.toml`. |
| `.start()` | Starts it, or panics with the reason. |
| `.try_start()` | Gives back the reason, to test what happens with a wrong configuration. |
| `Plugin::this()` | The plugin the test belongs to. It is built first. |
| `Plugin::build(folder)`, `Plugin::file(path)` | Another plugin, from source or as a finished file. |
| `.on("survival/main")` | Where it is installed: `network` (the default), a Service or an Instance. |
| `.config(json!({...}))`, `.transfers(&["lobby"])`, `.named("shop")` | Its configuration. |

### The server

| Function | What it does |
| --- | --- |
| `server.join(name) -> Player` | Panics when the server refuses them; `try_join` gives back why. Whoever is there already with this name loses the connection, as in the game. |
| `server.try_join_bare(name)` | Joins like a simple bot, which tells nothing of itself: for [`app.login`](reference.md#who-may-come-onto-the-server). Since 1.11. |
| `server.tick(count)` | Lets time pass. 20 ticks are a second. |
| `server.settle()` | Ticks until the transfers, jobs, messages between Instances, and Instances being made or taken away that are under way are done. |
| `server.wait_until(what, \|\| condition)` | Ticks until something is true. |
| `server.run("survival/main", line) -> bool` | A vanilla command, to set a scene. Needs somebody in that Instance. |
| `server.console(line) -> Vec<String>` | A line in the console, such as `rank grant Alice admin`. |
| `server.block(instance, pos)`, `server.entities(instance)`, `server.stats(instance)` | |
| `server.trace() -> Vec<Trace>` | Every message to a plugin since the last time: `plugin`, `scope`, `instance`, `what`, `thread`, `us`, `outcome`. |
| `server.restart()` | Stops and starts it with the same worlds. Everybody has to join again. |

### Resource packs, bars and dialogs

*Since 1.12.* Players of a test take the [resource pack](../resource-packs.md) the server offers, without downloading it. `player.state()` has `resource_pack` (its address), `bars` (the boss bars, each with `title` and `progress`) and `dialog` (`title`, `text` and `buttons` of the window that is open). `player.press("Done", json!({ "name": "Nemo" }))` fills it in and presses a button. `player.keys(&["forward", "jump"])` holds keys, and `player.swap_hands()` presses the key that swaps both hands. `player.figures()` has rigs, too, with the kind `FigureKind::Rig`.

### Players

| Function | What it does |
| --- | --- |
| `player.command(line)`, `player.chat(message)` | |
| `player.messages()` | What they were told since the last time: `kind` (`chat`, `action_bar`, `title`, `subtitle`, `kick`) and `text`. |
| `player.expect(text)` | Panics unless one of these messages contains the text. |
| `player.heard(text) -> bool` | The same without a panic. |
| `player.suggest(line) -> Vec<String>` | What Tab proposes. |
| `player.state()` | `instance`, `position`, `gamemode`, `health`, `food`, `level`, `experience`, `held_slot`, `inventory`, `menu`, `sidebar`, `commands`, `shown_name`. |
| `player.state().count("diamond")` | How many they have. |
| `player.instance()` | |
| `player.hold(slot)`, `player.use_item()`, `player.drop_item()` | The hotbar slot, the use button, the drop key. |
| `player.left_click()` | The attack button, at nothing. For blocks there is `break_block`, and for entities `attack`. Since 1.11. |
| `player.release_item()` | Lets go of the use button. A bow: `use_item()`, `server.tick(22)`, `release_item()`. To eat, `use_item()` and `server.tick(34)`. Since 1.8. |
| `player.look(yaw, pitch)` | Turns the head: 0 is south, 90 west, and a pitch of 90 straight down. Since 1.8. |
| `player.use_block(pos)`, `player.break_block(pos)` | Within reach, like in the game. |
| `player.use_entity(&entity)`, `player.attack(&entity)` | |
| `player.figures() -> Vec<Figure>` | The NPCs and holograms they see: `kind`, `name` of a saved one, `position`, `page`, `lines` as this player reads them, `entity`, `spawned`, how often the client had to make it, and `glide`, in how many ticks it moves a hologram. |
| `player.figure(text) -> Figure` | The first one with this name or text. Panics when there is none. |
| `player.click_figure(&figure, Click::Right)` | |
| `player.click(slot)`, `player.shift_click(slot)`, `player.close_menu()` | In the open menu. |
| `player.move_to(x, y, z)` | A few blocks at most. Use `server.run(..., "tp ...")` for more. |
| `player.respawn()`, `player.leave()` | |

Things to know:

- `after` events arrive at the beginning of the next tick. Call `server.tick(1)` before you look at what they did. Joining, breaking a block and `settle` do that themselves.
- Texts of the game itself appear as their keys, such as `commands.op.success(Bob)`, because the client translates them.
- After every tick the server waits until the land that the game asked for is there, so no test sees air where land is still on its way.
- Players see what plugins show after up to 5 ticks. Give clicks on the same NPC some time: clients send one click in several packets, so what comes within 120 milliseconds of real time is one click.
- Outside creative mode, `break_block` takes as long as it takes in the game.
- Each `start()` runs a server of its own, so tests can run side by side.

## From anything else

`atomic-server test-host` reads one JSON object per line and answers each with one line: `{"ok": ...}` or `{"error": "why"}`. An `id` in the question comes back in the answer. The log goes to stderr.

```sh
atomic-server test-host <<'END'
{"do": "start", "instances": ["survival/main"], "plugins": [{"file": "target/wasm32-unknown-unknown/release/shop.wasm", "config": {"price": 5}}]}
{"do": "join", "player": "Alice"}
{"do": "command", "player": "Alice", "line": "shop"}
{"do": "player", "player": "Alice"}
{"do": "click", "player": "Alice", "slot": 0}
{"do": "messages", "player": "Alice"}
{"do": "stop"}
END
```

| `do` | Fields | Answer |
| --- | --- | --- |
| `start` | `instances`: addresses, the entry first. `plugins`: list of `file`, `name`, `on`, `config`, `transfers`. `gameplay`: settings by address. `files`: texts by path. `root`: an existing folder instead of a new one. | `root` |
| `restart`, `stop` | | |
| `join`, `leave` | `player` | |
| `tick` | `count` (1) | |
| `settle` | | |
| `command`, `suggest` | `player`, `line` | `suggest`: list of texts |
| `chat` | `player`, `message` | |
| `hold` | `player`, `slot` | |
| `use_item`, `left_click`, `release_item` | `player` | |
| `look` | `player`, `yaw`, `pitch` | |
| `use_block` | `player`, `pos`: `[x, y, z]`, `face` (1, the top) | |
| `break_block` | `player`, `pos` | |
| `drop` | `player`, `all` (false) | |
| `use_entity`, `attack_entity` | `player`, `entity`: its number, `sneak` (false) | |
| `figures` | `player` | list of NPCs and holograms they see |
| `click` | `player`, `slot`, `right` (false), `shift` (false) | |
| `close_menu`, `respawn` | `player` | |
| `move` | `player`, `to`: `[x, y, z]` | |
| `player` | `player` | everything about them |
| `messages` | `player` | list of `kind` and `text` |
| `console` | `line` | list of lines |
| `run` | `instance`, `line` | `success`, `result` |
| `block` | `instance`, `pos`, `world` (`survival`), `dimension` (`overworld`) | the block |
| `entities` | `instance` | list of entities |
| `stats` | `instance` | |
| `trace` | | list of messages to plugins |

A plugin that is wrong shows up in the answer to `start`, with the same words the server would use.

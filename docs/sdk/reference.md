# Plugin SDK reference

Everything the SDK can do, in one file. It describes **SDK version 1.14** (see the [changelog](changelog.md)) for Minecraft Java 1.21.8.

People may prefer to start with the [tutorial](tutorial.md). Coding agents can work from this file alone.

Every Rust example here is compiled by the tests of AtomicMC. Unless it says otherwise, an example begins with `use atomic_sdk::prelude::*;` and stands inside `fn setup(app: &mut App) -> Result<()>`.

**Contents**

1. [The shape of a plugin](#1-the-shape-of-a-plugin)
2. [How plugins run](#2-how-plugins-run)
3. [Configuration](#3-configuration)
4. [App: what a plugin registers](#4-app-what-a-plugin-registers)
5. [Commands and arguments](#5-commands-and-arguments)
6. [Events](#6-events)
7. [Players](#7-players)
8. [Text](#8-text)
9. [Items](#9-items)
10. [Menus](#10-menus)
11. [The sidebar](#11-the-sidebar)
12. [Blocks and dimensions](#12-blocks-and-dimensions), [zones](#zones), [Worlds](#worlds), [large edits](#large-edits), [generating terrain ahead](#generating-terrain-ahead), [NPCs and holograms](#npcs-and-holograms)
13. [The Instance: `server`](#13-the-instance-server)
14. [Storage](#14-storage), [memory](#memory)
15. [Waiting: `spawn`, `wait` and operations](#15-waiting-spawn-wait-and-operations)
16. [Transfers](#16-transfers)
17. [Background jobs](#17-background-jobs)
18. [Other plugins: exports](#18-other-plugins-exports)
19. [Beyond the Instance: `network`](#19-beyond-the-instance-network), [Instances made by plugins](#instances-made-by-plugins), [choosing the Instance of a Service](#choosing-the-instance-of-a-service)
20. [Permissions](#20-permissions)
21. [Errors, crashes and logs](#21-errors-crashes-and-logs)
22. [Limits](#22-limits)
23. [What plugins cannot do yet](#23-what-plugins-cannot-do-yet)

## 1. The shape of a plugin

A plugin is a Rust library that is compiled to WebAssembly. It has one function, which says what the plugin wants to do and hear, and hands it to `atomic_sdk::plugin!`.

```rust
use atomic_sdk::prelude::*;

fn setup(app: &mut App) -> Result<()> {
    app.command("hello")
        .about("Say hello")
        .run(|cx, ()| cx.reply(format!("Hello, {}!", cx.player.name)));

    app.before::<BlockBreak>(|e| {
        if e.block.is("diamond_block") {
            e.deny("Leave the diamonds alone");
        }
    });
    Ok(())
}

atomic_sdk::plugin!(setup);
```

`Cargo.toml` needs these parts. `atomic-server plugin new <name>` writes all of it.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
atomic-sdk = { git = "https://github.com/matyas-toth/atomicmc", branch = "master" }
serde = { version = "1", features = ["derive"] }
```

Use a `tag` such as `1.21.8-110` instead of the branch to stay with one release.

`use atomic_sdk::prelude::*` brings in all types and modules of this reference except those that are written with their path here, such as `atomic_sdk::fail`.

### The command line

| Command | What it does |
| --- | --- |
| `atomic-server plugin new <name>` | Creates a plugin with a command, an event handler, tests and an `AGENTS.md`. `--sdk <repository>` uses a local copy of AtomicMC. |
| `atomic-server plugin build [folder] --to <plugins folder>` | Builds it, checks that it loads, and copies `<name>.wasm`. |
| `atomic-server plugin check <file.wasm> --config '{"a": 1}'` | Runs the setup on an empty server and prints everything the plugin registers as JSON, or what is wrong. |
| `atomic-server --root <server> --watch-plugins` | Runs a server that loads plugins anew whenever their files change. |
| `atomic-server test-host` | A server for tests, driven by JSON lines. See [testing](testing.md). |

## 2. How plugins run

**Each Instance runs its own copy of a plugin.** A plugin that is installed for the whole Network and reaches three Instances that are awake runs three times. Each copy has its own memory.

- `setup` runs for each copy: when the first player arrives in an Instance that was asleep, and when the plugin is loaded or reloaded. That is `plugins load` or `plugins reload`, and [`network reload`](../reload.md) if a plugin, its settings or the name of an Instance changed.
- Services and Instances can appear, disappear and get other names while the server runs. Ask `network::instances()` when you need them instead of keeping the list.
- The copy ends when the Instance falls asleep, a moment after the last player left. Whatever was in memory is gone. Put what has to last into [storage](#14-storage).
- Handlers run on the thread that has the Instance at that moment, one after the other. There are no data races, so `Rc`, `Cell` and `RefCell` are all you need for state. `Mutex`, threads and async runtimes do not help.
- The game waits while a handler runs. A tick has 50 ms for everything. Move anything that takes more than a millisecond or two into a [job](#17-background-jobs).

State that handlers share is captured by the closures:

```rust,setup
use std::cell::Cell;
use std::rc::Rc;

let broken = Rc::new(Cell::new(0));
let count = broken.clone();
app.after::<BlockBreak>(move |_| count.set(count.get() + 1));
app.command("broken").run(move |cx, ()| cx.reply(format!("{} blocks since the Instance woke up", broken.get())));
```

### Where a plugin is installed

| Installed on | Configuration file | Its copies run in | It can |
| --- | --- | --- | --- |
| Network | `network.toml` | every Instance | do everything in this reference, everywhere |
| Service | `service.toml` | the Instances of that Service | look at and message Instances of its Service, send players to them |
| Instance | `instance.toml`, `server.toml` | that Instance | work with that Instance. Everything in [`network`](#19-beyond-the-instance-network) fails with `Forbidden`. |

The scope of a plugin does not depend on who uses it. A plugin of an Instance stays inside its Instance even when an admin of the Network runs its commands.

Handlers behave the same at every scope. A plugin of the Network that hears of a broken block in Survival runs on the same thread and through the same code as one that is installed in Survival.

### The order of things

1. At the beginning of a tick, a copy hears of what happened since the last one: `after` events, closed menus, finished operations, messages, then timers that are due.
2. Then the game does its work. `before` events, commands and clicks reach plugins the moment they happen.
3. Plugins hear of an event in the order of the configuration: plugins of the Network first, then those of the Service, then those of the Instance, each list from first to last. Handlers within a plugin run in the order they were registered.

A plugin does not hear of what it causes itself while one of its handlers runs. If a handler hurts a player with a command, other plugins are asked about the damage, but this one is not.

## 3. Configuration

The owner of the server enables a plugin by name and configures it in the same file:

```toml
plugins = ["my-plugin"]

[plugin.my-plugin]
transfers = ["survival"]        # What the server allows the plugin

[plugin.my-plugin.config]       # The plugin's own settings
greeting = "Ahoy"
```

`app.config::<T>()` reads the last table into a type of yours.

```rust,setup
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    greeting: String,
    radius: i32,
    area: Option<Area>,
}

impl Default for Config {
    fn default() -> Self {
        Self { greeting: "Welcome".into(), radius: 16, area: None }
    }
}

let config: Config = app.config()?;
if config.radius < 1 {
    return atomic_sdk::fail("radius has to be at least 1");
}
```

Always write `#[serde(default, deny_unknown_fields)]`. Then nobody has to set everything, and a typo stops the start with `[plugin.my-plugin.config]: unknown field "raduis", expected one of ...` instead of being ignored.

The server runs `setup` once for every Instance before it opens its port, without any effect: nothing is stored, and there are no players. **If `setup` returns an error or panics, the server does not start** and says why. When plugins are reloaded, an error leaves the ones that run in place.

## 4. App: what a plugin registers

| Function | What it does |
| --- | --- |
| `app.config::<T>() -> Result<T>` | Reads `[plugin.<name>.config]`. |
| `app.name() -> &str` | The name of the plugin in the configuration. |
| `app.scope() -> Scope` | `Scope::Network`, `Scope::Service` or `Scope::Instance`. |
| `app.instance() -> &InstanceName` | The Instance of this copy: `.service`, `.instance` and `.address()`, such as `survival/main`. |
| `app.in_background() -> bool` | Whether this copy only exists for a job or for a check. Its handlers never run. |
| `app.permission(name, description, Access)` | Makes a [permission](#20-permissions) known. |
| `app.command(name)` | Begins a [command](#5-commands-and-arguments). |
| `app.only_commands()` | Leaves nobody in this Instance any [other command](#before-somebody-is-known) or permission. Since 1.8. |
| `app.before::<E>(handler)` | Hears of an [event](#6-events) before it happens. |
| `app.after::<E>(handler)` | Hears of an event that happened. |
| `app.every(ticks, handler)` | Runs again and again while the Instance is awake. 20 ticks are a second. |
| `app.job(name, work) -> Job<I, O>` | Work for the [background](#17-background-jobs). |
| `app.export(&EXPORT, answer)` | Offers something to [other plugins](#18-other-plugins-exports). |
| `app.router(name, choose)` | Chooses the Instance for everybody who goes to a [Service](#choosing-the-instance-of-a-service). Since 1.5. |
| `app.login(decide)` | Decides who may come [onto the server](#who-may-come-onto-the-server). Since 1.11. |
| `app.on_message(topic, answer)` | Answers [messages](#19-beyond-the-instance-network) of the plugin's copies in other Instances. |
| `app.on_stop(handler)` | The last chance to store something: the Instance falls asleep, the server stops, or the plugin is reloaded. It does not run after a crash. |

What is registered can depend on the configuration and the Instance:

```rust,setup
if app.instance().service == "lobby" {
    app.command("play").run(|cx, ()| cx.reply("Take the compass"));
}
```

## 5. Commands and arguments

```rust,setup
app.command("fine")
    .alias("ticket")
    .about("Fine somebody")
    .permission("police.fine")
    .arg(arg::player("player"))
    .arg(arg::integer("amount").min(1).max(500))
    .arg(arg::text("reason").optional())
    .run(|cx, (player, amount, reason)| {
        let reason = reason.unwrap_or("no reason".into());
        player.tell(format!("You owe {amount}: {reason}"));
        cx.reply("Done");
    });
```

The server parses the line, checks it, completes it with Tab, colors it while it is typed, and tells people what is wrong and where. The handler only runs with arguments that fit.

| Function | What it does |
| --- | --- |
| `.about(text)` | Shown by `/help` and next to suggestions. |
| `.alias(name)` | Another name. |
| `.permission(name)` | Who lacks it neither sees nor runs the command or its subcommands. The server checks it on every run, whatever the client sends. |
| `.secret()` | Keeps what is typed behind it, such as a password, out of the log and from other plugins that hear of `PlayerCommand`. They only get the name of the command. Counts for subcommands, too. Since 1.8. |
| `.console()` | Lets the [console](#commands-in-the-console) run it, too. Counts for subcommands, too. Since 1.12. |
| `.arg(argument)` | Adds an argument, up to eight. |
| `.run(\|cx, args\| ...)` | What it does. This registers the command. |
| `.run_async(\|cx, args\| async move { ... })` | The same for a handler that waits for something. |
| `.group(\|g\| { ... })` | Gives it subcommands. This registers the command. |
| `.alone(\|cx\| ...)` | What a command with subcommands does without one. Comes before `.group`. |

**Handlers** get the context and a tuple with one value per argument: `()` for none, `(a,)` for one, `(a, b)` for two. They return nothing or a `Result<()>`. An error is shown to the player in red, so `?` and `atomic_sdk::fail("You are too poor")` are all the error handling a command needs.

**The context** has `cx.player`, the [`Player`](#7-players) who ran it, `cx.reply(text)`, and `cx.error(text)` for red text. Only players run a command, unless it is offered [to the console](#commands-in-the-console).

**Names** have lower case letters, digits, `-` and `_`, and may begin with a `/`: `app.command("/set")` is typed as `//set`. A plugin cannot take the name of a vanilla command, of `/instance`, `/server`, `/rank`, `/perm`, `/plugins`, `/network`, `/world`, `/setspawn`, `/unsetspawn`, `/npc`, `/holo`, `/hologram` or `/skin`, or of a command of another plugin in the same Instance. The server says so at the start.

### Subcommands

```rust,setup
app.command("home").about("Your homes").alone(|cx| cx.reply("Try /home set")).group(|home| {
    home.command("set").arg(arg::word("name")).run(|cx, (name,)| {
        let at = cx.player.info()?.position;
        storage::set(&format!("home/{}/{name}", cx.player.id), &at)?;
        cx.reply(format!("{name} is here now"));
        Ok(())
    });
    home.command("admin").permission("homes.admin").group(|admin| {
        admin.command("clear").arg(arg::known_player("player")).run(|_, (player,)| {
            for key in storage::keys(&format!("home/{}/", player.id))? {
                storage::remove(&key)?;
            }
            Ok(())
        });
    });
});
```

### Commands in the console

Since 1.12. With `.console()`, a command and its subcommands also work in the console of the server. In a Network it names the Instance: `fine Alice 5 --instance survival/main`. Without `.console()`, the console hears that the command only works in the game.

```rust,setup
app.command("coins").console().arg(arg::known_player("player").optional()).run(|cx, (player,)| {
    let who = match player {
        Some(player) => player,
        None if cx.player.is_console() => return atomic_sdk::fail("Say whose: coins <player>"),
        None => cx.player.clone(),
    };
    let coins: u32 = storage::get(&format!("coins/{}", who.id))?.unwrap_or(0);
    cx.reply(format!("{} has {coins}", who.name));
    Ok(())
});
```

- `cx.player` is then the console: `cx.player.is_console()` is true, its name is `Console`, and its id is `PlayerId::CONSOLE`, which no player has. Do not store anything for it as if it was a player.
- `cx.reply` and `cx.error` answer in the console, without colors. What comes after the handler is done, as in `run_async`, goes to the log.
- `cx.player.has(..)` is always true.
- The console is nowhere. `cx.player.info()` and everything else that needs somebody in the game fails with [`Gone`](#21-errors-crashes-and-logs) and "Only somebody in the game can do this", and `~` in a position is a mistake.
- When nobody is online, the Instance wakes up for the command and stays awake for at least ten seconds.
- The log has the whole line, also for a command with `.secret()`. `PlayerCommand` does not hear of it.

### Arguments

| Argument | The handler gets | Somebody types |
| --- | --- | --- |
| `arg::integer(name)` with `.min(n)`, `.max(n)` | `i64` | `12` |
| `arg::decimal(name)` with `.min(x)`, `.max(x)` | `f64` | `0.5` |
| `arg::boolean(name)` | `bool` | `true` |
| `arg::word(name)` | `String` | `home`, or `"my home"` in quotes |
| `arg::text(name)` | `String` | everything up to the end. Has to come last. |
| `arg::line(name, suggest)` | `String` | the same, completed word by word by you |
| `arg::choice(name, ["easy", "hard"])` | `String`, as in the list | one of the list |
| `arg::choice_by(name, all, key)` | a type of yours | the name of one of your things |
| `arg::custom(name, resolve, suggest)` | a type of yours | one word you understand yourself |
| `arg::player(name)` | `Player` | somebody who is in this Instance |
| `arg::network_player(name)` | `Player` | anybody who is on the Network right now. A plugin of a Service finds those in its Service, one of an Instance those who are here. Since 1.5. |
| `arg::known_player(name)` | `Player` | anybody who was ever on the Network, online or not |
| `arg::destination(name)` | `String` | a Service or Instance the player may go to |
| `arg::item(name)` | `String`, such as `minecraft:diamond` | `diamond` |
| `arg::block(name)` | `Block` | `oak_log[axis=y]` |
| `arg::block_pos(name)` | `BlockPos` | `~ ~1 ~` |
| `arg::dimension(name)` | `Dimension` | `the_nether` |
| `arg::duration(name)` | `std::time::Duration` | `90s`, `15m`, `1d12h` |

`.optional()` behind any of them lets it be left out; the handler gets an `Option`. Only optional arguments can follow an optional one.

`choice_by` suggests the things that exist at the moment and finds the one that was typed. The first closure gets the player, so it can leave out what they may not see:

```rust,setup
#[derive(Clone, Serialize, Deserialize)]
struct Warp { name: String, at: Position, staff: bool }

app.command("warp")
    .arg(arg::choice_by(
        "warp",
        |player| {
            let all: Vec<(String, Warp)> = storage::all("warp/")?;
            let staff = player.has("warps.staff");
            Ok(all.into_iter().map(|w| w.1).filter(|w| staff || !w.staff).collect())
        },
        |warp: &Warp| warp.name.clone(),
    ))
    .run(|cx, (warp,)| cx.player.teleport(warp.at));
```

`custom` takes a closure that turns the word into a value or an error, and one that proposes words. The server only shows proposals that go on from what is typed.

```rust,setup
let color = arg::custom(
    "color",
    |_player, typed| u32::from_str_radix(typed.trim_start_matches('#'), 16).map_err(|_| Error::failed("Write a color as #ff8800")),
    |_player, _typed| Ok(vec!["#ff0000".into(), "#00ff00".into()]),
);
app.command("paint").arg(color).run(|cx, (color,)| cx.reply(format!("{color:06x}")));
```

## 6. Events

`app.before::<E>(|e| ...)` is asked before something happens. `app.after::<E>(|e| ...)` hears of it at the beginning of the next tick, when everything it caused is done. The compiler says so when an event does not have that phase.

### Before

The handler gets `&mut Before<E>`, which reads like the event itself.

| Function | What it does |
| --- | --- |
| `e.deny("why")` | Keeps it from happening, and shows the player why above the hotbar. Handlers after this one are not asked. |
| `e.deny_silently()` | The same without a word. |
| `e.is_denied()` | Whether this handler denied it. |
| `e.<field> = ...` | Changes the event, for the fields marked *can be changed* below. Changes to others have no effect. |

Handlers run in order, and each sees the changes of those before it. The `after` event has what really happened.

If a handler crashes, or runs into its [time limit](#22-limits), what it was asked about **does not happen**. A plugin that protects something does not let everything through because of a bug.

While `PlayerDamage`, `PlayerDeath`, `Explosion`, `PlayerTeleport`, `ImpossibleMove`, `EntityDamage`, `EntityChangeBlock`, `MobSpawn`, and `BlockFire` caused by `Lightning`, `Explosion`, `Fireball` or `Dispenser` are being decided, the game is in the middle of its own work. The handler can look at everything, tell players something, use storage and start operations, but requests that change the game fail with `Unavailable`. Do them a tick later:

```rust,setup
app.before::<PlayerDamage>(|e| {
    if e.cause == "minecraft:fall" && e.player.has("vip.soft_landing") {
        e.deny_silently();
        let player = e.player.clone();
        spawn(async move {
            wait(1).await;
            let _ = player.give(Item::new("feather"));
        });
    }
});
```

A death can be denied, too. *Since 1.8.* Then the player goes on with half a heart where they are. Nobody sees the screen of the dead, nothing is dropped, and `after::<PlayerDeath>` does not come. Whatever killed them may still be there, so take them somewhere else in the next tick:

```rust,setup
app.before::<PlayerDeath>(|e| {
    e.deny_silently();
    let player = e.player.clone();
    spawn(async move {
        wait(1).await;
        let _ = player.teleport(Position::new(Dimension::Overworld, 0.5, 80.0, 0.5));
        let _ = player.restore();
    });
});
```

### All events

`player` is a [`Player`](#7-players), `pos` a `BlockPos`, `block` a `Block`, `item` an `Item`, `entity` an `Entity`, `hand` is `Hand::Main` or `Hand::Off`.

| Event | Phases | When | Fields |
| --- | --- | --- | --- |
| `BlockBreak` | before, after | A player breaks a block, or takes a liquid with a bucket. | `player`, `world`, `dimension`, `pos`, `block` |
| `BlockPlace` | before, after | A player places a block or empties a bucket. A door or bed is one event for its first half. | `player`, `world`, `dimension`, `pos`, `block` (the new one), `hand` |
| `BlockUse` | before, after | A player clicks a block with the use button: a chest, a door, or any block with something in the hand. Denying it also keeps the item from being used on the block. After only if it did something. | `player`, `world`, `dimension`, `pos`, `block`, `hand`, `item: Option<Item>` |
| `ItemUse` | before, after | A player presses the use button with an item, and no block or entity took the click. | `player`, `hand`, `item` |
| `LeftClick` | before | A player presses the attack button at a block, or at nothing: in the air or at something out of reach. Denied, the block is not dug, in any game mode. Hitting an entity is an `EntityAttack`. Since 1.11. | `player`, `world`, `dimension`, `pos: Option<BlockPos>` and `block: Option<Block>` (`None` when nothing is within reach), `item: Option<Item>` |
| `ItemConsume` | before, after | A player finishes eating or drinking. Denied, nothing is used up. Since 1.8. | `player`, `hand`, `item` as it was before |
| `ItemShoot` | before, after | A player lets go of a bow, fires a crossbow or throws a trident. Denied, no arrow is used up. Snowballs and the like are an `ItemUse`. Since 1.8. | `player`, `hand`, `item` (the weapon), `power: f32` (how far a bow was drawn, 0 to 1) |
| `ItemDrop` | before, after | A player throws an item away, with the key or out of a screen. Denied, it goes back. | `player`, `item` |
| `EntityUse` | before | A player clicks an entity with the use button. | `player`, `entity`, `hand`, `item: Option<Item>` |
| `EntityAttack` | before | A player hits an entity or another player. | `player`, `entity`, `item: Option<Item>` |
| `EntityDeath` | after | A mob dies. | `entity`, `killer: Option<Player>` |
| `PlayerDamage` | before, after | A player gets hurt. Not asked when the damage would do nothing anyway. | `player`, `amount: f32` (*can be changed*; half hearts before armor, afterwards the health that was lost), `cause: String` such as `minecraft:fall`, `attacker: Option<Entity>` |
| `PlayerDeath` | before, after | A player dies. Denied, they live on with half a heart; before only since 1.8. | `player`, `cause`, `attacker: Option<Entity>` |
| `PlayerRespawn` | after | A player comes back after dying. | `player` |
| `PlayerJoin` | after | A player is in this Instance now, from outside or from another Instance. | `player`, `first_time: bool` (never in this Instance before), `from: Option<String>` (the Instance they came from) |
| `PlayerLeave` | after | A player left this Instance. They cannot be talked to any more. | `player`, `to: Option<String>` (the Instance they went to, `None` when they are gone) |
| `Chat` | before, after | A player says something. | `player`, `message: String` (*can be changed*), `hidden: bool` (*can be changed*: with `true` the server does not show it, because your plugin does so itself. It still counts as said, for the log and for `after`. Since 1.8) |
| `PlayerCommand` | before | A player runs any command, vanilla ones included. | `player`, `line: String` without the slash, and without the arguments of a `.secret()` command |
| `Explosion` | before | Something explodes and would break blocks. Denied, it breaks none, but still hurts. | `world`, `dimension`, `x`, `y`, `z`, `blocks: Vec<BlockPos>` (*can be changed*: take out what is to stay), `source: Option<Entity>` |
| `NpcClick` | before, after | A player clicks an [NPC](#npcs-and-holograms) of a World: one of `/npc`, or one a plugin saved. Denied, its actions do not happen. Since 1.4. | `player`, `world`, `name`, `click`: `Click::Left`, `Right`, `ShiftLeft` or `ShiftRight` |
| `HologramClick` | before, after | The same for a hologram that has actions or is `clickable`. Since 1.4. | `player`, `world`, `name`, `page` (from 1), `click` |
| `PlayerMove` | before, after | A player gets into another block: on foot, flying, swimming, or on something they or somebody else steer. Denied, they are put back. Not for turning the head or moving within a block, nor for teleports, minecarts and whatever else the server moves. Since 1.6. | `player`, `world`, `dimension`, `from`, `to`: the blocks their feet leave and get into |
| `PlayerTeleport` | before, after | A player is teleported within this Instance, also to another dimension or World. Denied, they stay where they are; an ender pearl or chorus fruit is used up all the same. Not for coming back after dying, getting up from a bed or off something, nor when a World closes. Going to another Instance is `PlayerLeave` and `PlayerJoin`. Since 1.7. | `player`, `from: Position`, `to: Position`, `cause`: `TeleportCause::EnderPearl`, `ChorusFruit`, `NetherPortal`, `EndPortal`, `EndGateway`, `Command` (`/tp`, `/spreadplayers`, `/world tp` and others), `Plugin` (`teleport`, `teleport_to`), `Action` (of an NPC or a hologram) or `Spectate` |
| `PistonMove` | before | A piston extends or retracts, with blocks or without. Denied, it stays as it is until something next to it changes. Since 1.6. | `world`, `dimension`, `pos`, `block` (the piston), `extends: bool`, `blocks: Vec<BlockPos>` (those that move, where they are now), `to: Vec<BlockPos>` (where they go, in the same order), `breaks: Vec<BlockPos>` (those that break because they are in the way) |
| `LiquidFlow` | before | Water or lava flows into another block. Denied, it stays out until something next to it changes. Since 1.6. | `world`, `dimension`, `from`, `to`, `block` (what is there now), `liquid: Block` (as it will be there) |
| `BlockFire` | before | Fire starts, spreads, or burns a block. Not for the fire under end crystals in the End. Since 1.6. | `world`, `dimension`, `pos`, `block` (what is there now), `burns: bool` (the fire consumes `block`; otherwise it appears in the air), `cause`: `FireCause::Fire`, `Lava`, `Lightning`, `Explosion`, `Fireball`, `Dispenser` or `Player`, `from: Option<BlockPos>` (the fire or lava it comes from), `player: Option<Player>` (who lit it) |
| `PlayerInput` | after | A player presses or lets go of a key that moves them, also while they sit or are [frozen](#before-somebody-is-known). For vehicles and games with the keys. Since 1.13. | `player`, and which keys are down now: `forward`, `back`, `left`, `right`, `jump`, `sneak`, `sprint` |
| `HandSwap` | before | A player presses the key that swaps both hands, which is F for most. Denied, nothing is swapped, so the key can do something else, such as open a menu. Since 1.13. | `player` |
| `ImpossibleMove` | before | A player, or what they steer, moves in a way that the game does not allow: faster than they can run, up without a jump, or not down although nothing holds them. Denied, they go back to where they last were in order. Only with `ClaimsGround` they move on, and fall as far as they do. Not for players in creative or spectator mode. Since 1.9. | `player`, `vehicle: Option<Entity>` (what they steer), `from`, `to`: `Position`, `what`: `Impossible::RunsTooFast`, `LeapsTooFar`, `SwimsTooFast`, `IgnoresItem`, `IgnoresSneaking`, `IgnoresBlock`, `IgnoresLiquid`, `GlidesTooFast`, `JumpsTooHigh`, `Rises`, `Climbs`, `Hovers`, `Hangs`, `WalksOnLiquid`, `ClaimsGround`, `TooOften`, `RidesTooFast` or `RideFlies`, `beyond: f64` (blocks that this movement is too far; upwards, the height it gains by it), `total: f64` (what has added up lately, at most 100; with `ClaimsGround`, how far they have fallen) |
| `EntityDamage` | before | Something other than a player gets hurt: a mob, an armor stand, a boat or minecart, an item frame, a painting or an end crystal. Denied, nothing happens to it, and nobody sees the message. What a player hits is an `EntityAttack` first. Not for `/kill` and the void, nor when the damage would do nothing anyway. Since 1.14. | `entity`, `amount: f32` (half hearts before armor), `cause: String` such as `minecraft:arrow`, `attacker: Option<Entity>` (the archer rather than the arrow) |
| `EntityChangeBlock` | before | An entity changes a block without placing, digging or blowing it up: an enderman takes or puts one, a zombie breaks a door, a sheep eats grass, a villager harvests, a snow golem leaves snow, an arrow breaks a pot, or somebody tramples farmland or turtle eggs. Since 1.14. | `entity: Option<Entity>` (a player as well; who shot, for a projectile; `None` when nobody did), `world`, `dimension`, `pos`, `block` (what is there now) |
| `MobSpawn` | before | A mob is about to appear without anybody making it. Not for spawn eggs, commands, breeding, raids, mobs of structures, nor what a mob turns or splits into. Since 1.14. | `kind: String` such as `minecraft:zombie`, `position`, `cause`: `SpawnCause::Natural`, `Terrain` (an animal that comes with new land) or `Spawner` |

An `Entity` has `id` (a number, while it is loaded), `uuid`, `kind` such as `minecraft:zombie`, `position`, and `player: Option<Player>` when it is one. `entity.is("zombie")` compares the kind.

`PlayerMove`, `PistonMove`, `LiquidFlow`, `BlockFire`, `EntityDamage` and `MobSpawn` come far more often than the others. A server without a handler for them does not notice them, but every handler runs each time: many players, a flood or a forest fire mean hundreds of calls in a tick. Decide by position first, and do not ask the server for anything before that.

Do not act on every `ImpossibleMove`. The server does not see everything that moves a player, so honest ones get a few with a small `total`. Each movement in order takes 0.02 off it, and denying one leaves 0.25 of it at most. The plugin [`anticheat`](../plugins.md#anticheat) waits until it is more than 1. Without a handler the server does not look for such movements at all.

A plugin that keeps players out of a place needs `PlayerMove` and `PlayerTeleport`, as ender pearls are teleports:

```rust,setup
app.before::<PlayerTeleport>(|e| {
    if e.cause == TeleportCause::EnderPearl && e.to.x > 100.0 {
        e.deny("No pearls in here");
    }
});
```

A nether portal on the other side is made before plugins are asked, and stays there when they deny it.

What plugins do themselves fires no block events, though water they place flows, and fire they light spreads, like any other. Commands they run have the usual consequences: `/damage` asks about the damage.

## 7. Players

A `Player` is an `id: PlayerId` and a `name: String`. It is a plain value: keep it, compare it, store it, send it to another Instance. The id stays the same across transfers, reconnects and renames. In a command, it can also be [the console](#commands-in-the-console), which `player.is_console()` tells.

What needs the player themselves is asked of the server each time. When they are not in this Instance any more, it fails with [`Gone`](#21-errors-crashes-and-logs). Functions that only show something have no result; showing something to somebody who left does nothing.

| Function | What it does |
| --- | --- |
| `player.info() -> Result<PlayerInfo>` | Where they are and how they are, see below. |
| `player.tell(text)` | A line of chat. |
| `player.action_bar(text)` | A line above the hotbar. |
| `player.title(title, subtitle)` | Large text in the middle of the screen. |
| `player.title_for(title, subtitle, [0, 25, 5])` | With the ticks it comes up, stays and goes away. Since 1.8. |
| `player.sound(name)` | Plays a sound to this player, such as `entity.experience_orb.pickup`, or one of a [resource pack](../resource-packs.md), such as `fish:splash`. |
| `player.sound_at(name, volume, pitch)` | With a volume, and a pitch from 0.5 to 2. Since 1.8. |
| `player.has(permission) -> bool` | Whether they have a [permission](#20-permissions) here. |
| `player.teleport(position) -> Result<()>` | Within this Instance, also to another dimension or [World](#worlds). Fails with `Forbidden` when another plugin denies the `PlayerTeleport`. |
| `player.transfer(destination)` | To another Instance, see [transfers](#16-transfers). |
| `player.transfer_to(destination, position)` | To a certain place in another Instance. Since 1.5. |
| `player.teleport_to(&other)` | To another player, [wherever they are](#to-a-place-or-to-somebody). Since 1.5. |
| `player.kick(reason) -> Result<()>` | Off the server. |
| `player.set_gamemode(GameMode::Creative) -> Result<()>` | `Survival`, `Creative`, `Adventure` or `Spectator`. |
| `player.set_health(half_hearts) -> Result<()>` | Up to their maximum. 0 kills. |
| `player.set_food(points) -> Result<()>` | 0 to 20. |
| `player.restore() -> Result<()>` | As somebody new: full health, food and breath, no effects, no fire, no cooldowns, and a fall begins anew. Items, experience and the place stay. Not for the dead. Since 1.8. |
| `player.set_experience(level, progress) -> Result<()>` | The number on the experience bar, and how full it is, from 0 to 1. Since 1.8. |
| `player.set_cooldown(item, ticks) -> Result<()>` | Nobody can use an item such as `bow` for this long, and the client draws that over it. 0 ends it. Since 1.8. |
| `player.freeze(true) -> Result<()>` | Keeps them where they are, in the air as well. They can still look around, use what they hold and be teleported. It ends with `false`, or when they leave the Instance. Since 1.8. |
| `player.fly(true) -> Result<()>` | Begins to fly, or stops with `false`. Who stands on the ground stops at once, so teleport them into the air right after it. Fails with `Unavailable` outside creative and spectator mode, and when a spectator should stop. Since 1.11. |
| `player.hold_name(true) -> Result<()>` | While they are connected, nobody else can join with their name. Otherwise the newest connection ends the one before it. Counts in all Instances until it is `false`. Since 1.8. |
| `player.inventory() -> Result<Vec<Option<Item>>>` | 41 slots: 0–8 hotbar, 9–35 main part, 36–39 boots to helmet, 40 off hand. |
| `player.held_item() -> Result<Option<Item>>` | What is in the main hand. |
| `player.looks_at(range) -> Result<Option<Target>>` | The block they look at, up to 512 blocks away: `pos`, `block`, and `face`, one step out of the side that was hit. Since 1.3. |
| `player.set_slot(slot, Option<Item>) -> Result<()>` | Puts something into one of those slots, or empties it. |
| `player.set_inventory(vec![...]) -> Result<()>` | Replaces all 41 slots with one call. Those the list does not reach become empty, and so does what the mouse holds. Since 1.8. |
| `player.fits(&item) -> Result<u32>` | How many of `item.count` there is room for. |
| `player.give(item) -> Result<u32>` | Puts items into the inventory. Gives back how many did **not** fit. |
| `player.take(item) -> Result<bool>` | Takes `item.count` items with this id and data. Takes none and gives back `false` when there are not enough. |
| `player.sidebar(title, lines)` | See [the sidebar](#11-the-sidebar). |
| `player.clear_sidebar()` | Takes it away. |
| `player.boss_bar(name, bar)`, `player.clear_boss_bar(name)` | See [boss bars](#boss-bars). Since 1.13. |
| `player.close_dialog()` | Closes the [dialog](#dialogs) they have open. Since 1.13. |

`PlayerInfo` has `id`, `name`, `position: Position`, `gamemode`, `health`, `max_health`, `food`, `level`, `sneaking`, `ping_ms`, `held_slot`, `rank: RankInfo` with the `name`, `prefix`, `suffix` and `weight` of the rank they show, and since 1.8 `connection`: a number that stays the same in all Instances and is another one whenever they join the Network anew, until the server stops. Since 1.13 it has `resource_pack`: whether they see the [resource pack](../resource-packs.md) of the server.

```rust,handler
let info = player.info()?;
if info.position.distance(&Position::new(Dimension::Overworld, 0.5, 64.0, 0.5)) < 10.0 {
    player.title(Text::new("Welcome").gold(), "to the middle of the world");
}
```

For effects, particles and much else, use [`server::run_command`](#13-the-instance-server).

### Before somebody is known

*Since 1.8.* With `online_mode = false` players are whoever they say they are, and the rank `admin` belongs to a name. A plugin that asks for a password first needs a place where that does no harm:

```rust,setup
if app.instance().service == "auth" {
    // Not even an admin has a command here, apart from this one.
    app.only_commands();
    app.after::<PlayerJoin>(|e| {
        let _ = e.player.freeze(true);
    });
    app.command("login").secret().arg(arg::text("password")).run_async(|cx, (password,)| async move {
        if password != "swordfish" {
            return atomic_sdk::fail("Wrong password");
        }
        // Counts for this connection only.
        memory::set(&format!("in/{}", cx.player.id), &cx.player.info()?.connection)?;
        cx.player.hold_name(true)?;
        cx.player.transfer("lobby").await?;
        Ok(())
    });
}
```

- `only_commands` counts for the Instance of the copy that calls it. If several plugins do, the commands of all of them are there. It stays when the plugin crashes.
- `player.has` is false for everybody there, and vanilla features for operators do not work either.
- [`feature_player_visibility = false`](../features.md#feature_player_visibility) keeps the players of such an Instance from seeing each other.

The plugin [auth](../auth.md) is a complete one.

## 8. Text

Everything that takes text takes a `&str`, a `String` or a `Text`. A `Text` has colors and actions.

```rust,handler
player.tell(
    Text::new("Bob wants to trade. ")
        .yellow()
        .append(Text::new("[Accept]").green().bold().on_click_run("/trade accept").on_hover("Click to accept")),
);
```

| Function | What it does |
| --- | --- |
| `Text::new(text)` | Words. |
| `Text::translate(key, with)` | Something the client says in its own language, such as `Text::translate("item.minecraft.diamond", [])`. |
| `.color("#ff8800")` | A color as `#rrggbb` or by name. |
| `.black()` `.dark_blue()` `.dark_green()` `.dark_aqua()` `.dark_red()` `.dark_purple()` `.gold()` `.gray()` `.dark_gray()` `.blue()` `.green()` `.aqua()` `.red()` `.light_purple()` `.yellow()` `.white()` | The colors of the game. |
| `.bold()` `.italic(bool)` `.underlined()` `.strikethrough()` | Style. |
| `.append(more)` | Adds text behind. It takes over the style unless it has its own. |
| `.font("fish:icons")` | A font of a [resource pack](../resource-packs.md), whose letters can be pictures. Since 1.13. |
| `.no_shadow()` | Without the shadow letters have in most places, for pictures. Since 1.13. |
| `.on_click_run(command)` | The player who clicks runs a command, with their own permissions. |
| `.on_click_suggest(command)` | Puts a command into their chat line. |
| `.on_click_open(url)` | Opens a page. |
| `.on_hover(text)` | Shown under the mouse. |
| `.plain()` | The words without style. |

Color codes such as `&a` or `§a` are not read. Use `.green()`.

Minecraft closes the connection when it gets text it cannot read, so the server puts right what it can and leaves out the rest: a color it does not know, and a link that is neither `http` nor `https`. A link without either gets `https://`.

## 9. Items

```rust,handler
let ticket = Item::new("paper")
    .count(2)
    .name(Text::new("Ticket").aqua())
    .lore(["Valid for one ride", "Keep it safe"])
    .glint(true)
    .with_data("ride", "coaster");
player.give(ticket)?;

if let Some(item) = player.held_item()? {
    if item.is("paper") && item.data("ride") == Some("coaster") {
        player.take(Item::new("paper").with_data("ride", "coaster"))?;
    }
}
```

| Function | What it does |
| --- | --- |
| `Item::new(id)` | One item. `diamond` and `minecraft:diamond` are the same. |
| `.count(n)` | How many. More than a stack becomes several stacks when it is given. |
| `.name(text)` | The name, upright unless you say otherwise. |
| `.lore([lines])` | Lines below the name. |
| `.glint(bool)` | The shine of enchanted items. |
| `.component(name, snbt)` | Any vanilla item component, with its value as in `/give`: `.component("enchantments", "{sharpness: 5}")`, `.component("unbreakable", "{}")`, `.component("max_stack_size", "1")`. |
| `.with_data(key, value)` | A value only plugins see. It stays with the item wherever it goes. |
| `.data(key) -> Option<&str>` | Reads it. |
| `.is(id) -> bool` | Compares the id. |

The fields are `id`, `count`, `components` (everything vanilla, by name, as SNBT) and `data`. Mark your own items with data and look for it, rather than comparing names: players can rename items on an anvil.

## 10. Menus

A menu is a chest screen whose items are buttons. Nobody can take or put in anything while it is open, neither in the menu nor in their own inventory.

```rust,handler
let open = Menu::new("Vote")
    .rows(1)
    .button(3, Item::new("lime_wool").name("Yes"), |click| {
        click.player.tell("Thank you");
        click.menu.close();
    })
    .button(5, Item::new("red_wool").name("No"), |click| click.menu.close())
    .item(4, Item::new("paper").name("More mobs?"))
    .on_close(|_player_id| info!("One vote is over"))
    .show(player)?;
open.set(4, None);
```

| Function | What it does |
| --- | --- |
| `Menu::new(title)` | Three rows, empty. |
| `.rows(1..=6)` | Rows of nine slots. |
| `.item(slot, item)` | Something to look at. Slots count from 0 at the top left. |
| `.button(slot, item, \|click\| ...)` | Something to click. |
| `.on_close(\|player_id\| ...)` | Runs a tick after the menu is gone, however that came about. |
| `.show(&player) -> Result<OpenMenu>` | Opens it, instead of what the player had open. |

A `MenuClick` has `menu: OpenMenu`, `player`, `slot`, and `click`: `Click::Left`, `Right`, `ShiftLeft`, `ShiftRight` or `Other`. An `OpenMenu` can `.set(slot, Option<Item>)` and `.close()`.

Clicks arrive one after the other. The second click of somebody who clicks very fast finds everything as the first one left it, as long as the handler does its work without waiting.

### Dialogs

*Since 1.13.* A `Dialog` is a window of the game with text, questions and buttons. It is the way to let somebody type something without a command.

```rust,handler
Dialog::new("Name your boat")
    .text("Everybody will see it.")
    .input("name", "Name", "", 20)
    .choice("sail", "Sail", [("red".to_string(), "Red"), ("blue".to_string(), "Blue")], 0)
    .toggle("flag", "With a flag", true)
    .button("Done", |a| {
        let flag = if a.is_on("flag") { " with a flag" } else { "" };
        a.player.tell(format!("{} has a {} sail{flag}", a.text("name"), a.text("sail")));
    })
    .button("Never mind", |_| {})
    .show(player)?;
```

| Function | What it does |
| --- | --- |
| `Dialog::new(title)` | |
| `.text(text)`, `.item(item)` | Something to read, or an item with its tooltip. |
| `.input(name, label, initial, max_length)`, `.input_lines(name, label, lines, max_length)` | A line to type into, or several. |
| `.toggle(name, label, on)` | Yes or no. |
| `.choice(name, label, options, initial)` | One of several: what the answer is, and what stands there. |
| `.slider(name, label, from, to, step, initial)` | A number. |
| `.button(label, \|answer\| ...)` | At least one. Pressing it closes the window. |
| `.button_with(label, hint, \|answer\| ...)` | With words under the mouse. |
| `.columns(n)` | Buttons next to each other, 2 unless it is set. |
| `.must_answer()` | Escape does not close it. |
| `.show(&player) -> Result<()>` | Opens it, instead of what the player had open. |

An `Answer` has the `player`, and `.text(name)`, `.number(name)` and `.is_on(name)` for what they filled in. The server only lets through what the window allows: a text is no longer than it may be, a choice is one of the options, and a number is between both ends. Within that, anything can be in a text, also several lines and characters nobody can type, so check it like the argument of a command.

What somebody types is not in the log. Only the latest dialog of a player can be answered, once, and not after the plugin was loaded anew. Minecraft does not tell when somebody closes one with Escape.

What goes to the server is a `Dialog` of `atomic_sdk::api`, with its `body` of `DialogBody`, its `questions` of `Question` and its `buttons` of `DialogButton`.

## 11. The sidebar

```rust,handler
player.sidebar(Text::new("Survival").gold(), ["Money: $20".to_string(), "".into(), format!("Hi, {}", player.name)]);
```

At most 15 lines. Send the whole list whenever something may have changed: the server only tells the client about lines that are different, and nothing flickers. It stays until it is replaced or cleared, the player leaves the Instance, or the plugin is reloaded. All plugins share the one sidebar of a player; the last one wins. While it is there, it covers what `/scoreboard` shows in the sidebar.

Gathering the values may take a while, so do that in a [job](#17-background-jobs), as the [reference scoreboard](../../plugins/scoreboard/src/lib.rs) does.

### Boss bars

*Since 1.13.*

```rust,handler
player.boss_bar("storm", BossBar::new(Text::new("The storm is coming").red(), 0.8).color(BarColor::Red));
```

A `BossBar` has a `title`, a `progress` from 0 to 1, a `color` (`BarColor::Pink`, `Blue`, `Red`, `Green`, `Yellow`, `Purple` or `White`) and `notches`: 0, 6, 10, 12 or 20 pieces. Set it as often as you like under the same name: only what is different is sent. It stays until `player.clear_boss_bar(name)`, the player leaves the Instance, or the plugin stops. A player can have 16, of all plugins.

## 12. Blocks and dimensions

`Dimension::Overworld`, `Dimension::TheNether` and `Dimension::TheEnd` are the dimensions of the first World of this Instance. For another one, or for wherever a player is, see [Worlds](#worlds).

```rust,handler
let at = player.info()?.position.block();
let floor = Dimension::Overworld.block(at.offset(0, -1, 0))?;
if floor.is("grass_block") && floor.property("snowy") == Some("false") {
    Dimension::Overworld.set_block(at.offset(0, -1, 0), "oak_log[axis=x]")?;
}
Dimension::Overworld.fill(Area::new(at.offset(-5, 10, -5), at.offset(5, 10, 5)), "glass")?;
```

| Function | What it does |
| --- | --- |
| `dimension.block(pos) -> Result<Block>` | |
| `dimension.set_block(pos, block) -> Result<bool>` | Whether it changed anything. |
| `dimension.set_blocks(vec![(pos, block)]) -> Result<bool>` | Many at once, up to 32,768. |
| `dimension.fill(area, block) -> Result<u32>` | A box of up to 32,768 blocks. How many changed. |
| `dimension.watch(area) -> Result<Zone>` | Hears who goes in and out, see [zones](#zones). Since 1.8. |
| `dimension.generate(chunks) -> Operation<Generated>` | Makes terrain before anybody is there, see [generating terrain ahead](#generating-terrain-ahead). Since 1.10. |
| `dimension.read(area) -> Result<...>` | A box of up to 32,768 blocks. `.get(pos) -> Option<&Block>` reads one; `.palette` lists the kinds that occur. |

Each call crosses the border of the plugin, which takes a few microseconds. For more than a handful of blocks, `set_blocks`, `fill` and `read` are far quicker than one call per block.

- A `Block` is text such as `minecraft:oak_log[axis=y]`. `.name()`, `.is("oak_log")`, `.is_air()`, `.property("axis")`. Wherever a block is wanted, a `&str` does.
- A `BlockPos` has `x`, `y`, `z`, `BlockPos::new(x, y, z)` and `.offset(x, y, z)`.
- A `Position` has `world`, `dimension`, `x`, `y`, `z`, `yaw` and `pitch`, `Position::new(dimension, x, y, z)` in the first World, `.in_world(world)`, `.space()`, `.block()` and `.distance(&other)`, which ignores World and dimension.
- An `Area` is a box with both corners: `Area::new(a, b)` with any two corners, `Area::around(center, radius)` over the whole height, `.contains(pos)`, `.contains_position(&position)`. In a configuration it reads `area = { from = [0, 60, 0], to = [31, 100, 31] }`.

Changes by plugins update neighbours like `/fill` does: sand falls, redstone reacts. They fire no block events. Containers that are replaced drop nothing.

### Zones

*Since 1.8.* A `Zone` is a box the server watches for your plugin: a goal, the void below an arena, a door that opens by itself.

```rust,setup
let goal = Area::new(BlockPos::new(-1, 60, 20), BlockPos::new(1, 62, 22));
Dimension::Overworld
    .watch(goal)?
    .on_enter(|player| server::broadcast(format!("{} scored", player.name)))
    .on_leave(|player| player.action_bar("Well done"));
```

| Function | What it does |
| --- | --- |
| `zone.on_enter(\|player\| ...)` | When somebody comes in. Those who are inside already come in in the next tick. |
| `zone.on_leave(\|player\| ...)` | When somebody goes out, also by a teleport. Who leaves the Instance is only a `PlayerLeave`. |
| `zone.remove()` | Stops it. |

- The plugin only runs when somebody crosses the border. That costs far less than a timer that asks for everybody's position in every tick, and misses nobody: who falls or flies right through within a tick comes in and goes out. Who is teleported past does not.
- It counts where the feet are, as with `area.contains_position`. Spectators count as well.
- The area can be of any size. For everything below a height: `Area::new(BlockPos::new(-10_000, -2048, -10_000), BlockPos::new(10_000, 40, 10_000))`.
- Handlers run at the beginning of the next tick and can do everything, teleports included.
- A zone is there until it is removed, the plugin stops or its World is deleted. Watch in `setup` what is always there.

### Worlds

*Since 1.1.* An Instance has a first World, `World::FIRST`, and can have [more](../worlds.md). Positions and the events about blocks say which `world` they are about.

A `Space` is a dimension of a World. It has all functions of the table above, so this works wherever somebody is:

```rust,handler
let here = player.info()?.position;
here.space().set_block(here.block().offset(0, -1, 0), "gold_block")?;
World::named("farms")?.at(Dimension::Overworld).set_block(BlockPos::new(0, 64, 0), "stone")?;
```

**Compare the World as well** when you protect or count something at fixed places. `e.dimension == Dimension::Overworld` is true in the overworld of every World:

```rust,setup
app.before::<BlockBreak>(|e| {
    if e.world.is_first() && e.dimension == Dimension::Overworld && e.pos.y < 0 {
        e.deny("Not that deep");
    }
});
```

| Function | What it does |
| --- | --- |
| `World::named(name) -> Result<World>` | Fails if this cannot be a name. Whether there is such a World shows once it is used: then it is `Gone`. |
| `world.name()`, `world.is_first()`, `world == "farms"` | |
| `world.at(dimension) -> Space` | |
| `worlds::list() -> Vec<WorldInfo>` | All that are open, the first one first. |
| `worlds::get(name) -> Result<WorldInfo>` | One of them. |
| `worlds::create(world, source).await -> Result<WorldInfo>` | Makes one. It stays until somebody deletes it, also after a restart. |
| `worlds::reset(world) -> Result<()>` | Undoes everything that happened in it since it was made. |
| `worlds::delete(world) -> Result<()>` | Takes it away. |

- A `WorldInfo` has `world`, `kind` (`normal`, `flat`, `empty`, `nether` or `end`), `made_from: Option<String>`, `spawn: Position` and `players`.
- A `WorldSource` is `WorldSource::terrain("flat")`, `WorldSource::Terrain { kind, seed }`, `WorldSource::schematic("lighthouse.schem")` for a file in `schematics/`, or `WorldSource::copy_of(world)`.

An arena that is as new for every round:

```rust,handler
async fn enter(player: &Player, arena: World) -> Result<()> {
    let info = match worlds::get(arena.name()) {
        Ok(info) => {
            worlds::reset(arena)?;
            info
        }
        Err(_) => worlds::create(arena, WorldSource::schematic("lighthouse.schem")).await?,
    };
    player.teleport(info.spawn)
}

let (player, arena) = (player.clone(), World::named("arena-1")?);
spawn(async move {
    if let Err(e) = enter(&player, arena).await {
        player.tell(e.message);
    }
});
```

Making a World happens beside the game and takes a moment. `reset` and `delete` first send everybody who is there to the spawn of the Instance, and then do their work at once, which can take some milliseconds.

### Large edits

*Since 1.3.* The module `edit` changes millions of blocks at once. The server works an edit out beside the game and only puts the result in place during ticks. [Large edits](edits.md) lists all actions, patterns and masks.

```rust,handler
use atomic_sdk::edit::{Action, Region, Session};

let (player, space) = (player.clone(), player.info()?.position.space());
spawn(async move {
    let session = Session::of(&player);
    let region = Region::cuboid(BlockPos::new(-100, 60, -100), BlockPos::new(100, 120, 100));
    let done = session.edit(space, Action::replace("stone,andesite", "70%stone_bricks,30%cracked_stone_bricks")).region(region).await;
    match done {
        Ok(done) => player.tell(format!("{} blocks in {:.0} ms", done.changed, done.millis)),
        Err(e) => player.tell(e.message),
    }
});
```

| Function | What it does |
| --- | --- |
| `Session::of(&player)`, `Session::new(name)` | A clipboard and a history, for a player or for anything else. Other plugins have their own. |
| `session.edit(space, action)` | Describes an edit. It begins with `.await` or `.start()`, which gives an [operation](#15-waiting-spawn-wait-and-operations). |
| `.region(region)` | Where. |
| `.mask(mask)` | Only blocks that fit may change. |
| `.limit(blocks)` | Fails and changes nothing if there would be more. |
| `.forget()` | Without undo, which saves memory. |
| `.seed(n)` | Chance comes out the same every time. |
| `session.undo(times)`, `session.redo(times)` | Operations, too. |
| `session.state() -> Result<EditSession>` | `clipboard` (its size), `undo` and `redo` (how many edits). |
| `edit::check_pattern(text)`, `edit::check_mask(text)` | Whether they can be read, with an error that says what is wrong. |

- An `Edited` has `changed`, `edits` (how many were undone or redone), `millis`, `from` and `to` (corners of what it was about), `blocks` and `names`.
- Edits of one session come one after the other, so there is no need to wait for a copy before the paste. Those of other sessions go on at the same time.
- Large edits do **not** update neighbours, unlike `set_blocks` and `fill`, and fire no events.

### Generating terrain ahead

Since 1.10. New land takes a moment to generate when players get there first. A plugin can have it made before, as [pregen](../../plugins/pregen/src/lib.rs) does for whole worlds:

```rust,handler
let space = player.info()?.position.space();
// Chunks, which are blocks divided by 16.
let chunks = (-8..8).flat_map(|x| (-8..8).map(move |z| (x, z))).collect();
spawn(async move {
    match space.generate(chunks).await {
        Ok(g) => info!("{} new chunks, {} bytes, {} were there already", g.made, g.bytes, g.there),
        Err(e) => warn!("No terrain: {e}"),
    }
});
```

- At most 1024 chunks in one call. A few calls of 64 under way at a time keep the server as busy as it can be, and squares of 8 by 8 chunks that begin at a multiple of 8 are stored best.
- The server uses all processors but one for it, at a low priority, and begins no new chunks while players wait for theirs.
- It changes nothing in the game: no event is fired, nothing is loaded, and the blocks are the same that players would have got.
- The terrain stays on the disk until somebody deletes it, about 5 KB a chunk in the Overworld. [Running plugins](../plugins.md#pregen) tells where.
- The Instance does not fall asleep while it waits for such a call.
- It fails for a flat Overworld, which has nothing to generate, beyond 1,875,000 chunks from the middle, and when less than 1 GiB is free on the disk. Without any chunks, `generate(vec![])` only tells whether it is possible.

### NPCs and holograms

*Since 1.4.* They stand somewhere without being part of the game: only packets, never ticked. An `Npc` is a player, a mob or a thing with a name above it, a `Hologram` is text, items and heads in the air. [NPCs and holograms](figures.md) has every setting and more examples.

```rust,setup
let at = Position::new(Dimension::Overworld, 0.5, 64.0, 0.5);
Npc::new("villager")
    .line("&6&lShop")
    .line("&7Click me")
    .show(at)?
    .on_click(|c| c.player.tell("Welcome to the shop"));

let board = Hologram::new()
    .line("<rainbow>Welcome</rainbow>, {NAME}!")
    .line("&7Rounds played: &f{rounds}")
    .value("rounds", "0")
    .show(Position { y: 67.0, ..at })?;
app.command("round").run(move |_, ()| board.set("rounds", "1"));
```

| Function | What it does |
| --- | --- |
| `Npc::player()`, `Npc::new(kind)`, `Hologram::new()` | Describes one. Settings such as `.skin("Notch")`, `.pose(Pose::Sitting)` or `.background("default")` are in [figures.md](figures.md#npcs). |
| `.line(line)` | A text with colors such as `&6`, places such as `{ONLINE}` and effects such as `<rainbow>`; a `Text`; or `Line::icon(&item)`, `Line::head(&item)`, `Line::small_head(&item)`, `Line::player_head(name)`, `Line::entity(kind)`, `Line::empty()`. In holograms with `.height(blocks)` and `.offset(x, z)`. |
| `Line::escape(text) -> String` | Makes sure nothing in it is read as a color or place. For what players typed. |
| `.value(name, text)` | A place of your own such as `{rounds}`, and what stands there at first. |
| `figure.show(position) -> Result<Shown>` | Puts it there for everybody, until it is removed or the plugin stops. |
| `figure.show_to(&player, position) -> Result<Shown>` | For one player, until they leave the Instance. |
| `shown.on_click(\|c\| ...)` | `c` has `player`, `click`, `page` and `shown`. |
| `shown.set(name, text)`, `shown.set_for(&player, name, text)` | Another value, for everybody or for one player. The best way to text that changes. |
| `shown.change(&figure) -> Result<()>` | Puts something else in its place. |
| `shown.move_to(position) -> Result<()>` | Also in every tick, to let it walk. |
| `shown.glide_to(position, ticks) -> Result<()>` | Holograms and [rigs](figures.md#rigs): clients move it by themselves for up to 59 ticks. |
| `shown.play(motion)`, `shown.rest()` | Rigs: do something, such as jump, and go back to the usual motion. Since 1.13. |
| `shown.turn_page(&player, page)` | Holograms: another page for one player, from 1. |
| `shown.hide_from(&player)`, `shown.show_to(&player)` | Who sees it. |
| `shown.remove()`, `shown.remove_after(ticks)` | |
| `npcs::save(name, &npc, position) -> Result<()>` | Puts one into the file of a World for good, or in the place of one this plugin saved before. |
| `npcs::get(world, name) -> Result<Npc>` | One of a World, also of people and other plugins. |
| `npcs::list(world) -> Result<Vec<SavedFigure>>` | All of them: `name`, `position`, and `plugin`, who may change it. |
| `npcs::delete(world, name) -> Result<()>` | Takes away one this plugin saved. |
| `holograms::save`, `holograms::get`, `holograms::list`, `holograms::delete` | The same for holograms. |

Since 1.13 there is a third kind: a `Rig` is a model made of parts that move, such as a fish or a pet. [Rigs](figures.md#rigs) has all about it.

- `Shown` is a small number that can be copied into handlers. Keep it, or you cannot change it any more. It fails with `Gone` once it is removed.
- Show in `setup` what is always there. A job runs the setup, too, and only pretends to show something.
- A click on what is only shown goes to its `on_click`. Clicks on saved ones are the events `NpcClick` and `HologramClick`.
- Only this plugin can change what it shows. Of saved ones, it can change those it saved, and those somebody gave it with `/npc set plugin <plugin>`; others are `Forbidden`.
- `npcs::save` writes a file. Do it when something is set up, not in every tick. The plugin does not wait for the disk: the figure is there at once, the file follows a moment later, and if it cannot be written, the log says so.

## 13. The Instance: `server`

| Function | What it does |
| --- | --- |
| `server::players() -> Vec<Player>` | Everybody in this Instance. |
| `server::find_player(name) -> Option<Player>` | Somebody in this Instance by name. |
| `server::broadcast(text)` | A line of chat for everybody in this Instance. |
| `server::stats() -> Stats` | `tick` (age of the Instance), `mspt`, `tps`, `players`, `max_players`, `network_players`. |
| `server::timings() -> Result<Timings>` | Where the time of the latest tick went, in milliseconds: `tick` (counts up with every tick), `total`, and `parts` by name: `plugins`, `players`, `mobs`, `tracking`, `items`, `tnt`, `block_entities`, `fluids`, `redstone`, `block_updates`, `random_ticks`, `spawning`, `environment`, `chunks`, `saving` and `other`. Only measured while a plugin asks, so the first call fails with `Unavailable`; ask in every tick. Not in jobs. |
| `server::usage() -> Result<Usage>` | What the server uses of its machine, with all of its Instances. See [below](#what-the-server-uses). |
| `server::spawn_point() -> Result<BlockPos>` | The spawn of the first World, which `/setworldspawn` moves. |
| `server::spawn_place() -> Result<Position>` | Where those come in who join this Instance for the first time: the place of [`/setspawn`](../worlds.md#the-spawn-of-an-instance), in any World, or the spawn of the first one. Since 1.14. |
| `server::landing(place) -> Result<Option<Position>>` | Where somebody can stand who goes to this place: there, on the ground below, above the blocks that fill it, or nearby if that would hurt. `None` if there is no such place. Ask it before you `teleport` somebody to a place that was stored some time ago. Since 1.14. |
| `server::names(Registry::Block) -> Vec<String>` | All there are, without `minecraft:`. Also `Item`, `Biome`, `Entity` and `Feature`. Since 1.3. |
| `server::random(bytes) -> Result<Vec<u8>>` | Up to 1024 bytes nobody can guess, for codes and the salt of passwords. Also in jobs. Since 1.8. |
| `server::now_ms() -> u64` | Milliseconds since 1970. `std::time` does not work in plugins. |
| `server::run_command(line) -> Result<CommandResult>` | Runs a vanilla command with the rights of a command block, at the spawn of the overworld. `success: bool` and `result: i32`, as for `/execute store`. Nobody sees any output. |
| `server::run_command_at(&position, line) -> Result<CommandResult>` | The same as if the command block stood there, also in another [World](#worlds): `particle`, `playsound` and `summon` are about that World then, and so are `time` and `weather`. Since 1.13. |
| `server::snapshot()`, `server::sleep_ms(ms)` | Only in [jobs](#17-background-jobs). |

`run_command` reaches most of what has no function of its own:

```rust,handler
let name = &player.name;
server::run_command(&format!("effect give {name} speed 30 1 true"))?;
server::run_command(&format!("experience add {name} 5 levels"))?;
server::run_command(&format!("execute at {name} run summon firework_rocket"))?;
let day = server::run_command("time query day")?.result;
```

It cannot run `/op`, `/ban`, `/whitelist`, `/stop` and other commands above the level of command blocks, nor commands of plugins.

### What the server uses

`server::usage()` gives a `Usage`:

| Field | |
| --- | --- |
| `at` | When it was measured, in milliseconds. Only good for comparing. |
| `cpu`, `cores` | Processor time of the server in milliseconds, and how many cores it may use. |
| `memory`, `memory_limit` | Bytes of memory it has, and may have at most. |
| `received`, `sent` | Bytes from players and to players, as they go over the network. |
| `machine_cpu`, `machine_cores` | Processor time of everything on the machine, and all of its cores. |
| `machine_memory`, `machine_memory_total` | Bytes of memory in use on the machine, and all it has. |

`cores` and `memory_limit` are the limits of the container, service or job the server runs in, or those of the machine without any. `cores` can be a part of one, such as 1.5.

Times and bytes count up. `usage.since(&before)` compares two measurements and gives an `Option<Load>`: `cpu` (from 0 to 1, where 1 is all the server may use), `machine_cpu` (1 is every core of the machine), and `received` and `sent` in bytes per second. It is `None` if no time went by, as an answer can be up to 40 milliseconds old. Leave about a second between the two, because systems count processor time in steps of 10 milliseconds and more.

```rust,handler
let before = server::usage()?;
spawn(async move {
    wait(20).await;
    let Ok(now) = server::usage() else { return };
    if let Some(load) = now.since(&before) {
        info!("{:.0}% of the processor, {:.0} bytes/s sent", load.cpu * 100.0, load.sent);
    }
});
```

It works on Linux and Windows, also in jobs, and fails with `Unavailable` on other systems.

## 14. Storage

Each plugin has a storage of its own where it is installed: a plugin of the Network has one for the whole Network, shared by all of its copies; one of a Service has one per Service, one of an Instance has one per Instance. Values are anything `serde` can write. Keys are text; use `/` to group them.

| Function | What it does |
| --- | --- |
| `storage::get::<T>(key) -> Result<Option<T>>` | |
| `storage::set(key, &value) -> Result<()>` | |
| `storage::remove(key) -> Result<()>` | |
| `storage::keys(prefix) -> Result<Vec<String>>` | All keys that begin like this, in order. |
| `storage::all::<T>(prefix) -> Result<Vec<(String, T)>>` | Keys and values. |
| `storage::transaction(\|tx\| ...) -> Result<R>` | Reads and writes several values as if nobody else was there. |

**Use a transaction whenever a new value depends on an old one.** Another copy of the plugin may write at the same moment.

```rust,handler
let visits = storage::transaction(|tx| {
    let key = format!("visits/{}", player.id);
    let visits: u32 = tx.get(&key)?.unwrap_or(0) + 1;
    tx.set(&key, &visits)?;
    Ok(visits)
})?;
player.tell(format!("Visit number {visits}"));
```

`tx.get`, `tx.set` and `tx.remove` work like the functions of the same name. If somebody else changed one of the values that were read, nothing is written and the closure runs again. It should therefore only calculate: no messages, no items. An error from the closure writes nothing.

What is written is there for all copies at once. It reaches the disk a moment later, within about a second even if the machine loses power. Items and positions of players are saved separately, every ten seconds and when they leave, so after a power cut the two may be a few seconds apart.

The files are in `state/plugins/`, one line of JSON per change.

### Memory

*Since 1.8.* The module `memory` has the same functions for what is only needed until the server stops: who waits for a game, which arena is free, which request is still open.

```rust,handler
let group = memory::transaction(|tx| {
    let mut waiting: Vec<Player> = tx.get("queue")?.unwrap_or_default();
    waiting.retain(|p| p.id != player.id);
    waiting.push(player.clone());
    let group = if waiting.len() >= 2 { waiting.drain(..2).collect() } else { Vec::new() };
    tx.set("queue", &waiting)?;
    Ok(group)
})?;
if !group.is_empty() {
    info!("{} against {}", group[0].name, group[1].name);
}
```

| Function | |
| --- | --- |
| `memory::get::<T>(key)`, `memory::set(key, &value)`, `memory::remove(key)`, `memory::keys(prefix)`, `memory::all::<T>(prefix)`, `memory::transaction(\|tx\| ...)` | As in [`storage`](#14-storage). |

- All copies of the plugin share it, as they share the storage: a queue for the whole Network needs nothing more.
- Nothing of it reaches the disk, so it may change all the time. After a restart it is empty, and there is no old queue to clean up.
- It stays when an Instance falls asleep and when the plugin is loaded anew.
- Keys are its own. A transaction is about the storage or about the memory, not both.

### Files

*Since 1.13.* The module `files` reads what the owner of the server keeps for the plugin, in a folder next to its `.wasm` that has the same name: `plugins/shop.wasm` reads from `plugins/shop/`. It is the place for content, such as a hundred items, that would be too much for the [configuration](#3-configuration).

```rust,handler
#[derive(Deserialize)]
struct Fish { name: String, price: u32 }

for path in files::list("fish/")? {
    let fish: Fish = files::table(&path)?;
    info!("{} costs {}", fish.name, fish.price);
}
```

| Function | |
| --- | --- |
| `files::text(path) -> Result<String>` | The text of a file. |
| `files::table::<T>(path) -> Result<T>` | What a `.toml` or `.json` file says, in a type of the plugin. |
| `files::list(prefix) -> Result<Vec<String>>` | The paths of all files that begin like this, in order. `""` is all of them. |

- The server reads them when it loads the plugin, so a copy gets them without a look at the disk. Plugins cannot write them.
- After a change, `plugins reload <plugin>` or `network reload` loads the plugin anew. If a file has a mistake and `setup` fails, the copies that run stay.

### When values change

When you change the type of a stored value, give new fields `#[serde(default)]`, or read the old form and write the new one.

## 15. Waiting: `spawn`, `wait` and operations

Transfers, jobs, messages and `wait` take a while. They give back an `Operation`, which can be awaited in a task:

```rust,handler
let player = player.clone();
spawn(async move {
    for left in (1..=3).rev() {
        player.title(left.to_string(), "");
        wait(20).await;
    }
    player.title("Go!", "");
});
```

- `spawn(async move { ... })` starts a task. It begins when the current handler is done.
- `wait(ticks).await` waits. 20 ticks are a second.
- Operations begin when they are made, not when they are awaited. `player.transfer("lobby");` alone sends the player off; without `.await`, nobody hears how it went.
- Between two `.await`s the world can change. Ask again instead of keeping what you knew.
- Tasks end without a word when the Instance falls asleep or the plugin is reloaded.
- Handlers of commands can wait with `.run_async`, and `?` in there still answers the player:

```rust,setup
app.command("later").arg(arg::duration("time")).run_async(|cx, (time,)| async move {
    wait(time.as_secs() as u32 * 20).await;
    let info = cx.player.info()?;
    cx.reply(format!("It is time, and you are at {}", info.position.block()));
    Ok(())
});
```

Do not hold a `RefCell` borrow across an `.await`.

## 16. Transfers

`player.transfer(destination)` sends a player to a Service, which picks one of its Instances, or to a certain Instance such as `survival/main`. It goes the same way as `/instance`: same connection, same checks, and the player appears where they last were in that Instance.

```rust,handler
let player = player.clone();
spawn(async move {
    match player.transfer("survival").await {
        // The player is not in this Instance any more, so there is nobody left to talk to.
        Ok(moved) => info!("{} is in {}", player.name, moved.to),
        Err(TransferError::Full) => player.tell("Survival is full. Try again in a minute"),
        Err(why) => player.tell(Text::new(why.to_string()).red()),
    }
});
```

| `TransferError` | Why |
| --- | --- |
| `Unknown` | No Service or Instance has that name. |
| `Forbidden` | The plugin may not send players there. Plugins of an Instance or Service need the destination under `transfers` in their configuration; those of a Service reach their own Instances without that, those of the Network reach everything. |
| `Private` | The destination is [private](../permissions.md#private-destinations), and the player lacks the permission. |
| `AlreadyThere` | |
| `Full` | |
| `Banned`, `NotWhitelisted` | By the lists of the destination. |
| `Busy` | Another transfer of this player is under way. |
| `PlayerLeft` | The player left before it was done. |
| `TargetLeft` | Only of `teleport_to`: the other one is not on the Network any more. Since 1.5. |
| `Denied` | They are in that Instance already, and a plugin did not allow the [teleport](#all-events). Since 1.7. |
| `Unavailable` | The destination could not be loaded, its [router](#choosing-the-instance-of-a-service) has no place, the World of a position is not open there, or this is a standalone server. |

All of them have a message for people. A transfer that fails leaves the player where they are. If the destination fills up at the last moment, the player is put back into the Instance they came from.

The permission `atomicmc.instance.use` is for the command `/instance`. Transfers by plugins do not need it.

### To a place or to somebody

*Since 1.5.* `player.teleport_to(&other)` brings a player to another one with a single call, whether that one is in this Instance, in another World or in another Instance:

```rust,setup
app.command("goto").permission("news.goto").arg(arg::network_player("player")).run_async(|cx, (other,)| async move {
    match cx.player.teleport_to(&other).await {
        Ok(_) => {}
        Err(why) => cx.reply(Text::new(why.to_string()).red()),
    }
});
```

- The place of the other one is looked up when the player arrives, not when the command was typed. If the other one goes to a further Instance meanwhile, a plugin of the Network follows them there; for other plugins it ends with `TargetLeft`.
- Within the Instance it is done at once, and the result comes in the next tick. To another Instance everything counts that counts for `transfer`: bans, the whitelist, free places, private destinations, and `transfers` in the configuration.
- The player changes the Instance once and appears at the right place, without seeing the spawn first.
- If the other one leaves the Network before the player arrives, it fails with `TargetLeft`. The player stays where they were, or is put back there.

`player.transfer_to(destination, position)` does the same for a place you know, such as a warp in another Instance. The World of the position has to be open there.

### Several players at once

*Since 1.5.* `network::transfer_all(&players, destination)` keeps players together. A Service chooses once for all of them, and if there is no room for everybody, nobody goes and all of them hear `Full`. The result is a list of `Arrived` with the `player: PlayerId` and the `result` of each, in the order of the players:

```rust,setup
app.command("everybody").permission("news.everybody").arg(arg::destination("to")).run_async(|cx, (to,)| async move {
    let arrived = network::transfer_all(&server::players(), &to).await?;
    let missing = arrived.iter().filter(|a| a.result.is_err()).count();
    info!("{missing} of {} did not get there", arrived.len());
    Ok(())
});
```

Players who are not in this Instance any more get `PlayerLeft`, and the others go. A group has at most 1000 players.

## 17. Background jobs

A job runs on a thread of its own, away from the game. It gets an input and gives back an output, both anything `serde` can write.

```rust,setup
let count = app.job("count", |radius: i32| {
    let shot = server::snapshot()?;
    let near = |p: &PlayerInfo| p.position.x.abs() < radius as f64 && p.position.z.abs() < radius as f64;
    Ok(shot.players.iter().filter(|p| near(p)).count())
});

app.command("count").run_async(move |cx, ()| {
    let count = count.clone();
    async move {
        cx.reply(format!("{} players near the middle", count.run(100).await?));
        Ok(())
    }
});
```

- It runs in a **fresh copy** of the plugin, after its own `setup`. It does not see what the plugin keeps in memory, and what it puts into memory is gone afterwards.
- It cannot touch the game: blocks, inventories, messages and so on fail with `Unavailable`. Give back what is to be done, and do it when the result is there.
- It can use `server::snapshot()`: the `instance`, its `stats`, and `players` as a list of `PlayerInfo`, all as they were when the job was handed over. `server::players()`, `player.info()`, `player.has(...)` and `server::stats()` answer from the same snapshot.
- It can use [storage](#14-storage), [exports](#18-other-plugins-exports) of other plugins, `network::instances()`, `network::players()`, and `server::sleep_ms(ms)`. It can also [make Instances](#instances-made-by-plugins).
- The result arrives at the beginning of a later tick.

One plugin can have 8 jobs under way per Instance; more fail with `Busy`. Two threads work on the jobs of all plugins. For something that repeats, start the next one only when the last one is done, as in the [reference scoreboard](../../plugins/scoreboard/src/lib.rs).

Plugins cannot open files or connections, not even in jobs.

## 18. Other plugins: exports

A plugin can offer functions to others. Describe them as constants in a small crate that both depend on:

```rust
use atomic_sdk::prelude::*;

#[derive(Serialize, Deserialize)]
pub struct Withdraw {
    pub player: PlayerId,
    pub amount: u64,
}

/// Gives back what is left.
pub const WITHDRAW: Export<Withdraw, u64> = Export::new("economy", "withdraw");
```

The one that offers it answers, and the other one calls:

```rust,setup
app.export(&WITHDRAW, |caller, input| {
    if caller.plugin != "shop" {
        return atomic_sdk::fail("Only the shop may do that");
    }
    info!("{} takes {} in {}", caller.plugin, input.amount, caller.instance);
    Ok(0)
});

app.command("charge").run(|cx, ()| {
    let left = WITHDRAW.call(&Withdraw { player: cx.player.id, amount: 5 })?;
    cx.reply(format!("{left} left"));
    Ok(())
});
```

- The first name is that of the plugin in the configuration, the second is up to you.
- A call answers at once. It runs in the copy of the other plugin in the same Instance, so the other one has to reach this Instance. From a job, it runs in a fresh copy of the other plugin.
- `caller` has the `plugin`, its `scope` and the `instance`. The plugin that answers decides who may do what. Read-only exports can be open to all; for others, let the owner of the server list the plugins, as `wallets` in the [economy](../../plugins/economy/src/lib.rs) does.
- A plugin cannot call one that is waiting for it itself. That fails with `Unavailable`.
- When the other plugin is not there, the call fails with `Gone`.

## 19. Beyond the Instance: `network`

For plugins of the Network and of Services. A plugin of a Service only sees its Service.

| Function | What it does |
| --- | --- |
| `network::instances() -> Result<Vec<InstanceInfo>>` | `service`, `instance`, `players`, `max_players`, `awake`, and since 1.5 `template` for those that [plugins made](#instances-made-by-plugins). `.address()` puts the names together. |
| `network::players() -> Result<Vec<Located>>` | Everybody within reach: `player` and `instance`. |
| `network::send(instance, topic, &payload)` | Sends a message to the copy of this plugin in another Instance. `.await` gives its answer. |
| `network::transfer_all(&players, destination)` | Sends [several players](#several-players-at-once) to the same Instance. Plugins of an Instance can do this as well. Since 1.5. |

To do something in another Instance, ask the copy there. It has all functions of this reference for its own Instance.

```rust,setup
app.on_message("announce", |from: &str, text: String| {
    server::broadcast(format!("[{from}] {text}"));
    Ok(server::players().len())
});

app.command("announce").permission("news.announce").arg(arg::text("text")).run_async(|cx, (text,)| async move {
    let mut reached = 0;
    for instance in network::instances()?.into_iter().filter(|i| i.awake) {
        let address = format!("{}/{}", instance.service, instance.instance);
        reached += network::send::<_, usize>(&address, "announce", &text).await.unwrap_or(0);
    }
    cx.reply(format!("{reached} players heard it"));
    Ok(())
});
```

A message arrives in the next tick of the other Instance, and the answer in the next tick here. An Instance that sleeps has no copy to talk to: `send` fails with `Unavailable`. Put what it has to know into [storage](#14-storage), and let its copy look there in `PlayerJoin`.

Messages also go to the plugin's own Instance.

### Instances made by plugins

*Since 1.5.* The module `instances` makes an Instance for each match or each player, out of a [Template](../instances.md#templates) that the owner of the server put into `templates/`. For plugins of the Network, and for those of a Service within that Service.

| Function | What it does |
| --- | --- |
| `instances::create(NewInstance::new(service, template))` | Makes one. `.await` gives its `InstanceInfo`. |
| `instances::reset(address)` | Makes one of them anew, from the Template as it is now. It has the same address, and nothing else of the old one. |
| `instances::retire(address)` | Takes one of them away. Done once everybody has left. |
| `instances::create_now(...)`, `instances::reset_now(...)`, `instances::retire_now(...)` | The same for [jobs](#17-background-jobs) and [routers](#choosing-the-instance-of-a-service), which wait for the result. |

`NewInstance::new(service, template)` can have more:

- `.named("alice")` gives it a name: up to 32 lower case letters, digits, `-` and `_`. Otherwise the server finds one, such as `lighthouse-12`.
- `.persistent()` keeps it, with everything that happens in it, also when the server restarts. All others are gone then.

```rust,setup
app.command("match").permission("bedwars.start").run_async(|cx, ()| async move {
    let players = server::players();
    let arena = instances::create(NewInstance::new("bedwars", "lighthouse")).await?;
    network::transfer_all(&players, &arena.address()).await?;
    Ok(())
});

// The copy that runs in the arena ends the match.
app.after::<PlayerDeath>(|_| {
    if server::players().len() == 1 {
        spawn(async {
            server::broadcast("That was it");
            wait(100).await;
            if let Ok(here) = network::instances() {
                let own = here.into_iter().find(|i| i.template.is_some() && i.players == 1);
                own.into_iter().for_each(|i| drop(instances::retire(&i.address())));
            }
        });
    }
});
```

What to expect:

- **A new Instance sleeps** until the first player comes, and then your plugin starts there like everywhere else. Put what its copy has to know into [storage](#14-storage) under the address before you send players.
- Making one takes some milliseconds beside the game, however large the map is. Only the first one after the owner changed a map takes longer, because the server copies the file.
- **From the moment you retire or reset one**, nobody can go there. Its players go to the entry Service, and those who cannot are disconnected with the reason. Blocks, players and memory of the old one are gone; `on_stop` runs before.
- **A reset makes the new Instance first.** If that fails, the old one stays as it is and nobody has to leave. Should something go wrong after that, a persistent one is brought back, and one that is not persistent is gone. The message says so.
- If the copy in an Instance retires that same Instance, it never hears the result, because it ends with it.
- A persistent Instance you retire is moved to `state/removed/instances`. All others are deleted.
- The plugins of the Service run in it. Those of the owner's other Instances do not.

| Fails with | Why |
| --- | --- |
| `Gone` | No Service, Template or Instance has that name. |
| `Invalid` | The name is taken, or cannot be one. |
| `Forbidden` | The Instance is one of the configuration, which only the owner takes away, or the plugin has no such reach. |
| `Busy` | 64 of them are under way already, or this one is being reset or retired. |
| `Failed` | The Template has a mistake, or a file cannot be written. The message says which. `create` leaves nothing behind, and `reset` the old Instance. |
| `Unavailable` | A standalone server has only one Instance. Also if `create` is used in a job, or `create_now` in the game. |

### Choosing the Instance of a Service

*Since 1.5.* Somebody who goes to `bedwars` without naming an Instance goes where the `routing` of that Service says. `app.router` lets a plugin decide, if the `service.toml` names it:

```toml
routing = "plugin"
handler = "bedwars/arena"
```

```rust,setup
app.router("arena", |ask| {
    // One that has not begun yet and has room for all of them.
    let fits = |i: &atomic_sdk::InstanceInfo| i.service == ask.service && i.players as usize + ask.players.len() <= 8;
    let open = network::instances()?.into_iter().filter(fits).find(|i| {
        !storage::get::<bool>(&format!("running/{}", i.instance)).ok().flatten().unwrap_or(false)
    });
    Ok(Some(match open {
        Some(arena) => arena.instance,
        None => instances::create_now(NewInstance::new(&ask.service, "lighthouse"))?.instance,
    }))
});
```

`ask` is a `Route` with the `service`, the `players` (more than one for `network::transfer_all`), and `from`, the address they come from, or `None` when somebody joins the Network. Give back the name of an Instance of this Service, or `Ok(None)` when there is no place right now. The usual checks come afterwards: whether the Instance is full or private, and who is banned.

A router runs like a [job](#17-background-jobs), in a fresh copy that cannot touch the game, because the Service may have no Instance at all. For the same reason `app.instance().instance` is empty there. It has ten seconds, and somebody is waiting all that time. Several can run at once, so use a [transaction](#14-storage) if two players must not get the same place.

It is also asked by `/instance bedwars` and for the entry Service. An error or a crash counts as no place and goes to the log.

### Who may come onto the server

*Since 1.11.* `PlayerJoin` comes when somebody already stands in the world. `app.login` is asked before: no Instance was woken for them, and nothing of the world was sent.

```rust,setup
app.login(|login| {
    if storage::get::<bool>("closed")?.unwrap_or(false) && !login.verified {
        return Ok(Admission::refuse("Only for those who bought the game right now"));
    }
    if memory::get::<bool>(&format!("helper/{}", login.player.id))?.is_some() {
        return Ok(Admission::first());
    }
    Ok(Admission::welcome())
});
```

| `Login` | |
| --- | --- |
| `player` | Their id and name. |
| `address: Option<String>` | Their IP address, also behind a Velocity proxy. |
| `host` | What they typed to get here. Behind a proxy, the address the proxy uses. |
| `protocol: i32` | The version of their client. 1.21.8 has 772. |
| `proxied`, `verified` | Whether they come through a proxy, and whether Mojang said that they own this name. |
| `brand`, `language: Option<String>` | What the client tells of itself, such as `fabric` and `en_us`. The brand is missing behind a proxy, which tells it later. |
| `knows_packs`, `answers_cookies: bool` | What the real client always does, and a simple bot does not. |

Everything a client tells of itself can be made up. Take it as a hint.

| `Admission` | |
| --- | --- |
| `Admission::welcome()` | They come in like everybody else. |
| `Admission::first()` | They go before all others who wait because of [`max_per_tick`](../joins.md). |
| `Admission::refuse(text)` | They do not come in, and read why. |
| `.to("check")` | They begin in this Service or Instance instead of the entry Service. Only in a Network. |

- It runs in the background and cannot touch the game, as in a [job](#17-background-jobs). Unlike a job, its copy **stays**: it is asked about everybody, one after the other, and can remember things in its own variables. They are gone when the plugins are loaded anew, and after a crash. What other copies have to know belongs into [`memory`](#memory) or the [storage](#14-storage).
- Somebody waits meanwhile, and so do all after them. After a second they are refused. They are also refused if the handler gives back an error or crashes, so that a mistake never opens the door.
- If several plugins have one, all of them are asked in the order of `plugins`. The first one that refuses ends it, the first place one of them names counts, and so does `first` if any says it.
- The plugin has to reach the Service people join: install it on the Network or on that Service. Otherwise the server does not start and says why.
- Bans, the whitelist and full Instances are looked at as always. Going from one Instance to another is no login.

[`antibot`](../../plugins/antibot/src/door.rs) decides about bots this way.

## 20. Permissions

`player.has("shop.discount")` asks the same service that decides over commands. The answer follows ranks, rules and the Instance the player is in; [permissions](../permissions.md) explains how. Ask every time you need to know instead of remembering the answer.

`app.permission` makes one known, so that it is completed in `/perm`, and says who has it while no rule says otherwise:

```rust,setup
app.permission("shop.use", "Buy in the shop", Access::Everyone);
app.permission("shop.discount", "Pay half", Access::Granted);
```

`Access::Granted` means nobody, apart from those who get it from a rank or rule. The rank `admin` has everything.

Names have lower case words with dots, beginning with the name of the plugin. `shop.*` in a rule covers everything below `shop.`.

## 21. Errors, crashes and logs

`Result<T>` is short for `Result<T, atomic_sdk::Error>`. An `Error` has a `code` for the program and a `message` for people. `Error::failed("message")` makes one with the code `Failed`, `atomic_sdk::fail("message")` is short for `Err(Error::failed("message"))`, and `?` turns any other error into one.

| `ErrorCode` | Meaning |
| --- | --- |
| `Gone` | The player left, the menu is closed, the hologram was removed, or nothing has that name. |
| `Forbidden` | The plugin is not installed where it could do that, or this belongs to somebody else. |
| `Invalid` | An argument makes no sense: an unknown item, a box that is too large. |
| `Unavailable` | Not from here or not now: touching the game in a job, a sleeping Instance. |
| `Busy` | Too much is under way. Try again later. |
| `Conflict` | Stored data changed meanwhile. Transactions deal with it themselves. |
| `Failed` | A plugin said so. |
| `Unsupported` | The server is older than the SDK and does not know this. |

**Logs.** `info!`, `warn!`, `error!` and `debug!` work like `println!` and write to the log with the names of the plugin and the Instance. `debug!` needs `RUST_LOG=atomic_core=debug`.

**Crashes.** A panic, an endless loop or too much memory ends the copy, never the server. The log has the message, the place in the source and the functions that led there. Whatever was being decided does not happen. The copy starts afresh, with empty memory; its tasks, timers and menus are gone, and so is what it showed. After three crashes within a minute the plugin stays off in that Instance until `plugins reload <plugin>`, and what it protected is not protected any more.

Handlers of `after` events and timers have no result. Deal with errors in them, or write them to the log.

## 22. Limits

| What | Limit |
| --- | --- |
| A handler in the game | 250 ms, then it is stopped like a crash. The log warns from 20 ms on. Up to 5 s in which the server waits for the disk, such as in `worlds::reset`, do not count. |
| `setup` | 5 s |
| A job, from beginning to end | 30 s |
| Memory of a copy | 64 MiB |
| Jobs under way per plugin and Instance | 8 |
| Jobs waiting on the whole server | 256 |
| A router, from beginning to end | 10 s |
| `app.login` of all plugins together, for one login | 1 s |
| Logins that wait for an answer | 1024 |
| Instances being made, reset or retired at once | 64 |
| Players in one `transfer_all` | 1000 |
| A key in the storage or memory | 256 bytes |
| A value in the storage or memory | 1 MiB as JSON |
| Zones in an Instance, of all plugins | 10,000 |
| Blocks in one call | 32,768. [Large edits](edits.md#what-to-know) have limits of their own. |
| Chunks in one `generate` | 1024 |
| Lines in the sidebar | 15 |
| Boss bars of a player | 16 |
| Parts of a [rig](figures.md#rigs) | 64 |
| [Files](#files) of a plugin | 16 MiB |
| Rows in a menu | 6 |
| Arguments of a command | 8 |
| Items in one call | 10,000 |
| NPCs and holograms one plugin shows in an Instance | 10,000, each with 128 lines on a page, 64 pages and 64 values |

## 23. What plugins cannot do yet

- Make Services, or Instances without a Template.
- Change the settings and game rules of a World, or import one from vanilla. The [commands](../worlds.md) do that.
- Open files other than [their own](#files), or network connections.
- Hold on to entities of the game other than players. Use `server::run_command` with selectors, or an [NPC](#npcs-and-holograms) if it only has to stand there.
- Hear of falling blocks, of what hoppers and dispensers do, or of trees and plants that grow.
- Hear of clicks in vanilla screens such as chests.

Say what you need in an [issue](https://github.com/matyas-toth/atomicmc/issues).

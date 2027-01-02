# SDK changelog

Every change to the plugin SDK is written down here, with what plugins have to do about it. The newest version comes first.

| Version | ABI | Servers | Reference at that version | Schema |
| --- | --- | --- | --- | --- |
| 1.14 | 1 | after 1.21.8-441 | [reference](reference.md) | [1.14.json](schema/1.14.json) |
| 1.13 | 1 | after 1.21.8-434 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-441/docs/sdk/reference.md) | [1.13.json](schema/1.13.json) |
| 1.12 | 1 | after 1.21.8-407 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-434/docs/sdk/reference.md) | [1.12.json](schema/1.12.json) |
| 1.11 | 1 | after 1.21.8-370 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-407/docs/sdk/reference.md) | [1.11.json](schema/1.11.json) |
| 1.10 | 1 | after 1.21.8-358 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-370/docs/sdk/reference.md) | [1.10.json](schema/1.10.json) |
| 1.9 | 1 | after 1.21.8-305 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-358/docs/sdk/reference.md) | [1.9.json](schema/1.9.json) |
| 1.8 | 1 | after 1.21.8-291 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-305/docs/sdk/reference.md) | [1.8.json](schema/1.8.json) |
| 1.7 | 1 | after 1.21.8-284 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-291/docs/sdk/reference.md) | [1.7.json](schema/1.7.json) |
| 1.6 | 1 | after 1.21.8-242 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-284/docs/sdk/reference.md) | [1.6.json](schema/1.6.json) |
| 1.5 | 1 | after 1.21.8-205 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-242/docs/sdk/reference.md) | [1.5.json](schema/1.5.json) |
| 1.4 | 1 | after 1.21.8-195 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-205/docs/sdk/reference.md) | [1.4.json](schema/1.4.json) |
| 1.3 | 1 | after 1.21.8-164 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-195/docs/sdk/reference.md) | [1.3.json](schema/1.3.json) |
| 1.2 | 1 | after 1.21.8-107 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-164/docs/sdk/reference.md) | [1.2.json](schema/1.2.json) |
| 1.1 | 1 | after 1.21.8-104 | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-107/docs/sdk/reference.md) | [1.1.json](schema/1.1.json) |
| 1.0 | 1 | since the first release with plugins | [reference](https://github.com/matyas-toth/atomicmc/blob/1.21.8-104/docs/sdk/reference.md) | [1.0.json](schema/1.0.json) |

When a new version comes out, its row links to the reference at the tag of the last release that had it, so that the documentation of every version stays available.

## 1.14

Plugins can protect a place from mobs, and what stands and hangs there from everybody, and they find safe places to send players to. Plugins built with an older version work as before.

- **New:** the event `EntityDamage`, before something other than a player gets hurt: a mob, an armor stand, a boat, an item frame. `EntityAttack` only knows about hits with the hand, and this one also about arrows and explosions.
- **New:** the event `EntityChangeBlock`, before an enderman takes a block, a zombie breaks a door or somebody tramples farmland.
- **New:** the event `MobSpawn`, before a mob appears by itself or out of a spawner, and `SpawnCause`. The plugin [regions](../plugins.md#regions) uses all three events.
- **New:** `server::spawn_place()` is where those come in who join an Instance for the first time. Unlike `server::spawn_point()`, it follows `/setspawn`, also into another World, and says which way they look.
- **New:** `server::landing(place)` finds where somebody can stand who goes to a place, so that nobody falls or ends up in lava or inside blocks. The plugin [essentials](../plugins.md#essentials) uses both.

A `match` on `EventKind` or `Event` of `atomic_sdk::api` without `_` needs lines for the new events when you build a plugin anew.

The prelude has these names now. If your plugin has something of its own with one of them, yours is still the one that counts.

## 1.13

What a game with its own look needs: models that move, pictures in text, windows, and content in files. Plugins built with an older version work as before.

- **New:** [resource packs](../resource-packs.md). The server puts the folders in `packs/` together and hands them out itself. `.font(..)` and `.no_shadow()` for `Text`, sounds of a pack for `player.sound(..)`, and `resource_pack` in `PlayerInfo`.
- **New:** [rigs](figures.md#rigs), models made of parts that move and glide: `Rig`, `RigPart`, `RigShows`, `RigPose`, `Motion` and `Frame`.
- **New:** [dialogs](reference.md#dialogs) with text, questions and buttons: `Dialog` and `Answer`, and `player.close_dialog()`.
- **New:** [boss bars](reference.md#boss-bars): `player.boss_bar(..)`, `player.clear_boss_bar(..)`, `BossBar` and `BarColor`.
- **New:** the module [`files`](reference.md#files) reads a folder that belongs to the plugin.
- **New:** the events `PlayerInput`, after, and `HandSwap`, before.
- **New:** `server::run_command_at(..)`, for commands about another World.
- **New for tests:** `player.swap_hands()`, `player.keys(..)`, `player.press(..)`, and `bars`, `dialog` and `resource_pack` in `State`.

The prelude has more names now, among them `files` and `Dialog`. If your plugin has something of its own with one of them, yours is still the one that counts.

A `match` on `EventKind`, `Event`, `Figure` or `FigureKind` without `_` needs lines for what is new when you build a plugin anew. A `PlayerInfo { .. }` with all of its fields needs `resource_pack`, and a `Text { .. }` needs `font` and `shadow_color`.

### Servers with 1.13

- The files of the storage are tidied up while the server runs, and not only when it starts. A plugin that writes the same keys all the time does not fill the disk any more.

## 1.12

Plugins built with an older version work as before, and their commands only work in the game.

- **New:** `.console()` lets the console of the server run a command and its subcommands. [Commands in the console](reference.md#commands-in-the-console) explains what is different there.
- **New:** `player.is_console()` and `PlayerId::CONSOLE` tell the console apart from players.

A `CommandSpec { .. }` with all of its fields needs `console`.

### Servers with 1.12

What changed on servers without a change to the SDK. Plugins built with 1.12 work on all of them.

- **After 1.21.8-426:** `/skin` belongs to the server, so a plugin cannot have a command with that name any more.

## 1.11

Plugins built with an older version work as before.

- **New:** `app.login(..)` decides about everybody who logs in, before an Instance wakes up for them: refuse them, let them go first, or send them to another Service. `Login` says where they come from and what their client tells of itself. [Who may come onto the server](reference.md#who-may-come-onto-the-server) explains it, and the plugin [antibot](../antibot.md) uses it.
- **New:** the event `LeftClick`, before a player presses the attack button at a block or at nothing. Tools can work from afar with it, and outside creative mode.
- **New:** `player.fly(on)` makes players in creative mode fly, or stops them.
- **New for tests:** `server.try_join_bare(name)` joins like a simple bot, and `player.left_click()` clicks at nothing.

A `match` on `EventKind` or `Event` of `atomic_sdk::api` without `_` needs a line for the new event when you build a plugin anew.

The prelude has the types `Login`, `Admission` and `LeftClick` now. If your plugin has something of its own with these names, yours is still the one that counts.

## 1.10

Plugins built with an older version work as before.

- **New:** `dimension.generate(chunks)` makes terrain before anybody is there and keeps it on the disk. [Generating terrain ahead](reference.md#generating-terrain-ahead) explains it, and the plugin [pregen](../plugins.md#pregen) uses it.

## 1.9

Plugins built with an older version work as before.

- **New:** the event `ImpossibleMove`, before a player or what they steer moves in a way that the game does not allow. `Impossible` says what is wrong with it. The server only looks for it while a plugin listens.

A `match` on `EventKind` or `Event` of `atomic_sdk::api` without `_` needs a line for the new event when you build a plugin anew.

### Servers with 1.9

- **After 1.21.8-318:** text the game cannot read does not end the connection of whoever gets it any more. Such were a `Text::default()` inside another text, which the prefix of a rank without one is, a color that is none, and a link without `https://`. The server puts it right. For the names of items and other text your plugin writes as JSON itself, this comes with a new build of your plugin.

## 1.8

What a minigame and a login need. All of it came out of [The Bridge](../thebridge.md) and [auth](../auth.md), which are a good place to see it in use. Plugins built with an older version work as before.

- **New:** `app.before::<PlayerDeath>` can deny a death, so that nobody has to see the screen of the dead in an arena.
- **New:** the events `ItemConsume` and `ItemShoot`, before and after.
- **New:** `hidden` in `Chat`, for plugins that show the chat in their own way.
- **New:** `dimension.watch(area)` gives a [`Zone`](reference.md#zones), which tells who goes in and out without a timer.
- **New:** the module [`memory`](reference.md#memory), a storage all copies share until the server stops.
- **New:** `player.restore()`, `player.set_inventory(..)`, `player.set_experience(..)` and `player.set_cooldown(..)`.
- **New:** `player.title_for(..)` with times and `player.sound_at(..)` with a volume and a pitch.
- **New:** what a [login](reference.md#before-somebody-is-known) needs: `player.freeze(..)`, `player.hold_name(..)`, `app.only_commands()`, `.secret()` for commands, `connection` in `PlayerInfo`, and `server::random(..)`.
- **New for tests:** `player.look(yaw, pitch)`, `player.release_item()`, and `level` and `experience` in `State`.

Two things work as the reference always said:

- A task that is started in `setup` or in a `before` handler begins when that function is done, and not with whatever happens next. For `PlayerDamage`, `PlayerDeath` and `Explosion` it still has to `wait(1)` before it changes the game. This comes with a new build of your plugin.
- What `setup` waits for goes on when the copy was started anew after a crash. This comes with the server.

The prelude has the module `memory` and the type `Zone` now. If your plugin has something of its own with these names, yours is still the one that counts.

A `match` on `EventKind` or `Event` of `atomic_sdk::api` without `_` needs lines for the two new events when you build a plugin anew. A `PlayerInfo { .. }` with all of its fields needs `connection`.

## 1.7

Plugins can keep players from teleporting, such as with ender pearls into a place they protect. Plugins built with an older version work as before.

- **New:** the event `PlayerTeleport`, before and after a player is teleported within an Instance, with a `TeleportCause`.
- `player.teleport` and `player.teleport_to` fail when another plugin denies the teleport: the first with `Forbidden`, the second with the new `TransferError::Denied`. Plugins built with an older version see `Unavailable` for the second.

The prelude has more names now. If your plugin has a type of its own with one of them, yours is still the one that counts.

## 1.6

Plugins can stop players at a border, and keep pistons, liquids and fire out of a place. Plugins built with an older version work as before.

- **New:** the event `PlayerMove`, before and after a player gets into another block.
- **New:** the events `PistonMove`, `LiquidFlow` and `BlockFire`, before they happen, and `FireCause`.

The prelude has more names now. If your plugin has a type of its own with one of them, yours is still the one that counts.

## 1.5

Plugins can make Instances while the server runs, choose who goes where, and bring players to each other across Instances. Plugins built with an older version work as before.

- **New:** the module `instances` with `create`, `reset` and `retire`, for [Instances made from a Template](reference.md#instances-made-by-plugins), and `create_now`, `reset_now` and `retire_now` for jobs.
- **New:** `app.router(name, choose)` [chooses the Instance](reference.md#choosing-the-instance-of-a-service) for everybody who goes to a Service with `routing = "plugin"`.
- **New:** `player.teleport_to(&other)` brings a player to another one, wherever that one is, and `player.transfer_to(destination, position)` to a certain place in another Instance.
- **New:** `network::transfer_all(&players, destination)` keeps a group together.
- **New:** `arg::network_player(name)` finds and completes everybody who is on the Network.
- **New:** `TransferError::TargetLeft`. A `match` on `TransferError` without `_` needs a line for it when you build a plugin anew.
- **New:** `InstanceInfo` has a `template` and `.address()`.

The prelude has the module `instances` and the types `NewInstance` and `Route` now. If your plugin has something of its own with these names, yours is still the one that counts.

Servers with 1.5 can [switch parts of the game off](../features.md). Where that is done, plugins do not hear of what does not happen: without `feature_combat` there is no `PlayerDamage`, and `EntityAttack` only when a player in creative mode takes away something like a boat or an item frame. `worlds::create` fails for the types `normal`, `nether` and `end` without `feature_world_generation`.

## 1.4

Plugins can show, change and save [NPCs and holograms](figures.md). Plugins built with an older version work as before.

- **New:** `Npc`, `Hologram` and `Line` describe them, with everything `/npc` and `/holo` can do.
- **New:** `figure.show(position)` and `figure.show_to(&player, position)` put them somewhere, and give back a `Shown` to change, move, hide and remove them, and to hear of clicks.
- **New:** places of your own such as `{coins}` in their lines, for everybody and for each player.
- **New:** the modules `npcs` and `holograms` with `save`, `get`, `list` and `delete`, for those in the files of the Worlds.
- **New:** the events `NpcClick` and `HologramClick`.
- **New:** calls that return nothing, such as `player.title(..)` or `shown.set(..)`, write a warning to the log when an argument makes no sense. Each one comes once.
- **New for tests:** `player.figures()`, `player.figure(text)` and `player.click_figure(&figure, click)`.

The prelude has more names now. If your plugin has a type of its own called `Npc`, `Hologram` or `Line`, yours is still the one that counts.

`/npc`, `/holo` and `/hologram` belong to the server, so a plugin cannot have commands with these names any more.

## 1.3

Plugins can change millions of blocks at once, beside the game. Plugins built with an older version work as before.

- **New:** the module `edit` with `Session`, `Region`, `Action` and the rest: [large edits](edits.md) with patterns, masks, a clipboard, schematics and undo.
- **New:** `player.looks_at(range)` finds the block somebody looks at.
- **New:** `server::names(Registry)` lists all blocks, items, biomes, entities or features.
- **New:** `arg::line(name, suggest)` takes the rest of a line and completes it word by word.
- **New:** the name of a command may begin with one `/`, for commands such as `//set`.
- **New:** `server::usage()` tells what the server uses of the processor, the memory and the network, and `Usage::since` how busy it was between two measurements.
- **New for tests:** `settle` waits for large edits, too.

## 1.2

Plugins built with 1.0 or 1.1 work as before.

- **New:** `server::timings()` tells where the time of the latest tick went.

## 1.1

An Instance can have [several Worlds](../worlds.md) now, and plugins can tell them apart. Plugins built with 1.0 go on working. They see players and blocks of all Worlds, but not which World it is, and reach blocks and places of the first one only.

- **New:** `World`, `Space`, `WorldInfo` and `WorldSource`, and the module `worlds` with `list`, `get`, `create`, `reset` and `delete`.
- **New:** `world` in `Position` and in the events `BlockBreak`, `BlockPlace`, `BlockUse` and `Explosion`. `player.teleport` takes players to other Worlds.
- **New for tests:** `server.block_in(instance, world, pos)`, and `settle` waits for Worlds in the making.

What to do when you build a plugin anew with 1.1:

- Where you compare a `dimension` or keep something by position, look at the `world`, too. Otherwise a protected spawn is protected at the same coordinates of every World.
- If you write `Position { .. }` with all of its fields, add `world`, or use `Position::new`.

`/world`, `/setspawn` and `/unsetspawn` belong to the server, so a plugin cannot have commands with these names any more.

## 1.0

The first version. It is **experimental**: the shape has been tried with the [reference plugins](../../plugins), and real use may still show that something has to be different. Changes that break plugins get a new ABI number and a note here on how to move.

- Commands with typed arguments, subcommands and completion.
- 16 events, 11 of which can be denied before they happen.
- Players: messages, titles, sounds, teleports, inventories, health, game modes, permissions.
- Items with vanilla components and values of plugins.
- Menus, and a sidebar for each player.
- Blocks, one by one and in boxes.
- Vanilla commands as a way to everything that has no function yet.
- Storage with transactions for the Network, a Service or an Instance.
- Transfers to other Instances with typed results.
- Background jobs that work on snapshots.
- Exports for other plugins, and messages between the copies of a plugin.
- Tests against the real server, from Rust and through JSON lines.

### Servers with 1.0

What changed on servers without a change to the SDK. Plugins built with 1.0 work on all of them.

- **After 1.21.8-103:** `network reload` can add, remove and rename Services and Instances while plugins run. Every copy starts anew when an Instance got another name. `/network` belongs to the server, so a plugin cannot have a command with that name any more.
- **After 1.21.8-107:** operators do not hear of the commands plugins run with `server::run_command` any more, as the reference always said.

## How this is kept up to date

For those who work on AtomicMC. The SDK is `crates/atomic-plugin-api`, `crates/atomic-sdk` and `crates/atomic-test`.

1. Change the code, and in the same commit `reference.md`. If it touches how the server and plugins talk, change `abi.md`, too.
2. If the current version was part of a release already, raise `VERSION` in `crates/atomic-plugin-api/src/lib.rs`: the second number for additions; the first number together with `ABI` for anything that breaks plugins. Files of released versions in `schema/` are never changed.
3. Run `ATOMIC_UPDATE_DOCS=1 cargo test -p atomic-plugin-api --features schema`, which writes the schema of the current version.
4. Describe the change here. If only the server changed, but plugins notice, write it under "Servers with" the current version. For a new version, add a section and a row to the table, and link the row of the last one to the reference at its release tag.
5. Run `cargo test -p reference-tests --test docs` in `plugins/`. It compiles every example in this folder and looks whether everything the SDK has is in the reference.

The tests fail when a step was forgotten.

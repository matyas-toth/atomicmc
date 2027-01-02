# Reference plugins

Small, complete plugins that only use the public [SDK](../docs/sdk/README.md). Run them as they are, or take them as a start for your own.

| Plugin | Shows |
| --- | --- |
| [economy](economy/src/lib.rs) | Storage with transactions, commands with subcommands, exports that only some plugins may use |
| [economy-api](economy-api/src/lib.rs) | How to describe what a plugin offers to others |
| [shop](shop/src/lib.rs) | A menu, giving items without mistakes, calling another plugin |
| [spawn-protection](spawn-protection/src/lib.rs) | Denying events, permissions |
| [lobby-compass](lobby-compass/src/lib.rs) | An item that does something, transfers to other Instances |
| [scoreboard](scoreboard/src/lib.rs) | Background jobs, the sidebar, a configuration for each Instance |
| [auth](auth/src/lib.rs) | `/register` and `/login` for servers with `online_mode = false`: a place where nobody can do anything, passwords hashed in a job, and who is logged in in memory |
| [thebridge](thebridge/src/lib.rs) | A minigame in one plugin of the Network: a queue in memory, arenas out of Templates, zones, deaths that are none, levels and leaderboards |
| [essentials](essentials/src/lib.rs) | Homes, teleport requests, `/back` and warps: a countdown that moving ends, safe places, and questions to players in other Instances |
| [profiler](profiler/src/lib.rs) | Timings and usage of the server, a command that goes on over several ticks, boss bars |
| [tpsbar](tpsbar/src/lib.rs) | A boss bar through vanilla commands, remembering what a player chose |
| [antibot](antibot/src/lib.rs) | Deciding who may come onto the server at the login, a place to check people, a menu that is hard to read for programs |
| [anticheat](anticheat/src/lib.rs) | Deciding what the server only measures, remembering things about players for a while |
| [pregen](pregen/src/lib.rs) | Work that goes on for hours and after a restart, operations that overlap, terrain made ahead |
| [regions](regions/src/lib.rs) | Protecting places from players, mobs and the world itself, flags that overlap, using the selection of another plugin |
| [worldedit](worldedit/src/lib.rs) | Large edits, tools in the hand, a table of a hundred commands that complete what is typed |
| [worldedit-api](worldedit-api/src/lib.rs) | What it offers to others: selections, edits in the name of a player, and fences |

[Running plugins](../docs/plugins.md) explains their settings, and the [example Network](../docs/example-network.md) uses most of them. [The Bridge](../docs/thebridge.md) is a Network of its own.

## Build and test

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

The tests play on the real server, so build that first:

```sh
cargo build --release -p atomic-server            # in the folder above this one
ATOMIC_SERVER=../target/release/atomic-server cargo test
```

- `tests/tests/network.rs` plays through the example Network.
- `tests/tests/auth.rs` tries to get past the login.
- `tests/tests/antibot.rs` joins as players and as bots, with and without an attack.
- `tests/tests/thebridge.rs` plays whole matches of The Bridge, from the lobby and back.
- `tests/tests/permissions.rs` checks ranks and permissions the way players meet them.
- `tests/tests/sdk.rs` tries every part of the SDK with the plugin in `tests/probe`.
- `tests/tests/essentials.rs`, `tests/tests/profiler.rs`, `tests/tests/tpsbar.rs`, `tests/tests/pregen.rs`, `tests/tests/regions.rs` and `tests/tests/worldedit.rs` try these six plugins.
- `tests/tests/worldedit_speed.rs` measures large edits. It is ignored unless asked for: `cargo test --release -p reference-tests --test worldedit_speed -- --ignored --nocapture`, with `ATOMIC_SERVER` naming a release build.
- `tests/tests/docs.rs` compiles every example of the documentation, and looks whether the reference has everything.

# AtomicMC plugin SDK

Write plugins for AtomicMC in Rust. They are compiled to WebAssembly, run on Windows and Linux without a rebuild, can be reloaded while people play, and cannot take the server down.

Stuck, or want to show what you made? Come to [Discord](https://dc.atomicmc.org).

```rust
use atomic_sdk::prelude::*;

fn setup(app: &mut App) -> Result<()> {
    app.command("hello")
        .about("Say hello")
        .run(|cx, ()| cx.reply(format!("Hello, {}!", cx.player.name)));
    Ok(())
}

atomic_sdk::plugin!(setup);
```

```sh
atomic-server plugin new my-plugin
```

| | |
| --- | --- |
| [Tutorial](tutorial.md) | From nothing to a tested plugin in twenty minutes. |
| **[Reference](reference.md)** | Everything, in one file. The best thing to give to a coding agent. |
| [Large edits](edits.md) | Patterns, masks, formulas and everything else for changing millions of blocks. |
| [NPCs and holograms](figures.md) | Every setting, lines, values, clicks, and how to let them move. |
| [Recipes](recipes.md) | Short answers to common wishes. |
| [Testing](testing.md) | Play on the real server from `cargo test` or from a script. |
| [Changelog](changelog.md) | Every version of the SDK, and how its documentation is kept up to date. |
| [The interface](abi.md) | How plugins and the server talk, for SDKs in other languages. |
| [Design notes](design.md) | Why it is the way it is, with measurements. |

The [reference plugins](../../plugins) are complete examples: a wallet, a shop, spawn protection, a lobby compass, a scoreboard, a profiler, a TPS bar, a world editor, an anti-cheat, a pregenerator of worlds and protected regions. The [example Network](../example-network.md) runs all but the last six. [The Bridge](../thebridge.md) is a whole minigame in one plugin: a queue, an arena for each match, levels and leaderboards.

This is SDK version **1.14**, which is experimental.

## For coding agents

- Read [reference.md](reference.md) before writing code. The API is not that of Bukkit, Spigot, Fabric or Skript.
- `atomic-server plugin new` writes an `AGENTS.md` with the working loop: `cargo check`, `plugin check`, `cargo test`.
- `atomic-server plugin check <file.wasm>` prints what a plugin registers as JSON, or what is wrong with it.
- `atomic-server test-host` lets you play by writing lines of JSON, see [testing](testing.md#from-anything-else).

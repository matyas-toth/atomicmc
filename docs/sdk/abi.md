# The plugin interface

How a plugin and the server talk, below the SDK. You need this to write an SDK for another language, not to write a plugin.

This is **ABI 1**. The exact shape of every message is in [`schema/1.11.json`](schema/1.11.json) as JSON Schema, generated from [`crates/atomic-plugin-api`](../../crates/atomic-plugin-api/src). The changes between versions are in the [changelog](changelog.md).

## The module

A plugin is a core WebAssembly module (no component, no WASI) that only imports one function and exports four things:

| Name | Type | What it is |
| --- | --- | --- |
| import `atomic.call` | `(i32 address, i32 length) -> i64` | Asks the server for something. |
| `memory` | memory | |
| `atomic_abi` | `() -> i32` | Gives back `1`. |
| `atomic_alloc` | `(i32 length) -> i32` | Reserves memory for the server to write into. The memory belongs to the plugin, which frees it once it has read it. |
| `atomic_handle` | `(i32 address, i32 length) -> i64` | Takes a message and answers it. |

An `i64` that stands for memory has the address in its upper 32 bits and the length in its lower 32 bits.

Everything is JSON in UTF-8. A plugin should ignore fields it does not know and answer calls of an unknown `type` with `{"Ok": null}`.

## From the server to the plugin

1. The server calls `atomic_alloc` and writes the message there.
2. It calls `atomic_handle` with the address and length.
3. The plugin gives back its answer, `{"Ok": value}` or `{"Err": {"code": "failed", "message": "why"}}`. That memory stays the plugin's; it has to be valid until the next call.

The first message is `setup`, and its answer is the registration: commands, events, permissions, timers, jobs, exports, topics, routers, and with `"logins": true` that it decides about logins. Numbers in it, such as the `handler` of a command, are up to the plugin; the server only sends them back.

```json
{"type": "setup", "plugin": "shop", "scope": "instance", "instance": {"service": "survival", "instance": "main"}, "config": {"price": 5}, "background": false}
```

```json
{"Ok": {"version": "1.0.0", "commands": [{"name": "shop", "handler": 0}], "events": [{"event": "block_break", "phase": "before"}]}}
```

A command with `"console": true` may be run by the console, too. Its `player` then has the id `00000000-0000-0000-0000-000000000000`, which `tell` and `has_permission` understand. Since 1.12.

Afterwards come `event`, `command`, `suggest`, `complete`, `timer`, `job`, `export`, `route`, `login`, `message`, `menu_click`, `menu_closed`, `figure_click`, `figure_gone`, `zone_crossed`, `dialog_answer`, `dialog_gone` and `stop`:

```json
{"type": "event", "phase": "before", "event": {"event": "block_break", "player": {"id": "0b6f3f3a-1d52-3c0c-9b3c-7c2f4f0a1e11", "name": "Alice"}, "dimension": "overworld", "pos": {"x": 3, "y": 64, "z": -7}, "block": "minecraft:stone"}}
```

```json
{"Ok": {"deny": true, "message": {"text": "Not here"}}}
```

## From the plugin to the server

While it handles a message, the plugin can call `atomic.call` as often as it likes with a request. The answer is in memory from `atomic_alloc`, in the same `Ok` or `Err` form.

```json
{"op": "tell", "player": "0b6f3f3a-1d52-3c0c-9b3c-7c2f4f0a1e11", "text": {"text": "Hello"}}
```

`transfer`, `teleport_to`, `transfer_group`, `run_job`, `send_message`, `create_instance`, `reset_instance`, `retire_instance`, `generate` and `wait` answer with the number of an operation. Its result comes later as a `complete` message with that number in `op`. The reason of a failed transfer is one of the names of `TransferError` in `message`.

In a job or a router nothing can arrive later. The three requests about Instances have `"now": true` for that, and answer with the result itself. In the game they fail with it.

`show_figure` answers with the number of what is shown now, for all other requests about it. After `watch_figure`, clicks on it come as `figure_click`. `figure_gone` says that the server took it away, not the plugin. Whatever is left out of an NPC or a hologram is as usual:

```json
{"op": "show_figure", "figure": {"npc": {"type": "villager", "name": [{"text": "&6Shop"}]}}, "at": {"x": 0.5, "y": 64, "z": 0.5}}
```

`watch_zone` answers with the number of a box. From then on, `zone_crossed` says who went in, with `"inside": true`, or out. The three requests about the storage are about the [memory](reference.md#memory) with `"memory": true`.

`open_dialog` answers with the number of the window. What the player fills in comes as `dialog_answer` with that number, the place of the `button`, and `values` by the names of the questions. They fit: what a client says about something else, or outside of what the window allows, does not come. `dialog_gone` says that nobody can answer it any more, because the player left or has something else open. Clients do not tell when somebody closes it with Escape.

`move_figure` with `"ticks"` lets a rig glide. `play_motion` is about a rig, too.

`file` reads a file in the folder of the plugin as text, or with `"table": true` what a `.toml` or `.json` says, as JSON. `files` lists them.

A request the server does not know fails with the code `unsupported`.

## Rules the server keeps

- There is one instance of the module per copy of the plugin, and it runs one call at a time. `atomic_alloc` is the only function that is called while `atomic_handle` runs.
- A trap ends the instance. The server makes a new one and starts with `setup`.
- Time and memory are limited, see [limits](reference.md#22-limits).
- With `"background": true` in `setup`, the copy only gets `job`, `route`, `login` or `export`, or nothing at all when the server only checks the plugin.

## Compatibility

Something about the first World of an Instance has no `world`; everything else names it, such as `"world": "farms"`.

Within ABI 1, the server may add message types, events, operations and optional fields. It does not remove, rename or change any. A plugin that was built for 1.0 keeps running on every server that speaks ABI 1.

A module written by hand in the text format of WebAssembly, in [`engine.rs`](../../crates/atomic-core/src/plugins/engine.rs), is part of the tests, so that the interface does not quietly come to depend on Rust.

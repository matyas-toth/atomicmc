# The log

Everything the console shows is in `logs/` as well, together with what you type there: who comes and goes, deaths, what players [run and say](../server_architecture.md#running-phase-1), messages of plugins, and errors, even one that ends the server.

Texts of the game are in English here, such as `Krstf01 was slain by Zombie`. Players see them in their own language.

| File | What is in it |
| --- | --- |
| `logs/latest.log` | Everything since the last start |
| `logs/2026-12-29-1.log.gz` | From before, with the date and a number |
| `logs/instances/<service>/<instance>/` | The same for one Instance. Only in a Network |

```text
2026-12-29T19:30:02.510049Z  INFO atomic_core::tenant: [survival/main] Krstf01 joined the game
```

When the server pulls somebody back, the reason is there, as on Paper: `moved too quickly!`, `moved wrongly!` for somebody who would have gone through a block, `was kicked for floating too long!`. A bad connection can cause the first two, so a few of them do not prove a cheat. The plugin [`anticheat`](plugins.md#anticheat) stops more than that.

Each start begins a new file, and so does each new day in UTC, which is the time in the log. Files that are done get compressed. `zcat` and `zgrep` read them without unpacking.

On Windows, a program that has `latest.log` open can keep the server from renaming it. Then the server goes on writing into the same file, says so in the log, and tries again at the next occasion: when the file has grown by `max_file_mb` again, on the next day, or at the next start.

The combined log has the lines of all Instances, so that you can follow a player from one to the next. Lines about an Instance have its address in brackets, and only those are in its own log. What you type into the console and what belongs to the whole server is only in the combined one.

## Typing into the console

What you have typed so far stays below the log, also while new lines arrive. The arrows up and down bring back earlier commands until the server stops, and left, right, Home and End move within the line. Ctrl+U, Ctrl+K and Ctrl+W delete what is before the cursor, after it, or the word before it.

[Commands of plugins](plugins.md#commands-of-plugins-in-the-console) work here, too.

When input or output is not a terminal, for example in a pipe, the console reads plain lines and shows no `> `.

## How much stays

`[logs]` in `server.toml` or `network.toml` has the limits. `0` is no limit. Changes need a restart.

| Setting | Default | |
| --- | --- | --- |
| `keep_days` | `90` | Files go after this many days |
| `max_total_mb` | `1024` | The oldest files go when all logs together, with those of the Instances, are larger than this |
| `max_file_mb` | `50` | A new file begins when one gets this large |

The server only deletes files with names like the ones above. To keep some for good, move them out of `logs/`.

Private messages are commands, so they are in the log. On Linux and macOS, only the user who runs the server can read the files.

If the terminal is stuck or slow, the server does not wait for it. The lines it misses are still in the files.

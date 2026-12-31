# Chat and the list of players

Three settings in `server.toml` or `instance.toml` say what the chat and the list of players on Tab look like. Change them while the server runs and type [`network reload`](reload.md).

```toml
[gameplay]
chat_format = "&7[{WORLD}] &r{PREFIX}{NAME}{SUFFIX}&8: &f{MESSAGE}"

tab_format_top = """
&b&lMy Server
&7{ONLINE} of {MAX_PLAYERS} players
"""

tab_format_bottom = """

&7You are in &f{WORLD}
&7Ping {PING} ms
"""
```

| Setting | Without it |
| --- | --- |
| `chat_format` | `{PREFIX}{NAME}{SUFFIX}: {MESSAGE}` |
| `tab_format_top`, `tab_format_bottom` | Nothing above and below the list |

Text between `"""` can have as many lines as you like. Minecraft centers them. An empty line makes some room.

## What can stand in them

| | |
| --- | --- |
| `{NAME}` | Name of the player: who writes in the chat, who looks at the list |
| `{PREFIX}`, `{SUFFIX}`, `{RANK}` | From the [rank](permissions.md) the player shows |
| `{MESSAGE}` | What was written. Only in `chat_format`, which needs it |
| `{WORLD}` | The [World](worlds.md) the player is in |
| `{INSTANCE}`, `{SERVICE}` | Where in the Network |
| `{ONLINE}`, `{MAX_PLAYERS}` | Players in this Instance, and how many fit |
| `{NETWORK_ONLINE}` | Players in the whole Network |
| `{PING}` | Of the player, in milliseconds |
| `{TPS}` | 20.0 when everything is well |

If a name in braces is misspelled, the server says so and keeps what it had.

Colors are written as in prefixes: `&0` to `&9` and `&a` to `&f`, `&#ff8800` for any other, `&l` bold, `&o` italic, `&n` underlined, `&m` struck through, and `&r` for plain again. A color goes on until the next one, also through `{NAME}` and `{MESSAGE}`, unless a prefix has its own. Colors players write themselves stay as they are typed.

The list is brought up to date once a second.

## The chat of vanilla

```toml
chat_format = "<{PREFIX}{NAME}{SUFFIX}> {MESSAGE}"
```

With exactly this line, messages are real chat messages for the client, which can hide those of single players under **Social Interactions**. With any other format they are lines of the server, and players cannot hide each other.

With `online_mode = false`, Minecraft greets everybody who joins with "Chat messages can't be verified" if this is the format, because nobody's messages are signed. With any other format the server tells it that there is nothing to verify, and the note does not appear. This is only about the note: nobody can check who wrote something in either case.

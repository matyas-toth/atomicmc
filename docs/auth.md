# Accounts with a password

With `online_mode = false`, a server lets people in without asking Mojang who they are. Anybody can join as anybody, also with the name of an admin. The plugin `auth` asks for a password first, as AuthMe or nLogin do elsewhere: whoever registers a name keeps it.

![What a new player sees](auth.png)

If all of your players bought the game, use `online_mode = true` instead. It is safer, and nobody has to type anything. Behind a [Velocity proxy](velocity.md), the proxy does that for you.

## What players see

Everybody comes to a place of its own first. They hang in the air, cannot move, see nobody else and have no commands but these:

| | |
| --- | --- |
| `/register <password> <password>`, or `/reg` | The first time |
| `/login <password>`, or `/l` | Every other time |

The command stands in the middle of the screen, and a bar at the top shows how much time is left. When the password is right, they go on to the lobby. After three wrong ones, or after a minute, they have to connect again.

Once they are in, there is also:

| | |
| --- | --- |
| `/changepassword <old password> <new password>` | |
| `/logout` | Back to where one logs in |
| `/auth reset <player>` | Takes the password of a player away, for those with the permission `auth.admin`. Whoever joins with that name first can register it anew, so do it when the owner is ready |

## Set it up

[The Bridge](thebridge.md) comes with it. For a Network of your own:

1. Put `auth.wasm` into `plugins/`. It is in the download of The Bridge, or you build it: `cargo build --release --target wasm32-unknown-unknown -p auth` in the folder `plugins` of the source.
2. Copy `services/auth` from [`examples/thebridge`](../examples/thebridge/services/auth). It has an island with a gate to look at. Any World does, also an empty one.
3. Change `network.toml`:

```toml
online_mode = false
entry_service = "auth"
# auth comes first, so that it is asked before all others.
plugins = ["auth", "my-other-plugin"]

[plugin.auth.config]
destination = "lobby"
```

It has to be in `network.toml`, because it also looks after all other Instances. If somebody gets into one of them without a password, they can neither write nor use a command, and are sent to log in.

| Setting | Default | |
| --- | --- | --- |
| `service` | `"auth"` | The Service where people log in |
| `destination` | `"lobby"` | Where they go then: a Service or an Instance |
| `seconds` | `60` | Time to log in |
| `attempts` | `3` | Wrong passwords until they have to connect again |
| `min_length`, `max_length` | `6`, `64` | How long a password may be |
| `register` | `true` | With `false`, only those who have an account can join |
| `time` | | Where the sun stands meanwhile, from 0 to 23999 |
| `window` | `false` | Ask for the password in a window of the game, with fields to type into. Who closes it still has the commands |
| `texts` | | Other texts than the English ones, see below |

### In your language

`[plugin.auth.config.texts]` has another text for an English one. What is not there stays English, and a text that does not exist is a mistake the server tells you about. `{}` stands for a name or a number, and has to be there as often as in the English text.

```toml
[plugin.auth.config.texts]
"Welcome back, {}!" = "Szia újra, {}!"
"/login <password>" = "/login <jelszó>"
```

All of them are in [`words.rs`](../plugins/auth/src/words.rs).

**Turn off the log in the Service `auth`**, as the example does: `log_commands = false` and `log_chat = false` in its `instance.toml`. What stands behind `/login` and the others never gets into the log. But somebody will type `/logn secret` one day, and the server cannot know what that was.

**Coming from a server without accounts?** Whoever joins first with a name gets it. Let your team register before you open the server.

## How safe it is

- Passwords are not stored, only what [Argon2id](https://en.wikipedia.org/wiki/Argon2) makes of them, with a salt of its own for each. They are in `state/plugins/`.
- Whoever only has the name of an admin has none of their rights before the password. That is so in all Instances.
- Being logged in counts for one connection. The next one has to log in again.
- Nobody can throw out a player who is logged in by joining with the same name. That counts for the player as well: if their connection breaks off without being closed, such as when the Wi-Fi is gone, they have to wait for about half a minute until the server notices.
- `Alice` and `alice` are the same account. Whoever joins with another spelling is told the right one.
- After three wrong passwords for a name, every further one takes longer, up to five seconds, also after connecting again.

What it cannot do:

- **It does not know addresses.** So it cannot limit accounts for each address, or let somebody in without a password because they come from the same one.
- **Without online mode, the connection is not encrypted.** Whoever can listen to it, for example in an open Wi-Fi, can read a password. That is why players are told to use one they use nowhere else.
- There are no codes by email or from an app, and nobody who bought the game gets in without a password.

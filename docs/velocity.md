# Behind a Velocity proxy

[Velocity](https://docs.papermc.io/velocity/) puts several servers behind one address, also on different machines. With it, AtomicMC can stand next to Paper servers, and players go from one to the other with `/server`.

If all you want is a lobby and a few games of AtomicMC, you do not need it. [A Network](example-network.md) does that in one process.

## Set it up

1. In `velocity.toml`, choose the modern forwarding and add your server:

   ```toml
   online-mode = true
   player-info-forwarding-mode = "modern"

   [servers]
   atomic = "127.0.0.1:25566"
   try = ["atomic"]
   ```

2. Copy `forwarding.secret` from the folder of Velocity into the folder of AtomicMC, next to `server.toml` or `network.toml`.
3. Change `server.toml` or `network.toml`:

   ```toml
   bind = "127.0.0.1:25566"
   online_mode = false

   [velocity]
   ```

   Everything below `[velocity]` belongs to it, so put it after the settings that have no heading.
4. Restart both.

`online_mode` above `[velocity]` stays `false`, because Velocity asks Mojang who players are. The server does not start if both of them would.

| Setting under `[velocity]` | Default | |
| --- | --- | --- |
| `online_mode` | `true` | The same as `online-mode` in `velocity.toml`. It decides which id a name has that never joined, for example when you give it a rank |
| `secret_file` | `"forwarding.secret"` | Where the secret is, from the folder of the server |

Instead of the file, you can set the variable `ATOMIC_VELOCITY_SECRET`. It counts more than the file. Changes under `[velocity]`, also a new secret, need a restart.

## What it does

Velocity tells the server the id, name, skin and address of each player, and signs it with the secret. So ranks, bans, `/ban-ip` and the whitelist work as without a proxy. Whoever connects without going through Velocity is refused.

Without a secret, the server does not start. It never falls back to letting everybody in.

## Good to know

- **Keep the port private anyway.** Leave `bind` at `127.0.0.1` if Velocity runs on the same machine. If not, let only the proxy through the firewall. The connection between them is not encrypted, and whoever can listen to it could use a signature again.
- **`seconds_per_ip` under [`[joins]`](joins.md) does not count here**, because all players come from the address of the proxy. Velocity has `login-ratelimit` in `velocity.toml` for that. `max_per_tick` still counts.
- **`/server` belongs to Velocity.** It catches the command before AtomicMC sees it. Use `/instance` to switch between Instances.
- **The ids of players depend on who asks Mojang.** From `online_mode = true` to a Velocity with `online-mode = true`, everybody keeps theirs. If you did not ask Mojang before, everybody gets a new id, and inventories and ranks stay with the old one.
- **With `online-mode = false` in Velocity**, set `online_mode = false` under `[velocity]` too. Anybody can join as anybody then, so use the plugin [`auth`](auth.md).
- **Skins** of Velocity, also those of SkinsRestorer, arrive when a player does. Without `online-mode`, AtomicMC [finds them by name](skins.md).
- **Against bots**, the plugin [`antibot`](antibot.md) works behind the proxy too. It sees the addresses of the players.
- **Only the modern forwarding works.** `legacy` and `bungeeguard` are for Minecraft 1.12 and older.
- Plugins of AtomicMC cannot send players to another server of the proxy yet.

## If it does not work

| What the player sees | Why |
| --- | --- |
| This server only lets players in through its Velocity proxy | They connected to AtomicMC directly, or `player-info-forwarding-mode` is not `modern` |
| The proxy could not prove who you are | The secrets are different. The log of AtomicMC says so too |
| Your server did not send a forwarding request to the proxy | `[velocity]` is missing in `server.toml` or `network.toml` |

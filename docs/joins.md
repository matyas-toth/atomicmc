# How fast players can join

A server that everybody joins at once has a lot to do, and simple attacks do just that. Two limits help. They are in `[joins]` in `server.toml` or `network.toml`, and are on without it, too. `0` is no limit.

```toml
[joins]
seconds_per_ip = 4
max_per_tick = 5
```

| Setting | Default | |
| --- | --- | --- |
| `seconds_per_ip` | `4` | So long after a login, the next one from the same IP address is refused, and the client says how many seconds are left. Whoever tries too early does not have to wait longer because of it |
| `max_per_tick` | `5` | So many players come in with each tick, which is 100 in a second at 20 TPS. The others wait at the loading screen, first come, first served. Whoever has waited for 20 seconds is asked to try again |

Changes apply with [`network reload`](reload.md).

- Looking at the list of servers is no login. You can refresh it and join right after.
- Going from one Instance to another is no login either.
- Connections from the server's own machine (`127.0.0.1`) never wait because of `seconds_per_ip`.
- An attack from many addresses gets past `seconds_per_ip`. `max_per_tick` still spreads it out, but real players then stand in the same queue. The plugin [`antibot`](antibot.md) lets those it knows go first, and checks or refuses the others.

## When to switch them off

**Behind a proxy or a tunnel**, all players have its address, and only one of them could join every 4 seconds. Set `seconds_per_ip = 0` if it runs on another machine. With [`[velocity]`](velocity.md), you do not have to: the server ignores `seconds_per_ip` then. Velocity has a limit of its own, `login-ratelimit` in `velocity.toml`.

**Several players at one address**, such as in a school or at a LAN party, may have to try twice when they join together. Set `seconds_per_ip` lower, or to `0`.

**For tests with bots**, switch both off, or they come in slowly or not at all:

```toml
[joins]
seconds_per_ip = 0
max_per_tick = 0
```

If the bots run on the same machine and connect to `127.0.0.1`, only `max_per_tick` concerns them: 400 of them need about 4 seconds. Think of `max_players` as well.

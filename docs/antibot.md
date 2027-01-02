# Keeping bots out

The plugin `antibot` looks at everybody who logs in, before the server does any work for them. Who looks like a bot has to show that there is a game and a person behind the connection. Players who were here before notice nothing, and come in first while an attack goes on.

It works with and without `online_mode`, and [behind Velocity](velocity.md). It needs a server with SDK 1.11.

## What happens to whom

| Who | Without an attack | During an attack |
| --- | --- | --- |
| A player the server knows | Comes in | Comes in, before everybody who waits |
| Somebody whose name Mojang confirmed | Comes in | Comes in |
| Somebody new | Falls onto a block, which takes about a second and needs no click | Falls, then finds the right item twice |
| Somebody new whose client looks odd | Falls, then finds the right item twice | The same, or is refused if the client looks like a bot in every way |

**The fall.** Players fall onto one of six blocks with different heights. The real game falls in exactly one way and stops at exactly the right height.

**The items.** A menu shows an item, and 18 more below it. One of those looks the same. What the server calls the items has nothing to do with how they look, so a bot that compares names clicks the wrong one.

**Who is known.** Whoever found the items, or played for ten minutes. Without Mojang, anybody can take the name of a known player, so they also have to come from the same network (the first three numbers of an IPv4 address). If that changes, they are new once more.

**An attack** begins with 20 new players within ten seconds, and ends a minute after the last moment with so many.

What makes a client look odd, in points:

| | Points |
| --- | --- |
| It does not know the data of the game that the real one has | 40 |
| It does not answer when it is asked for a cookie | 40 |
| It does not tell its language | 20 |
| It does not tell what it is called. Behind a proxy this does not count | 20 |
| At least four new ones within a minute have the same name with other numbers | 30 |
| At least five new ones within a minute come from the same network | 30 |

## Set it up

1. Build it, `cargo build --release --target wasm32-unknown-unknown -p antibot` in the folder `plugins` of the source, and put `antibot.wasm` from `plugins/target/wasm32-unknown-unknown/release` into the `plugins` folder of your server.
2. Make a Service for the check with two files:

   ```toml
   # services/check/service.toml
   routing = "fixed"
   instance = "main"
   ```

   ```toml
   # services/check/instances/main/instance.toml
   storage_id = "check.main"

   [gameplay]
   max_players = 200
   level_type = "empty"
   feature_player_visibility = false
   always_spawn_on_join = true
   ```

3. Change `network.toml`. `entry_service` stays what it is:

   ```toml
   plugins = ["antibot", "my-other-plugin"]

   [plugin.antibot.config]
   destination = "lobby"
   ```

**Together with [`auth`](auth.md)**, people first go to the check and then log in. Set `destination = "auth"`, and switch `auth` off where the check is, or it sends them away from there: `plugins_off = ["auth"]` in `services/check/service.toml`.

**With a single server** (`server.toml`), there is no other place for the check. Set `service = ""`. Then the plugin only refuses clients that look like bots in every way, and only during an attack.

| Setting | Default | |
| --- | --- | --- |
| `service` | `"check"` | The Service of the check. `""` is for none |
| `destination` | `"lobby"` | Where people go who passed: a Service or an Instance |
| `attack_joins` | `20` | So many new players within ten seconds are an attack |
| `attack_seconds` | `60` | How long it lasts after the last moment with so many |
| `check_all` | `true` | Every new player falls. With `false`, only those do whose client looks odd |
| `suspicious` | `40` | Points from which on somebody also has to find the items without an attack. `0` is for every new player |
| `refuse` | `80` | Points from which on somebody is refused during an attack |
| `verified` | `false` | Also check those whose name Mojang confirmed |
| `known_after` | `10` | Minutes of playing after which somebody is known |
| `remember_days` | `60` | Days until somebody who was not here is forgotten |
| `seconds` | `40` | Time for the whole check |
| `mistakes` | `3` | Mistakes until somebody is kicked |
| `rounds` | `2` | How often the right item has to be found, from 1 to 5 |
| `block_seconds` | `60` | How long an address has to wait after it failed |
| `title` | `"Click the same item below"` | Above the items |

`/antibot status` shows what is going on. `/antibot on` checks as if there were an attack, `/antibot off` stops treating anything as one, and `/antibot auto` leaves it to the plugin again. They work [in the console](plugins.md#commands-of-plugins-in-the-console), too. Permissions: `antibot.admin` for the command, and `antibot.alerts` to hear in the chat when an attack begins and ends. The rank `admin` has both.

## What it cannot do

- **Before an attack is noticed, good bots come in.** A bot that falls like the game and copies everything the real client tells is only asked for the items during an attack. Set `suspicious = 0` to ask every new player for them.
- **A bot written for this check can solve it.** What decides is how items look, and that is in the connection too. It stops the bots people download, and makes those written for your server slower: everybody is checked alone, for seconds.
- **It knows no list of proxies and VPNs**, because plugins cannot open connections.
- **It does not see connections that never log in.** Floods of those are for a firewall or your provider.
- Players of Bedrock, whose names have a dot with Geyser and Floodgate, only find the items, because they fall a little differently.
- If the plugin fails or takes longer than a second to decide, people are refused rather than let in.

## Compared with Sonar and LimboFilter

Measured on 2027-01-01 with Sonar 2.1.55 and LimboFilter 1.1.19 (LimboAPI 1.2.0), each on Velocity 4.4.1 in front of AtomicMC, with the settings they come with. No real Minecraft client took part, so **these numbers say nothing about how often real players are stopped by mistake**.

**Who came in.** 8 bots of each kind, one every five seconds. In the last column of LimboFilter it only looks at the fall, with 6 bots of each kind.

| Bot | antibot | Sonar | LimboFilter | LimboFilter without captcha |
| --- | --- | --- | --- | --- |
| Only logs in (minecraft-protocol 1.68.0) | 0 of 8 | 0 of 8 | 0 of 8 | 0 of 6 |
| mineflayer 4.39.1 | 0 of 8 | 0 of 8 | 0 of 8 | 6 of 6 |
| mineflayer that answers like the real client | **8 of 8** | 0 of 8 | 0 of 8 | 6 of 6 |

Without an attack, Sonar is the strictest: it compares the very first packets after a teleport and lets people steer a boat, which mineflayer does not get right. LimboFilter asks every new player to read a captcha.

During an attack, with 20 bots each of these three kinds and of one that clicks the item by its name, `antibot` let 10 of the 80 in before it noticed, and none afterwards. All 20 came in with a program that was written to solve its menu. No such program was tried on the others.

**What a flood costs.** 1000 logins a second for 8 seconds from as many addresses. The server or proxy had two processor cores of a cloud machine.

| | Processor time for each login | A known player joins meanwhile |
| --- | --- | --- |
| AtomicMC without protection | 3.1 to 3.3 ms, both cores full | not within 10 s |
| antibot, bots are refused | 0.3 to 0.9 ms | in 15 to 27 ms |
| antibot, bots look real and are checked | 1.1 ms | in 55 ms |
| Sonar | 0.3 to 0.4 ms | not within 10 s |
| LimboFilter | 0.5 to 0.6 ms | |
| LimboFilter without captcha | 0.7 to 1.2 ms | in 24 to 28 ms |

- Runs differ by up to a factor of two, so only large differences mean something. The first run after a start is left out for Sonar and LimboFilter with its captcha, because Java is slower then.
- Sonar costs the least because its queue lets 30 logins in with each turn and ends the others. Known players stand in the same queue, also at 100 logins a second. Without a flood they came in after 0.8 s. `queue.max-polls` in its settings changes that.
- Behind the two others there is still a server, which `antibot` has in it already. With 3000 logins a second, known players still came in after 17 ms with `antibot`, and after 22 ms with LimboFilter without its captcha.

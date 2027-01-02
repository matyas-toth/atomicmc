# Ranks and permissions

Every server with a `server.toml` or `network.toml` has ranks and permissions built in. They work the same for a small Survival server and for a Network, and feel familiar if you know LuckPerms.

## The first admin

Type this into the console of the server:

```text
op YourName
```

That gives you the rank `admin` for the whole Network, which may do everything. It works before you have ever joined. If you cannot reach the console, stop the server and run `atomic-server --root <folder> op YourName`.

`/op` and `/deop` in the game do the same, for those who manage permissions for the whole Network.

## Who can do what

Everybody has the rank `default`. It allows the commands everybody has in vanilla (`/msg`, `/list`, `/me` and so on), `/instance` with its other name `/server`, and [`/skin`](skins.md). All other commands need a permission:

| Permission | Allows |
| --- | --- |
| `minecraft.command.<name>` | A vanilla command, such as `minecraft.command.gamemode`. Other names of a command count as the command: `/tp` is `minecraft.command.teleport`. |
| `minecraft.gamemaster` | Editing command blocks in creative mode, the game mode switcher, placing items with block data, changing blocks within `spawn_protection` |
| `minecraft.admin.command_feedback` | Seeing in chat what others do with their commands |
| `atomicmc.instance.use` | `/instance` and `/server` |
| `atomicmc.skin.use` | [`/skin`](skins.md) |
| `atomicmc.join.<service>.<instance>` | Going to a [private destination](#private-destinations) |
| `atomicmc.whitelist.bypass` | Joining without being on the whitelist |
| `atomicmc.permissions.manage` | Changing ranks and permissions, if it is granted for the whole Network |
| `atomicmc.plugins.manage` | `/plugins` with `load`, `unload` and `reload`, for the place where somebody has it |
| `atomicmc.network.manage` | [`/network reload`](reload.md) and [`/network stats`](stats.md) |
| `atomicmc.worlds.manage` | Everything with [`/world`](worlds.md) |
| `atomicmc.worlds.tp.<world>` | Going to a World with `/world tp`, and to its spawn with `/world spawn` |
| `atomicmc.spawn.manage` | `/setspawn` and `/unsetspawn` |
| `atomicmc.npcs.manage` | Everything with [`/npc`](npcs.md) but `console` actions |
| `atomicmc.holograms.manage` | Everything with [`/holo`](holograms.md) but `console` actions |
| `atomicmc.actions.console` | Letting NPCs and holograms [run commands as the console](npcs.md#permission), if it is granted for the whole Network. Whoever has it can do everything the console can, also `/rank` and `/op` |

Plugins add their own. Tab completes all that are known. `minecraft.command.*` stands for everything that begins like that, and `*` for everything.

Who lacks the permission for a command does not see it, and the server refuses it even if the client sends it anyway. Vanilla commands and selectors stay inside the Instance they are run in.

## Ranks

```text
/rank create member
/rank create moderator
/rank parent add moderator member
/rank prefix set moderator "&2[Mod] "
/perm rank allow moderator minecraft.command.kick
/rank grant Alice moderator --service survival
```

A rank has rules, can inherit from several others, and can have a prefix, a suffix and a weight. If somebody has several ranks, the heaviest one is shown in chat and in the list of players. Weight has nothing to do with what somebody may do.

Colors in prefixes are `&a` to `&f` and `&0` to `&9`, `&#ff8800` for any other, `&l` bold, `&o` leaning, `&n` underlined and `&r` for plain. Quotes keep a space at the end.

## Where something counts

| | Counts |
| --- | --- |
| `--network`, or nothing | everywhere |
| `--service survival` | in all Instances of that Service |
| `--instance survival/main` | in that Instance |

Grants of ranks can also run out: `/rank grant Alice vip --for 30d`. Times are `90s`, `15m`, `12h`, `7d` or `1d12h`.

Changes count at once, also for players who are online. When somebody goes to another Instance, the rules of that Instance count from the first moment. It does not matter whether an Instance is awake.

## When rules disagree

1. A [restriction](#restrictions) of the Network beats everything.
2. A rule for an Instance beats one for its Service, and that one beats one for the Network.
3. In the same place, a rule for the player beats one of a rank.
4. If rules still disagree, the answer is no.

A rule with `*` counts as much as one with the full name. So with `--network` rules, a rank that denies `minecraft.command.op` keeps it even from somebody who also has `admin`.

`/perm why` shows how a decision comes about:

```text
/perm why Alice minecraft.command.gamemode --instance survival/main

perm › why › Alice is denied minecraft.command.gamemode in survival/main
  Decided by: deny minecraft.command.gamemode, set on Alice for Instance survival/main
  It takes precedence over:
  - allow minecraft.command.gamemode, from the rank moderator for Service survival, granted for Service survival
```

## Restrictions

What nobody can have, whatever other rules say. You can leave out ranks that somebody has for the whole Network:

```text
/perm restrict add minecraft.command.op admin
/perm restrict list
/perm restrict remove minecraft.command.op
```

Without a rank at the end, a restriction applies to admins, too. The console can always take it away again.

## Letting others hand out ranks

Those with `atomicmc.permissions.manage` for the whole Network can change everything. Others can get the right to hand out some permissions in some place:

```text
/perm delegate add rank moderator minecraft.command.kick --service survival
/perm delegate add user Mia shop.* --service survival
```

They can then use `/rank grant`, `/rank revoke` and `/perm user` there, for those permissions and for ranks that have no others. What a rank inherits counts as well. They cannot create or change ranks, change what admins have, or hand out ranks that come with a right to hand things out.

## Private destinations

`private = true` in a `service.toml` or `instance.toml` hides a Service or Instance. Only those with `atomicmc.join.<service>.<instance>` see it in `/instance` and can go there:

```text
/perm user allow Alice atomicmc.join.build.main
/perm rank allow builder atomicmc.join.build.*
```

Bans, the whitelist and the number of places are checked for every transfer, whether a command or a plugin asks for it.

## The whitelist

Every Instance has its own. While it is on, only players on the list and those with `atomicmc.whitelist.bypass` can join. In the game, `/whitelist` is about the Instance you are in. In the console, say for which one, unless there is only one:

```text
whitelist on --instance survival/main
whitelist add Alice --instance survival/main
```

| Command | |
| --- | --- |
| `whitelist on`, `whitelist off` | Also in `instance.toml` or `server.toml`, as `whitelist` |
| `whitelist add <player>`, `whitelist remove <player>` | The player need not have joined before. Upper and lower case are the same. Nobody who is there has to go |
| `whitelist list` | |
| `whitelist reload` | Read `whitelist.json` again after you edited it. If it has a mistake, the list stays as it is |

The list is in `tenants/<storage_id>/whitelist.json` in the folder of the worlds, once somebody was added. If you edit it while the Instance is awake, reload before you add or remove somebody, because these commands write the whole file.

## All commands

They work in the console without the slash.

| Command | |
| --- | --- |
| `/rank list`, `/rank info <rank>` | |
| `/rank create <name>`, `/rank delete <rank>` | |
| `/rank grant <player> <rank> [where] [--for <time>]` | |
| `/rank revoke <player> <rank> [where]` | The same place the grant has. |
| `/rank parent add\|remove <rank> <parent>` | A circle is refused. |
| `/rank prefix\|suffix set <rank> <text>`, `... clear <rank>` | |
| `/rank weight <rank> <number>` | |
| `/perm rank allow\|deny\|unset <rank> <permission> [where]` | |
| `/perm user allow\|deny\|unset <player> <permission> [where]` | |
| `/perm user info <player>` | Ranks and rules of a player. |
| `/perm why <player> <permission> [where]` | In the game, it asks about the Instance you are in unless you say otherwise. |
| `/perm restrict add <permission> [ranks]`, `... remove <permission>`, `... list` | |
| `/perm delegate add\|remove rank\|user <who> <permission> [where]`, `... list` | |
| `/perm history [count]` | Who changed what. |

Players are named by name or id. A grant to somebody who has never joined waits for them: with online mode, it goes to the first player who joins with that name.

## Files

`state/permissions/permissions.json` has everything, and `audit.jsonl` next to it has one line for every change, with who made it and when. Change `permissions.json` only while the server is stopped. Ranks belong to the Network, not to worlds: they stay when you reset or delete a world.

## Coming from lists of operators

Before there were ranks, `operators = [...]` in the configuration files said who may use commands. The next start carries these lists over, and `ops.json` files from before them. Everybody keeps exactly what they could do:

| Before | Now |
| --- | --- |
| `operators` in `server.toml` or an `instance.toml`, or an `ops.json` | The rank `operator` for that Instance, which allows `minecraft.*` and passing the whitelist |
| `operators` in `network.toml` | `atomicmc.instance.use` for the Network, which everybody has now anyway |

**Nobody becomes an admin of the Network by this.** You decide who does. Look first, if you like:

```sh
atomic-server --root <folder> migrate --preview
atomic-server --root <folder> migrate --admin YourName
```

The second one carries the lists over without starting the server and makes you an admin. The files as they were are kept in `state/migrations/`.

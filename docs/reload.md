# Changing a server while it runs

Edit the configuration files, add or remove folders, then type this into the console:

```text
network reload --preview
network reload
```

The first line only says what would change. The second one does it, while everybody keeps playing. In the game, `/network reload` does the same for those with the permission `atomicmc.network.manage`. It works for a single server with a `server.toml` as well.

Everything is read and checked first: settings, folders and plugins. **If there is a mistake anywhere, nothing changes**, and you see which file has it.

```text
> network reload --preview
  New Instance hardcore/main
  survival/main: max_players 20 → 40
  survival/main: difficulty normal → hard
  Needs a restart of the server: online_mode false → true
This was a preview. /network reload does it
```

If you only work on a plugin, `plugins reload <plugin>` is enough, and leaves the others alone. See [Running plugins](plugins.md#reload).

## What can change

| Change | While the server runs? |
| --- | --- |
| `motd`, `max_players`, `difficulty`, `whitelist`, `pvp`, `hunger`, `allow_flight`, `spawn_monsters`, `spawn_animals`, `allow_nether`, `spawn_protection`, `view_distance`, `gamemode` | Yes, at once. `gamemode` is for players who join for the first time |
| `chat_format`, `tab_format_top`, `tab_format_bottom`, `spawn`, `always_spawn_on_join`, `resolve_selectors_in_books`, `log_commands`, `log_chat` | Yes, at once |
| [`feature_combat`, `feature_weather`, `feature_time_cycle`, `feature_mob_ai`, `feature_advancements`, `feature_join_messages`](features.md) | Yes, at once |
| [`feature_world_generation`](features.md#feature_world_generation) | From the next time the Instance wakes up |
| [Worlds](worlds.md) and their `world.toml` | Yes. A folder that is new opens, and one that is gone closes. After another `type` or `seed`, players leave the World and new chunks are different |
| `npcs.toml` and `holograms.toml` of a World ([NPCs](npcs.md), [holograms](holograms.md)) | Yes, at once |
| `hardcore` | Yes. The difficulty is hard while it is on, and who dies can only look on. Players see the other hearts when they join again |
| [`joins`](joins.md) | Yes, at once |
| [Resource packs](resource-packs.md) and `resource_pack` | Yes, at once. Those who play get the new pack |
| [`skins`](skins.md) | Yes, for the next time somebody joins |
| `entry_service`, `routing`, `private` | Yes, for the next time somebody joins or goes somewhere |
| [Templates](instances.md#templates) | They are read when a plugin makes an Instance, without a reload. Instances that exist stay as they are |
| [Data packs](datapacks.md) | Yes, with `/reload` in the Instance |
| Plugins and their settings | Yes. If anything about plugins is different, all of them start anew, as with `plugins reload` |
| A new Service or Instance | Yes. It appears in `/instance` and starts when the first player comes |
| A removed Service or Instance | Yes. Its players go to the entry Service first |
| A renamed folder | Yes, even with players in it |
| `bind`, `metrics_bind`, `online_mode`, [`velocity`](velocity.md), [`logs`](logs.md) | No. They need a restart, and the command says so |
| `seed`, `level_type` | Only for a world that does not exist yet |
| `server.toml` into `network.toml` | No. [Stop the server and upgrade it](../server_architecture.md#running-phase-1) |

If somebody lowers `max_players` below the number of players who are there, nobody has to go. The next ones wait.

## Settings that commands change, too

`/difficulty`, `/whitelist on`, `/defaultgamemode`, `/setspawn`, `/world`, `/npc` and `/holo` write into the same files. If you edit one of these settings, your edit counts. If you edit something else, what the command did stays.

## Adding an Instance

Make the folder with its `instance.toml` and, for a new Service, the `service.toml`. The quickest way is to copy one you have. **Remove the line `storage_id` from the copy**, so that it gets worlds of its own. `network reload` writes a new one and makes the folders that are missing.

## Removing an Instance

Move its folder away, or only rename its `instance.toml` to switch it off. After `network reload`, its players hear that it was closed and go to the entry Service, even if that is private. Who finds no room there is disconnected with the reason.

The server never deletes saves. If you put the folder back and reload, everything is as it was. What is saved after you took the folder away, for example because somebody was still in there, waits in `state/removed` and joins the rest the next time somebody enters the Instance, also if you restarted the server instead of reloading.

A new Instance with the name of a removed one starts with a new world.

## Renaming

Rename the folder of a Service or Instance and reload. The `storage_id` in the `instance.toml` keeps its worlds and inventories attached, so leave that line alone. Players who are in it stay and play on.

- Change the old name where other files have it: `entry_service`, `instance` in a `service.toml` with fixed routing, `transfers` and settings of plugins. The command refuses to go on if one of the first three leads nowhere.
- Ranks and rules for the Instance move along.
- **Rules for a whole Service, and what its plugins have stored for it, belong to the name of the Service** and do not move. The command tells you if there is something like that. The files are in `state/plugins/service/<name>`.

If Windows says that a folder is in use, the server is saving something. Try again in a moment.

Reload soon after moving a folder. Until then an Instance that is asleep stays asleep rather than starting with an empty world.

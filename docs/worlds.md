# Worlds

An Instance can have more than one World: a map to build on next to Survival, an arena, a museum with your old server in it. Every Instance has a first one, `survival`. The others are made with `/world`, and players keep their inventory, ranks and chat when they go from one to the other.

If you know Multiverse, most of this will look familiar.

## Make a World

```text
/world create farms                 terrain like in vanilla
/world create plots flat            grass on dirt
/world create sky empty             nothing but a platform of 5x5 stone
/world create farms normal 12345    with a seed
/world create hell nether           players come into the Nether; end works, too
/world tp farms
```

The console knows the same commands without the slash. In a Network, say for which Instance: `world create farms --instance survival/main`.

Names have up to 32 lower case letters, digits, `-` and `_`.

### From a schematic

Put the file into the folder `schematics` next to `server.toml` or `network.toml`. Folders inside it are fine.

```text
/world schematic lobby castle.schem
```

The building stands in the middle of an otherwise empty World, with its chests, signs, entities and biomes. Players come in at the highest safe place nearest to its middle. If you want them somewhere else, go there and type `/world setspawn`.

| File | From |
| --- | --- |
| `.schem` | WorldEdit and others, versions 1 to 3 of the Sponge format |
| `.litematic` | Litematica, with any number of regions |
| `.schematic` | MCEdit and WorldEdit from before Minecraft 1.13 |
| `.nbt` | Structure blocks |

Files from older versions of Minecraft work. Blocks that 1.21.8 does not have are left out, and you are told which. A building can be up to 384 blocks high and have up to 268 million blocks.

### From a vanilla world

Copy the folder of a world, the one with `level.dat` in it, into the folder `imports`:

```text
/world import museum old-server
```

Worlds of single player, vanilla servers, Spigot and Paper work. For Paper, copy `world`, `world_nether` and `world_the_end`, and import `world`: the other two come along. Seed, spawn, time, weather, border, changed game rules and how far the fight with the dragon has come are taken over, and new chunks continue the old terrain. Inventories, advancements, scoreboards, maps, [data packs](datapacks.md#from-another-server) and `/forceload` are not. The command tells you what this world had of the last four, and its difficulty.

- The world has to be from Minecraft 1.18 or newer in all of its chunks. If it is older, open it once in Minecraft 1.21.8: **Edit World → Optimize World**.
- Regions packed with LZ4, which a server only does when it is told to, cannot be read. Let the server pack them anew, and copy the world again:
  - Vanilla: set `region-file-compression=deflate` in `server.properties`, and start 1.21.8 once with `--recreateRegionFiles`.
  - Paper: set `compression-format: ZLIB` under `unsupported-settings` in `config/paper-global.yml`, and start it once with `--forceUpgrade --recreateRegionFiles`.
- Big worlds take some minutes and about as much space as they had. Nobody has to wait meanwhile.
- The folder in `imports` stays as it is. You can remove it afterwards.

## What a World has of its own

Blocks, entities, time, weather and the border belong to a World, and so do its own Nether and End. While nobody is there, it stands still.

Everything else is taken from the Instance, unless you say otherwise:

```text
/world set farms difficulty hard
/world set farms pvp false
/world gamerule farms doDaylightCycle false
/world unset farms pvp              as in the Instance again
/world info farms
```

| Setting | |
| --- | --- |
| `difficulty` | `peaceful`, `easy`, `normal` or `hard` |
| `pvp` | Whether players can hurt each other |
| `hunger` | Whether the food bar goes down. With `false` it fills up and stays full, so nobody starves, and wounds still heal |
| `spawn_monsters`, `spawn_animals` | Whether they appear by themselves |
| `allow_nether` | Whether Nether portals work |
| `view_distance` | 2 to 32 chunks |

All [game rules](https://minecraft.wiki/w/Game_rule) work with `/world gamerule`.

Vanilla commands are about the World you are in: `/time`, `/weather`, `/worldborder`, `/setworldspawn`, and also `/gamerule` and `/difficulty`. In the first World, the last two change the Instance, and with it every World that has nothing of its own there. `/execute in atomicmc:farms run ...` reaches a World from outside, `atomicmc:farms/the_nether` its Nether.

The settings are in `worlds/farms/world.toml`. You can edit that file, too, and type [`network reload`](reload.md):

```toml
type = "normal"
seed = 12345
spawn = { x = 0.5, y = 70.0, z = 0.5, yaw = 90.0 }

[settings]
difficulty = "hard"
pvp = false

[gamerules]
doDaylightCycle = false
```

The first World has no such file. Its settings are those in `server.toml` or `instance.toml`.

Its seed is a random one. To choose it, set `seed` under `[gameplay]` there before the server creates the World. Later changes do not count: a World keeps the seed it began with, and `/world info` shows it.

## Commands

| Command | |
| --- | --- |
| `/world list` | All Worlds, and how many players are there |
| `/world info [world]` | Its seed, its spawn and what is set |
| `/world tp <world> [player]` | Go there, or send somebody |
| `/world spawn` | Go to the spawn of the World you are in, the one `/world info` shows. If it is in the air or inside blocks, you come in on the ground there |
| `/world create <name> [type] [seed]` | `normal`, `flat`, `empty`, `nether` or `end` |
| `/world schematic <name> <file>` | From a file in `schematics` |
| `/world import <name> <folder>` | From a folder in `imports` |
| `/world clone <world> <name>` | A copy as it is right now, with its [NPCs](npcs.md) and [holograms](holograms.md). Works for `survival`, too |
| `/world setspawn` | Who goes to this World comes in where you stand |
| `/world set <world> <setting> <value>`, `/world gamerule <world> <rule> [value]`, `/world unset <world> <setting>` | See above |
| `/world reset <world>` | As it was when it was made: the building stands again, everything else is gone. Settings, NPCs and holograms stay |
| `/world unload <world>`, `/world load <world>` | Close a World without losing it, and open it again |
| `/world delete <world>` | Take it away |

Nothing is ever deleted for good. `reset` and `delete` put what was there into `state/removed/worlds`. Remove it from there when you need the space. To bring a deleted World back, move its folder to `worlds`, give it its name again and type `network reload`.

Players in a World that is closed, reset or deleted go to the spawn of the Instance, or of `survival`. So do those who left the game there.

| Permission | |
| --- | --- |
| `atomicmc.worlds.manage` | Everything |
| `atomicmc.worlds.tp.<world>` | `/world tp`, `spawn`, `list` and `info` for one World. `atomicmc.worlds.tp.*` for all |
| `atomicmc.spawn.manage` | `/setspawn` and `/unsetspawn` |

`/perm rank allow default atomicmc.worlds.tp.*` lets everybody travel.

## The spawn of an Instance

Without any setting, new players start in `survival` where vanilla puts them. To have them start somewhere else, stand there, in any World, and type:

```text
/setspawn
```

- Who joins this Instance for the first time comes in there.
- Who dies without a bed or respawn anchor comes back there. Without a spawn of the Instance, they come back at the spawn of the World they died in.
- With `always_spawn_on_join = true`, everybody who joins comes in there, every time.
- `/unsetspawn` takes it away again.

`spawn_protection` keeps everybody without the permission `minecraft.gamemaster` from building near the spawn of `survival`, which is the one `/setworldspawn` moves, not that of `/setspawn`.

It is saved in `server.toml` or `instance.toml`:

```toml
[gameplay]
always_spawn_on_join = true
spawn = { world = "lobby", x = 0.5, y = 64.0, z = 0.5, yaw = 180.0 }
```

`/setspawn` is for the whole Instance. `/world setspawn` is where `/world tp` takes people in one World.

## Where the files are

```text
my-server/
├── server.toml
├── schematics/            buildings for /world schematic
├── imports/               vanilla worlds for /world import
└── worlds/
    ├── survival/          the first World, and all players
    └── farms/
        ├── world.toml     settings
        ├── npcs.toml, holograms.toml   what /npc and /holo made. The first World has them, too
        ├── overworld.map  terrain from a schematic or an import, never changed
        ├── blocks.dat     blocks that were changed
        └── world.json     entities, chests, time and weather
```

In a Network, `worlds` is in the folder of each Instance, and `schematics` and `imports` are next to `network.toml`. To move a World to another Instance, stop the server or `/world unload` it, move its folder, and type `network reload`.

`level_type` in `server.toml` or `instance.toml` can be `empty` as well, for a first World without terrain.

# Running plugins

For owners of a server. To write plugins, see the [SDK](sdk/README.md).

A plugin is a single `.wasm` file. It runs on every system without a rebuild, only reaches what you allow, and cannot take the server down when it crashes.

## Install one

1. Put the file into a `plugins` folder.
2. Add its name, without `.wasm`, to `plugins = [...]` in the configuration file of the place where it should run.
3. Start the server, or type `plugins reload` into the console.

On a server that runs, `/plugins load <plugin>` does the last two steps for you. See [below](#a-single-plugin).

A file that is not in a list does nothing.

| Configuration file | Runs in |
| --- | --- |
| `network.toml` | every Instance |
| `services/<service>/service.toml` | the Instances of that Service |
| `services/<service>/instances/<instance>/instance.toml` | that Instance |
| `server.toml` | your one server |

The server looks for the file in the `plugins` folder next to the configuration file, then in that of the Service, then in that of the Network. So one file in the Network's folder can be enabled wherever you like.

A plugin that is installed on an Instance cannot look into others or change anything there.

## Configure one

```toml
plugins = ["lobby-compass"]

[plugin.lobby-compass]
# Services and Instances it may send players to. A plugin of the whole Network needs no list.
transfers = ["survival"]

[plugin.lobby-compass.config]
# The rest is up to the plugin.
title = "Where to?"
```

The server checks all plugins before it opens its port. If a file is missing, a setting has a typo or two plugins have the same command, it says so and does not start.

## Reload

`plugins reload` in the console, or `/plugins reload` with the permission `atomicmc.plugins.manage` for the Network, loads all plugins and their settings again while everybody keeps playing. If something is wrong, nothing changes and you see why. Open menus and sidebars of plugins close, and what a plugin only kept in memory is gone.

To change other settings, Services or Instances at the same time, use [`network reload`](reload.md), which loads the plugins as well. `plugins reload` tells you to if the files have other Services or Instances than those that run.

### A single plugin

These leave all other plugins alone: they keep their memory, timers, menus and sidebars.

| Command | |
| --- | --- |
| `/plugins load <plugin>` | Starts a plugin whose file is in a `plugins` folder. |
| `/plugins unload <plugin>` | Stops it. Its commands, menus, sidebar and timers go, and **what it protected is not protected any more**. |
| `/plugins reload <plugin>` | Reads its file and settings again and starts it anew. Use this after an update of the plugin. |

In the game, `load` and `unload` are about the Instance you are in. For another place, end with `--instance survival/main`, `--service survival` or `--network`. In the console of a Network you always have to name the place. You need the permission `atomicmc.plugins.manage` for the place, with every Instance in it.

- **It stays that way after a restart**, because both commands write into the configuration file of the place. `load` adds a plugin to `plugins` if it is not installed yet. `unload` adds it to a second list, `plugins_off`, and leaves `plugins` and the settings as they are:

  ```toml
  # services/lobby/instances/main/instance.toml
  plugins_off = ["scoreboard"] # Not here, although network.toml has it
  ```

- What is in `plugins_off` does not run in that place, wherever it is installed. Something that is off for the whole Network cannot be loaded for one Instance; load it with `--network` first. That also switches it on where it was off for a single Service or Instance.
- `reload` concerns every Instance the plugin is installed for, because they share its file and settings. So a plugin in `network.toml` needs the permission for the Network. In the game it reloads what runs in your Instance, in the console every plugin of that name.
- `load` reads the file again only if the plugin runs in no Instance at that moment. If it still runs elsewhere, the new place gets the same version; `reload` updates all of them.
- What a plugin has stored stays, also while it is unloaded. It belongs to the place the plugin is installed on: `economy` in `instance.toml` does not know the balances it had in `network.toml`.
- Plugins that use the unloaded one get an error when they call it, as `shop` does without `economy`. If one of them cannot even start without it, nothing changes and you see which.

`plugins` lists what is installed. `/plugins` in the game shows how the plugins of that Instance are doing.

### Commands of plugins in the console

Type them without the slash. In a Network, say in which Instance:

```text
antibot status --instance lobby/main
eco give Alice 100 --instance survival/main
```

The console has all permissions. An Instance that is asleep wakes up for the command and stays awake for at least ten seconds. Answers that take longer than the command itself are in the log, with the name of the plugin in front.

Of the plugins below, these commands work there: `/antibot`, `/auth`, `/balance` with a player, `/eco`, `/bridge stats` with a player, `/bridge top`, `/tps`, `/mspt`, `/profiler`, `/usagebar` and `/tpsbar` with a player, `/pregen`, and `/region`. The others need somebody in the game, such as `/shop`, `/pay` and everything of `worldedit`. A plugin [chooses itself](sdk/reference.md#commands-in-the-console) which ones it offers, so those built for an older server have to be updated for it.

## The reference plugins

Their source is in [`plugins/`](../plugins). Most of them come with the [example Network](example-network.md) in every release, and `thebridge` with [The Bridge](thebridge.md). [Build](../plugins/README.md#build-and-test) `antibot`, `anticheat`, `essentials`, `pregen`, `profiler`, `regions`, `tpsbar` and `worldedit` yourself.

### economy

Money that follows players through the Network. Install it on the Network.

| Setting | Default | |
| --- | --- | --- |
| `starting_balance` | `100` | What everybody begins with. |
| `wallets` | `[]` | Plugins that may take and give money, such as `["shop"]`. |

Commands: `/balance [player]`, `/pay <player> <amount>`, `/eco give|take|set <player> <amount>`. Permissions: `economy.balance` and `economy.pay` (everybody), `economy.balance.others`, `economy.admin`.

### thebridge

A whole minigame, with a [guide of its own](thebridge.md). Install it on the Network. Commands: `/play`, `/leave`, `/bridge stats|top|watch|test`. Permission: `thebridge.admin`.

### shop

`/shop` opens a menu that sells things for the money of `economy`. Install it on an Instance or Service.

| Setting | Default | |
| --- | --- | --- |
| `title` | `"Shop"` | |
| `offers` | three examples | A list of up to 53 with `item`, `price`, `count` (1) and `name`. |

Permission: `shop.use` (everybody).

### essentials

What players of a survival server ask for first: homes, teleport requests, `/back`, warps and `/spawn`.

| Command | |
| --- | --- |
| `/home [name]`, `/homes` | Goes to a home. Without a name, to the only one, or it shows which there are |
| `/sethome [name]`, `/delhome <name>` | Makes this place a home, which is called `home` without a name, or deletes one |
| `/tpa <player>`, `/tpahere <player>` | Asks somebody whether you may come, or whether they want to come to you |
| `/tpaccept [player]`, `/tpdeny [player]` | Answers, without a name the newest request. A click on **Accept** or **Deny** does the same |
| `/back` | To where you died, or were before the last teleport |
| `/warp [name]`, `/warps` | Goes to a warp, or shows which there are |
| `/setwarp <name>`, `/delwarp <name>` | Makes this place a warp, or deletes one |
| `/spawn` | To the place of [`/setspawn`](worlds.md#the-spawn-of-an-instance), otherwise to the spawn of the first World |

Its messages look like those of [AtomicMC itself](dev/messages.md). Every teleport has a countdown, which ends when the player moves or gets hurt, and nobody lands in lava, inside blocks or above a drop: they come in on the ground below or somewhere safe nearby, or hear that there is no such place.

| Setting | Default | |
| --- | --- | --- |
| `countdown` | `3` | Seconds to stand still. 0 teleports at once. |
| `cooldown` | `5` | Seconds between two teleports. |
| `homes`, `requests`, `back`, `warps`, `spawn` | `true` | `false` leaves out the commands of that part. |
| `max_homes` | `3` | How many homes everybody can have. |
| `home_limits` | | More for some, such as `{ vip = 10 }` for those with the permission `essentials.homes.vip`. |
| `request_seconds` | `120` | How long a request can be answered. |
| `warp_permissions` | `false` | With `true`, the warp `market` needs the permission `essentials.warp.to.market`. |

Install it on the Network or a Service, and homes, warps, `/back` and requests also lead to other Instances there. On one Instance, it stays inside of it. In some places you may want less: `/perm rank deny default essentials.home.set --service arena`.

| Permission | Who has it | Allows |
| --- | --- | --- |
| `essentials.home`, `essentials.home.set` | everybody | `/home`, and `/sethome` with `/delhome` |
| `essentials.tpa` | everybody | Asking and answering |
| `essentials.back`, `essentials.back.death` | everybody | `/back`, and going back to where one died |
| `essentials.warp`, `essentials.spawn` | everybody | `/warp` and `/spawn` |
| `essentials.warp.manage` | `admin` | `/setwarp` and `/delwarp` |
| `essentials.instant` | `admin` | No countdown and no cooldown |

`/back` does not know about `/instance` and other ways to another Instance that are not of this plugin.

### spawn-protection

Nobody without `spawn_protection.bypass` can build around the spawn, use or open anything there, or touch what stands and hangs there. Explosions break nothing there.

| Setting | Default | |
| --- | --- | --- |
| `radius` | `16` | Blocks around the spawn of the overworld, over the whole height. |
| `area` | | A box instead: `{ from = [0, 60, 0], to = [31, 100, 31] }`. |
| `world` | `"survival"` | The [World](worlds.md) of that box. |
| `dimension` | `"overworld"` | The dimension of that box. |
| `message` | `"The spawn is protected"` | |
| `usable` | `[]` | Blocks everybody may use there, such as `["oak_door", "stone_button"]`. |
| `pvp` | `false` | Whether players can hit each other there. |

It does not stop water and lava that flow in from outside, pistons, fire, or mobs that move blocks.

### lobby-compass

Everybody gets a compass that opens a menu of destinations. It needs each destination under `transfers`.

| Setting | Default | |
| --- | --- | --- |
| `title` | `"Where to?"` | |
| `slot` | `4` | Slot of the hotbar, from 0 to 8. |
| `destinations` | | A list of `to`, `name`, `item` (`grass_block`) and `description`, a list of lines. |

### scoreboard

A sidebar with a layout for each Service or Instance. Install it on the Network.

| Setting | Default | |
| --- | --- | --- |
| `refresh` | `20` | Ticks between two refreshes. |
| `layouts.<place>` | | `title`, `color` and `lines`, at most 15. The place is a Service or, in quotes, an Instance such as `"survival/main"`. |

Lines can have `{player}`, `{rank}`, `{balance}`, `{online}`, `{max}`, `{network}`, `{tps}`, `{mspt}`, `{instance}` and `{ping}`.

### profiler

Tells how the server keeps up, what its time goes into, and what it uses of its machine. It needs a server with SDK 1.3.

- `/tps`: ticks per second over the last 1, 5 and 15 minutes. 20 is full speed.
- `/mspt`: average, shortest and longest tick of the last 5 seconds, 10 seconds and minute. 50 ms is the limit.
- `/profiler [seconds]`: the parts of a tick by time, CPU, RAM and network, the slowest tick, and which entities there are. It looks back 60 seconds, or up to 300.
- `/usagebar [player]`: shows three boss bars with CPU, RAM and network, or hides them. They come back when the player does.

| Setting | Default | |
| --- | --- | --- |
| `interval` | `20` | Ticks between two updates of the bars, from 1 to 1200. 20 are a second. |
| `bandwidth` | `100` | Mbit/s of your connection. The bar of the network is full at that. |

CPU and RAM are there twice. `server` is AtomicMC with all of its Instances, compared with what it may use: the limits of its container or service, or the whole machine without any. `whole system` is everything that runs on the machine. Network is the traffic of players only.

Permissions: `profiler.tps` for `/tps` and `/mspt`, `profiler.use` for `/profiler`, `profiler.usagebar` for the bars, and `profiler.usagebar.others` for those of somebody else. The rank `admin` has all of them.

### tpsbar

`/tpsbar [player]` shows a boss bar with TPS, MSPT and ping, or hides it. It comes back when the player does.

| Setting | Default | |
| --- | --- | --- |
| `interval` | `20` | Ticks between two updates, from 1 to 1200. |
| `fill` | `"mspt"` | What the length and color of the bar show: `"mspt"` or `"tps"`. |

Permissions: `tpsbar.use`, and `tpsbar.others` for the bar of somebody else. The rank `admin` has both.

### antibot

Checks new players before they come onto the server, and lets known ones in first during an attack. It has a [guide of its own](antibot.md), and needs a Service for the check and a server with SDK 1.11. Install it on the Network. Command: `/antibot status|on|off|auto`. Permissions: `antibot.admin`, `antibot.alerts`.

### anticheat

Stops players who fly or speed with a cheating client but stay below the limits of the game itself, which are as wide as on Paper. It puts them back to where they last stood, swam, climbed or glided as they should. It needs a server with SDK 1.9. Install it on the Network, a Service or an Instance.

| Setting | Default | |
| --- | --- | --- |
| `tolerance` | `1.0` | Blocks a player may be off, added up, from 0.5 to 50. Less is stricter. Raise it if honest players with bad connections are put back. |
| `pull_back` | `true` | Without it, players are only reported. |
| `kick_after` | `0` | Kick who is caught in this many different seconds of a minute. 0 never kicks. |
| `alerts` | `true` | Tell everybody with `anticheat.alerts` in the chat. The log always has it. |
| `report_every` | `2` | Seconds between two reports of the same check about the same player. 0 reports every movement. |
| `bypass` | `true` | Leave those with `anticheat.bypass` alone. **The rank `admin` has it**, so switch this off to try the plugin yourself. |

Each report names the check, and how often the player failed it without a minute's break in between: `[Anticheat] Steve failed Fly B x12: stays in the air instead of falling`. Hovering over it in the chat shows the movement, the place, how far it was off, the ping, and the TPS measured over the last five seconds. The log has the same. A click prepares `/tp`.

| Check | What the player does |
| --- | --- |
| Speed A, B, C | Runs, moves through the air, or swims faster than possible |
| NoSlow A | Is as fast as ever while eating, blocking, drawing a bow or using another item |
| NoSlow B | Is as fast as ever while sneaking |
| NoSlow C | Is as fast as ever in cobwebs and berry bushes, and on soul sand, honey and slime |
| NoSlow D | Is as fast in water or lava as on land |
| Fly A | Goes up in the air |
| Fly B | Stays in the air, or sinks more slowly than things fall |
| Fly C | The same, while the client hardly says anything |
| Jump A | Jumps higher than possible |
| Spider A | Climbs a wall that has nothing to climb |
| Jesus A | Walks on water or lava |
| NoFall A | Claims to stand while falling. They are not put back, but take the damage of the fall |
| Elytra A | Glides faster than possible |
| Timer A | Moves more often than time passes for |
| Vehicle A, B | Rides faster than possible, or flies with what they ride |

It only knows about movement, so it does not notice reach, automatic fighting or seeing through walls. It is lenient where the server cannot tell what moves a player:

- Whoever glides with an elytra only has a limit to their speed.
- Next to pistons, shulker boxes, shulkers, boats and minecarts, slow movements are free.
- In water and lava, players can go up faster than they swim.
- A cobweb that appears where a player already is counts once their client can know of it.
- Jumps that are only a little higher than normal pass if they are rare.
- Once within two seconds after a hit, an explosion or slime on a piston, players may move as far as it can have thrown them.
- Boats that go up a little and then sink slowly get further than they should.

Permissions: `anticheat.bypass` and `anticheat.alerts`. The rank `admin` has both.

### pregen

Generates the world before anybody gets there, so that nobody has to wait for new land. It works like [Chunky](https://github.com/pop4959/Chunky) for Paper and Fabric and has most of its commands, with `/pregen` instead of `/chunky`, but is a plugin of its own. It needs a server with SDK 1.10.

```text
/pregen radius 2000
/pregen start
```

This makes everything up to 2000 blocks from the middle of the world you are in.

| Command | |
| --- | --- |
| `/pregen start [world] [shape] [x] [z] [radius]` | Starts with what you picked, or with what stands here. |
| `/pregen world [world]` | Picks a world: `survival`, or `survival/the_nether` and `survival/the_end`. Without one, that where you are. |
| `/pregen shape <square\|circle>` | |
| `/pregen center [x] [z]`, `/pregen spawn` | Picks the middle: a place, or the spawn. Without numbers, where you stand. |
| `/pregen radius <blocks>` | Up to 500,000. |
| `/pregen selection` | What you picked. At first that is a square of 500 blocks around 0 0. |
| `/pregen progress` | How far everything is, how fast it goes, and how long it will take. |
| `/pregen pause\|continue\|cancel [world]` | One task, or all. What is generated stays. |

| Setting | Default | |
| --- | --- | --- |
| `log_every` | `60` | Seconds between two lines about the progress in the log. 0 writes none. |
| `rest_at_players` | `0` | Rest while so many players are in the Instance. 0 never rests. |

- The server uses all processors but one for it, at a low priority, and begins no new chunks while players wait for theirs. Expect 20 to 27 chunks a second for each processor: a radius of 2000 blocks has 63,001 chunks, which take 10 to 14 minutes with four of them, and 350 MB.
- It goes on when everybody leaves, and the Instance stays awake until it is done. **After a restart it goes on once the Instance wakes up, which is when the first player joins or you type `pregen progress` into the console.**
- The terrain is in `state/pregenerated`, apart from the cache in `state/chunks`. It has no limit and survives updates of the server, so what was generated stays the way it was even when the generator changes. Where it meets land that a server with a newer generator made, a tree or a vein of ore may be cut off. It stops when less than 1 GiB is free on the disk.
- Worlds with the same seed share it, and it stays when one of them is deleted. With the server stopped, you can delete the folder: the server then generates the terrain anew when somebody gets there. If the generator changed in the meantime, that may not fit what players built.
- From the console, `pregen` begins with the overworld of the first World instead of where you are. The log tells the progress.

Permission: `pregen.use`. The rank `admin` has it.

### regions

Protects places the way people know it from WorldGuard: named boxes in which only their owners and members build, with flags for everything else. It is a plugin of its own and cannot read WorldGuard's files. It needs a server with SDK 1.14.

```text
//wand
/region define market
/region addmember market Alice
/region flag market pvp deny
```

Select two corners with [worldedit](#worldedit), and everything in that box is protected. Without worldedit, type the corners: `/region define market 0 60 0 40 120 40`. `/rg` is short for `/region`.

| Command | |
| --- | --- |
| `/region define <name> [from] [to]` | Protects what you selected, or what is between two corners |
| `/region redefine <region> [from] [to]` | Moves a region there and keeps everything else about it |
| `/region remove <region>` | Protects it no longer |
| `/region info [region]`, `/region list` | What is where you stand or about one region, and all of them |
| `/region select <region>` | Selects it in worldedit |
| `/region addmember\|removemember <region> <player>` | Members build there. Owners choose the members of their regions themselves |
| `/region addowner\|removeowner <region> <player>` | |
| `/region flag <region> <flag> <allow\|deny\|none>` | Says what may happen there. `none` takes the flag away |
| `/region flag <region> greeting\|farewell <text>` | Said to those who come in or go out. `none` takes it away |
| `/region flags` | All flags |
| `/region priority <region> <number>` | Where regions overlap, the highest one decides |
| `/region bypass` | Lets regions count for you as for everybody else, or not any more. **The rank `admin` may do everything in all regions**, so type this to try them yourself |

| Flag | Is about | Without it |
| --- | --- | --- |
| `build` | Building, and whatever has no flag of its own. `allow` lets everybody build, `deny` not even members | members |
| `use` | Doors, buttons, levers, beds, boats, trading with villagers | like `build` |
| `containers` | Opening chests, furnaces and the like | like `build` |
| `animals` | Hurting animals and villagers. Anybody may fight monsters | like `build` |
| `pvp` | Players hurt each other. With `deny`, neither of them may stand there | `allow` |
| `damage` | Players get hurt at all. `deny` makes them invulnerable there | `allow` |
| `mob-damage` | Mobs hurt players | `allow` |
| `mob-spawning` | Mobs appear by themselves or out of spawners | `allow` |
| `mob-griefing` | Mobs change blocks. Villagers harvest and sheep graze unless it is `deny` | `deny` |
| `explosions` | Explosions break blocks, and what stands and hangs there | `deny` |
| `fire` | Fire spreads and burns blocks | `deny` |
| `liquids`, `pistons` | Water, lava and pistons. `deny` stops them inside as well | only from inside |
| `entry`, `exit` | Others than members come in or go out. Commands such as `/tp` always take them | `allow` |

- The region `global` is always there and stands for the whole dimension you are in: `/region flag global mob-spawning deny`. It counts where no region says something else, and has no members.
- Where regions overlap, the highest priority that has the flag decides, and `deny` wins among equals. To build there, somebody has to be a member of all regions with the highest priority.
- Crafting tables, ender chests and other things that are for the player alone always work.
- The permission `regions.member.market` makes a whole rank members of `market`: `/perm rank allow builder regions.member.market`.
- Every Instance has regions of its own, which are kept under its name. Regions stay when a World is deleted.
- All commands but `select` and `bypass` work in the console, too: `region define` needs the corners there and means the first overworld.

Not covered: dispensers that stand outside and empty a bucket or throw something over the border, hopper minecarts below a chest, raids, and what falls or grows over the border. Large edits of `worldedit` do not ask `regions`.

| Setting | Default | |
| --- | --- | --- |
| `messages.protected` | `"This place is protected"` | Shown above the hotbar |
| `messages.no_fighting` | `"Nobody can fight here"` | |

| Permission | Who has it | Allows |
| --- | --- | --- |
| `regions.manage` | `admin` | Making, changing and removing regions |
| `regions.bypass` | `admin` | Everything in all regions |
| `regions.info` | everybody | `/region info` and `/region flags`, and the members of one's own regions |
| `regions.member.<region>` | `admin` | Being a member of that region |

For nothing but a spawn, [`spawn-protection`](#spawn-protection) is less to set up. Both can run together.

### worldedit

Edits the world by the million, with the commands people know from WorldEdit and FastAsyncWorldEdit. The server works everything out beside the game, so players do not notice large edits. It needs a server with SDK 1.11.

`//wand` gives the axe that selects, `/we [search]` lists all commands, `/brush` all brushes, and Tab completes blocks, patterns and masks. [Large edits](sdk/edits.md) explains patterns, masks and formulas.

| | Commands |
| --- | --- |
| Selection | `//wand`, `//pos1`, `//pos2`, `//hpos1`, `//hpos2`, `//chunk`, `//sel`, `//expand`, `//contract`, `//shift`, `//outset`, `//inset`, `//trim`, `//size`, `//count`, `//distr` |
| Region | `//set`, `//replace`, `//overlay`, `//lay`, `//walls`, `//faces`, `//center`, `//naturalize`, `//hollow`, `//line`, `//curve`, `//smooth`, `//move`, `//stack`, `//regen`, `//deform`, `//fall`, `//forest`, `//flora`, `//setbiome` |
| Shapes | `//sphere`, `//hsphere`, `//cyl`, `//hcyl`, `//cone`, `//pyramid`, `//hpyramid`, `//generate`, `//generatebiome`, `//feature`, `/forestgen`, `/pumpkins`, `//caves`, `//ores`, `//ore` |
| Clipboard | `//copy`, `//cut`, `//paste`, `//rotate`, `//flip`, `//schem save\|load\|list\|delete`, `/clearclipboard` |
| History | `//undo [times] [player]`, `//redo`, `//clearhistory` |
| Around you | `//fill`, `//fillr`, `//drain`, `/fixwater`, `/fixlava`, `/removeabove`, `/removebelow`, `/removenear`, `/replacenear`, `/snow`, `/thaw`, `/green`, `/ex`, `/butcher`, `/remove`, `//calc`, `/biomelist`, `/biomeinfo` |
| Getting around | `/unstuck`, `/ascend [levels]`, `/descend [levels]`, `/ceil [clearance]`, `/thru`, `/jumpto [x,y,z]`, `/up <blocks>`, and a compass |
| Tools | `/tool <name>`, `/brush <kind>`, `/mask`, `/material`, `/size`, `/range`, `/superpickaxe` |
| Settings | `//gmask`, `//limit`, `//fast`, `/toggleplace`, `/toggleeditwand` |

| Setting | Default | |
| --- | --- | --- |
| `wand` | `"wooden_axe"` | The item that selects. |
| `navigation_wand` | `"compass"` | The item that jumps and goes through walls. |
| `navigation_range` | `50` | How many blocks it jumps. It goes through walls up to 10 less. With `0` it is an ordinary item. |
| `navigation_glass` | `true` | `/up` and `/ceil` put glass below the feet. With `false`, those in creative mode fly instead. |
| `limit` | `50000000` | Blocks one edit may change. |
| `max_radius` | `500` | For commands with a radius. |
| `max_brush_radius` | `50` | For brushes. |
| `range` | `300` | How far tools and `/jumpto` reach. |

A compass is the navigation wand of everybody with the permission for it, without a command before. Left click jumps onto what you look at (`worldedit.navigation.jumpto.tool`), and right click goes through the wall ahead (`worldedit.navigation.thru.tool`), in any game mode. `//wand -n` gives one, `/tool navwand` makes the item in your hand one, and with `/tool none` a compass is an ordinary one until you ask for it again or the plugin starts anew. A compass that another plugin made keeps what it does there.

`/thru` looks for the other side up to 6 blocks ahead. `/up` and `/ceil` fly with `-f`, in creative mode, and stand on glass with `-g`.

Every command has a permission such as `worldedit.region.set`; the rank `admin` has all of them, and `/perm rank allow builder worldedit.*` gives them to another one. `worldedit.limit.unrestricted` lifts the limits. **`worldedit.brush.command` lets somebody run commands with the rights of the server**, so be careful with `*`.

- A block breaks at once only in creative mode. In survival, sneak and right click where the left button would be used. The navigation wand does not need that.
- Edits do not make sand fall or water flow, and do not ask other plugins. Those can keep a player within a mask through [`worldedit-api`](../plugins/worldedit-api/src/lib.rs).
- Clipboards and history are in memory, up to 64 edits for each player and 512 MB for all. They are gone when the Instance falls asleep or the server stops. `//schem save` keeps a clipboard.
- Schematics are in `schematics/` in the folder of the server, which all Instances share. Pictures for `/brush height` and `/brush stencil` are in `heightmaps/`.

## When something goes wrong

Messages of plugins are in the [log](logs.md) with the name of the plugin and the Instance.

| The log says | What to do |
| --- | --- |
| `crashed during ...` | A mistake in the plugin. It starts again by itself. Send the lines below the message to its author. |
| `is off` | It crashed three times within a minute. It stays off in that Instance until `/plugins reload <plugin>`. **What it protected is not protected meanwhile.** |
| `took ... ms` | The game stood still that long because of this plugin. Tell its author. |
| `may not touch money` | Add the plugin to `wallets` of `economy`. |

What plugins keep is in `state/plugins/`. Back it up together with the rest of `state/`.

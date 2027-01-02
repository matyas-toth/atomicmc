# NPCs

An NPC is a player or a mob that stands somewhere, looks at people and does something when they click it: a guide in the lobby, a shop, a gate to another Instance. Everything is done with `/npc`, and if you know Citizens, most of it will look familiar.

NPCs are not entities of the game. Clients get packets for them and nothing else, so they are never ticked, cannot be hurt or pushed, do not count for `@e`, and are not saved with the terrain.

## Make one

Stand where it should be:

```text
/npc create "&6&lGuide"                 a player, with this name above its head
/npc create farmer villager             anything else that lives, or does not
/npc skin Notch
/npc line add "&7Click me"
/npc action add right command world tp farms
```

You are working on the NPC you made last. For another one, stand next to it and type `/npc select`, click it with a stick in your hand, or say its name: `/npc select guide`. All commands below are about this one. `--id guide` at the end of a line means another one just this time.

It has a name for commands (`guide`, made from what you typed, `/npc id <name>` changes it) and one that players see (`/npc rename <text>`). The second can have colors, several lines, and [everything a hologram can](holograms.md#text): `{ONLINE}`, `<rainbow>`, floating items. It stands above the head, however large the NPC is.

```text
/npc rename &6&lGuide\n&7{ONLINE} players
/npc line add <text>       /npc line insert <n> <text>
/npc line set <n> <text>   /npc line remove <n>
/npc rename                no name at all
```

## Skins

| | |
| --- | --- |
| `/npc skin Notch` | What this player wears now. The same command again gets it anew |
| `/npc skin https://example.org/skin.png` | From an image, 64 x 64 pixels as in the launcher. `slim` behind it for slim arms |
| `/npc skin viewer` | Everybody sees their own skin |
| `/npc skin none` | A plain one |

Minecraft only shows skins that Mojang has signed. For names, the server asks Mojang. For images, it sends the address to [mineskin.org](https://mineskin.org), which puts the image on an account of its own for that. So the address has to be one that others can open, and mineskin.org gets to know it.

With [`/skin`](skins.md), players change their own in the same way.

Every skin is asked for once and kept in `state/skins`. After that, NPCs need no internet.

If you make many skins, a key from mineskin.org makes it faster: set the environment variable `ATOMICMC_MINESKIN_KEY`. `ATOMICMC_MINESKIN_URL` is for those who run such a service themselves. It has to know version 2 of the interface, `/v2/generate`.

## What a click does

```text
/npc action add <click> <what> [value]
```

`<click>` is `any`, `left`, `right`, `shift_left` or `shift_right`.

| `<what>` | |
| --- | --- |
| `command world tp farms` | The player runs a command, with their own permissions |
| `console give {NAME} bread 3` | The console runs a command, where the player is. Whoever adds it needs a [permission](#permission) of its own |
| `message &aHi {NAME}` | In the chat |
| `actionbar <text>`, `title <text>` | Above the hotbar, or large. In a title, a <code>&#124;</code> begins the line below |
| `sound entity.villager.yes 1 1.2` | With volume and pitch, if you like |
| `teleport 0.5 64 0.5 90 0 farms` | Place, direction and World. Only the first three are needed |
| `connect survival/main` | To another Service or Instance of the Network |
| `permission shop.use` | If the player does not have it, nothing after it happens |
| `page`, `next_page`, `previous_page` | Turn the pages of a [hologram](holograms.md#pages): `page shop:2`, `next_page shop` |

`{NAME}`, `{UUID}` and `{WORLD}` work in commands, and all [places](holograms.md#places) in texts.

```text
/npc action list                        with numbers
/npc action remove 2
/npc action permission 1 rank.vip       only for those who have it
/npc action delay 3 20                  20 ticks later
/npc set cooldown 5                     seconds before the same player can click again
/npc set order random                   one of them; sequential for one after the other
```

A cooldown can be up to 1,000,000 seconds, so `86400` makes a daily reward. It goes on when the NPC gets another name or place, when the player leaves and when the server restarts, and it ends when you remove the NPC. Whoever lacks the permission for everything that would happen does not have to wait.

## How it looks and stands

| Command | |
| --- | --- |
| `/npc type <type>` | `player`, `villager`, `ender_dragon`, `armor_stand`, … |
| `/npc look [blocks]` | Its head follows the closest player this near, and the body comes along when the neck cannot. 8 blocks unless you change it; without a number it turns this off or on |
| `/npc pose <pose>` | `standing`, `sneaking`, `sitting`, `sleeping`, `swimming`, `gliding` |
| `/npc equip <slot> [item]` | What is in your hand, or `diamond_sword[enchantments={sharpness:5}]` as in `/give`. `none` takes it away |
| `/npc glowing [color]` | Shines through walls |
| `/npc scale <n>`, `/npc baby` | Large and small |
| `/npc data <nbt>` | Everything else mobs can be, as in `/summon`: `{VillagerData:{profession:farmer,type:snow,level:5}}`, `{Color:14}`, `{Size:3}` |
| `/npc here`, `/npc move <x> <y> <z> [yaw pitch]`, `/npc face` | To where you are, to a place (`~` counts from where it is), and looking at you |

`/npc set <setting> <value>` has the rest, and `/npc unset <setting>` puts one back:

| Setting | Usually | |
| --- | --- | --- |
| `look_at` | `closest` | `each`: everybody sees it look at them |
| `invisible` | `false` | Only its name and what it wears |
| `name_height` | `0` | Moves the name up or down |
| `view_distance` | `48` | Blocks. Who is farther away gets nothing |
| `permission` | | Only those who have it see the NPC |
| `cooldown`, `order` | `0`, `all` | See above |
| `clickable` | `false` | Things that are neither players nor mobs can only be clicked if something happens then, or with this, for [plugins](sdk/figures.md) |
| `plugin` | | The plugin that may change it, besides people |
| `shown` | `true` | `false` hides it from everybody |

And `/npc list`, `info`, `tp`, `copy` and `remove`.

## The file

The NPCs of a World are in `npcs.toml` in its folder, such as `worlds/farms/npcs.toml`. You can write it yourself and type `/npc reload` or [`network reload`](reload.md). Commands leave your comments where they are.

```toml
[guide]
at = { x = 0.5, y = 64.0, z = 0.5, yaw = 90.0 }
type = "player"
skin = "Notch"
name = ["&6&lGuide", "&7{ONLINE} players"]
equipment = { mainhand = "compass" }
actions = [
    { click = "right", command = "world tp farms" },
    { click = "left", message = "&aHi {NAME}", permission = "lobby.greet", delay = 10 },
]
```

`dimension = "the_nether"` is for one in the Nether of that World, `the_end` for the End. All settings above have the same names here.

`/world clone` copies the NPCs, `/world reset` leaves them where they are, and `/world delete` takes them along.

## In the console

The same commands without the slash. Say which NPC with `--id`, which World with `--world`, and in a Network which Instance:

```text
npc create guide --world farms --instance survival/main
npc move 0.5 64 0.5 --id guide --instance survival/main
```

## Plugins

Plugins can have NPCs and holograms of their own, and hear of clicks on yours. [How that works](sdk/figures.md) is part of the SDK. An NPC a plugin has saved says so in its file: `plugin = "shop"`. You can change it like any other, take it from the plugin with `/npc set plugin none`, or give yours to one with `/npc set plugin shop`.

## Permission

`atomicmc.npcs.manage` is for everything with `/npc` but one thing. Clicking an NPC needs none.

`atomicmc.actions.console` is for actions with `console`. The console can do everything, also `rank grant`, `op` and [commands of plugins](plugins.md#commands-of-plugins-in-the-console), so whoever has this can make themselves an admin. That is why it only counts if it is granted for the whole Network. Without it, somebody can neither add such an action nor change an NPC that has one, only remove it. Files and the console need no permission. For an NPC that belongs to a [plugin](#plugins), `console` only runs vanilla commands, with the rights of a command block.

An action with `command` runs with the permissions of whoever clicks. If an admin does, it can do what an admin can. So `atomicmc.npcs.manage`, too, is only for people you trust.

## What it costs

Nothing for who is too far away, and next to nothing for the rest: the packets of an NPC are made once and sent when somebody comes near. A head that follows players is one small packet up to ten times a second, and none while nobody moves.

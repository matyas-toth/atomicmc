# Data packs

Data packs with functions run as they do on a vanilla server. Put them into the folder `datapacks`, as a folder or as a `.zip`:

```text
datapacks/
├── arena/
│   ├── pack.mcmeta
│   └── data/
│       ├── arena/function/start.mcfunction
│       ├── arena/tags/function/rounds.json
│       └── minecraft/tags/function/tick.json
└── welcome.zip
```

The folder is next to `server.toml`. In a Network, every Instance has its own, next to its `instance.toml`. Then type `/reload` in that Instance or start the server. Packs that are new are switched on.

**Only functions and their tags are used so far.** The rest of a pack, such as recipes, loot tables, advancements, predicates, item modifiers, enchantments, structures and dimensions, is not read, and the log says which of it there was. A function with a line that needs one of those, for example `execute if predicate`, does not load.

## Commands

| Command | What it does |
| --- | --- |
| `/function <name>` | Run a function, or with `#` all of a tag |
| `/function <name> {n:4}`, `/function <name> with storage arena:round` | Fill in the `$(n)` of its lines that begin with `$` |
| `/schedule function <name> 10s [append\|replace]`, `/schedule clear <name>` | Run it later, also after a restart |
| `/return <number>`, `/return fail`, `/return run <command>` | End a function with a result |
| `/execute if function <name> run …` | Only if the function returns something other than 0 |
| `/datapack list`, `/datapack enable "file/arena"`, `/datapack disable "file/arena"` | Which packs are on, and in which order. Where two have the same function, the later one counts |
| `/reload` | Read all packs again. The functions from before stay until that is done |

`#minecraft:load` runs after the packs were loaded, and `#minecraft:tick` in every tick. `/tick freeze` stops both.

## Texts that fill themselves in

`selector`, `score` and `nbt` in a text stand for something in the game, as in `{"score":{"name":"@p","objective":"kills"}}`. When they are filled in depends on where the text is:

| Text | When |
| --- | --- |
| `/tellraw`, `/title`, names of teams, boss bars and objectives | When the command runs |
| Signs and `text_display` | When `/setblock`, `/summon` or `/data` puts the text there. It does not change after that |
| Names and lore of items | Only by `/item modify` with `set_name` or `set_lore` and `entity:"this"`. In `/give` they stay empty, as in vanilla |
| Written books | When somebody opens the book for the first time or puts it on a lectern, **if you allow it** |

As on Paper, books do not do that on their own, because players in creative mode could make books that slow the server down. To allow it, write this into the `server.toml` or the `instance.toml`, and type `network reload` into the console:

```toml
[gameplay]
resolve_selectors_in_books = true
```

## When something does not work

The log of the Instance names every function that did not load, with the line and the reason. One wrong line is enough for the function not to exist, as in vanilla.

- Functions may only use commands that command blocks may use. Others, such as `/op`, `/stop` and the commands of AtomicMC, keep the function from loading.
- The game rule `maxCommandChainLength` (65,536) ends a function that calls itself forever.
- `/datapack create` does not exist yet, and the `filter` in a `pack.mcmeta` is not applied.
- More than 1,000,000 calls that wait at the same time end the command, where vanilla allows ten million. A line such as `execute as @e as @e as @e run function …` in a function that calls itself gets there.
- Packs from before Minecraft 1.21 have their functions in `functions/`. Rename it to `function/`, and `tags/functions/` to `tags/function/`.
- Files over 16 MiB and links to other folders are left out.
- Plugins cannot be part of a data pack. They have [their own folder](plugins.md).

## From another server

Copy what is in the folder `datapacks` of the old world into this one. [`/world import`](worlds.md#from-a-vanilla-world) does not take it along.

A [Template](instances.md#templates) can have a folder `datapacks` as well. Every Instance made from it gets a copy.

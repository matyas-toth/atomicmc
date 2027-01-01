# Instances that plugins make

Some games need an Instance for each match, or an island for each player. Plugins can make them while the server runs, out of a **Template** that you put into a folder. Your configuration files stay as they are.

This is about what you prepare as the owner of a Network. How a plugin does its part is in the [SDK reference](sdk/reference.md#instances-made-by-plugins). To see all of it at work, play [The Bridge](thebridge.md).

## Templates

A Template is a folder in `templates/` that looks like that of an Instance:

```text
templates/
└── lighthouse/
    ├── instance.toml          # Optional: its settings
    ├── datapacks/             # Optional: functions, see datapacks.md
    └── worlds/
        └── arena/             # A World, just as in an Instance
            ├── world.toml
            ├── overworld.map
            └── npcs.toml     # NPCs and holograms.toml come along as well
```

The easiest way to get one: make the World in any Instance, for example with [`/world schematic`](worlds.md#from-a-schematic), build until it is right, let everybody leave, and copy the folder `worlds/arena` of that Instance into the Template.

`instance.toml` has the same settings as always:

```toml
[gameplay]
max_players = 8
gamemode = "adventure"
always_spawn_on_join = true
spawn = { world = "arena", x = 0.5, y = 80.0, z = 0.5 }

# An arena needs no terrain, weather or mobs of its own.
feature_world_generation = false
feature_weather = false
feature_time_cycle = false
feature_mob_ai = false
```

Good to know:

- Every Instance has a first World called `survival`, which is made new and cannot come from a Template. Put your map into another World, and let `spawn` lead there. With `feature_world_generation = false` the first World costs next to nothing.
- A Template cannot have `plugins`. Enable them in the `service.toml` or `network.toml`; all Instances of the Service have them then.
- Changing a Template changes nothing about Instances that exist already.
- **You can put another `.map` file into a Template whenever you like**, also while the server runs. New Instances have it, and those you reset. All others keep the one they were made with.
- The server copies each version of a `.map` file once, into `state/maps`. All Instances with that version use the same copy and share it in memory, so each further arena needs less than a megabyte with a player in it. A copy goes when nobody needs it any more.

## Where they are

| Folder | What is in it |
| --- | --- |
| `runtime/<service>/<name>/` | Instances that end with the server. When it starts, it deletes them. |
| `state/managed/<service>/<name>/` | Persistent ones. They are there again after a restart, with everything that happened in them. |
| `state/maps/` | The terrain of the Templates, see above. Leave these files alone. |
| `state/removed/instances/` | Persistent ones that a plugin has taken away, in case somebody misses them. Delete them when you like. |

Do not put anything of your own into `runtime/`. Back `state/` up, as always.

They belong to a Service you configured, count for its `routing`, and appear in `/instance`. An Instance that is empty sleeps like any other. The names of your own Instances always win: if there is a persistent one of the same name, it stays closed, and the log says so. The same happens if you remove its Service; nothing is lost, and it is back when the Service is.

When a plugin takes an Instance away, its players go to the entry Service. When it resets one, the new Instance is made first. If that does not work, for example because of a mistake in the Template, the old one stays as it is, with everybody in it.

[`/plugins unload`](plugins.md#a-single-plugin) works in them as well, and counts until the Instance is reset or taken away. `/plugins load` only brings back what was unloaded there: whatever else should run in them has to be loaded for their Service.

## Let a plugin choose the Instance

A Service has a `routing` for players who go to it without naming an Instance. Beside `fixed`, `fewest_players` and `random`, a plugin can decide:

```toml
# services/bedwars/service.toml
routing = "plugin"
handler = "bedwars/arena"
plugins = ["bedwars"]
```

`handler` is the name of the plugin and the name of what it registered, which its documentation tells you. The plugin has to be enabled for this Service or for the whole Network. The server does not start, and `network reload` changes nothing, if there is no such handler.

Such a Service may have no Instances of its own at all. It is also the only one that can: with any other `routing` a Service without Instances is a mistake.

If the plugin finds no place for somebody, or crashes, or takes longer than ten seconds, that player hears that the destination is not available and stays where they are. A Service like this can be the `entry_service`, but then nobody can join the Network while the plugin does not work.

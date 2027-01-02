# AtomicMC documentation

Questions about running a server or writing a plugin? Ask on [Discord](https://dc.atomicmc.org).

## For owners of a server

- [The example Network](example-network.md): a lobby and Survival with compass, shop and scoreboard, in five minutes.
- [Accounts with a password](auth.md): the plugin `auth`, for servers with `online_mode = false`.
- [Keeping bots out](antibot.md): the plugin `antibot`, a check for new players, and what it does during an attack
- [Behind a Velocity proxy](velocity.md): together with Paper servers, or on several machines
- [The Bridge](thebridge.md): a minigame for two that is ready to play, with a lobby, a queue, arenas and levels.
- [Skins of players](skins.md): `/skin`, and skins without online mode
- [Ranks and permissions](permissions.md)
- [Worlds](worlds.md): more than one in an Instance, from terrain, schematics or vanilla worlds. Also the spawn
- [Data packs](datapacks.md): functions, and what of a pack is not used yet
- [NPCs](npcs.md): players and mobs that stand somewhere, with skins, names and things to do
- [Holograms](holograms.md): text, items and pages in the air
- [Switching off what you do not need](features.md): terrain, combat, weather, the sun and the minds of mobs
- [Instances that plugins make](instances.md): Templates for arenas and islands, and Services that a plugin routes
- [Resource packs](resource-packs.md): your own models, pictures and sounds, handed out by the server itself
- [Chat and the list of players](chat-and-tab.md)
- [Running plugins](plugins.md)
- [Changing a server while it runs](reload.md): `network reload`
- [How the Network is doing](stats.md): `network stats` with TPS, MSPT, pings and load
- [How fast players can join](joins.md): limits against a rush of bots, and how to switch them off
- [The log](logs.md): where it is, one for each Instance, and how much of it stays
- [Folders and configuration files](../server_architecture.md#running-phase-1)

## For authors of plugins, people and agents

- [Plugin SDK](sdk/README.md)
- [Tutorial](sdk/tutorial.md)
- [**Reference**: everything in one file](sdk/reference.md)
- [Recipes](sdk/recipes.md)
- [Testing](sdk/testing.md)
- [Changelog of the SDK](sdk/changelog.md)
- [The interface below the SDK](sdk/abi.md)
- [Design notes](sdk/design.md)

## For contributors

- [Architecture of the engine](../ARCHITECTURE.md)
- [Direction of the server runtime](../server_architecture.md)
- [Contributing](../CONTRIBUTING.md)
- [Brand kit](../assets/brand/README.md): logo, banners and icons
- [Parity with vanilla](../tools/dev/README.md)
- [Messages of the server](dev/messages.md): their structure and colors

# Switching off what you do not need

A lobby has no use for mobs, and a building server none for new terrain. Eight switches under `[gameplay]`, in `server.toml` or in the `instance.toml` of an Instance, turn such parts of the game off. **What is off does not run at all**, so it costs nothing. All of them are on unless you say otherwise.

```toml
[gameplay]
feature_world_generation = false
feature_combat = false
feature_weather = false
feature_time_cycle = false
feature_mob_ai = false
feature_advancements = false
feature_player_visibility = false
feature_join_messages = false
```

They count for all [Worlds](worlds.md) of the Instance. [`network reload`](reload.md) takes a change over at once, apart from `feature_world_generation`: that one counts from the next time the Instance wakes up, which is when somebody comes after everybody has left.

## `feature_world_generation`

No terrain is generated.

- **A new Instance** gets an empty first World with a small platform, as with `level_type = "empty"`. If you want another one, set `level_type = "flat"`. The Nether and the End are empty or flat, too.
- **A World that was there already** keeps every chunk somebody has seen or changed. Everything beyond is flat. If the server has lost one of the old chunks from its cache in `state/chunks`, it makes that one chunk again, so that nothing you built ends up in the air. That is the only terrain it still makes.
- **New Worlds** can be `flat`, `empty`, a schematic, a copy or an import. `/world create` and plugins that ask for `normal`, `nether` or `end` hear why that does not work.
- `/locate`, `/place structure`, treasure maps, eyes of ender and `//regen` with another seed find nothing, because they look into terrain that does not exist yet. In the old chunks, structures still have their own mobs and advancements.

If you switch it on again, terrain appears where it was flat. What was built there stays, and may be inside a mountain then.

## `feature_combat`

Nobody can hit anybody or anything, and nothing takes damage: neither players nor mobs, armor stands, boats, paintings or item frames, whether from weapons, falls, fire, hunger, drowning or explosions. Mobs do not look for somebody to attack, and monsters do not burn in the sun.

- **Builders can still take things away.** A player in creative mode breaks armor stands, boats, minecarts, item frames, paintings, leash knots and end crystals with a blow, as always.
- Explosions still break blocks and push. Items on the ground still burn, so lava still gets rid of them.
- The void, `/kill` and plugins that set the health to 0 still kill, as they do in creative mode. Otherwise somebody who falls out of the World would fall forever.
- Plugins do not hear of `PlayerDamage`, because there is none, and of `EntityAttack` only when a builder takes one of those things away. `EntityUse`, the other mouse button, works as always, and [NPCs](npcs.md) hear of both.
- `pvp = false` is the smaller switch: it only keeps players from hurting each other.
- `hunger = false` is the smaller switch for food: the food bar stays full, and everything else still hurts.

## `feature_weather`

The sun always shines: no rain, snow, thunder or lightning, and no water that freezes over in cold biomes. `/weather` says that it is off. If it rains when you switch it off, it stops.

## `feature_time_cycle`

The sun stands still at noon. `/time set midnight` puts it somewhere else, where it stays, also after a restart; each World has a time of its own. Beds do not skip the night. Everything that is not about the sun goes on: crops, furnaces, redstone.

If you switch it on again, time goes on from there. The next time you switch it off, it is noon again.

## `feature_mob_ai`

Mobs stand where they are and do nothing: they do not walk, fall, look around, attack, breed or grow up. None appear by themselves either, neither at night nor with new terrain, in raids or as traders.

- Spawn eggs, `/summon`, spawners, golems and plugins still make some, and those stand still, too.
- Players can still trade with them, dress, dye, name, ride and, with `feature_combat`, kill them.
- Armor stands, boats and minecarts are no mobs in this sense and behave as always. The fight in the End still begins, so that there is a way out, but the dragon stays where it appears.

`spawn_monsters` and `spawn_animals` are the smaller switches: they only keep mobs from appearing.

## `feature_advancements`

Nobody earns advancements, and nobody finds out about recipes by picking something up. So nothing pops up in the corner of the screen when a plugin hands out items.

- What players have already stays, and `/advancement` and `/recipe` still give and take it.
- Crafting works as always, apart from the gamerule `doLimitedCrafting`: with that one, players can only craft what `/recipe` or a knowledge book has taught them.

The gamerule `announceAdvancements` is the smaller switch: it only keeps advancements out of the chat.

## `feature_player_visibility`

Everybody is alone: nobody sees anybody else, neither in the world nor in the list on Tab, and nobody hears who comes and goes. It is for places where people only pass through, such as a [login](auth.md).

- Chat, `/list` and `/msg` work as always. Plugins and command blocks know everybody, too.
- NPCs and holograms are there for everybody.

## `feature_join_messages`

No line in the chat says that somebody joined or left. In a Network where people change Instances all the time, these lines are mostly noise, and a plugin that greets people can say it better. The list on Tab works as always.

## Which ones for what

| Instance | Switch off |
| --- | --- |
| Lobby | everything but `feature_player_visibility` and, if you like the lines, `feature_join_messages` |
| Login | everything |
| Creative building | `feature_combat`, `feature_mob_ai`, and `feature_world_generation` once the land is large enough |
| Arena | everything but `feature_combat`, `feature_player_visibility` and `feature_join_messages` |
| Survival | nothing |

A [Template](instances.md) can have them as well, for all Instances that are made from it. To see what the time of a tick goes into, use the [profiler](plugins.md#profiler).

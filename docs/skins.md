# Skins of players

With `online_mode = true` or behind a [Velocity proxy](velocity.md), players bring their skins with them. With `online_mode = false` nobody does, so the server looks for the account that has the same name and takes its skin. Players can also choose another one:

| | |
| --- | --- |
| `/skin Notch` | What this player wears now, or wore in the last five minutes |
| `/skin url https://example.org/skin.png` | From an image, 64 x 64 pixels as in the launcher. `slim` behind it for slim arms |
| `/skin clear` | Your usual skin again |

Everybody sees the new skin at once, also the player. What somebody chose stays when they join again, in all Instances, until they choose another one.

Somebody can change their skin again after 10 seconds, or after a minute if it was an image. The player needs a moment to appear again, and an open chest closes.

## Who may do that

Everybody, until a rule says otherwise. This takes it from all players:

```text
/perm rank deny default atomicmc.skin.use
```

A rank with `/perm rank allow <rank> atomicmc.skin.use` has it nevertheless.

## Skins without online mode

In `server.toml` or `network.toml`:

```toml
[skins]
on_join = true
```

This is on without the setting, too. With `false`, players who bring no skin have a plain one until they use `/skin`. It changes with [`network reload`](reload.md) for the next time somebody joins.

- The server asks Mojang for the name of everybody who joins without a skin. What it finds counts for an hour.
- It waits for the answer for at most two seconds. If it comes later, the player has the skin the next time.
- If Mojang does not answer or was asked too often, nobody waits for the next minute. Players wear what they wore last time.
- Whoever the plugin [`antibot`](antibot.md) refuses is not asked for.
- This is only about looks. A skin does not show that somebody is who they say they are. The plugin [`auth`](auth.md) does that.

**For tests with many bots**, switch it off.

## Where skins come from

Minecraft only shows skins that Mojang has signed. For images, the server sends the address to [mineskin.org](https://mineskin.org), as for [NPCs](npcs.md#skins). So the address has to be one that others can open. Without a key it makes about 60 skins in an hour for the whole server.

What was found is in `state/skins`, and what players chose in `state/skins/players`, one file for each. To take a skin away from somebody, delete their file. It counts from the next time they join.

# NPCs, holograms and rigs

Every setting of `Npc`, `Hologram` and `Rig`, and how to do the usual things with them. The [reference](reference.md#npcs-and-holograms) shows how to use them. Together they are called figures. *Since 1.4.*

They are the same as those of [`/npc`](../npcs.md) and [`/holo`](../holograms.md): packets, and no entities of the game. They are never ticked, cannot be hurt or pushed, and `@e` does not find them.

## Shown or saved

| | Shown: `npc.show(position)` | Saved: `npcs::save(name, &npc, position)` |
| --- | --- | --- |
| Is there | Until it is removed or the plugin stops | For good, also without the plugin |
| Kept in | Memory | `npcs.toml` and `holograms.toml` of the World |
| Can be changed by | Only this plugin | This plugin, and people with `/npc` and `/holo` |
| Clicks | `.on_click(...)` | The events `NpcClick` and `HologramClick` |
| Values such as `{coins}`, only for some players, moving | Yes | No |
| Good for | Shops, games, quests, damage in numbers, whatever changes | What a plugin sets up once and people arrange afterwards |

If in doubt, show it. A plugin starts with the first player, so what its setup shows is always there when somebody looks.

## NPCs

```rust,handler
let shop = Npc::player()
    .line("&6&lShop")
    .line("&7{ONLINE} players online")
    .skin("Notch")
    .equip(EquipmentSlot::MainHand, Item::new("emerald"))
    .show(Position::new(Dimension::Overworld, 0.5, 64.0, 0.5))?;
shop.on_click(|c| c.player.tell("We open at noon"));
```

`Npc::player()` is a player, and `Npc::new("villager")` any other entity. These functions change one before it is shown. Each has a field with the same name.

| Function | Usually | |
| --- | --- | --- |
| `.line(line)` | | Another [line](#lines) of its name, which is above its head. The field is `name` |
| `.skin(skin)` | | The name of a player, the address of an image, or `viewer`: everybody sees their own. [How skins are found](../npcs.md#skins) |
| `.slim(bool)` | `false` | Whether the image has slim arms |
| `.look(blocks)` | `8.0` | Its head follows players this near. `.look(None)` keeps it still |
| `.look_at(LookAt::Each)` | `Closest` | Everybody sees it look at them |
| `.pose(Pose::Sitting)` | `Standing` | `Sneaking`, `Sitting`, `Sleeping`, `Swimming`, `Gliding` |
| `.glowing(color)` | | Shines through walls, such as in `gold` |
| `.scale(n)` | `1.0` | 0.0625 to 16 |
| `.baby(bool)`, `.invisible(bool)` | `false` | Of what is invisible, only the name and what it wears can be seen |
| `.data(snbt)` | | NBT as in `/summon`: `{VillagerData:{profession:farmer}}` |
| `.equip(slot, item)` | | `MainHand`, `OffHand`, `Head`, `Chest`, `Legs`, `Feet`, `Body` (of horses and wolves) and `Saddle`. The field is `equipment` |
| `.name_height(blocks)` | `0.0` | Moves the name up or down |

`kind` is a field, too. Where it faces is in its position: `yaw` and `pitch`.

## Holograms

```rust,handler
let at = player.info()?.position;
Hologram::new()
    .line("<gradient:#ff5555:#ffff55>&lTop players</gradient>")
    .lines(["&61. &fAlice", "&72. &fBob"])
    .line(Line::icon(&Item::new("diamond_sword")).height(0.8))
    .background("default")
    .show(Position { y: at.y + 3.0, ..at })?;
```

| Function | Usually | |
| --- | --- | --- |
| `.line(line)`, `.lines(lines)` | | More [lines](#lines) below the last one |
| `.page()` | | Begins another page. Lines and actions go to the last one. The field is `pages` |
| `.billboard(Billboard::Fixed)` | `Center` | How it turns to who looks: `Vertical` only sideways, `Horizontal`, `Fixed` not at all. Then it faces where the `yaw` and `pitch` of its position do |
| `.background(color)` | | `default` is the gray of Minecraft, `#rrggbb`, or `#aarrggbb` with its opacity in front |
| `.shadow(bool)` | `true` | Of the letters |
| `.see_through(bool)` | `false` | Through blocks |
| `.alignment(Alignment::Left)` | `Center` | Or `Right` |
| `.scale(n)` | `1.0` | 0.1 to 20 |
| `.opacity(percent)` | `100` | 10 to 100 |
| `.brightness(light)` | `15` | `.brightness(None)` is the light of the place |
| `.line_width(pixels)` | `0` | Wraps longer lines |
| `.origin(Origin::Bottom)` | `Top` | Which end is at the position |
| `.update_interval(ticks)` | `20` | How often places such as `{ONLINE}` are looked at. Your own values need no interval |

`LookAt`, `Alignment`, `Origin`, `ClickOrder`, `ClickAction` and `Page` are in `atomic_sdk`; everything else here is in the prelude.

## Rigs

*Since 1.13.* A `Rig` is a model made of parts that move: a fish that wags its tail, a pet, a windmill. Each part shows an item, a block or a text. With a [resource pack](../resource-packs.md) an item can look like anything.

```rust,handler
let fish = Rig::new()
    .part(RigPart::item("body", Item::new("paper").component("item_model", "\"fish:carp_body\"")))
    .part(RigPart::item("tail", Item::new("paper").component("item_model", "\"fish:carp_tail\"")).parent("body").at([0.0, 0.0, -0.4]))
    .motion("swim", Motion::repeating(20).turn(0, "tail", [0.0, -25.0, 0.0]).turn(10, "tail", [0.0, 25.0, 0.0]).turn(20, "tail", [0.0, -25.0, 0.0]))
    .motion("jump", Motion::once(16).turn(8, "body", [360.0, 0.0, 0.0]))
    .idle("swim")
    .scale(1.5);
let at = player.info()?.position;
let fish = fish.show(Position { y: at.y + 1.0, ..at })?;
// Two blocks east within a second; the client does the way in between.
fish.glide_to(Position { x: at.x + 2.0, y: at.y + 1.0, ..at }, 20)?;
fish.play("jump");
```

Places are in blocks: x to its left, y up, z to where it looks. Turns are in degrees around x, y and z. Where the whole rig looks is the `yaw` and `pitch` of its position.

| Function of `Rig` | Usually | |
| --- | --- | --- |
| `.part(part)` | | Another part. Up to 64 |
| `.motion(name, motion)` | | Something it can do |
| `.idle(name)` | | The motion that goes on while no other one does |
| `.scale(n)` | `1.0` | Of everything |
| `.brightness(light)` | | 0 to 15, whatever light there is |
| `.glowing(color)` | | Shines through walls |
| `.view_distance(blocks)` | `48.0` | Who is farther away gets nothing |
| `.clickable(width, height)` | | Can be clicked, with [`on_click`](#clicks). Without it, clicks go through |

| `RigPart` | |
| --- | --- |
| `RigPart::item(name, item)`, `::block(name, block)`, `::text(name, text)` | What it shows, which is a `RigShows` in its field `shows` |
| `RigPart::nothing(name)` | Shows nothing, but other parts can go along with it |
| `.parent(name)` | Goes along with that part, which has to come first |
| `.at([x, y, z])`, `.turn([x, y, z])`, `.scale(n)` | Where it is, compared to its parent. Together they are its `RigPose`, in the field `pose` |
| `.billboard(Billboard::Center)` | How it turns to who looks. `Fixed` usually, `Center` for text |

| `Motion` | |
| --- | --- |
| `Motion::repeating(ticks)`, `Motion::once(ticks)` | How long it takes. 20 ticks are a second |
| `.turn(tick, part, [x, y, z])`, `.shift(tick, part, [x, y, z])`, `.grow(tick, part, n)` | How a part is at that tick, on top of its usual pose. In between, clients go smoothly from one `Frame` to the next |
| `.frame(tick, part, pose)` | All three at once, as a `RigPose` |

| `Shown<Rig>` | |
| --- | --- |
| `.glide_to(position, ticks)` | Goes there smoothly within 1 to 59 ticks, and turns on the way. Send the next one when it has arrived |
| `.move_to(position)` | Is there at once |
| `.play(motion)`, `.rest()` | Does something, and goes back to the usual motion. One with `once` goes back by itself |

- **A motion that repeats should end as it begins**, with a frame at its last tick like the one at 0. Without it, the part stays where its last frame put it until the next round.
- Before its first frame, a part goes there from wherever it is.
- A turn goes as far as you say, also once around with `360.0`. Clients take the short way between two pictures, so the server puts steps in between from 180 degrees on. A tick has no more than one, so more than half a turn in a single tick cannot be seen.
- When a motion is over, or another one begins, the parts that only it moved go back to their usual pose within a quarter of a second. So nothing stays open or up in the air by itself: use a motion that repeats for that.

Motions cost next to nothing: the packets for each are made once, when the rig is shown, and the same bytes go to everybody. A hundred fish that swim around by `glide_to` every two or three seconds are fewer messages than one player who walks.

### Both

| Function | Usually | |
| --- | --- | --- |
| `.view_distance(blocks)` | `48.0` | Who is farther away gets nothing |
| `.permission(name)` | | Only those who have it see it |
| `.value(name, text)` | | A [value](#values) and what stands there at first. The field is `values` |
| `.action(action)` | | What the [server does](#clicks) on a click. The field is `actions` |
| `.cooldown(seconds)` | `0.0` | Before the same player can click again. For saved ones, this goes on over a restart |
| `.order(ClickOrder::Random)` | `All` | Which actions happen. `Sequential` is one after the other |
| `.clickable(bool)` | `false` | Saved holograms and things such as armor stands can only be clicked with an action, or with this. Players and mobs always can, and `.on_click` does it by itself |

`shown: false` hides a saved one from everybody.

## Lines

A text is read like one of `/holo`: with colors such as `&6` and `&#ff8800`, [places](../holograms.md#places) such as `{NAME}` and `{ONLINE}`, and [effects](../holograms.md#text) such as `<rainbow>`. A mistake is an error that names the line.

| Line | |
| --- | --- |
| `"&6Shop"`, a `String` | With codes, places and effects. `\n` begins another line |
| `Text::new("Shop").gold()` | Colors and styles as everywhere in the SDK. Nothing in the words is read as a code |
| `format!("&6{}", Line::escape(name))` | For what players typed: they could write `<rainbow>`, too |
| `Line::icon(&item)` | An item that floats and turns |
| `Line::head(&item)`, `Line::small_head(&item)` | A block, an item or a head that stands still |
| `Line::player_head("Notch")` | |
| `Line::entity("axolotl")` | A mob |
| `Line::empty()` | Room for a line |

In holograms, `.height(blocks)` says how much room a line takes, and `.offset(x, z)` moves it beside the middle.

## Values

Names in `{ }` with lower case letters are yours. Say which there are with `.value(...)`, and set them whenever something happens:

```rust,setup
let board = Hologram::new()
    .line("&6Kills today: &f{kills}")
    .line("&7Yours: &f{own}")
    .value("kills", "0")
    .value("own", "0");
let board = board.show(Position::new(Dimension::Overworld, 0.5, 67.0, 0.5))?;

let kills = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::<PlayerId, u32>::new()));
app.after::<EntityDeath>(move |e| {
    let Some(killer) = &e.killer else { return };
    let mut kills = kills.borrow_mut();
    let own = kills.entry(killer.id).or_default();
    *own += 1;
    board.set_for(killer, "own", own.to_string());
    board.set("kills", kills.values().sum::<u32>().to_string());
});
```

This is the best way to text that changes. Everybody gets it in the next tick, only if it is different, and only this text is sent. A value can be a `Text` with colors. What was set for a player counts until they leave the Instance; set it again in `PlayerJoin`.

A figure can have 64 names, those with `.value(...)` and those that were only set. One more changes nothing, and there is a warning in the log.

`change` puts something else in its place. If only the words are different, nobody sees a flicker, and values that were set stay.

## Clicks

`.on_click` gets a `FigureClick` with `player`, `click` (`Click::Left`, `Right`, `ShiftLeft`, `ShiftRight`), the `page` of a hologram, and `shown`, the thing itself.

```rust,handler
let at = player.info()?.position;
let help = Hologram::new().line("&bHow to play").line("&7Click for more").page().line("&bGood luck");
help.show(at)?.on_click(|c| c.shown.turn_page(&c.player, c.page % 2 + 1));
```

Actions happen without the plugin, so saved ones need them. They are those of [`/npc action add`](../npcs.md#what-a-click-does):

```rust,handler
let at = player.info()?.position;
let gate = Npc::new("allay")
    .line("&dTo the mine")
    .action(ClickDo::Require("mine.enter".into()))
    .action(ClickDo::Title("&dHave fun".into()))
    .action(ClickDo::Command("world tp mine".into()).on(ClickOn::Right).after(20));
npcs::save("mine-gate", &gate, at)?;
```

| `ClickDo` | |
| --- | --- |
| `Command(line)` | The player runs a command, with their own permissions |
| `Console(line)` | Runs a vanilla command where the player is, with the rights of a command block, like [`server::run_command`](reference.md#13-the-instance-server). So it cannot do `/op`, `/rank` or `/npc`, unlike the `console` of `/npc action add` |
| `Message(text)`, `Actionbar(text)`, `Title(text)`, `Sound(name)` | |
| `Teleport("x y z yaw pitch world")`, `Connect("survival/main")` | |
| `Require(permission)` | Nothing after it happens without this permission |
| `Page(number)`, `NextPage(name)`, `PreviousPage(name)` | Of this hologram if it is empty, or of a saved one by its name |

`.on(ClickOn::Right)` makes it one for this click, `.needs(permission)` passes over those without a permission, and `.after(ticks)` does it later.

For saved ones, the events `NpcClick` and `HologramClick` tell who clicked what, before and after. They also come for those people made, so an owner can place an NPC called `shop` with `/npc create shop`, and your plugin opens the shop:

```rust,setup
app.after::<NpcClick>(|e| {
    if e.name == "shop" {
        e.player.tell("Welcome");
    }
});
```

## Moving

`move_to` takes it anywhere, also to another World. Do it in every tick, and it walks. Clients make the steps smooth, and one step is about a dozen bytes for each entity. 200 of them walking among 15 players take the server about 2 ms per tick.

```rust,handler
let at = player.info()?.position;
let guard = Npc::new("iron_golem").look(None).show(at)?;
spawn(async move {
    for step in 0..100 {
        let angle = f64::from(step) / 100.0 * std::f64::consts::TAU;
        // It looks where it goes.
        let to = Position { x: at.x + angle.cos() * 3.0, z: at.z + angle.sin() * 3.0, yaw: angle.to_degrees() as f32, pitch: 0.0, ..at };
        if guard.move_to(to).is_err() {
            return;
        }
        wait(1).await;
    }
    guard.remove();
});
```

Holograms can glide by themselves. This one rises for a second without anything to do meanwhile:

```rust,setup
app.after::<PlayerDamage>(|e| {
    let Ok(info) = e.player.info() else { return };
    let at = Position { y: info.position.y + 2.0, ..info.position };
    let number = Hologram::new().line(format!("&c-{:.1}", e.amount)).view_distance(16.0);
    if let Ok(number) = number.show(at) {
        let _ = number.glide_to(Position { y: at.y + 1.0, ..at }, 20);
        number.remove_after(20);
    }
});
```

## For some players

```rust,handler
let at = player.info()?.position;
// Only this player sees it, and it is gone when they leave.
let quest = Hologram::new().line("&e!").scale(3.0).show_to(player, at)?;
// Somebody else may see it, too.
if let Some(friend) = server::find_player("Bob") {
    quest.show_to(&friend);
}
quest.hide_from(player);
```

What `show` puts there is for everybody but those it was hidden from. Who leaves the Instance is forgotten.

## What belongs to whom

- What a plugin shows, only it can change. Other plugins do not see it and hear of no clicks.
- A saved one has the name of its plugin in the file: `plugin = "shop"`. `npcs::save` and `npcs::delete` only touch those, and fail with `Forbidden` for others. `npcs::get` and `npcs::list` read all.
- People can give one to a plugin with `/npc set plugin shop` or `/holo set <name> plugin shop`, and take it back with `none`.
- If a plugin is removed, what it saved stays. `/npc remove` takes it away.
- When a World is reset, what is shown there comes back. When it is deleted, everything in it is gone.

## What it costs

Nothing for who is too far away. Showing one costs its plugin and the server a few hundredths of a millisecond, once. Text and animations cost as much as those of [`/holo`](../holograms.md#what-it-costs).

A plugin can show 10,000 at a time in an Instance. Each can have 128 lines on a page, 64 pages and 64 values.

# Recipes

Short answers to common wishes. The examples stand inside `fn setup(app: &mut App) -> Result<()>` of a plugin with `use atomic_sdk::prelude::*;`, and are compiled by the tests of AtomicMC. The [reference](reference.md) explains each function.

## An item that does something

Mark it with data and look for that. Names can be changed on an anvil.

```rust,setup
app.command("wand").permission("magic.wand").run(|cx, ()| {
    cx.player.give(Item::new("stick").name(Text::new("Wand").light_purple()).glint(true).with_data("magic", "wand"))?;
    Ok(())
});
app.before::<ItemUse>(|e| {
    if e.item.data("magic") == Some("wand") {
        e.deny_silently();
        let _ = server::run_command(&format!("execute at {} run summon lightning_bolt ~3 ~ ~", e.player.name));
    }
});
```

`ItemUse` is not asked when the click hits a block that takes it. Hear `BlockUse` as well if the item should also work on blocks.

## A cooldown

```rust,setup
use std::cell::RefCell;
use std::collections::HashMap;

let last: RefCell<HashMap<PlayerId, u64>> = RefCell::default();
app.command("heal").run(move |cx, ()| {
    let now = server::stats().tick;
    let ready = last.borrow().get(&cx.player.id).map_or(0, |t| t + 30 * 20);
    if now < ready {
        return atomic_sdk::fail(format!("Wait {} more seconds", (ready - now).div_ceil(20)));
    }
    last.borrow_mut().insert(cx.player.id, now);
    cx.player.set_health(20.0)
});
```

This forgets everything when the Instance falls asleep. For cooldowns of hours, put `server::now_ms()` into storage.

## A countdown before a teleport

Cancel it when the player moves. The world may change between two `.await`s, so everything is asked again.

```rust,setup
app.command("spawn").run_async(|cx, ()| async move {
    let from = cx.player.info()?.position;
    for left in (1..=3).rev() {
        cx.player.action_bar(format!("Teleport in {left} …"));
        wait(20).await;
        if cx.player.info()?.position.distance(&from) > 0.5 {
            return atomic_sdk::fail("You moved");
        }
    }
    cx.player.teleport(server::spawn_place()?)
});
```

## A command that sends players to the lobby

```rust,setup
app.command("lobby").alias("hub").run_async(|cx, ()| async move {
    if let Err(why) = cx.player.transfer("lobby").await {
        cx.error(why.to_string());
    }
});
```

Installed on the Network, this works everywhere. On an Instance it needs `transfers = ["lobby"]`.

## A message for the whole Network

```rust,setup
app.on_message("news", |_from, text: Text| {
    server::broadcast(text);
    Ok(())
});
app.command("news").permission("news.send").arg(arg::text("text")).run(|_, (text,)| {
    let text = Text::new("News: ").gold().append(Text::new(text).white());
    for i in network::instances()?.into_iter().filter(|i| i.awake) {
        // Nobody waits for the answer.
        network::send::<_, ()>(&format!("{}/{}", i.service, i.instance), "news", &text);
    }
    Ok(())
});
```

## Something for players who are offline

Leave a note in storage, and read it when they come.

```rust,setup
app.command("mail").arg(arg::known_player("to")).arg(arg::text("text")).run(|cx, (to, text)| {
    let (from, key) = (&cx.player.name, format!("mail/{}", to.id));
    storage::transaction(|tx| {
        let mut letters: Vec<String> = tx.get(&key)?.unwrap_or_default();
        letters.push(format!("{from}: {text}"));
        tx.set(&key, &letters)
    })
});
app.after::<PlayerJoin>(|e| {
    let key = format!("mail/{}", e.player.id);
    let letters = storage::transaction(|tx| {
        let letters: Vec<String> = tx.get(&key)?.unwrap_or_default();
        tx.remove(&key);
        Ok(letters)
    });
    for letter in letters.unwrap_or_default() {
        e.player.tell(letter);
    }
});
```

## A leaderboard

Reading many values takes time, so a job does it.

```rust,setup
let top = app.job("top", |count: usize| {
    let mut all: Vec<(String, u64)> = storage::all("score/")?;
    all.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    all.truncate(count);
    Ok(all)
});
app.command("top").run_async(move |cx, ()| {
    let top = top.clone();
    async move {
        for (place, (name, score)) in top.run(10).await?.into_iter().enumerate() {
            cx.reply(format!("{}. {} {score}", place + 1, name.trim_start_matches("score/")));
        }
        Ok(())
    }
});
```

## A menu with several pages

```rust
use atomic_sdk::prelude::*;

fn page(player: &Player, items: std::rc::Rc<Vec<String>>, page: usize) -> Result<()> {
    let mut menu = Menu::new(format!("Page {}", page + 1)).rows(6);
    for (slot, name) in items.iter().skip(page * 45).take(45).enumerate() {
        menu = menu.item(slot as u16, Item::new(name));
    }
    if page > 0 {
        let items = items.clone();
        menu = menu.button(45, Item::new("arrow").name("Back"), move |c| drop(self::page(&c.player, items.clone(), page - 1)));
    }
    if (page + 1) * 45 < items.len() {
        let items = items.clone();
        menu = menu.button(53, Item::new("arrow").name("Next"), move |c| drop(self::page(&c.player, items.clone(), page + 1)));
    }
    menu.show(player).map(|_| ())
}
```

## An NPC that opens something

```rust,setup
let at = Position { yaw: 90.0, ..Position::new(Dimension::Overworld, 0.5, 64.0, 0.5) };
Npc::player().line("&6&lKits").line("&7Click me").skin("Notch").show(at)?.on_click(|c| {
    let menu = Menu::new("Kits").rows(1).button(4, Item::new("bread").name("Food"), |c| {
        let _ = c.player.give(Item::new("bread").count(8));
        c.menu.close();
    });
    if let Err(e) = menu.show(&c.player) {
        c.player.tell(e.message);
    }
});
```

Let owners decide where it stands: read the place from the [configuration](reference.md#3-configuration), or tell them to `/npc create kits` and hear of [`NpcClick`](figures.md#clicks).

## A list of the best players

```rust,setup
let empty = || Hologram::new().line("&6&lMost blocks").background("default");
let board = empty().show(Position::new(Dimension::Overworld, 3.5, 67.0, 0.5))?;
app.every(20 * 10, move || {
    let mut all: Vec<(String, u64)> = storage::all("blocks/").unwrap_or_default();
    all.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let lines = all.iter().take(10).enumerate();
    let lines = lines.map(|(i, (key, n))| format!("&e{}. &f{} &7{n}", i + 1, Line::escape(key.trim_start_matches("blocks/"))));
    let _ = board.change(&empty().lines(lines));
});
```

## Rules for a region

```rust,setup
let arena = Area::new(BlockPos::new(100, 50, 100), BlockPos::new(150, 90, 150));
app.before::<BlockBreak>(move |e| {
    if e.world.is_first() && e.dimension == Dimension::Overworld && arena.contains(e.pos) && !e.player.has("arena.build") {
        e.deny("Not in the arena");
    }
});
app.before::<EntityAttack>(move |e| {
    let at = e.entity.position;
    if e.entity.player.is_some() && !(at.world.is_first() && at.dimension == Dimension::Overworld && arena.contains_position(&at)) {
        e.deny("Fight in the arena");
    }
});
```

Check the cheap things first and ask for permissions last: handlers run for every block that is broken anywhere.

## Something every day

Plugins only run while somebody is there. Look at the clock now and then, and store when it was done last.

```rust,setup
app.every(20 * 60, || {
    let today = server::now_ms() / 86_400_000;
    let first = storage::transaction(|tx| {
        let last: u64 = tx.get("daily")?.unwrap_or(0);
        tx.set("daily", &today)?;
        Ok(last < today)
    });
    if first == Ok(true) {
        server::broadcast("A new day has begun");
    }
});
```

## Different behaviour in the lobby

```rust,setup
let lobby = app.instance().service == "lobby";
app.before::<PlayerDamage>(move |e| {
    if lobby {
        e.deny_silently();
    }
});
```

Or enable the plugin only in the lobby, which is quicker still: elsewhere it does not run at all.

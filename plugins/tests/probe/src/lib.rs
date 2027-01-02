//! Only for the tests of AtomicMC: tries every part of the SDK, and says what came of it. It is no example of style.

use atomic_sdk::prelude::*;
use atomic_sdk::{Before, Commands, fail};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    /// Crash in the setup.
    broken: bool,
    /// Register this command as well.
    extra_command: Option<String>,
    /// Multiply all damage players take.
    damage: Option<f32>,
    /// A block at whose breaking the plugin crashes.
    crash_on: Option<String>,
    /// Show an NPC in the setup, with this scale.
    greeter: Option<f64>,
    /// Nobody dies.
    immortal: bool,
    /// Hear of movement, pistons, liquids and fire, and let none of them get to this x or further.
    border: Option<i32>,
    /// Do nothing but keep teleports from getting to this x or further. `/guard` tells of all of them.
    guard: Option<f64>,
}

pub const ECHO: Export<String, String> = Export::new("probe", "echo");
const LOOP: Export<String, String> = Export::new("other", "echo");

#[derive(Clone)]
struct Warp {
    name: &'static str,
    x: f64,
}

fn debug<T: std::fmt::Debug>(r: Result<T>) -> String {
    match r {
        Ok(v) => format!("ok {v:?}"),
        Err(e) => format!("error {:?}: {}", e.code, e.message),
    }
}

fn hear<E: atomic_sdk::HasAfter + std::fmt::Debug>(app: &mut App, log: &Rc<RefCell<Vec<String>>>) {
    let log = log.clone();
    app.after::<E>(move |e| log.borrow_mut().push(format!("{e:?}")));
}

fn board(text: &str) -> Hologram {
    Hologram::new().line(Text::new(text).gold()).line("{coins} of {NAME}").page().line("Second").value("coins", "none")
}

/// What came with 1.13.
fn kit(p: &mut Commands) {
    let kept = Rc::new(RefCell::new(None::<Shown<Rig>>));
    let k = kept.clone();
    p.command("rig").run(move |cx, ()| {
        let at = Position { yaw: 0.0, pitch: 0.0, ..cx.player.info()?.position };
        let rig = Rig::new()
            .part(RigPart::block("body", "stone"))
            .part(RigPart::text("name", "Nemo").parent("body").at([0.0, 1.0, 0.0]))
            .motion("swim", Motion::repeating(20).turn(0, "body", [0.0, -20.0, 0.0]).turn(10, "body", [0.0, 20.0, 0.0]).turn(20, "body", [0.0, -20.0, 0.0]))
            .motion("jump", Motion::once(10).shift(5, "body", [0.0, 1.0, 0.0]))
            .idle("swim")
            .clickable(1.0, 1.0);
        let shown = rig.show(Position { x: at.x + 1.0, ..at })?;
        shown.on_click(|c| c.player.tell("blub"));
        *k.borrow_mut() = Some(shown);
        cx.reply(debug(Rig::new().part(RigPart::nothing("a").parent("nobody")).show(at)));
        cx.reply("ok rig");
        Ok(())
    });
    let k = kept.clone();
    p.command("glide").arg(arg::decimal("x")).run(move |cx, (x,)| {
        let Some(rig) = *k.borrow() else { return fail("no rig") };
        let at = cx.player.info()?.position;
        rig.play("jump");
        cx.reply(debug(rig.glide_to(Position { x, yaw: 0.0, pitch: 0.0, ..at }, 20)));
        Ok(())
    });
    p.command("unrig").run(move |_, ()| {
        if let Some(rig) = kept.borrow_mut().take() {
            rig.rest();
            rig.remove();
        }
    });
    p.command("bar").arg(arg::decimal("progress").optional()).run(|cx, (progress,)| match progress {
        Some(n) => cx.player.boss_bar("storm", BossBar::new("Storm", n as f32).color(BarColor::Red).notches(10)),
        None => cx.player.clear_boss_bar("storm"),
    });
    p.command("ask").run(|cx, ()| {
        let options = [("red".to_string(), "Red"), ("blue".to_string(), "Blue")];
        Dialog::new("Name your boat")
            .text("Everybody will see it.")
            .input("name", "Name", "", 20)
            .toggle("flag", "With a flag", true)
            .choice("sail", "Sail", options, 1)
            .slider("speed", "Speed", 1.0, 9.0, 1.0, 3.0)
            .button("Done", |a| a.player.tell(format!("{} {} {} {}", a.text("name"), a.is_on("flag"), a.text("sail"), a.number("speed"))))
            .button("Never mind", |a| a.player.tell("never mind"))
            .show(&cx.player)
    });
    p.command("unask").run(|cx, ()| cx.player.close_dialog());
    p.command("files").run(|cx, ()| {
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Fish {
            price: u32,
        }
        cx.reply(debug(files::list("")));
        cx.reply(debug(files::text("hello.txt")));
        cx.reply(debug(files::table::<Fish>("fish/carp.toml")));
        cx.reply(debug(files::table::<Fish>("fish/bad.toml")));
        cx.reply(debug(files::text("../probe.wasm")));
    });
    p.command("elsewhere").arg(arg::text("line")).run(|cx, (line,)| cx.reply(debug(server::run_command_at(&Position::new(Dimension::TheNether, 8.5, 100.0, 8.5), &line))));
    p.command("pack").run(|cx, ()| {
        cx.player.tell(Text::new("\u{e000}").font("probe:icons").no_shadow());
        cx.player.sound("probe:splash");
        cx.reply(format!("pack {}", cx.player.info()?.resource_pack));
        Ok(())
    });
}

/// What the plugin shows and saves.
fn figures(p: &mut Commands) {
    type Kept = Rc<RefCell<Option<(Shown<Npc>, Shown<Hologram>)>>>;
    let kept = Kept::default();
    let with = |kept: &Kept, f: fn(&Player, Shown<Npc>, Shown<Hologram>, &str) -> Result<()>| {
        let kept = kept.clone();
        move |cx: &CommandContext, (more,): (Option<String>,)| {
            let Some((npc, board)) = *kept.borrow() else { return fail("nothing is shown") };
            cx.reply(debug(f(&cx.player, npc, board, more.as_deref().unwrap_or(""))));
            Ok(())
        }
    };
    let with_none = |kept: &Kept, f: fn(&Player, Shown<Npc>, Shown<Hologram>) -> Result<()>| {
        let kept = kept.clone();
        move |cx: &CommandContext, ()| {
            let Some((npc, board)) = *kept.borrow() else { return fail("nothing is shown") };
            cx.reply(debug(f(&cx.player, npc, board)));
            Ok(())
        }
    };
    let all = kept.clone();
    p.command("figures").run(move |cx, ()| {
        let at = cx.player.info()?.position;
        let near = |x: f64| Position { x: at.x + x, yaw: 0.0, pitch: 0.0, ..at };
        let cow = Npc::new("cow").line("Moo {n}").value("n", "0").cooldown(0.5).show(near(2.0))?;
        let cow = cow.on_click(|c| {
            c.shown.set("n", "1");
            c.player.tell(format!("cow {:?} {}", c.click, c.page));
        });
        let board = board("Board").show(near(-2.0))?.on_click(|c| {
            c.shown.turn_page(&c.player, c.page % 2 + 1);
            c.player.tell(format!("board {}", c.page));
        });
        *all.borrow_mut() = Some((cow, board));
        Ok(())
    });
    p.command("coins").arg(arg::text("n").optional()).run(with(&kept, |who, _, board, n| {
        if n.is_empty() { board.set("coins", "some") } else { board.set_for(who, "coins", Text::new(n).red()) }
        Ok(())
    }));
    p.command("change").arg(arg::text("text").optional()).run(with(&kept, |_, _, holo, text| holo.change(&board(text))));
    p.command("become").arg(arg::text("kind").optional()).run(with(&kept, |_, cow, _, kind| cow.change(&Npc::new(kind).line("Now {n}"))));
    p.command("walk").arg(arg::text("dx").optional()).run(with(&kept, |who, cow, board, dx| {
        let (at, dx) = (who.info()?.position, dx.parse::<f64>()?);
        cow.move_to(Position { x: at.x + dx, yaw: 90.0, ..at })?;
        board.glide_to(Position { x: at.x - dx, ..at }, 20)
    }));
    p.command("away").arg(arg::text("world").optional()).run(with(&kept, |who, cow, board, world| {
        let at = who.info()?.position.in_world(World::named(world)?);
        cow.move_to(at)?;
        board.move_to(at)
    }));
    p.command("unsee").arg(arg::text("who").optional()).run(with(&kept, |_, cow, board, who| {
        let Some(who) = server::find_player(who) else { return fail("nobody") };
        cow.hide_from(&who);
        board.hide_from(&who);
        board.show_to(&who);
        Ok(())
    }));
    p.command("over").arg(arg::text("ticks").optional()).run(with(&kept, |_, cow, board, ticks| {
        cow.remove();
        board.remove_after(ticks.parse()?);
        Ok(())
    }));
    p.command("rise").run(|cx, ()| {
        let at = cx.player.info()?.position;
        let number = Hologram::new().line("Rises").show(at)?;
        number.glide_to(Position { y: at.y + 2.0, ..at }, 40)?;
        cx.reply(debug(number.glide_to(at, 60)));
        Ok(())
    });
    p.command("private").run(|cx, ()| {
        let at = cx.player.info()?.position;
        Hologram::new().line("Only {NAME}").show_to(&cx.player, at)?;
        cx.reply(debug(Hologram::new().line("{NOPE}").show(at)));
        cx.reply(debug(Npc::new("nobody").show(at)));
        Ok(())
    });
    p.command("flood").run(with_none(&kept, |who, _, board| {
        for n in 0..70 {
            board.set_for(who, &format!("n{n}"), "x");
        }
        board.set("another", "x");
        Ok(())
    }));
    let own = Rc::new(RefCell::new(None::<Shown<Hologram>>));
    p.command("own").arg(arg::text("dx").optional()).run(move |cx, (dx,): (Option<String>,)| {
        let at = cx.player.info()?.position;
        match (dx, *own.borrow()) {
            (Some(dx), Some(shown)) => shown.move_to(Position { x: at.x + dx.parse::<f64>()?, ..at })?,
            _ => {}
        }
        if own.borrow().is_none() {
            let shown = Hologram::new().line("Up").line("{own}").line("Down").show(at)?;
            shown.set_for(&cx.player, "own", "mine");
            *own.borrow_mut() = Some(shown);
        }
        cx.reply("ok");
        Ok(())
    });
    p.command("runs").arg(arg::text("line")).run(|cx, (line,)| {
        let at = cx.player.info()?.position;
        let npc = |name: &str| Npc::new("pig").line(name).action(ClickDo::Console(line.clone()));
        npc("Shown").show(at)?;
        cx.reply(debug(npcs::save("runs", &npc("Kept"), at)));
        Ok(())
    });
    p.command("save").arg(arg::word("name")).run(|cx, (name,)| {
        let at = cx.player.info()?.position;
        let npc = Npc::new("villager").line("&6Saved").action(ClickDo::Message("bought".into()).on(ClickOn::Right));
        cx.reply(debug(npcs::save(&name, &npc, at)));
        cx.reply(debug(holograms::save(&name, &Hologram::new().line("Sign").clickable(true), at)));
        Ok(())
    });
    p.command("saved").arg(arg::word("world").optional()).run(|cx, (world,)| {
        let world = World::named(world.as_deref().unwrap_or("survival"))?;
        for one in npcs::list(world)? {
            let npc = npcs::get(world, &one.name)?;
            cx.reply(format!("{} {:?} {} {:?}", one.name, one.plugin, npc.kind, npc.name.first().map(|l| &l.text)));
        }
        cx.reply(format!("{} holograms", holograms::list(world)?.len()));
        Ok(())
    });
    p.command("unsave").arg(arg::word("name")).run(|cx, (name,)| {
        cx.reply(debug(npcs::delete(World::FIRST, &name)));
        cx.reply(debug(holograms::delete(World::FIRST, &name)));
    });
}

fn guard(app: &mut App, limit: f64) -> Result<()> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let said = log.clone();
    app.before::<PlayerTeleport>(move |e| {
        let refused = debug(server::run_command("time set noon"));
        said.borrow_mut().push(format!("before {:?} {} to {}, {refused}", e.cause, e.from.x, e.to.x));
        if e.to.x >= limit {
            e.deny("No way in");
        }
    });
    let said = log.clone();
    app.after::<PlayerTeleport>(move |e| said.borrow_mut().push(format!("after {:?} {} to {}", e.cause, e.from.x, e.to.x)));
    app.command("guard").run(move |cx, ()| {
        log.borrow_mut().drain(..).for_each(|line| cx.reply(line));
    });
    Ok(())
}

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    if config.broken {
        panic!("broken on purpose");
    }
    if let Some(limit) = config.guard {
        return guard(app, limit);
    }
    app.permission("probe.secret", "For the tests", Access::Granted);
    let here = app.instance().address();
    let log = Rc::new(RefCell::new(Vec::new()));
    hear::<BlockBreak>(app, &log);
    hear::<BlockPlace>(app, &log);
    hear::<BlockUse>(app, &log);
    hear::<ItemUse>(app, &log);
    hear::<ItemConsume>(app, &log);
    hear::<ItemShoot>(app, &log);
    hear::<ItemDrop>(app, &log);
    hear::<PlayerDamage>(app, &log);
    hear::<Chat>(app, &log);
    hear::<EntityDeath>(app, &log);
    hear::<PlayerDeath>(app, &log);
    hear::<PlayerRespawn>(app, &log);
    hear::<PlayerJoin>(app, &log);
    hear::<PlayerLeave>(app, &log);

    app.before::<Chat>(|e| {
        if e.message == "secret" {
            e.deny("Do not say that");
        } else if e.message.contains("duck") {
            e.message = e.message.replace("duck", "****");
        } else if let Some(own) = e.message.strip_prefix("own ").map(String::from) {
            e.hidden = true;
            server::broadcast(format!("* {own} *"));
        } else if e.message == "odd" {
            // Everything the game cannot read. One of these is enough to end the connection of whoever gets it.
            let odd = || Text::new("odd").append(Text::default()).append(Text::new(" text").color("bogus").on_hover(Text::default()));
            let odd = || odd().append(Text::new(" with links").on_click_open("example.com/a b")).append(Text::new("").on_click_run("/say \u{a7}a"));
            server::broadcast(odd());
            e.player.title(odd(), odd());
            e.player.action_bar(odd());
            e.player.sidebar(odd(), [odd(), Text::default()]);
        }
    });
    app.before::<PlayerCommand>(|e| {
        if e.line.starts_with("me ") {
            e.deny("No /me here");
        }
    });
    app.before::<BlockPlace>(|e| {
        if e.block.is("tnt") || e.block.is("lava") {
            e.deny(format!("No {} here", e.block.name()));
        }
    });
    app.before::<EntityAttack>(|e: &mut Before<EntityAttack>| {
        if e.entity.is("cow") || e.entity.is("chest_minecart") {
            e.deny(format!("Leave the {} alone", e.entity.kind.trim_start_matches("minecraft:")));
        }
    });
    app.before::<ItemConsume>(|e| {
        if e.item.is("bread") {
            e.deny("Not the bread");
        } else if e.item.is("cookie") {
            let _ = e.player.set_inventory(vec![Some(Item::new("diamond"))]);
        }
    });
    app.before::<ItemShoot>(|e| {
        if e.power < 0.5 {
            e.deny("Draw it further");
        }
    });
    if config.immortal {
        app.before::<PlayerDeath>(|e| {
            e.deny(format!("saved from {}", e.cause));
            let _ = storage::set("refused", &debug(e.player.restore()));
        });
    }
    app.before::<EntityUse>(|e| {
        if e.entity.is("minecraft:villager") {
            e.deny("Closed today");
        }
    });
    if let Some(block) = config.crash_on {
        app.before::<BlockBreak>(move |e| assert!(!e.block.is(&block), "crash on purpose at {}", e.pos));
    }
    let tried = Rc::new(RefCell::new(String::new()));
    if let Some(factor) = config.damage {
        let tried = tried.clone();
        app.before::<PlayerDamage>(move |e| {
            // Changing the game in the middle of a fight has to be refused.
            *tried.borrow_mut() = debug(server::run_command("kill @e[type=!player]"));
            if factor == 0.0 {
                e.deny_silently();
            } else {
                e.amount *= factor;
            }
        });
    }

    if let Some(border) = config.border {
        hear::<PlayerMove>(app, &log);
        app.before::<PlayerMove>(move |e| {
            if e.to.x >= border {
                e.deny("No way through");
            }
        });
        let said = log.clone();
        app.before::<PistonMove>(move |e| {
            said.borrow_mut().push(format!("{:?}", **e));
            if e.blocks.iter().chain(&e.to).chain(&e.breaks).any(|p| p.x >= border) {
                e.deny_silently();
            }
        });
        let said = log.clone();
        app.before::<LiquidFlow>(move |e| {
            said.borrow_mut().push(format!("{:?}", **e));
            if e.to.x >= border {
                e.deny_silently();
            }
        });
        let said = log.clone();
        app.before::<BlockFire>(move |e| {
            said.borrow_mut().push(format!("{:?} {}", **e, debug(server::run_command("time set noon"))));
            if e.pos.x >= border {
                e.deny("No fire here");
            }
        });
    }

    if let Some(scale) = config.greeter {
        let at = Position::new(Dimension::Overworld, 2.5, -60.0, 0.5);
        Npc::player().line("Greeter").scale(scale).show(at)?.on_click(|c| c.player.tell(format!("greeted {:?}", c.click)));
    }
    app.before::<NpcClick>(|e| {
        if e.name == "closed" {
            e.deny("Closed");
        }
    });
    hear::<NpcClick>(app, &log);
    hear::<HologramClick>(app, &log);
    hear::<PlayerInput>(app, &log);
    app.before::<HandSwap>(|e| {
        if e.player.has("probe.keys") {
            e.deny_silently();
            e.player.tell("pressed F");
        }
    });

    let ticks = Rc::new(Cell::new(0));
    let count = ticks.clone();
    app.every(10, move || count.set(count.get() + 1));

    app.export(&ECHO, |caller, text| Ok(format!("{text} for {} at {:?} in {}", caller.plugin, caller.scope, caller.instance)));
    let slow = app.job("slow", |(ms, text): (u64, String)| {
        server::sleep_ms(ms);
        let shot = server::snapshot()?;
        let world = debug(Dimension::Overworld.block(BlockPos::default()));
        let echo = debug(ECHO.call(&text));
        Ok(format!("{} players in {}; {world}; {echo}", shot.players.len(), shot.instance.address()))
    });
    let fails = app.job("fails", |()| -> Result<()> { fail("the job failed on purpose") });
    let place = here.clone();
    app.on_message("greet", move |from, text: String| {
        server::broadcast(format!("{from} says {text}"));
        Ok(format!("{} heard {text}", place))
    });
    app.on_stop(|| {
        let _ = storage::set("stopped", &true);
    });
    // Two in each pit, and another pit when all are full. Nobody comes in while the storage says so.
    app.router("pit", |ask| {
        let who: Vec<&str> = ask.players.iter().map(|p| p.name.as_str()).collect();
        storage::set("asked", &format!("{} from {:?}", who.join(" "), ask.from))?;
        if storage::get("closed")?.unwrap_or(false) {
            return Ok(None);
        }
        let fits = |i: &atomic_sdk::InstanceInfo| i.service == ask.service && i.players as usize + who.len() <= 2;
        let pit = match network::instances()?.into_iter().find(fits) {
            Some(pit) => pit,
            None => instances::create_now(NewInstance::new(&ask.service, "pit"))?,
        };
        Ok(Some(pit.instance))
    });
    let brief = app.job("brief", |service: String| {
        let made = instances::create_now(NewInstance::new(service, "pit").named("brief"))?;
        let again = instances::reset_now(&made.address())?;
        instances::retire_now(&again.address())?;
        let late = instances::create(NewInstance::new("arena", "pit"));
        drop(late);
        Ok(format!("{} {:?}", made.address(), again.template))
    });

    if let Some(name) = &config.extra_command {
        app.command(name).run(|cx, ()| cx.reply("extra"));
    }
    app.command("warp")
        .arg(arg::choice_by(
            "warp",
            |sender| {
                let mut all = vec![Warp { name: "mine", x: 5.5 }, Warp { name: "farm", x: -5.5 }];
                all.extend(sender.has("probe.secret").then_some(Warp { name: "vault", x: 9.5 }));
                Ok(all)
            },
            |w: &Warp| w.name.into(),
        ))
        .run(|cx, (warp,)| {
            let at = cx.player.info()?.position;
            cx.player.teleport(Position { x: warp.x, ..at })
        });

    app.command("probe").alias("pb").about("Try something").group(|p| {
        let said = log.clone();
        p.command("log").run(move |cx, ()| {
            for line in said.borrow_mut().drain(..) {
                cx.reply(line);
            }
        });
        // Through `worldedit`, for the player, and without it, for the plugin.
        p.command("meadow").run(|cx, ()| {
            let Some(s) = worldedit_api::SELECTION.call(&cx.player.id)? else { return fail("nothing selected") };
            cx.reply(format!("selected {:?} to {:?}", s.from, s.to));
            let set = atomic_sdk::edit::Action::set("grass_block");
            worldedit_api::EDIT.call(&worldedit_api::Do::new(&cx.player, s.region, set))
        });
        p.command("fence").arg(arg::text("mask").optional()).run(|cx, (mask,)| {
            worldedit_api::FENCE.call(&worldedit_api::Fence { player: cx.player.id, mask })?;
            cx.reply(format!("undo {}", worldedit_api::SESSION.call(&cx.player.id)?.undo));
            Ok(())
        });
        p.command("edit").run_async(|cx, ()| async move {
            use atomic_sdk::edit::{Action, Region, Session, check_mask, check_pattern};
            let (mine, space) = (Session::new("mine"), Space::default());
            let p = BlockPos::new;
            let region = Region::cuboid(p(0, 100, 0), p(49, 119, 49));
            let set = mine.edit(space, Action::set("dirt")).region(region.clone()).await?;
            let some = mine.edit(space, Action::set("30%stone")).region(region.clone()).mask("%50").seed(3).await?;
            let count = |mask: &str| mine.edit(space, Action::Count { mask: mask.into() }).region(region.clone());
            let stone = count("stone").await?.changed;
            let limit = mine.edit(space, Action::set("sand")).region(region.clone()).limit(10).await;
            let forgotten = mine.edit(space, Action::set("sand")).region(Region::sphere(p(20, 110, 20), 3.0)).forget().await?;
            let undo = mine.undo(1).await?;
            cx.reply(format!("edits {} {} {} {} {}", set.changed, some.changed == stone, limit.is_err(), forgotten.changed, undo.edits));
            cx.reply(format!("left {:?} {} {}", mine.state()?, check_pattern("stoone").is_err(), check_mask("##logs").is_ok()));
            Ok(())
        });
        p.command("who").console().arg(arg::network_player("player").optional()).run_async(|cx, (player,)| async move {
            let who = player.as_ref().unwrap_or(&cx.player);
            cx.reply(format!("{} {} {}", who.name, who.is_console(), who.has("probe.secret")));
            cx.reply(debug(who.info().map(|i| i.name)));
            cx.reply(Text::translate("death.attack.generic", ["Somebody".into()]));
            wait(3).await;
            cx.reply("and later");
            fail("it failed later")
        });
        p.command("ticks").run(move |cx, ()| cx.reply(format!("ticks {}", ticks.get())));
        p.command("tried").run(move |cx, ()| cx.reply(tried.borrow().clone()));
        p.command("secret").permission("probe.secret").run(|cx, ()| cx.reply("you found it"));
        p.command("reach").run(|cx, ()| {
            let names = |r: Result<Vec<atomic_sdk::InstanceInfo>>| {
                debug(r.map(|l| l.into_iter().map(|i| format!("{}/{}:{}", i.service, i.instance, i.players)).collect::<Vec<_>>()))
            };
            cx.reply(format!("instances {}", names(network::instances())));
            let players = network::players().map(|l| l.into_iter().map(|p| format!("{}@{}", p.player.name, p.instance)).collect::<Vec<_>>());
            cx.reply(format!("players {}", debug(players)));
        });
        p.command("send").arg(arg::word("instance")).arg(arg::text("text")).run_async(|cx, (to, text)| async move {
            let answer: Result<String> = network::send(&to, "greet", &text).await;
            cx.reply(format!("answer {}", debug(answer)));
        });
        p.command("go").arg(arg::word("to")).run_async(|cx, (to,)| async move {
            let result = cx.player.transfer(&to).await;
            storage::set("went", &format!("{result:?}"))?;
            cx.reply(format!("transfer {result:?}"));
            Ok(())
        });
        p.command("new").arg(arg::word("service")).arg(arg::word("template")).arg(arg::word("name").optional()).run_async(
            |cx, (service, template, name)| async move {
                let new = NewInstance::new(service, template);
                let made = instances::create(match name {
                    Some(name) => new.named(name).persistent(),
                    None => new,
                });
                cx.reply(format!("new {}", debug(made.await)));
            },
        );
        p.command("anew").arg(arg::word("instance")).run_async(|cx, (instance,)| async move {
            cx.reply(format!("anew {}", debug(instances::reset(&instance).await)));
        });
        p.command("retire").arg(arg::word("instance")).run_async(|cx, (instance,)| async move {
            cx.reply(format!("retired {}", debug(instances::retire(&instance).await)));
        });
        p.command("brief").arg(arg::word("service")).run_async(move |cx, (service,)| {
            let brief = brief.clone();
            async move { cx.reply(format!("brief {}", debug(brief.run(service).await))) }
        });
        p.command("asked").run(|cx, ()| cx.reply(debug(storage::get::<String>("asked"))));
        p.command("close").arg(arg::boolean("closed")).run(|_, (closed,)| storage::set("closed", &closed));
        p.command("to").arg(arg::network_player("who")).run_async(|cx, (who,)| async move {
            let result = cx.player.teleport_to(&who).await;
            storage::set("went", &format!("{result:?}"))?;
            cx.reply(format!("to {result:?}"));
            Ok(())
        });
        p.command("place").arg(arg::word("to")).arg(arg::block_pos("pos")).arg(arg::word("world").optional()).run_async(
            |cx, (to, pos, world)| async move {
                let at = Position::new(Dimension::Overworld, f64::from(pos.x) + 0.5, f64::from(pos.y), f64::from(pos.z) + 0.5);
                let at = at.in_world(World::named(world.as_deref().unwrap_or("survival"))?);
                let result = cx.player.transfer_to(&to, at).await;
                cx.reply(format!("place {result:?}"));
                Ok(())
            },
        );
        p.command("all").arg(arg::word("to")).run_async(|_, (to,)| async move {
            let all = server::players();
            let results = network::transfer_all(&all, &to).await?;
            let name = |id| all.iter().find(|p| p.id == id).map_or("?", |p| p.name.as_str());
            let mut said: Vec<String> = results.iter().map(|a| format!("{} {:?}", name(a.player), a.result.as_ref().map(|m| &m.to))).collect();
            said.sort();
            storage::set("went", &said.join(", "))
        });
        p.command("twice").arg(arg::word("a")).arg(arg::word("b")).run_async(|cx, (a, b)| async move {
            let _first = cx.player.transfer(&a);
            let second = cx.player.transfer(&b).await;
            storage::set("went", &format!("{second:?}"))
        });
        p.command("went").run(|cx, ()| {
            cx.reply(debug(storage::get::<String>("went")));
        });
        p.command("stopped").run(|cx, ()| cx.reply(debug(storage::get::<bool>("stopped"))));
        p.command("job").arg(arg::integer("ms").min(0)).run_async(move |cx, (ms,)| {
            let slow = slow.clone();
            async move {
                let result = slow.run((ms as u64, "hi".into())).await;
                cx.reply(format!("job {}", debug(result)));
            }
        });
        p.command("badjob").run_async(move |cx, ()| {
            let fails = fails.clone();
            async move { cx.reply(format!("job {}", debug(fails.run(()).await))) }
        });
        p.command("wait").arg(arg::integer("ticks").min(1).max(1000)).run_async(|cx, (ticks,)| async move {
            let before = server::stats().tick;
            wait(ticks as u32).await;
            cx.reply(format!("waited {}", server::stats().tick - before));
        });
        p.command("count").run(|cx, ()| {
            let n = storage::transaction(|tx| {
                let n: u64 = tx.get("count")?.unwrap_or(0) + 1;
                tx.set("count", &n)?;
                Ok(n)
            })?;
            cx.reply(format!("count {n}"));
            Ok(())
        });
        p.command("keys").run(|cx, ()| {
            for (key, value) in [("a/1", 1), ("a/2", 2), ("b/1", 3)] {
                storage::set(key, &value)?;
            }
            storage::remove("a/2")?;
            storage::set("a/3", &4)?;
            cx.reply(format!("{:?} {:?}", storage::keys("a/")?, storage::all::<i32>("a/")?));
            Ok(())
        });
        p.command("echo").arg(arg::text("text")).run(|cx, (text,)| cx.reply(debug(ECHO.call(&text))));
        p.command("nobody").run(|cx, ()| {
            cx.reply(debug(LOOP.call(&"x".into())));
            cx.reply(debug(Export::<(), ()>::new("probe", "nothing").call(&())));
        });
        p.command("crash").run(|_, ()| -> () { panic!("crash on purpose") });
        p.command("spin").run(|_, ()| -> () {
            loop {
                std::hint::black_box(0);
            }
        });
        p.command("fail").run(|_, ()| -> Result<()> { fail("this failed on purpose") });
        p.command("args")
            .arg(arg::integer("n").min(1).max(5))
            .arg(arg::choice("mode", ["easy", "hard"]))
            .arg(arg::duration("time"))
            .arg(arg::block("block"))
            .arg(arg::item("item"))
            .arg(arg::player("who").optional())
            .arg(arg::decimal("x").optional())
            .run(|cx, (n, mode, time, block, item, who, x)| {
                cx.reply(format!("{n} {mode} {time:?} {block} {item} {:?} {x:?}", who.map(|w| w.name)));
            });
        p.command("at").arg(arg::block_pos("pos")).arg(arg::dimension("dimension").optional()).run(|cx, (pos, d)| {
            cx.reply(format!("{pos} {d:?} {}", debug(d.unwrap_or_default().block(pos))));
        });
        p.command("worlds").run(|cx, ()| {
            let one = |w: WorldInfo| format!("{} {} {} {}", w.world, w.kind, w.spawn.block(), w.players);
            cx.reply(worlds::list().into_iter().map(one).collect::<Vec<_>>().join("; "));
        });
        p.command("make").arg(arg::word("name")).arg(arg::word("from")).run(|cx, (name, from)| {
            let world = World::named(&name)?;
            let from = match worlds::get(&from) {
                Ok(other) => WorldSource::copy_of(other.world),
                Err(_) if from.ends_with(".schem") => WorldSource::schematic(from),
                Err(_) => WorldSource::Terrain { kind: from, seed: Some(5) },
            };
            let player = cx.player.clone();
            spawn(async move {
                match worlds::create(world, from).await {
                    Ok(made) => player.teleport(made.spawn).unwrap(),
                    Err(e) => player.tell(debug(Err::<(), _>(e))),
                }
            });
            Ok(())
        });
        p.command("mark").run(|cx, ()| {
            let at = cx.player.info()?.position;
            let below = at.block().offset(0, -1, 0);
            at.space().set_block(below, "gold_block")?;
            let same = Dimension::Overworld.block(below)?.is("gold_block");
            cx.reply(format!("{} {:?} {same}", at.world, at.dimension));
            Ok(())
        });
        p.command("reset").arg(arg::word("name")).run(|cx, (name,)| cx.reply(debug(World::named(&name).and_then(worlds::reset))));
        p.command("unmake").arg(arg::word("name")).run(|cx, (name,)| cx.reply(debug(World::named(&name).and_then(worlds::delete))));
        p.command("build").run(|cx, ()| {
            let at = cx.player.info()?.position.block().offset(2, 0, 2);
            let area = Area::new(at, at.offset(2, 1, 2));
            let filled = Dimension::Overworld.fill(area, "stone")?;
            let changed = Dimension::Overworld.set_block(at, "oak_log[axis=x]")?;
            let read = Dimension::Overworld.read(area)?;
            cx.reply(format!("{filled} {changed} {:?} {}", read.palette, read.get(at.offset(1, 1, 1)).is_some_and(|b| b.is("stone"))));
            let far = Area::new(at, at.offset(100, 100, 100));
            cx.reply(debug(Dimension::Overworld.fill(far, "stone")));
            cx.reply(debug(Dimension::Overworld.set_block(at, "stoone")));
            Ok(())
        });
        p.command("items").run(|cx, ()| {
            let sword = Item::new("diamond_sword").name(Text::new("Biter").red()).component("enchantments", "{sharpness:5}").with_data("owner", &cx.player.name);
            let left = cx.player.give(sword)?;
            let pearls = cx.player.give(Item::new("ender_pearl").count(20))?;
            let held = cx.player.inventory()?.into_iter().flatten().find(|i| i.is("diamond_sword"));
            let owner = held.as_ref().and_then(|i| i.data("owner")).unwrap_or("nobody").to_string();
            let wrong = cx.player.take(Item::new("diamond_sword").with_data("owner", "Somebody"))?;
            let many = cx.player.take(Item::new("ender_pearl").count(21))?;
            let some = cx.player.take(Item::new("ender_pearl").count(17))?;
            let fits = cx.player.fits(&Item::new("dirt").count(9999))?;
            cx.reply(format!("{left} {pearls} {owner} {wrong} {many} {some} {fits}"));
            cx.reply(debug(cx.player.give(Item::new("nonsense"))));
            cx.reply(debug(cx.player.give(Item::new("stone").component("lore", "{{"))));
            Ok(())
        });
        p.command("show").run(|cx, ()| {
            cx.player.action_bar(Text::new("above").gold());
            cx.player.title("Big", Text::new("small").italic(true));
            cx.player.sound("entity.pig.ambient");
            cx.player.sidebar("Side", ["one", "two", "three"]);
            cx.player.sidebar("Side", ["one", "2"]);
        });
        p.command("kit").run(|cx, ()| {
            let kit = [Some(Item::new("stone_sword")), None, Some(Item::new("dirt").count(64))];
            cx.player.set_inventory(kit.into())?;
            cx.player.set_experience(7, 0.5)?;
            cx.player.set_cooldown("bow", 40)?;
            cx.player.title_for("Quick", "", [0, 10, 0]);
            cx.player.sound_at("entity.pig.ambient", 0.5, 2.0);
            cx.reply(debug(cx.player.set_inventory(vec![Some(Item::new("dirt").count(65))])));
            cx.reply(debug(cx.player.set_inventory(vec![None; 42])));
            cx.reply(debug(cx.player.set_cooldown("nonsense", 1)));
            Ok(())
        });
        p.command("woke").run(|cx, ()| cx.reply(debug(memory::get::<u32>("woke"))));
        p.command("restore").run(|cx, ()| cx.reply(debug(cx.player.restore())));
        p.command("refused").run(|cx, ()| cx.reply(debug(storage::get::<String>("refused"))));
        let zones = Rc::new(RefCell::new(Vec::<Zone>::new()));
        let all = zones.clone();
        p.command("zone").run(move |cx, ()| {
            // One block high, in the way of who falls beside the spawn.
            let area = Area::new(BlockPos::new(4, -57, -1), BlockPos::new(3, -57, 1));
            let zone = Dimension::Overworld.watch(area)?;
            zone.on_enter(|p| p.tell("in")).on_leave(|p| p.tell("out"));
            all.borrow_mut().push(zone);
            cx.reply("watching");
            Ok(())
        });
        p.command("nozone").run(move |_, ()| zones.borrow_mut().drain(..).for_each(Zone::remove));
        p.command("memory").run(|cx, ()| {
            let n = memory::transaction(|tx| {
                let n: u32 = tx.get("m/count")?.unwrap_or(0) + 1;
                tx.set("m/count", &n)?;
                Ok(n)
            })?;
            memory::set("m/more", &1)?;
            memory::remove("m/more")?;
            let disk = storage::keys("m/")?;
            cx.reply(format!("memory {n} {:?} {:?} {:?} {disk:?}", memory::get::<u32>("m/count")?, memory::keys("m/")?, memory::all::<u32>("m/")?));
            Ok(())
        });
        p.command("hide").run(|cx, ()| cx.player.clear_sidebar());
        figures(p);
        kit(p);
        p.command("life").run(|cx, ()| {
            cx.player.set_health(7.0)?;
            cx.player.set_food(9)?;
            cx.player.set_gamemode(GameMode::Creative)?;
            let info = cx.player.info()?;
            cx.reply(format!("{} {} {:?} {}", info.health, info.food, info.gamemode, info.rank.name));
            Ok(())
        });
        p.command("die").run(|cx, ()| cx.player.set_health(0.0));
        p.command("kick").run(|cx, ()| cx.player.kick("Out with you"));
        p.command("leap").arg(arg::text("x")).run(|cx, (x,): (String,)| {
            let at = Position::new(Dimension::Overworld, x.parse().unwrap(), -60.0, 0.5);
            cx.reply(debug(cx.player.teleport(at)));
        });
        p.command("nether").run(|cx, ()| cx.player.teleport(Position::new(Dimension::TheNether, 0.5, 100.0, 0.5)));
        p.command("vanilla").arg(arg::text("line")).run(|cx, (line,)| cx.reply(debug(server::run_command(&line))));
        p.command("menu").run(|cx, ()| {
            let clicks = Rc::new(Cell::new(0));
            let who = cx.player.clone();
            Menu::new("Probe")
                .rows(1)
                .button(0, Item::new("stone"), move |c| {
                    clicks.set(clicks.get() + 1);
                    c.menu.set(1, Some(Item::new("dirt").count(clicks.get())));
                    c.player.tell(format!("{:?} {}", c.click, clicks.get()));
                })
                .button(8, Item::new("barrier"), |c| c.menu.close())
                .on_close(move |_| who.tell("closed"))
                .show(&cx.player)?;
            Ok(())
        });
        p.command("remember").run(|cx, ()| {
            // What a copy keeps in memory belongs to its Instance.
            thread_local!(static SEEN: Cell<u32> = const { Cell::new(0) });
            SEEN.with(|s| s.set(s.get() + 1));
            cx.reply(format!("seen {}", SEEN.with(Cell::get)));
        });
    });
    if !app.in_background() {
        spawn(async {
            wait(2).await;
            let _ = memory::transaction(|tx| {
                let n = tx.get::<u32>("woke")?.unwrap_or(0) + 1;
                tx.set("woke", &n)
            });
        });
    }
    app.before::<ItemDrop>(|e| {
        if e.item.is("stick") {
            e.deny_silently();
            let player = e.player.clone();
            spawn(async move { player.tell("at once") });
        }
    });
    info!("ready in {here}");
    Ok(())
}

atomic_sdk::plugin!(setup);

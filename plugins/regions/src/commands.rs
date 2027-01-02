//! `/region`, and `/rg` for short.

use crate::look::{Told, count, row, said, warned};
use crate::region::{Flag, GLOBAL, Region};
use crate::{BYPASS, INFO, MANAGE, State};
use atomic_sdk::prelude::*;
use std::rc::Rc;
use worldedit_api::{Corners, SELECT, SELECTION, Select};

const GREETING: &str = "greeting";
const FAREWELL: &str = "farewell";

/// Where somebody is. The console is in the first overworld.
fn whereabouts(player: &Player) -> Result<(Space, Option<BlockPos>)> {
    if player.is_console() {
        return Ok((Space::default(), None));
    }
    let at = player.info()?.position;
    Ok((at.space(), Some(at.block())))
}

fn in_game(player: &Player) -> Result<()> {
    if player.is_console() { atomic_sdk::fail("Only somebody in the game can do this") } else { Ok(()) }
}

fn dimension(space: Space) -> String {
    let name = match space.dimension {
        Dimension::Overworld => "overworld",
        Dimension::TheNether => "the_nether",
        Dimension::TheEnd => "the_end",
    };
    format!("{}/{name}", space.world.name())
}

/// The space and the corners a command is about: those that were typed, or what is selected in worldedit.
fn corners(player: &Player, from: Option<BlockPos>, to: Option<BlockPos>) -> Result<(Space, BlockPos, BlockPos, bool)> {
    if let (Some(from), Some(to)) = (from, to) {
        return Ok((whereabouts(player)?.0, from, to, true));
    }
    if from.is_some() {
        return atomic_sdk::fail("The second corner is missing");
    }
    match SELECTION.call(&player.id) {
        Ok(Some(s)) => Ok((s.world.at(s.dimension), s.from, s.to, matches!(s.region, edit::Region::Cuboid { .. }))),
        Ok(None) => atomic_sdk::fail("Select two corners with `//wand` first, or type them behind the name"),
        Err(e) if e.code == ErrorCode::Gone => {
            atomic_sdk::fail("The plugin worldedit is not here, so type two corners behind the name")
        }
        Err(e) => Err(e),
    }
}

fn check_name(name: &str) -> Result<()> {
    let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_');
    if name == GLOBAL {
        return atomic_sdk::fail("The region global is always there. `/region flag global` changes it");
    }
    if name.is_empty() || name.len() > 32 || !name.chars().all(fits) {
        return atomic_sdk::fail("Names have up to 32 lower case letters, digits, - and _");
    }
    Ok(())
}

fn size(r: &Region) -> String {
    format!(
        "{} x {} x {}",
        i64::from(r.to.x) - i64::from(r.from.x) + 1,
        i64::from(r.to.y) - i64::from(r.from.y) + 1,
        i64::from(r.to.z) - i64::from(r.from.z) + 1
    )
}

fn names(all: &[Player]) -> String {
    all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn word(allowed: bool) -> &'static str {
    if allowed { "allow" } else { "deny" }
}

fn show(cx: &CommandContext, r: &Region) {
    cx.reply(said("region info", "{}", &r.name));
    if r.is_global() {
        cx.reply(row("Place", &format!("all of {}", dimension(r.space())), None));
    } else {
        let corner = |p: BlockPos| format!("{} {} {}", p.x, p.y, p.z);
        cx.reply(row(
            "Place",
            &format!("{} to {} in {}, {}", corner(r.from), corner(r.to), dimension(r.space()), size(r)),
            None,
        ));
        cx.reply(row("Priority", &r.priority.to_string(), None));
        for (title, all) in [("Owners", &r.owners), ("Members", &r.members)] {
            if !all.is_empty() {
                cx.reply(row(title, &names(all), None));
            }
        }
    }
    let flags: Vec<String> =
        r.flags.iter().map(|(flag, allowed)| format!("{} {}", flag.name(), word(*allowed))).collect();
    let flags = if flags.is_empty() { "none is set".into() } else { flags.join(", ") };
    cx.reply(row("Flags", &flags, None));
    for (title, text) in [("Greeting", &r.greeting), ("Farewell", &r.farewell)] {
        if let Some(text) = text {
            cx.reply(row(title, text, None));
        }
    }
}

/// A region by its name, or what `global` means to whoever types it.
fn region(state: &Rc<State>, global: bool, only_own: bool) -> impl arg::Arg<Value = Region> + use<> {
    let s = state.clone();
    arg::choice_by(
        "region",
        move |player| {
            let mut all: Vec<Region> = s.regions.list().into_iter().filter(|r| !r.is_global()).collect();
            if only_own && !player.has(MANAGE) {
                all.retain(|r| r.is_owner(player));
            }
            if global {
                all.push(s.regions.global(whereabouts(player)?.0));
            }
            Ok(all)
        },
        |r: &Region| r.name.clone(),
    )
}

/// Put somebody into a list of the region or take them out of it. Gives back whether that changed anything.
fn change(list: &mut Vec<Player>, player: &Player, add: bool) -> bool {
    let was = list.len();
    list.retain(|p| p.id != player.id);
    let there = list.len() < was;
    if add {
        list.push(player.clone());
    }
    there != add
}

pub fn setup(app: &mut App, state: &Rc<State>) {
    app.command("region").alias("rg").console().about("Protected regions").permission(INFO).group(|g| {
        places(g, state);
        looks(g, state);
        flags(g, state);
        people(g, state);
    });
}

fn places(g: &mut atomic_sdk::Commands, state: &Rc<State>) {
    let s = state.clone();
    g.command("define")
        .about("Protect what you selected, or what is between two corners")
        .permission(MANAGE)
        .arg(arg::word("name"))
        .arg(arg::block_pos("from").optional())
        .arg(arg::block_pos("to").optional())
        .run(move |cx, (name, from, to)| {
            let define = || {
                check_name(&name)?;
                if s.regions.get(&name).is_some() {
                    return atomic_sdk::fail(format!(
                        "There is a region {name} already. `/region redefine {name}` moves it"
                    ));
                }
                let (space, from, to, box_shaped) = corners(&cx.player, from, to)?;
                let new = Region::new(&name, space, from, to);
                let size = size(&new);
                s.regions.put(new)?;
                cx.reply(said(
                    "region define",
                    &format!(
                        "{{}} is protected now, {size}. `/region addmember {name} <player>` lets somebody build there"
                    ),
                    &name,
                ));
                if !box_shaped {
                    cx.reply(warned("region define", "Regions are boxes, so it is the box around your selection"));
                }
                Ok(())
            };
            define().told(cx, "region define");
        });
    let s = state.clone();
    g.command("redefine")
        .about("Move a region to what you selected")
        .permission(MANAGE)
        .arg(region(state, false, false))
        .arg(arg::block_pos("from").optional())
        .arg(arg::block_pos("to").optional())
        .run(move |cx, (old, from, to)| {
            let redefine = || {
                let (space, from, to, box_shaped) = corners(&cx.player, from, to)?;
                let Region { world, dimension, from, to, .. } = Region::new(&old.name, space, from, to);
                let new = Region { world, dimension, from, to, ..old };
                cx.reply(said("region redefine", &format!("{{}} is here now, {}", size(&new)), &new.name));
                s.regions.put(new)?;
                if !box_shaped {
                    cx.reply(warned("region redefine", "Regions are boxes, so it is the box around your selection"));
                }
                Ok(())
            };
            redefine().told(cx, "region redefine");
        });
    let s = state.clone();
    g.command("remove").about("Protect it no longer").permission(MANAGE).arg(region(state, false, false)).run(
        move |cx, (r,)| {
            let remove = || {
                s.regions.remove(&r)?;
                cx.reply(said("region remove", "{} is not protected any more", &r.name));
                Ok(())
            };
            remove().told(cx, "region remove");
        },
    );
    g.command("select").about("Select a region in worldedit").permission(MANAGE).arg(region(state, false, false)).run(
        |cx, (r,)| {
            let select = || {
                in_game(&cx.player)?;
                let corners = Corners { world: r.world, dimension: r.dimension, from: r.from, to: r.to };
                SELECT.call(&Select { player: cx.player.id, selection: Some(corners) }).map_err(|e| match e.code {
                    ErrorCode::Gone => Error::failed("The plugin worldedit is not here"),
                    _ => e,
                })?;
                cx.reply(said("region select", "{} is selected", &r.name));
                Ok(())
            };
            select().told(cx, "region select");
        },
    );
    let s = state.clone();
    g.command("priority")
        .about("Where regions overlap, the highest one decides")
        .permission(MANAGE)
        .arg(region(state, false, false))
        .arg(arg::integer("priority").min(-1000).max(1000))
        .run(move |cx, (mut r, priority)| {
            let set = || {
                let was = std::mem::replace(&mut r.priority, priority as i32);
                cx.reply(said("region priority", &format!("The priority of {{}} is {was} → {priority}"), &r.name));
                s.regions.put(r)
            };
            set().told(cx, "region priority");
        });
}

fn looks(g: &mut atomic_sdk::Commands, state: &Rc<State>) {
    let s = state.clone();
    g.command("list").about("All regions").permission(MANAGE).run(move |cx, ()| {
        let all: Vec<Region> = s.regions.list().into_iter().filter(|r| !r.is_global()).collect();
        if all.is_empty() {
            cx.reply(said(
                "region list",
                "There are no regions. `/region define <name>` makes one of your selection",
                "",
            ));
            return;
        }
        cx.reply(said("region list", &count(all.len(), "region"), ""));
        for r in &all {
            cx.reply(row(
                &r.name,
                &format!("{}, {}, priority {}", dimension(r.space()), size(r), r.priority),
                Some(&format!("/region info {}", r.name)),
            ));
        }
    });
    let s = state.clone();
    g.command("info")
        .about("What is where you stand, or about one region")
        .arg(region(state, true, false).optional())
        .run(move |cx, (r,)| {
            let info = || {
                if let Some(r) = &r {
                    show(cx, r);
                    return Ok(());
                }
                let (space, Some(pos)) = whereabouts(&cx.player)? else {
                    return atomic_sdk::fail("Say which one: region info <region>");
                };
                let here: Vec<Region> =
                    s.regions.at(space, pos, |here| here.regions().iter().map(|r| (*r).clone()).collect());
                if here.is_empty() {
                    cx.reply(said("region info", "There is no region here", ""));
                }
                here.iter().for_each(|r| show(cx, r));
                Ok(())
            };
            info().told(cx, "region info");
        });
    let s = state.clone();
    g.command("bypass").about("Let regions count for you as for everybody, or not").permission(BYPASS).run(
        move |cx, ()| {
            if let Err(why) = in_game(&cx.player) {
                return Err(why).told(cx, "region bypass");
            }
            let mut visitors = s.visitors.borrow_mut();
            let text = if visitors.remove(&cx.player.id) {
                "Regions do not count for you any more"
            } else {
                visitors.insert(cx.player.id);
                "Regions count for you as for everybody else, until you leave or type `/region bypass` again"
            };
            cx.reply(said("region bypass", text, ""));
        },
    );
}

fn flags(g: &mut atomic_sdk::Commands, state: &Rc<State>) {
    g.command("flags").about("Which flags there are").run(|cx, ()| {
        cx.reply(said("region flags", &format!("{} flags that allow or deny", Flag::ALL.len()), ""));
        for (_, name, about, otherwise) in Flag::ALL {
            cx.reply(row(name, &format!("{about}. Without it: {otherwise}"), None));
        }
        cx.reply(row(GREETING, "Said to those who come in", None));
        cx.reply(row(FAREWELL, "Said to those who go out", None));
    });
    let s = state.clone();
    let all = Flag::ALL.iter().map(|f| f.1).chain([GREETING, FAREWELL]);
    let value = arg::line("value", |_, before, _| {
        Ok(if before.is_empty() { vec!["allow".into(), "deny".into(), "none".into()] } else { Vec::new() })
    });
    g.command("flag")
        .about("Say what may happen in a region")
        .permission(MANAGE)
        .arg(region(state, true, false))
        .arg(arg::choice("flag", all))
        .arg(value)
        .run(move |cx, (mut r, flag, value)| {
            let set = || {
                let value = value.trim();
                if r.is_global() && [Flag::Entry.name(), Flag::Exit.name(), GREETING, FAREWELL].contains(&flag.as_str())
                {
                    return atomic_sdk::fail("The region global is everywhere, so nobody comes in or goes out");
                }
                let was;
                if let Some(known) = Flag::named(&flag) {
                    was = match value {
                        "allow" => r.flags.insert(known, true),
                        "deny" => r.flags.insert(known, false),
                        "none" => r.flags.remove(&known),
                        _ => return atomic_sdk::fail(format!("{flag} can be allow, deny or none")),
                    }
                    .map_or("none", word)
                    .to_string();
                } else {
                    let text = (value != "none").then(|| value.to_string());
                    let old = if flag == GREETING { &mut r.greeting } else { &mut r.farewell };
                    was = std::mem::replace(old, text).unwrap_or_else(|| "none".into());
                }
                let name = r.name.clone();
                s.regions.put(r)?;
                cx.reply(said("region flag", &format!("{flag} in {{}}: {was} → {value}"), &name));
                Ok(())
            };
            set().told(cx, "region flag");
        });
}

fn people(g: &mut atomic_sdk::Commands, state: &Rc<State>) {
    for (command, about, owner, add) in [
        ("addmember", "Let somebody build in a region", false, true),
        ("removemember", "Somebody is no member any more", false, false),
        ("addowner", "Let somebody build and choose the members", true, true),
        ("removeowner", "Somebody is no owner any more", true, false),
    ] {
        let s = state.clone();
        // Owners choose the members themselves.
        let named = g.command(command).about(about).permission(if owner { MANAGE } else { INFO });
        named.arg(region(state, false, !owner)).arg(arg::known_player("player")).run(move |cx, (mut r, player)| {
            let path = format!("region {command}");
            let run = || {
                let list = if owner { &mut r.owners } else { &mut r.members };
                let what = if owner { "owner" } else { "member" };
                if !change(list, &player, add) {
                    let state = if add { "already" } else { "not" };
                    return atomic_sdk::fail(format!(
                        "{} is {state} {} {what} of {}",
                        player.name,
                        if owner { "an" } else { "a" },
                        r.name
                    ));
                }
                let text = if add {
                    format!("{} is {} {what} of {{}} now", player.name, if owner { "an" } else { "a" })
                } else {
                    format!("{} is no {what} of {{}} any more", player.name)
                };
                cx.reply(said(&path, &text, &r.name));
                s.regions.put(r)
            };
            run().told(cx, &path);
        });
    }
}

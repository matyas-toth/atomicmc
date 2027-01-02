//! Edit the world by the million: selections, brushes, a clipboard, schematics and undo, with the commands people know
//! from WorldEdit.
//!
//! The plugin only finds out what somebody wants. The work itself is done by the server, beside the game, through
//! `atomic_sdk::edit`. Other plugins reach selections and history through `worldedit-api`.

mod calc;
mod commands;
mod select;
mod state;
mod tools;
mod walk;
mod words;

use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use select::Selection;
use state::{Config, Cx, We};
use std::rc::Rc;
use tools::{Click, Tool};
use words::Args;
use worldedit_api::{Corners, EDIT, FENCE, SELECT, SELECTION, SESSION};

/// What the item in the hand does, if anything.
fn tool(we: &We, player: &Player, item: &Item, left: bool) -> Option<Tool> {
    let (bound, no_wand, no_navigation) = if we.knows(player.id) {
        we.with(player.id, |u| (u.tools.get(&item.id).cloned(), u.no_wand, u.no_navigation))
    } else {
        (None, false, false)
    };
    let bound = bound.or_else(|| {
        if !no_wand && item.is(&we.config.wand) {
            Some(Tool::Select)
        } else {
            // One with data belongs to another plugin, such as the compass of a lobby.
            (!no_navigation && item.is(&we.config.navigation_wand) && item.data.is_empty()).then_some(Tool::Navigate)
        }
    })?;
    let needs = match &bound {
        Tool::Brush(_) => "worldedit.brush",
        Tool::Navigate if we.config.navigation_range <= 0.0 => return None,
        Tool::Navigate if left => walk::JUMP,
        Tool::Navigate => walk::THROUGH,
        Tool::Select if item.is(&we.config.wand) => "worldedit.selection.pos",
        _ => "worldedit.tool",
    };
    player.has(needs).then_some(bound)
}

fn click(we: &Rc<We>, player: &Player, tool: &Tool, click: Click) {
    let cx = Cx { we: we.clone(), player: player.clone(), args: Args::default() };
    if let Err(e) = tool.click(&cx, &click) {
        cx.error(e.message);
    }
}

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    if config.wand.is_empty() || !config.range.is_finite() || !config.navigation_range.is_finite() {
        return fail("The wand needs an item, and the ranges a number");
    }
    let we = Rc::new(We::new(config));
    commands::add_all(app, &we);

    // Traveling works from afar, and not only in creative mode.
    let w = we.clone();
    app.before::<LeftClick>(move |e| {
        let Some(t @ Tool::Navigate) = e.item.as_ref().and_then(|i| tool(&w, &e.player, i, true)) else { return };
        e.deny_silently();
        click(&w, &e.player, &t, Click { left: true, block: None });
    });

    // The other button. A block only breaks at once in creative mode, so sneaking and using works like it, too.
    let w = we.clone();
    app.before::<BlockBreak>(move |e| {
        let known = w.knows(e.player.id);
        let Ok(Some(item)) = e.player.held_item() else { return };
        let left = Click { left: true, block: Some((e.pos, e.block.clone())) };
        if let Some(t) = tool(&w, &e.player, &item, true) {
            e.deny_silently();
            return click(&w, &e.player, &t, left);
        }
        let Some(kind) = known.then(|| w.with(e.player.id, |u| u.pickaxe)).flatten() else { return };
        if item.id.ends_with("_pickaxe") && e.player.has("worldedit.superpickaxe") {
            e.deny_silently();
            let cx = Cx { we: w.clone(), player: e.player.clone(), args: Args::default() };
            if let Err(err) = tools::pickaxe(&cx, kind, e.pos, &e.block) {
                cx.error(err.message);
            }
        }
    });
    let w = we.clone();
    app.before::<BlockUse>(move |e| {
        let Some(t) = e.item.as_ref().filter(|_| e.hand == Hand::Main).and_then(|i| tool(&w, &e.player, i, false))
        else {
            return;
        };
        e.deny_silently();
        w.with(e.player.id, |u| u.clicked = server::now_ms());
        click(&w, &e.player, &t, Click { left: false, block: Some((e.pos, e.block.clone())) });
    });
    let w = we.clone();
    app.before::<ItemUse>(move |e| {
        let Some(t) = Some(&e.item).filter(|_| e.hand == Hand::Main).and_then(|i| tool(&w, &e.player, i, false)) else {
            return;
        };
        // The wand has nothing to do in the air, and may be used as an axe.
        if matches!(t, Tool::Select) {
            return;
        }
        e.deny_silently();
        let now = server::now_ms();
        if now.saturating_sub(w.with(e.player.id, |u| u.clicked)) > 80 {
            click(&w, &e.player, &t, Click { left: false, block: None });
        }
    });

    let w = we.clone();
    app.export(&SELECTION, move |_, player| {
        let s = w.with(player, |u| u.selection.clone());
        if !s.complete() {
            return Ok(None);
        }
        let (from, to) = s.corners();
        Ok(Some(worldedit_api::Selection {
            world: s.space.world,
            dimension: s.space.dimension,
            region: s.region()?,
            from,
            to,
        }))
    });
    let w = we.clone();
    app.export(&SELECT, move |_, s| {
        let new = s
            .selection
            .map_or_else(Selection::default, |c: Corners| Selection::cuboid(c.world.at(c.dimension), c.from, c.to));
        w.with(s.player, |u| u.selection = new);
        Ok(())
    });
    let w = we.clone();
    app.export(&EDIT, move |_, edit| commands::on_behalf(&w, edit));
    app.export(&SESSION, |_, player: PlayerId| atomic_sdk::edit::Session::new(player.to_string()).state());
    app.export(&FENCE, move |_, f| {
        f.mask.as_deref().map_or(Ok(()), atomic_sdk::edit::check_mask)?;
        we.with(f.player, |u| u.fence = f.mask);
        Ok(())
    });
    Ok(())
}

atomic_sdk::plugin!(setup);

//! `/warp`, `/setwarp` and `/delwarp`.

use crate::look::{Told, list, said};
use crate::travel::{Goal, Place, Travel};
use crate::{Config, checked_name};
use atomic_sdk::prelude::*;

const MANAGE: &str = "essentials.warp.manage";

type Warp = (String, Place);

fn key(name: &str) -> String {
    format!("warp/{name}")
}

fn warps() -> Result<Vec<Warp>> {
    let all = storage::all::<Place>("warp/")?;
    Ok(all.into_iter().map(|(key, place)| (key.trim_start_matches("warp/").to_string(), place)).collect())
}

/// Nobody hears of a warp they cannot go to.
fn open(player: &Player, each: bool) -> Result<Vec<Warp>> {
    let may = |name: &str| !each || player.has(&format!("essentials.warp.to.{name}"));
    Ok(warps()?.into_iter().filter(|w| may(&w.0)).collect())
}

async fn go(travel: &Travel, player: &Player, picked: Option<Warp>, each: bool) -> Result<()> {
    let Some((name, place)) = picked else {
        let all = open(player, each)?;
        if all.is_empty() {
            let more = if player.has(MANAGE) { ". `/setwarp ` makes one here" } else { "" };
            player.tell(said("warp", &format!("There are no warps{more}"), ""));
        } else {
            let rows: Vec<_> = all.into_iter().map(|(name, place)| (name, travel.describe(&place))).collect();
            list(player, "warp", "warp", &rows);
        }
        return Ok(());
    };
    travel.ready(player)?;
    travel.go(player, Goal::Place(place), "warp", said("warp", "You are at the warp {} now", &name)).await
}

fn set(travel: &Travel, player: &Player, name: &str) -> Result<()> {
    let name = checked_name(name)?;
    storage::set(&key(&name), &travel.place_of(player)?)?;
    player.tell(said("setwarp", "The warp {} is here now", &name));
    Ok(())
}

fn delete(player: &Player, name: &str) -> Result<()> {
    storage::remove(&key(name))?;
    player.tell(said("delwarp", "The warp {} is deleted", name));
    Ok(())
}

pub fn setup(app: &mut App, config: &Config, travel: &Travel) {
    app.permission("essentials.warp", "Go to warps", Access::Everyone);
    app.permission(MANAGE, "Set and delete warps", Access::Granted);
    let each = config.warp_permissions;

    let to = travel.clone();
    app.command("warp")
        .alias("warps")
        .about("Go to a warp, or see which there are")
        .permission("essentials.warp")
        .arg(arg::choice_by("warp", move |player| open(player, each), |warp: &Warp| warp.0.clone()).optional())
        .run_async(move |cx, (warp,)| {
            let travel = to.clone();
            async move { go(&travel, &cx.player, warp, each).await.told(&cx.player, "warp") }
        });
    let to = travel.clone();
    app.command("setwarp")
        .about("Make this place a warp")
        .permission(MANAGE)
        .arg(arg::word("name"))
        .run(move |cx, (name,)| set(&to, &cx.player, &name).told(&cx.player, "setwarp"));
    app.command("delwarp")
        .about("Delete a warp")
        .permission(MANAGE)
        .arg(arg::choice_by("warp", |_| warps(), |warp: &Warp| warp.0.clone()))
        .run(|cx, ((name, _),)| delete(&cx.player, &name).told(&cx.player, "delwarp"));
}

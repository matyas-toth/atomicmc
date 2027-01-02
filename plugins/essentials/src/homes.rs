//! `/home`, `/sethome` and `/delhome`.

use crate::look::{Told, list, said};
use crate::travel::{Goal, Place, Travel};
use crate::{Config, checked_name};
use atomic_sdk::prelude::*;
use std::collections::BTreeMap;
use std::rc::Rc;

/// All homes of a player are one value, so that two at once cannot get past the limit.
type Homes = BTreeMap<String, Place>;

/// What a home is called without a name.
const FIRST: &str = "home";

fn key(player: PlayerId) -> String {
    format!("homes/{player}")
}

fn homes(player: &Player) -> Result<Homes> {
    Ok(storage::get(&key(player.id))?.unwrap_or_default())
}

fn one_of_them(name: &str) -> impl arg::Arg<Value = (String, Place)> + use<> {
    arg::choice_by(name, |player| Ok(homes(player)?.into_iter().collect()), |home: &(String, Place)| home.0.clone())
}

async fn go(travel: &Travel, player: &Player, picked: Option<(String, Place)>) -> Result<()> {
    let (name, place) = match picked {
        Some(home) => home,
        None => {
            let mut all = homes(player)?;
            match all.len() {
                0 => return atomic_sdk::fail("You have no home yet. `/sethome` makes one here"),
                1 => all.pop_first().expect("there is one"),
                _ => {
                    let rows: Vec<_> = all.into_iter().map(|(name, place)| (name, travel.describe(&place))).collect();
                    list(player, "home", "home", &rows);
                    return Ok(());
                }
            }
        }
    };
    travel.ready(player)?;
    travel.go(player, Goal::Place(place), "home", said("home", "You are at your home {} now", &name)).await
}

fn set(travel: &Travel, player: &Player, name: Option<String>, most: usize) -> Result<()> {
    let name = checked_name(name.as_deref().unwrap_or(FIRST))?;
    let here = travel.place_of(player)?;
    storage::transaction(|tx| {
        let mut all: Homes = tx.get(&key(player.id))?.unwrap_or_default();
        if !all.contains_key(&name) && all.len() >= most {
            return atomic_sdk::fail(format!("You cannot have more than {most} homes. `/delhome ` deletes one"));
        }
        all.insert(name.clone(), here.clone());
        tx.set(&key(player.id), &all)
    })?;
    player.tell(said("sethome", "Your home {} is here now", &name));
    Ok(())
}

fn delete(player: &Player, name: &str) -> Result<()> {
    storage::transaction(|tx| {
        let mut all: Homes = tx.get(&key(player.id))?.unwrap_or_default();
        all.remove(name);
        tx.set(&key(player.id), &all)
    })?;
    player.tell(said("delhome", "Your home {} is deleted", name));
    Ok(())
}

pub fn setup(app: &mut App, config: &Config, travel: &Travel) -> Result<()> {
    app.permission("essentials.home", "Go to your homes", Access::Everyone);
    app.permission("essentials.home.set", "Set and delete your homes", Access::Everyone);
    let mut limits = Vec::new();
    for (name, limit) in &config.home_limits {
        let permission = format!("essentials.homes.{}", checked_name(name)?);
        app.permission(&permission, &format!("Have up to {limit} homes"), Access::Granted);
        limits.push((permission, *limit));
    }
    let (max_homes, limits) = (config.max_homes, Rc::new(limits));

    let to = travel.clone();
    app.command("home")
        .alias("homes")
        .about("Go to one of your homes")
        .permission("essentials.home")
        .arg(one_of_them("home").optional())
        .run_async(move |cx, (home,)| {
            let travel = to.clone();
            async move { go(&travel, &cx.player, home).await.told(&cx.player, "home") }
        });
    let to = travel.clone();
    app.command("sethome")
        .about("Make this place one of your homes")
        .permission("essentials.home.set")
        .arg(arg::word("name").optional())
        .run(move |cx, (name,)| {
            let most = limits.iter().filter(|l| cx.player.has(&l.0)).map(|l| l.1).fold(max_homes, usize::max);
            set(&to, &cx.player, name, most).told(&cx.player, "sethome");
        });
    app.command("delhome")
        .about("Delete one of your homes")
        .permission("essentials.home.set")
        .arg(one_of_them("home"))
        .run(|cx, ((name, _),)| delete(&cx.player, &name).told(&cx.player, "delhome"));
    Ok(())
}

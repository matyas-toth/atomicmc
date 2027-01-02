//! `/tpa`, `/tpahere`, `/tpaccept` and `/tpdeny`. The two can be in different Instances if the plugin reaches both.

use crate::Config;
use crate::look::{Told, button, said, wrong};
use crate::travel::{Goal, Travel};
use atomic_sdk::prelude::*;

#[derive(Clone, Serialize, Deserialize)]
struct Request {
    from: Player,
    /// `/tpahere`: the one who is asked comes to the one who asks.
    here: bool,
    /// When it was made and when it ends, in milliseconds.
    at: u64,
    until: u64,
}

fn key(to: PlayerId, from: PlayerId) -> String {
    format!("request/{to}/{from}")
}

/// Those that can still be accepted, the newest first.
fn open(to: &Player) -> Result<Vec<Request>> {
    let now = server::now_ms();
    let mut all = Vec::new();
    for (key, request) in memory::all::<Request>(&format!("request/{}/", to.id))? {
        if request.until > now {
            all.push(request);
        } else {
            memory::remove(&key)?;
        }
    }
    all.sort_by_key(|r| std::cmp::Reverse(r.at));
    Ok(all)
}

/// Takes a request away, which only works once.
fn take(to: &Player, picked: Option<Request>) -> Result<Request> {
    let Some(request) = picked.map_or_else(|| Ok(open(to)?.into_iter().next()), |r| Ok::<_, Error>(Some(r)))? else {
        return atomic_sdk::fail("Nobody has asked you");
    };
    let key = key(to.id, request.from.id);
    memory::transaction(|tx| {
        if tx.get::<Request>(&key)?.is_none() {
            return atomic_sdk::fail("Nobody has asked you");
        }
        tx.remove(&key);
        Ok(())
    })?;
    Ok(request)
}

/// Another Instance somebody is in. `None` when they are in this one.
fn elsewhere(player: &Player) -> Result<Option<String>> {
    if server::players().iter().any(|p| p.id == player.id) {
        return Ok(None);
    }
    let all = network::players().unwrap_or_default();
    match all.into_iter().find(|l| l.player.id == player.id) {
        Some(found) => Ok(Some(found.instance.to_string())),
        None => atomic_sdk::fail(format!("{} is not online any more", player.name)),
    }
}

fn tell(player: &Player, text: Text) -> Result<()> {
    match elsewhere(player)? {
        None => player.tell(text),
        Some(instance) => drop(network::send::<_, ()>(&instance, "tell", &(player, text))),
    }
    Ok(())
}

fn ask(from: &Player, to: &Player, here: bool, seconds: u64) -> Result<()> {
    if to.id == from.id {
        return atomic_sdk::fail("That is you");
    }
    // Of either kind, so that what they accept is what they read.
    if open(to)?.iter().any(|r| r.from.id == from.id) {
        return atomic_sdk::fail(format!("You have asked {} already", to.name));
    }
    let now = server::now_ms();
    let (command, wish) = match here {
        true => ("tpahere", "wants you to come to them"),
        false => ("tpa", "wants to come to you"),
    };
    let text = said(command, &format!("{} {wish}  ", from.name), "")
        .append(button("Accept", &format!("/tpaccept {}", from.name)))
        .append("  ")
        .append(button("Deny", &format!("/tpdeny {}", from.name)));
    memory::set(&key(to.id, from.id), &Request { from: from.clone(), here, at: now, until: now + seconds * 1000 })?;
    tell(to, text)?;
    from.tell(said(
        command,
        &format!("You have asked {}. They have {{}} seconds to answer", to.name),
        &seconds.to_string(),
    ));
    Ok(())
}

async fn accept(travel: &Travel, player: &Player, picked: Option<Request>) -> Result<()> {
    let request = take(player, picked)?;
    let asker = request.from;
    let place = elsewhere(&asker)?;
    let command = if request.here { "tpahere" } else { "tpa" };
    tell(&asker, said(command, &format!("{} has accepted", player.name), ""))?;
    player.tell(said("tpaccept", &format!("You have accepted {}", asker.name), ""));
    match place {
        _ if request.here => come(travel, player, &asker, "tpaccept").await,
        // What goes wrong is for the one who travels.
        None => come(travel, &asker, player, "tpa").await,
        Some(instance) => network::send(&instance, "come", &(&asker, player)).await?,
    }
    Ok(())
}

fn deny(player: &Player, picked: Option<Request>) -> Result<()> {
    let request = take(player, picked)?;
    let command = if request.here { "tpahere" } else { "tpa" };
    player.tell(said("tpdeny", &format!("You have denied {}", request.from.name), ""));
    // They may have left, which is no mistake.
    let _ = tell(&request.from, wrong(command, &format!("{} has denied", player.name)));
    Ok(())
}

async fn come(travel: &Travel, player: &Player, to: &Player, command: &str) {
    let done = said(command, &format!("You are with {} now", to.name), "");
    travel.go(player, Goal::Player(to.clone()), command, done).await.told(player, command);
}

pub fn setup(app: &mut App, config: &Config, travel: &Travel) {
    app.permission("essentials.tpa", "Ask others for a teleport, and answer them", Access::Everyone);
    let seconds = config.request_seconds;
    let to = travel.clone();
    app.command("tpa")
        .about("Ask to come to somebody")
        .permission("essentials.tpa")
        .arg(arg::network_player("player"))
        .run(move |cx, (other,)| {
            let done = to.ready(&cx.player).and_then(|()| ask(&cx.player, &other, false, seconds));
            done.told(&cx.player, "tpa");
        });
    app.command("tpahere")
        .about("Ask somebody to come to you")
        .permission("essentials.tpa")
        .arg(arg::network_player("player"))
        .run(move |cx, (other,)| ask(&cx.player, &other, true, seconds).told(&cx.player, "tpahere"));

    let from = || arg::choice_by("request", open, |r: &Request| r.from.name.clone()).optional();
    let to = travel.clone();
    app.command("tpaccept").about("Accept a teleport request").permission("essentials.tpa").arg(from()).run_async(
        move |cx, (picked,)| {
            let travel = to.clone();
            async move { accept(&travel, &cx.player, picked).await.told(&cx.player, "tpaccept") }
        },
    );
    app.command("tpdeny")
        .about("Deny a teleport request")
        .permission("essentials.tpa")
        .arg(from())
        .run(|cx, (picked,)| deny(&cx.player, picked).told(&cx.player, "tpdeny"));

    // From the copies in other Instances.
    app.on_message("tell", |_: &str, (player, text): (Player, Text)| {
        player.tell(text);
        Ok(())
    });
    let travel = travel.clone();
    app.on_message("come", move |_: &str, (player, to): (Player, Player)| {
        let travel = travel.clone();
        spawn(async move { come(&travel, &player, &to, "tpa").await });
        Ok(())
    });
}

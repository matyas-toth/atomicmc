//! The Bridge: two players, two islands, and a bridge one block wide between them. Who jumps into the goal of the other
//! one five times wins.
//!
//! One plugin for the whole Network does all of it. What a copy does depends on where it runs:
//!
//! - [`lobby`]: the compass, the queue, levels and leaderboards.
//! - [`arena`]: one match, from the cages to the way back.
//! - [`matchmaking`] is what they share: who waits, and which matches there are.
//! - [`profile`] has experience and levels, [`kit`] what everybody fights with, [`config`] what can be set.

mod arena;
mod config;
mod kit;
mod lobby;
mod matchmaking;
mod profile;

use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use config::Config;
use matchmaking::Stage;
use std::rc::Rc;

/// What every part of the plugin has to know.
pub struct Here {
    pub config: Config,
    /// Address of this Instance.
    pub address: String,
}

const ADMIN: &str = "thebridge.admin";

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    config.check()?;
    if app.scope() != Scope::Network {
        return fail("The Bridge has a lobby and arenas, so it has to be enabled in network.toml");
    }
    app.permission(ADMIN, "Try out the maps of The Bridge alone", Access::Granted);

    // Who types `/instance bridge` watches a match. Players only get into one through the queue.
    app.router("arena", |ask| {
        let there = network::instances()?;
        let running = |m: &matchmaking::Match| {
            m.stage == Stage::Running && there.iter().any(|i| i.service == ask.service && i.instance == m.arena)
        };
        Ok(matchmaking::matches().into_iter().filter(running).max_by_key(|m| m.made).map(|m| m.arena))
    });

    let (service, instance) = (app.instance().service.clone(), app.instance().instance.clone());
    let here = Rc::new(Here { address: app.instance().address(), config });
    commands(app, &here);
    if service == here.config.lobby {
        lobby::setup(app, &here)?;
    } else if service == here.config.arenas {
        arena::setup(app, &here, &instance)?;
    }
    if here.config.chat && (service == here.config.lobby || service == here.config.arenas) {
        let h = here.clone();
        app.before::<Chat>(move |e| {
            e.hidden = true;
            let level = profile::level(&h.config.exp, profile::load(e.player.id).exp);
            let rank = e.player.info().map(|i| i.rank).unwrap_or_default();
            let line = Text::new("").append(profile::star(level.number)).append(" ").append(rank.prefix).append(Text::new(&e.player.name).white());
            server::broadcast(line.append(rank.suffix).append(Text::new(format!(": {}", e.message)).white()));
        });
    }
    Ok(())
}

fn commands(app: &mut App, here: &Rc<Here>) {
    let h = here.clone();
    app.command("play").about("Queue for The Bridge").run(move |cx, ()| play(&h, &cx.player));
    let h = here.clone();
    app.command("leave").about("Out of the queue, or back to the lobby").run(move |cx, ()| leave(&h, &cx.player));

    let maps: Vec<String> = here.config.maps.iter().map(|m| m.template.clone()).collect();
    let h = here.clone();
    app.command("bridge").about("The Bridge").alone(|cx| {
        cx.reply(Text::new("The Bridge").yellow().bold());
        for (line, what) in [
            ("/play", "get into the queue"),
            ("/leave", "out of the queue, or back to the lobby"),
            ("/bridge stats", "how you are doing"),
            ("/bridge top", "the best players"),
            ("/bridge watch", "look at a match"),
        ] {
            cx.reply(Text::new(line).aqua().on_click_suggest(line).append(Text::new(format!("  {what}")).gray()));
        }
    }).group(move |g| {
        let own = h.clone();
        g.command("play").about("Queue for The Bridge").run(move |cx, ()| play(&own, &cx.player));
        let own = h.clone();
        g.command("leave").about("Out of the queue, or back to the lobby").run(move |cx, ()| leave(&own, &cx.player));
        let own = h.clone();
        g.command("stats").about("How somebody is doing").console().arg(arg::known_player("player").optional()).run(move |cx, (who,)| {
            if who.is_none() && cx.player.is_console() {
                return fail("Say who: bridge stats <player>");
            }
            let who = who.unwrap_or(cx.player.clone());
            lobby::statistics(&own, &who).into_iter().for_each(|line| cx.reply(line));
            Ok(())
        });
        let own = h.clone();
        g.command("top").about("The best players").console().run(move |cx, ()| {
            let best = profile::best();
            cx.reply(Text::new("The best players of The Bridge").yellow().bold());
            for (i, p) in best.exp.iter().enumerate() {
                let level = profile::level(&own.config.exp, p.value);
                let line = Text::new(format!("{}. ", i + 1)).gold().append(profile::star(level.number));
                cx.reply(line.append(Text::new(format!(" {}", p.name)).white()));
            }
        });
        let own = h.clone();
        g.command("watch").about("Look at a match").run(move |cx, ()| lobby::watch(&own, &cx.player));
        let own = h.clone();
        g.command("test").about("Look at a map alone").permission(ADMIN).arg(arg::choice("map", maps).optional()).run(move |cx, (map,)| {
            if !own.address.starts_with(&format!("{}/", own.config.lobby)) {
                return fail("Do this in the lobby");
            }
            matchmaking::leave(cx.player.id);
            matchmaking::trial(&own, &cx.player, &map.unwrap_or(own.config.maps[0].template.clone()))
        });
    });
}

fn is_in(here: &Here, service: &str) -> bool {
    here.address.split('/').next() == Some(service)
}

/// Into the queue, from wherever somebody is.
fn play(here: &Rc<Here>, player: &Player) -> Result<()> {
    if is_in(here, &here.config.lobby) {
        lobby::enter(here, player);
        return Ok(());
    }
    if is_in(here, &here.config.arenas) && arena::is_playing(player.id) {
        return fail("You are playing already");
    }
    matchmaking::again(player.id);
    go_to_lobby(here, player);
    Ok(())
}

fn leave(here: &Rc<Here>, player: &Player) -> Result<()> {
    if is_in(here, &here.config.lobby) {
        return if lobby::out(player) { Ok(()) } else { fail("You are not in the queue") };
    }
    go_to_lobby(here, player);
    Ok(())
}

pub fn go_to_lobby(here: &Rc<Here>, player: &Player) {
    let (player, lobby) = (player.clone(), here.config.lobby.clone());
    spawn(async move {
        if let Err(why) = player.transfer(&lobby).await {
            player.tell(Text::new(why.to_string()).red());
        }
    });
}

atomic_sdk::plugin!(setup);

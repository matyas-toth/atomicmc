//! Everywhere but where the check is: remembers who plays for a while, and tells the team about attacks.

use crate::config::Config;
use crate::notes::{self, Here, Mode, State};
use crate::{ADMIN, ALERTS};
use atomic_sdk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

pub fn setup(app: &mut App, config: &Rc<Config>) {
    app.after::<PlayerLeave>(|e| {
        if e.to.is_none() {
            notes::left(e.player.id);
        }
    });
    let c = config.clone();
    app.every(60 * 20, move || server::players().iter().for_each(|p| minute(&c, p)));

    // An attack that goes on when an Instance wakes up is news there, too.
    let told = Cell::new(false);
    app.every(20, move || {
        let attack = attack();
        if told.replace(attack) == attack {
            return;
        }
        let (text, what) = match attack {
            true => (Text::new("An attack of bots begins. ").red(), "New players are checked"),
            false => (Text::new("The attack of bots is over. ").green(), "New players come in as usual"),
        };
        let text = Text::new("[Antibot] ").gray().append(text).append(Text::new(what).gray());
        for player in server::players().iter().filter(|p| p.has(ALERTS)) {
            player.tell(text.clone());
        }
    });

    app.command("antibot").about("Protection against bots").permission(ADMIN).console().group(|all| {
        all.command("status").about("What it did since the server started").run(|cx, ()| {
            let s = state();
            let mode = match (mode(), attack()) {
                (Some(true), _) => "Every new player is checked, because somebody switched it on",
                (Some(false), _) => "Attacks are ignored, because somebody switched it off",
                (None, true) => "There is an attack. Every new player is checked",
                (None, false) => "There is no attack. Only suspicious players have to find the item",
            };
            cx.reply(mode);
            cx.reply(Text::new(format!("Logins: {} known, {} new. Of the new ones {} were checked and {} refused", s.known, s.new, s.checked, s.refused)).gray());
        });
        for (name, about, mode, says) in [
            ("on", "Check every new player", Some(true), "Every new player is checked now"),
            ("off", "Ignore attacks", Some(false), "Attacks are ignored now. Only suspicious players have to find the item"),
            ("auto", "Check every new player during an attack", None, "Every new player is checked when there is an attack"),
        ] {
            all.command(name).about(about).run(move |cx, ()| {
                memory::set::<Mode>("mode", &mode)?;
                info!("{} switched it to {name}", cx.player.name);
                cx.reply(Text::new(says).green());
                Ok(())
            });
        }
    });
}

fn state() -> State {
    memory::get("state").ok().flatten().unwrap_or_default()
}

fn attack() -> bool {
    notes::under_attack(state().until, server::now_ms()).unwrap_or(false)
}

fn mode() -> Mode {
    memory::get("mode").ok().flatten().flatten()
}

/// Somebody was here for another minute.
fn minute(config: &Config, player: &Player) {
    let Some(here) = notes::here(player.id) else { return };
    // Who is known already has nothing to gain.
    if here.minutes >= config.known_after {
        return;
    }
    let here = Here { minutes: here.minutes + 1, ..here };
    if here.minutes == config.known_after {
        if let Err(e) = notes::trust(player, &here.network) {
            error!("{} cannot be remembered: {e}", player.name);
        }
    }
    let _ = memory::set(&format!("here/{}", player.id), &here);
}

//! Everywhere behind the gate. Usually everybody here is logged in. Who is not, because the server lets people join
//! somewhere else or the plugin was loaded just now, cannot do anything and goes to the gate.

use crate::account;
use crate::words::tr;
use crate::{ADMIN, Here};
use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use std::rc::Rc;

pub fn setup(app: &mut App, here: &Rc<Here>) {
    app.before::<PlayerCommand>(|e| {
        if !account::is_in(&e.player) {
            e.deny(tr("Log in first"));
        }
    });
    app.before::<Chat>(|e| {
        if !account::is_in(&e.player) {
            e.deny(tr("Log in first"));
        }
    });
    let h = here.clone();
    app.after::<PlayerJoin>(move |e| look_at(&h, &e.player));
    let h = here.clone();
    app.every(20, move || server::players().iter().for_each(|p| look_at(&h, p)));

    // Out of habit, or because the client sends it by itself. The password stays out of the log here, too.
    for (name, other) in [("login", "l"), ("register", "reg")] {
        app.command(name).alias(other).about("You are logged in already").secret().arg(arg::text("password").optional()).run(|cx, _| {
            cx.reply(Text::new(tr("You are logged in already")).gray());
        });
    }

    let h = here.clone();
    app.command("changepassword").alias("changepw").about("Choose another password").secret().arg(arg::text("old> <new").optional()).run_async(
        move |cx, (typed,)| {
            let h = h.clone();
            async move { change(&h, &cx, typed.unwrap_or_default()).await }
        },
    );

    let h = here.clone();
    app.command("logout").about("Log out").run_async(move |cx, ()| {
        let h = h.clone();
        async move {
            account::put_out(&cx.player)?;
            if let Err(why) = cx.player.transfer(&h.config.service).await {
                return fail(why.to_string());
            }
            Ok(())
        }
    });

    app.command("auth").about("Accounts").permission(ADMIN).console().group(|auth| {
        auth.command("reset").about("Remove a password, so that the name can be registered again").arg(arg::known_player("player")).run(
            |cx, (who,)| {
                if !account::forget(&who.name)? {
                    return fail(format!("{} has no account", who.name));
                }
                info!("{} removed the account of {}", cx.player.name, who.name);
                let hint = "Whoever joins with this name first can choose a new password";
                cx.reply(Text::new(format!("The password of {} is gone. ", who.name)).green().append(Text::new(hint).gray()));
                Ok(())
            },
        );
    });
}

fn look_at(here: &Rc<Here>, player: &Player) {
    if account::is_in(player) {
        return;
    }
    let _ = player.freeze(true);
    let (player, gate) = (player.clone(), here.config.service.clone());
    spawn(async move {
        match player.transfer(&gate).await {
            Ok(_) | Err(TransferError::Busy | TransferError::PlayerLeft) => {}
            Err(why) => {
                error!("{} is not logged in and cannot go to {gate}: {why}", player.name);
                let _ = player.kick(Text::new(tr("You have to log in, but that is not possible right now")).red());
            }
        }
    });
}

async fn change(here: &Rc<Here>, cx: &CommandContext, typed: String) -> Result<()> {
    let (old, new) = match typed.split_whitespace().collect::<Vec<_>>()[..] {
        [old, new] => (old.to_string(), new.to_string()),
        _ => return fail(tr("Type /changepassword <old password> <new password>")),
    };
    let name = &cx.player.name;
    let Some(account) = account::find(name)? else { return fail(tr("You have no account any more. Join again to register")) };
    if let Some(why) = account::weakness(&here.config, name, &new) {
        return fail(why);
    }
    if !here.vault.check(&account, old).await? {
        info!("{name} typed a wrong password");
        return fail(tr("That is not your old password"));
    }
    account::update(name, Some(here.vault.make(new).await?))?;
    cx.reply(Text::new(tr("Your password is changed")).green());
    Ok(())
}

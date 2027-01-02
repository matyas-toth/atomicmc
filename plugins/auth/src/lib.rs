//! Accounts with a password, for servers with `online_mode = false`, where players are whoever they say they are.
//!
//! One plugin for the whole Network. What a copy does depends on where it runs:
//!
//! - [`gate`]: the Service everybody comes to first. They cannot move, and only register or log in.
//! - [`inside`]: everywhere else. Nobody can do anything there without having been at the gate.
//! - [`account`] has the accounts and says who is logged in, [`config`] what can be set.
//!
//! It knows nothing about the rest of the Network but where to send people, so it works in front of anything.

mod account;
mod config;
mod gate;
mod inside;
mod words;

use account::Vault;
use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use config::Config;
use std::rc::Rc;

/// What every part of the plugin has to know.
pub struct Here {
    pub config: Config,
    pub vault: Vault,
}

pub const ADMIN: &str = "auth.admin";

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    config.check()?;
    words::learn(&config.texts)?;
    if app.scope() != Scope::Network {
        return fail("Nobody may get around the login, so this plugin has to be enabled in network.toml");
    }
    app.permission(ADMIN, "Remove the password of a player", Access::Granted);
    let vault = Vault(app.job("password", account::work));
    let here = Rc::new(Here { config, vault });
    if app.instance().service == here.config.service {
        gate::setup(app, &here);
    } else {
        inside::setup(app, &here);
    }
    Ok(())
}

atomic_sdk::plugin!(setup);

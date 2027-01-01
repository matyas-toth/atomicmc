//! Keeps bots out that flood a server with accounts.
//!
//! What a copy does depends on where it runs:
//!
//! - [`door`]: decides about everybody who logs in, before any Instance wakes up. It knows who was here before, notices
//!   an attack, and looks at what the client says of itself.
//! - [`check`]: the Service where those go who might be bots. They have to fall like a player does, and find an item.
//! - [`watch`]: everywhere else. It remembers who plays for a while, and has the command and the alerts.
//!
//! What they have to know of each other is in [`notes`], and [`config`] has what can be set.

mod check;
mod config;
mod door;
mod notes;
mod watch;

use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use config::Config;
use std::rc::Rc;

pub const ALERTS: &str = "antibot.alerts";
pub const ADMIN: &str = "antibot.admin";

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    config.check()?;
    if !config.service.is_empty() {
        if app.scope() != Scope::Network {
            return fail("Without a Network there is no Service for the check. Set service = \"\" to only refuse bots, or enable the plugin in network.toml");
        }
        if !network::instances()?.iter().any(|i| i.service == config.service) {
            return fail(format!("There is no Service {:?} for the check. docs/antibot.md says how to make one", config.service));
        }
    }
    app.permission(ALERTS, "Hear when an attack of bots begins and ends", Access::Granted);
    app.permission(ADMIN, "See what the protection against bots does, and switch it", Access::Granted);
    let config = Rc::new(config);
    door::setup(app, &config);
    if !config.service.is_empty() && app.instance().service == config.service {
        check::setup(app, &config);
    } else {
        watch::setup(app, &config);
    }
    Ok(())
}

atomic_sdk::plugin!(setup);

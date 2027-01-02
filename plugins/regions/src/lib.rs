//! Regions: named boxes that keep what is in them as it is, for everybody but their owners and members. Flags say what
//! else may happen there, for those who come and for the world itself.
//!
//! - [`region`]: what a region is, and what several at one place say together
//! - [`guard`]: everything that is asked about before it happens
//! - [`commands`]: `/region`
//! - [`look`]: how messages look

mod commands;
mod guard;
mod look;
mod region;

use atomic_sdk::prelude::*;
use region::Regions;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

pub const MANAGE: &str = "regions.manage";
pub const INFO: &str = "regions.info";
pub const BYPASS: &str = "regions.bypass";

/// What players see above the hotbar.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Messages {
    protected: String,
    no_fighting: String,
}

impl Default for Messages {
    fn default() -> Self {
        Self { protected: "This place is protected".into(), no_fighting: "Nobody can fight here".into() }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    messages: Messages,
}

pub struct State {
    regions: Regions,
    /// Those with [`BYPASS`] who want regions to count for them as well, until they leave.
    visitors: RefCell<HashSet<PlayerId>>,
}

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    app.permission(MANAGE, "Make, change and remove regions", Access::Granted);
    app.permission(INFO, "See what region is somewhere", Access::Everyone);
    app.permission(BYPASS, "Do everything in all regions", Access::Granted);
    let state = Rc::new(State { regions: Regions::load(app.instance())?, visitors: RefCell::default() });
    guard::setup(app, &state, config.messages);
    commands::setup(app, &state);
    Ok(())
}

atomic_sdk::plugin!(setup);

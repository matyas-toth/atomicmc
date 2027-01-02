//! What players of a survival server ask for first: `/home`, `/tpa`, `/back`, `/warp` and `/spawn`. They all travel the
//! same way, which is in [`travel`].

mod homes;
mod look;
mod requests;
mod travel;
mod warps;

use atomic_sdk::prelude::*;
use look::{Told, said};
use std::collections::BTreeMap;
use travel::{Goal, Travel};

/// `[plugin.essentials.config]` in the configuration of the server.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    /// Seconds to stand still before a teleport.
    countdown: u32,
    /// Seconds between two teleports.
    cooldown: u32,
    homes: bool,
    requests: bool,
    back: bool,
    warps: bool,
    spawn: bool,
    /// How many homes everybody can have.
    max_homes: usize,
    /// How many those can have who have the permission `essentials.homes.<name>`.
    home_limits: BTreeMap<String, usize>,
    /// Seconds until nobody can accept a request any more.
    request_seconds: u64,
    /// Whether each warp needs the permission `essentials.warp.to.<name>`.
    warp_permissions: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            countdown: 3,
            cooldown: 5,
            homes: true,
            requests: true,
            back: true,
            warps: true,
            spawn: true,
            max_homes: 3,
            home_limits: BTreeMap::new(),
            request_seconds: 120,
            warp_permissions: false,
        }
    }
}

/// What homes and warps can be called, so that they fit into a command and a permission.
fn checked_name(typed: &str) -> Result<String> {
    let name = typed.to_lowercase();
    let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if name.is_empty() || name.len() > 24 || !name.chars().all(fits) {
        return atomic_sdk::fail("A name has up to 24 letters from a to z, digits, - and _");
    }
    Ok(name)
}

async fn to_spawn(travel: &Travel, player: &Player) -> Result<()> {
    travel.ready(player)?;
    let place = travel.here(server::spawn_place()?);
    travel.go(player, Goal::Place(place), "spawn", said("spawn", "You are at the spawn now", "")).await
}

fn setup(app: &mut App) -> Result<()> {
    let config: Config = app.config()?;
    if config.countdown > 60 {
        return atomic_sdk::fail("countdown has to be at most 60 seconds");
    }
    if config.request_seconds == 0 {
        return atomic_sdk::fail("request_seconds has to be at least 1");
    }
    let travel = Travel::setup(app, &config);
    if config.homes {
        homes::setup(app, &config, &travel)?;
    }
    if config.requests {
        requests::setup(app, &config, &travel);
    }
    if config.warps {
        warps::setup(app, &config, &travel);
    }
    if config.spawn {
        app.permission("essentials.spawn", "Go to the spawn", Access::Everyone);
        app.command("spawn").about("Go to the spawn").permission("essentials.spawn").run_async(move |cx, ()| {
            let travel = travel.clone();
            async move { to_spawn(&travel, &cx.player).await.told(&cx.player, "spawn") }
        });
    }
    Ok(())
}

atomic_sdk::plugin!(setup);

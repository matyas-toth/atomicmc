//! `[plugin.antibot.config]` in `network.toml`.

use atomic_sdk::fail;
use atomic_sdk::prelude::*;

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The Service where the check takes place. Without one, bots are only refused, and only during an attack.
    pub service: String,
    /// Where people go who passed it: a Service or an Instance.
    pub destination: String,
    /// So many new players within ten seconds are an attack.
    pub attack_joins: usize,
    /// Seconds it lasts after the last moment with so many.
    pub attack_seconds: u64,
    /// Let every new player fall first, also when there is no attack. They need not do anything for it.
    pub check_all: bool,
    /// Points from which on somebody gets the whole check although there is no attack. 0 is for every new player.
    pub suspicious: u32,
    /// Points from which on somebody is refused during an attack without a check.
    pub refuse: u32,
    /// Also suspect those of whom Mojang said that they own their name.
    pub verified: bool,
    /// Minutes of playing after which somebody counts as known without a check.
    pub known_after: u32,
    /// Days until somebody who was not here is forgotten.
    pub remember_days: u64,
    /// Seconds for the whole check, and mistakes in it until somebody is kicked.
    pub seconds: u32,
    pub mistakes: u32,
    /// How often the right item has to be found.
    pub rounds: u32,
    /// Seconds an address has to wait after it failed the check.
    pub block_seconds: u64,
    /// Above the items.
    pub title: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            service: "check".into(),
            destination: "lobby".into(),
            attack_joins: 20,
            attack_seconds: 60,
            check_all: true,
            suspicious: 40,
            refuse: 80,
            verified: false,
            known_after: 10,
            remember_days: 60,
            seconds: 40,
            mistakes: 3,
            rounds: 2,
            block_seconds: 60,
            title: "Click the same item below".into(),
        }
    }
}

impl Config {
    pub fn check(&self) -> Result<()> {
        if !self.service.is_empty() && self.destination.split('/').next() == Some(self.service.as_str()) {
            return fail("destination has to be another Service than the one for the check");
        }
        if self.attack_joins < 2 || self.attack_seconds < 10 {
            return fail("attack_joins has to be at least 2, and attack_seconds at least 10");
        }
        if self.seconds < 15 || self.mistakes == 0 || !(1..=5).contains(&self.rounds) {
            return fail("seconds has to be at least 15, mistakes at least 1, and rounds from 1 to 5");
        }
        if self.known_after == 0 || self.remember_days == 0 {
            return fail("known_after and remember_days have to be at least 1");
        }
        Ok(())
    }
}

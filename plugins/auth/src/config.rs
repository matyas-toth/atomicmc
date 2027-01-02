//! `[plugin.auth.config]` in `network.toml`.

use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use std::collections::BTreeMap;

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The Service everybody comes to first.
    pub service: String,
    /// Where they go from there: a Service or an Instance.
    pub destination: String,
    /// How long somebody may take, in seconds.
    pub seconds: u32,
    /// Wrong passwords until they have to connect again.
    pub attempts: u32,
    pub min_length: usize,
    pub max_length: usize,
    /// Whether new names can register.
    pub register: bool,
    /// Where the sun stands in the World people wait in, from 0 to 23999. 18000 is midnight.
    pub time: Option<u32>,
    /// Ask for the password in a window of the game. The commands work all the same.
    pub window: bool,
    /// What players get to read instead of the English texts, see [`words`](crate::words).
    pub texts: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            service: "auth".into(),
            destination: "lobby".into(),
            seconds: 60,
            attempts: 3,
            min_length: 6,
            max_length: 64,
            register: true,
            time: None,
            window: false,
            texts: BTreeMap::new(),
        }
    }
}

impl Config {
    pub fn check(&self) -> Result<()> {
        if self.destination.split('/').next() == Some(self.service.as_str()) {
            return fail("destination has to be another Service than the one where people log in");
        }
        if self.seconds < 10 || self.attempts == 0 {
            return fail("seconds has to be at least 10, and attempts at least 1");
        }
        if self.min_length == 0 || self.max_length < self.min_length || self.max_length > 128 {
            return fail("min_length has to be at least 1, and max_length between that and 128");
        }
        if self.time.is_some_and(|t| t >= 24_000) {
            return fail("time goes from 0 to 23999");
        }
        Ok(())
    }
}

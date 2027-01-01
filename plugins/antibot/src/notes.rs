//! What the copies of this plugin tell each other, and what outlives a restart.

use atomic_sdk::prelude::*;
use std::net::IpAddr;

/// Somebody who was here before, in the storage by `known/<id>`.
#[derive(Serialize, Deserialize)]
pub struct Known {
    /// The network they came from, see [`network`].
    pub network: String,
    /// Day since 1970.
    pub day: u64,
}

/// Somebody the door let in, in the memory by `here/<id>` until they leave.
#[derive(Clone, Serialize, Deserialize)]
pub struct Here {
    pub network: String,
    pub address: String,
    pub protocol: i32,
    /// When they came, in milliseconds since 1970.
    pub since: u64,
    pub minutes: u32,
    /// They have to find the item as well, if they are checked.
    pub items: bool,
}

/// How things are, in the memory by `state`. Only the door writes it.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The last attack is over then, in milliseconds since 1970.
    pub until: u64,
    /// Since the server started.
    pub new: u64,
    pub known: u64,
    pub checked: u64,
    pub refused: u64,
}

/// `on`, `off`, or nothing when the door decides itself. In the memory by `mode`.
pub type Mode = Option<bool>;

/// Whether every new player is checked at this moment.
pub fn under_attack(until: u64, now: u64) -> Result<bool> {
    Ok(memory::get::<Mode>("mode")?.flatten().unwrap_or(until > now))
}

pub const DAY: u64 = 86_400_000;

/// What belongs to one customer of a provider: the address, or the first half of one of IPv6, where everybody has
/// billions. People keep it when their router connects anew, or get one that is close.
pub fn network(address: &str) -> String {
    match address.parse() {
        Ok(IpAddr::V4(a)) => {
            let [a, b, c, _] = a.octets();
            format!("{a}.{b}.{c}")
        }
        Ok(IpAddr::V6(a)) => {
            let s = a.segments();
            format!("{:x}:{:x}:{:x}", s[0], s[1], s[2])
        }
        Err(_) => address.into(),
    }
}

/// Whoever plays from here under this name does not wait in the queue and is not checked.
pub fn trust(player: &Player, network: &str) -> Result<()> {
    storage::set(&format!("known/{}", player.id), &Known { network: network.into(), day: server::now_ms() / DAY })
}

pub fn here(player: PlayerId) -> Option<Here> {
    memory::get(&format!("here/{player}")).ok().flatten()
}

pub fn left(player: PlayerId) {
    let _ = memory::remove(&format!("here/{player}"));
}

//! Decides about everybody who logs in. There is one copy for the whole server, and it is asked about one login after
//! the other, so it can keep the last ones in its own variables.

use crate::config::Config;
use crate::notes::{DAY, Here, Known, State, network, under_attack};
use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// The version this server speaks. Others can only come through a proxy that translates for them.
pub const PROTOCOL: i32 = 772;
/// Clients know cookies since 1.20.5.
const COOKIES: i32 = 766;
/// Milliseconds in which many new players are an attack, and in which new players are compared with each other.
const BURST: u64 = 10_000;
const COMPARED: u64 = 60_000;
/// More than that are not kept to compare them.
const MOST: usize = 2_000;
/// So many with the same kind of name, or from the same network, are no coincidence.
const ALIKE: usize = 4;
const NEIGHBORS: usize = 5;

struct Newcomer {
    at: u64,
    network: String,
    kind: Option<String>,
}

#[derive(Default)]
struct Door {
    lately: VecDeque<Newcomer>,
    state: State,
    /// When the state was written down, and the storage tidied.
    written: u64,
    tidied: u64,
}

pub fn setup(app: &mut App, config: &Rc<Config>) {
    let config = config.clone();
    let door = RefCell::new(Door::default());
    app.login(move |login| door.borrow_mut().decide(&config, login, server::now_ms()));
}

/// A name without its numbers, if it has any: `Bot_0412` and `Bot_77` are of one kind.
fn kind(name: &str) -> Option<String> {
    let rest: String = name.chars().filter(|c| !c.is_ascii_digit()).collect::<String>().to_ascii_lowercase();
    (rest.len() < name.len() && rest.len() >= 3).then_some(rest)
}

impl Door {
    fn decide(&mut self, config: &Config, login: &Login, now: u64) -> Result<Admission> {
        let address = login.address.clone().unwrap_or_default();
        let network = network(&address);
        self.tidy(config, now);

        let key = format!("known/{}", login.player.id);
        let known = storage::get::<Known>(&key)?;
        // Without Mojang, anybody can take the name of somebody who is known. They would also need their network.
        if let Some(known) = known.filter(|k| login.verified || k.network == network) {
            if known.day != now / DAY {
                storage::set(&key, &Known { network: network.clone(), day: now / DAY })?;
            }
            self.state.known += 1;
            self.let_in(login, address, network, now, false)?;
            return Ok(Admission::first());
        }
        self.state.new += 1;
        if login.verified && !config.verified {
            self.let_in(login, address, network, now, false)?;
            return Ok(Admission::welcome());
        }

        let attack = self.look_for_attack(config, login, &network, now)?;
        let blocked = memory::get::<u64>(&format!("blocked/{address}"))?.unwrap_or(0);
        if blocked > now {
            let seconds = (blocked - now).div_ceil(1000);
            return self.refuse(now, format!("You did not pass the check. Try again in {seconds} seconds"));
        }
        let points = self.points(login, &network);
        if attack && points >= config.refuse {
            return self.refuse(now, "The server is under attack, and your client looks like a bot. Try again later".into());
        }
        let items = attack || points >= config.suspicious;
        self.let_in(login, address, network, now, items)?;
        if config.service.is_empty() || !(items || config.check_all) {
            return Ok(Admission::welcome());
        }
        self.state.checked += 1;
        Ok(Admission::welcome().to(&config.service))
    }

    fn refuse(&mut self, now: u64, why: String) -> Result<Admission> {
        self.state.refused += 1;
        self.write(now)?;
        Ok(Admission::refuse(Text::new(why).red()))
    }

    fn let_in(&mut self, login: &Login, address: String, network: String, now: u64, items: bool) -> Result<()> {
        self.write(now)?;
        let here = Here { network, address, protocol: login.protocol, since: now, minutes: 0, items };
        memory::set(&format!("here/{}", login.player.id), &here)
    }

    fn look_for_attack(&mut self, config: &Config, login: &Login, network: &str, now: u64) -> Result<bool> {
        while self.lately.front().is_some_and(|n| n.at + COMPARED < now) || self.lately.len() >= MOST {
            self.lately.pop_front();
        }
        self.lately.push_back(Newcomer { at: now, network: network.into(), kind: kind(&login.player.name) });
        let burst = self.lately.iter().rev().take_while(|n| n.at + BURST > now).count();
        if burst >= config.attack_joins {
            if self.state.until < now {
                warn!("An attack begins: {burst} new players within {} seconds", BURST / 1000);
                self.written = 0;
            }
            self.state.until = now + config.attack_seconds * 1000;
        }
        under_attack(self.state.until, now)
    }

    /// How much like a bot somebody looks. All of it can be made up, so nobody is sent away for that alone while there
    /// is no attack.
    fn points(&self, login: &Login, network: &str) -> u32 {
        let mut points = 0;
        // The real game has its own data, and only one that is translated has that of another version.
        if login.protocol == PROTOCOL && !login.knows_packs {
            points += 40;
        }
        if login.protocol >= COOKIES && !login.answers_cookies {
            points += 40;
        }
        if login.language.is_none() {
            points += 20;
        }
        // A proxy tells it too late to know it here.
        if login.brand.is_none() && !login.proxied {
            points += 20;
        }
        let kind = kind(&login.player.name);
        if kind.is_some() && self.lately.iter().filter(|n| n.kind == kind).count() >= ALIKE {
            points += 30;
        }
        if self.lately.iter().filter(|n| n.network == network).count() >= NEIGHBORS {
            points += 30;
        }
        points
    }

    /// For the command and the alerts, which are in other copies. Once a second is enough.
    fn write(&mut self, now: u64) -> Result<()> {
        if self.written + 1000 > now {
            return Ok(());
        }
        self.written = now;
        memory::set("state", &self.state)
    }

    /// Forget what is over, every ten minutes.
    fn tidy(&mut self, config: &Config, now: u64) {
        if self.tidied + 600_000 > now {
            return;
        }
        if self.tidied == 0 {
            // The plugin was loaded anew, or had crashed.
            self.state = memory::get("state").ok().flatten().unwrap_or_default();
        }
        self.tidied = now;
        let old = |day: u64| day + config.remember_days < now / DAY;
        for (key, known) in storage::all::<Known>("known/").unwrap_or_default() {
            if old(known.day) {
                let _ = storage::remove(&key);
            }
        }
        for (key, until) in memory::all::<u64>("blocked/").unwrap_or_default() {
            if until < now {
                let _ = memory::remove(&key);
            }
        }
        // Who gave up in the queue never arrived anywhere, so nobody noticed that they left.
        let online: Vec<PlayerId> = network::players().unwrap_or_default().into_iter().map(|p| p.player.id).collect();
        for (key, here) in memory::all::<Here>("here/").unwrap_or_default() {
            if here.since + 60_000 < now && !online.iter().any(|id| key.ends_with(&id.to_string())) {
                let _ = memory::remove(&key);
            }
        }
    }
}

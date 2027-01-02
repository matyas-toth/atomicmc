//! `/tpsbar`: a boss bar with TPS, MSPT and ping, as Purpur has it.

use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;

/// `[plugin.tpsbar.config]` in the configuration of the server.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    /// Ticks between two updates.
    interval: u32,
    /// What the length and the color of the bar show.
    fill: Fill,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Fill {
    Mspt,
    Tps,
}

impl Default for Config {
    fn default() -> Self {
        Self { interval: 20, fill: Fill::Mspt }
    }
}

#[derive(Clone, Copy)]
enum Mood {
    Good,
    Medium,
    Low,
}

impl Mood {
    fn of(good: bool, medium: bool) -> Self {
        if good {
            Mood::Good
        } else if medium {
            Mood::Medium
        } else {
            Mood::Low
        }
    }

    fn bar(self) -> &'static str {
        match self {
            Mood::Good => "green",
            Mood::Medium => "yellow",
            Mood::Low => "red",
        }
    }

    /// The text in a gradient, letter by letter.
    fn paint(self, text: &str) -> Text {
        let (from, to) = match self {
            Mood::Good => ([0x55, 0xff, 0x55], [0x00, 0xaa, 0x00]),
            Mood::Medium => ([0xff, 0xff, 0x55], [0xff, 0xaa, 0x00]),
            Mood::Low => ([0xff, 0x55, 0x55], [0xaa, 0x00, 0x00]),
        };
        let last = text.chars().count().saturating_sub(1).max(1) as f64;
        text.chars().enumerate().fold(Text::new(""), |all, (i, letter)| {
            let mix = |k: usize| {
                (f64::from(from[k]) + (f64::from(to[k]) - f64::from(from[k])) * i as f64 / last).round() as u8
            };
            all.append(Text::new(letter.to_string()).color(&format!("#{:02x}{:02x}{:02x}", mix(0), mix(1), mix(2))))
        })
    }
}

/// Real time against ticks over the last minute.
#[derive(Default)]
struct Clock(VecDeque<u64>);

impl Clock {
    fn beat(&mut self, now: u64, interval: u32) {
        self.0.push_back(now);
        while self.0.len() > (1200 / interval).max(1) as usize + 1 {
            self.0.pop_front();
        }
    }

    fn tps(&self, interval: u32) -> f64 {
        match (self.0.front(), self.0.back()) {
            (Some(first), Some(last)) if last > first => {
                ((self.0.len() - 1) as f64 * f64::from(interval) * 1000.0 / (last - first) as f64).min(20.0)
            }
            _ => 20.0,
        }
    }
}

struct Reading {
    tps: f64,
    mspt: f64,
    fill: Fill,
}

impl Reading {
    fn show(&self, player: &Player) -> Result<()> {
        let ping = player.info()?.ping_ms;
        let tps = Mood::of(self.tps >= 19.0, self.tps >= 15.0);
        let mspt = Mood::of(self.mspt < 40.0, self.mspt < 50.0);
        let label = |name: &str| Text::new(name).gray().append(Text::new(":").yellow()).append(" ");
        let title = Text::new("")
            .append(label("TPS"))
            .append(tps.paint(&format!("{:.2}", self.tps)))
            .append(label(" MSPT"))
            .append(mspt.paint(&format!("{:.2}", self.mspt)))
            .append(label(" Ping"))
            .append(Mood::of(ping < 100, ping < 200).paint(&ping.to_string()))
            .append(Text::new("ms").gray());
        let (part, mood) = match self.fill {
            Fill::Mspt => (self.mspt / 50.0, mspt),
            Fill::Tps => (self.tps / 20.0, tps),
        };
        let bar = bar(player.id);
        server::run_command(&format!("bossbar set {bar} name {}", title.to_json()))?;
        server::run_command(&format!("bossbar set {bar} value {}", (part.clamp(0.0, 1.0) * 1000.0).round()))?;
        server::run_command(&format!("bossbar set {bar} color {}", mood.bar()))?;
        Ok(())
    }
}

fn bar(player: PlayerId) -> String {
    format!("tpsbar:{player}")
}

fn key(player: PlayerId) -> String {
    format!("on/{player}")
}

fn open(player: &Player) -> Result<()> {
    let bar = bar(player.id);
    // One may be left from a server that did not stop by itself.
    server::run_command(&format!("bossbar remove {bar}"))?;
    server::run_command(&format!("bossbar add {bar} \"\""))?;
    server::run_command(&format!("bossbar set {bar} max 1000"))?;
    server::run_command(&format!("bossbar set {bar} style notched_20"))?;
    server::run_command(&format!("bossbar set {bar} players {}", player.name))?;
    Ok(())
}

fn close(player: PlayerId) {
    let _ = server::run_command(&format!("bossbar remove {}", bar(player)));
}

fn setup(app: &mut App) -> Result<()> {
    let Config { interval, fill } = app.config()?;
    if !(1..=1200).contains(&interval) {
        return atomic_sdk::fail("interval has to be between 1 and 1200 ticks");
    }
    app.permission("tpsbar.use", "Show the TPS bar", Access::Granted);
    app.permission("tpsbar.others", "Show the TPS bar to others", Access::Granted);

    let clock = Rc::new(RefCell::new(Clock::default()));
    let shown = Rc::new(RefCell::new(BTreeSet::<PlayerId>::new()));
    let reading = {
        let clock = clock.clone();
        move || Reading { tps: clock.borrow().tps(interval), mspt: server::stats().mspt, fill }
    };

    app.every(interval, {
        let (shown, reading) = (shown.clone(), reading.clone());
        move || {
            clock.borrow_mut().beat(server::now_ms(), interval);
            let now = reading();
            for player in server::players().iter().filter(|p| shown.borrow().contains(&p.id)) {
                if let Err(why) = now.show(player) {
                    warn!("The bar of {} was not updated: {why}", player.name);
                }
            }
        }
    });

    let start = {
        let shown = shown.clone();
        move |player: &Player| -> Result<()> {
            open(player)?;
            shown.borrow_mut().insert(player.id);
            reading().show(player)
        }
    };

    app.after::<PlayerJoin>({
        let start = start.clone();
        move |e| {
            let on = storage::get::<bool>(&key(e.player.id)).ok().flatten().unwrap_or(false);
            // Whoever lost the permission does not get it back by joining.
            if on && e.player.has("tpsbar.use") {
                if let Err(why) = start(&e.player) {
                    warn!("{} has no bar: {why}", e.player.name);
                }
            }
        }
    });
    app.after::<PlayerLeave>({
        let shown = shown.clone();
        move |e| {
            if shown.borrow_mut().remove(&e.player.id) {
                close(e.player.id);
            }
        }
    });
    app.on_stop({
        let shown = shown.clone();
        move || shown.borrow().iter().for_each(|id| close(*id))
    });
    // After a reload everybody is here already.
    let begun = std::cell::Cell::new(false);
    app.every(1, {
        let (shown, start) = (shown.clone(), start.clone());
        move || {
            if begun.replace(true) {
                return;
            }
            for player in server::players() {
                let on = storage::get::<bool>(&key(player.id)).ok().flatten().unwrap_or(false);
                if on && !shown.borrow().contains(&player.id) && player.has("tpsbar.use") {
                    let _ = start(&player);
                }
            }
        }
    });

    app.command("tpsbar")
        .about("Show or hide the TPS bar")
        .permission("tpsbar.use")
        .console()
        .arg(arg::player("player").optional())
        .run(move |cx, (player,)| {
            if player.is_none() && cx.player.is_console() {
                return atomic_sdk::fail("Say for whom: tpsbar <player>");
            }
            let player = player.unwrap_or(cx.player.clone());
            if player.id != cx.player.id && !cx.player.has("tpsbar.others") {
                return atomic_sdk::fail("You may only do that for yourself");
            }
            let on = !shown.borrow().contains(&player.id);
            if on {
                start(&player)?;
                storage::set(&key(player.id), &true)?;
            } else {
                shown.borrow_mut().remove(&player.id);
                close(player.id);
                storage::remove(&key(player.id))?;
            }
            let word = if on { "on" } else { "off" };
            // The client knows it in every language, the console in none.
            let state = match cx.player.is_console() {
                true => Text::new(word),
                false => Text::translate(format!("options.{word}"), []),
            };
            let state = if on { state.green() } else { state.red() };
            cx.reply(Text::new("Tpsbar toggled ").green().append(state).append(format!(" for {}", player.name)));
            Ok(())
        });
    Ok(())
}

atomic_sdk::plugin!(setup);

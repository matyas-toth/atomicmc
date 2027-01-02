//! Processor, memory and network of the whole server: for `/profiler`, and live in the bars of `/usagebar`.

use crate::{Recorder, joined};
use atomic_sdk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;

/// As far back as `/profiler` can look.
const KEPT_MS: f64 = 300_000.0;

/// What the server used at many moments, to compare them.
#[derive(Default)]
pub struct History(VecDeque<Usage>);

impl History {
    pub fn record(&mut self) {
        let Ok(now) = server::usage() else { return };
        if self.0.back().is_some_and(|last| last.at >= now.at) {
            return;
        }
        self.0.push_back(now);
        while self.0.get(1).is_some_and(|second| now.at - second.at >= KEPT_MS) {
            self.0.pop_front();
        }
    }

    /// How it is now, and how busy it was on average for this long. Just after the start, nobody knows that yet.
    fn latest(&self, ms: f64) -> Option<(Usage, Option<Load>)> {
        let now = self.0.back()?;
        let then = self.0.iter().rev().find(|u| now.at - u.at >= ms).or(self.0.front())?;
        Some((*now, now.since(then)))
    }

    /// Lines for `/profiler`. None where the server cannot measure it.
    pub fn report(&self, seconds: usize) -> Vec<Text> {
        let Some((usage, load)) = self.latest(seconds as f64 * 1000.0) else { return Vec::new() };
        let all = "The whole server, with all of its Instances";
        let line = |name: &str, parts: Vec<Text>| Text::new(name).gray().append(joined(parts, ", ")).on_hover(all);
        let (cpu, network) = load.map(|l| (line("CPU: ", cpu(&usage, &l)), line("Network: ", network(&l)))).unzip();
        [cpu, Some(line("RAM: ", memory(&usage))), network].into_iter().flatten().collect()
    }
}

/// Where it becomes tight.
#[derive(Clone, Copy)]
enum Mood {
    Good,
    Medium,
    Low,
}

impl Mood {
    fn of(part: f64) -> Self {
        match part {
            p if p < 0.7 => Mood::Good,
            p if p < 0.9 => Mood::Medium,
            _ => Mood::Low,
        }
    }

    fn color(self) -> &'static str {
        match self {
            Mood::Good => "green",
            Mood::Medium => "yellow",
            Mood::Low => "red",
        }
    }
}

fn percent(part: f64) -> Text {
    Text::new(format!("{:.0}%", part * 100.0)).color(Mood::of(part).color())
}

fn share(part: u64, whole: u64) -> f64 {
    part as f64 / whole.max(1) as f64
}

/// As launchers and task managers count: 1024 MB are a GB.
fn gigabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / f64::from(1 << 30))
}

/// As connections are sold: 1000 KB are a MB.
fn rate(bytes: f64) -> Text {
    let text = match bytes / 1000.0 {
        kb if kb < 9.95 => format!("{kb:.1} KB/s"),
        kb if kb < 999.5 => format!("{kb:.0} KB/s"),
        kb => format!("{:.1} MB/s", kb / 1000.0),
    };
    Text::new(text).white()
}

fn cpu(usage: &Usage, load: &Load) -> Vec<Text> {
    let cores = |n: f64| format!(" of {n} core{}", if n == 1.0 { "" } else { "s" });
    let allowed = (usage.cores * 100.0).round() / 100.0;
    vec![
        Text::new("server ").gray().append(percent(load.cpu)).append(Text::new(cores(allowed)).gray()),
        Text::new("whole system ")
            .gray()
            .append(percent(load.machine_cpu))
            .append(Text::new(cores(f64::from(usage.machine_cores))).gray()),
    ]
}

fn memory(usage: &Usage) -> Vec<Text> {
    let one = |name: &str, used: u64, all: u64| {
        Text::new(name)
            .gray()
            .append(percent(share(used, all)))
            .append(Text::new(format!(" ({} of {} GB)", gigabytes(used), gigabytes(all))).gray())
    };
    vec![
        one("server ", usage.memory, usage.memory_limit),
        one("whole system ", usage.machine_memory, usage.machine_memory_total),
    ]
}

fn network(load: &Load) -> Vec<Text> {
    vec![Text::new("sent ").gray().append(rate(load.sent)), Text::new("received ").gray().append(rate(load.received))]
}

const BARS: [&str; 3] = ["cpu", "ram", "network"];

fn id(bar: &str, player: PlayerId) -> String {
    format!("profiler:{bar}/{player}")
}

fn key(player: PlayerId) -> String {
    format!("usagebar/{player}")
}

fn wanted(player: &Player) -> bool {
    // Whoever lost the permission does not get them back by joining.
    storage::get::<bool>(&key(player.id)).ok().flatten().unwrap_or(false) && player.has("profiler.usagebar")
}

fn open(player: &Player) -> Result<()> {
    for bar in BARS {
        let id = id(bar, player.id);
        // One may be left from a server that did not stop by itself.
        server::run_command(&format!("bossbar remove {id}"))?;
        server::run_command(&format!("bossbar add {id} \"\""))?;
        server::run_command(&format!("bossbar set {id} max 1000"))?;
        server::run_command(&format!("bossbar set {id} players {}", player.name))?;
    }
    Ok(())
}

fn close(player: PlayerId) {
    for bar in BARS {
        let _ = server::run_command(&format!("bossbar remove {}", id(bar, player)));
    }
}

/// The bars, ready to be shown: the title and how full each one is.
struct Bars([(&'static str, Text, f64); 3]);

impl Bars {
    /// `bandwidth` is in bytes per second.
    fn new(usage: &Usage, load: &Load, bandwidth: f64) -> Self {
        let title = |name: &str, parts| Text::new(format!("{name}: ")).gold().append(joined(parts, ", "));
        Self([
            ("cpu", title("CPU", cpu(usage, load)), load.cpu),
            ("ram", title("RAM", memory(usage)), share(usage.memory, usage.memory_limit)),
            // Sending and receiving do not take anything from each other.
            ("network", title("Network", network(load)), load.sent.max(load.received) / bandwidth),
        ])
    }

    fn show(&self, player: &Player) -> Result<()> {
        for (bar, title, part) in &self.0 {
            let id = id(bar, player.id);
            server::run_command(&format!("bossbar set {id} name {}", title.to_json()))?;
            server::run_command(&format!("bossbar set {id} value {}", (part.clamp(0.0, 1.0) * 1000.0).round()))?;
            server::run_command(&format!("bossbar set {id} color {}", Mood::of(*part).color()))?;
        }
        Ok(())
    }
}

pub fn setup(app: &mut App, recorder: &Rc<RefCell<Recorder>>, interval: u32, bandwidth: f64) {
    app.permission("profiler.usagebar", "Show CPU, RAM and network in boss bars", Access::Granted);
    app.permission("profiler.usagebar.others", "Show these bars to others", Access::Granted);
    let bandwidth = bandwidth * 1_000_000.0 / 8.0;

    let shown = Rc::new(RefCell::new(BTreeSet::<PlayerId>::new()));
    let bars = {
        let recorder = recorder.clone();
        // From one update to the next, but at least a second: processor time is counted in steps of 10 ms and more, so
        // it would jump around.
        let ms = (f64::from(interval) * 50.0).max(1000.0);
        move || {
            let usage = &mut recorder.borrow_mut().usage;
            usage.record();
            usage.latest(ms).map(|(usage, load)| Bars::new(&usage, &load.unwrap_or_default(), bandwidth))
        }
    };

    app.every(interval, {
        let (shown, bars) = (shown.clone(), bars.clone());
        move || {
            if shown.borrow().is_empty() {
                return;
            }
            let Some(bars) = bars() else { return };
            for player in server::players().iter().filter(|p| shown.borrow().contains(&p.id)) {
                if let Err(why) = bars.show(player) {
                    warn!("The bars of {} were not updated: {why}", player.name);
                }
            }
        }
    });

    let start = {
        let shown = shown.clone();
        move |player: &Player| -> Result<()> {
            // Fails where nothing can be measured.
            server::usage()?;
            open(player)?;
            shown.borrow_mut().insert(player.id);
            bars().map_or(Ok(()), |bars| bars.show(player))
        }
    };

    app.after::<PlayerJoin>({
        let start = start.clone();
        move |e| {
            if wanted(&e.player)
                && let Err(why) = start(&e.player)
            {
                warn!("{} has no bars: {why}", e.player.name);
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
    let begun = Cell::new(false);
    app.every(1, {
        let (shown, start) = (shown.clone(), start.clone());
        move || {
            if begun.replace(true) {
                return;
            }
            for player in server::players() {
                if !shown.borrow().contains(&player.id) && wanted(&player) {
                    let _ = start(&player);
                }
            }
        }
    });

    app.command("usagebar")
        .about("Show or hide CPU, RAM and network")
        .permission("profiler.usagebar")
        .console()
        .arg(arg::player("player").optional())
        .run(move |cx, (player,)| {
            if player.is_none() && cx.player.is_console() {
                return atomic_sdk::fail("Say for whom: usagebar <player>");
            }
            let player = player.unwrap_or(cx.player.clone());
            if player.id != cx.player.id && !cx.player.has("profiler.usagebar.others") {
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
            cx.reply(Text::new("Usage bars toggled ").green().append(state).append(format!(" for {}", player.name)));
            Ok(())
        });
}

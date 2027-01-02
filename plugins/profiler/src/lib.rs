//! `/tps`, `/mspt` and `/profiler`: how the server keeps up, and what its time goes into. `/usagebar`: what it uses of
//! its machine.

mod load;

use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// Ticks that are remembered: five minutes.
const KEPT: usize = 6000;

/// `[plugin.profiler.config]` in the configuration of the server.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    /// Ticks between two updates of the bars.
    interval: u32,
    /// Mbit/s of the connection, at which the bar of the network is full.
    bandwidth: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self { interval: 20, bandwidth: 100.0 }
    }
}

struct Tick {
    at: u64,
    total: f64,
    parts: BTreeMap<String, f64>,
}

#[derive(Default)]
struct Recorder {
    ticks: VecDeque<Tick>,
    last: u64,
    /// When each second (20 ticks) ended, for 15 minutes.
    seconds: VecDeque<u64>,
    usage: load::History,
}

impl Recorder {
    fn record(&mut self, t: Timings, now: u64) {
        if t.tick == self.last {
            return;
        }
        self.last = t.tick;
        self.ticks.push_back(Tick { at: now, total: t.total, parts: t.parts });
        if self.ticks.len() > KEPT {
            self.ticks.pop_front();
        }
    }

    fn second(&mut self, now: u64) {
        self.seconds.push_back(now);
        if self.seconds.len() > 901 {
            self.seconds.pop_front();
        }
        self.usage.record();
    }

    /// Ticks per second by the clock on the wall.
    fn tps(&self, seconds: usize) -> f64 {
        let first = self.seconds.len().saturating_sub(seconds + 1);
        match (self.seconds.get(first), self.seconds.back()) {
            (Some(a), Some(b)) if b > a => {
                ((self.seconds.len() - 1 - first) as f64 * 20_000.0 / (b - a) as f64).min(20.0)
            }
            _ => 20.0,
        }
    }

    fn latest(&self, seconds: usize) -> impl Iterator<Item = &Tick> {
        self.ticks.iter().rev().take(seconds * 20)
    }
}

fn ms(value: f64) -> Text {
    let text = Text::new(if value < 1.0 { format!("{value:.2}") } else { format!("{value:.1}") });
    match value {
        v if v >= 50.0 => text.red(),
        v if v >= 40.0 => text.yellow(),
        _ => text.green(),
    }
}

fn tps(value: f64) -> Text {
    let text = Text::new(format!("{value:.1}"));
    match value {
        v if v >= 18.0 => text.green(),
        v if v >= 16.0 => text.yellow(),
        _ => text.red(),
    }
}

fn joined(all: impl IntoIterator<Item = Text>, between: &str) -> Text {
    all.into_iter().enumerate().fold(Text::new(""), |line, (i, t)| {
        if i == 0 { line.append(t) } else { line.append(Text::new(between).gray()).append(t) }
    })
}

/// What a part is called, and what it covers.
fn about(part: &str) -> (String, &'static str) {
    let (name, what) = match part {
        "plugins" => ("Plugins", "Timers, events and finished work of plugins"),
        "players" => ("Players", "Health, hunger, effects, mining and movement of players"),
        "mobs" => ("Mobs", "What mobs, animals and vehicles think and do"),
        "tracking" => ("Entity updates", "Telling players which entities are where"),
        "tnt" => ("TNT", "Lit TNT and its explosions"),
        "items" => ("Items", "Items on the ground, and experience"),
        "block_entities" => ("Block entities", "Furnaces, hoppers, pistons that move, sculk"),
        "fluids" => ("Fluids", "Water and lava that flow"),
        "redstone" => ("Redstone", "Repeaters, comparators, observers and wires"),
        "block_updates" => ("Block updates", "Everything else that blocks do after a while"),
        "random_ticks" => ("Random ticks", "Crops, leaves, grass, ice"),
        "spawning" => ("Spawning", "Looking for places where mobs can appear"),
        "environment" => ("World", "Weather, light of the sky, world border, raids"),
        "chunks" => ("Chunks", "Preparing and sending terrain to players"),
        "saving" => ("Saving", "Getting the world ready for the disk"),
        "other" => ("Other", "Projectiles, and all that is not measured by itself"),
        unknown => return (unknown.replace('_', " "), ""),
    };
    (name.into(), what)
}

/// Kinds that are often the reason when there are many of them.
#[rustfmt::skip]
const KINDS: &[&str] = &[
    "tnt", "item", "experience_orb", "arrow", "armor_stand", "item_frame", "minecart", "hopper_minecart", "falling_block",
    "villager", "iron_golem", "cow", "sheep", "pig", "chicken", "rabbit", "horse", "wolf", "cat", "bee", "bat", "squid",
    "glow_squid", "cod", "salmon", "tropical_fish", "axolotl", "zombie", "husk", "drowned", "zombie_villager", "skeleton",
    "stray", "creeper", "spider", "cave_spider", "enderman", "witch", "slime", "phantom", "pillager", "zombified_piglin",
    "piglin", "hoglin", "ghast", "magma_cube", "blaze", "wither_skeleton", "strider", "guardian", "silverfish", "shulker",
];

fn count(selector: &str) -> i32 {
    server::run_command(&format!("execute if entity {selector}")).map_or(0, |r| if r.success { r.result } else { 0 })
}

fn profile(cx: &CommandContext, r: &Recorder, seconds: usize) {
    let ticks: Vec<&Tick> = r.latest(seconds).collect();
    let Some(newest) = ticks.first() else { return cx.reply("Nothing was measured yet. Try again in a second") };
    let mut sorted: Vec<f64> = ticks.iter().map(|t| t.total).collect();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let average = sorted.iter().sum::<f64>() / n as f64;
    let mut parts = BTreeMap::<&str, f64>::new();
    for (name, took) in ticks.iter().flat_map(|t| &t.parts) {
        *parts.entry(name).or_default() += took / n as f64;
    }
    let mut parts: Vec<(&str, f64)> = parts.into_iter().collect();
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));

    cx.reply(Text::new(format!("Profile of the last {} s", ((n + 10) / 20).max(1))).gold().bold());
    cx.reply(
        joined(
            [Text::new("TPS ").gray().append(tps(r.tps(seconds)))].into_iter().chain(
                [
                    ("average ", average),
                    ("median ", sorted[n / 2]),
                    ("95% ", sorted[(n * 95 / 100).min(n - 1)]),
                    ("slowest ", sorted[n - 1]),
                ]
                .map(|(name, v)| Text::new(name).gray().append(ms(v))),
            ),
            ", ",
        )
        .append(Text::new(" ms per tick").gray()),
    );
    let late = sorted.iter().filter(|t| **t > 50.0).count();
    if late > 0 {
        cx.reply(Text::new(format!("{late} of {n} ticks took longer than 50 ms, which players notice")).red());
    }

    // What the whole server uses, for the same time.
    r.usage.report(seconds).into_iter().for_each(|line| cx.reply(line));

    // Hardly anything is left out, but nobody wants to read ten lines of 0%.
    for (part, took) in parts.iter().filter(|p| p.1 >= average * 0.01).take(8) {
        let share = took / average.max(f64::MIN_POSITIVE);
        let filled = ((share * 20.0).round() as usize).min(20);
        let (name, what) = about(part);
        let line = Text::new("|".repeat(filled))
            .green()
            .append(Text::new("|".repeat(20 - filled)).dark_gray())
            .append(Text::new(format!(" {:.0}% ", share * 100.0)).white())
            .append(Text::new(name).yellow())
            .append(Text::new(format!(" {took:.2} ms")).gray());
        cx.reply(if what.is_empty() { line } else { line.on_hover(what) });
    }

    if let Some(worst) = ticks.iter().max_by(|a, b| a.total.total_cmp(&b.total)) {
        let mut why: Vec<_> = worst.parts.iter().collect();
        why.sort_by(|a, b| b.1.total_cmp(a.1));
        let why = why
            .into_iter()
            .take(3)
            .map(|(name, took)| Text::new(about(name).0).yellow().append(Text::new(format!(" {took:.1}")).white()));
        cx.reply(
            Text::new(format!("Slowest tick, {} s ago: ", (newest.at - worst.at) / 1000))
                .gray()
                .append(joined(why, ", ")),
        );
    }
}

/// Counting looks at every entity each time. With thousands of them, it goes on in the next tick after a few
/// milliseconds: a handler has to be done after 250.
async fn entities(cx: &CommandContext) {
    let all = count("@e");
    let mut kinds: Vec<(i32, &str)> = Vec::new();
    let mut begun = server::now_ms();
    for kind in KINDS {
        if server::now_ms() - begun >= 10 {
            wait(1).await;
            begun = server::now_ms();
        }
        kinds.push((count(&format!("@e[type={kind}]")), kind));
    }
    kinds.retain(|k| k.0 > 0);
    kinds.sort_by_key(|k| -k.0);
    let kinds = kinds.into_iter().take(5).map(|(n, kind)| {
        Text::new(format!("{n} ")).white().append(Text::translate(format!("entity.minecraft.{kind}"), []).yellow())
    });
    cx.reply(
        Text::new("Entities: ")
            .gray()
            .append(joined([Text::new(all.to_string()).white()].into_iter().chain(kinds), ", ")),
    );
}

fn setup(app: &mut App) -> Result<()> {
    let Config { interval, bandwidth } = app.config()?;
    if !(1..=1200).contains(&interval) {
        return atomic_sdk::fail("interval has to be between 1 and 1200 ticks");
    }
    if !(bandwidth > 0.0 && bandwidth.is_finite()) {
        return atomic_sdk::fail("bandwidth has to be more than 0 Mbit/s");
    }
    app.permission("profiler.tps", "See TPS and MSPT", Access::Granted);
    app.permission("profiler.use", "See what the time of the server goes into", Access::Granted);

    let recorder = Rc::new(RefCell::new(Recorder::default()));
    app.every(1, {
        let r = recorder.clone();
        move || {
            // The first one is not there yet.
            if let Ok(timings) = server::timings() {
                r.borrow_mut().record(timings, server::now_ms());
            }
        }
    });
    app.every(20, {
        let r = recorder.clone();
        move || r.borrow_mut().second(server::now_ms())
    });

    app.command("tps").about("Ticks per second; 20 is full speed").permission("profiler.tps").console().run({
        let r = recorder.clone();
        move |cx, ()| {
            let r = r.borrow();
            cx.reply(
                Text::new("TPS from last 1m, 5m, 15m: ")
                    .gold()
                    .append(joined([60, 300, 900].map(|s| tps(r.tps(s))), ", ")),
            );
        }
    });
    app.command("mspt").about("Milliseconds per tick; 50 is the limit").permission("profiler.tps").console().run({
        let r = recorder.clone();
        move |cx, ()| {
            let r = r.borrow();
            cx.reply(Text::new("Server tick times (avg/min/max) from last 5s, 10s, 1m:").gold());
            cx.reply(joined(
                [5, 10, 60].map(|seconds| {
                    let all: Vec<f64> = r.latest(seconds).map(|t| t.total).collect();
                    // The sum of nothing is -0.
                    let average = all.iter().sum::<f64>().abs() / all.len().max(1) as f64;
                    let (min, max) = (all.iter().copied().reduce(f64::min), all.iter().copied().reduce(f64::max));
                    joined([average, min.unwrap_or(0.0), max.unwrap_or(0.0)].map(ms), "/")
                }),
                ", ",
            ));
        }
    });
    app.command("profiler")
        .about("What the time of the server goes into")
        .permission("profiler.use")
        .console()
        .arg(arg::integer("seconds").min(1).max(300).optional())
        .run_async({
            let recorder = recorder.clone();
            move |cx, (seconds,)| {
                let recorder = recorder.clone();
                async move {
                    profile(&cx, &recorder.borrow(), seconds.unwrap_or(60) as usize);
                    entities(&cx).await;
                    Ok(())
                }
            }
        });
    load::setup(app, &recorder, interval, bandwidth);
    Ok(())
}

atomic_sdk::plugin!(setup);

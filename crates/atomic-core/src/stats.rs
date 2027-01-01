//! `/network stats`: how the whole Network, a Service or an Instance is doing.
//!
//! All Instances tick together, so there is one TPS. How long each of them takes is measured on its own. Processor, memory
//! and connection are only known for the whole server, because all Instances are one program.

use crate::hypervisor::Hypervisor;
use crate::messages::{Detail, Message, Name, Quiet, Warn, count, joined, say};
use crate::tenant::TenantRuntime;
use atomic_plugin_api::{Load, Usage};
use parking_lot::Mutex;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// As far back as anybody can look.
pub const MOST_SECONDS: u32 = 300;
/// What somebody gets who does not say how far.
const SECONDS: u32 = 10;
/// More rows than this do not fit into the chat.
pub const CHAT_ROWS: usize = 15;
/// Ticks between two looks at processor, memory and connection.
const USAGE_EVERY: u64 = 20;

/// One second of an Instance.
#[derive(Clone, Copy)]
struct Second {
    /// Since the server started.
    at: u32,
    ticks: u32,
    sum_us: u32,
    slowest_us: u32,
}

/// How long the ticks of an Instance took, for the last five minutes. By the second, because there can be thousands of
/// Instances: this has a few KB for each that is awake.
#[derive(Default)]
pub struct Paces(Mutex<VecDeque<Second>>);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Took {
    average: f64,
    slowest: f64,
}

impl Paces {
    pub(crate) fn add(&self, at: u32, took: Duration) {
        let us = took.as_micros().min(u128::from(u32::MAX)) as u32;
        let mut all = self.0.lock();
        match all.back_mut() {
            Some(last) if last.at == at => {
                last.ticks += 1;
                last.sum_us = last.sum_us.saturating_add(us);
                last.slowest_us = last.slowest_us.max(us);
            }
            _ => {
                while all.front().is_some_and(|s| at - s.at > MOST_SECONDS) {
                    all.pop_front();
                }
                all.push_back(Second { at, ticks: 1, sum_us: us, slowest_us: us });
            }
        }
    }

    /// Milliseconds per tick since this second.
    fn since(&self, at: u32) -> Took {
        let (mut ticks, mut sum, mut slowest) = (0u32, 0u64, 0);
        for s in self.0.lock().iter().rev().take_while(|s| s.at >= at) {
            ticks += s.ticks;
            sum += u64::from(s.sum_us);
            slowest = slowest.max(s.slowest_us);
        }
        Took { average: sum as f64 / 1000.0 / f64::from(ticks.max(1)), slowest: f64::from(slowest) / 1000.0 }
    }
}

/// The ticks of the whole server and what it used, for the last five minutes.
pub struct Pulse {
    begin: Instant,
    /// When each tick began, in milliseconds, and how many microseconds it took.
    ticks: Mutex<VecDeque<(u64, u32)>>,
    usage: Mutex<VecDeque<Usage>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Whole {
    tps: f64,
    average: f64,
    /// 95 of 100 ticks were faster.
    late: f64,
    slowest: f64,
}

impl Pulse {
    pub(crate) fn new(begin: Instant) -> Self {
        Self { begin, ticks: Mutex::default(), usage: Mutex::default() }
    }

    fn ms(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.begin).as_millis() as u64
    }

    pub(crate) fn second(&self, at: Instant) -> u32 {
        (self.ms(at) / 1000) as u32
    }

    pub(crate) fn add(&self, tick: u64, begun: Instant, took: Duration) {
        let at = self.ms(begun);
        let mut ticks = self.ticks.lock();
        while ticks.front().is_some_and(|t| at.saturating_sub(t.0) > u64::from(MOST_SECONDS) * 1000) {
            ticks.pop_front();
        }
        ticks.push_back((at, took.as_micros().min(u128::from(u32::MAX)) as u32));
        drop(ticks);
        if tick % USAGE_EVERY == 0
            && let Some(now) = crate::usage::now()
        {
            let mut all = self.usage.lock();
            // One that is older than that has to stay, to compare with.
            while all.get(1).is_some_and(|u| now.at - u.at >= f64::from(MOST_SECONDS) * 1000.0) {
                all.pop_front();
            }
            all.push_back(now);
        }
    }

    fn since(&self, from: u64, now: u64) -> Whole {
        let (first, last, mut took) = {
            let all = self.ticks.lock();
            let recent = || all.iter().rev().take_while(|t| t.0 >= from);
            (
                recent().last().map_or(now, |t| t.0),
                recent().next().map_or(now, |t| t.0),
                recent().map(|t| t.1).collect::<Vec<_>>(),
            )
        };
        took.sort_unstable();
        let n = took.len();
        let at = |i: usize| took.get(i).map_or(0.0, |us| f64::from(*us) / 1000.0);
        // The next tick begins within 50 ms, unless one hangs right now.
        let until = if now.saturating_sub(last) > 150 { now } else { last };
        let ms = until.saturating_sub(first) as f64;
        // By the clock on the wall: the server catches up on late ticks, but leaves out those it is much too late for.
        let tps = if n > 1 && ms > 0.0 { ((n - 1) as f64 * 1000.0 / ms).min(20.0) } else { 20.0 };
        let average = took.iter().map(|us| f64::from(*us)).sum::<f64>() / 1000.0 / n.max(1) as f64;
        Whole { tps, average, late: at((n * 95 / 100).min(n.saturating_sub(1))), slowest: at(n.saturating_sub(1)) }
    }

    /// How it is now, and how busy it was on average since then. Nothing where it cannot be measured.
    fn usage(&self, seconds: u32) -> Option<(Usage, Option<Load>)> {
        let now = crate::usage::now()?;
        let all = self.usage.lock();
        let then = all.iter().rev().find(|u| now.at - u.at >= f64::from(seconds) * 1000.0).or(all.front());
        Some((now, then.and_then(|then| now.since(then))))
    }
}

/// An Instance and how it did.
struct One {
    service: String,
    instance: String,
    max_players: usize,
    /// Nothing if it sleeps.
    awake: Option<Awake>,
}

struct Awake {
    took: Took,
    pings: Vec<(i32, String)>,
}

impl One {
    fn address(&self) -> String {
        format!("{}/{}", self.service, self.instance)
    }
}

/// Several Instances together.
#[derive(Default)]
struct Sum<'a> {
    all: usize,
    awake: usize,
    max_players: usize,
    /// Milliseconds of all of them in one tick.
    together: f64,
    /// The one that takes longest on average.
    slowest: Option<(&'a One, Took)>,
    /// From the highest to the lowest.
    pings: Vec<&'a (i32, String)>,
}

impl<'a> Sum<'a> {
    fn of(all: impl IntoIterator<Item = &'a One>) -> Self {
        let mut sum = Self::default();
        for one in all {
            sum.all += 1;
            sum.max_players += one.max_players;
            let Some(awake) = &one.awake else { continue };
            sum.awake += 1;
            sum.together += awake.took.average;
            if sum.slowest.is_none_or(|s| s.1.average < awake.took.average) {
                sum.slowest = Some((one, awake.took));
            }
            sum.pings.extend(&awake.pings);
        }
        sum.pings.sort_by(|a, b| b.cmp(a));
        sum
    }

    fn ping(&self) -> f64 {
        self.pings.iter().map(|p| f64::from(p.0)).sum::<f64>() / self.pings.len().max(1) as f64
    }
}

/// A value, in another color where somebody should look after it.
fn value(text: String, fine: bool) -> Message {
    if fine { say!("{}", Detail(text)) } else { say!("{}", Warn(text)) }
}

fn ms(ms: f64) -> Message {
    value(format!("{ms:.1} ms"), ms < 50.0)
}

fn ping(ms: f64) -> Message {
    value(format!("{ms:.0} ms"), ms < 200.0)
}

fn percent(part: f64) -> Message {
    value(format!("{:.0}%", part * 100.0), part < 0.9)
}

/// The part of the time it was ticking.
fn ticking(per_tick: f64, tps: f64) -> Message {
    let part = per_tick * tps / 10.0;
    say!("ticking {} of a core", Detail(if part < 9.95 { format!("{part:.1}%") } else { format!("{part:.0}%") }))
}

/// As launchers and task managers count: 1024 MB are a GB.
fn gigabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / f64::from(1 << 30))
}

/// As connections are sold: 1000 KB are a MB.
fn rate(bytes: f64) -> Detail<String> {
    Detail(match bytes / 1000.0 {
        kb if kb < 9.95 => format!("{kb:.1} KB/s"),
        kb if kb < 999.5 => format!("{kb:.0} KB/s"),
        kb => format!("{:.1} MB/s", kb / 1000.0),
    })
}

/// What the server uses of its machine, as rows.
fn machine((usage, load): (Usage, Option<Load>)) -> Vec<Message> {
    let cores = |n: f64| format!("of {} {}", (n * 100.0).round() / 100.0, if n == 1.0 { "core" } else { "cores" });
    let memory = |used: u64, all: u64| {
        say!(
            "{} {}",
            percent(used as f64 / all.max(1) as f64),
            Quiet(format!("({} of {} GB)", gigabytes(used), gigabytes(all)))
        )
    };
    let mut rows = Vec::new();
    if let Some(load) = &load {
        rows.push(say!(
            "{} server {} {}, whole system {} {}",
            Name("CPU:"),
            percent(load.cpu),
            Quiet(cores(usage.cores)),
            percent(load.machine_cpu),
            Quiet(cores(f64::from(usage.machine_cores)))
        ));
    }
    rows.push(say!(
        "{} server {}, whole system {}",
        Name("RAM:"),
        memory(usage.memory, usage.memory_limit),
        memory(usage.machine_memory, usage.machine_memory_total)
    ));
    if let Some(load) = &load {
        rows.push(say!("{} sent {}, received {}", Name("Connection:"), rate(load.sent), rate(load.received)));
    }
    rows
}

/// The row of a Service or an Instance.
fn row(name: &str, sum: &Sum, tps: f64, instances: bool) -> Message {
    let mut parts = Vec::new();
    if instances {
        parts.push(say!("{} awake", Detail(format!("{} of {}", sum.awake, sum.all))));
    }
    if let Some((_, took)) = sum.slowest {
        parts.push(say!("{}", Detail(count(sum.pings.len(), "player", "players"))));
        parts.push(say!("{} per tick", ms(took.average)));
        parts.push(ticking(sum.together, tps));
        if !sum.pings.is_empty() {
            parts.push(say!("ping {}", ping(sum.ping())));
        }
    }
    say!("{} {}", Name(format!("{name}:")), joined(parts, ", ")).row()
}

fn look(tenant: &TenantRuntime, since: u32) -> Awake {
    let took = tenant.home.as_ref().map(|home| home.paces.since(since)).unwrap_or_default();
    let pings = tenant.inner.lock().players.values().map(|p| (p.ping.ms.max(0), p.username.clone())).collect();
    Awake { took, pings }
}

impl Hypervisor {
    /// The answer of `/network stats`. `place` is the name of a Service or the address of an Instance.
    ///
    /// Looks into every Instance that is awake, so never call it while one is locked, as in its tick.
    pub fn network_stats(
        &self,
        place: Option<&str>,
        seconds: Option<u32>,
        most_rows: usize,
    ) -> Result<Vec<Message>, Message> {
        let layout = self.layout.as_ref().ok_or("This needs server.toml or network.toml")?;
        let seconds = seconds.unwrap_or(SECONDS).clamp(1, MOST_SECONDS);
        let now = self.pulse.ms(Instant::now());
        let from = now.saturating_sub(u64::from(seconds) * 1000);

        // Only the list is locked here, and not while the Instances are looked at.
        let awake: BTreeMap<String, Arc<TenantRuntime>> =
            self.active_tenants.iter().map(|t| (t.host.clone(), Arc::clone(t.value()))).collect();
        let mut all = Vec::new();
        for (service, s) in &layout.now().services {
            for (instance, i) in &s.instances {
                let address = format!("{service}/{instance}");
                if place.is_none_or(|p| p == service || p == address) {
                    let awake = awake.get(&Self::normalize_host(&i.storage_id)).map(|t| look(t, (from / 1000) as u32));
                    let (service, instance) = (service.clone(), instance.clone());
                    all.push(One { service, instance, max_players: usize::from(i.max_players), awake });
                }
            }
        }
        if let Some(place) = place.filter(|_| all.is_empty()) {
            return Err(say!("{} has no Instances", Name(place)));
        }
        let single = place.is_some_and(|p| p.contains('/'));
        let sum = Sum::of(&all);
        if let (Some(place), 0) = (place, sum.awake) {
            return Ok(vec![say!("{} sleeps: nobody is there, and it takes no time", Name(place))]);
        }

        let whole = self.pulse.since(from, now);
        let span = u64::from(seconds).min((now / 1000).max(1)) as usize;
        let mut lines = vec![say!(
            "{} in the last {}",
            Name(place.unwrap_or("The whole Network")),
            count(span, "second", "seconds")
        )];

        lines.push(say!("{} {}", Name("TPS:"), value(format!("{:.1}", whole.tps), whole.tps >= 18.0)));
        let slowest = sum.slowest.filter(|_| sum.awake > 1);
        let slowest = slowest.map(|(one, took)| say!(", slowest Instance {} {}", one.address(), ms(took.average)));
        lines.push(match (place, sum.slowest) {
            (Some(_), Some((_, took))) if single => {
                say!("{} average {}, slowest {}", Name("MSPT:"), ms(took.average), ms(took.slowest))
            }
            (Some(_), _) => {
                say!("{} all together {}{}", Name("MSPT:"), Detail(format!("{:.1} ms", sum.together)), slowest)
            }
            _ => say!(
                "{} average {}, 95% {}, slowest {}{}",
                Name("MSPT:"),
                ms(whole.average),
                ms(whole.late),
                ms(whole.slowest),
                slowest
            ),
        });
        lines.push(say!("{} {}", Name("Load:"), ticking(sum.together, whole.tps)));
        lines.push(say!("{} {}", Name("Players:"), Detail(format!("{} of {}", sum.pings.len(), sum.max_players))));
        if let Some(highest) = sum.pings.first() {
            lines.push(say!(
                "{} average {}, median {}, highest {} {}",
                Name("Ping:"),
                ping(sum.ping()),
                ping(f64::from(sum.pings[sum.pings.len() / 2].0)),
                ping(f64::from(highest.0)),
                Quiet(format!("({})", highest.1))
            ));
        }
        if place.is_none() {
            lines.extend(self.pulse.usage(seconds).into_iter().flat_map(machine));
        }

        // The busiest first.
        let mut rows: Vec<(f64, Message)> = Vec::new();
        if single {
            // The highest is there already.
            let each = sum.pings.iter().filter(|_| sum.pings.len() > 1);
            rows.extend(
                each.map(|p| {
                    (f64::from(p.0), say!("{} ping {}", Name(format!("{}:", p.1)), ping(f64::from(p.0))).row())
                }),
            );
        } else if place.is_some() {
            for one in all.iter().filter(|one| one.awake.is_some()) {
                let sum = Sum::of([one]);
                rows.push((sum.together, row(&one.instance, &sum, whole.tps, false)));
            }
        } else {
            let mut services = BTreeMap::<&str, Vec<&One>>::new();
            all.iter().for_each(|one| services.entry(&one.service).or_default().push(one));
            for (service, instances) in services {
                let sum = Sum::of(instances);
                rows.push((sum.together, row(service, &sum, whole.tps, true)));
            }
        }
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        let more = rows.len().saturating_sub(most_rows);
        lines.extend(rows.into_iter().take(most_rows).map(|r| r.1));
        if more > 0 {
            lines.push(say!("and {} more", Detail(more)));
        }
        if place.is_some() && !single && sum.all > sum.awake {
            lines.push(say!("{} asleep", Detail(sum.all - sum.awake)));
        }
        Ok(lines.into_iter().enumerate().map(|(i, line)| if i == 0 { line } else { line.row() }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn an_instance_is_measured_by_the_second() {
        let paces = Paces::default();
        assert_eq!(paces.since(0), Took::default());
        (0..400).for_each(|at| (0..20).for_each(|i| paces.add(at, MS * if at == 399 && i == 0 { 21 } else { 2 })));
        assert_eq!(paces.since(399), Took { average: 2.95, slowest: 21.0 });
        assert_eq!(paces.since(390).slowest, 21.0);
        assert!(paces.0.lock().len() <= MOST_SECONDS as usize + 1, "nothing older is kept");
    }

    #[test]
    fn ticks_that_are_left_out_count() {
        let begin = Instant::now();
        let pulse = Pulse::new(begin);
        // Every one takes 60 ms, and the next one waits for the clock: ten in a second.
        (0..100u32).for_each(|i| pulse.add(1, begin + MS * 100 * i, MS * 60));
        let seen = pulse.since(0, 9_950);
        assert_eq!(seen, Whole { tps: 10.0, average: 60.0, late: 60.0, slowest: 60.0 });
        assert!(pulse.since(0, 19_900).tps < 5.1, "it hangs");
        assert_eq!(pulse.since(9_900, 9_950).tps, 20.0, "one tick says nothing");
    }
}

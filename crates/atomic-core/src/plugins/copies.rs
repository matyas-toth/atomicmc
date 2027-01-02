//! The copies of the plugins in one Instance, and what they get to hear.

use super::engine::{self, Crash};
use super::serve::InWorld;
use super::{Letter, Plugin, Set, Trace, gone};
use crate::commands::typed::Spec;
use crate::messages::{Detail, Message, Name, Quiet, Warn, count, say};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_plugin_api::{
    ArgValue, Call, Caller, Error, ErrorCode, Event, EventKind, EventReply, FireCause, Phase, Player, PlayerId, Registration, Setup,
    Suggestion,
};
use atomic_protocol::packets::encode_system_chat_text;
use atomic_protocol::text::Text;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What a handler in the game may take. A tick has 50 ms; this only stops what would never end.
pub const GAME_LIMIT: Duration = Duration::from_millis(250);
pub const SETUP_LIMIT: Duration = Duration::from_secs(5);
/// From here on the log says that a handler is slow.
const SLOW: Duration = Duration::from_millis(20);
/// A copy that crashes this often within a minute stays off.
const CRASHES: usize = 3;

pub struct Installed {
    pub plugin: Arc<Plugin>,
    pub registration: Registration,
    /// Taken out while it runs, so it cannot be called again by what it causes.
    copy: Option<Box<engine::Copy>>,
    /// Timers and the tick they are due.
    timers: Vec<(u32, u32, u64)>,
    crashes: Vec<Instant>,
    pub off: bool,
    warned: Option<Instant>,
}

/// A player's open menu.
pub struct MenuOwner {
    pub plugin: usize,
    pub eid: i32,
}

pub(super) enum Later {
    One(usize, Call),
    Everybody(Event),
}

pub struct Copies {
    set: Arc<Set>,
    pub installed: Vec<Installed>,
    /// Those of the server and of all plugins.
    pub commands: Vec<Spec>,
    before: u32,
    after: u32,
    /// Ticks of the Instance since it woke, also while the game is frozen.
    clock: u64,
    next: u64,
    /// When, for whom, and the number of the operation.
    waits: Vec<(u64, usize, u64)>,
    pub jobs: BTreeMap<u64, usize>,
    /// Terrain that is generated for plugins. The Instance stays awake as long as there is any.
    pub generating: BTreeMap<u64, usize>,
    pub menus: BTreeMap<u64, MenuOwner>,
    /// What plugins hear at the beginning of the next tick, when whatever caused it is over.
    pub(super) later: Vec<Later>,
    /// Boxes plugins watch.
    pub(super) zones: Vec<super::zones::Zone>,
    /// Damage, a death or an explosion is being decided, in the middle of the game's own work.
    pub deciding: bool,
    /// Ranks and rules as the command trees of the players have them.
    pub epoch: u64,
    /// Only the commands of the plugins that asked for it are there, and nobody has a permission. It stays when such a
    /// plugin crashes.
    pub locked: bool,
    /// What the console is told, while it runs a command. Later answers go to the log.
    pub(super) console: Option<Vec<String>>,
    /// The Instance stays awake until this tick of `clock`, for answers to the console that take a moment.
    awake_until: u64,
}

/// How long the console can wait for an answer when nobody is online: ten seconds.
const CONSOLE_TICKS: u64 = 200;

fn bit(kind: EventKind) -> u32 {
    1 << kind as u32
}

impl Copies {
    /// Whether plugins still have something to do here when nobody is online.
    pub fn busy(&self) -> bool {
        !self.generating.is_empty() || self.clock < self.awake_until
    }

    pub fn new(network: bool) -> Self {
        Self {
            set: Arc::default(),
            installed: Vec::new(),
            commands: crate::commands::builtin::commands(network),
            before: 0,
            after: 0,
            clock: 0,
            next: 0,
            waits: Vec::new(),
            jobs: BTreeMap::new(),
            generating: BTreeMap::new(),
            console: None,
            awake_until: 0,
            menus: BTreeMap::new(),
            later: Vec::new(),
            zones: Vec::new(),
            deciding: false,
            epoch: 0,
            locked: false,
        }
    }

    pub fn hears(&self, kind: EventKind, phase: Phase) -> bool {
        let all = if phase == Phase::Before { self.before } else { self.after };
        all & bit(kind) != 0
    }

    pub fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn wait(&mut self, plugin: usize, ticks: u32) -> u64 {
        let op = self.number();
        self.waits.push((self.clock + u64::from(ticks.max(1)), plugin, op));
        op
    }

    fn listeners(&self, kind: EventKind, phase: Phase) -> Vec<usize> {
        let hears = |r: &Registration| r.events.iter().any(|s| s.event == kind && s.phase == phase);
        self.installed.iter().enumerate().filter(|(_, p)| !p.off && hears(&p.registration)).map(|(i, _)| i).collect()
    }

    /// Plugins have other places in the list now: `moves` has the new one of each, or `None` if it is gone, and with it
    /// whatever it waited for.
    fn follow(&mut self, moves: &[Option<usize>]) {
        let to = |index: &mut usize| match moves.get(*index).copied().flatten() {
            Some(new) => {
                *index = new;
                true
            }
            None => false,
        };
        self.waits.retain_mut(|w| to(&mut w.1));
        self.jobs.retain(|_, plugin| to(plugin));
        self.generating.retain(|_, plugin| to(plugin));
        self.menus.retain(|_, menu| to(&mut menu.plugin));
        self.zones.retain_mut(|z| to(&mut z.plugin));
        self.later.retain_mut(|l| match l {
            Later::One(index, _) => to(index),
            Later::Everybody(_) => true,
        });
    }

    fn listen(&mut self) {
        (self.before, self.after) = (0, 0);
        for s in self.installed.iter().filter(|p| !p.off).flat_map(|p| &p.registration.events) {
            *(if s.phase == Phase::Before { &mut self.before } else { &mut self.after }) |= bit(s.event);
        }
    }
}

/// Whether what a plugin registered can be taken as it is.
pub(super) fn check(index: usize, registration: &Registration, commands: &mut Vec<Spec>) -> Result<(), String> {
    for s in &registration.events {
        if !s.event.has(s.phase) {
            return Err(format!("it listens to {:?} {:?} it happens, which does not exist", s.event, s.phase));
        }
    }
    if let Some(p) = registration.permissions.iter().find(|p| !crate::permissions::valid_permission(&p.name)) {
        return Err(format!("{:?} is no permission. Use lower case words with dots, such as shop.buy", p.name));
    }
    for command in &registration.commands {
        for spec in Spec::of_plugin(index, command)? {
            let vanilla = crate::vanilla::brigadier::roots(true).any(|r| r == spec.name);
            let ours = crate::commands::builtin::RESERVED.contains(&spec.name.as_str());
            if vanilla || ours {
                return Err(format!("/{} is a command of the server already", spec.name));
            }
            if commands.iter().any(|c| c.name == spec.name) {
                return Err(format!("another plugin has the command /{} already", spec.name));
            }
            commands.push(spec);
        }
    }
    Ok(())
}

pub(super) fn setup_message(plugin: &Plugin, place: &crate::permissions::Place, background: bool) -> Vec<u8> {
    let instance = atomic_plugin_api::InstanceName { service: place.service.clone(), instance: place.instance.clone() };
    let config = &plugin.config;
    let setup = Setup { plugin: config.name.clone(), scope: config.scope, instance, config: config.config.clone(), background };
    serde_json::to_vec(&Call::Setup(setup)).expect("plain data")
}

fn describe(call: &Call) -> String {
    match call {
        Call::Setup(_) => "setup".into(),
        Call::Event { phase, event } => format!("{phase:?} {:?}", event.kind()).to_lowercase(),
        Call::Command { handler, .. } => format!("command {handler}"),
        Call::Suggest { .. } => "suggestions".into(),
        Call::Complete { op, .. } => format!("operation {op}"),
        Call::Timer { id } => format!("timer {id}"),
        Call::Job { name, .. } => format!("job {name}"),
        Call::Export { name, .. } => format!("export {name}"),
        Call::Message { topic, .. } => format!("message {topic}"),
        Call::Route { name, .. } => format!("router {name}"),
        Call::Login(_) => "login".into(),
        Call::MenuClick { .. } => "menu click".into(),
        Call::MenuClosed { .. } => "menu closed".into(),
        Call::FigureClick { .. } => "figure click".into(),
        Call::FigureGone { .. } => "figure gone".into(),
        Call::DialogGone { .. } => "dialog gone".into(),
        Call::DialogAnswer { .. } => "dialog answer".into(),
        Call::ZoneCrossed { inside, .. } => (if *inside { "zone entered" } else { "zone left" }).into(),
        Call::Stop => "stop".into(),
    }
}

impl TenantInner {
    /// For tests: the numbers of the jobs under way, and of terrain that is generated for plugins.
    pub fn jobs(&self) -> Vec<u64> {
        self.plugins.iter().flat_map(|c| c.jobs.keys().chain(c.generating.keys()).copied()).collect()
    }
}

impl TenantRuntime {
    /// Give one plugin a message. `None` when it cannot hear it: it is off, or it is running already because this is
    /// something it caused itself.
    fn call(&self, g: &mut TenantInner, index: usize, call: &Call, limit: Duration) -> Option<Result<Value, Error>> {
        let home = self.home.as_ref()?;
        let copies = g.plugins.as_mut()?;
        let one = copies.installed.get_mut(index).filter(|p| !p.off)?;
        let plugin = one.plugin.clone();
        let message = serde_json::to_vec(call).ok()?;
        let mut copy = one.copy.take()?;
        let begun = Instant::now();
        let mut desk = InWorld { rt: self, g, plugin: index };
        let result = copy.call(&mut desk, &message, limit);
        let took = begun.elapsed();
        let place = home.place();
        home.layout.plugins.trace(|| Trace {
            plugin: plugin.config.name.clone(),
            scope: plugin.config.scope,
            instance: place.address(),
            what: describe(call),
            thread: std::thread::current().name().unwrap_or("").into(),
            us: took.as_micros() as u64,
            outcome: match &result {
                Ok(Ok(v)) => v.to_string(),
                Ok(Err(e)) => format!("error: {e}"),
                Err(e) => format!("crash: {}", e.0),
            },
        });
        let one = g.plugins.as_mut()?.installed.get_mut(index)?;
        match result {
            Ok(result) => {
                one.copy = Some(copy);
                if took > SLOW && one.warned.is_none_or(|w| w.elapsed() > Duration::from_secs(60)) {
                    one.warned = Some(Instant::now());
                    tracing::warn!(
                        instance = place.address(),
                        "[{}] {} took {} ms. The game stands still meanwhile; move long work into a job",
                        plugin.config.name, describe(call), took.as_millis()
                    );
                }
                Some(result)
            }
            Err(crash) => {
                drop(copy);
                self.crashed(g, index, &describe(call), &crash);
                Some(Err(Error::new(ErrorCode::Failed, format!("The plugin {} crashed", plugin.config.name))))
            }
        }
    }

    /// Say what happened and start the copy again, unless that has been in vain.
    fn crashed(&self, g: &mut TenantInner, index: usize, what: &str, crash: &Crash) {
        self.close_menus_of(g, index);
        self.end_screens_of(g, index);
        self.remove_figures_of(g, index);
        g.end_zones_of(index);
        // Before the new copy starts, which may wait for something in its setup already.
        if let Some(c) = &mut g.plugins {
            c.waits.retain(|w| w.1 != index);
            c.jobs.retain(|_, p| *p != index);
            c.generating.retain(|_, p| *p != index);
        }
        let Some(one) = g.plugins.as_mut().and_then(|c| c.installed.get_mut(index)) else { return };
        let name = one.plugin.config.name.clone();
        tracing::error!(instance = self.whereabouts(), "[{name}] crashed during {what}: {}", crash.0);
        one.crashes.retain(|t| t.elapsed() < Duration::from_secs(60));
        one.crashes.push(Instant::now());
        let again = one.crashes.len() < CRASHES;
        if !again {
            one.off = true;
            tracing::error!(instance = self.whereabouts(), "[{name}] is off now, because it crashed {CRASHES} times within a minute. `plugins reload {name}` starts it again");
        } else if let Err(e) = self.start_copy(g, index) {
            tracing::error!(instance = self.whereabouts(), "[{name}] is off now: {e}");
        }
        if let Some(c) = &mut g.plugins {
            c.listen();
        }
    }

    /// A new copy with its setup done. The plugin is off if that fails.
    fn start_copy(&self, g: &mut TenantInner, index: usize) -> Result<(), String> {
        let home = self.home.as_ref().ok_or("no Network")?;
        let plugin = g.plugins.as_ref().and_then(|c| c.installed.get(index)).map(|p| p.plugin.clone()).ok_or("gone")?;
        let started = plugin.module.start().and_then(|mut copy| {
            let message = setup_message(&plugin, &home.place(), false);
            let mut desk = InWorld { rt: self, g: &mut *g, plugin: index };
            let answer = copy.call(&mut desk, &message, SETUP_LIMIT).map_err(|c| c.0)?.map_err(|e| e.message)?;
            let registration: Registration = serde_json::from_value(answer).map_err(|e| e.to_string())?;
            Ok((copy, registration))
        });
        let c = g.plugins.as_mut().ok_or("gone")?;
        let clock = c.clock;
        let one = &mut c.installed[index];
        match started {
            Ok((copy, registration)) => {
                one.timers = registration.timers.iter().map(|t| (t.id, t.ticks.max(1), clock + u64::from(t.ticks.max(1)))).collect();
                one.copy = Some(Box::new(copy));
                one.registration = registration;
                one.off = false;
                Ok(())
            }
            Err(e) => {
                one.off = true;
                self.remove_figures_of(g, index);
                g.end_zones_of(index);
                Err(e)
            }
        }
    }

    /// Bring in the plugins of the current set. Those that were in the last one already go on as if nothing happened,
    /// with their memory, timers and menus.
    pub(crate) fn load_plugins(&self, g: &mut TenantInner) {
        let Some(home) = &self.home else { return };
        let set = home.layout.plugins.set();
        let place = home.place();
        let here: Vec<Arc<Plugin>> = set.plugins.iter().filter(|p| p.config.reaches(&place)).cloned().collect();
        // Where each of those that run is from now on.
        let running = g.plugins.iter().flat_map(|c| &c.installed);
        let moves: Vec<Option<usize>> = running.map(|p| here.iter().position(|n| n.is_same_load(&p.plugin))).collect();
        self.stop_plugins(g, |index| moves[index].is_none());
        self.settle_later(g);
        let mut c = g.plugins.take().unwrap_or_else(|| Box::new(Copies::new(home.layout.network)));
        c.set = set;
        c.commands = crate::commands::builtin::commands(home.layout.network);
        let mut kept: Vec<Option<Installed>> = here.iter().map(|_| None).collect();
        for (one, to) in std::mem::take(&mut c.installed).into_iter().zip(&moves) {
            if let Some(to) = to {
                kept[*to] = Some(one);
            }
        }
        let fresh: Vec<bool> = kept.iter().map(Option::is_none).collect();
        let new = |plugin| Installed {
            plugin,
            registration: Registration::default(),
            copy: None,
            timers: Vec::new(),
            crashes: Vec::new(),
            off: true,
            warned: None,
        };
        let all = here.into_iter().zip(kept).map(|(plugin, old)| match old {
            Some(old) => Installed { plugin, ..old },
            None => new(plugin),
        });
        c.installed = all.collect();
        c.follow(&moves);
        g.scene.follow(&moves);
        g.players.values_mut().for_each(|p| p.asked = p.asked.take().and_then(|a| a.follow(&moves)));
        g.plugins = Some(c);
        for (index, fresh) in fresh.into_iter().enumerate() {
            let mut problem = if fresh { self.start_copy(g, index).err() } else { None };
            let Some(c) = &mut g.plugins else { return };
            if problem.is_none() {
                let before = c.commands.len();
                problem = check(index, &c.installed[index].registration, &mut c.commands).err();
                if problem.is_some() {
                    c.commands.truncate(before);
                    c.installed[index].off = true;
                    self.remove_figures_of(g, index);
                    g.end_zones_of(index);
                }
            }
            let Some(c) = &g.plugins else { return };
            if let Some(problem) = problem {
                tracing::error!(instance = self.whereabouts(), "[{}] is off: {problem}", c.installed[index].plugin.config.name);
            }
        }
        if let Some(c) = &mut g.plugins {
            let only: Vec<usize> = c.installed.iter().enumerate().filter(|(_, p)| p.registration.only_commands).map(|(i, _)| i).collect();
            c.locked = !only.is_empty();
            if c.locked {
                c.commands.retain(|s| crate::commands::typed::plugin_of(s).is_some_and(|p| only.contains(&p)));
            }
            c.listen();
            c.epoch = 0;
        }
    }

    /// Fix who hears what is still to be told. A plugin that comes now does not hear what was before it.
    fn settle_later(&self, g: &mut TenantInner) {
        let Some(c) = &mut g.plugins else { return };
        let mut later = Vec::new();
        for one in std::mem::take(&mut c.later) {
            match one {
                Later::Everybody(event) => {
                    let call = |event| Call::Event { phase: Phase::After, event };
                    let listeners = c.listeners(event.kind(), Phase::After);
                    later.extend(listeners.into_iter().map(|index| Later::One(index, call(event.clone()))));
                }
                one => later.push(one),
            }
        }
        c.later = later;
    }

    /// Tell copies that it is over, and take away what they show.
    fn stop_plugins(&self, g: &mut TenantInner, which: impl Fn(usize) -> bool) {
        let count = g.plugins.as_ref().map_or(0, |c| c.installed.len());
        let mut names = Vec::new();
        for index in (0..count).filter(|index| which(*index)) {
            self.close_menus_of(g, index);
            self.call(g, index, &Call::Stop, GAME_LIMIT);
            self.end_screens_of(g, index);
            self.remove_figures_of(g, index);
            names.extend(g.plugins.as_ref().map(|c| c.installed[index].plugin.config.name.clone()));
        }
        let theirs = |p: &crate::tenant::ConnectedPlayer| p.sidebar.as_ref().is_some_and(|s| names.contains(&s.plugin));
        let ids: Vec<i32> = g.players.iter().filter(|(_, p)| theirs(p)).map(|(eid, _)| *eid).collect();
        ids.into_iter().for_each(|eid| self.show_sidebar(g, eid, None));
    }

    fn end_screens_of(&self, g: &mut TenantInner, index: usize) {
        let name = g.plugins.as_ref().and_then(|c| c.installed.get(index)).map(|p| p.plugin.config.name.clone());
        self.clear_screens_of(g, index, &name.unwrap_or_default());
    }

    /// Plugins start with the first player, not with the Instance.
    pub(crate) fn ensure_plugins(&self, g: &mut TenantInner) {
        if g.plugins.is_none() {
            self.load_plugins(g);
        }
    }

    /// The Instance falls asleep. If somebody comes after all, the plugins start anew.
    pub(crate) fn retire_plugins(&self, g: &mut TenantInner) {
        self.stop_plugins(g, |_| true);
        g.plugins = None;
    }

    /// Before everything else in a tick: news for the plugins, and what became of ranks since the last one.
    pub(crate) fn tick_plugins(&self, g: &mut TenantInner) {
        let Some(home) = &self.home else { return };
        if g.plugins.is_none() && (!g.players.is_empty() || !home.room.letters.lock().is_empty()) {
            self.load_plugins(g);
        }
        let Some(c) = &mut g.plugins else { return };
        if c.set.number != home.layout.plugins.number() {
            self.load_plugins(g);
            let ids: Vec<i32> = g.players.keys().copied().collect();
            ids.into_iter().for_each(|eid| self.send_commands(g, eid));
        }
        let Some(c) = &mut g.plugins else { return };
        c.clock += 1;
        let clock = c.clock;
        let epoch = home.layout.permissions.epoch();
        if std::mem::replace(&mut c.epoch, epoch) != epoch {
            self.refresh_permissions(g);
        }
        self.tick_zones(g);
        if clock % 20 == 0 {
            self.offer_pack(g);
        }
        let Some(c) = &mut g.plugins else { return };
        for later in std::mem::take(&mut c.later) {
            match later {
                Later::One(index, call) => self.tell_plugin(g, index, &call),
                Later::Everybody(event) => {
                    let kind = event.kind();
                    let call = Call::Event { phase: Phase::After, event };
                    for index in self.listeners(g, kind, Phase::After) {
                        self.tell_plugin(g, index, &call);
                    }
                }
            }
        }
        let letters = std::mem::take(&mut *home.room.letters.lock());
        letters.into_iter().for_each(|letter| self.deliver(g, letter));
        let Some(c) = &mut g.plugins else { return };
        if c.installed.is_empty() {
            return;
        }
        let mut due = Vec::new();
        c.waits.retain(|w| {
            let now = w.0 <= clock;
            if now {
                due.push((w.1, Call::Complete { op: w.2, result: Ok(Value::Null) }));
            }
            !now
        });
        for (index, one) in c.installed.iter_mut().enumerate().filter(|p| !p.1.off) {
            for (id, every, next) in one.timers.iter_mut().filter(|t| t.2 <= clock) {
                *next = clock + u64::from(*every);
                due.push((index, Call::Timer { id: *id }));
            }
        }
        for (index, call) in due {
            self.tell_plugin(g, index, &call);
        }
    }

    /// Tell everybody of a resource pack that is another one since the last `network reload`.
    fn offer_pack(&self, g: &TenantInner) {
        let Some(pack) = self.home.as_ref().and_then(|home| home.layout.now().pack.clone()) else { return };
        for p in g.players.values() {
            let Some(c) = &p.control else { continue };
            if c.session.pack.lock().sent.as_ref() != Some(&pack.sha1) {
                let _ = p.tx.try_send(pack.offer(&c.session, true, self.compression));
            }
        }
    }

    /// Give a plugin a message whose answer does not matter. An error goes to the log.
    pub(crate) fn tell_plugin(&self, g: &mut TenantInner, index: usize, call: &Call) {
        if let Some(Err(e)) = self.call(g, index, call, GAME_LIMIT) {
            self.log_error(g, index, call, &e);
        }
    }

    fn log_error(&self, g: &TenantInner, index: usize, call: &Call, e: &Error) {
        let name = g.plugins.as_ref().and_then(|c| c.installed.get(index)).map_or("?", |p| p.plugin.config.name.as_str());
        tracing::error!(instance = self.whereabouts(), "[{name}] {}: {e}", describe(call));
    }

    fn deliver(&self, g: &mut TenantInner, letter: Letter) {
        let find = |g: &TenantInner, name: &str| {
            g.plugins.as_ref().and_then(|c| c.installed.iter().position(|p| p.plugin.config.name == name))
        };
        match letter {
            Letter::Complete { plugin, number, op, result } => {
                let Some(c) = &mut g.plugins else { return };
                c.jobs.remove(&op);
                c.generating.remove(&op);
                if let Some(index) = c.installed.iter().position(|p| p.plugin.config.name == plugin && p.plugin.number == number) {
                    self.tell_plugin(g, index, &Call::Complete { op, result });
                }
            }
            Letter::Message { plugin, topic, from, payload, answer } => {
                let result = match find(g, &plugin) {
                    Some(index) => self.call(g, index, &Call::Message { topic, from, payload }, GAME_LIMIT),
                    None => None,
                };
                if let Some(answer) = answer {
                    answer.send(result.unwrap_or_else(|| Err(gone("The plugin does not run there"))));
                }
            }
        }
    }

    fn listeners(&self, g: &TenantInner, kind: EventKind, phase: Phase) -> Vec<usize> {
        g.plugins.as_ref().map_or_else(Vec::new, |c| c.listeners(kind, phase))
    }

    /// Ask every plugin whether something may happen, in the order they are configured. `None` means no; otherwise it
    /// is the event as they left it.
    pub(crate) fn may_happen(&self, g: &mut TenantInner, event: Event) -> Option<Event> {
        let fragile = match &event {
            Event::PlayerDamage(_) | Event::PlayerDeath(_) | Event::Explosion(_) | Event::PlayerTeleport(_) | Event::ImpossibleMove(_)
            | Event::MobSpawn(_) | Event::EntityDamage(_) | Event::EntityChangeBlock(_) => true,
            // Entities have their turn while these light a fire.
            Event::BlockFire(e) => matches!(e.cause, FireCause::Lightning | FireCause::Explosion | FireCause::Fireball | FireCause::Dispenser),
            _ => false,
        };
        let before = g.plugins.as_mut().map(|c| {
            let now = fragile || c.deciding;
            std::mem::replace(&mut c.deciding, now)
        });
        let result = self.ask_all(g, event);
        if let (Some(c), Some(before)) = (&mut g.plugins, before) {
            c.deciding = before;
        }
        result
    }

    fn ask_all(&self, g: &mut TenantInner, event: Event) -> Option<Event> {
        let kind = event.kind();
        let mut event = event;
        for index in self.listeners(g, kind, Phase::Before) {
            let call = Call::Event { phase: Phase::Before, event };
            let answer = self.call(g, index, &call, GAME_LIMIT);
            let Call::Event { event: same, .. } = call else { unreachable!() };
            event = same;
            let reply = match answer {
                None => continue,
                Some(Ok(answer)) => serde_json::from_value::<EventReply>(answer).map_err(Error::from),
                Some(Err(e)) => Err(e),
            };
            let reply = reply.unwrap_or_else(|e| {
                // A plugin that protects something and fails must not let everything through.
                self.log_error(g, index, &Call::Event { phase: Phase::Before, event: event.clone() }, &e);
                let message = atomic_plugin_api::Text::new("Something went wrong, so this was not done").red();
                EventReply { deny: true, message: Some(message), event: None }
            });
            if reply.deny {
                if let (Some(message), Some(player)) = (&reply.message, event.player()) {
                    if let Some(p) = g.players.values().find(|p| p.uuid == player.0) {
                        let _ = p.tx.try_send(encode_system_chat_text(&super::values::text(message), true, self.compression));
                    }
                }
                return None;
            }
            if let Some(changed) = reply.event.filter(|e| e.kind() == kind) {
                event = changed;
            }
        }
        Some(event)
    }

    /// Tell every plugin that something happened, at the beginning of the next tick. What they do then cannot get in the
    /// way of what is still going on.
    pub(crate) fn happened(&self, g: &mut TenantInner, event: Event) {
        if let Some(c) = &mut g.plugins {
            c.later.push(Later::Everybody(event));
        }
    }

    pub(crate) fn tell_later(&self, g: &mut TenantInner, index: usize, call: Call) {
        if let Some(c) = &mut g.plugins {
            c.later.push(Later::One(index, call));
        }
    }

    /// Run a command of a plugin. Errors go to the player.
    pub(crate) fn plugin_command(&self, g: &mut TenantInner, eid: i32, index: usize, handler: u32, args: Vec<Option<ArgValue>>) {
        let Some(player) = g.players.get(&eid).map(super::values::player) else { return };
        let call = Call::Command { handler, player, args };
        let answer = self.call(g, index, &call, GAME_LIMIT);
        g.outcome = (matches!(answer, Some(Ok(_))), 1);
        match answer {
            None => self.cmd_failure(g, eid, Text::lit("This plugin is switched off")),
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                if matches!(e.code, ErrorCode::Unsupported | ErrorCode::Invalid) || e.message.ends_with("crashed") {
                    self.log_error(g, index, &call, &e);
                }
                self.cmd_failure(g, eid, Text::lit(e.message));
            }
        }
    }

    /// Run a command of a plugin for the console, and give back what it says to that.
    pub(crate) fn plugin_command_of_console(&self, g: &mut TenantInner, index: usize, handler: u32, args: Vec<Option<ArgValue>>) -> Vec<String> {
        if let Some(c) = &mut g.plugins {
            c.console = Some(Vec::new());
            c.awake_until = c.clock + CONSOLE_TICKS;
        }
        let player = Player { id: PlayerId::CONSOLE, name: "Console".into() };
        let call = Call::Command { handler, player, args };
        let answer = self.call(g, index, &call, GAME_LIMIT);
        let mut lines = g.plugins.as_mut().and_then(|c| c.console.take()).unwrap_or_default();
        match answer {
            None => lines.push("This plugin is switched off".into()),
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                if matches!(e.code, ErrorCode::Unsupported | ErrorCode::Invalid) || e.message.ends_with("crashed") {
                    self.log_error(g, index, &call, &e);
                }
                lines.push(e.message);
            }
        }
        lines
    }

    /// What a plugin proposes for one of its arguments.
    pub(crate) fn plugin_suggestions(
        &self, g: &mut TenantInner, eid: i32, index: usize, provider: u32, input: &str, previous: Vec<Option<ArgValue>>,
    ) -> Vec<Suggestion> {
        let Some(player) = g.players.get(&eid).map(super::values::player) else { return Vec::new() };
        let call = Call::Suggest { provider, player, input: input.into(), previous };
        let list = match self.call(g, index, &call, GAME_LIMIT) {
            Some(Ok(list)) => serde_json::from_value(list).unwrap_or_default(),
            Some(Err(e)) => {
                self.log_error(g, index, &call, &e);
                Vec::new()
            }
            None => Vec::new(),
        };
        crate::commands::typed::fitting(list, input)
    }

    /// One plugin calls what another one exports.
    pub(super) fn call_export(&self, g: &mut TenantInner, from: usize, plugin: &str, name: &str, input: Value) -> Result<Value, Error> {
        let instance = self.home.as_ref().map_or_else(String::new, |h| h.place().address());
        let installed = &g.plugins.as_ref().ok_or_else(|| gone("No plugins"))?.installed;
        let caller = &installed[from].plugin.config;
        let caller = Caller { plugin: caller.name.clone(), scope: caller.scope, instance };
        let index = exporter(installed.iter().map(|p| (&*p.plugin, &p.registration)), plugin, name)?;
        let call = Call::Export { name: name.into(), caller, input };
        match self.call(g, index, &call, GAME_LIMIT) {
            Some(answer) => answer,
            None => Err(Error::new(ErrorCode::Unavailable, format!("The plugin {plugin} is off, or waits for this call itself"))),
        }
    }

    pub(crate) fn plugin_player(g: &TenantInner, eid: i32) -> Option<Player> {
        g.players.get(&eid).map(super::values::player)
    }

    /// Lines about the plugins here, for `/plugins`.
    pub(crate) fn describe_plugins(&self, g: &TenantInner) -> Vec<Message> {
        let Some(home) = &self.home else { return Vec::new() };
        let place = home.place();
        let here: &[Installed] = g.plugins.as_ref().map_or(&[], |c| &c.installed);
        let off = home.layout.plugins.switched_off().into_iter().filter(|(at, _)| at.covers(Some(&place)));
        let mut off: Vec<String> = off.map(|(_, name)| name).collect();
        off.sort();
        off.dedup();
        if here.is_empty() && off.is_empty() {
            return vec!["No plugins reach this Instance".into()];
        }
        let line = |p: &Installed| {
            let state = match (&p.copy, p.off) {
                (_, true) => say!("{}", Warn("off, see the log")),
                (Some(copy), _) => say!("{}", Quiet(format!("{} KiB", copy.memory() >> 10))),
                _ => say!("{}", Quiet("busy")),
            };
            let (name, version) = (Name(&p.plugin.config.name), Detail(&p.registration.version));
            let scope = Quiet(format!("({:?}, ", p.plugin.config.scope));
            say!("{} {} {}{}{}", name, version, scope, state, Quiet(")")).row()
        };
        let head = count(here.len() + off.len(), "plugin", "plugins");
        let off = off.iter().map(|name| say!("{} {}", Name(name), Quiet("(switched off)")).row());
        [head].into_iter().chain(here.iter().map(line)).chain(off).collect()
    }
}

/// The plugin that has this name and exports this.
pub(super) fn exporter<'a>(
    mut all: impl Iterator<Item = (&'a Plugin, &'a Registration)>, plugin: &str, name: &str,
) -> Result<usize, Error> {
    let mut there = false;
    let found = all.position(|(p, r)| {
        let named = p.config.name == plugin;
        there |= named;
        named && r.exports.iter().any(|e| e == name)
    });
    found.ok_or_else(|| {
        gone(&if there { format!("The plugin {plugin} exports no {name}") } else { format!("No plugin {plugin} reaches this Instance") })
    })
}

//! Copies of plugins away from the game: for jobs, and to see whether a plugin works before it is used.
//!
//! A job runs in a fresh copy that only knows its input and how the Instance was when it was handed over. So it can
//! take its time without anybody waiting for it.

use super::copies::{SETUP_LIMIT, check, exporter, setup_message};
use super::engine::{Copy, Desk};
use super::serve::{anywhere, invalid, may_manage, ok, unavailable};
use super::{Frozen, Map, Plugin, Return, Set, gone};
use crate::instances::wait;
use crate::layout::{Layout, Routing};
use crate::permissions::{At, Place};
use atomic_plugin_api::{Call, Caller, Error, ErrorCode, InstanceName, PermissionSpec, Registration, Request, Route, Snapshot};
use parking_lot::{Condvar, Mutex};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Threads that work on jobs, however many plugins there are.
const WORKERS: usize = 2;
/// Jobs that can wait for a thread.
const WAITING: usize = 256;
const JOB_LIMIT: Duration = Duration::from_secs(30);
/// Somebody stands at the door until a router has an answer.
const ROUTER_LIMIT: Duration = Duration::from_secs(10);

struct Task {
    layout: Arc<Layout>,
    plugin: String,
    place: Place,
    name: String,
    input: Value,
    frozen: Frozen,
    back: Return,
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<VecDeque<Task>>,
    more: Condvar,
}

/// The threads for jobs. They begin with the first job and end with the server.
pub struct Pool {
    queue: Arc<Queue>,
    started: std::sync::Once,
}

impl Default for Pool {
    fn default() -> Self {
        Self { queue: Arc::default(), started: std::sync::Once::new() }
    }
}

impl Pool {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn submit(
        &self, layout: &Arc<Layout>, plugin: &str, place: &Place, name: String, input: Value, frozen: Frozen, back: Return,
    ) -> Result<(), Error> {
        self.started.call_once(|| {
            for i in 0..WORKERS {
                let queue = Arc::downgrade(&self.queue);
                let thread = std::thread::Builder::new().name(format!("atomic-plugin-{i}"));
                thread.spawn(move || work(&queue)).expect("failed to spawn a thread");
            }
        });
        let mut waiting = self.queue.waiting.lock();
        if waiting.len() >= WAITING {
            return Err(Error::new(ErrorCode::Busy, "Too many background jobs are waiting"));
        }
        waiting.push_back(Task { layout: layout.clone(), plugin: plugin.into(), place: place.clone(), name, input, frozen, back });
        self.queue.more.notify_one();
        Ok(())
    }
}

fn work(queue: &Weak<Queue>) {
    loop {
        let Some(queue) = queue.upgrade() else { return };
        let mut waiting = queue.waiting.lock();
        if waiting.is_empty() {
            queue.more.wait_for(&mut waiting, Duration::from_secs(1));
        }
        let Some(task) = waiting.pop_front() else { continue };
        drop(waiting);
        drop(queue);
        let set = task.layout.plugins.set();
        let result = match set.plugins.iter().position(|p| p.config.name == task.plugin && p.config.reaches(&task.place)) {
            Some(index) => Bench::new(&task.layout, &set, &task.place, task.frozen).run(index, &task.name, task.input),
            None => Err(gone("The plugin is gone")),
        };
        if let Err(e) = &result {
            tracing::error!(instance = task.place.address(), "[{}] job {}: {e}", task.plugin, task.name);
        }
        task.back.send(result);
    }
}

/// Copies that work together on one job: that of the plugin, and those of plugins it calls.
pub(super) struct Bench<'a> {
    layout: &'a Arc<Layout>,
    set: &'a Set,
    place: &'a Place,
    frozen: Frozen,
    copies: Vec<(usize, Option<Copy>, Registration)>,
    /// Only looks whether plugins work in this Network: nothing is stored.
    trial: Option<Map>,
    /// A setup runs. What it does to the game is done by the copy in the game, too, so here it only looks like it.
    setup: bool,
    pub(super) until: Instant,
}

struct AtBench<'a, 'b> {
    bench: &'a mut Bench<'b>,
    plugin: usize,
}

impl<'a> Bench<'a> {
    pub(super) fn new(layout: &'a Arc<Layout>, set: &'a Set, place: &'a Place, frozen: Frozen) -> Self {
        Self { layout, set, place, frozen, copies: Vec::new(), trial: None, setup: false, until: Instant::now() + JOB_LIMIT }
    }

    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    pub(super) fn start(&mut self, index: usize) -> Result<Registration, Error> {
        if let Some(c) = self.copies.iter().find(|c| c.0 == index) {
            return Ok(c.2.clone());
        }
        let plugin = self.set.plugins[index].clone();
        let failed = |e: String| Error::new(ErrorCode::Failed, e);
        let mut copy = plugin.module.start().map_err(failed)?;
        let message = setup_message(&plugin, self.place, true);
        let limit = SETUP_LIMIT.min(self.left());
        let before = std::mem::replace(&mut self.setup, true);
        let answer = copy.call(&mut AtBench { bench: self, plugin: index }, &message, limit);
        self.setup = before;
        let answer = answer.map_err(|c| failed(c.0))??;
        let registration: Registration = serde_json::from_value(answer)?;
        self.copies.push((index, Some(copy), registration.clone()));
        Ok(registration)
    }

    pub(super) fn call(&mut self, index: usize, call: &Call) -> Result<Value, Error> {
        self.start(index)?;
        let at = self.copies.iter().position(|c| c.0 == index).expect("just started");
        let name = &self.set.plugins[index].config.name;
        let mut copy = self.copies[at].1.take().ok_or_else(|| unavailable(format!("The plugin {name} waits for this call itself")))?;
        let message = serde_json::to_vec(call)?;
        let limit = self.left();
        let before = std::mem::replace(&mut self.setup, false);
        let answer = copy.call(&mut AtBench { bench: self, plugin: index }, &message, limit);
        self.setup = before;
        match answer {
            Ok(answer) => {
                self.copies[at].1 = Some(copy);
                answer
            }
            Err(crash) => Err(Error::new(ErrorCode::Failed, crash.0)),
        }
    }

    /// Let those that crashed begin anew when they are needed next.
    pub(super) fn sweep(&mut self) {
        self.copies.retain(|c| c.1.is_some());
    }

    fn run(&mut self, index: usize, name: &str, input: Value) -> Result<Value, Error> {
        self.call(index, &Call::Job { name: name.into(), input })
    }
}

impl Desk for AtBench<'_, '_> {
    fn serve(&mut self, request: Request) -> Result<Value, Error> {
        let bench = &mut *self.bench;
        let plugin = bench.set.plugins[self.plugin].clone();
        if let Some(answer) = anywhere(&plugin, bench.layout, bench.trial.as_ref(), bench.place, &request) {
            return answer;
        }
        let players = &bench.frozen.players;
        match request {
            Request::Stats => ok(bench.frozen.stats),
            Request::Players => {
                ok(players.iter().map(|p| atomic_plugin_api::Player { id: p.id, name: p.name.clone() }).collect::<Vec<_>>())
            }
            Request::Player { player } => ok(players.iter().find(|p| p.id == player).ok_or_else(|| gone("The player was not in this Instance"))?),
            Request::FindPlayer { name } => {
                let found = players.iter().find(|p| p.name.eq_ignore_ascii_case(&name));
                ok(found.map(|p| atomic_plugin_api::Player { id: p.id, name: p.name.clone() }))
            }
            Request::HasPermission { player, permission } => {
                ok(bench.layout.permissions.has(player.0, &permission, Some(bench.place)))
            }
            Request::Snapshot => {
                let instance = InstanceName { service: bench.place.service.clone(), instance: bench.place.instance.clone() };
                ok(Snapshot { instance, stats: bench.frozen.stats, players: players.clone() })
            }
            Request::Sleep { ms } => {
                std::thread::sleep(Duration::from_millis(ms).min(bench.left()));
                ok(())
            }
            Request::CheckEdit { pattern, mask } => crate::edits::check(pattern.as_deref(), mask.as_deref()).and_then(ok),
            Request::CreateInstance { .. } | Request::ResetInstance { .. } | Request::RetireInstance { .. } if bench.trial.is_some() => {
                Err(unavailable("The setup of a plugin cannot do that"))
            }
            Request::CreateInstance { new, now: true } => {
                may_manage(&plugin, &new.service)?;
                wait(|then| bench.layout.make_instance_aside(new, then), bench.left()).and_then(ok)
            }
            Request::ResetInstance { instance, now: true } => {
                may_manage(&plugin, &instance)?;
                wait(|then| bench.layout.reset_instance_aside(instance, then), bench.left()).and_then(ok)
            }
            Request::RetireInstance { instance, now: true } => {
                may_manage(&plugin, &instance)?;
                wait(|then| bench.layout.retire_instance_aside(instance, then), bench.left()).and_then(ok)
            }
            Request::StorageCommit { .. } if bench.trial.is_some() => ok(()),
            Request::StorageCommit { expect, write, memory } => ok(plugin.store(memory).commit(&expect, write)?),
            Request::CallExport { plugin: name, name: export, input } => {
                let mut there = Vec::new();
                for index in 0..bench.set.plugins.len() {
                    let other = &bench.set.plugins[index];
                    if other.config.name == name && other.config.reaches(bench.place) {
                        there.push((index, bench.start(index)?));
                    }
                }
                let found = exporter(there.iter().map(|(i, r)| (&*bench.set.plugins[*i], r)), &name, &export)?;
                let caller = Caller { plugin: plugin.config.name.clone(), scope: plugin.config.scope, instance: bench.place.address() };
                bench.call(there[found].0, &Call::Export { name: export, caller, input })
            }
            request if bench.setup && crate::scene::figures::is_one(&request) => crate::scene::figures::pretend(request),
            Request::WatchZone { .. } if bench.setup => ok(0),
            Request::UnwatchZone { .. } if bench.setup => ok(()),
            _ => Err(unavailable("A background job cannot touch the game. Do it with the result of the job")),
        }
    }
}

impl Layout {
    /// Run the setup of every plugin for every Instance it reaches, without any effect, and look whether all of it
    /// goes together in this Network. Gives back the permissions they have, each with its plugin.
    pub(crate) fn check_plugins(self: &Arc<Self>, set: &Set, map: &Map) -> Result<Vec<(String, PermissionSpec)>, String> {
        let mut permissions = Vec::new();
        let mut logins = std::collections::BTreeSet::new();
        let services = &map.structure.services;
        // What plugins made runs the same ones as the rest of its Service, so it is enough to look at that, unless
        // something is off there. A Service without Instances of its own stands for those it will get.
        let special = |p: &Place| set.plugins.iter().any(|plugin| plugin.config.off.iter().any(|at| *at == At::Instance(p.id.clone())));
        let configured = |p: &&Arc<Place>| {
            services.get(&p.service).and_then(|s| s.instances.get(&p.instance)).is_none_or(|i| i.made.is_none()) || special(p)
        };
        let empty = services.iter().filter(|(_, s)| s.instances.values().all(|i| i.made.is_some())).map(|(name, _)| Arc::new(nowhere(name)));
        for place in map.places.iter().filter(configured).cloned().chain(empty) {
            let place = &*place;
            let mut commands = Vec::new();
            for (index, plugin) in set.plugins.iter().enumerate().filter(|(_, p)| p.config.reaches(place)) {
                let bad = |e: String| format!("{} in {}: {e}", plugin.config.title(), place.address());
                let twice = |p: &&Arc<Plugin>| p.config.name == plugin.config.name && p.config.reaches(place);
                if set.plugins[..index].iter().any(|p| twice(&p)) {
                    return Err(bad("it is enabled twice for this Instance, at different scopes".into()));
                }
                let mut bench = Bench::new(self, set, place, Frozen::default());
                bench.trial = Some(map.clone());
                let registration = bench.start(index).map_err(|e| bad(e.message))?;
                check(index, &registration, &mut commands).map_err(bad)?;
                if registration.logins {
                    logins.insert(index);
                }
                permissions.extend(registration.permissions.into_iter().map(|p| (plugin.config.name.clone(), p)));
            }
            for name in set.plugins.iter().filter(|p| p.config.reaches(place)).flat_map(|p| &p.config.transfers) {
                let service = name.split('/').next().unwrap_or("");
                let known = map.structure.services.get(service).is_some_and(|s| name.split_once('/').is_none_or(|n| s.instances.contains_key(n.1)));
                if !known {
                    return Err(invalid(format!("transfers: there is no Service or Instance {name:?}")).message);
                }
            }
        }
        for (name, service) in services {
            let Routing::Plugin { plugin, handler } = &service.routing else { continue };
            let place = nowhere(name);
            let Some(index) = set.plugins.iter().position(|p| p.config.name == *plugin && p.config.reaches(&place)) else {
                return Err(format!("Service {name}: the plugin {plugin} is not enabled for this Service or the Network, so it cannot route players"));
            };
            let mut bench = Bench::new(self, set, &place, Frozen::default());
            bench.trial = Some(map.clone());
            let registration = bench.start(index).map_err(|e| format!("Service {name}: {}: {}", set.plugins[index].config.title(), e.message))?;
            if !registration.routers.contains(handler) {
                return Err(format!("Service {name}: the plugin {plugin} has no router {handler}. It has {:?}", registration.routers));
            }
        }
        let door = super::door::place(self.network, map);
        let mut deciding = Vec::new();
        for index in logins {
            let plugin = &set.plugins[index];
            if !plugin.config.reaches(&door) {
                let why = "it decides about logins, so it has to be enabled for the Service people join or the Network";
                return Err(format!("{}: {why}", plugin.config.title()));
            }
            let mut bench = Bench::new(self, set, &door, Frozen::default());
            bench.trial = Some(map.clone());
            if bench.start(index).map_err(|e| format!("{}: {}", plugin.config.title(), e.message))?.logins {
                deciding.push(index);
            }
        }
        let _ = set.logins.set(deciding);
        Ok(permissions)
    }

    /// Ask a plugin which Instance of its Service players go to.
    pub(crate) fn ask_router(self: &Arc<Self>, plugin: &str, handler: &str, ask: Route) -> Result<Option<String>, Error> {
        let (set, place) = (self.plugins.set(), nowhere(&ask.service));
        let index = set.plugins.iter().position(|p| p.config.name == plugin && p.config.reaches(&place)).ok_or_else(|| gone("The plugin is gone"))?;
        let mut bench = Bench::new(self, &set, &place, Frozen::default());
        bench.until = Instant::now() + ROUTER_LIMIT;
        Ok(serde_json::from_value(bench.call(index, &Call::Route { name: handler.into(), ask })?)?)
    }
}

/// For what a plugin does for a whole Service, which may have no Instance.
pub(super) fn nowhere(service: &str) -> Place {
    Place { id: String::new(), service: service.into(), instance: String::new() }
}

/// Look at a plugin without a server: whether it can be loaded at all and, with `setup`, what it registers.
pub fn examine(wasm: &[u8], name: &str, config: &Value, setup: bool) -> Result<Value, String> {
    use super::{PluginConfig, PluginHost, engine, storage::Storage};
    use crate::disk::Disk;
    use crate::permissions::Permissions;
    let engine = engine::Engine::new();
    let module = engine.load(wasm)?;
    if !setup {
        module.start()?;
        return Ok(Value::Null);
    }
    let folder = std::env::temp_dir().join(format!("atomic-plugin-{}", uuid::Uuid::new_v4()));
    let look = || {
        let disk = Arc::new(Disk::start().map_err(|e| e.to_string())?);
        let place = Place { id: "test.main".into(), service: "test".into(), instance: "main".into() };
        let permissions = Permissions::open(&folder, vec![place.clone()], false, disk.clone())?;
        let plugins = PluginHost::new(&folder, disk.clone());
        let layout = Layout::new(true, Default::default(), Default::default(), |_, _, _| Ok(()), permissions, plugins, None);
        let config = PluginConfig {
            name: name.into(),
            scope: atomic_plugin_api::Scope::Network,
            service: None,
            instance: None,
            file: Default::default(),
            config: config.clone(),
            off: Vec::new(),
            transfers: Vec::new(),
        };
        let storage = Arc::new(Storage::open(&folder.join("storage.jsonl"), disk)?);
        let set = Set { number: 1, plugins: vec![Arc::new(Plugin { config, module, storage, memory: Arc::new(Storage::in_memory()), files: Default::default(), print: 0, number: 1 })], logins: std::sync::OnceLock::new() };
        let layout = Arc::new(layout);
        let mut bench = Bench::new(&layout, &set, &place, Frozen::default());
        bench.trial = Some(layout.map());
        let registration = bench.start(0).map_err(|e| e.message)?;
        check(0, &registration, &mut Vec::new())?;
        serde_json::to_value(registration).map_err(|e| e.to_string())
    };
    let result = look();
    let _ = std::fs::remove_dir_all(&folder);
    result
}

//! Instances that plugins make while the server runs, out of a folder in `templates/`.
//!
//! They look like those of the configuration and are read like them, but live in folders of their own: `runtime/` for
//! those that end with the server, `state/managed/` for the others. All work with files happens on a thread beside the
//! game. Only the moment in which an Instance appears or is gone is one for everybody.

use crate::hypervisor::Hypervisor;
use crate::layout::{Instance, Layout, Structure, places};
use crate::permissions::{At, in_order};
use crate::scene::config::{HOLOGRAMS, NPCS};
use crate::template_maps;
use crate::tenant::TenantRuntime;
use crate::vanilla::datapacks::FOLDER as DATAPACKS;
use crate::worlds::config::FILE as WORLD;
use crate::worlds::load::MAPS;
use crate::worlds::make::rename;
use crate::worlds::save::{BLOCKS, STATE};
use atomic_plugin_api::{Error, ErrorCode, InstanceInfo, NewInstance};
use atomic_storage::AtomicStore;
use atomic_world::World;
use atomic_world::world_map::WorldMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Weak};
use std::time::Instant;

pub const TEMPLATES: &str = "templates";
/// Instances that end with the server.
pub const RUNTIME: &str = "runtime";
/// Instances that plugins made to stay.
pub const MANAGED: &str = "state/managed";
/// The configuration of an Instance.
pub const CONFIG: &str = "instance.toml";
/// What it is called once the Instance was taken away, so that nobody reads it again.
pub const RETIRED: &str = "instance.toml.retired";
/// Instances under way at the same time.
const AT_ONCE: usize = 64;
/// What the folder of an Instance is called while it is made, before its name.
const NEW: &str = ".new-";
/// The same once it is complete and takes the place of another one, which is on its way out.
const NEXT: &str = ".next-";

/// How an Instance came to be that is not from the configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub template: String,
    /// Whether it is still there after the server restarted.
    pub persistent: bool,
}

/// Reads the configuration of an Instance in a folder. With an id and a Template, it is written there first, out of the
/// file of the Template.
pub type OpenInstance = Box<dyn Fn(&Path, Option<(&str, &str)>, bool) -> Result<Instance, String> + Send + Sync>;

type Outcome<T> = Result<T, Error>;
/// Takes the result of something that was done beside the game.
pub(crate) type Then<T> = Box<dyn FnOnce(Outcome<T>) + Send>;

fn error<T>(code: ErrorCode, message: impl Into<String>) -> Outcome<T> {
    Err(Error::new(code, message))
}

fn failed(why: impl std::fmt::Display) -> Error {
    Error::failed(why.to_string())
}

/// A name nobody else can take meanwhile.
pub(crate) struct Taken {
    layout: Arc<Layout>,
    service: String,
    name: String,
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.layout.making.lock().remove(&(self.service.clone(), self.name.clone()));
    }
}

/// Threads at work on Instances.
static ASIDE: AtomicUsize = AtomicUsize::new(0);

/// Do something beside the game.
fn aside(work: impl FnOnce() + Send + 'static) {
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            ASIDE.fetch_sub(1, Ordering::Release);
        }
    }
    ASIDE.fetch_add(1, Ordering::Acquire);
    let done = Done;
    let run = move || {
        let _done = done;
        work();
    };
    if let Err(e) = std::thread::Builder::new().name("atomic-instance".into()).spawn(run) {
        tracing::error!("Could not start a thread to work on an Instance: {e}");
    }
}

/// Do something beside the game that a plugin asked for, unless it asks for too much.
fn begin<T: 'static>(then: Then<T>, work: impl FnOnce(Then<T>) + Send + 'static) {
    if ASIDE.load(Ordering::Acquire) >= AT_ONCE {
        return then(error(ErrorCode::Busy, format!("{AT_ONCE} Instances are under way already")));
    }
    aside(move || work(then));
}

/// Everything a new Instance has from its Template.
fn copy(root: &Path, template: &str, to: &Path) -> Result<(), String> {
    let from = root.join(TEMPLATES).join(template);
    if !from.is_dir() {
        return Err(format!("There is no Template {template:?} in {TEMPLATES}/"));
    }
    std::fs::create_dir_all(to.join("worlds")).map_err(failed_to(to))?;
    copy_all(&from.join(DATAPACKS), &to.join(DATAPACKS))?;
    let worlds = from.join("worlds");
    let entries = match std::fs::read_dir(&worlds) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(failed_to(&worlds)(e)),
    };
    for entry in entries {
        let folder = entry.map_err(failed_to(&worlds))?.path();
        let name = folder.file_name().and_then(|n| n.to_str()).filter(|n| World::valid_name(n));
        let Some(name) = name.filter(|_| folder.join(WORLD).is_file()) else { continue };
        let to = to.join("worlds").join(name);
        std::fs::create_dir_all(&to).map_err(failed_to(&to))?;
        for file in [WORLD, STATE, BLOCKS, NPCS, HOLOGRAMS] {
            match std::fs::copy(folder.join(file), to.join(file)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed_to(&folder.join(file))(e)),
                _ => {}
            }
        }
        for map in MAPS {
            template_maps::give(root, template, name, map, &to.join(map))?;
        }
    }
    Ok(())
}

/// A folder with everything in it but links. It does not have to be there.
fn copy_all(from: &Path, to: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(failed_to(from)(e)),
    };
    std::fs::create_dir_all(to).map_err(failed_to(to))?;
    for entry in entries {
        let entry = entry.map_err(failed_to(from))?;
        let (kind, to) = (entry.file_type().map_err(failed_to(from))?, to.join(entry.file_name()));
        if kind.is_dir() {
            copy_all(&entry.path(), &to)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &to).map_err(failed_to(&entry.path()))?;
        }
    }
    Ok(())
}

/// Windows refuses while a virus scanner looks at something in it.
fn remove(folder: &Path) {
    for last in [false, false, false, true] {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) if last => tracing::error!("{} is still there: {e}", folder.display()),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

fn folder_of(root: &Path, persistent: bool, service: &str, name: &str) -> PathBuf {
    root.join(if persistent { MANAGED } else { RUNTIME }).join(service).join(name)
}

/// The folders of Instances below `runtime/` or `state/managed/`, with their Service and name.
pub fn folders(root: &Path, persistent: bool) -> Vec<(String, String, PathBuf)> {
    let list = |folder: &Path| -> Vec<(String, PathBuf)> {
        let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let named = all.filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())));
        let mut named: Vec<_> = named.filter(|(name, path)| !name.starts_with('.') && path.is_dir()).collect();
        named.sort();
        named
    };
    let services = list(&root.join(if persistent { MANAGED } else { RUNTIME }));
    services
        .into_iter()
        .flat_map(|(service, path)| list(&path).into_iter().map(move |(name, path)| (service.clone(), name, path)))
        .collect()
}

/// Put a persistent Instance away that nobody can go to any more.
fn put_away(root: &Path, service: &str, name: &str, folder: &Path) -> Result<PathBuf, String> {
    let removed = root.join("state/removed/instances");
    std::fs::create_dir_all(&removed).map_err(failed_to(&removed))?;
    let first = format!("{service}.{name}-{}", crate::panel::now_epoch());
    let free =
        (0..).map(|n| removed.join(if n == 0 { first.clone() } else { format!("{first}-{n}") })).find(|p| !p.exists());
    let to = free.expect("unbounded candidates");
    rename(folder, &to)?;
    Ok(to)
}

fn failed_to(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// Before the server starts: Instances that ended with the last run go, and what was not finished then is finished.
/// Gives back the ids of those that are gone.
pub fn tidy(root: &Path) -> Vec<String> {
    let mut gone = Vec::new();
    for service in
        [RUNTIME, MANAGED].iter().flat_map(|f| std::fs::read_dir(root.join(f)).into_iter().flatten().flatten())
    {
        let all = std::fs::read_dir(service.path()).into_iter().flatten().flatten();
        for entry in all {
            let (path, name) = (entry.path(), entry.file_name());
            let Some(name) = name.to_str() else { continue };
            if name.starts_with(NEW) {
                remove(&path);
            } else if let Some(name) = name.strip_prefix(NEXT) {
                // The server ended in the middle of a reset. The new one counts once the old one is marked as gone.
                let old = path.with_file_name(name);
                if old.join(CONFIG).is_file() || path.starts_with(root.join(RUNTIME)) {
                    remove(&path);
                    continue;
                }
                let service = service.file_name();
                let service = service.to_string_lossy();
                let away = if old.exists() { put_away(root, &service, name, &old).map(drop) } else { Ok(()) };
                if let Err(why) = away.and_then(|()| rename(&path, &old)) {
                    tracing::error!("{service}/{name} could not be made anew. {why}");
                }
            }
        }
    }
    for (_, _, folder) in folders(root, false) {
        // Only what the server made itself.
        let text =
            [CONFIG, RETIRED].iter().find_map(|f| std::fs::read_to_string(folder.join(f)).ok()).unwrap_or_default();
        let table: Option<toml::Table> = text.parse().ok();
        let Some(id) =
            table.filter(|t| t.contains_key("template")).and_then(|t| Some(t.get("storage_id")?.as_str()?.to_string()))
        else {
            continue;
        };
        gone.push(id);
        remove(&folder);
    }
    for (service, name, folder) in folders(root, true) {
        if folder.join(RETIRED).is_file() && !folder.join(CONFIG).is_file() {
            if let Err(why) = put_away(root, &service, &name, &folder) {
                tracing::error!("{service}/{name} was taken away, but its folder is still there. {why}");
            }
        }
    }
    template_maps::tidy(root);
    gone
}

impl Layout {
    pub(crate) fn hypervisor(&self) -> Option<Arc<Hypervisor>> {
        self.server.get().and_then(Weak::upgrade)
    }

    /// Whether Instances are being made or taken away.
    pub fn is_making(&self) -> bool {
        ASIDE.load(Ordering::Acquire) > 0 || !self.making.lock().is_empty()
    }

    /// Take another list of Instances over. `loading` is held meanwhile.
    fn change(&self, how: impl FnOnce(&mut Structure)) {
        let mut structure = Structure::clone(&self.now());
        how(&mut structure);
        let all = in_order(places(&structure.services));
        // Nobody wakes an Instance in between that is not there any more.
        let _gate = self.gate.write();
        self.permissions.keep_places(all);
        self.put(Arc::new(structure));
    }

    fn describe(&self, service: &str, name: &str, instance: &Instance) -> InstanceInfo {
        let room = self.plugins.room(&instance.storage_id);
        InstanceInfo {
            service: service.into(),
            instance: name.into(),
            players: room.as_ref().map_or(0, |r| r.players.lock().len() as u32),
            max_players: u32::from(instance.max_players),
            awake: room.is_some(),
            template: instance.made.as_ref().map(|m| m.template.clone()),
        }
    }

    /// Whether an Instance can be made like this, and a name for it.
    pub(crate) fn plan_instance(self: &Arc<Self>, new: &NewInstance) -> Outcome<Taken> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if !self.network || self.open_instance.is_none() {
            return error(
                ErrorCode::Unavailable,
                "A single server cannot have more Instances. Turn it into a Network with `atomic-server upgrade`",
            );
        }
        let now = self.now();
        let Some(service) = now.services.get(&new.service) else {
            return error(ErrorCode::Gone, format!("There is no Service {}", new.service));
        };
        if !World::valid_name(&new.template) || !self.root.join(TEMPLATES).join(&new.template).is_dir() {
            return error(ErrorCode::Gone, format!("There is no Template {:?} in {TEMPLATES}/", new.template));
        }
        if let Some(name) = new.name.as_ref().filter(|n| !World::valid_name(n)) {
            return error(
                ErrorCode::Invalid,
                format!("{name:?} cannot be the name of an Instance. Use up to 32 lower case letters, digits, - and _"),
            );
        }
        let mut making = self.making.lock();
        let is_free = |making: &BTreeSet<(String, String)>, name: &str| {
            let folders =
                [folder_of(&self.root, false, &new.service, name), folder_of(&self.root, true, &new.service, name)];
            let own = self.root.join("services").join(&new.service).join("instances").join(name);
            !service.instances.contains_key(name)
                && !making.contains(&(new.service.clone(), name.into()))
                && !own.exists()
                && !folders.iter().any(|f| f.exists())
        };
        let name = match &new.name {
            Some(name) if is_free(&making, name) => name.clone(),
            Some(name) => {
                return error(ErrorCode::Invalid, format!("There is an Instance {}/{name} already", new.service));
            }
            None => {
                let short: String = new.template.chars().take(20).collect();
                let numbered = std::iter::repeat_with(|| format!("{short}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
                numbered.into_iter().find(|name| is_free(&making, name)).expect("unbounded candidates")
            }
        };
        making.insert((new.service.clone(), name.clone()));
        Ok(Taken { layout: self.clone(), service: new.service.clone(), name })
    }

    /// Make an Instance. Takes a moment, so not in the middle of the game.
    pub(crate) fn make_instance(&self, new: &NewInstance, taken: &Taken) -> Outcome<InstanceInfo> {
        let begun = Instant::now();
        let made = self.prepare_instance(new, taken).and_then(|temp| {
            self.show_instance(new, taken, &temp).inspect_err(|_| {
                remove(&temp);
                remove(&folder_of(&self.root, new.persistent, &taken.service, &taken.name));
            })
        });
        let instance = made.map_err(failed)?;
        let took = begun.elapsed().as_millis();
        tracing::info!("New Instance {} from the Template {} in {took} ms", taken.address(), new.template);
        Ok(self.describe(&taken.service, &taken.name, &instance))
    }

    /// Everything of a new Instance in a folder that nobody sees yet, or nothing at all.
    fn prepare_instance(&self, new: &NewInstance, taken: &Taken) -> Result<PathBuf, String> {
        let (service, name) = (&taken.service, &taken.name);
        let open = self.open_instance.as_ref().ok_or("There is no Network")?;
        let temp = folder_of(&self.root, new.persistent, service, name).with_file_name(format!("{NEW}{name}"));
        // Never the id of one that had this name before: nothing of it may come back.
        let id = format!("{service}.{name}.{:012x}", rand::random::<u64>() >> 16);
        remove(&temp);
        let done = copy(&self.root, &new.template, &temp);
        let done = done.and_then(|()| open(&temp, Some((&id, &new.template)), false));
        done.map(|_| temp.clone()).inspect_err(|_| remove(&temp))
    }

    /// Make an Instance part of the Network that is complete in another folder.
    fn show_instance(&self, new: &NewInstance, taken: &Taken, temp: &Path) -> Result<Arc<Instance>, String> {
        let (service, name) = (&taken.service, &taken.name);
        let open = self.open_instance.as_ref().ok_or("There is no Network")?;
        let folder = folder_of(&self.root, new.persistent, service, name);
        // `network reload` does not see the folder before it is part of the Network.
        let _one = self.plugins.loading.lock();
        let Some(private) = self.now().services.get(service).map(|s| s.private) else {
            return Err(format!("There is no Service {service} any more"));
        };
        rename(temp, &folder)?;
        let made = Some(Made { template: new.template.clone(), persistent: new.persistent });
        let instance = Arc::new(Instance { made, ..open(&folder, None, private)? });
        self.add_instance(taken, &instance);
        Ok(instance)
    }

    /// `loading` is held meanwhile.
    fn add_instance(&self, taken: &Taken, instance: &Arc<Instance>) {
        self.change(|s| {
            s.services.get_mut(&taken.service).map(|s| s.instances.insert(taken.name.clone(), instance.clone()));
        });
    }

    /// An Instance does not come back.
    fn forget_instance(&self, gone: &Instance) {
        let _one = self.plugins.loading.lock();
        self.plugins.forget_place(&At::Instance(gone.storage_id.clone()));
    }

    /// Whether this is an Instance that plugins may take away, and its name for as long as that lasts.
    pub(crate) fn plan_retirement(self: &Arc<Self>, address: &str) -> Outcome<(Taken, NewInstance)> {
        let now = self.now();
        let found = address
            .split_once('/')
            .and_then(|(service, name)| Some((service, name, now.services.get(service)?.instances.get(name)?)));
        let Some((service, name, instance)) = found else {
            return error(ErrorCode::Gone, format!("There is no Instance {address}"));
        };
        let Some(made) = &instance.made else {
            return error(
                ErrorCode::Forbidden,
                format!("{address} is in the configuration of the server, so plugins cannot take it away"),
            );
        };
        if !self.making.lock().insert((service.into(), name.into())) {
            return error(ErrorCode::Busy, format!("{address} is on its way already"));
        }
        let taken = Taken { layout: self.clone(), service: service.into(), name: name.into() };
        Ok((
            taken,
            NewInstance {
                service: service.into(),
                template: made.template.clone(),
                name: Some(name.into()),
                persistent: made.persistent,
            },
        ))
    }

    /// Take an Instance out of the Network, send its players away, and do away with its files once it sleeps. `next` is
    /// the folder of the one that comes instead.
    fn retire_instance(
        self: &Arc<Self>,
        taken: Taken,
        next: Option<PathBuf>,
        then: impl FnOnce(Taken, Result<Gone, String>) + Send + 'static,
    ) {
        let (service, name) = (taken.service.clone(), taken.name.clone());
        let one = self.plugins.loading.lock();
        let Some(instance) = self.now().services.get(&service).and_then(|s| s.instances.get(&name)).cloned() else {
            drop(one);
            return then(taken, Err(format!("There is no Instance {service}/{name} any more")));
        };
        let folder = instance.config.parent().map(Path::to_path_buf).unwrap_or_default();
        // A restart in the middle of this must not bring it back, but the next one if there is one.
        let ready = next.map_or(Ok(()), |from| rename(&from, &from.with_file_name(format!("{NEXT}{name}"))));
        if let Err(why) = ready.and_then(|()| rename(&instance.config, &folder.join(RETIRED))) {
            drop(one);
            return then(taken, Err(why));
        }
        self.change(|s| {
            s.services.get_mut(&service).map(|s| s.instances.remove(&name));
        });
        drop(one);
        let persistent = instance.made.as_ref().is_some_and(|m| m.persistent);
        let (layout, id, old) = (self.clone(), instance.storage_id.clone(), instance.clone());
        let clean = move || {
            if let Some(server) = layout.hypervisor() {
                server.saver.settle(AtomicStore::tenant_hash(&id));
                if !persistent {
                    let _ = server.store.delete_tenant(AtomicStore::tenant_hash(&id));
                }
            }
            layout.plugins.disk().catch_up();
            layout.plugins.forget_room(&id);
            let mut gone = Gone { instance: old, folder: folder.clone(), stuck: None };
            if persistent {
                match put_away(&layout.root, &taken.service, &taken.name, &folder) {
                    Ok(to) => {
                        let address = taken.address();
                        tracing::info!("{address} is gone. If somebody misses it, its folder is {}", to.display());
                        gone.folder = to;
                    }
                    Err(why) => gone.stuck = Some(why),
                }
            } else {
                remove(&folder);
                tracing::info!("{} is gone", taken.address());
            }
            WorldMap::forget(&folder);
            then(taken, Ok(gone));
        };
        let awake = self.hypervisor().and_then(|s| {
            s.active_tenants
                .get(&AtomicStore::tenant_hash(&instance.storage_id))
                .map(|t| (s.clone(), t.value().clone()))
        });
        match awake {
            Some((server, tenant)) => tenant.retire(&server, Box::new(move || aside(clean)), !persistent),
            None => clean(),
        }
    }

    /// Make one beside the game, and tell how it went.
    pub(crate) fn make_instance_aside(self: &Arc<Self>, new: NewInstance, then: Then<InstanceInfo>) {
        let layout = self.clone();
        begin(then, move |then| {
            then(layout.plan_instance(&new).and_then(|taken| layout.make_instance(&new, &taken)));
        });
    }

    pub(crate) fn retire_instance_aside(self: &Arc<Self>, address: String, then: Then<()>) {
        let layout = self.clone();
        begin(then, move |then| match layout.plan_retirement(&address) {
            Ok((taken, _)) => {
                let again = layout.clone();
                layout.retire_instance(taken, None, move |taken, result| {
                    let result = result.and_then(|gone| {
                        again.forget_instance(&gone.instance);
                        gone.stuck.map_or(Ok(()), Err)
                    });
                    drop(taken);
                    then(result.map_err(failed));
                });
            }
            Err(why) => then(Err(why)),
        });
    }

    /// Take one away and make it again, with the same address. The new one is complete before anything happens to the old
    /// one, which stays if there is a mistake in the Template.
    pub(crate) fn reset_instance_aside(self: &Arc<Self>, address: String, then: Then<InstanceInfo>) {
        let layout = self.clone();
        begin(then, move |then| match layout.plan_retirement(&address) {
            Ok((taken, new)) => {
                let begun = Instant::now();
                let temp = match layout.prepare_instance(&new, &taken) {
                    Ok(temp) => temp,
                    Err(why) => {
                        drop(taken);
                        return then(Err(failed(format!("{why}. {address} stays as it is"))));
                    }
                };
                let next = temp.with_file_name(format!("{NEXT}{}", taken.name));
                remove(&next);
                let again = layout.clone();
                layout.retire_instance(taken, Some(temp.clone()), move |taken, gone| {
                    let result = match gone {
                        Ok(gone) => again.replace_instance(&new, &taken, gone, &next),
                        Err(why) => {
                            remove(&temp);
                            remove(&next);
                            Err(why)
                        }
                    };
                    if result.is_ok() {
                        let took = begun.elapsed().as_millis();
                        tracing::info!("{address} is made anew from the Template {} in {took} ms", new.template);
                    }
                    drop(taken);
                    then(result.map_err(failed));
                });
            }
            Err(why) => then(Err(why)),
        });
    }
}

/// An Instance that was taken away.
struct Gone {
    instance: Arc<Instance>,
    /// Where its files are, if it is persistent.
    folder: PathBuf,
    /// Why its folder is still where it was.
    stuck: Option<String>,
}

impl Layout {
    /// The new one, in the folder `next`, takes the place of the old one. If it cannot, the old one is there again.
    fn replace_instance(
        &self,
        new: &NewInstance,
        taken: &Taken,
        old: Gone,
        next: &Path,
    ) -> Result<InstanceInfo, String> {
        let shown = old.stuck.clone().map_or(Ok(()), Err).and_then(|()| self.show_instance(new, taken, next));
        let why = match shown {
            Ok(instance) => {
                self.forget_instance(&old.instance);
                return Ok(self.describe(&taken.service, &taken.name, &instance));
            }
            Err(why) => why,
        };
        let address = taken.address();
        let home = old.instance.config.parent().unwrap_or(Path::new(""));
        let _one = self.plugins.loading.lock();
        if !new.persistent {
            remove(next);
            remove(home);
            return Err(format!("{why}. {address} is gone"));
        }
        if !self.now().services.contains_key(&taken.service) {
            remove(next);
            return Err(format!("{why}. The folder of {address} is {}", old.folder.display()));
        }
        let back = || -> Result<(), String> {
            if old.folder != home {
                // The new one may have come this far.
                remove(home);
                rename(&old.folder, home)?;
            }
            rename(&home.join(RETIRED), &old.instance.config)
        };
        if let Err(e) = back() {
            tracing::error!("{address} stays closed until the server starts again. {e}");
            return Err(format!("{why}. {address} stays closed until the server starts again: {e}"));
        }
        remove(next);
        self.add_instance(taken, &old.instance);
        Err(format!("{why}. {address} is as it was"))
    }
}

/// Wait for something that is done beside the game.
pub(crate) fn wait<T: Send + 'static>(start: impl FnOnce(Then<T>), at_most: std::time::Duration) -> Outcome<T> {
    let (tx, rx) = mpsc::channel();
    start(Box::new(move |result| drop(tx.send(result))));
    rx.recv_timeout(at_most).unwrap_or_else(|_| {
        error(ErrorCode::Unavailable, "This takes longer than there is time. It goes on without this copy")
    })
}

impl Taken {
    fn address(&self) -> String {
        format!("{}/{}", self.service, self.name)
    }
}

impl TenantRuntime {
    /// Its Instance is gone. Once everybody has left and it sleeps, `then` is called. With `discard`, nothing of it is saved
    /// any more.
    fn retire(&self, server: &Hypervisor, then: Box<dyn FnOnce() + Send>, discard: bool) {
        let Some(home) = &self.home else { return then() };
        *home.after.lock() = Some(then);
        home.discard.store(discard, Ordering::Relaxed);
        self.close(None);
        // It may have fallen asleep in this moment, without knowing of `then`.
        if !server.active_tenants.contains_key(&self.tenant_hash) {
            self.asleep();
        }
    }

    /// The Instance is not in memory any more.
    pub(crate) fn asleep(&self) {
        if let Some(then) = self.home.as_ref().and_then(|home| home.after.lock().take()) {
            then();
        }
    }

    /// Whether nothing of it has to be saved.
    pub(crate) fn is_discarded(&self) -> bool {
        self.home.as_ref().is_some_and(|home| home.discard.load(Ordering::Relaxed))
    }

    /// Whether it ends with the server.
    pub(crate) fn ends_with_the_server(&self) -> bool {
        self.home.as_ref().is_some_and(|home| home.instance().made.as_ref().is_some_and(|m| !m.persistent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_packs_come_along_from_a_template() {
        let root = std::env::temp_dir().join(format!("atomic-copy-{}", uuid::Uuid::new_v4()));
        let (from, to) = (root.join("template"), root.join("new"));
        let inner = Path::new("arena/data/arena/function");
        std::fs::create_dir_all(from.join(inner)).unwrap();
        std::fs::write(from.join(inner).join("start.mcfunction"), "say go").unwrap();
        copy_all(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join(inner).join("start.mcfunction")).unwrap(), "say go");
        copy_all(&root.join("none"), &root.join("nothing")).unwrap();
        assert!(!root.join("nothing").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}

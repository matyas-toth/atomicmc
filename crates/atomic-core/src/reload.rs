//! `network reload`: read all configuration files again while the server runs.
//!
//! Everything is read and checked first. Only then does anything change, all at once, and nobody can wake an Instance
//! in between. Instances that are awake take their new settings over between two ticks.

use crate::layout::{CommandSettings, Instance, Layout, Routing, Structure};
use crate::messages::{Detail, Message, Name, Quiet, joined, say, shown};
use crate::panel::tenant_root_dir;
use crate::permissions::{At, Place};
use crate::plugins::{Map, Plugin, Set};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::transfers::TransferRequest;
use crate::worlds::config::{SETTINGS, WorldConfig};
use crate::worlds::load::{Found, MAPS};
use crate::worlds::save::{BLOCKS, STATE};
use crate::worlds::places::SpawnPlace;
use atomic_protocol::packets::{encode_server_data, encode_system_chat_text};
use atomic_protocol::text::Text;
use atomic_world::World;
use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

const GAMEMODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];

/// Settings a command can change as well, where the file has another value than the server last knew of. Those are
/// edits of the owner. For everything else, what commands did stays.
#[derive(Clone, Copy, Default)]
struct Edits {
    difficulty: Option<u8>,
    whitelist: Option<bool>,
    gamemode: Option<u8>,
    spawn: Option<Option<SpawnPlace>>,
}

impl Edits {
    fn between(known: CommandSettings, file: CommandSettings, fixed_gamemode: bool) -> Self {
        fn edit<T: PartialEq>(known: T, file: T) -> Option<T> {
            (known != file).then_some(file)
        }
        Self {
            difficulty: edit(known.difficulty, file.difficulty),
            whitelist: edit(known.whitelist, file.whitelist),
            gamemode: edit(known.gamemode, file.gamemode).filter(|_| !fixed_gamemode),
            spawn: edit(known.spawn, file.spawn),
        }
    }

    fn apply(self, to: &mut CommandSettings) {
        to.difficulty = self.difficulty.unwrap_or(to.difficulty);
        to.whitelist = self.whitelist.unwrap_or(to.whitelist);
        to.gamemode = self.gamemode.unwrap_or(to.gamemode);
        to.spawn = self.spawn.unwrap_or(to.spawn);
    }
}

fn on(yes: bool) -> String {
    if yes { "on" } else { "off" }.into()
}

fn routing(r: &Routing) -> String {
    match r {
        Routing::Fixed(name) => format!("fixed to {name}"),
        Routing::FewestPlayers => "fewest_players".into(),
        Routing::Random => "random".into(),
        Routing::Plugin { plugin, handler } => format!("plugin {plugin}/{handler}"),
    }
}

/// `old → new`
fn became(old: impl std::fmt::Display, new: impl std::fmt::Display) -> Message {
    say!("{}{}", Quiet(format!("{old} → ")), Detail(new))
}

/// What is different about an Instance, as `setting old → new`.
fn differences(old: &Instance, new: &Instance, now: CommandSettings, edits: Edits) -> Vec<Message> {
    let mut then = now;
    edits.apply(&mut then);
    let (a, b) = (&old.settings, &new.settings);
    let quoted = |s: &str| format!("{s:?}");
    let named = |names: [&str; 4], i: u8| names[usize::from(i).min(3)].to_string();
    let seed = |s: Option<u64>| s.map_or("random".into(), |s| (s as i64).to_string());
    let spawn = |s: Option<SpawnPlace>| s.map_or("none".into(), |s| s.to_string());
    let level = |i: &Instance| format!("{:?}", i.level_type).to_lowercase();
    let settings = [
        ("motd", quoted(&old.motd), quoted(&new.motd)),
        ("max_players", old.max_players.to_string(), new.max_players.to_string()),
        ("gamemode", named(GAMEMODES, now.gamemode), named(GAMEMODES, then.gamemode)),
        ("difficulty", named(DIFFICULTIES, now.difficulty), named(DIFFICULTIES, then.difficulty)),
        ("view_distance", a.view_distance.to_string(), b.view_distance.to_string()),
        ("whitelist", on(now.whitelist), on(then.whitelist)),
        ("pvp", on(a.pvp), on(b.pvp)),
        ("hunger", on(a.hunger), on(b.hunger)),
        ("hardcore", on(a.hardcore), on(b.hardcore)),
        ("allow_flight", on(a.allow_flight), on(b.allow_flight)),
        ("spawn_monsters", on(a.spawn_monsters), on(b.spawn_monsters)),
        ("spawn_animals", on(a.spawn_animals), on(b.spawn_animals)),
        ("allow_nether", on(a.allow_nether), on(b.allow_nether)),
        ("spawn_protection", a.spawn_protection.to_string(), b.spawn_protection.to_string()),
        ("private", on(old.private), on(new.private)),
        ("chat_format", quoted(old.chat_format.source()), quoted(new.chat_format.source())),
        ("tab_format_top", quoted(old.tab_top.source()), quoted(new.tab_top.source())),
        ("tab_format_bottom", quoted(old.tab_bottom.source()), quoted(new.tab_bottom.source())),
        ("spawn", spawn(now.spawn), spawn(then.spawn)),
        ("always_spawn_on_join", on(old.always_spawn_on_join), on(new.always_spawn_on_join)),
        ("resolve_selectors_in_books", on(old.resolve_selectors_in_books), on(new.resolve_selectors_in_books)),
        ("log_commands", on(old.log_commands), on(new.log_commands)),
        ("log_chat", on(old.log_chat), on(new.log_chat)),
        ("seed", seed(old.seed), seed(new.seed)),
        ("level_type", level(old), level(new)),
    ];
    let features = a.features.all().into_iter().zip(b.features.all()).map(|((name, old), (_, new))| (name, on(old), on(new)));
    let changed = settings.into_iter().chain(features).filter(|(_, old, new)| old != new);
    changed
        .map(|(name, old, new)| {
            let note = match name {
                "seed" | "level_type" => " (only for a world that does not exist yet)",
                "hardcore" => " (players see it when they join again)",
                "feature_world_generation" => " (from the next time the Instance wakes up)",
                _ => "",
            };
            say!("{} {}{}", name, became(old, new), note)
        })
        .collect()
}

/// What is different about the Worlds beside the first one.
fn world_differences(new: &Instance) -> Vec<Message> {
    let mut lines = Vec::new();
    let known = new.known_worlds.lock();
    for (name, config) in &new.world_configs {
        let open = |c: &WorldConfig| if c.loaded { "" } else { ", which is not loaded" };
        let Some(was) = known.get(name) else {
            lines.push(say!("New World {}{}", Name(name), open(config)));
            continue;
        };
        if was == config {
            continue;
        }
        if was.loaded != config.loaded {
            lines.push(say!("World {} {}", Name(name), if config.loaded { "opens" } else { "closes" }));
        }
        if (was.level, was.entry, was.seed) != (config.level, config.entry, config.seed) {
            lines.push(say!("World {}: another type or seed. New chunks are made with it", Name(name)));
        }
        let own = |c: &WorldConfig, k: &str| c.own.get(k).unwrap_or("that of the Instance".into());
        for key in SETTINGS.into_iter().filter(|k| was.own.get(k) != config.own.get(k)) {
            lines.push(say!("World {}: {} {}", Name(name), key, became(own(was, key), own(config, key))));
        }
        if was.own.gamerules != config.own.gamerules {
            lines.push(say!("World {}: other game rules", Name(name)));
        }
        if was.spawn != config.spawn {
            lines.push(say!("World {}: another spawn", Name(name)));
        }
    }
    let gone = known.keys().filter(|name| !new.world_configs.contains_key(*name));
    lines.extend(gone.map(|name| say!("Removed World {}", Name(name))));
    lines
}

/// What is different about the plugins, and whether anything is.
fn plugin_differences(old: &Set, new: &Set) -> Vec<Message> {
    let key = |p: &Plugin| (p.config.name.clone(), p.config.scope, p.config.service.clone(), p.config.instance.clone());
    let find = |set: &Set, p: &Plugin| set.plugins.iter().find(|o| key(o) == key(p)).cloned();
    let mut lines = Vec::new();
    for p in &new.plugins {
        match find(old, p) {
            None => lines.push(say!("New {}", Name(p.config.title()))),
            Some(o) => {
                let mut what = Vec::new();
                if o.print != p.print {
                    what.push("another file");
                }
                if o.config.config != p.config.config || o.config.transfers != p.config.transfers {
                    what.push("other settings");
                }
                if o.config.off != p.config.off {
                    what.push("other places");
                }
                if !what.is_empty() {
                    lines.push(say!("The {} has {}", Name(p.config.title()), what.join(" and ")));
                }
            }
        }
    }
    let gone = old.plugins.iter().filter(|p| find(new, p).is_none());
    lines.extend(gone.map(|p| say!("Removed {}", Name(p.config.title()))));
    lines
}

/// Held while saves are moved.
static MOVING: Mutex<()> = Mutex::new(());

/// Move the saves of an Instance to another folder. Those that are there already are older: they are from before the
/// Instance got that folder.
pub(crate) fn bring_saves(id: &str, from: &Path, to: &Path) -> std::io::Result<()> {
    fn walk(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let to = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                walk(&entry.path(), &to)?;
            } else {
                std::fs::rename(entry.path(), to)?;
            }
        }
        std::fs::remove_dir(from)
    }
    // Two players may wake the same Instance at once. The second one finds everything done.
    let _one = MOVING.lock();
    let (old, new) = (tenant_root_dir(from, id), tenant_root_dir(to, id));
    if from == to || !old.is_dir() {
        return Ok(());
    }
    walk(&old, &new)?;
    // tenants, survival, worlds, the Instance, instances and the Service, as far as nothing else is in them.
    let _ = old.ancestors().skip(1).take(6).try_for_each(std::fs::remove_dir);
    Ok(())
}

/// Where the Worlds of an Instance are whose folder was taken away.
pub(crate) fn removed_worlds(removed: &Path, id: &str) -> PathBuf {
    removed.join("open").join(id)
}

/// Move what was saved of Worlds after their folder was taken away to where the Instance is now.
pub(crate) fn bring_worlds(from: &Path, to: &Path) {
    if from == to {
        return;
    }
    let _one = MOVING.lock();
    for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        // Only into Worlds that are there. A folder with the terrain stays where it is.
        if !to.join(crate::worlds::config::FILE).is_file() || MAPS.iter().any(|m| from.join(m).exists()) {
            continue;
        }
        for file in [STATE, BLOCKS] {
            if from.join(file).is_file() {
                if let Err(e) = std::fs::rename(from.join(file), to.join(file)) {
                    tracing::error!("What was saved last of the World {} is still in {}: {e}", entry.file_name().to_string_lossy(), from.display());
                }
            }
        }
        let _ = std::fs::remove_file(from.join(crate::worlds::config::FILE));
        let _ = std::fs::remove_dir(from);
    }
    let _ = std::fs::remove_dir(from);
}

fn bring_or_say(id: &str, from: &Path, to: &Path) {
    // On Windows a virus scanner can be in the way for a moment. What was moved before stays moved.
    for last in [false, false, true] {
        match bring_saves(id, from, to) {
            Ok(()) => return,
            Err(e) if last => tracing::error!("Some saves of {id} are still in {}: {e}", from.display()),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

/// Where an Instance of a Network is saved while its folder is not where it was, because somebody has moved it and the
/// server does not know yet where to. Whatever is there goes home before anything newer is saved there.
pub(crate) struct Away {
    pub instance: Arc<Instance>,
    /// See [`crate::hypervisor::Hypervisor::removed_dir`].
    pub removed: PathBuf,
}

impl Away {
    pub fn is_gone(&self) -> bool {
        self.instance.was_taken()
    }

    /// The folder nothing above which may be made: if it is not there, it was moved.
    pub fn top(&self) -> Option<&Path> {
        self.instance.config.parent()
    }

    /// Where to save what would belong into `home`.
    pub fn place(&self, id: &str, home: &Path) -> PathBuf {
        for _ in 0..3 {
            if self.is_gone() {
                break;
            }
            if bring_saves(id, &self.removed, home).is_ok() {
                return home.into();
            }
            // On Windows a virus scanner can be in the way for a moment.
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.removed.clone()
    }

    /// Where the Worlds beside the first one are saved meanwhile.
    pub fn worlds(&self, id: &str) -> PathBuf {
        removed_worlds(&self.removed, id)
    }

    /// Returns whether there was something to bring.
    pub fn bring_worlds(&self, id: &str) -> bool {
        let from = self.worlds(id);
        let any = from != self.instance.more_worlds && from.is_dir() && !self.is_gone();
        if any {
            bring_worlds(&from, &self.instance.more_worlds);
        }
        any
    }
}

impl Instance {
    /// Whether its folder is still where the configuration had it.
    pub(crate) fn is_there(&self) -> bool {
        std::fs::read_to_string(&self.config).is_ok_and(|text| text.contains(&self.storage_id))
    }

    /// Whether its folder was taken away. Something may have been saved to where it was since.
    fn was_taken(&self) -> bool {
        let Some(folder) = self.config.parent() else { return false };
        std::fs::read_dir(folder).map_or(true, |mut all| all.all(|e| e.is_ok_and(|e| e.file_name() == "worlds")))
    }
}

type Located<'a> = BTreeMap<&'a str, (&'a Arc<Instance>, Place)>;

/// Every Instance by its `storage_id`, with its names.
fn located(s: &Structure) -> Located<'_> {
    let all = s.services.iter().flat_map(|(service, s)| s.instances.iter().map(move |i| (service, i)));
    all.map(|(service, (name, i))| {
        let place = Place { id: i.storage_id.clone(), service: service.clone(), instance: name.clone() };
        (i.storage_id.as_str(), (i, place))
    })
    .collect()
}

impl Layout {
    /// Read all configuration again and take it over, or only say what would change.
    pub fn reload(self: &Arc<Self>, preview: bool) -> Vec<Message> {
        let lines = match self.try_reload(preview) {
            Err(why) => vec![say!("Nothing changed. {}", why).error()],
            Ok(changes) if changes.is_empty() => vec!["Nothing has changed in the files".into()],
            Ok(changes) => {
                let end = preview.then(|| say!("This was a preview. `/network reload` does it"));
                changes.into_iter().map(Message::row).chain(end).collect()
            }
        };
        if !preview {
            lines.iter().for_each(|line| tracing::info!("network reload: {}", line.plain()));
        }
        lines
    }

    fn try_reload(self: &Arc<Self>, preview: bool) -> Result<Vec<Message>, Message> {
        let _one = self.plugins.loading.lock();
        let source = self.source.as_ref().ok_or("There is no configuration to read again")?;
        let old = self.now();
        let before = located(&old);
        // Commands may write to the files while they are read. That does not make it an edit of the owner.
        let known: BTreeMap<&str, CommandSettings> = before.iter().map(|(id, i)| (*id, i.0.commanded.lock().written)).collect();

        // What plugins have saved is no edit either.
        self.plugins.disk().catch_up();
        let mut found = source(&Default::default())?;
        if found.network != self.network {
            return Err("A single server and a Network cannot turn into each other while the server runs. Restart it for that".into());
        }
        let mut edits: BTreeMap<String, Edits> = BTreeMap::new();
        for new in found.structure.services.values_mut().flat_map(|s| s.instances.values_mut()) {
            let Some((old, _)) = before.get(new.storage_id.as_str()) else { continue };
            let new = Arc::get_mut(new).ok_or("The configuration is in use already")?;
            let (file, fixed) = {
                let c = new.commanded.lock();
                (c.written, c.fixed_gamemode)
            };
            edits.insert(new.storage_id.clone(), Edits::between(known[new.storage_id.as_str()], file, fixed));
            new.commanded = old.commanded.clone();
            new.known_worlds = old.known_worlds.clone();
            new.known_scenes = old.known_scenes.clone();
        }
        let map = Map::of(Arc::new(found.structure));
        let new = map.structure.clone();
        let after = located(&new);
        let set = self.plugins.prepare(found.plugins)?;
        let permissions = self.check_plugins(&set, &map)?;
        let running = self.plugins.set();

        // ---- what is different ----
        let mut lines = Vec::new();
        if old.entry_service != new.entry_service {
            lines.push(say!("entry_service {}", became(&old.entry_service, &new.entry_service)));
        }
        if old.motd != new.motd {
            let motd = |m: &Option<String>| m.as_ref().map_or("that of the entry Instance".into(), |m| format!("{m:?}"));
            lines.push(say!("motd {}", became(motd(&old.motd), motd(&new.motd))));
        }
        if old.joins != new.joins {
            lines.push(say!("joins {}", became(old.joins, new.joins)));
        }
        let pack = |s: &Structure| s.pack.as_ref().map_or("none".into(), |p| p.to_string());
        if pack(&old) != pack(&new) {
            lines.push(say!("Resource pack {}", became(pack(&old), pack(&new))));
        }
        if old.skins != new.skins {
            lines.push(say!("skins {}", became(old.skins, new.skins)));
        }
        for (name, service) in &new.services {
            if let Some(o) = old.services.get(name).filter(|o| o.routing != service.routing) {
                lines.push(say!("{} routing {}", Name(format!("{name}:")), became(routing(&o.routing), routing(&service.routing))));
            }
        }
        let mut renamed_services = BTreeSet::new();
        for (id, (instance, place)) in &after {
            let address = place.address();
            let Some((was, old_place)) = before.get(id) else {
                lines.push(say!("New Instance {}", Name(address)));
                continue;
            };
            if old_place != place {
                lines.push(say!("{} is {} now", Name(old_place.address()), Name(&address)));
                if !new.services.contains_key(&old_place.service) {
                    renamed_services.insert((old_place.service.clone(), place.service.clone()));
                }
            }
            let now = was.commanded.lock().current;
            let different = differences(was, instance, now, edits[*id]).into_iter().chain(world_differences(instance)).chain(crate::scene::differences(instance));
            lines.extend(different.map(|d| say!("{} {}", Name(format!("{address}:")), d)));
        }
        for (id, (_, place)) in before.iter().filter(|(id, _)| !after.contains_key(*id)) {
            let players = self.plugins.room(id).map_or(0, |r| r.players.lock().len());
            let there = match players {
                0 => "Nobody is there".into(),
                1 => say!("1 player goes to {}", Name(&new.entry_service)),
                n => say!("{} players go to {}", n, Name(&new.entry_service)),
            };
            lines.push(say!("Removed Instance {}. {}. Its saves stay on the disk", Name(place.address()), there));
        }
        for (from, to) in renamed_services {
            let rules = self.permissions.counts_at(&At::Service(from.clone()));
            let stored = running.plugins.iter().any(|p| p.config.scope == atomic_plugin_api::Scope::Service && p.config.service.as_ref() == Some(&from));
            if rules || stored {
                let what = match (rules, stored) {
                    (true, true) => "Rules and stored data of plugins",
                    (true, false) => "Rules",
                    _ => "Stored data of plugins",
                };
                lines.push(say!("{} for the Service {} do not move to {}, because they belong to its name", what, Name(&from), Name(to)).warning());
            }
        }
        let plugins = plugin_differences(&running, &set);
        let same_places = map.places == self.permissions.all_places();
        let same_files = running.plugins.iter().map(|p| &p.config).eq(set.plugins.iter().map(|p| &p.config));
        // A plugin knows the names of its Instance from the start.
        let restart_plugins = !plugins.is_empty() || !same_files || !same_places && !set.plugins.is_empty();
        if !plugins.is_empty() {
            lines.extend(plugins);
            lines.push("All plugins start anew".into());
        }
        if !found.restart.is_empty() {
            lines.push(say!("Needs a restart of the server: {}", joined(found.restart.iter().map(Detail), ", ")).warning());
        }
        if preview {
            lines.extend((found.carry_over)(&self.permissions, true)?);
            return Ok(lines);
        }

        // ---- and now for real ----
        (found.settle)()?;
        {
            let _gate = self.gate.write();
            for (id, (instance, _)) in after.iter().filter(|(id, _)| before.contains_key(*id)) {
                let mut c = instance.commanded.lock();
                let e = edits[*id];
                let (mut current, mut written) = (c.current, c.written);
                e.apply(&mut current);
                e.apply(&mut written);
                (c.current, c.written) = (current, written);
                instance.known_worlds.lock().clone_from(&instance.world_configs);
                instance.known_scenes.lock().clone_from(&instance.scenes);
            }
            self.permissions.set_places(map.places.clone());
            self.put(new.clone());
            self.plugins.know(found.lists);
            if restart_plugins {
                self.permissions.declare(permissions);
                self.plugins.put(set);
            }
            let server = self.server.get().and_then(Weak::upgrade);
            let awake: Vec<Arc<TenantRuntime>> =
                server.iter().flat_map(|s| s.active_tenants.iter().map(|t| t.value().clone()).collect::<Vec<_>>()).collect();
            for tenant in &awake {
                match after.get(tenant.host.as_str()) {
                    Some((instance, place)) => {
                        let edits = edits.get(&tenant.host).copied().unwrap_or_default();
                        tenant.follow(instance, place, edits);
                    }
                    None => tenant.close(server.as_ref().map(|s| s.removed_dir())),
                }
            }
            if let Some(server) = &server {
                for (id, (was, _)) in before.iter().filter(|(id, _)| !awake.iter().any(|t| t.host == ***id)) {
                    let to = match after.get(id) {
                        Some((instance, _)) => instance.worlds.clone(),
                        None if was.was_taken() => server.removed_dir(),
                        None => continue,
                    };
                    server.saver.settle(atomic_storage::AtomicStore::tenant_hash(id));
                    bring_or_say(id, &was.worlds, &to);
                    // Nothing was written into the folders of the Worlds since it fell asleep, so they are complete where
                    // they are.
                }
            }
        }
        // What commands changed while a file was not where it was expected.
        for (instance, _) in after.values() {
            let current = instance.commanded.lock().current;
            self.keep_command_settings(instance, current);
        }
        match (found.carry_over)(&self.permissions, false) {
            Ok(more) => lines.extend(more),
            Err(why) => lines.push(say!("The lists of operators stay as they are. {}", why).warning()),
        }
        Ok(lines)
    }
}

fn tell(g: &TenantInner, packet: &bytes::Bytes) {
    for p in g.players.values() {
        let _ = p.tx.try_send(packet.clone());
    }
}

impl TenantRuntime {
    /// Take over the configuration as it is now.
    fn follow(&self, new: &Arc<Instance>, place: &Place, edits: Edits) {
        let Some(home) = &self.home else { return };
        let _live = atomic_world::source::Live::enter();
        let comp = self.compression();
        let g = &mut *self.inner.lock();
        let old = home.instance();
        home.closing.store(false, Ordering::Relaxed);
        if *home.place() != *place {
            home.room.rename(Arc::new(place.clone()));
        }
        *home.instance.write() = new.clone();
        if old.worlds != new.worlds {
            self.saver.0.settle(self.tenant_hash);
            bring_or_say(&self.host, &old.worlds, &new.worlds);
            bring_worlds(&old.more_worlds, &new.more_worlds);
            // The files are somewhere else, so everything goes there once.
            for r in &mut g.worlds.more {
                r.saved = u64::MAX;
                r.moved(&new.more_worlds.join(r.world.name()));
            }
            self.queue_save(g);
        }

        g.meta.max_players = new.max_players;
        if g.meta.motd != new.motd {
            g.meta.motd.clone_from(&new.motd);
            let packet = encode_server_data(&Text::lit(new.motd.clone()), comp);
            tell(g, &packet);
        }
        let (now, set) = (&mut g.settings, &new.settings);
        now.pvp = set.pvp;
        now.hunger = set.hunger;
        let hardcore = std::mem::replace(&mut now.hardcore, set.hardcore) != set.hardcore;
        now.allow_flight = set.allow_flight;
        now.spawn_monsters = set.spawn_monsters;
        now.spawn_animals = set.spawn_animals;
        now.allow_nether = set.allow_nether;
        now.spawn_protection = set.spawn_protection;
        self.follow_features(g, new.settings.features);
        let (now, set) = (&mut g.settings, &new.settings);
        if now.view_distance != set.view_distance {
            now.view_distance = set.view_distance;
            self.sync_view(g);
        }
        if hardcore {
            self.sync_difficulty(g);
        }

        if let Some(whitelist) = edits.whitelist {
            g.settings.whitelist_enabled = whitelist;
        }
        if let Some(gamemode) = edits.gamemode {
            g.meta.gamemode = gamemode;
        }
        if let Some(difficulty) = edits.difficulty {
            g.settings.difficulty = difficulty;
            self.sync_difficulty(g);
        }
        if let Some(spawn) = edits.spawn {
            g.settings.spawn = spawn;
        }
        g.access_dirty |= edits.whitelist.is_some() || edits.gamemode.is_some() || edits.difficulty.is_some() || edits.spawn.is_some();
        self.follow_worlds(g, new);
        self.follow_scenes(g);
        self.sync_tab(g);
    }

    /// Open, close and change the Worlds beside the first one as their files say.
    fn follow_worlds(&self, g: &mut TenantInner, new: &Instance) {
        let open: Vec<World> = g.worlds.more.iter().map(|r| r.world).collect();
        for world in open {
            let Some(old) = g.worlds.realm(world).map(|r| r.config.clone()) else { continue };
            match new.world_configs.get(world.name()).filter(|c| c.loaded) {
                Some(c) if (c.level, c.entry, c.seed) == (old.level, old.entry, old.seed) => self.apply_config(g, world, c.clone()),
                _ => self.close_world(g, world),
            }
        }
        for (name, _) in new.world_configs.iter().filter(|(_, c)| c.loaded) {
            let world = World::named(name);
            if g.worlds.has(world) {
                continue;
            }
            let folder = new.more_worlds.join(name);
            self.saver.0.forget(&folder);
            match Found::read(&folder, name, g.features().world_generation) {
                Ok(found) => self.add_world(g, found),
                Err(why) => tracing::error!("The World {name} stays closed. {why}"),
            }
        }
    }

    /// The configuration has this Instance no more. If its folder is gone, what is left to save goes to `removed` until
    /// the Instance comes back.
    pub(crate) fn close(&self, removed: Option<PathBuf>) {
        let Some(home) = &self.home else { return };
        if home.closing.swap(true, Ordering::Relaxed) {
            return;
        }
        let g = &mut *self.inner.lock();
        let closed = shown("instance", &say!("{} was closed", Name(home.place().address())));
        tell(g, &encode_system_chat_text(&closed, false, self.compression()));
        let was = home.instance();
        if let Some(worlds) = removed.filter(|_| was.was_taken()) {
            let more_worlds = removed_worlds(&worlds, &self.host);
            *home.instance.write() = Arc::new(Instance { worlds: worlds.clone(), more_worlds: more_worlds.clone(), ..(*was).clone() });
            self.saver.0.settle(self.tenant_hash);
            bring_or_say(&self.host, &was.worlds, &worlds);
            self.move_worlds(g, &more_worlds);
            self.queue_save(g);
        }
    }

    /// The folder of the Instance is gone, but its Worlds are still played in: they get folders for what is left to save.
    fn move_worlds(&self, g: &mut TenantInner, to: &Path) {
        for r in &mut g.worlds.more {
            let folder = to.join(r.world.name());
            let made = std::fs::create_dir_all(&folder).map_err(|e| e.to_string());
            if let Err(why) = made.and_then(|()| r.config.store(&folder.join(crate::worlds::config::FILE))) {
                tracing::error!("What is left of the World {} cannot be saved: {why}", r.world.name());
            }
            r.saved = u64::MAX;
        }
    }

    /// Send away everybody who is still in an Instance that closes.
    pub(crate) fn clear_out(&self, g: &TenantInner) {
        let Some(home) = self.home.as_ref().filter(|h| h.closing.load(Ordering::Relaxed)) else { return };
        let stays = |p: &&crate::tenant::ConnectedPlayer| p.control.as_ref().is_some_and(|c| !c.busy.load(Ordering::Acquire));
        for p in g.players.values().filter(stays) {
            let destination = home.layout.now().entry_service.clone();
            p.request_transfer(TransferRequest { destination, at: None, answer: None, closing: true });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_win_and_commands_stay_otherwise() {
        let s = |difficulty, whitelist, gamemode| CommandSettings { difficulty, whitelist, gamemode, spawn: None };
        // The file had 1, off and 0. A command made it hard, which the file has as well by now.
        let mut current = s(3, false, 0);
        let e = Edits::between(s(3, false, 0), s(3, true, 0), false);
        e.apply(&mut current);
        assert_eq!(current, s(3, true, 0));
        // The file could not be written, so it still says 1. That is no edit.
        let mut current = s(3, false, 0);
        Edits::between(s(1, false, 0), s(1, false, 0), false).apply(&mut current);
        assert_eq!(current, s(3, false, 0));
        // The game mode comes from the command line.
        let e = Edits::between(s(1, false, 2), s(1, false, 1), true);
        assert_eq!(e.gamemode, None);
    }

    #[test]
    fn saves_follow_a_renamed_folder() {
        let root = std::env::temp_dir().join(format!("atomic-reload-{}", uuid::Uuid::new_v4()));
        let (from, to) = (root.join("services/a/instances/x/worlds/survival"), root.join("services/a/instances/y/worlds/survival"));
        let write = |worlds: &Path, id: &str, text: &str| {
            let file = tenant_root_dir(worlds, id).join(".atomic/survival.json");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let read = |worlds: &Path, id: &str| std::fs::read_to_string(tenant_root_dir(worlds, id).join(".atomic/survival.json")).ok();
        write(&from, "a.x", "new");
        write(&to, "a.x", "old");
        bring_saves("a.x", &from, &to).unwrap();
        assert_eq!(read(&to, "a.x").as_deref(), Some("new"));
        assert!(!root.join("services/a/instances/x").exists());
        assert!(root.join("services/a/instances/y").exists());
        // Somebody else lives in the old folder by now.
        write(&from, "a.x", "newer");
        write(&from, "a.x.2", "other");
        bring_saves("a.x", &from, &to).unwrap();
        assert_eq!((read(&to, "a.x").as_deref(), read(&from, "a.x.2").as_deref()), (Some("newer"), Some("other")));
        std::fs::remove_dir_all(root).unwrap();
    }
}

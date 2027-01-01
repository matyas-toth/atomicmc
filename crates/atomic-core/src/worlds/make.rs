//! Making Worlds, and taking them away. Whatever takes long happens beside the game, in a folder that begins with a dot
//! until it is whole.

use super::config::{FILE, Spot, WorldConfig};
use super::load::{Found, MAPS};
use super::places::safe_place;
use super::save::{BLOCKS, STATE, WorldSave, WorldSnapshot};
use super::schematic::Schematic;
use super::vanilla;
use crate::features::{Settled, no_generation, terrain};
use crate::messages::{Message, Name, joined, say, shown};
use crate::tenant::{Home, TenantInner, TenantRuntime};
use atomic_protocol::packets::encode_system_chat_text;
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::source::{LevelType, WorldSource};
use atomic_world::world_map::WorldMap;
use atomic_world::{DimensionKind, World};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Weak};

/// Folders of the server where people put what Worlds are made of.
pub const SCHEMATICS: &str = "schematics";
pub const IMPORTS: &str = "imports";

/// Tells whoever gave a command how it goes on.
pub type Say = Arc<dyn Fn(Message) + Send + Sync>;

/// Who waits for a new World.
pub struct Tell {
    pub say: Say,
    /// A plugin that wants to go on.
    pub done: Option<Done>,
}

pub type Done = Box<dyn FnOnce(Result<atomic_plugin_api::WorldInfo, String>) + Send>;

impl From<Say> for Tell {
    fn from(say: Say) -> Self {
        Self { say, done: None }
    }
}

/// What a new World is made of.
pub enum New {
    Terrain(WorldConfig),
    /// A file in [`SCHEMATICS`].
    Schematic(String),
    /// A folder in [`IMPORTS`].
    Vanilla(String),
}

/// Folders of Worlds somebody is making right now.
static BUSY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct Busy(PathBuf);

impl Busy {
    fn with(folder: &Path) -> Option<Self> {
        BUSY.lock().insert(folder.to_owned()).then(|| Self(folder.to_owned()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.lock().remove(&self.0);
    }
}

/// Whether Worlds are being made anywhere.
pub fn busy() -> bool {
    !BUSY.lock().is_empty()
}

/// Whether a folder has a World of vanilla in it.
pub fn is_world(folder: &Path) -> bool {
    ["level.dat", "region", "DIM-1/region", "DIM1/region"].iter().any(|p| folder.join(p).exists())
}

/// A file below a folder of the server, and nowhere else.
pub(crate) fn below(root: &Path, folder: &str, name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if name.is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("{name:?} is not in {folder}/"));
    }
    let full = root.join(folder).join(path);
    if full.exists() { Ok(full) } else { Err(format!("There is no {name} in {}", root.join(folder).display())) }
}

fn said(e: std::io::Error, path: &Path) -> String {
    format!("{}: {e}", path.display())
}

/// Windows refuses to move a folder while something in it is read.
pub(crate) fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let mut left = 40;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(_) if left > 0 && from.exists() && !to.exists() => left -= 1,
            Err(e) => return Err(said(e, from)),
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// The same file in two folders; it never changes, so it need not be there twice.
pub(crate) fn link(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::hard_link(from, to).or_else(|_| std::fs::copy(from, to).map(drop)).map_err(|e| said(e, from))
}

/// Where players come into a World nobody has set a spawn for.
pub(super) fn find_spawn(config: &WorldConfig, world: World, source: Arc<WorldSource>) -> Option<Spot> {
    let from_file = source.has_map();
    if config.entry == DimensionKind::Overworld && !from_file {
        // As vanilla does it
        return Some(Spot::on(source.spawn()));
    }
    look_for_spawn(config, world, source, if from_file { 160 } else { 64 })
}

/// The terrain of a World that was just made in `folder`, where players come in.
fn fresh(config: &WorldConfig, folder: &Path, generates: bool) -> Arc<WorldSource> {
    let map = WorldMap::open(&folder.join(MAPS[config.entry as usize])).ok();
    let settled = (!generates).then(Settled::default);
    terrain(config.entry, config.seed, config.level, map.as_ref(), settled.as_ref())
}

/// Somewhere to stand, nearest to the middle.
fn look_for_spawn(config: &WorldConfig, world: World, source: Arc<WorldSource>, radius: i32) -> Option<Spot> {
    let w = TenantWorld::at(world.dimension(config.entry), source);
    let mut size = 0;
    // Small circles first: every column has to be there to be looked at.
    loop {
        if let Some(p) = safe_place(&w, BlockPos::new(0, 0, 0), size) {
            return Some(Spot::on(p));
        }
        if size >= radius {
            return None;
        }
        size = (size * 2 + 4).min(radius);
    }
}

/// Fill the folder of a new World. Gives back what is good to know about it.
fn build(root: &Path, folder: &Path, world: World, new: New, generates: bool) -> Result<Vec<Message>, String> {
    let (mut config, mut notes) = (WorldConfig::default(), Vec::new());
    match new {
        New::Terrain(c) => {
            config = c;
            if config.level == LevelType::Normal {
                config.spawn = find_spawn(&config, world, fresh(&config, folder, generates));
            }
        }
        New::Schematic(name) => {
            let s = Schematic::read(&below(root, SCHEMATICS, &name)?).map_err(|e| format!("{name}: {e}"))?;
            config.level = LevelType::Empty;
            let kind = config.entry;
            let corner = s.corner(kind).map_err(|e| format!("{name}: {e}"))?;
            s.write_map(kind, corner, &folder.join(MAPS[kind as usize]))?;
            let [w, h, l] = s.size;
            let found = look_for_spawn(&config, world, fresh(&config, folder, generates), (w.max(l) / 2).clamp(1, 160));
            config.spawn = Some(found.unwrap_or_else(|| {
                notes.push(say!("There is no safe place to stand in it, so players come in above it. `/world setspawn` sets a better one").warning());
                Spot::on(BlockPos::new(0, corner[1] + h, 0))
            }));
            notes.insert(0, say!("{} blocks, {} entities", Name(format!("{w} x {h} x {l}")), Name(s.entities())));
            notes.extend(unknown(&s.unknown));
            config.made_from = Some(name);
        }
        New::Vanilla(name) => {
            let done = vanilla::import(&below(root, IMPORTS, &name)?, folder).map_err(|e| format!("{name}: {e}"))?;
            config = done.config;
            config.made_from = Some(name);
            if config.spawn.is_none() {
                config.spawn = find_spawn(&config, world, fresh(&config, folder, generates));
            }
            let state = serde_json::to_vec(&done.save).map_err(|e| e.to_string())?;
            std::fs::write(folder.join(STATE), state).map_err(|e| said(e, folder))?;
            notes.extend(done.notes);
            notes.extend(unknown(&done.unknown));
        }
    }
    config.store(&folder.join(FILE))?;
    Ok(notes)
}

/// Blocks that were left out, the most frequent ones first.
fn unknown(all: &std::collections::BTreeMap<String, usize>) -> Option<Message> {
    let mut l: Vec<(&String, &usize)> = all.iter().collect();
    l.sort_by_key(|(name, n)| (std::cmp::Reverse(**n), (*name).clone()));
    let names = joined(l.iter().take(8).map(|(name, n)| Name(format!("{name} ({n})"))), ", ");
    let more = if l.len() > 8 { format!(" and {} more", l.len() - 8) } else { String::new() };
    (!l.is_empty()).then(|| say!("Left out, because this version does not have them: {}{}", names, more).warning())
}

impl TenantRuntime {
    fn check_new(&self, home: &Home, name: &str) -> Result<(PathBuf, Busy), Message> {
        if !World::valid_name(name) {
            return Err(say!("{} cannot be the name of a World. Use up to 32 lower case letters, digits, - and _", Name(name)));
        }
        let folder = home.instance().more_worlds.join(name);
        if name == World::FIRST_NAME || folder.exists() {
            return Err(say!("There is a World {} already", Name(name)));
        }
        let busy = Busy::with(&folder).ok_or_else(|| say!("Somebody is making {} already", Name(name)))?;
        Ok((folder, busy))
    }

    pub(crate) fn make_world(&self, g: &TenantInner, home: &Arc<Home>, name: &str, new: New, tell: Tell) -> Result<Vec<Message>, Message> {
        let generates = g.features().world_generation;
        if matches!(&new, New::Terrain(c) if c.level == LevelType::Normal && !generates) {
            return Err(no_generation());
        }
        let (folder, busy) = self.check_new(home, name)?;
        match &new {
            New::Schematic(file) => drop(below(&home.layout.root, SCHEMATICS, file)?),
            New::Vanilla(file) => drop(below(&home.layout.root, IMPORTS, file)?),
            New::Terrain(_) => {}
        }
        let begun = match &new {
            New::Terrain(c) => say!("Making {} ({}) …", Name(name), c.type_name()),
            New::Schematic(file) => say!("Making {} out of {} …", Name(name), Name(file)),
            New::Vanilla(file) => say!("Importing {} as {}. This can take some minutes …", Name(file), Name(name)),
        };
        let root = home.layout.root.clone();
        self.finish_later(home, name, folder, busy, (tell, generates), move |temp, world| build(&root, temp, world, new, generates));
        Ok(vec![begun])
    }

    /// Make a World in a folder of its own beside the game, and open it once it is done.
    fn finish_later(
        &self, home: &Arc<Home>, name: &str, folder: PathBuf, busy: Busy, (tell, generates): (Tell, bool),
        work: impl FnOnce(&Path, World) -> Result<Vec<Message>, String> + Send + 'static,
    ) {
        let (layout, id, name, hash) = (home.layout.clone(), self.host.clone(), name.to_string(), self.tenant_hash);
        let run = move || {
            let _busy = busy;
            let temp = folder.with_file_name(format!(".new-{name}"));
            let world = World::named(&name);
            let work = || {
                let _ = std::fs::remove_dir_all(&temp);
                std::fs::create_dir_all(&temp).map_err(|e| said(e, &temp))?;
                let notes = work(&temp, world)?;
                // The Instance may have fallen asleep meanwhile, and nobody wakes it in the middle of this.
                let _gate = layout.gate.write();
                rename(&temp, &folder)?;
                let server = layout.server.get().and_then(Weak::upgrade);
                let awake = server.and_then(|s| s.active_tenants.get(&hash).map(|t| t.value().clone())).filter(|t| t.host == id);
                let found = Found::read(&folder, &name, generates)?;
                let info = awake.map(|t| {
                    let g = &mut *t.inner.lock();
                    t.know_world(world, Some(found.config.clone()));
                    t.add_world(g, found);
                    crate::plugins::values::world_info(g, world)
                });
                Ok((notes, info))
            };
            let Tell { say, done } = tell;
            type Made = (Vec<Message>, Option<atomic_plugin_api::WorldInfo>);
            let result: Result<Made, String> =
                catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("something in it cannot be read".into()));
            match result {
                Ok((notes, info)) => {
                    say(say!("{} is ready. Go there with `/world tp {}`", Name(&name), &name));
                    notes.into_iter().for_each(|line| say(line.row()));
                    tracing::info!("New World {name} in {}", folder.display());
                    if let Some(done) = done {
                        done(info.ok_or("The Instance fell asleep".into()));
                    }
                }
                Err(why) => {
                    let _ = std::fs::remove_dir_all(&temp);
                    say(say!("There is no World {}, because this went wrong: {}", Name(&name), &why).error());
                    if let Some(done) = done {
                        done(Err(why));
                    }
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("atomic-world".into()).stack_size(8 << 20).spawn(run) {
            tracing::error!("Could not start a thread to make a World: {e}");
        }
    }

    pub(crate) fn clone_world(&self, g: &mut TenantInner, home: &Arc<Home>, from: World, name: &str, tell: Tell) -> Result<Vec<Message>, Message> {
        let (folder, busy) = self.check_new(home, name)?;
        let source = home.instance().more_worlds.join(from.name());
        let begun = vec![say!("Copying {} to {} …", Name(from.name()), Name(name))];
        self.finish_scenes();
        let scenes = self.scene_folder(from).into_iter().flat_map(|f| [crate::scene::config::NPCS, crate::scene::config::HOLOGRAMS].map(|n| (n, std::fs::read(f.join(n)).ok())));
        let scenes: Vec<_> = scenes.collect();
        let tell = (tell, g.features().world_generation);
        if !from.is_first() {
            // Everything that counts is in the files then.
            self.queue_save(g);
            self.saver.0.settle(self.tenant_hash);
            // They change again as soon as the next save comes, so they are copied at once. The terrain never does.
            let files = [FILE, STATE, BLOCKS].map(|f| (f, std::fs::read(source.join(f)).ok()));
            let files = files.into_iter().chain(scenes);
            self.finish_later(home, name, folder, busy, tell, move |temp, _| {
                for (file, bytes) in files {
                    if let Some(bytes) = bytes {
                        std::fs::write(temp.join(file), bytes).map_err(|e| said(e, temp))?;
                    }
                }
                for map in MAPS.iter().map(|m| source.join(m)).filter(|m| m.exists()) {
                    link(&map, &temp.join(map.file_name().unwrap_or_default()))?;
                }
                Ok(Vec::new())
            });
            return Ok(begun);
        }
        let spawn = g.world_spawn.map(|s| Spot { yaw: s.3, ..Spot::on(BlockPos::new(s.0, s.1, s.2)) });
        let config = WorldConfig { level: g.worlds.first.source.level, seed: g.meta.seed, spawn, ..WorldConfig::default() };
        let own = [Some(&g.worlds.first), g.worlds.nether.as_deref(), g.worlds.end.as_deref()];
        let rest = WorldSave {
            day_time: g.meta.time_of_day,
            weather: g.state.weather,
            border: g.state.border,
            fight: g.state.fight.clone(),
            populated: g.populated.save(from),
            land: g.worlds.settled.as_ref().map(Settled::rows),
            time_chosen: g.state.time_chosen,
            painted: crate::vanilla::cmd_more::keep_painted(own.into_iter().flatten()),
            running: g.running(from),
            ..WorldSave::default()
        };
        let blocks = own.map(super::save::Changes::of);
        let entities = crate::vanilla::persist::snapshot_entities(g, g.entity_views(), |w| w == from).into_iter().map(|e| e.1).collect();
        let block_entities = g.block_entities.snapshot(|w| w == from);
        let extra: Vec<_> = g.block_entity_extra.iter().map(|(k, c)| (*k, c.clone())).collect();
        self.finish_later(home, name, folder, busy, tell, move |temp, _| {
            config.store(&temp.join(FILE))?;
            let extra: Vec<_> = extra.into_iter().map(|(k, c)| (k, crate::vanilla::nbt::to_snbt(&crate::vanilla::nbt::Tag::Compound(c)))).collect();
            let snapshot = WorldSnapshot { world: from, folder: temp.to_owned(), entities, blocks: Some(blocks), rest };
            snapshot.write(&block_entities, &extra, &mut 0, None).map_err(|e| said(e, temp))?;
            for (file, bytes) in scenes {
                if let Some(bytes) = bytes {
                    std::fs::write(temp.join(file), bytes).map_err(|e| said(e, temp))?;
                }
            }
            Ok(Vec::new())
        });
        Ok(begun)
    }

    /// Send everybody out of a World, save it and take it out of the game.
    pub(crate) fn close_world(&self, g: &mut TenantInner, world: World) {
        if world.is_first() || !g.worlds.has(world) {
            return;
        }
        let to = g.instance_spawn().filter(|s| s.dim.world != world).unwrap_or_else(|| g.arrival(World::FIRST));
        let there: Vec<i32> = g.players.values().filter(|p| p.dimension.world == world).map(|p| p.entity_id).collect();
        let closed = shown("world", &say!("{} was closed", Name(world.name())));
        let packet = encode_system_chat_text(&closed, false, self.compression());
        for eid in there {
            self.send_to(g, eid, to);
            if let Some(p) = g.players.get(&eid) {
                let _ = p.tx.try_send(packet.clone());
            }
        }
        self.queue_save(g);
        self.saver.0.settle(self.tenant_hash);
        self.finish_scenes();
        self.drop_world(g, world);
    }

    pub(crate) fn load_world(&self, g: &mut TenantInner, home: &Home, world: World) -> Result<(), String> {
        let folder = home.instance().more_worlds.join(world.name());
        self.saver.0.forget(&folder);
        let mut found = Found::read(&folder, world.name(), g.features().world_generation)?;
        if !found.config.loaded {
            found.config.loaded = true;
            found.config.store(&folder.join(FILE))?;
        }
        self.know_world(world, Some(found.config.clone()));
        self.add_world(g, found);
        Ok(())
    }

    /// A folder for what is taken out of a World, which nobody needs any more but might miss.
    fn put_away(&self, home: &Home, world: World) -> Result<PathBuf, String> {
        let folder = home.layout.root.join("state/removed/worlds").join(&self.host);
        std::fs::create_dir_all(&folder).map_err(|e| said(e, &folder))?;
        let now = crate::panel::now_epoch();
        let free = (0..).map(|n| folder.join(if n == 0 { format!("{}-{now}", world.name()) } else { format!("{}-{now}-{n}", world.name()) }));
        Ok(free.into_iter().find(|p| !p.exists()).unwrap_or(folder))
    }

    pub(crate) fn reset_world(&self, g: &mut TenantInner, home: &Home, world: World) -> Result<Vec<Message>, Message> {
        self.close_world(g, world);
        let folder = home.instance().more_worlds.join(world.name());
        let to = self.put_away(home, world)?;
        let mut moved = false;
        for file in [STATE, BLOCKS].into_iter().filter(|f| folder.join(f).exists()) {
            std::fs::create_dir_all(&to).map_err(|e| said(e, &to))?;
            rename(&folder.join(file), &to.join(file))?;
            moved = true;
        }
        self.load_world(g, home, world)?;
        let kept = moved.then(|| say!(". What it was is in {}", Name(to.display())));
        Ok(vec![say!("{} is as new{}", Name(world.name()), kept)])
    }

    pub(crate) fn delete_world(&self, g: &mut TenantInner, home: &Home, world: World) -> Result<Vec<Message>, Message> {
        self.close_world(g, world);
        let folder = home.instance().more_worlds.join(world.name());
        self.saver.0.forget(&folder);
        let to = self.put_away(home, world)?;
        if let Err(why) = rename(&folder, &to) {
            // It stays as it was.
            let _ = self.load_world(g, home, world);
            return Err(say!("{} is still there: {}", Name(world.name()), why));
        }
        self.know_world(world, None);
        self.end_figures_in(g, world);
        g.end_zones_in(world);
        g.scene.forget_world(world);
        let mut said = vec![say!("{} is gone. If somebody misses it, its folder is {}", Name(world.name()), Name(to.display()))];
        if g.settings.spawn.is_some_and(|s| s.dim.world == world) {
            g.settings.spawn = None;
            g.access_dirty = true;
            said.push(Message::from("The spawn of the Instance was there, so it has none any more").row().warning());
        }
        Ok(said)
    }
}

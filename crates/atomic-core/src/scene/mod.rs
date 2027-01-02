//! NPCs and holograms: what stands in a World and is not part of the game.
//!
//! They are packets and nothing else. The game does not know them as entities, so they are never ticked, moved, hurt or
//! saved with a chunk, and an Instance without any does not spend time on them. Each World has its own in `npcs.toml`
//! and `holograms.toml` in its folder.

pub mod clicks;
pub mod commands;
pub mod config;
pub mod figures;
pub mod image;
pub mod rig;
pub mod show;
pub mod skins;
pub mod words;

use crate::disk::waiting;
use crate::layout::Instance;
use crate::looks::Facts;
use crate::messages::{self, Message, say};
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::encode_player_info_remove;
use atomic_protocol::types::build_packet;
use atomic_world::{ChunkPos, Dimension, World};
use bytes::Bytes;
use config::{HOLOGRAMS, Hologram, NPCS, Npc};
use rustc_hash::FxHashMap;
use show::Thing;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use uuid::Uuid;
use words::{See, Values};

/// Ticks between two looks at what is near a player.
const LOOK_AROUND: u64 = 5;
/// Ticks after which a client knows the skin of an NPC by itself.
const LEARN: u64 = 60;
/// How much farther away something has to be to go than to come, so that nothing flickers.
const SLACK: f64 = 2.0;
/// Clients refuse more packets than this in one go.
const BUNDLE: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sort {
    Npc,
    Hologram,
}

/// What something is called: its World, and its name there.
pub type Name = (World, Sort, String);

/// A file with NPCs or holograms.
pub struct Shelf<T> {
    pub all: BTreeMap<String, T>,
    /// What the file says, with the comments of its owner.
    text: String,
    /// Why it cannot be read. Nothing is written over it then.
    broken: Option<String>,
}

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self { all: BTreeMap::new(), text: String::new(), broken: None }
    }
}

/// Everything of this kind in a World.
#[derive(Default)]
pub struct Folder {
    pub npcs: Shelf<Npc>,
    pub holograms: Shelf<Hologram>,
}

/// Where something is, for quick looks.
struct Place {
    key: u32,
    at: [f64; 3],
    range: f64,
    chunk: ChunkPos,
}

#[derive(Default)]
pub struct Scene {
    pub worlds: BTreeMap<World, Folder>,
    things: FxHashMap<u32, Thing>,
    names: FxHashMap<Name, u32>,
    places: FxHashMap<Dimension, Vec<Place>>,
    entities: FxHashMap<i32, u32>,
    /// Those that turn their head or have a text that changes.
    busy: Vec<u32>,
    last: u32,
    /// Somebody changed something, so everybody looks again.
    changed: bool,
    clicks: clicks::Clicks,
    /// What plugins show, by its number.
    own: FxHashMap<u64, figures::Own>,
    /// When some of that is over: tick and number.
    ends: BTreeSet<(u64, u64)>,
    /// The NPC somebody works with. The console has no id.
    chosen: FxHashMap<Option<Uuid>, (World, String)>,
}

/// What a client knows of a [`Thing`].
struct Shown {
    key: u32,
    page: usize,
    ids: Arc<[i32]>,
    /// What tells its texts from others.
    texts: Vec<u64>,
    turn: show::Turn,
}

/// What a client knows of all this.
#[derive(Default)]
pub struct Viewer {
    /// By key.
    shown: Vec<Shown>,
    /// Pages that were turned, also of holograms out of sight.
    pages: Vec<(u32, usize)>,
    /// Teams that were told, a bit for each color.
    teams: u32,
    /// Profiles that are only needed until the client has made the NPC.
    profiles: Vec<(u64, u32, Uuid)>,
    /// The client has forgotten every entity.
    pub gone: bool,
    clicked: Option<(i32, std::time::Instant)>,
}

/// NPCs and holograms have the same commands and files, but not the same shelf.
pub trait Kept: config::Entry {
    const SORT: Sort;
    /// With an article.
    const TITLE: &'static str;
    fn shelf(f: &Folder) -> &Shelf<Self>;
    fn shelf_mut(f: &mut Folder) -> &mut Shelf<Self>;
}

impl Kept for Npc {
    const SORT: Sort = Sort::Npc;
    const TITLE: &'static str = "NPC";
    fn shelf(f: &Folder) -> &Shelf<Self> {
        &f.npcs
    }
    fn shelf_mut(f: &mut Folder) -> &mut Shelf<Self> {
        &mut f.npcs
    }
}

impl Kept for Hologram {
    const SORT: Sort = Sort::Hologram;
    const TITLE: &'static str = "hologram";
    fn shelf(f: &Folder) -> &Shelf<Self> {
        &f.holograms
    }
    fn shelf_mut(f: &mut Folder) -> &mut Shelf<Self> {
        &mut f.holograms
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn read_shelf<T: config::Entry>(folder: &Path) -> Shelf<T> {
    let path = folder.join(T::FILE);
    let text = match waiting(|| read_text(&path)) {
        Ok(text) => text,
        Err(why) => return Shelf { broken: Some(why), ..Shelf::default() },
    };
    match config::read(&text) {
        Ok(all) => Shelf { all, text, broken: None },
        Err(why) => Shelf { broken: Some(format!("{}: {why}", path.display())), text, ..Shelf::default() },
    }
}

/// The text of every file, by World and name such as `farms/npcs.toml`. Fails when one of them has a mistake.
pub fn read_all(
    first: &Path,
    more: &Path,
    worlds: impl Iterator<Item = String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let folders = worlds.map(|name| (more.join(&name), name));
    for (folder, name) in std::iter::once((first.to_path_buf(), World::FIRST_NAME.to_string())).chain(folders) {
        for file in [NPCS, HOLOGRAMS] {
            let path = folder.join(file);
            let text = read_text(&path)?;
            let checked = if file == NPCS {
                config::read::<Npc>(&text).map(drop)
            } else {
                config::read::<Hologram>(&text).map(drop)
            };
            checked.map_err(|why| format!("{}: {why}", path.display()))?;
            if !text.is_empty() {
                out.insert(format!("{name}/{file}"), text);
            }
        }
    }
    Ok(out)
}

/// What `network reload` would change.
pub(crate) fn differences(new: &Instance) -> Vec<Message> {
    let known = new.known_scenes.lock();
    let names: std::collections::BTreeSet<&String> = known.keys().chain(new.scenes.keys()).collect();
    let changed = names.into_iter().filter(|n| known.get(*n) != new.scenes.get(*n));
    changed.map(|n| say!("Changed {}", messages::Name(n))).collect()
}

impl Scene {
    pub fn is_idle(&self) -> bool {
        self.things.is_empty() && !self.changed && self.clicks.is_idle() && self.ends.is_empty()
    }

    fn next_key(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1);
        self.last
    }

    /// Send its texts again where they are different by now.
    fn freshen(&mut self, key: u32) {
        let Some(t) = self.things.get_mut(&key).filter(|t| !t.fresh) else { return };
        t.fresh = true;
        if !t.is_busy() {
            self.busy.push(key);
        }
    }

    /// Whether a player may see something, apart from how far away it is.
    fn may_see(&self, g: &TenantInner, p: &ConnectedPlayer, key: u32) -> bool {
        let Some(t) = self.things.get(&key) else { return false };
        t.own.and_then(|id| self.own.get(&id)).is_none_or(|o| o.sees(&p.uuid))
            && t.common.permission.as_ref().is_none_or(|need| g.allows(p.entity_id, need))
    }

    fn remove(&mut self, key: u32) {
        let Some(t) = self.things.remove(&key) else { return };
        for id in t.clickable() {
            self.entities.remove(&id);
        }
        self.busy.retain(|k| *k != key);
        if let Some(l) = self.places.get_mut(&t.dim) {
            l.retain(|p| p.key != key);
        }
        self.clicks.forget(key);
        self.changed = true;
    }

    fn add(&mut self, t: Thing) {
        let [x, _, z] = t.at;
        let place = Place {
            key: t.key,
            at: t.at,
            range: t.common.view_distance,
            chunk: ChunkPos::from_block(x.floor() as i32, z.floor() as i32),
        };
        self.places.entry(t.dim).or_default().push(place);
        self.entities.extend(t.clickable().map(|id| (id, t.key)));
        if t.is_busy() {
            self.busy.push(t.key);
        }
        self.things.insert(t.key, t);
        self.changed = true;
    }

    /// Everything of a World is gone.
    fn close(&mut self, world: World) {
        self.worlds.remove(&world);
        let keys: Vec<u32> = self.things.values().filter(|t| t.world == world).map(|t| t.key).collect();
        keys.into_iter().for_each(|k| self.remove(k));
        self.names.retain(|n, _| n.0 != world);
        self.chosen.retain(|_, c| c.0 != world);
        self.own.values_mut().for_each(|o| o.leave(world));
    }

    /// A World was deleted, and another one of this name is something else.
    pub fn forget_world(&mut self, world: World) {
        self.clicks.end_rests(|n| n.0 == world);
    }

    /// The Worlds, that of somebody first.
    fn worlds_from(&self, here: World) -> impl Iterator<Item = (World, &Folder)> {
        let own = self.worlds.get(&here).map(|f| (here, f));
        own.into_iter().chain(self.worlds.iter().filter(move |w| *w.0 != here).map(|(w, f)| (*w, f)))
    }

    /// Something by its name, or by World and name such as `farms/guide`.
    pub fn find<T: Kept>(&self, here: World, name: &str) -> Result<(World, String), Message> {
        let (world, short) = name.split_once('/').map_or((None, name), |(w, n)| (Some(w), n));
        let short = short.to_ascii_lowercase();
        let found = self
            .worlds_from(here)
            .find(|(w, f)| world.is_none_or(|n| n == w.name()) && T::shelf(f).all.contains_key(&short));
        found.map(|(w, _)| (w, short)).ok_or_else(|| say!("There is no {} {}", T::TITLE, messages::Name(name)))
    }

    pub fn get<T: Kept>(&self, world: World, name: &str) -> Option<&T> {
        T::shelf(self.worlds.get(&world)?).all.get(name)
    }

    /// How long something rests after a click, if it is there.
    fn cooldown(&self, (world, sort, name): &Name) -> Option<f64> {
        match sort {
            Sort::Npc => self.get::<Npc>(*world, name).map(|n| n.common.cooldown),
            Sort::Hologram => self.get::<Hologram>(*world, name).map(|h| h.common.cooldown),
        }
    }

    /// Names for suggestions. Those of another World have it in front if they would be somebody else here.
    pub fn list<T: Kept>(&self, here: World) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (world, folder) in self.worlds_from(here) {
            for name in T::shelf(folder).all.keys() {
                out.push(if out.contains(name) { format!("{}/{name}", world.name()) } else { name.clone() });
            }
        }
        out
    }
}

impl Viewer {
    fn page_of(&self, key: u32) -> usize {
        self.pages.iter().find(|p| p.0 == key).map_or(0, |p| p.1)
    }

    fn turn_to(&mut self, key: u32, page: usize) {
        self.pages.retain(|p| p.0 != key);
        if page > 0 {
            self.pages.push((key, page));
        }
    }

    fn find(&self, key: u32) -> Option<usize> {
        self.shown.binary_search_by_key(&key, |s| s.key).ok()
    }
}

impl ConnectedPlayer {
    fn hand(&self, packet: Bytes) {
        let _ = self.tx.try_send(packet);
    }

    /// The client does all of it in the same moment, so that nobody sees half of something.
    fn hand_at_once(&self, packets: Vec<Bytes>, comp: Option<usize>) {
        let whole = packets.len() > 1 && packets.len() < BUNDLE;
        let border = || whole.then(|| build_packet(play_cb::BUNDLE_DELIMITER, comp, |_| {}));
        border().into_iter().chain(packets).chain(border()).for_each(|b| self.hand(b));
    }
}

impl TenantRuntime {
    /// Where the files of a World are.
    pub(crate) fn scene_folder(&self, world: World) -> Option<PathBuf> {
        let instance = self.home.as_ref()?.instance();
        Some(if world.is_first() { instance.worlds.clone() } else { instance.more_worlds.join(world.name()) })
    }

    /// Bring in what stands in a World that opens.
    pub(crate) fn open_scene(&self, g: &mut TenantInner, world: World) {
        let Some(folder) = self.scene_folder(world) else { return };
        self.finish_scenes();
        g.scene.close(world);
        let new = Folder { npcs: read_shelf(&folder), holograms: read_shelf(&folder) };
        for why in [&new.npcs.broken, &new.holograms.broken].into_iter().flatten() {
            tracing::error!("Nothing of this file is shown. {why}");
        }
        g.scene.worlds.insert(world, new);
        self.show_shelf::<Npc>(g, world);
        self.show_shelf::<Hologram>(g, world);
        // The World was reset, and what plugins show there is still wanted.
        let own: Vec<u64> = g.scene.own.iter().filter(|o| o.1.waits_for(world)).map(|o| *o.0).collect();
        own.into_iter().for_each(|id| self.rebuild_own(g, id));
    }

    pub(crate) fn close_scene(&self, g: &mut TenantInner, world: World) {
        g.scene.close(world);
    }

    fn show_shelf<T: Kept>(&self, g: &mut TenantInner, world: World) {
        let names: Vec<String> =
            g.scene.worlds.get(&world).map(|f| T::shelf(f).all.keys().cloned().collect()).unwrap_or_default();
        names.iter().for_each(|n| self.rebuild(g, T::SORT, world, n));
    }

    /// Bring the files up to date with what plugins have saved, before somebody reads, moves or deletes them.
    pub(crate) fn finish_scenes(&self) {
        if let Some(home) = &self.home {
            home.layout.plugins.disk().catch_up();
        }
    }

    /// Read the files of a World again. Only what is different comes anew. Says how much that was.
    pub(crate) fn reload_scene(&self, g: &mut TenantInner, world: World) -> Result<usize, String> {
        let Some(folder) = self.scene_folder(world) else { return Ok(0) };
        Ok(self.reload_shelf::<Npc>(g, world, &folder)? + self.reload_shelf::<Hologram>(g, world, &folder)?)
    }

    fn reload_shelf<T: Kept>(&self, g: &mut TenantInner, world: World, folder: &Path) -> Result<usize, String> {
        // What a plugin has just saved is not in the file yet, and nothing older may come back.
        if self.home.as_ref().is_some_and(|h| h.layout.plugins.disk().is_behind(&folder.join(T::FILE))) {
            return Ok(0);
        }
        let Some(old) = g.scene.worlds.get_mut(&world).map(T::shelf_mut) else { return Ok(0) };
        let new: Shelf<T> = read_shelf(folder);
        if let Some(why) = new.broken {
            return Err(why);
        }
        if new.text == old.text && old.broken.is_none() {
            return Ok(0);
        }
        let was = std::mem::replace(old, new);
        let differs = |name: &&String| was.all.get(*name) != old.all.get(*name);
        let names: std::collections::BTreeSet<String> =
            was.all.keys().chain(old.all.keys()).filter(differs).cloned().collect();
        self.know_scene::<T>(g, world);
        names.iter().for_each(|n| self.rebuild(g, T::SORT, world, n));
        Ok(names.len())
    }

    /// Remember what a file says, so that `network reload` only finds what others changed.
    fn know_scene<T: Kept>(&self, g: &TenantInner, world: World) {
        let (Some(home), Some(folder)) = (&self.home, g.scene.worlds.get(&world)) else { return };
        let text = T::shelf(folder).text.clone();
        let key = format!("{}/{}", world.name(), T::FILE);
        let instance = home.instance();
        let mut known = instance.known_scenes.lock();
        if text.is_empty() { drop(known.remove(&key)) } else { drop(known.insert(key, text)) }
    }

    /// Take over the files as they are after `network reload` has checked them.
    pub(crate) fn follow_scenes(&self, g: &mut TenantInner) {
        let worlds: Vec<World> = g.scene.worlds.keys().copied().collect();
        for world in worlds {
            if let Err(why) = self.reload_scene(g, world) {
                tracing::error!("What stands in {} stays as it was. {why}", world.name());
            }
        }
    }

    /// Take over what somebody has changed in the files by hand, as far as they can be read.
    pub(crate) fn catch_up(&self, g: &mut TenantInner) {
        let worlds: Vec<World> = g.scene.worlds.keys().copied().collect();
        worlds.into_iter().for_each(|w| drop(self.reload_scene(g, w)));
    }

    /// Change, add or remove something, in the file as well. People get to know whether that worked, so they wait for
    /// the disk. With `later` nobody does, and a problem goes to the log.
    pub(crate) fn keep<T: Kept>(
        &self,
        g: &mut TenantInner,
        world: World,
        name: &str,
        entry: Option<T>,
        later: bool,
    ) -> Result<(), String> {
        let home = self.home.clone().ok_or("This needs server.toml or network.toml")?;
        let disk = home.layout.plugins.disk();
        let folder = self.scene_folder(world).ok_or("This needs server.toml or network.toml")?;
        if !later {
            disk.catch_up();
        }
        // Somebody may have changed it by hand, and nothing of that may be lost.
        let mend = |why: String| format!("Nothing changed. Mend this file first: {why}");
        self.reload_shelf::<T>(g, world, &folder).map_err(mend)?;
        let shelf =
            T::shelf_mut(g.scene.worlds.get_mut(&world).ok_or_else(|| format!("{} is not loaded", world.name()))?);
        let path = folder.join(T::FILE);
        let text = config::write(&shelf.text, name, entry.as_ref()).map_err(|e| format!("{}: {e}", path.display()))?;
        if later {
            disk.replace_latest(&path, text.clone().into_bytes());
        } else {
            let written = waiting(|| crate::disk::replace(&path, text.as_bytes()));
            written.map_err(|e| format!("{}: {e}", path.display()))?;
        }
        shelf.text = text;
        match entry {
            Some(e) => drop(shelf.all.insert(name.into(), e)),
            None => {
                shelf.all.remove(name);
                g.scene.clicks.end_rests(|n| *n == (world, T::SORT, name.into()));
            }
        }
        self.know_scene::<T>(g, world);
        self.rebuild(g, T::SORT, world, name);
        Ok(())
    }

    /// Make the packets of something anew. Those who see it only get what is different, or it in place of the old one.
    fn rebuild(&self, g: &mut TenantInner, sort: Sort, world: World, name: &str) {
        let place = (world, sort, name.to_string());
        let old = g.scene.names.remove(&place);
        let key = g.scene.next_key();
        let Some(folder) = g.scene.worlds.get(&world) else { return };
        let none = Values::default();
        let ids = show::Ids::new(self, old.and_then(|k| g.scene.things.get(&k)), &none);
        let made = match sort {
            Sort::Npc => folder.npcs.all.get(name).filter(|n| n.common.shown).map(|n| {
                let (thing, missing) = show::npc(ids, n, key, world, name);
                (thing, missing.then(|| n.skin.clone().map(|s| (s, n.slim))).flatten())
            }),
            Sort::Hologram => {
                let there = folder.holograms.all.get(name).filter(|h| h.common.shown);
                there.map(|h| (show::hologram(ids, h, key, world, name), None))
            }
        };
        let Some((thing, missing)) = made else {
            if let Some(old) = old {
                g.scene.remove(old);
            }
            return;
        };
        if let Some(key) = self.replace_thing(g, old, thing) {
            g.scene.names.insert(place, key);
        }
        if let Some((source, slim)) = missing {
            self.fetch_skin(&source, slim, false, None);
        }
    }

    /// Put something in the place of an old one, and give back its key. When only its texts are different, or nothing
    /// clients know of, it stays where it is and nothing comes anew.
    fn replace_thing(&self, g: &mut TenantInner, old: Option<u32>, mut thing: Thing) -> Option<u32> {
        if let Some(was) = old.and_then(|k| g.scene.things.get_mut(&k)).filter(|was| was.looks_like(&thing)) {
            thing.key = was.key;
            thing.seen_by = std::mem::take(&mut was.seen_by);
            if let (Some(new), Some(was)) = (&mut thing.body, &was.body) {
                new.now = was.now;
            }
            let key = thing.key;
            // Clicks that are still to come belong to it.
            let clicks = std::mem::take(&mut g.scene.clicks);
            g.scene.remove(key);
            g.scene.clicks = clicks;
            g.scene.add(thing);
            g.scene.freshen(key);
            return Some(key);
        }
        if let Some(old) = old {
            g.scene.remove(old);
        }
        let (key, pages) = (thing.key, thing.pages.len());
        g.scene.add(thing);
        // Whoever reads the second page goes on doing so.
        let turned = g.players.values_mut().flat_map(|p| &mut p.scene.pages).filter(|p| Some(p.0) == old);
        turned.for_each(|p| *p = (key, p.1.min(pages.saturating_sub(1))));
        Some(key)
    }

    /// Find a skin and give it to every NPC that has it.
    pub(crate) fn fetch_skin(&self, source: &str, slim: bool, anew: bool, say: Option<crate::worlds::make::Say>) {
        let Some(home) = &self.home else { return };
        let (layout, id, hash, from) = (home.layout.clone(), self.host.clone(), self.tenant_hash, source.to_string());
        let done = move |found: Result<Arc<skins::Skin>, String>| {
            if let Err(why) = found {
                match say {
                    Some(say) => say(say!("The skin stays as it was: {}", why).error()),
                    None => tracing::warn!("An NPC has no skin: {why}"),
                }
                return;
            }
            if let Some(say) = say {
                say("The skin is there".into());
            }
            let server = layout.server.get().and_then(Weak::upgrade);
            // Once it wakes up, the skin is known.
            let Some(t) =
                server.and_then(|s| s.active_tenants.get(&hash).map(|t| t.value().clone())).filter(|t| t.host == id)
            else {
                return;
            };
            let g = &mut *t.inner.lock();
            let wears = |n: &Npc| n.skin.as_deref() == Some(&from) && n.slim == slim;
            let all: Vec<(World, String)> = g
                .scene
                .worlds
                .iter()
                .flat_map(|(w, f)| f.npcs.all.iter().filter(|n| wears(n.1)).map(|n| (*w, n.0.clone())))
                .collect();
            all.iter().for_each(|(w, n)| t.rebuild(g, Sort::Npc, *w, n));
            let own = g.scene.own.iter().filter(|o| matches!(&o.1.what, figures::What::Npc(n) if wears(n)));
            let own: Vec<u64> = own.map(|o| *o.0).collect();
            own.into_iter().for_each(|id| t.rebuild_own(g, id));
        };
        let want = if anew { skins::Want::Anew } else { skins::Want::Known };
        skins::find(&home.layout.root, source, slim, want, Box::new(done));
    }

    /// Show everybody what is near, turn heads, and bring texts up to date.
    pub(crate) fn tick_scene(&self, g: &mut TenantInner, tick: u64) {
        if g.scene.is_idle() {
            return;
        }
        self.end_figures(g, tick);
        self.run_clicks(g, tick);
        let mut scene = std::mem::take(&mut g.scene);
        let all = std::mem::take(&mut scene.changed);
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let due = tick.wrapping_add(eid as u64) % LOOK_AROUND == 0;
            let Some(p) = g.players.get_mut(&eid) else { continue };
            if !(all || due || p.scene.gone) {
                continue;
            }
            let mut v = std::mem::take(&mut p.scene);
            self.look_around(g, &g.players[&eid], &mut v, &mut scene, tick);
            if let Some(p) = g.players.get_mut(&eid) {
                p.scene = v;
            }
        }
        let mut busy = std::mem::take(&mut scene.busy);
        for key in &busy {
            let Some(t) = scene.things.get_mut(key).filter(|t| !t.seen_by.is_empty()) else { continue };
            t.seen_by.retain(|e| g.players.contains_key(e));
            if let Some(moves) = &mut t.moves {
                let mut due = Vec::new();
                moves.due(tick, &mut due);
                // Everybody who looks gets the same bytes in one piece.
                let piece: Bytes = due.concat().into();
                if !piece.is_empty() {
                    t.seen_by.iter().filter_map(|e| g.players.get(e)).for_each(|p| p.hand(piece.clone()));
                }
                continue;
            }
            if (tick + u64::from(*key)) % 2 == 0 {
                self.turn_heads(g, t);
            }
        }
        let mut news = Vec::new();
        let mut facts = FxHashMap::default();
        let none = Values::default();
        busy.retain(|key| {
            let Some(t) = scene.things.get_mut(key) else { return false };
            if !t.seen_by.is_empty() {
                let values = t.own.and_then(|id| scene.own.get(&id)).map_or(&none, |o| &o.values);
                self.write_texts(g, t, tick, values, &mut facts, &mut news);
            }
            t.fresh = false;
            t.is_busy()
        });
        drop(facts);
        for (eid, key, part, hash) in news {
            let Some(v) = g.players.get_mut(&eid).map(|p| &mut p.scene) else { continue };
            if let Some(known) = v.find(key).and_then(|i| v.shown[i].texts.get_mut(part)) {
                *known = hash;
            }
        }
        scene.busy = busy;
        g.scene = scene;
    }

    fn look_around(&self, g: &TenantInner, p: &ConnectedPlayer, v: &mut Viewer, scene: &mut Scene, tick: u64) {
        let comp = self.compression();
        let mut out: Vec<Bytes> = Vec::new();
        if std::mem::take(&mut v.gone) {
            for s in v.shown.drain(..) {
                if let Some(t) = scene.things.get_mut(&s.key) {
                    t.seen_by.retain(|e| *e != p.entity_id);
                }
            }
        }
        let near = |place: &&Place| {
            let far = if v.find(place.key).is_some() { place.range + SLACK } else { place.range };
            let d = [p.x - place.at[0], p.y - place.at[1], p.z - place.at[2]];
            d.iter().map(|d| d * d).sum::<f64>() <= far * far
                && crate::vanilla::block_sync::has_chunk(p, place.chunk)
                && scene.may_see(g, p, place.key)
        };
        let mut now: Vec<u32> =
            scene.places.get(&p.dimension).into_iter().flatten().filter(near).map(|p| p.key).collect();
        now.sort_unstable();
        v.shown.retain(|s| {
            let stays = now.binary_search(&s.key).is_ok();
            if !stays {
                out.extend(show::hide(&s.ids, comp));
                if let Some(t) = scene.things.get_mut(&s.key) {
                    t.seen_by.retain(|e| *e != p.entity_id);
                }
            }
            stays
        });
        // A profile whose NPC is gone would stay forever otherwise.
        let over: Vec<Uuid> = v
            .profiles
            .iter()
            .filter(|(due, key, _)| *due <= tick || now.binary_search(key).is_err())
            .map(|p| p.2)
            .collect();
        if !over.is_empty() {
            v.profiles.retain(|p| !over.contains(&p.2));
            out.push(encode_player_info_remove(&over, comp));
        }
        now.retain(|key| v.find(*key).is_none());
        let facts = if now.is_empty() { None } else { self.facts(g, p, "") };
        let none = Values::default();
        for key in now {
            let (Some(t), Some(facts)) = (scene.things.get_mut(&key), &facts) else { continue };
            let own = self.own_now(t, &scene.own);
            let values = own.map_or(&none, |o| &o.values);
            let page = v.page_of(key).min(t.pages.len().saturating_sub(1));
            let mut turn = [0; 3];
            if let Some(b) = &t.body {
                turn = b.now;
                if !matches!(b.info, show::Info::None) {
                    v.profiles.push((tick + LEARN, key, b.uuid));
                }
            }
            t.show_body(facts, turn, &mut v.teams, comp, &mut |b| out.push(b));
            let texts = t.show_page(facts, (tick, page), values, &mut v.teams, comp, &mut |b| out.push(b));
            if let Some((back, left)) = own.and_then(|o| o.way(tick)) {
                out.extend(t.midway(page, back, left, comp));
            }
            if t.seen_by.len() > g.players.len() {
                t.seen_by.retain(|e| g.players.contains_key(e));
            }
            t.seen_by.push(p.entity_id);
            let at = v.shown.partition_point(|s| s.key < key);
            v.shown.insert(at, Shown { key, page, ids: t.ids(page), texts, turn });
        }
        p.hand_at_once(out, comp);
    }

    /// Send texts that are different by now. `news` gets what tells them apart: player, thing and place of the text.
    fn write_texts<'a>(
        &'a self,
        g: &'a TenantInner,
        t: &mut Thing,
        tick: u64,
        values: &Values,
        facts: &mut FxHashMap<i32, Facts<'a>>,
        news: &mut Vec<(i32, u32, usize, u64)>,
    ) {
        let due =
            |x: &show::Part| t.fresh || !x.is_quiet() && (tick + u64::from(t.key)) % u64::from(x.every.max(1)) == 0;
        if !t.pages.iter().any(|p| p.texts.iter().any(due)) {
            return;
        }
        let comp = self.compression();
        let pages = t.pages.len();
        for eid in &t.seen_by {
            let Some(p) = g.players.get(eid) else { continue };
            let Some(s) = p.scene.find(t.key).map(|i| &p.scene.shown[i]) else { continue };
            let Some(panel) = t.pages.get_mut(s.page) else { continue };
            let facts = match facts.entry(*eid) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => match self.facts(g, p, "") {
                    Some(f) => e.insert(f),
                    None => return,
                },
            };
            let see = See { values, facts, tick, page: s.page, pages };
            for (i, (part, known)) in panel.texts.iter_mut().zip(&s.texts).enumerate().filter(|(_, (x, _))| due(x)) {
                let (packet, hash) = part.now(&see, false, *known, comp);
                if let Some(packet) = packet {
                    p.hand(packet);
                    news.push((*eid, t.key, i, hash));
                }
            }
        }
    }

    fn turn_heads(&self, g: &mut TenantInner, t: &mut Thing) {
        let from = t.eyes_at();
        let (key, seen_by) = (t.key, &t.seen_by);
        let Some(b) = &mut t.body else { return };
        let Some((range, each)) = b.look else { return };
        let comp = self.compression();
        let eyes = |p: &ConnectedPlayer| {
            let visible =
                p.gamemode != 3 && !p.vitals.is_dead && !p.vitals.effects.has(crate::combat::effect_id::INVISIBILITY);
            let at = [p.x, p.y + crate::vanilla::player_move::dims(p).2, p.z];
            let d: f64 = (0..3).map(|i| (at[i] - from[i]).powi(2)).sum();
            (visible && d <= range * range).then_some((d, at))
        };
        if each {
            for eid in seen_by {
                let Some(p) = g.players.get_mut(eid) else { continue };
                let turn = b.turn(from, eyes(p).map(|e| e.1));
                if let Some(s) = p.scene.find(key).map(|i| &mut p.scene.shown[i]).filter(|s| s.turn != turn) {
                    s.turn = turn;
                    b.turn_packets(turn, comp).into_iter().for_each(|x| p.hand(x));
                }
            }
            return;
        }
        let closest = seen_by.iter().filter_map(|e| eyes(g.players.get(e)?)).min_by(|a, b| a.0.total_cmp(&b.0));
        let turn = b.turn(from, closest.map(|c| c.1));
        if turn == b.now {
            return;
        }
        b.now = turn;
        let packets = b.turn_packets(turn, comp);
        for p in seen_by.iter().filter_map(|e| g.players.get(e)) {
            packets.iter().for_each(|b| p.hand(b.clone()));
        }
    }

    /// Show another page of a hologram to somebody.
    fn turn_page(&self, g: &mut TenantInner, eid: i32, key: u32, to: impl FnOnce(usize, usize) -> usize) {
        let mut scene = std::mem::take(&mut g.scene);
        let none = Values::default();
        if let (Some(t), Some(p)) = (scene.things.get_mut(&key), g.players.get_mut(&eid)) {
            let own = self.own_now(t, &scene.own);
            let values = own.map_or(&none, |o| &o.values);
            let mut v = std::mem::take(&mut p.scene);
            let old = v.page_of(key);
            let page = to(old, t.pages.len()).min(t.pages.len().saturating_sub(1));
            v.turn_to(key, page);
            let p = &g.players[&eid];
            if let Some(i) = v.find(key).filter(|_| page != old && t.sort == Sort::Hologram) {
                let comp = self.compression();
                let mut out: Vec<Bytes> = show::hide(&v.shown[i].ids, comp).into_iter().collect();
                if let Some(facts) = self.facts(g, p, "") {
                    let at = (g.tick_rate.server_ticks, page);
                    let texts = t.show_page(&facts, at, values, &mut v.teams, comp, &mut |b| out.push(b));
                    if let Some((back, left)) = own.and_then(|o| o.way(at.0)) {
                        out.extend(t.midway(page, back, left, comp));
                    }
                    v.shown[i] = Shown { key, page, ids: t.ids(page), texts, turn: [0; 3] };
                }
                p.hand_at_once(out, comp);
            }
            if let Some(p) = g.players.get_mut(&eid) {
                p.scene = v;
            }
        }
        g.scene = scene;
    }
}

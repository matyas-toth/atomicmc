//! NPCs and holograms of plugins, which are called figures there.
//!
//! What a plugin shows belongs to its copy in this Instance and is gone with it. What it saves is in the files of a
//! World like everything people make with commands, with the name of the plugin that may change it.

use super::config::{self, Action, CLICKS, Entry, LINES, Line, SLOTS};
use super::show::{self, Ids};
use super::words::Values;
use super::rig::{self, Placed};
use super::{Kept, Scene, Sort, Thing};
use crate::plugins::values;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use crate::vanilla::cmd_items::parse_item_arg;
use crate::worlds::config::Spot;
use atomic_plugin_api::{self as api, Call, Error, ErrorCode, FigureKind, PlayerId, Request};
use atomic_world::{ChunkPos, Dimension, World};
use bytes::Bytes;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Figures one plugin can show in an Instance at the same time.
const MOST: usize = 10_000;
/// Names of values one figure can have.
const VALUES: usize = 64;
const PAGES: usize = 64;
/// Ticks in which displays glide to a new place unless a plugin says otherwise. Mobs take as long.
const USUAL_GLIDE: u8 = 3;
/// Clients take no longer than this.
const LONGEST_GLIDE: u8 = 59;

#[derive(Clone)]
pub enum What {
    Npc(Box<config::Npc>),
    Hologram(Box<config::Hologram>),
    Rig(Box<Placed>),
}

/// Who sees something: everybody but some, or only some.
#[derive(Clone, Default)]
struct Audience {
    only: bool,
    some: FxHashSet<Uuid>,
}

/// Something a plugin shows.
pub struct Own {
    /// Its place among the plugins of the Instance.
    plugin: usize,
    pub what: What,
    world: World,
    /// None while its World is closed.
    key: Option<u32>,
    audience: Audience,
    pub values: Values,
    /// When somebody has clicked it, if it has a cooldown.
    pub(super) rests: FxHashMap<Uuid, u64>,
    /// Whether the plugin hears of clicks.
    pub watched: bool,
    until: Option<u64>,
    glides: Option<Glide>,
}

/// On the way to where it is.
struct Glide {
    from: [f64; 3],
    begin: u64,
    ticks: u8,
}

impl Own {
    fn at(&self) -> Spot {
        match &self.what {
            What::Npc(n) => n.at,
            What::Hologram(h) => h.at,
            What::Rig(r) => r.at,
        }
    }

    /// How far it still has to go: how much of its way is behind it, and the ticks that are left.
    pub(super) fn way(&self, tick: u64) -> Option<([f64; 3], u8)> {
        let g = self.glides.as_ref()?;
        let left = u64::from(g.ticks).checked_sub(tick.saturating_sub(g.begin)).filter(|l| *l > 0)?;
        let (at, part) = (self.at(), left as f64 / f64::from(g.ticks));
        let goal = [at.x, at.y, at.z];
        Some(([0, 1, 2].map(|i| (g.from[i] - goal[i]) * part), left as u8))
    }

    pub fn sees(&self, who: &Uuid) -> bool {
        self.audience.only == self.audience.some.contains(who)
    }

    pub fn plugin(&self) -> usize {
        self.plugin
    }

    /// Its World closes.
    pub(super) fn leave(&mut self, world: World) {
        if self.world == world {
            self.key = None;
        }
    }

    pub(super) fn waits_for(&self, world: World) -> bool {
        self.world == world && self.key.is_none()
    }
}

type Answer = Result<Value, Error>;

fn invalid(why: impl Into<String>) -> Error {
    Error::new(ErrorCode::Invalid, why)
}

fn gone(why: impl Into<String>) -> Error {
    Error::new(ErrorCode::Gone, why)
}

fn ok(value: impl serde::Serialize) -> Answer {
    Ok(serde_json::to_value(value)?)
}

/// Settings from the types of plugins, which have the names they have in files.
fn read_settings<T: Entry>(e: &mut T, all: Map<String, Value>) -> Result<(), String> {
    for (name, value) in all {
        let text = match value {
            // They are done one by one.
            _ if matches!(name.as_str(), "name" | "equipment" | "actions" | "pages" | "values") => continue,
            Value::Null if name == "look" => "false".into(),
            Value::Null if name == "brightness" => "world".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s,
            _ => continue,
        };
        e.set(&name, Some(&text))?;
    }
    Ok(())
}

/// As [`read_settings`] takes them.
fn write_settings<T: Entry>(e: &T) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, text, _) in T::SETTINGS {
        let Some(v) = e.get(name).filter(|_| !matches!(*name, "yaw" | "pitch" | "plugin")) else { continue };
        let value = match (*name, v.as_str()) {
            ("look", "false") | ("brightness", "world") => Value::Null,
            (_, "true") if !text => true.into(),
            (_, "false") if !text => false.into(),
            _ if !text || *name == "brightness" => {
                v.parse::<i64>().map(Value::from).or_else(|_| v.parse::<f64>().map(Value::from)).unwrap_or(Value::Null)
            }
            _ => v.into(),
        };
        out.insert((*name).into(), value);
    }
    out
}

fn read_line(l: &api::Line) -> Result<Line, String> {
    let mut line = Line::new(&l.text)?;
    if let Some(h) = l.height {
        line.set("height", &h.to_string())?;
    }
    line.set("x", &l.x.to_string())?;
    line.set("z", &l.z.to_string())?;
    Ok(line)
}

fn read_lines(all: &[api::Line]) -> Result<Vec<Line>, String> {
    if all.len() > LINES {
        return Err(format!("There can be up to {LINES} lines"));
    }
    all.iter().enumerate().map(|(i, l)| read_line(l).map_err(|e| format!("Line {}: {e}", i + 1))).collect()
}

fn write_line(l: &Line) -> api::Line {
    api::Line { text: l.text.clone(), height: l.height, x: l.x, z: l.z }
}

fn read_actions(all: &[api::ClickAction]) -> Result<Vec<Action>, String> {
    if all.len() > LINES {
        return Err(format!("There can be up to {LINES} actions"));
    }
    let one = |a: &api::ClickAction| -> Result<Action, String> {
        let does = serde_json::to_value(&a.does).map_err(|e| e.to_string())?;
        let (verb, value) = does.as_object().and_then(|o| o.iter().next()).ok_or("An action does something")?;
        let verb = if verb == "require" { "permission" } else { verb };
        let mut out = Action::new(CLICKS[a.click as usize], verb, value.as_str().unwrap_or_default())?;
        out.permission = a.permission.as_deref().map(config::permission).transpose()?;
        out.delay = a.delay.min(72_000);
        Ok(out)
    };
    all.iter().enumerate().map(|(i, a)| one(a).map_err(|e| format!("Action {}: {e}", i + 1))).collect()
}

fn write_actions(all: &[Action]) -> Value {
    let one = |a: &Action| {
        let verb = if a.verb() == "permission" { "require" } else { a.verb() };
        json!({ "click": CLICKS[a.click], verb: a.value, "permission": a.permission, "delay": a.delay })
    };
    all.iter().map(one).collect()
}

fn read_values(all: &std::collections::BTreeMap<String, api::Text>) -> Result<Values, String> {
    check_values(all)?;
    Ok(Values::of(all.clone()))
}

fn few(values: usize) -> Result<(), String> {
    if values > VALUES { Err(format!("A figure can have up to {VALUES} values")) } else { Ok(()) }
}

fn check_values(all: &std::collections::BTreeMap<String, api::Text>) -> Result<(), String> {
    few(all.len())?;
    match all.keys().find(|n| n.starts_with('/') || !crate::commands::typed::valid_name(n)) {
        Some(n) => Err(format!("{n:?} cannot be the name of a value. Use lower case letters, digits, - and _")),
        None => Ok(()),
    }
}

/// What a plugin describes, checked.
fn read(figure: api::Figure, at: Spot, dim: Dimension) -> Result<(What, Values), String> {
    let settings = |v: Result<Value, serde_json::Error>| match v {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err("It has no settings".to_string()),
        Err(e) => Err(e.to_string()),
    };
    match figure {
        api::Figure::Npc(api) => {
            let mut n = config::Npc::default();
            read_settings(&mut n, settings(serde_json::to_value(&*api))?)?;
            if api.name.iter().any(|l| l.height.is_some() || l.x != 0.0 || l.z != 0.0) {
                return Err("Lines of a name have no height and no offset. A hologram above it can have both".into());
            }
            n.set_name(api.name.iter().map(|l| l.text.clone()).collect())?;
            for (slot, item) in &api.equipment {
                // Mistakes are named better this way.
                let stack = values::stack(item).map_err(|e| e.message)?;
                if !stack.is_empty() {
                    n.equip(SLOTS[*slot as usize], Some(&api::Line::head(item).text["#HEAD: ".len()..]))?;
                }
            }
            n.actions = read_actions(&api.actions)?;
            (n.at, n.dim) = (at, dim.kind);
            Ok((What::Npc(Box::new(n)), read_values(&api.values)?))
        }
        api::Figure::Hologram(api) => {
            let mut h = config::Hologram::default();
            read_settings(&mut h, settings(serde_json::to_value(&*api))?)?;
            if api.pages.len() > PAGES {
                return Err(format!("A hologram has up to {PAGES} pages"));
            }
            let page =
                |p: &api::Page| Ok(config::Page { lines: read_lines(&p.lines)?, actions: read_actions(&p.actions)? });
            h.pages = api.pages.iter().map(page).collect::<Result<_, String>>()?;
            if h.pages.is_empty() {
                h.pages.push(config::Page::default());
            }
            (h.at, h.dim) = (at, dim.kind);
            Ok((What::Hologram(Box::new(h)), read_values(&api.values)?))
        }
        api::Figure::Rig(api) => {
            rig::check(&api)?;
            Ok((What::Rig(Box::new(Placed { rig: *api, at, dim: dim.kind })), Values::default()))
        }
    }
}

fn write_npc(n: &config::Npc) -> Result<api::Figure, Error> {
    let mut all = write_settings(n);
    let equipment = n
        .equipment
        .iter()
        .filter_map(|(slot, item)| Some((SLOTS[*slot].to_string(), json!(values::item(&parse_item_arg(item).ok()?)?))));
    all.insert("equipment".into(), Value::Object(equipment.collect()));
    all.insert("name".into(), n.name.iter().map(|l| json!({ "text": l })).collect());
    all.insert("actions".into(), write_actions(&n.actions));
    Ok(api::Figure::Npc(Box::new(serde_json::from_value(Value::Object(all))?)))
}

fn write_hologram(h: &config::Hologram) -> Result<api::Figure, Error> {
    let mut all = write_settings(h);
    let page = |p: &config::Page| json!({ "lines": p.lines.iter().map(write_line).collect::<Vec<_>>(), "actions": write_actions(&p.actions) });
    all.insert("pages".into(), h.pages.iter().map(page).collect());
    Ok(api::Figure::Hologram(Box::new(serde_json::from_value(Value::Object(all))?)))
}

fn spot(at: &api::Position) -> Result<Spot, Error> {
    let spot = Spot { x: at.x, y: at.y, z: at.z, yaw: at.yaw, pitch: at.pitch };
    if spot.is_possible() { Ok(spot) } else { Err(invalid("That place is outside of the world")) }
}

fn unsaved() -> Error {
    invalid("Rigs cannot be saved in a World. Show them in the setup")
}

/// Whether a request is about figures.
pub fn is_one(request: &Request) -> bool {
    use Request::*;
    matches!(
        request,
        ShowFigure { .. }
            | ChangeFigure { .. }
            | MoveFigure { .. }
            | RemoveFigure { .. }
            | LetSeeFigure { .. }
            | SetFigureValues { .. }
            | TurnFigurePage { .. }
            | WatchFigure { .. }
            | PlayMotion { .. }
            | SavedFigures { .. }
            | SavedFigure { .. }
            | SaveFigure { .. }
            | DeleteFigure { .. }
    )
}

/// The answer to a plugin that is only tried out, or whose setup runs before a job: as if it had worked, unless what it
/// says makes no sense.
pub fn pretend(request: Request) -> Answer {
    match request {
        Request::ShowFigure { figure, at, .. } => {
            read(figure, spot(&at)?, Dimension::OVERWORLD).map_err(invalid)?;
            ok(0)
        }
        Request::ChangeFigure { figure, .. } => {
            read(figure, Spot::default(), Dimension::OVERWORLD).map_err(invalid)?;
            ok(())
        }
        Request::SaveFigure { figure, at, name } => {
            check_name(&name)?;
            read(figure, spot(&at)?, Dimension::OVERWORLD).map_err(invalid)?;
            ok(())
        }
        Request::SavedFigures { .. } => ok(json!([])),
        Request::SavedFigure { name, .. } => Err(gone(format!("There is no {name}"))),
        _ => ok(()),
    }
}

fn check_name(name: &str) -> Result<(), Error> {
    if config::valid_name(name) {
        Ok(())
    } else {
        Err(invalid(format!("{name:?} cannot be a name. Use up to 32 lower case letters, digits, - and _")))
    }
}

impl Scene {
    /// Something that this plugin shows.
    fn own_of(&mut self, plugin: usize, id: u64) -> Result<&mut Own, Error> {
        self.own.get_mut(&id).filter(|o| o.plugin == plugin).ok_or_else(|| gone("It is not there any more"))
    }

    /// Plugins have other places in the list now: `moves` has the new one of each, or `None` if it is gone. What those
    /// showed is gone already.
    pub(crate) fn follow(&mut self, moves: &[Option<usize>]) {
        for own in self.own.values_mut() {
            if let Some(new) = moves.get(own.plugin).copied().flatten() {
                own.plugin = new;
            }
        }
    }

    pub(super) fn drop_own(&mut self, id: u64) -> Option<Own> {
        let own = self.own.remove(&id)?;
        if let Some(until) = own.until {
            self.ends.remove(&(until, id));
        }
        if let Some(key) = own.key {
            self.remove(key);
        }
        Some(own)
    }
}

impl TenantRuntime {
    /// Do what a plugin asks for.
    pub(crate) fn figure_request(&self, g: &mut TenantInner, plugin: usize, name: &str, request: Request) -> Answer {
        match request {
            Request::ShowFigure { figure, at, only } => {
                let dim = values::dimension(g, at.world, at.dimension)?;
                let (what, values) = read(figure, spot(&at)?, dim).map_err(invalid)?;
                let all = &g.scene.own;
                if all.len() >= MOST && all.values().filter(|o| o.plugin == plugin).count() >= MOST {
                    return Err(Error::new(ErrorCode::Busy, format!("A plugin shows up to {MOST} at the same time")));
                }
                let id = g.plugins.as_mut().map(|c| c.number()).ok_or_else(|| gone("No plugins"))?;
                let audience = Audience { only: only.is_some(), some: only.iter().map(|p| p.0).collect() };
                let world = dim.world;
                let own = Own {
                    plugin,
                    what,
                    world,
                    key: None,
                    audience,
                    values,
                    rests: FxHashMap::default(),
                    watched: false,
                    until: None,
                    glides: None,
                };
                g.scene.own.insert(id, own);
                self.rebuild_own(g, id);
                ok(id)
            }
            Request::ChangeFigure { id, figure } => {
                g.scene.own_of(plugin, id)?;
                self.renew_own(g, id);
                let own = g.scene.own_of(plugin, id)?;
                let (at, kind) = match &own.what {
                    What::Npc(n) => (n.at, n.dim),
                    What::Hologram(h) => (h.at, h.dim),
                    What::Rig(r) => (r.at, r.dim),
                };
                let (mut what, new) = read(figure, at, own.world.dimension(kind)).map_err(invalid)?;
                match (&own.what, &mut what) {
                    (What::Npc(_), What::Npc(n)) => n.common.clickable |= own.watched,
                    (What::Hologram(_), What::Hologram(h)) => h.common.clickable |= own.watched,
                    (What::Rig(_), What::Rig(_)) => {}
                    _ => return Err(invalid("It can only become another one of its kind")),
                }
                few(own.values.count_with(new.names())).map_err(invalid)?;
                // What was set meanwhile stays.
                own.values.add(new);
                own.what = what;
                self.rebuild_own(g, id);
                ok(())
            }
            Request::MoveFigure { id, to, ticks } => {
                let dim = values::dimension(g, to.world, to.dimension)?;
                let to = spot(&to)?;
                if ticks > LONGEST_GLIDE {
                    return Err(invalid(format!("It can glide for up to {LONGEST_GLIDE} ticks")));
                }
                g.scene.own_of(plugin, id)?;
                self.move_own(g, id, (dim, to), if ticks == 0 { USUAL_GLIDE } else { ticks });
                ok(())
            }
            Request::RemoveFigure { id, after } => {
                g.scene.own_of(plugin, id)?;
                if after == 0 {
                    g.scene.drop_own(id);
                } else {
                    let until = g.tick_rate.server_ticks + u64::from(after);
                    let old = g.scene.own_of(plugin, id)?.until.replace(until);
                    if let Some(old) = old {
                        g.scene.ends.remove(&(old, id));
                    }
                    g.scene.ends.insert((until, id));
                }
                ok(())
            }
            Request::LetSeeFigure { id, player, sees } => {
                let here = g.players.values().any(|p| p.uuid == player.0);
                let a = &mut g.scene.own_of(plugin, id)?.audience;
                if !here {
                    return Err(gone("The player is not in this Instance"));
                }
                let _ = if sees == a.only { a.some.insert(player.0) } else { a.some.remove(&player.0) };
                g.scene.changed = true;
                ok(())
            }
            Request::SetFigureValues { id, player, values } => {
                check_values(&values).map_err(invalid)?;
                if player.is_some_and(|PlayerId(who)| !g.players.values().any(|p| p.uuid == who)) {
                    return Err(gone("The player is not in this Instance"));
                }
                self.set_values(g, plugin, id, player.map(|p| p.0), values)?;
                ok(())
            }
            Request::TurnFigurePage { id, player, page } => {
                let key = g.scene.own_of(plugin, id)?.key;
                let eid = g.players.values().find(|p| p.uuid == player.0).map(|p| p.entity_id);
                let eid = eid.ok_or_else(|| gone("The player is not in this Instance"))?;
                let page = (page as usize).checked_sub(1).ok_or_else(|| invalid("Pages count from 1"))?;
                if let Some(key) = key {
                    self.turn_page(g, eid, key, |_, _| page);
                }
                ok(())
            }
            Request::WatchFigure { id } => {
                let own = g.scene.own_of(plugin, id)?;
                own.watched = true;
                let common = match &mut own.what {
                    What::Npc(n) => &mut n.common,
                    What::Hologram(h) => &mut h.common,
                    // It says itself how large it is for clicks.
                    What::Rig(_) => return ok(()),
                };
                if !std::mem::replace(&mut common.clickable, true) {
                    self.rebuild_own(g, id);
                }
                ok(())
            }
            Request::PlayMotion { id, motion } => {
                let key = g.scene.own_of(plugin, id)?.key;
                let tick = g.tick_rate.server_ticks;
                // Nothing is there to move while its World is closed.
                let Some(t) = key.and_then(|k| g.scene.things.get_mut(&k)) else { return ok(()) };
                if t.moves.as_mut().is_some_and(|m| m.play(motion.clone(), tick)) {
                    return ok(());
                }
                Err(invalid(format!("There is no motion {:?}", motion.unwrap_or_default())))
            }
            Request::SavedFigures { kind, world } => {
                let dim = values::dimension(g, world, api::Dimension::Overworld)?;
                match kind {
                    FigureKind::Npc => ok(saved::<config::Npc>(g, dim.world)),
                    FigureKind::Hologram => ok(saved::<config::Hologram>(g, dim.world)),
                    FigureKind::Rig => Err(unsaved()),
                }
            }
            Request::SavedFigure { kind, world, name } => {
                let world = values::dimension(g, world, api::Dimension::Overworld)?.world;
                let none = || gone(format!("There is no {name} in {}", world.name()));
                match kind {
                    FigureKind::Npc => ok(write_npc(g.scene.get::<config::Npc>(world, &name).ok_or_else(none)?)?),
                    FigureKind::Hologram => {
                        ok(write_hologram(g.scene.get::<config::Hologram>(world, &name).ok_or_else(none)?)?)
                    }
                    FigureKind::Rig => Err(unsaved()),
                }
            }
            Request::SaveFigure { name: figure_name, figure, at } => {
                check_name(&figure_name)?;
                let dim = values::dimension(g, at.world, at.dimension)?;
                let (what, values) = read(figure, spot(&at)?, dim).map_err(invalid)?;
                if !values.is_empty() {
                    return Err(invalid(
                        "What is saved has no values of its own, because it is there without the plugin",
                    ));
                }
                match what {
                    What::Npc(n) => self.save_figure(g, dim.world, &figure_name, name, Some(*n)),
                    What::Hologram(h) => self.save_figure(g, dim.world, &figure_name, name, Some(*h)),
                    What::Rig(_) => Err(unsaved()),
                }
            }
            Request::DeleteFigure { kind, world, name: figure_name } => {
                let world = values::dimension(g, world, api::Dimension::Overworld)?.world;
                match kind {
                    FigureKind::Npc => self.save_figure::<config::Npc>(g, world, &figure_name, name, None),
                    FigureKind::Hologram => self.save_figure::<config::Hologram>(g, world, &figure_name, name, None),
                    FigureKind::Rig => Err(unsaved()),
                }
            }
            _ => Err(Error::new(ErrorCode::Unsupported, "This is about something else")),
        }
    }

    fn save_figure<T: Kept + Owned>(
        &self,
        g: &mut TenantInner,
        world: World,
        name: &str,
        plugin: &str,
        new: Option<T>,
    ) -> Answer {
        // Somebody may have given it to the plugin in the file just now.
        self.catch_up(g);
        match g.scene.get::<T>(world, name) {
            Some(old) if old.common().plugin.as_deref() != Some(plugin) => {
                let command = if T::SORT == Sort::Npc {
                    format!("/npc set plugin {plugin} --id {name}")
                } else {
                    format!("/holo set {name} plugin {plugin}")
                };
                let why = format!("The {} {name} is not one of this plugin. `{command}` gives it to it", T::TITLE);
                return Err(Error::new(ErrorCode::Forbidden, why));
            }
            None if new.is_none() => return Err(gone(format!("There is no {} {name} in {}", T::TITLE, world.name()))),
            _ => {}
        }
        let new = new.map(|mut n| {
            n.common_mut().plugin = Some(plugin.into());
            n
        });
        self.keep(g, world, name, new, true).map_err(|why| Error::new(ErrorCode::Failed, why))?;
        ok(())
    }

    fn set_values(
        &self,
        g: &mut TenantInner,
        plugin: usize,
        id: u64,
        player: Option<Uuid>,
        values: std::collections::BTreeMap<String, api::Text>,
    ) -> Result<(), Error> {
        // Before anything is different, or it would never work again.
        few(g.scene.own_of(plugin, id)?.values.count_with(values.keys())).map_err(invalid)?;
        self.renew_own(g, id);
        let own = g.scene.own_of(plugin, id)?;
        let key = own.key;
        // A name that is new, or different for somebody for the first time, changes how texts are made.
        if own.values.set(player, values) {
            self.rebuild_own(g, id);
        } else if let Some(key) = key {
            g.scene.freshen(key);
        }
        Ok(())
    }

    /// Make the packets of a figure anew.
    pub(super) fn rebuild_own(&self, g: &mut TenantInner, id: u64) {
        let key = g.scene.next_key();
        let Some(own) = g.scene.own.get(&id) else { return };
        if !g.worlds.has(own.world) {
            return;
        }
        let missing = match &own.what {
            What::Npc(n) => n.skin.clone().map(|s| (s, n.slim)),
            What::Hologram(_) | What::Rig(_) => None,
        };
        let old = own.key;
        let (thing, unknown) = self.make_own(own, id, old.and_then(|k| g.scene.things.get(&k)), key);
        let key = self.replace_thing(g, old, thing);
        if let Some(own) = g.scene.own.get_mut(&id) {
            own.key = key;
        }
        if let Some((source, slim)) = missing.filter(|_| unknown) {
            self.fetch_skin(&source, slim, false, None);
        }
    }

    /// Make packets that are of an old place anew, so that they can be compared with others.
    fn renew_own(&self, g: &mut TenantInner, id: u64) {
        let key = g.scene.own.get(&id).and_then(|o| o.key);
        if let Some(t) = key.and_then(|k| g.scene.things.get_mut(&k)) {
            self.own_now(t, &g.scene.own);
        }
    }

    /// What a plugin says about something it shows, whose packets are ready for somebody new after this.
    pub(super) fn own_now<'a>(&self, t: &mut Thing, all: &'a FxHashMap<u64, Own>) -> Option<&'a Own> {
        let id = t.own?;
        let own = all.get(&id)?;
        if t.stale {
            let (new, _) = self.make_own(own, id, Some(t), t.key);
            t.renew(new);
        }
        Some(own)
    }

    /// Its packets as they are now, and whether its skin is still to be found.
    pub(super) fn make_own(&self, own: &Own, id: u64, old: Option<&Thing>, key: u32) -> (Thing, bool) {
        let ids = Ids::new(self, old, &own.values);
        let (mut thing, missing) = match &own.what {
            What::Npc(n) => show::npc(ids, n, key, own.world, ""),
            What::Hologram(h) => (show::hologram(ids, h, key, own.world, ""), false),
            What::Rig(r) => (rig::thing(ids, r, key, own.world, old.and_then(|t| t.moves.as_ref())), false),
        };
        thing.own = Some(id);
        (thing, missing)
    }

    fn move_own(&self, g: &mut TenantInner, id: u64, (dim, to): (Dimension, Spot), glide: u8) {
        let tick = g.tick_rate.server_ticks;
        let Some(own) = g.scene.own.get_mut(&id) else { return };
        let (was, back) = (own.at(), own.way(tick).map_or([0.0; 3], |w| w.0));
        let from = [was.x + back[0], was.y + back[1], was.z + back[2]];
        own.glides = (glide > USUAL_GLIDE).then_some(Glide { from, begin: tick, ticks: glide });
        let (at, kind) = match &mut own.what {
            What::Npc(n) => (&mut n.at, &mut n.dim),
            What::Hologram(h) => (&mut h.at, &mut h.dim),
            What::Rig(r) => (&mut r.at, &mut r.dim),
        };
        let stays = own.world == dim.world && *kind == dim.kind;
        if !stays {
            own.glides = None;
        }
        (*at, *kind, own.world) = (to, dim.kind, dim.world);
        let Some(key) = own.key.filter(|_| stays) else {
            return self.rebuild_own(g, id);
        };
        let comp = self.compression();
        let Some(t) = g.scene.things.get_mut(&key) else { return };
        let packets = t.move_to(to, glide, comp);
        let seen_by = t.seen_by.clone();
        if let Some(p) = g.scene.places.get_mut(&dim).and_then(|l| l.iter_mut().find(|p| p.key == key)) {
            p.at = [to.x, to.y, to.z];
            p.chunk = ChunkPos::from_block(to.x.floor() as i32, to.z.floor() as i32);
        }
        // Everybody who sees the same page gets the same bytes, all packets in one piece.
        let mut pieces: Vec<(usize, Bytes)> = Vec::new();
        for eid in seen_by {
            let Some(p) = g.players.get(&eid) else { continue };
            let Some(s) = p.scene.find(key).map(|i| &p.scene.shown[i]) else { continue };
            let made = pieces.iter().find(|m| m.0 == s.page).map(|m| m.1.clone());
            p.hand(made.unwrap_or_else(|| {
                let own = packets.iter().filter(|m| s.ids.contains(&m.0));
                let piece: Bytes = own.flat_map(|m| m.1.iter().copied()).collect::<Vec<u8>>().into();
                pieces.push((s.page, piece.clone()));
                piece
            }));
        }
    }

    /// Everything a plugin shows is gone, because it stopped.
    pub(crate) fn remove_figures_of(&self, g: &mut TenantInner, plugin: usize) {
        let all: Vec<u64> = g.scene.own.iter().filter(|o| o.1.plugin == plugin).map(|o| *o.0).collect();
        all.into_iter().for_each(|id| drop(g.scene.drop_own(id)));
    }

    /// The server takes something away, and its plugin hears of it.
    fn end_figure(&self, g: &mut TenantInner, id: u64) {
        if let Some(own) = g.scene.drop_own(id) {
            self.tell_later(g, own.plugin, Call::FigureGone { figure: id });
        }
    }

    /// A World is gone for good, with everything in it.
    pub(crate) fn end_figures_in(&self, g: &mut TenantInner, world: World) {
        let all: Vec<u64> = g.scene.own.iter().filter(|o| o.1.world == world).map(|o| *o.0).collect();
        all.into_iter().for_each(|id| self.end_figure(g, id));
    }

    /// Take away what was only there for some time.
    pub(super) fn end_figures(&self, g: &mut TenantInner, tick: u64) {
        while let Some((_, id)) = g.scene.ends.first().copied().filter(|e| e.0 <= tick) {
            self.end_figure(g, id);
        }
    }

    /// Somebody left the Instance. What was only for them goes, too.
    pub(crate) fn figures_forget(&self, g: &mut TenantInner, who: Uuid) {
        let mut over = Vec::new();
        for (id, own) in &mut g.scene.own {
            own.values.forget(&who);
            if own.audience.some.remove(&who) && own.audience.only && own.audience.some.is_empty() {
                over.push(*id);
            }
        }
        over.into_iter().for_each(|id| self.end_figure(g, id));
    }

    /// For tests: every NPC and hologram a player sees, and the entities it is made of.
    pub fn seen_figures(&self, g: &TenantInner, p: &ConnectedPlayer) -> Vec<Value> {
        let one = |s: &super::Shown| {
            let t = g.scene.things.get(&s.key)?;
            let at = Spot { x: t.at[0], y: t.at[1], z: t.at[2], yaw: 0.0, pitch: 0.0 };
            let rig = t.own.and_then(|id| g.scene.own.get(&id)).is_some_and(|o| matches!(o.what, What::Rig(_)));
            let kind = if rig { FigureKind::Rig } else if t.sort == Sort::Npc { FigureKind::Npc } else { FigureKind::Hologram };
            Some(json!({
                "kind": kind,
                "name": Some(&t.name).filter(|n| !n.is_empty()),
                "entity": t.target(s.page),
                "anchor": t.anchor(s.page),
                "position": values::api_position(t.dim, at),
                "page": s.page + 1,
                "texts": t.texts(s.page),
            }))
        };
        p.scene.shown.iter().filter_map(one).collect()
    }
}

/// Settings of both kinds that only the server changes.
pub trait Owned {
    fn common_mut(&mut self) -> &mut config::Common;
}

impl Owned for config::Npc {
    fn common_mut(&mut self) -> &mut config::Common {
        &mut self.common
    }
}

impl Owned for config::Hologram {
    fn common_mut(&mut self) -> &mut config::Common {
        &mut self.common
    }
}

fn saved<T: Kept>(g: &TenantInner, world: World) -> Vec<api::SavedFigure> {
    let Some(folder) = g.scene.worlds.get(&world) else { return Vec::new() };
    let one = |(name, e): (&String, &T)| {
        let (at, kind) = e.place();
        api::SavedFigure {
            name: name.clone(),
            position: values::api_position(world.dimension(kind), at),
            plugin: e.common().plugin.clone(),
        }
    };
    T::shelf(folder).all.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_plugin_api::{ClickDo, ClickOn, EquipmentSlot, FigureType, Hologram, Npc, Pose, Text};

    fn there_and_back(figure: api::Figure) -> api::Figure {
        match read(figure, Spot::default(), Dimension::OVERWORLD).unwrap().0 {
            What::Npc(n) => write_npc(&n).unwrap(),
            What::Hologram(h) => write_hologram(&h).unwrap(),
            What::Rig(r) => api::Figure::Rig(Box::new(r.rig)),
        }
    }

    #[test]
    fn what_is_usual_is_the_same_for_plugins_and_files() {
        let (npc, _) = read(Npc::player().into_figure(), Spot::default(), Dimension::OVERWORLD).unwrap();
        assert!(matches!(npc, What::Npc(n) if *n == config::Npc::default()));
        let (holo, _) = read(Hologram::new().into_figure(), Spot::default(), Dimension::OVERWORLD).unwrap();
        assert!(matches!(holo, What::Hologram(h) if *h == config::Hologram::default()));
    }

    #[test]
    fn figures_survive_the_way_there_and_back() {
        crate::vanilla::components::install();
        let sword = api::Item::new("minecraft:diamond_sword").component("minecraft:enchantment_glint_override", "1b");
        let npc = Npc::new("zombie")
            .line(Text::new("A & B").gold())
            .skin("Notch")
            .look(None)
            .pose(Pose::Sitting)
            .glowing("aqua")
            .scale(1.5)
            .data("{IsBaby:1b}")
            .equip(EquipmentSlot::MainHand, sword)
            .cooldown(2.0)
            .permission("a.b")
            .action(ClickDo::Command("help".into()).on(ClickOn::ShiftLeft).after(3))
            .action(ClickDo::Require("x.y".into()))
            .into_figure();
        assert_eq!(there_and_back(npc.clone()), npc);
        let holo = Hologram::new()
            .line("&aHi {NAME}")
            .line(api::Line::icon(&api::Item::new("diamond")).height(0.5).offset(1.0, -1.5))
            .page()
            .line("Two")
            .action(ClickDo::NextPage(String::new()))
            .background("#80112233")
            .brightness(None)
            .opacity(50)
            .shadow(false)
            .into_figure();
        assert_eq!(there_and_back(holo.clone()), holo);
    }

    #[test]
    fn mistakes_are_named() {
        let fails = |f: api::Figure, part: &str| {
            let e = read(f, Spot::default(), Dimension::OVERWORLD).err().unwrap();
            assert!(e.contains(part), "{e}");
        };
        fails(Npc::new("nobody").into_figure(), "There is nothing like nobody");
        fails(Npc::player().scale(99.0).into_figure(), "scale is a number from 0.0625 to 16");
        fails(Hologram::new().line("a").line("{NOPE}").into_figure(), "Line 2: There is no {NOPE}");
        fails(Hologram::new().value("Coins", "").into_figure(), "cannot be the name of a value");
        fails(Npc::player().line(api::Line::from("a").height(1.0)).into_figure(), "have no height");
        fails(Npc::player().equip(EquipmentSlot::Head, api::Item::new("nope")).into_figure(), "There is no item nope");
        assert_eq!(pretend(Request::WatchFigure { id: 1 }).unwrap(), Value::Null);
        assert!(
            pretend(Request::SaveFigure {
                name: "Not This".into(),
                figure: Npc::player().into_figure(),
                at: api::Position::default()
            })
            .is_err()
        );
    }
}

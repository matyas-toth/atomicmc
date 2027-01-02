//! `/world`, `/setspawn` and `/unsetspawn`, in the game and in the console.

use super::config::{SETTINGS, Spot, TYPES, WorldConfig, wrong_value};
use super::make::{self, New, Say};
use super::places::{SpawnPlace, describe, on_ground};
use crate::commands::builtin::Do;
use crate::commands::typed::{self, Arg, Kind, Needs, Owner, Spec, Value};
use crate::layout::Instance;
use crate::messages::{Detail, Message, Name, Quiet, count, joined, say, shown};
use crate::permissions::{Permissions, SPAWN, WORLDS, of_world};
use crate::tenant::{ConnectedPlayer, Home, TenantInner, TenantRuntime};
use crate::vanilla::gamerules::{GameRules, RULES};
use atomic_plugin_api::{ArgKind, ArgValue, TeleportCause};
use atomic_protocol::packets::{encode_default_spawn_position, encode_set_simulation_distance, encode_system_chat_text};
use atomic_world::World;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldDo {
    List,
    Info,
    Create,
    Schematic,
    Import,
    Clone,
    Reset,
    Delete,
    Load,
    Unload,
    Tp,
    Spawn,
    SetSpawn,
    Set,
    Unset,
    Rule,
    InstanceSpawn,
    NoInstanceSpawn,
}

/// The commands of this file.
pub fn specs() -> &'static [Spec] {
    static L: OnceLock<Vec<Spec>> = OnceLock::new();
    L.get_or_init(|| {
        let arg = |name: &str, kind: Kind| Arg { name: name.into(), kind, optional: false };
        let maybe = |a: Arg| Arg { optional: true, ..a };
        let choice = |values: &mut dyn Iterator<Item = &'static str>| Kind::Api(ArgKind::Choice { values: values.map(Into::into).collect() });
        let new = || arg("name", Kind::Api(ArgKind::Word));
        let world = || arg("world", Kind::World);
        let run = |name: &str, about: &str, what: WorldDo, args: Vec<Arg>| Spec {
            name: name.into(),
            about: about.into(),
            needs: Needs::Permission(WORLDS.into()),
            args,
            run: Some(Owner::Server(Do::World(what))),
            subs: Vec::new(),
            secret: false,
            console: false,
        };
        let open = |spec: Spec| Spec { needs: Needs::SomeWorld, ..spec };
        let value = || Kind::Api(ArgKind::Text);
        let rules = || RULES.iter().map(|r| r.0);
        let subs = vec![
            open(run("list", "All Worlds of this Instance", WorldDo::List, vec![])),
            open(run("info", "What is set for a World", WorldDo::Info, vec![maybe(world())])),
            open(run("tp", "Go to a World, or send somebody", WorldDo::Tp, vec![world(), maybe(arg("player", Kind::Api(ArgKind::Player)))])),
            open(run("spawn", "Go to the spawn of the World you are in", WorldDo::Spawn, vec![])),
            run(
                "create",
                "Make a World: normal, flat, empty, nether or end",
                WorldDo::Create,
                vec![new(), maybe(arg("type", choice(&mut TYPES.into_iter()))), maybe(arg("seed", Kind::Api(ArgKind::Text)))],
            ),
            run("schematic", "Make a World of a building from schematics/", WorldDo::Schematic, vec![new(), arg("file", Kind::File(make::SCHEMATICS))]),
            run("import", "Make a World of a vanilla one from imports/", WorldDo::Import, vec![new(), arg("folder", Kind::File(make::IMPORTS))]),
            run("clone", "Make a World like another one", WorldDo::Clone, vec![world(), new()]),
            run("reset", "Make a World as it was in the beginning", WorldDo::Reset, vec![world()]),
            run("delete", "Take a World away", WorldDo::Delete, vec![world()]),
            run("unload", "Close a World and keep it", WorldDo::Unload, vec![world()]),
            run("load", "Open a World again", WorldDo::Load, vec![world()]),
            run("setspawn", "Players who go to this World come in where you are", WorldDo::SetSpawn, vec![]),
            run("set", "A setting that is different in this World", WorldDo::Set, vec![world(), arg("setting", choice(&mut SETTINGS.into_iter())), arg("value", value())]),
            run("gamerule", "A game rule that is different in this World", WorldDo::Rule, vec![world(), arg("rule", choice(&mut rules())), maybe(arg("value", value()))]),
            run("unset", "Use what the Instance has again", WorldDo::Unset, vec![world(), arg("setting", choice(&mut SETTINGS.into_iter().chain(rules())))]),
        ];
        let world = Spec {
            name: "world".into(),
            about: "Worlds of this Instance".into(),
            needs: Needs::SomeWorld,
            args: Vec::new(),
            run: None,
            subs,
            secret: false,
            console: false,
        };
        let spawn = |name: &str, about: &str, what: WorldDo| Spec { needs: Needs::Permission(SPAWN.into()), ..run(name, about, what, vec![]) };
        vec![
            world,
            spawn("setspawn", "New players of this Instance come in where you are", WorldDo::InstanceSpawn),
            spawn("unsetspawn", "The Instance has no spawn of its own any more", WorldDo::NoInstanceSpawn),
        ]
    })
}

/// Who gives a command.
#[derive(Clone, Copy, PartialEq)]
pub enum Who {
    Player(i32),
    Console,
}

/// Worlds in the folder that are not open.
fn closed(instance: &Instance, g: &TenantInner) -> Vec<String> {
    let all = super::load::list(&instance.more_worlds).unwrap_or_default();
    all.into_keys().filter(|name| !g.worlds.has(World::named(name))).collect()
}

/// Every World somebody may go to, or all of them for those who manage them.
pub(crate) fn known(home: &Home, g: &TenantInner, player: Option<Uuid>) -> Vec<String> {
    let open: Vec<String> = g.world_list().map(|w| w.name().to_string()).collect();
    let Some(player) = player else { return open.into_iter().chain(closed(&home.instance(), g)).collect() };
    let may = |p: &str| home.layout.permissions.has(player, p, Some(&home.place()));
    if may(WORLDS) {
        return open.into_iter().chain(closed(&home.instance(), g)).collect();
    }
    open.into_iter().filter(|name| may(&of_world(name))).collect()
}

/// Files or folders somebody can name in a command, in a folder of the server.
pub(crate) fn files(root: &Path, folder: &str) -> Vec<String> {
    fn walk(at: &Path, begin: &str, schematics: bool, deep: u8, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), format!("{begin}{}", entry.file_name().to_string_lossy()));
            if path.is_dir() {
                if !schematics && make::is_world(&path) {
                    out.push(name);
                } else if deep > 0 {
                    walk(&path, &format!("{name}/"), schematics, deep - 1, out);
                }
            } else if schematics && path.extension().is_some_and(|e| super::schematic::ENDINGS.iter().any(|x| e.eq_ignore_ascii_case(x))) {
                out.push(name);
            }
        }
    }
    let mut out = Vec::new();
    if folder == crate::scene::commands::FILES {
        let all = std::fs::read_dir(root.join(folder)).into_iter().flatten().flatten().filter(|e| e.path().is_file());
        out.extend(all.map(|e| e.file_name().to_string_lossy().into_owned()));
    }
    walk(&root.join(folder), "", folder == make::SCHEMATICS, 3, &mut out);
    out.sort();
    out
}

/// The console, for the Worlds of one Instance.
pub(crate) struct ConsoleAt<'a> {
    pub home: &'a Home,
    pub g: &'a TenantInner,
}

impl typed::World for ConsoleAt<'_> {
    fn permissions(&self) -> &Permissions {
        &self.home.layout.permissions
    }

    fn may(&self, _: &Needs) -> bool {
        true
    }

    fn players(&self) -> Vec<(Uuid, String)> {
        self.g.players.values().map(|p| (p.uuid, p.username.clone())).collect()
    }

    fn destinations(&self) -> Vec<String> {
        let permissions = self.permissions();
        permissions.services().into_iter().chain(permissions.places().map(|p| p.address())).collect()
    }

    fn worlds(&self) -> Vec<String> {
        known(self.home, self.g, None)
    }

    fn files(&self, folder: &str) -> Vec<String> {
        files(&self.home.layout.root, folder)
    }

    fn position(&self) -> Option<[f64; 3]> {
        None
    }
}

/// Whether a line of the console is for this file.
pub fn is_one(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or("");
    specs().iter().any(|s| s.name == first)
}

impl TenantRuntime {
    /// Run a line of the console. What takes longer is told with `say` once it is done.
    pub fn console_world(&self, line: &str, say: Say) -> Vec<Message> {
        self.world_line(&mut self.inner.lock(), line, say)
    }

    pub(crate) fn world_line(&self, g: &mut TenantInner, line: &str, say: Say) -> Vec<Message> {
        let Some(home) = self.home.clone() else { return vec!["This needs server.toml or network.toml".into()] };
        let parsed = typed::parse(specs(), &ConsoleAt { home: &home, g }, line).map(|p| (p.spec.run, p.values));
        match parsed {
            Ok((Some(Owner::Server(Do::World(what))), values)) => self.world_command(g, Who::Console, what, &values, say).unwrap_or_else(|why| vec![why]),
            Ok(_) => Vec::new(),
            Err(wrong) => vec![wrong.message],
        }
    }

    /// Says something to a player later on.
    pub(crate) fn say_later(&self, p: &ConnectedPlayer, path: &str) -> Say {
        let (tx, comp, path) = (p.tx.clone(), self.compression(), path.to_string());
        Arc::new(move |line: Message| {
            let _ = tx.try_send(encode_system_chat_text(&shown(&path, &line), false, comp));
        })
    }

    pub(crate) fn world_command(&self, g: &mut TenantInner, who: Who, what: WorldDo, values: &[Option<Value>], say: Say) -> Result<Vec<Message>, Message> {
        let home = self.home.clone().ok_or("There are no more Worlds here")?;
        let text = |i: usize| values.get(i).and_then(Option::as_ref).map(|v| v.text().to_string());
        let first = text(0).unwrap_or_default();
        let named = if World::valid_name(&first) { World::named(&first) } else { World::FIRST };
        let me = |g: &TenantInner| match who {
            Who::Player(eid) => g.players.get(&eid).map(|p| (p.dimension, Spot { x: p.x, y: p.y, z: p.z, yaw: p.yaw, pitch: p.pitch }.rounded())),
            Who::Console => None,
        };
        let nowhere = || Message::from("Only somebody in the game can do this");
        let one = |line: Message| Ok(vec![line]);
        let is_first = || say!("{} is the first World. It is always there and has the settings of the Instance", Name(World::FIRST_NAME));
        let open = |g: &TenantInner| if g.worlds.has(named) { Ok(()) } else { Err(say!("{} is not loaded. `/world load {}` opens it", Name(&first), &first)) };
        let instance = home.instance();
        match what {
            WorldDo::List => {
                let id = match who {
                    Who::Player(eid) => g.players.get(&eid).map(|p| p.uuid),
                    Who::Console => None,
                };
                let all = known(&home, g, id);
                let head = count(all.len(), "World", "Worlds");
                Ok([head].into_iter().chain(all.iter().map(|name| self.line_about(g, name).row())).collect())
            }
            WorldDo::Info => {
                let world = match (text(0), me(g)) {
                    (Some(_), _) => named,
                    (None, Some((dim, _))) => dim.world,
                    (None, None) => World::FIRST,
                };
                Ok(self.describe_world(g, &instance, world))
            }
            WorldDo::Tp => {
                open(g)?;
                let eid = match (values.get(1), who) {
                    (Some(Some(Value::Api(ArgValue::Player(p)))), _) => {
                        let found = g.players.values().find(|o| o.uuid == p.id.0).map(|o| o.entity_id);
                        let other = found.ok_or("This player is not here")?;
                        let may = who == Who::Player(other) || matches!(who, Who::Console) || matches!(who, Who::Player(eid) if g.allows(eid, WORLDS));
                        if !may {
                            return Err(say!("You need {} to send somebody else", Name(WORLDS)));
                        }
                        other
                    }
                    (_, Who::Player(eid)) => eid,
                    (_, Who::Console) => return Err(say!("Say who goes there: `/world tp <world> <player>`")),
                };
                let to = g.arrival(named);
                if !self.may_teleport(g, eid, to.dim, to.at, TeleportCause::Command) {
                    return Err("A plugin does not allow this teleport".into());
                }
                self.send_to(g, eid, to);
                let name = g.players.get(&eid).map_or("", |p| p.username.as_str());
                if who == Who::Player(eid) { one(say!("You are in {} now", Name(first))) } else { one(say!("{} is in {} now", name, Name(first))) }
            }
            WorldDo::Spawn => {
                let Who::Player(eid) = who else { return Err(nowhere()) };
                let world = me(g).ok_or_else(nowhere)?.0.world;
                let permission = of_world(world.name());
                if !g.allows(eid, WORLDS) && !g.allows(eid, &permission) {
                    return Err(say!("You need {} to go to the spawn of {}", Name(&permission), Name(world.name())));
                }
                let to = g.arrival(world);
                let at = on_ground(g.world_for_mut(to.dim), to.at);
                if !self.may_teleport(g, eid, to.dim, at, TeleportCause::Command) {
                    return Err("A plugin does not allow this teleport".into());
                }
                self.send_to(g, eid, SpawnPlace { at, ..to });
                one(say!("You are at the spawn of {} now", Name(world.name())))
            }
            WorldDo::Create => {
                let mut config = WorldConfig::of_type(text(1).as_deref().unwrap_or("normal")).ok_or("There is no such type")?;
                config.seed = match text(2) {
                    // Like in vanilla: a number, or what a word comes to.
                    Some(s) => s.parse::<i64>().unwrap_or_else(|_| i64::from(crate::vanilla::nbt::java_string_hash(&s))) as u64,
                    None => rand::random::<i64>() as u64,
                };
                self.make_world(g, &home, &first, New::Terrain(config), say.into())
            }
            WorldDo::Schematic => self.make_world(g, &home, &first, New::Schematic(text(1).unwrap_or_default()), say.into()),
            WorldDo::Import => self.make_world(g, &home, &first, New::Vanilla(text(1).unwrap_or_default()), say.into()),
            WorldDo::Clone => {
                open(g)?;
                self.clone_world(g, &home, named, &text(1).unwrap_or_default(), say.into())
            }
            WorldDo::Reset | WorldDo::Delete | WorldDo::Unload | WorldDo::Load if named.is_first() => Err(is_first()),
            WorldDo::Reset => {
                open(g)?;
                self.reset_world(g, &home, named)
            }
            WorldDo::Delete => self.delete_world(g, &home, named),
            WorldDo::Unload => {
                open(g)?;
                self.change_world(g, named, |c| c.loaded = false)?;
                self.close_world(g, named);
                one(say!("{} is closed. `/world load {}` opens it again", Name(&first), &first))
            }
            WorldDo::Load => {
                if g.worlds.has(named) {
                    return Err(say!("{} is loaded already", Name(first)));
                }
                self.load_world(g, &home, named)?;
                one(say!("{} is open", Name(first)))
            }
            WorldDo::SetSpawn => {
                let (dim, at) = me(g).ok_or_else(nowhere)?;
                let world = dim.world;
                if dim != g.entry(world) {
                    return Err(say!("Players come into {}, so the spawn has to be there", Name(describe(g.entry(world)))));
                }
                if world.is_first() {
                    let p = at.block();
                    g.world_spawn = Some((p.x, p.y, p.z, at.yaw));
                    g.survival_dirty = true;
                    self.tell_spawn(g, world);
                } else {
                    self.change_world(g, world, |c| c.spawn = Some(at))?;
                }
                one(say!("Who goes to {} comes in at {} now", Name(world.name()), Name(at)))
            }
            WorldDo::Set | WorldDo::Unset | WorldDo::Rule => {
                let name = text(1).unwrap_or_default();
                let value = text(2);
                let rule = GameRules::index_of(&name);
                if let (WorldDo::Rule, None, Some(idx)) = (what, &value, rule) {
                    open(g)?;
                    let own = g.worlds.realm(named).and_then(|r| r.config.own.rule(idx)).is_some();
                    let from = if own || named.is_first() { "" } else { ", as in the whole Instance" };
                    return one(say!("{} is {} in {}{}", Name(name), Name(g.rules(g.entry(named)).display(idx)), Name(first), from));
                }
                let new = match (rule, &value) {
                    (Some(idx), Some(v)) => Some(GameRules::value_of(idx, v).ok_or_else(|| wrong_value(idx))?),
                    _ => None,
                };
                if named.is_first() {
                    return match (rule, new) {
                        (Some(idx), Some(v)) => {
                            g.gamerules.set(idx, v);
                            g.survival_dirty = true;
                            self.sync_rule(g, idx);
                            one(say!("{} is {} in the whole Instance now, except where a World has its own", Name(name), Name(g.rules(g.entry(named)).display(idx))))
                        }
                        _ => Err(say!("{}. Change it in {} and type `/network reload`", is_first(), Name(instance.config.display()))),
                    };
                }
                self.change_config(g, &home, named, |c| match rule {
                    Some(idx) => {
                        c.own.set_rule(idx, new);
                        Ok(())
                    }
                    None => c.own.set(&name, value.as_deref()),
                })?;
                match value {
                    Some(v) => one(say!("{} is {} in {} now", Name(name), Name(v), Name(first))),
                    None => one(say!("{} has the {} of the Instance now", Name(first), Name(name))),
                }
            }
            WorldDo::InstanceSpawn => {
                let (dim, at) = me(g).ok_or_else(nowhere)?;
                let place = SpawnPlace { dim, at };
                g.settings.spawn = Some(place);
                g.access_dirty = true;
                let every = if instance.always_spawn_on_join { "Everybody who joins comes" } else { "New players and those who die without a bed come" };
                one(say!("The spawn is at {} now. {} here", Name(place), every))
            }
            WorldDo::NoInstanceSpawn => {
                if g.settings.spawn.take().is_none() {
                    return Err("There is no spawn to take away. New players start where the World has its own".into());
                }
                g.access_dirty = true;
                one("The Instance has no spawn any more. New players start where the World has its own".into())
            }
        }
    }

    fn line_about(&self, g: &TenantInner, name: &str) -> Message {
        let world = World::named(name);
        if !g.worlds.has(world) {
            return say!("{}{}", Name(name), Quiet(": not loaded"));
        }
        let players = g.players.values().filter(|p| p.dimension.world == world).count();
        let there = match players {
            0 => "nobody is there".to_string(),
            1 => "1 player".into(),
            n => format!("{n} players"),
        };
        match g.worlds.realm(world) {
            None => say!("{}{} the first World, {}", Name(name), Quiet(":"), Detail(there)),
            Some(r) => say!("{}{} {}{}, {}", Name(name), Quiet(":"), r.config.type_name(), made_from(&r.config), Detail(there)),
        }
    }

    fn describe_world(&self, g: &TenantInner, instance: &Instance, world: World) -> Vec<Message> {
        let mut out = vec![self.line_about(g, world.name())];
        if !g.worlds.has(world) {
            return out;
        }
        let dim = g.entry(world);
        let own = g.worlds.realm(world).map(|r| &r.config.own);
        let seed = g.worlds.realm(world).map_or(g.meta.seed, |r| r.config.seed);
        out.push(say!("Seed {}. Spawn at {}", Detail(seed as i64), Detail(g.arrival(world).at)).row());
        let shown = |name: &str| match name {
            "difficulty" => super::config::DIFFICULTIES[usize::from(g.difficulty(dim).min(3))].to_string(),
            "pvp" => g.pvp(dim).to_string(),
            "hunger" => g.hunger(dim).to_string(),
            "spawn_monsters" => g.monsters_spawn(dim).to_string(),
            "spawn_animals" => g.animals_spawn(dim).to_string(),
            "allow_nether" => g.nether_allowed(dim).to_string(),
            _ => g.view_distance(dim).to_string(),
        };
        let mine = |name: &str| own.is_some_and(|o| o.get(name).is_some());
        let (different, same): (Vec<&str>, Vec<&str>) = SETTINGS.into_iter().partition(|n| mine(n));
        let one = |name: &str, value: String| say!("{} {}", name, Detail(value));
        let rules = own.iter().flat_map(|o| &o.gamerules).map(|(i, v)| one(RULES[*i].0, GameRules::shown(*i, *v)));
        let different: Vec<Message> = different.into_iter().map(|n| one(n, shown(n))).chain(rules).collect();
        if !different.is_empty() {
            out.push(say!("{} {}", Name("Its own:"), joined(different, ", ")).row());
        }
        if !same.is_empty() {
            out.push(say!("{} {}", Name("From the Instance:"), joined(same.into_iter().map(|n| one(n, shown(n))), ", ")).row());
        }
        if world.is_first() {
            if let Some(s) = g.instance_spawn() {
                out.push(say!("Spawn of the Instance at {}{}", Detail(s), if instance.always_spawn_on_join { ", for everybody who joins" } else { "" }).row());
            }
        }
        out
    }

    /// Change what `world.toml` says about a World that may be closed.
    fn change_config(&self, g: &mut TenantInner, home: &Home, world: World, f: impl FnOnce(&mut WorldConfig) -> Result<(), String>) -> Result<(), String> {
        let path = home.instance().more_worlds.join(world.name()).join(super::config::FILE);
        let mut config = match g.worlds.realm(world) {
            Some(r) => r.config.clone(),
            None => WorldConfig::read(&path)?,
        };
        f(&mut config)?;
        crate::disk::waiting(|| config.store(&path))?;
        self.know_world(world, Some(config.clone()));
        self.apply_config(g, world, config);
        Ok(())
    }

    /// Change the settings of an open World, in the file as well.
    pub(crate) fn change_world(&self, g: &mut TenantInner, world: World, f: impl FnOnce(&mut WorldConfig)) -> Result<(), String> {
        let home = self.home.clone().ok_or("There are no more Worlds here")?;
        self.change_config(g, &home, world, |c| {
            f(c);
            Ok(())
        })
    }

    /// Take over new settings of a World and tell those who are there.
    pub(crate) fn apply_config(&self, g: &mut TenantInner, world: World, new: WorldConfig) {
        let Some(realm) = g.worlds.realm_mut(world) else { return };
        let old = std::mem::replace(&mut realm.config, new.clone());
        if old.own.difficulty != new.own.difficulty {
            self.sync_difficulty(g);
        }
        for idx in 0..RULES.len() {
            if old.own.rule(idx) != new.own.rule(idx) {
                self.sync_rule(g, idx);
            }
        }
        if old.own.view_distance != new.own.view_distance {
            self.sync_view(g);
        }
        if old.spawn != new.spawn {
            self.tell_spawn(g, world);
        }
    }

    /// Everybody sees as far as their World allows now.
    pub(crate) fn sync_view(&self, g: &mut TenantInner) {
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            self.fit_view(g, eid);
            let p = &g.players[&eid];
            let _ = p.tx.try_send(encode_set_simulation_distance(g.view_distance(p.dimension).clamp(2, 10), self.compression()));
        }
    }

    pub(crate) fn tell_spawn(&self, g: &TenantInner, world: World) {
        let dim = g.entry(world);
        let packet = encode_default_spawn_position(g.spawn_point(dim), g.spawn_angle(dim), self.compression());
        for p in g.players.values().filter(|p| p.dimension.world == world) {
            let _ = p.tx.try_send(packet.clone());
        }
    }
}

fn made_from(c: &WorldConfig) -> String {
    c.made_from.as_ref().map_or_else(String::new, |f| format!(" with {f}"))
}

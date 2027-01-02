//! Commands from a description in the game: who sees them, running and completing them.

use super::builtin::{self, Do};
use super::typed::{self, Needs, Next, Owner, Value, World, Wrong};
use crate::layout::Layout;
use crate::messages::{Message, Name, joined, mistake, say, shown};
use crate::permissions::{Actor, At, PLUGINS, Permissions, WORLDS, of_command, of_world};
use crate::worlds::commands::{ConsoleAt, Who};
use crate::plugins::Change;
use crate::tenant::{ConnectedPlayer, Home, TenantInner, TenantRuntime};
use crate::transfers::TransferRequest;
use crate::vanilla::brigadier;
use crate::vanilla::commands::syntax_error;
use crate::hypervisor::Hypervisor;
use atomic_plugin_api::{ArgValue, Suggestion};
use std::sync::Arc;
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::{encode_entity_event, encode_system_chat_text};
use atomic_protocol::text::Text;
use atomic_protocol::types::build_packet;
use bytes::Bytes;
use uuid::Uuid;

/// A player who types a command.
struct Here<'a> {
    home: &'a Home,
    g: &'a TenantInner,
    p: &'a ConnectedPlayer,
}

impl World for Here<'_> {
    fn permissions(&self) -> &Permissions {
        &self.home.layout.permissions
    }

    fn may(&self, needs: &Needs) -> bool {
        let permissions = self.permissions();
        match needs {
            Needs::Nothing => true,
            _ if self.g.locked() => false,
            Needs::Permission(p) => permissions.has(self.p.uuid, p, Some(&self.home.place())),
            Needs::Managing => permissions.manages_something(&actor(self.p)),
            Needs::SomeWorld => {
                let may = |p: &str| permissions.has(self.p.uuid, p, Some(&self.home.place()));
                may(WORLDS) || self.g.world_list().any(|w| may(&of_world(w.name())))
            }
        }
    }

    fn worlds(&self) -> Vec<String> {
        crate::worlds::commands::known(self.home, self.g, Some(self.p.uuid))
    }

    fn plugins(&self, running: bool) -> Vec<String> {
        let place = self.home.place();
        if running { self.home.layout.plugins.running(&place) } else { self.home.layout.loadable_plugins(&place) }
    }

    fn files(&self, folder: &str) -> Vec<String> {
        crate::worlds::commands::files(&self.home.layout.root, folder)
    }

    fn npcs(&self) -> Vec<String> {
        self.g.scene.list::<crate::scene::config::Npc>(self.p.dimension.world)
    }

    fn holograms(&self) -> Vec<String> {
        self.g.scene.list::<crate::scene::config::Hologram>(self.p.dimension.world)
    }

    fn players(&self) -> Vec<(Uuid, String)> {
        self.g.players.values().map(|p| (p.uuid, p.username.clone())).collect()
    }

    fn destinations(&self) -> Vec<String> {
        self.home.layout.destinations(self.p.uuid)
    }

    fn position(&self) -> Option<[f64; 3]> {
        Some([self.p.x, self.p.y, self.p.z])
    }
}

/// The console, which is nowhere.
pub struct Console<'a>(pub &'a Permissions);

impl World for Console<'_> {
    fn permissions(&self) -> &Permissions {
        self.0
    }

    fn may(&self, _: &Needs) -> bool {
        true
    }

    fn players(&self) -> Vec<(Uuid, String)> {
        Vec::new()
    }

    fn destinations(&self) -> Vec<String> {
        Vec::new()
    }

    fn position(&self) -> Option<[f64; 3]> {
        None
    }
}

fn actor(p: &ConnectedPlayer) -> Actor {
    Actor::Player { id: p.uuid, name: p.username.clone() }
}

/// Run a line of the console: `/rank`, `/perm`, `/op` and `/deop`. `None` when it is something else.
pub fn console(permissions: &Permissions, line: &str) -> Option<Result<Vec<Message>, Message>> {
    let line = line.trim().trim_start_matches('/');
    let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
    if matches!(first, "op" | "deop") {
        let who = rest.trim();
        if who.is_empty() || who.contains(' ') {
            return Some(Err(say!("Usage: `/{} <player>`", first)));
        }
        return Some(builtin::set_admin(permissions, &Actor::Console, who, first == "op").map(|did| vec![did]));
    }
    let world = Console(permissions);
    if !typed::knows(builtin::managing(), &world, line) {
        return None;
    }
    let run = || {
        let parsed = typed::parse(builtin::managing(), &world, line).map_err(|w| w.message)?;
        let Some(Owner::Server(what)) = parsed.spec.run else { return Err("Not here".into()) };
        builtin::manage(permissions, &Actor::Console, what, &parsed.values, None)
    };
    Some(run())
}

/// The plugin, what to do with it and where. `None` stands for all of them.
fn plugin_change(what: Do, values: &[Option<Value>]) -> Option<(String, Change, Option<At>)> {
    let change = match what {
        Do::LoadPlugin => Change::Load,
        Do::UnloadPlugin => Change::Unload,
        _ => Change::Reload,
    };
    let at = match values.get(1) {
        Some(Some(Value::Options { at, .. })) => at.clone(),
        _ => None,
    };
    Some((values.first()?.as_ref()?.text().to_string(), change, at))
}

/// Run `plugins load`, `plugins unload` or `plugins reload` of the console.
pub fn console_plugins(layout: &Arc<Layout>, line: &str) -> Result<Message, Message> {
    let line = line.trim().trim_start_matches('/');
    let parsed = typed::parse(builtin::plugins(), &Console(&layout.permissions), line).map_err(|w| w.message)?;
    let Some(Owner::Server(what)) = parsed.spec.run else { return Err("Not here".into()) };
    let done = match plugin_change(what, &parsed.values) {
        None => layout.reload_plugins(),
        Some((name, change, at)) => {
            let mut places = layout.permissions.places();
            let at = match (at, places.next(), places.next()) {
                (Some(at), ..) => at,
                (None, Some(only), None) => At::Instance(only.id.clone()),
                (None, ..) if change == Change::Reload => At::Network,
                _ => return Err(say!("Say where: `/{} --network`, --service <name> or --instance <service>/<instance>", line)),
            };
            layout.change_plugin(&name, change, at, &|_| true)
        }
    };
    done.map_err(|why| say!("Nothing changed. {}", why))
}

/// The place and the seconds of `network stats`.
fn stats_of(values: &[Option<Value>]) -> (Option<&str>, Option<u32>) {
    let seconds = match values.get(1) {
        Some(Some(Value::Api(ArgValue::Integer(n)))) => u32::try_from(*n).ok(),
        _ => None,
    };
    (values.first().and_then(Option::as_ref).map(Value::text), seconds)
}

/// Run a line of the console that begins with `network`.
pub fn console_network(server: &Hypervisor, layout: &Arc<Layout>, line: &str) -> Result<Vec<Message>, Message> {
    let parsed = typed::parse(builtin::network_commands(), &Console(&layout.permissions), line.trim()).map_err(|w| w.message)?;
    match parsed.spec.run {
        Some(Owner::Server(Do::ReloadNetwork)) => Ok(layout.reload(matches!(parsed.values.first(), Some(Some(_))))),
        Some(Owner::Server(Do::NetworkStats)) => {
            let (place, seconds) = stats_of(&parsed.values);
            server.network_stats(place, seconds, usize::MAX)
        }
        _ => Err("Not here".into()),
    }
}

/// The arguments as plugins get them.
fn api_values(values: Vec<Option<Value>>) -> Vec<Option<ArgValue>> {
    values.into_iter().map(|v| v.and_then(|v| if let Value::Api(v) = v { Some(v) } else { None })).collect()
}

impl TenantInner {
    fn here(&self, eid: i32) -> Option<Here<'_>> {
        Some(Here { home: self.home.as_deref()?, g: self, p: self.players.get(&eid)? })
    }

    /// Whether a plugin keeps everybody from all commands but its own. Then nobody has a permission either.
    pub(crate) fn locked(&self) -> bool {
        self.plugins.as_ref().is_some_and(|c| c.locked)
    }

    /// Whether a player has a permission here. Worlds without a Network only know operators.
    pub(crate) fn allows(&self, eid: i32, permission: &str) -> bool {
        let Some(p) = self.players.get(&eid).filter(|_| !self.locked()) else { return false };
        match &self.home {
            Some(home) => home.layout.permissions.has(p.uuid, permission, Some(&home.place())),
            None => self.is_op(&p.username),
        }
    }

    /// Whether a player has a permission for the whole Network.
    pub(crate) fn allows_everywhere(&self, eid: i32, permission: &str) -> bool {
        let (Some(p), Some(home), false) = (self.players.get(&eid), &self.home, self.locked()) else { return false };
        home.layout.permissions.has(p.uuid, permission, None)
    }

    /// Whether a player may use a vanilla command.
    pub(crate) fn allows_command(&self, eid: i32, root: &str) -> bool {
        match &self.home {
            Some(_) => self.allows(eid, &of_command(root)),
            None => brigadier::is_open(root) || self.allows(eid, ""),
        }
    }

    /// Whether a player may use any vanilla command beyond the open ones, so that the client gets them all.
    fn has_more_commands(&self, eid: i32) -> bool {
        brigadier::roots(true).any(|root| !brigadier::is_open(root) && self.allows_command(eid, root))
    }
}

impl TenantRuntime {
    fn say(&self, g: &TenantInner, eid: i32, text: &Text) {
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(encode_system_chat_text(text, false, self.compression));
        }
    }

    /// An answer, with the command it is about in front.
    fn give_answer(&self, g: &mut TenantInner, eid: i32, path: &str, said: Result<Vec<Message>, Message>) {
        match said {
            Ok(lines) => {
                g.outcome = (true, 1);
                lines.iter().for_each(|l| self.say(g, eid, &shown(path, l)));
            }
            Err(why) => self.cmd_failure(g, eid, shown(path, &why.error())),
        }
    }

    /// Try to run a line as a command of the server or a plugin. `false` when it is none of them.
    pub(crate) fn typed_command(&self, g: &mut TenantInner, eid: i32, line: &str) -> bool {
        let Some(c) = &g.plugins else { return false };
        let Some(here) = g.here(eid) else { return false };
        let line = line.trim_start();
        if !typed::knows(&c.commands, &here, line) {
            return false;
        }
        let (picked, pick) = if crate::scene::commands::is_one(line) { crate::scene::commands::split_pick(line) } else { Default::default() };
        let line = if picked.is_empty() { line } else { picked.as_str() };
        let path = typed::path(&c.commands, &here, line);
        let parsed = match typed::parse(&c.commands, &here, line) {
            Ok(p) => (p.spec.run, p.values),
            Err(Wrong { message, at }) => {
                // Plugins look as they like, and their commands go wrong as those of vanilla do.
                let said = match typed::is_of_plugin(&c.commands, &here, line) {
                    true => syntax_error(message.text(), line, at),
                    false => mistake(&path, &message, line, at),
                };
                self.cmd_failure(g, eid, said);
                return true;
            }
        };
        match parsed {
            (Some(Owner::Plugin(plugin, handler)), values) => self.plugin_command(g, eid, plugin, handler, api_values(values)),
            (Some(Owner::Server(Do::Switch)), values) => self.switch_command(g, eid, &values, &path),
            (Some(Owner::Server(Do::Skin)), values) => {
                let say = self.say_later(here.p, &path);
                let typed = values.into_iter().flatten().next();
                let said = self.skin_command(g, eid, typed.as_ref().map_or("", Value::text), say);
                self.give_answer(g, eid, &path, said);
            }
            (Some(Owner::Server(what @ (Do::World(_) | Do::Scene(_)))), values) => {
                let say = self.say_later(here.p, &path);
                let said = match what {
                    Do::World(what) => self.world_command(g, Who::Player(eid), what, &values, say),
                    Do::Scene(what) => self.scene_command(g, Who::Player(eid), what, &values, pick, say),
                    _ => Ok(Vec::new()),
                };
                self.give_answer(g, eid, &path, said);
            }
            (Some(Owner::Server(what)), values) => {
                let said = match what {
                    Do::Plugins => Ok(self.describe_plugins(g)),
                    Do::LoadPlugin | Do::UnloadPlugin | Do::ReloadPlugins => {
                        let asked = plugin_change(what, &values);
                        let about = match &asked {
                            Some((name, Change::Unload, _)) => say!("Unloading {} …", Name(name)),
                            Some((name, ..)) => say!("Loading {} …", Name(name)),
                            None => "Loading the plugins …".into(),
                        };
                        let (id, place) = (here.p.uuid, here.home.place());
                        // Compiling takes a while, and nobody here should wait for it.
                        let (layout, tell) = (here.home.layout.clone(), self.say_later(here.p, &path));
                        std::thread::spawn(move || {
                            let may = |at: &At| layout.may_change_plugins(id, at);
                            let done = match asked {
                                Some((name, change, at)) => {
                                    layout.change_plugin(&name, change, at.unwrap_or(At::Instance(place.id.clone())), &may)
                                }
                                None if may(&At::Network) => layout.reload_plugins(),
                                None => Err(say!("To reload all plugins you need the permission {} for the Network", Name(PLUGINS))),
                            };
                            tell(done.unwrap_or_else(|why| say!("Nothing changed. {}", why).error()));
                        });
                        Ok(vec![about])
                    }
                    Do::ReloadNetwork => {
                        let preview = matches!(values.first(), Some(Some(_)));
                        let (layout, tell) = (here.home.layout.clone(), self.say_later(here.p, &path));
                        std::thread::spawn(move || layout.reload(preview).into_iter().for_each(|line| tell(line)));
                        Ok(vec!["Reading the configuration …".into()])
                    }
                    Do::NetworkStats => {
                        let (layout, tell) = (here.home.layout.clone(), self.say_later(here.p, &path));
                        // It looks into all Instances, and this one is locked right now.
                        std::thread::spawn(move || {
                            let Some(server) = layout.server.get().and_then(std::sync::Weak::upgrade) else { return };
                            let (place, seconds) = stats_of(&values);
                            match server.network_stats(place, seconds, crate::stats::CHAT_ROWS) {
                                Ok(lines) => lines.into_iter().for_each(|line| tell(line)),
                                Err(why) => tell(why.error()),
                            }
                        });
                        Ok(Vec::new())
                    }
                    _ => {
                        let (permissions, place) = (here.permissions(), here.home.place());
                        builtin::manage(permissions, &actor(here.p), what, &values, Some(&place.id))
                    }
                };
                self.give_answer(g, eid, &path, said);
            }
            (None, _) => {}
        }
        true
    }

    /// Run a line of the console as a command of a plugin. `None` when it is none of them.
    pub fn console_plugin(&self, line: &str) -> Option<Vec<Message>> {
        // The search for the spawn of a new world takes longer than a plugin may, and nobody has to wait for it. Before
        // a player joins, `prepare_join` does it.
        let source = self.inner.lock().source_for(atomic_world::Dimension::OVERWORLD);
        source.spawn();
        self.plugin_line(&mut self.inner.lock(), line)
    }

    pub(crate) fn plugin_line(&self, g: &mut TenantInner, line: &str) -> Option<Vec<Message>> {
        let home = self.home.clone()?;
        // While nobody has been here, they have not started yet.
        self.ensure_plugins(g);
        let parsed = {
            let (c, world) = (g.plugins.as_ref()?, ConsoleAt { home: &home, g });
            if !typed::is_of_plugin(&c.commands, &world, line) {
                return None;
            }
            typed::parse(&c.commands, &world, line).map(|p| (p.spec.run, p.spec.console, p.values))
        };
        Some(match parsed {
            Ok((Some(Owner::Plugin(plugin, handler)), true, values)) => {
                let said = self.plugin_command_of_console(g, plugin, handler, api_values(values));
                said.into_iter().map(Message::from).collect()
            }
            Ok(_) => vec!["This command only works in the game".into()],
            Err(wrong) => vec![wrong.message],
        })
    }

    fn switch_command(&self, g: &mut TenantInner, eid: i32, values: &[Option<Value>], path: &str) {
        let Some(here) = g.here(eid) else { return };
        let current = here.home.place().address();
        match values.first() {
            Some(Some(to)) => {
                here.p.request_transfer(TransferRequest::to(to.text()));
                g.outcome = (true, 1);
            }
            _ => {
                let to = say!("Destinations: {}", joined(here.destinations().into_iter().map(Name), ", ")).row();
                let lines = vec![say!("Current Instance: {}. `/instance <destination>` takes you elsewhere", Name(current)), to];
                self.give_answer(g, eid, path, Ok(lines));
            }
        }
    }

    /// `/op` and `/deop` where there are ranks.
    pub(crate) fn op_command(&self, g: &mut TenantInner, eid: i32, who: &[String], admin: bool) {
        let Some(here) = g.here(eid) else { return };
        let (permissions, me) = (&here.home.layout.permissions, actor(here.p));
        let known = permissions.holders(crate::permissions::ADMIN);
        let mut lines = Vec::new();
        for name in who {
            let has = known.iter().any(|n| n.eq_ignore_ascii_case(name));
            if !permissions.manages(&me) || has != admin {
                lines.push(builtin::set_admin(permissions, &me, name, admin).map(|_| name.clone()));
            }
        }
        if lines.is_empty() {
            return self.cmd_failure(g, eid, Text::tr(if admin { "commands.op.failed" } else { "commands.deop.failed" }, vec![]));
        }
        for line in lines {
            match line {
                Ok(name) => {
                    let key = if admin { "commands.op.success" } else { "commands.deop.success" };
                    self.cmd_success(g, eid, Text::tr(key, vec![Text::lit(name)]), true);
                }
                Err(why) => self.cmd_failure(g, eid, shown(if admin { "op" } else { "deop" }, &why.error())),
            }
        }
    }

    /// Complete a command of the server or a plugin. `false` when the line is none.
    pub(crate) fn typed_suggestions(&self, g: &mut TenantInner, eid: i32, id: i32, line: &str) -> bool {
        let skip = usize::from(line.starts_with('/'));
        let typed_line = &line[skip..];
        let found = {
            let Some(c) = &g.plugins else { return false };
            let Some(here) = g.here(eid) else { return false };
            if !typed_line.contains(' ') || !typed::knows(&c.commands, &here, typed_line) {
                return false;
            }
            typed::suggest(&c.commands, &here, typed_line)
        };
        let Some((range, next)) = found else { return true };
        let list = match next {
            Next::List(list) => list,
            Next::Plugin { plugin, provider, previous } => {
                let typed = typed_line[range.clone()].to_string();
                self.plugin_suggestions(g, eid, plugin, provider, &typed, previous)
            }
        };
        let units = |s: &str| s.encode_utf16().count() as i32;
        let packet = build_packet(play_cb::COMMAND_SUGGESTIONS, self.compression, |w| {
            w.write_varint(id);
            w.write_varint(units(&line[..skip + range.start]));
            w.write_varint(units(&typed_line[range.start..]));
            w.write_varint(list.len() as i32);
            for Suggestion { value, tooltip } in &list {
                w.write_str(value);
                w.write_bool(tooltip.is_some());
                if let Some(t) = tooltip {
                    Text::lit(t.clone()).write_nbt(w);
                }
            }
        });
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(packet);
        }
        true
    }

    /// `/help` for commands of the server and of plugins.
    pub(crate) fn typed_help(&self, g: &TenantInner, eid: i32, line: &str) -> Vec<Message> {
        let (Some(c), Some(here)) = (&g.plugins, g.here(eid)) else { return Vec::new() };
        typed::help(&c.commands, &here, line).unwrap_or_default()
    }

    /// The tree of all commands a player may use, for the client.
    fn command_tree(&self, g: &TenantInner, eid: i32) -> Option<Bytes> {
        let (c, here) = (g.plugins.as_ref()?, g.here(eid)?);
        let keep = |root: &str| g.allows_command(eid, root);
        let own = |first: usize, nodes: &mut Vec<Vec<u8>>| typed::write_nodes(&c.commands, &here, first, nodes);
        let body = brigadier::write_tree(&keep, &own);
        Some(build_packet(play_cb::COMMANDS, self.compression, |w| w.write_bytes(&body)))
    }

    /// `PlayerList.sendPlayerPermissionLevel`
    pub(crate) fn permission_packets(&self, g: &TenantInner, p: &ConnectedPlayer) -> [Bytes; 2] {
        let level = |high: bool| encode_entity_event(p.entity_id, if high { 28 } else { 24 }, self.compression);
        match self.command_tree(g, p.entity_id) {
            Some(tree) => {
                let high = g.allows(p.entity_id, crate::permissions::GAME_MASTER) || g.has_more_commands(p.entity_id);
                [level(high), tree]
            }
            None => {
                let op = g.is_op(&p.username);
                [level(op), self.assets.commands(op)]
            }
        }
    }

    pub(crate) fn send_commands(&self, g: &TenantInner, eid: i32) {
        if let Some(p) = g.players.get(&eid) {
            for packet in self.permission_packets(g, p) {
                let _ = p.tx.try_send(packet);
            }
        }
    }

    /// Ranks or rules changed: every client gets the commands its player has now, and names their new look.
    pub(crate) fn refresh_permissions(&self, g: &mut TenantInner) {
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in &ids {
            self.send_commands(g, *eid);
        }
        self.refresh_names(g);
    }

    /// The name of a player with the prefix and suffix of the rank, for chat and the list of players. `None` when
    /// there is nothing around it.
    pub(crate) fn decorated_name(&self, p: &ConnectedPlayer) -> Option<Text> {
        let home = self.home.as_ref()?;
        let rank = home.layout.permissions.shown_rank(p.uuid, Some(&home.place()));
        let nothing = Default::default();
        if rank.prefix == nothing && rank.suffix == nothing {
            return None;
        }
        let text = crate::plugins::values::text;
        Some(Text::Concat(vec![text(&rank.prefix), Text::lit(p.username.clone()), text(&rank.suffix)]))
    }
}

//! What happens when somebody clicks an NPC or a hologram.

use super::commands::{self, By};
use super::config::{Action, ORDERS, place, sound};
use super::words::{See, Values, Words};
use super::{Name, Npc, Scene, Sort};
use crate::messages::{self, Message, say};
use crate::permissions::{NPCS, duration};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::transfers::TransferRequest;
use crate::vanilla::args::Source;
use crate::vanilla::server_state::now_ms;
use crate::worlds::places::SpawnPlace;
use atomic_plugin_api::{Call, Click, Event, EventKind, HologramClick, NpcClick, Phase, TeleportCause, Text};
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::{InteractPacket, encode_sound, encode_system_chat_text};
use atomic_protocol::types::build_packet;
use atomic_world::{Dimension, World};
use rustc_hash::FxHashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Clients send one click in up to four packets.
const ONE_CLICK: Duration = Duration::from_millis(120);
/// The longest cooldown, in seconds.
const LONGEST: f64 = 1.0e6;
/// How far away something can be clicked, beyond its own size.
const REACH: f64 = 7.0;

struct Later {
    due: u64,
    player: Uuid,
    /// What was clicked, and where it is.
    key: u32,
    dim: Dimension,
    /// Whether it belongs to a plugin, which may do less than the console.
    of_plugin: bool,
    action: Action,
}

#[derive(Default)]
pub struct Clicks {
    later: Vec<Later>,
    /// When somebody has clicked what has a cooldown. It is saved with the Instance, like what they got for it.
    rests: FxHashMap<Name, FxHashMap<Uuid, u64>>,
    /// Which action comes next, for those that take turns.
    turns: FxHashMap<(u32, Uuid), usize>,
}

impl Clicks {
    pub fn is_idle(&self) -> bool {
        self.later.is_empty()
    }

    pub fn forget(&mut self, key: u32) {
        self.turns.retain(|k, _| k.0 != key);
    }

    /// What has a new name goes on resting.
    pub fn carry(&mut self, from: &Name, to: Name) {
        let rests = self.rests.remove(from).unwrap_or_default();
        self.rests.insert(to, rests);
    }

    /// It is gone, and another one of this name is something else.
    pub fn end_rests(&mut self, gone: impl Fn(&Name) -> bool) {
        self.rests.retain(|name, _| !gone(name));
    }
}

/// How long something still rests, in milliseconds.
fn left(cooldown: f64, clicked: u64, now: u64) -> u64 {
    ((cooldown * 1000.0) as u64).saturating_sub(now.saturating_sub(clicked))
}

/// The rests of one thing: its World, whether it is a hologram, its name, and who clicked it when.
pub type SavedRests = (String, bool, String, Vec<(Uuid, u64)>);

impl Scene {
    /// Those who still have to wait, to be saved.
    pub fn save_rests(&self) -> Vec<SavedRests> {
        let now = now_ms();
        let one = |(name, all): (&Name, &FxHashMap<Uuid, u64>)| {
            // A World that is not loaded may come back.
            let cooldown = self.cooldown(name).unwrap_or(LONGEST);
            let all = all.iter().filter(|(_, clicked)| left(cooldown, **clicked, now) > 0);
            let all: Vec<(Uuid, u64)> = all.map(|(who, clicked)| (*who, *clicked)).collect();
            (!all.is_empty()).then(|| (name.0.name().into(), name.1 == Sort::Hologram, name.2.clone(), all))
        };
        self.clicks.rests.iter().filter_map(one).collect()
    }

    pub fn load_rests(&mut self, saved: Vec<SavedRests>) {
        for (world, hologram, name, all) in saved.into_iter().filter(|s| World::valid_name(&s.0)) {
            let sort = if hologram { Sort::Hologram } else { Sort::Npc };
            self.clicks.rests.insert((World::named(&world), sort, name), all.into_iter().collect());
        }
    }
}

impl TenantRuntime {
    /// A click on an entity. `false` when it is one of the game.
    pub(crate) fn scene_click(&self, g: &mut TenantInner, eid: i32, pkt: &InteractPacket) -> bool {
        let Some(key) = g.scene.entities.get(&pkt.entity_id).copied() else { return false };
        let (Some(t), Some(p)) = (g.scene.things.get(&key), g.players.get(&eid)) else { return true };
        let now = Instant::now();
        let again = p.scene.clicked.is_some_and(|(id, at)| id == pkt.entity_id && now.duration_since(at) < ONE_CLICK);
        // Right after it was changed, the client has the old one until the next tick, with the same entities.
        let knows_the_old = || {
            let last = t.pages.len().saturating_sub(1);
            let old = p.scene.shown.iter().any(|s| !g.scene.things.contains_key(&s.key) && s.ids.contains(&pkt.entity_id));
            (old && g.scene.may_see(g, p, key)).then(|| p.scene.page_of(key).min(last))
        };
        let page = p.scene.find(key).map(|i| p.scene.shown[i].page).or_else(knows_the_old);
        let Some(page) = page.filter(|_| pkt.hand == 0 && !again) else { return true };
        if t.dim != p.dimension {
            return true;
        }
        let d: f64 = [p.x - t.at[0], p.y - t.at[1], p.z - t.at[2]].iter().map(|d| d * d).sum();
        if d > (REACH + t.size).powi(2) || p.gamemode == 3 {
            return true;
        }
        let (uuid, world, dim, right) = (p.uuid, t.world, t.dim, pkt.action != 1);
        let click = 1 + usize::from(right) + 2 * usize::from(pkt.sneaking);
        let stick = right && atomic_protocol::items::item_name(p.inventory.hotbar_slot(p.held_slot).item_id) == "stick";
        let chosen = (t.sort == Sort::Npc && stick && g.allows(eid, NPCS)).then(|| t.name.clone());
        let fits = |a: &&Action| a.click == 0 || a.click == click;
        let all: Vec<Action> =
            t.pages.get(page).map(|p| p.actions.iter().filter(fits).cloned().collect()).unwrap_or_default();
        let (cooldown, order) = (t.common.cooldown, ORDERS[t.common.order]);
        let click = [Click::Left, Click::Right, Click::ShiftLeft, Click::ShiftRight][click - 1];
        let (sort, name): (Sort, Name) = (t.sort, (t.world, t.sort, t.name.clone()));
        let (shown, of_plugin) = (t.own.is_some(), t.own.is_some() || t.common.plugin.is_some());
        let own = t.own.and_then(|id| g.scene.own.get(&id).map(|o| (id, (o.plugin(), o.watched))));
        if let Some(p) = g.players.get_mut(&eid) {
            p.scene.clicked = Some((pkt.entity_id, now));
        }
        if let Some(chosen) = chosen {
            let said = messages::shown("npc", &say!("You are working on the NPC {} now", messages::Name(&chosen)));
            g.scene.chosen.insert(Some(uuid), (world, chosen));
            self.tell_shown(g, eid, &said, false);
            return true;
        }
        let figure = own.map(|(id, _)| id);
        let own = own.filter(|(_, o)| o.1).map(|(id, o)| (id, o.0));
        let kind = if sort == Sort::Npc { EventKind::NpcClick } else { EventKind::HologramClick };
        let hears = |phase| own.is_none() && !shown && g.plugins.as_ref().is_some_and(|c| c.hears(kind, phase));
        let (before, after) = (hears(Phase::Before), hears(Phase::After));
        if all.is_empty() && own.is_none() && !before && !after {
            return true;
        }
        let who = (key, uuid);
        let clock = now_ms();
        let rests = match figure {
            Some(id) => g.scene.own.get(&id).map(|o| &o.rests),
            None => g.scene.clicks.rests.get(&name),
        };
        let clicked = rests.and_then(|all| all.get(&uuid));
        let left = clicked.map_or(0, |clicked| left(cooldown, *clicked, clock)).div_ceil(1000);
        if left > 0 {
            let left = if left < 60 { format!("{left} s") } else { duration(left) };
            self.tell_shown(g, eid, &messages::shown("", &say!("Wait {}", messages::Name(left))), true);
            return true;
        }
        let event = (before || after).then(|| -> Option<Event> {
            let (player, world) = (Self::plugin_player(g, eid)?, crate::plugins::values::api_world(dim));
            let page = page as u32 + 1;
            Some(match sort {
                Sort::Npc => NpcClick { player, world, name: name.2.clone(), click }.into(),
                Sort::Hologram => HologramClick { player, world, name: name.2.clone(), page, click }.into(),
            })
        });
        let event = event.flatten();
        if let Some(event) = event.clone().filter(|_| before) {
            if self.may_happen(g, event).is_none() {
                return true;
            }
        }
        // What asks for a permission counts for everything after it.
        let none_of_it = all.is_empty();
        let mut may = Vec::with_capacity(all.len());
        for a in all {
            if a.verb() == "permission" {
                if !g.allows(eid, &a.value) {
                    break;
                }
            } else if a.permission.as_ref().is_none_or(|p| g.allows(eid, p)) {
                may.push(a);
            }
        }
        // Who is not allowed to do anything here can come back as soon as they are.
        let happens = !may.is_empty() || own.is_some() || none_of_it && (before || after);
        if cooldown > 0.0 && happens {
            let rests = match figure.and_then(|id| g.scene.own.get_mut(&id)) {
                Some(own) => &mut own.rests,
                None => g.scene.clicks.rests.entry(name).or_default(),
            };
            if rests.len() >= 1024 && rests.len().is_power_of_two() {
                rests.retain(|_, clicked| self::left(cooldown, *clicked, clock) > 0);
            }
            rests.insert(uuid, clock);
            g.survival_dirty |= !shown;
        }
        if order != "all" && !may.is_empty() {
            let turn = g.scene.clicks.turns.entry(who).or_default();
            let one = if order == "random" { rand::random::<usize>() } else { *turn } % may.len();
            *turn = one + 1;
            may = vec![may.swap_remove(one)];
        }
        let tick = g.tick_rate.server_ticks;
        let later = may.into_iter().map(|action| Later {
            due: tick + u64::from(action.delay),
            player: uuid,
            key,
            dim,
            of_plugin,
            action,
        });
        g.scene.clicks.later.extend(later);
        if let Some(event) = event.filter(|_| after) {
            self.happened(g, event);
        }
        if let (Some((figure, plugin)), Some(player)) = (own, Self::plugin_player(g, eid)) {
            let page = page as u32 + 1;
            self.tell_plugin(g, plugin, &Call::FigureClick { figure, player, click, page });
        }
        true
    }

    /// Do what is due.
    pub(super) fn run_clicks(&self, g: &mut TenantInner, tick: u64) {
        while let Some(i) = g.scene.clicks.later.iter().position(|l| l.due <= tick) {
            let l = g.scene.clicks.later.remove(i);
            let Some(eid) = g.players.values().find(|p| p.uuid == l.player).map(|p| p.entity_id) else { continue };
            self.act(g, eid, &l);
        }
    }

    fn tell_text(&self, g: &TenantInner, eid: i32, text: &Text, above_hotbar: bool) {
        self.tell_shown(g, eid, &crate::plugins::values::text(text), above_hotbar);
    }

    fn tell_shown(&self, g: &TenantInner, eid: i32, text: &atomic_protocol::text::Text, above_hotbar: bool) {
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(encode_system_chat_text(text, above_hotbar, self.compression()));
        }
    }

    /// A text for one player, with its colors and places filled in.
    fn worded(&self, g: &TenantInner, eid: i32, source: &str) -> Text {
        let mut out = Text::new("");
        if let (Ok(words), Some(facts)) = (Words::parse(source), g.players.get(&eid).and_then(|p| self.facts(g, p, "")))
        {
            let (tick, values) = (g.tick_rate.server_ticks, &Values::default());
            out.extra = words.fill(&See { values, facts: &facts, tick, page: 0, pages: 1 });
        }
        out
    }

    fn act(&self, g: &mut TenantInner, eid: i32, l: &Later) {
        let comp = self.compression();
        let value = l.action.value.as_str();
        match l.action.verb() {
            "command" | "console" => {
                let Some(p) = g.players.get(&eid) else { return };
                let line = value
                    .replace("{NAME}", &p.username)
                    .replace("{UUID}", &p.uuid.to_string())
                    .replace("{WORLD}", p.dimension.world.name());
                if l.action.verb() == "console" {
                    return self.console_line(g, eid, &line, l.of_plugin);
                }
                g.exec_source = None;
                g.pending_dim_teleports.clear();
                g.pending_dim_looks.clear();
                let interner = self.interner.clone();
                self.run_line(g, eid, &line, &interner);
                g.exec_source = None;
            }
            "message" => self.tell_text(g, eid, &self.worded(g, eid, value), false),
            "actionbar" => self.tell_text(g, eid, &self.worded(g, eid, value), true),
            "title" => {
                let (title, below) = value.split_once('|').unwrap_or((value, ""));
                for (packet, text) in [(play_cb::SET_SUBTITLE_TEXT, below), (play_cb::SET_TITLE_TEXT, title)] {
                    let text = crate::plugins::values::text(&self.worded(g, eid, text));
                    if let Some(p) = g.players.get(&eid) {
                        let _ = p.tx.try_send(build_packet(packet, comp, |w| text.write_nbt(w)));
                    }
                }
            }
            "sound" => {
                if let (Ok((id, volume, pitch)), Some(p)) = (sound(value), g.players.get(&eid)) {
                    let _ = p.tx.try_send(encode_sound(id, 0, (p.x, p.y, p.z), volume, pitch, g.meta.world_age, comp));
                }
            }
            "teleport" => {
                let Some((at, world)) = place(value) else { return };
                let world = world.filter(|name| World::valid_name(name)).map(World::named);
                if world.is_none_or(|w| g.worlds.has(w)) {
                    let dim = world.map_or(l.dim, |w| g.entry(w));
                    if self.may_teleport(g, eid, dim, at, TeleportCause::Action) {
                        self.send_to(g, eid, SpawnPlace { dim, at });
                    }
                }
            }
            "connect" => {
                if let Some(p) = g.players.get(&eid) {
                    p.request_transfer(TransferRequest {
                        at: None,
                        destination: value.to_ascii_lowercase(),
                        answer: None,
                        closing: false,
                    });
                }
            }
            verb @ ("page" | "next_page" | "previous_page") => {
                // `shop:2` is about another hologram.
                let (name, number) = match (verb, value.rsplit_once(':')) {
                    ("page", Some((name, n))) => (name, n),
                    ("page", None) => ("", value),
                    _ => (value, ""),
                };
                let key = if name.is_empty() {
                    Some(l.key)
                } else {
                    g.scene.names.get(&(l.dim.world, Sort::Hologram, name.to_string())).copied()
                };
                let Some(key) = key else { return };
                self.turn_page(g, eid, key, |page, pages| match verb {
                    "next_page" => (page + 1) % pages.max(1),
                    "previous_page" => page.checked_sub(1).unwrap_or(pages.max(1) - 1),
                    _ => number.parse::<usize>().unwrap_or(1).saturating_sub(1),
                });
            }
            _ => {}
        }
    }

    /// Run something as the console would, where a player is. What belongs to a plugin has the rights of a command block,
    /// like everything else a plugin runs, so ranks and the commands of the server are out of its reach.
    fn console_line(&self, g: &mut TenantInner, eid: i32, line: &str, of_plugin: bool) {
        if of_plugin {
            return self.command_there(g, eid, line);
        }
        let say = std::sync::Arc::new(|said: Message| tracing::info!("{said}"));
        if commands::is_one(line) {
            self.scene_line(g, By::Console, line, say).iter().for_each(|l| tracing::info!("{l}"));
            return;
        }
        if crate::worlds::commands::is_one(line) {
            self.world_line(g, line, say).iter().for_each(|l| tracing::info!("{l}"));
            return;
        }
        let Some(home) = self.home.clone() else { return };
        if let Some(answer) = crate::commands::run::console(&home.layout.permissions, line) {
            answer.unwrap_or_else(|why| vec![why]).iter().for_each(|l| tracing::info!("{l}"));
            return;
        }
        if let Some(answer) = self.plugin_line(g, line) {
            answer.iter().for_each(|l| tracing::info!("{l}"));
            return;
        }
        self.command_there(g, eid, line);
    }

    /// Run a vanilla command where a player is, with the rights of a command block.
    fn command_there(&self, g: &mut TenantInner, eid: i32, line: &str) {
        let Some(p) = g.players.get(&eid) else { return };
        let source = Source {
            entity: None,
            dim: p.dimension,
            pos: (p.x, p.y, p.z),
            rot: (p.yaw, p.pitch),
            eye_height: 0.0,
            eyes: false,
        };
        self.run_command_at(g, "NPC", line, source);
    }

    /// The NPC somebody works on, if it is still there.
    pub(super) fn chosen_npc(&self, g: &TenantInner, who: Option<Uuid>) -> Option<(World, String)> {
        g.scene.chosen.get(&who).filter(|(w, n)| g.scene.get::<Npc>(*w, n).is_some()).cloned()
    }
}

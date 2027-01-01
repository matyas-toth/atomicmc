//! Command blocks and minecarts with one (`BaseCommandBlock`, `CommandBlock`, `CommandBlockEntity`).
//! What they know is kept with the other data of block entities, so only worlds that have some pay
//! for them.

use super::args::Source;
use super::nbt::{text_tag, Compound, Tag};
use super::server_state::component;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::block_state::{get_property, with_property};
use atomic_data::{is_instance, BlockClass as C};
use atomic_protocol::packets::{encode_block_entity_data, encode_system_chat_text};
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{self as eng, rel, Dir};
use atomic_world::Dimension;

/// Who a command comes from when it is no player: a command block. No entity has this id.
pub const BLOCK: i32 = i32::MIN + 1;

/// Commands that ask for more than permission level 2, which is what command blocks have.
const HIGHER: [&str; 21] = [
    "ban", "ban-ip", "banlist", "deop", "kick", "op", "pardon", "pardon-ip", "save-all", "save-off", "save-on", "setidletimeout", "stop", "tick", "transfer",
    "whitelist", "debug", "jfr", "perf", "publish", "test",
];

/// A command block that is at it: what it is called, whether it listens, what it heard last and how
/// often its command came off.
#[derive(Debug, Clone)]
pub struct Speaker {
    pub name: Text,
    pub listens: bool,
    pub heard: Option<Tag>,
    pub runs: i32,
    /// Plugins: operators do not hear of it either.
    pub silent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Sequence,
    Auto,
    Redstone,
}

fn mode_of(st: u16) -> Mode {
    match atomic_data::block_def_for_state(st).name {
        "repeating_command_block" => Mode::Auto,
        "chain_command_block" => Mode::Sequence,
        _ => Mode::Redstone,
    }
}

fn on(c: Option<&Compound>, k: &str, default: bool) -> bool {
    c.and_then(|c| c.get(k)).and_then(Tag::as_f64).map_or(default, |v| v != 0.0)
}

fn conditional(st: u16) -> bool {
    get_property(st, "conditional") == Some("true")
}

fn facing(st: u16) -> Dir {
    get_property(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North)
}

/// `HH:mm:ss`, in the time of the world outside.
fn clock() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() % 86400);
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// How a player may touch them (`canUseGameMasterBlocks`).
fn master(g: &TenantInner, eid: i32) -> bool {
    g.players.get(&eid).is_some_and(|p| p.gamemode == 1 && g.allows(eid, crate::permissions::GAME_MASTER))
}

impl TenantInner {
    fn block_data(&mut self, dim: Dimension, pos: BlockPos) -> &mut Compound {
        self.block_entity_extra.entry((dim, pos)).or_default()
    }

    fn is_command_block(&self, dim: Dimension, pos: BlockPos) -> Option<u16> {
        let st = self.world_for(dim)?.get_block(pos);
        is_instance(st, C::CommandBlock).then_some(st)
    }

    fn successes(&self, dim: Dimension, pos: BlockPos) -> i32 {
        self.block_entity_extra.get(&(dim, pos)).and_then(|c| c.get("SuccessCount")).and_then(Tag::as_f64).unwrap_or(0.0) as i32
    }

    /// `markConditionMet`
    fn mark_condition(&mut self, dim: Dimension, pos: BlockPos, st: u16) -> bool {
        let met = !conditional(st) || {
            let back = rel(pos, facing(st).opposite());
            self.is_command_block(dim, back).is_some() && self.successes(dim, back) > 0
        };
        self.block_data(dim, pos).put("conditionMet", Tag::Byte(met as i8));
        met
    }
}

impl TenantRuntime {
    fn tick_soon(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) {
        let id = atomic_data::state_to_block_id(st);
        self.world_act(g, dim, interner, |w, cx| eng::schedule_tick(w, cx, pos, id, 1, eng::prio::NORMAL));
    }

    /// `CommandBlock.neighborChanged` and `setPlacedBy`
    pub(crate) fn command_block_power(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let Some(st) = g.is_command_block(dim, pos) else { return };
        let now = self.world_act(g, dim, interner, |w, cx| eng::has_neighbor_signal(w, cx, pos));
        let c = g.block_data(dim, pos);
        if on(Some(c), "powered", false) == now {
            return;
        }
        c.put("powered", Tag::Byte(now as i8));
        let auto = on(Some(c), "auto", mode_of(st) == Mode::Sequence);
        if now && !auto && mode_of(st) != Mode::Sequence {
            g.mark_condition(dim, pos, st);
            self.tick_soon(g, dim, pos, st, interner);
        }
    }

    /// `CommandBlock.setPlacedBy`
    pub(crate) fn command_block_placed(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let listens = g.rules(dim).get_bool(super::gamerules::rule::SEND_COMMAND_FEEDBACK);
        g.block_data(dim, pos).put("TrackOutput", Tag::Byte(listens as i8));
        self.command_block_power(g, dim, pos, interner);
    }

    /// `setAutomatic(true)` of one that was not: it starts by itself.
    fn becomes_automatic(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, was: bool, interner: &SectionInterner) {
        let Some(st) = g.is_command_block(dim, pos) else { return };
        let c = g.block_entity_extra.get(&(dim, pos));
        if !was && on(c, "auto", false) && !on(c, "powered", false) && mode_of(st) != Mode::Sequence {
            g.mark_condition(dim, pos, st);
            self.tick_soon(g, dim, pos, st, interner);
        }
    }

    /// Data given by a command: what was not automatic may be now.
    pub(crate) fn command_block_loaded(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, was: bool, interner: &SectionInterner) {
        if g.is_command_block(dim, pos).is_some() {
            self.becomes_automatic(g, dim, pos, was, interner);
        }
    }

    pub(crate) fn command_block_auto(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> bool {
        let chain = g.is_command_block(dim, pos).is_some_and(|s| mode_of(s) == Mode::Sequence);
        on(g.block_entity_extra.get(&(dim, pos)), "auto", chain)
    }

    /// `CommandBlock.tick`
    pub(crate) fn command_block_tick(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let Some(st) = g.is_command_block(dim, pos) else { return };
        let was_met = on(g.block_entity_extra.get(&(dim, pos)), "conditionMet", false);
        let mode = mode_of(st);
        if mode == Mode::Auto {
            g.mark_condition(dim, pos, st);
        }
        if mode != Mode::Sequence {
            if was_met {
                self.runs_block(g, dim, pos, st, interner);
            } else if conditional(st) {
                g.block_data(dim, pos).put("SuccessCount", Tag::Int(0));
            }
        }
        if mode == Mode::Auto && g.is_command_block(dim, pos) == Some(st) {
            let c = g.block_entity_extra.get(&(dim, pos));
            if on(c, "powered", false) || on(c, "auto", false) {
                self.tick_soon(g, dim, pos, st, interner);
            }
        }
        self.signal(g, dim, pos, interner);
    }

    /// `updateNeighbourForOutputSignal` with how often the command came off.
    fn signal(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let n = g.successes(dim, pos).clamp(0, 15) as u8;
        let now = g.meta.world_age.max(0) as u64;
        let ev = g.world_for_mut(dim).update_container_signal(pos, n, now, interner);
        self.broadcast_world_events_locked(g, dim, ev);
    }

    /// `CommandBlock.execute`: the command, then the chain in front.
    fn runs_block(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) {
        let command = |g: &TenantInner, p: BlockPos| {
            g.block_entity_extra.get(&(dim, p)).and_then(|c| c.get("Command")).and_then(Tag::as_str).unwrap_or("").to_string()
        };
        if command(g, pos).is_empty() {
            g.block_data(dim, pos).put("SuccessCount", Tag::Int(0));
        } else {
            self.performs(g, dim, pos, st, interner);
        }
        // executeChain
        let (mut at, mut d) = (pos, facing(st));
        for _ in 0..g.rules(dim).get_int(super::gamerules::rule::MAX_COMMAND_CHAIN_LENGTH).max(0) {
            at = rel(at, d);
            let Some(st) = g.is_command_block(dim, at).filter(|s| mode_of(*s) == Mode::Sequence) else { break };
            let c = g.block_entity_extra.get(&(dim, at));
            if on(c, "powered", false) || on(c, "auto", true) {
                if g.mark_condition(dim, at, st) {
                    if !self.performs(g, dim, at, st, interner) {
                        break;
                    }
                    self.signal(g, dim, at, interner);
                } else if conditional(st) {
                    g.block_data(dim, at).put("SuccessCount", Tag::Int(0));
                }
            }
            d = facing(st);
        }
    }

    /// `BaseCommandBlock.performCommand` of a block.
    fn performs(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) -> bool {
        let mut c = std::mem::take(g.block_data(dim, pos));
        let yaw = match facing(st) {
            Dir::South => 0.0,
            Dir::West => 90.0,
            Dir::North => 180.0,
            Dir::East => 270.0,
            _ => 270.0,
        };
        let src = Source {
            entity: None,
            dim,
            pos: (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5),
            rot: (yaw, 0.0),
            eye_height: 0.0,
            eyes: false,
        };
        let done = self.perform(g, &mut c, src, interner);
        // The command may have taken the block away.
        if g.is_command_block(dim, pos).is_some() {
            let now = std::mem::take(g.block_data(dim, pos));
            for (k, v) in now.0 {
                c.put(k, v);
            }
            *g.block_data(dim, pos) = c;
            g.block_changed(dim, pos);
        }
        done
    }

    /// `BaseCommandBlock.performCommand`
    pub(crate) fn perform(&self, g: &mut TenantInner, c: &mut Compound, src: Source, interner: &SectionInterner) -> bool {
        let now = g.meta.world_age;
        if c.get("LastExecution").and_then(Tag::as_f64) == Some(now as f64) {
            return false;
        }
        let line = c.get("Command").and_then(Tag::as_str).unwrap_or("").to_string();
        let listens = on(Some(c), "TrackOutput", true);
        if line.eq_ignore_ascii_case("Searge") {
            c.put("LastOutput", Tag::String("#itzlipofutzli".into()));
            c.put("SuccessCount", Tag::Int(1));
            return true;
        }
        let mut runs = 0;
        if g.settings.enable_command_block && !line.is_empty() {
            c.remove("LastOutput");
            let name = c.get("CustomName").map_or_else(|| Text::lit("@"), component);
            let before = (g.exec_source.replace(src), g.speaker.replace(Speaker { silent: false, name, listens, heard: None, runs: 0 }), g.quiet);
            g.quiet = false;
            self.run_line(g, BLOCK, line.strip_prefix('/').unwrap_or(&line), interner);
            let after = std::mem::replace(&mut g.speaker, before.1);
            (g.exec_source, g.quiet) = (before.0, before.2);
            if let Some(s) = after {
                runs = s.runs;
                if let Some(h) = s.heard {
                    c.put("LastOutput", h);
                }
            }
        }
        c.put("SuccessCount", Tag::Int(runs));
        if on(Some(c), "UpdateLastExecution", true) {
            c.put("LastExecution", Tag::Long(now));
        } else {
            c.remove("LastExecution");
        }
        g.survival_dirty = true;
        true
    }

    /// Commands a block may give; what others may is up to who they are.
    pub(crate) fn block_may(root: &str) -> bool {
        !HIGHER.contains(&root)
    }

    /// What a command answers goes into its block, and to operators.
    pub(crate) fn block_hears(&self, g: &mut TenantInner, msg: Text, failed: bool, broadcast: bool) {
        use super::gamerules::rule;
        let dim = g.command_dimension(BLOCK);
        let feedback = g.rules(dim).get_bool(rule::SEND_COMMAND_FEEDBACK);
        let tell = broadcast && feedback && g.rules(dim).get_bool(rule::COMMAND_BLOCK_OUTPUT);
        let Some(s) = &mut g.speaker else { return };
        let speaks = s.name.clone();
        if s.listens && (failed || feedback) {
            let msg = if failed { super::commands::in_red(msg.clone()) } else { msg.clone() };
            let mut c = Compound::new();
            c.put("text", Tag::String(format!("[{}] ", clock())));
            c.put("extra", Tag::List(vec![text_tag(&msg)]));
            s.heard = Some(Tag::Compound(c));
        }
        if tell && !failed && !s.silent {
            let who = g.exec_source.as_ref().and_then(|s| s.entity);
            let name = who.and_then(|e| g.entity_view(e)).map_or(speaks, |v| v.display_name());
            let pkt = encode_system_chat_text(&Text::tr("chat.type.admin", vec![name, msg]).color("gray").flag("italic"), false, self.compression());
            for p in g.players.values().filter(|p| g.allows(p.entity_id, crate::permissions::HEARS_COMMANDS)) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }

    /// `ServerPlayer.openCommandBlock`; false when that is not for this player.
    pub(crate) fn opens_command_block(&self, g: &mut TenantInner, eid: i32, dim: Dimension, pos: BlockPos) -> bool {
        if !master(g, eid) {
            return false;
        }
        let Some(mut c) = super::entity_nbt::be_nbt(g, dim, pos) else { return false };
        c.0.retain(|(k, _)| !matches!(k.as_str(), "id" | "x" | "y" | "z" | "components"));
        let st = g.world_for_mut(dim).get_block(pos);
        let Some(ty) = atomic_world::wire::block_entity_type(st) else { return false };
        let mut b = Vec::new();
        Tag::Compound(c).write_payload(&mut b);
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(encode_block_entity_data(pos, ty, &b, self.compression()));
        }
        true
    }

    fn may_edit(&self, g: &TenantInner, eid: i32) -> bool {
        let why = if !g.settings.enable_command_block {
            "advMode.notEnabled"
        } else if !master(g, eid) {
            "advMode.notAllowed"
        } else {
            return true;
        };
        self.tells(g, eid, Text::tr(why, vec![]));
        false
    }

    fn tells(&self, g: &TenantInner, eid: i32, t: Text) {
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(encode_system_chat_text(&t, false, self.compression()));
        }
    }

    /// `handleSetCommandBlock`; `flags`: listens, conditional, automatic.
    pub fn handle_set_command_block(&self, eid: i32, pos: BlockPos, command: &str, mode: i32, flags: u8, interner: &SectionInterner) {
        let g = &mut *self.inner.lock();
        if !self.may_edit(g, eid) {
            return;
        }
        let dim = g.players[&eid].dimension;
        let Some(st) = g.is_command_block(dim, pos) else { return };
        let (listens, cond, auto) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
        let (name, new_mode) = match mode {
            0 => ("chain_command_block", Mode::Sequence),
            1 => ("repeating_command_block", Mode::Auto),
            _ => ("command_block", Mode::Redstone),
        };
        let was_auto = self.command_block_auto(g, dim, pos);
        let was = mode_of(st);
        let mut c = g.block_entity_extra.get(&(dim, pos)).cloned().unwrap_or_default();
        let ns = atomic_data::default_state_by_name(name).unwrap_or(st);
        let ns = with_property(ns, "facing", facing(st).name()).unwrap_or(ns);
        let ns = with_property(ns, "conditional", if cond { "true" } else { "false" }).unwrap_or(ns);
        if ns != st {
            self.set_state(g, dim, interner, pos, ns, 2);
            if let Some(b) = super::cmd_world::default_block_entity(ns) {
                g.block_entities.insert((dim, pos), b);
            }
        }
        c.put("Command", Tag::String(command.to_string()));
        c.put("SuccessCount", Tag::Int(0));
        c.put("TrackOutput", Tag::Byte(listens as i8));
        if !listens {
            c.remove("LastOutput");
        }
        c.put("auto", Tag::Byte(auto as i8));
        let powered = on(Some(&c), "powered", false);
        g.block_entity_extra.insert((dim, pos), c);
        self.becomes_automatic(g, dim, pos, was_auto, interner);
        if was != new_mode && new_mode == Mode::Auto && (powered || auto) {
            g.mark_condition(dim, pos, ns);
            self.tick_soon(g, dim, pos, ns, interner);
        }
        g.block_changed(dim, pos);
        g.survival_dirty = true;
        if !command.is_empty() {
            self.tells(g, eid, Text::tr("advMode.setCommand.success", vec![Text::lit(command)]));
        }
    }

    /// `handleSetCommandMinecart`
    pub fn handle_set_command_minecart(&self, eid: i32, id: i32, command: &str, listens: bool) {
        let g = &mut *self.inner.lock();
        if !self.may_edit(g, eid) || !g.vehicles.iter().any(|v| v.entity_id == id && v.kind == crate::mob_ai::VehicleKind::CommandMinecart) {
            return;
        }
        let c = g.extras.entry(id).or_default();
        c.put("Command", Tag::String(command.to_string()));
        c.put("SuccessCount", Tag::Int(0));
        c.put("TrackOutput", Tag::Byte(listens as i8));
        if !listens {
            c.remove("LastOutput");
        }
        g.survival_dirty = true;
        self.tells(g, eid, Text::tr("advMode.setCommand.success", vec![Text::lit(command)]));
    }

    /// `MinecartCommandBlock.activateMinecart` on a powered rail.
    pub(crate) fn minecart_commands(&self, g: &mut TenantInner, id: i32, interner: &SectionInterner) {
        let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) else { return };
        // Once in four ticks.
        let now = g.meta.world_age;
        if now - v.phys.last_activated < 4 {
            return;
        }
        v.phys.last_activated = now;
        let src = Source { entity: Some(id), dim: v.dimension, pos: (v.x, v.y, v.z), rot: (v.yaw, v.pitch), eye_height: 0.0, eyes: false };
        let mut c = g.extras.remove(&id).map(|b| *b).unwrap_or_default();
        self.perform(g, &mut c, src, interner);
        g.extras.insert(id, Box::new(c));
    }
}

/// The name of whatever block is speaking.
/// Whether nobody hears what the commands of `src` answer, as in functions. Then the answer need not be made.
pub(super) fn unheard(g: &TenantInner, src: i32) -> bool {
    src == BLOCK && g.speaker.as_ref().is_none_or(|s| s.silent && !s.listens)
}

pub fn speaker_name(g: &TenantInner) -> Text {
    g.speaker.as_ref().map_or_else(|| Text::lit("Server"), |s| s.name.clone())
}

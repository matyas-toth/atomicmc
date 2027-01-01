//! `ServerScoreboard` and `/scoreboard`: objectives, scores, where they are shown and what clients
//! hear about them. Clients only follow objectives that are on display somewhere.

use super::args::Source;
use super::cmd_entity::Want;
use super::nbt::{parse_snbt, Tag};
use super::selector::EntityView;
use super::server_state::{component, Comp, FORMATS};
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, PacketWriter};
use bytes::Bytes;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// `NumberFormat`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Format {
    Blank,
    /// The style, as SNBT
    Styled(String),
    Fixed(Comp),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Objective {
    pub name: String,
    pub criteria: String,
    pub display: Comp,
    #[serde(default)]
    pub hearts: bool,
    #[serde(default)]
    pub auto_update: bool,
    #[serde(default)]
    pub format: Option<Format>,
}

impl Objective {
    pub fn new(name: &str, criteria: &str, display: Comp) -> Self {
        let hearts = criteria == "health";
        Objective { name: name.into(), criteria: criteria.into(), display, hearts, auto_update: false, format: None }
    }

    /// `getFormattedDisplayName`
    pub fn shown(&self) -> Text {
        Text::tr("chat.square_brackets", vec![self.display.text().hover_text(&Text::lit(&self.name))])
    }

    fn read_only(&self) -> bool {
        matches!(self.criteria.as_str(), "health" | "food" | "air" | "armor" | "xp" | "level")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Score {
    pub value: i32,
    /// `/trigger` may use it.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub display: Option<Comp>,
    #[serde(default)]
    pub format: Option<Format>,
}

/// As many holders as are no longer found by looking at each.
const MANY: usize = 32;

/// Empty worlds have an empty one, without any allocation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Scoreboard {
    pub objectives: Vec<Objective>,
    /// Holders in the order they first appeared, with their scores by objective.
    pub holders: Vec<(String, Vec<(String, Score)>)>,
    /// Where each holder is. Empty until there are [`MANY`].
    #[serde(skip)]
    places: FxHashMap<String, usize>,
    /// Slots of `DisplaySlot` and what they show.
    pub slots: Vec<(u8, String)>,
}

fn write_format(w: &mut PacketWriter, f: &Option<Format>) {
    w.write_bool(f.is_some());
    match f {
        None => {}
        Some(Format::Blank) => w.write_varint(0),
        Some(Format::Styled(s)) => {
            w.write_varint(1);
            let t = parse_snbt(s).unwrap_or(Tag::Compound(Default::default()));
            let mut v = vec![t.type_id()];
            t.write_payload(&mut v);
            w.write_bytes(&v);
        }
        Some(Format::Fixed(c)) => {
            w.write_varint(2);
            c.text().write_nbt(w);
        }
    }
}

/// `DisplaySlot.CODEC`
pub fn slot_id(name: &str) -> Option<u8> {
    match name {
        "list" => Some(0),
        "sidebar" => Some(1),
        "below_name" => Some(2),
        n => FORMATS[..16].iter().position(|c| Some(*c) == n.strip_prefix("sidebar.team.")).map(|i| i as u8 + 3),
    }
}

/// `Object2ObjectOpenHashMap(16, 0.5f)` iteration order.
fn order(keys: &[&str]) -> Vec<usize> {
    let mut l = slots_of(keys);
    l.reverse();
    l
}

/// The same map gone through by a stream, which starts at the other end.
fn streamed(keys: &[&str]) -> Vec<usize> {
    slots_of(keys)
}

fn slots_of(keys: &[&str]) -> Vec<usize> {
    let mut size = 32usize;
    while keys.len() as f32 > size as f32 * 0.5 {
        size *= 2;
    }
    let mut table: Vec<Option<usize>> = vec![None; size];
    for (i, k) in keys.iter().enumerate() {
        let h = (super::nbt::java_string_hash(k) as u32).wrapping_mul(0x9E37_79B9);
        let mut p = (h ^ (h >> 16)) as usize & (size - 1);
        while table[p].is_some() {
            p = (p + 1) & (size - 1);
        }
        table[p] = Some(i);
    }
    table.into_iter().flatten().collect()
}

impl Scoreboard {
    pub fn is_empty(&self) -> bool {
        self.objectives.is_empty() && self.holders.is_empty()
    }

    pub fn objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.iter().find(|o| o.name == name)
    }

    fn place(&self, who: &str) -> Option<usize> {
        if self.places.is_empty() {
            return self.holders.iter().position(|h| h.0 == who);
        }
        self.places.get(who).copied()
    }

    /// Forget a holder and all its scores.
    fn remove(&mut self, i: usize) {
        let (who, _) = self.holders.remove(i);
        if self.places.remove(&who).is_some() {
            self.places.values_mut().for_each(|p| *p -= (*p > i) as usize);
        }
    }

    pub fn score(&self, who: &str, objective: &str) -> Option<&Score> {
        self.holders[self.place(who)?].1.iter().find(|s| s.0 == objective).map(|s| &s.1)
    }

    /// Whether `/trigger` may not use a score; None when there is none.
    pub fn locked(&self, who: &str, objective: &str) -> Option<bool> {
        self.score(who, objective).map(|s| !s.enabled)
    }

    pub fn score_mut(&mut self, who: &str, objective: &str) -> Option<&mut Score> {
        let i = self.place(who)?;
        self.holders[i].1.iter_mut().find(|s| s.0 == objective).map(|s| &mut s.1)
    }

    /// `getOrCreatePlayerScore`; true when it is new.
    pub fn touch(&mut self, who: &str, objective: &str) -> (&mut Score, bool) {
        if self.holders.len() >= MANY && self.places.is_empty() {
            self.places = self.holders.iter().enumerate().map(|(i, h)| (h.0.clone(), i)).collect();
        }
        let i = self.place(who).unwrap_or_else(|| {
            if !self.places.is_empty() {
                self.places.insert(who.into(), self.holders.len());
            }
            self.holders.push((who.into(), Vec::new()));
            self.holders.len() - 1
        });
        let l = &mut self.holders[i].1;
        let k = l.iter().position(|s| s.0 == objective);
        let new = k.is_none();
        let k = k.unwrap_or_else(|| {
            l.push((objective.into(), Score::default()));
            l.len() - 1
        });
        (&mut l[k].1, new)
    }

    fn on_display(&self, objective: &str) -> bool {
        self.slots.iter().any(|s| s.1 == objective)
    }

    fn objective_packet(o: &Objective, method: u8, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::SET_OBJECTIVE, comp, |w| {
            w.write_str(&o.name);
            w.write_u8(method);
            if method != 1 {
                o.display.text().write_nbt(w);
                w.write_varint(o.hearts as i32);
                write_format(w, &o.format);
            }
        })
    }

    fn slot_packet(slot: u8, objective: &str, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::SET_DISPLAY_OBJECTIVE, comp, |w| {
            w.write_varint(slot as i32);
            w.write_str(objective);
        })
    }

    fn score_packet(who: &str, objective: &str, s: &Score, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::SET_SCORE, comp, |w| {
            w.write_str(who);
            w.write_str(objective);
            w.write_varint(s.value);
            w.write_bool(s.display.is_some());
            if let Some(d) = &s.display {
                d.text().write_nbt(w);
            }
            write_format(w, &s.format);
        })
    }

    fn reset_packet(who: &str, objective: Option<&str>, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::RESET_SCORE, comp, |w| {
            w.write_str(who);
            w.write_bool(objective.is_some());
            if let Some(o) = objective {
                w.write_str(o);
            }
        })
    }

    /// `getStartTrackingPackets`
    fn start(&self, o: &Objective, comp: Option<usize>) -> Vec<Bytes> {
        let mut out = vec![Self::objective_packet(o, 0, comp)];
        let mut slots: Vec<u8> = self.slots.iter().filter(|s| s.1 == o.name).map(|s| s.0).collect();
        slots.sort_unstable();
        out.extend(slots.into_iter().map(|s| Self::slot_packet(s, &o.name, comp)));
        for (who, l) in &self.holders {
            out.extend(l.iter().filter(|s| s.0 == o.name).map(|s| Self::score_packet(who, &o.name, &s.1, comp)));
        }
        out
    }

    /// Show again what belongs into the sidebar, if anything does.
    pub fn sidebar_packet(&self, comp: Option<usize>) -> Option<Bytes> {
        let (slot, name) = self.slots.iter().find(|s| s.0 == 1)?;
        Some(Self::slot_packet(*slot, name, comp))
    }

    /// `PlayerList.updateEntireScoreboard`: what a new client has to know.
    pub fn join_packets(&self, comp: Option<usize>) -> Vec<Bytes> {
        let mut seen: Vec<&str> = Vec::new();
        let mut slots = self.slots.clone();
        slots.sort_unstable();
        for (_, o) in &slots {
            if !seen.contains(&o.as_str()) {
                seen.push(self.objective(o).map_or("", |o| &o.name));
            }
        }
        seen.iter().filter_map(|o| self.objective(o)).flat_map(|o| self.start(o, comp)).collect()
    }
}

fn tell(g: &TenantInner, pkt: Bytes) {
    g.players.values().for_each(|p| {
        let _ = p.tx.try_send(pkt.clone());
    });
}

/// `getScoreboardName`
pub fn holder_name(e: &EntityView) -> String {
    if e.kind == super::selector::EntityKind::Player { e.name.clone().unwrap_or_default() } else { e.uuid.to_string() }
}

/// A name as it is, or as the player writes it who is called that.
fn named<'a>(g: &'a TenantInner, tok: &'a str) -> &'a str {
    g.players.values().find(|p| p.username.eq_ignore_ascii_case(tok)).map_or(tok, |p| &p.username)
}

/// An objective that is there, and can be written to if it is to be.
pub(super) fn objective<'a>(g: &'a TenantInner, name: &str, write: bool) -> Result<&'a Objective, Text> {
    let o = g.scoreboard.objective(name).ok_or_else(|| err("arguments.objective.notFound", vec![Text::lit(name)]))?;
    if write && o.read_only() {
        return Err(err("arguments.objective.readonly", vec![Text::lit(name)]));
    }
    Ok(o)
}

/// Somebody or something with scores, and how messages call them.
type Holder = (String, Text);

fn err(key: &str, args: Vec<Text>) -> Text {
    Text::tr(key, args)
}

fn num(v: impl atomic_protocol::text::Arg) -> Text {
    v.text()
}

impl TenantRuntime {
    /// `ScoreAccess.set`; clients hear of it when the objective is on display.
    pub(crate) fn set_score(&self, g: &mut TenantInner, who: &str, objective: &str, f: impl FnOnce(i32) -> i32) -> i32 {
        let auto = g.scoreboard.objective(objective).filter(|o| o.auto_update).is_some();
        let (s, new) = g.scoreboard.touch(who, objective);
        let v = f(s.value);
        let changed = new || v != s.value;
        s.value = v;
        if changed && auto {
            // displayAutoUpdate: the name follows the player's
            s.display = None;
        }
        if changed && g.scoreboard.on_display(objective) {
            self.show_score(g, who, objective);
        }
        g.survival_dirty = true;
        v
    }

    fn show_score(&self, g: &TenantInner, who: &str, objective: &str) {
        if let Some(s) = g.scoreboard.score(who, objective).filter(|_| g.scoreboard.on_display(objective)) {
            tell(g, Scoreboard::score_packet(who, objective, s, self.compression()));
        }
    }

    /// Every score of a criterion, for those who are on the board anyway.
    pub(crate) fn criterion_score(&self, g: &mut TenantInner, who: &str, criteria: &str, f: impl Fn(i32) -> i32) {
        if g.scoreboard.objectives.is_empty() {
            return;
        }
        let l: Vec<String> = g.scoreboard.objectives.iter().filter(|o| o.criteria == criteria).map(|o| o.name.clone()).collect();
        for o in l {
            self.set_score(g, who, &o, &f);
        }
    }

    /// Criteria that follow the state of players (`ServerPlayer.doTick`).
    pub(crate) fn tick_scores(&self, g: &mut TenantInner) {
        const STATES: [&str; 6] = ["health", "food", "air", "armor", "xp", "level"];
        if !g.scoreboard.objectives.iter().any(|o| STATES.contains(&o.criteria.as_str())) {
            return;
        }
        let facts = |p: &ConnectedPlayer| {
            let v = &p.vitals;
            (p.username.clone(), [
                (v.health + v.absorption).ceil() as i32,
                v.food,
                v.air_ticks as i32,
                p.inventory.total_armor().0.floor() as i32,
                v.xp_total,
                v.xp_level,
            ])
        };
        let l: Vec<_> = g.players.values().map(facts).collect();
        for (who, now) in l {
            for (k, v) in STATES.iter().zip(now) {
                let due = |o: &&Objective| o.criteria == *k && g.scoreboard.score(&who, &o.name).is_none_or(|s| s.value != v);
                if g.scoreboard.objectives.iter().any(|o| due(&o)) {
                    self.criterion_score(g, &who, k, |_| v);
                }
            }
        }
    }

    /// `ScoreHolderArgument`: names, `*` for everybody known, or a selector.
    pub(crate) fn score_holders(&self, g: &TenantInner, src: &Source, tok: &str) -> Result<Vec<Holder>, Text> {
        self.holders(g, src, tok, true)
    }

    /// The same. How messages call them is left out unless they are `shown`.
    fn holders(&self, g: &TenantInner, src: &Source, tok: &str, shown: bool) -> Result<Vec<Holder>, Text> {
        let nothing = || Text::Concat(Vec::new());
        if tok == "*" {
            let keys: Vec<&str> = g.scoreboard.holders.iter().map(|h| h.0.as_str()).collect();
            if keys.is_empty() {
                return Err(err("argument.scoreHolder.empty", vec![]));
            }
            return Ok(streamed(&keys).into_iter().map(|i| (keys[i].to_string(), Text::lit(keys[i]))).collect());
        }
        if tok.starts_with('@') {
            let l = self.targets(g, src, tok, Want::Entities)?;
            return Ok(l.iter().map(|e| (holder_name(e), if shown { e.holder_display() } else { nothing() })).collect());
        }
        let name = named(g, tok);
        if !shown {
            return Ok(vec![(name.into(), nothing())]);
        }
        let known = |e: &EntityView| holder_name(e).eq_ignore_ascii_case(tok);
        let player = g.players.values().find(|p| p.username == name);
        let text = player.and_then(|p| g.entity_view(p.entity_id)).filter(known).map_or_else(|| Text::lit(tok), |e| e.holder_display());
        Ok(vec![(name.into(), text)])
    }

    /// `ScoreHolderArgument.getName`: the first of them.
    pub(super) fn score_holder<'a>(&self, g: &'a TenantInner, src: &Source, tok: &'a str) -> Result<Cow<'a, str>, Text> {
        if tok == "*" || tok.starts_with('@') {
            return Ok(Cow::Owned(self.holders(g, src, tok, false)?.swap_remove(0).0));
        }
        Ok(Cow::Borrowed(named(g, tok)))
    }

    pub(crate) fn find_objective(&self, g: &TenantInner, name: &str, write: bool) -> Result<Objective, Text> {
        objective(g, name, write).cloned()
    }

    pub(crate) fn cmd_scoreboard(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) -> Result<(), Text> {
        let comp = self.compression();
        let ok = |g: &mut TenantInner, key: &str, args: Vec<Text>, n: i32, tell: bool| {
            g.result = Some(n);
            self.cmd_success(g, src_eid, Text::tr(format!("commands.scoreboard.{key}"), args), tell);
        };
        let heard = !super::command_blocks::unheard(g, src_eid);
        // The same for when nobody hears it.
        let quietly = |g: &mut TenantInner, n: i32| (g.outcome, g.result) = ((true, n), None);
        let unknown = || err("command.unknown.command", vec![]);
        // Texts and formats run to the end of the line.
        let tail = |n: usize| {
            let mut rest = line;
            for _ in 0..n {
                rest = rest.split_once(' ').map_or("", |x| x.1);
            }
            rest
        };
        let text = |g: &TenantInner, s: &str| -> Result<(Text, Comp), Text> {
            let t = parse_snbt(s).map_err(|_| unknown())?;
            if !super::resolve::depends(&t) {
                return Ok((component(&t), Comp(s.to_string())));
            }
            let t = self.text_now(g, src, t)?;
            Ok((component(&t), Comp(super::nbt::to_snbt(&t))))
        };
        let format = |g: &TenantInner, rest: &[&str], from: usize| -> Result<Option<Format>, Text> {
            Ok(match rest.first() {
                None => None,
                Some(&"blank") => Some(Format::Blank),
                Some(&"styled") => Some(Format::Styled(tail(from + 1).into())),
                Some(&"fixed") => Some(Format::Fixed(text(g, tail(from + 1))?.1)),
                _ => return Err(unknown()),
            })
        };
        match a {
            ["objectives", "list"] => {
                let l = &g.scoreboard.objectives;
                if l.is_empty() {
                    ok(g, "objectives.list.empty", vec![], 0, false);
                    return Ok(());
                }
                let keys: Vec<&str> = l.iter().map(|o| o.name.as_str()).collect();
                let shown: Vec<Text> = order(&keys).into_iter().map(|i| l[i].shown()).collect();
                let n = l.len() as i32;
                ok(g, "objectives.list.success", vec![num(n), super::cmd_admin::format_list(shown)], n, false);
            }
            ["objectives", "add", name, criteria, rest @ ..] => {
                if g.scoreboard.objective(name).is_some() {
                    return Err(err("commands.scoreboard.objectives.add.duplicate", vec![]));
                }
                let display = if rest.is_empty() { Comp::lit(name) } else { text(g, tail(5))?.1 };
                let o = Objective::new(name, criteria, display);
                let shown = o.shown();
                g.scoreboard.objectives.push(o);
                g.survival_dirty = true;
                let n = g.scoreboard.objectives.len() as i32;
                ok(g, "objectives.add.success", vec![shown], n, true);
            }
            ["objectives", "remove", name] => {
                let o = self.find_objective(g, name, false)?;
                if g.scoreboard.on_display(name) {
                    tell(g, Scoreboard::objective_packet(&o, 1, comp));
                }
                g.scoreboard.slots.retain(|s| s.1 != *name);
                g.scoreboard.objectives.retain(|x| x.name != *name);
                g.scoreboard.holders.iter_mut().for_each(|h| h.1.retain(|s| s.0 != *name));
                g.survival_dirty = true;
                let n = g.scoreboard.objectives.len() as i32;
                ok(g, "objectives.remove.success", vec![o.shown()], n, true);
            }
            ["objectives", "setdisplay", slot, rest @ ..] => {
                let id = slot_id(slot).ok_or_else(unknown)?;
                let old = g.scoreboard.slots.iter().find(|s| s.0 == id).map(|s| s.1.clone());
                let new = rest.first().map(|n| self.find_objective(g, n, false)).transpose()?;
                match (&old, &new) {
                    (None, None) => return Err(err("commands.scoreboard.objectives.display.alreadyEmpty", vec![])),
                    (Some(a), Some(b)) if *a == b.name => return Err(err("commands.scoreboard.objectives.display.alreadySet", vec![])),
                    _ => {}
                }
                let known = new.as_ref().is_some_and(|o| g.scoreboard.on_display(&o.name));
                g.scoreboard.slots.retain(|s| s.0 != id);
                if let Some(o) = &new {
                    g.scoreboard.slots.push((id, o.name.clone()));
                }
                if let Some(o) = &old {
                    if g.scoreboard.on_display(o) {
                        tell(g, Scoreboard::slot_packet(id, new.as_ref().map_or("", |o| &o.name), comp));
                    } else if let Some(o) = g.scoreboard.objective(o) {
                        tell(g, Scoreboard::objective_packet(o, 1, comp));
                    }
                }
                if let Some(o) = &new {
                    if known {
                        tell(g, Scoreboard::slot_packet(id, &o.name, comp));
                    } else {
                        g.scoreboard.start(o, comp).into_iter().for_each(|p| tell(g, p));
                    }
                }
                g.survival_dirty = true;
                match new {
                    Some(o) => ok(g, "objectives.display.set", vec![Text::lit(*slot), o.display.text()], 0, true),
                    None => ok(g, "objectives.display.cleared", vec![Text::lit(*slot)], 0, true),
                }
            }
            ["objectives", "modify", name, what, rest @ ..] => {
                let old = self.find_objective(g, name, false)?;
                let mut o = old.clone();
                let (key, args): (&str, Vec<Text>) = match (*what, rest) {
                    ("displayname", [_, ..]) => {
                        o.display = text(g, tail(5))?.1;
                        if o.display.text().to_plain() == old.display.text().to_plain() && o.display == old.display {
                            g.outcome = (true, 0);
                            return Ok(());
                        }
                        ("displayname", vec![Text::lit(*name), o.shown()])
                    }
                    ("rendertype", [t]) => {
                        o.hearts = *t == "hearts";
                        if o.hearts == old.hearts {
                            g.outcome = (true, 0);
                            return Ok(());
                        }
                        ("rendertype", vec![o.shown()])
                    }
                    ("displayautoupdate", [v]) => {
                        o.auto_update = *v == "true";
                        if o.auto_update == old.auto_update {
                            g.outcome = (true, 0);
                            return Ok(());
                        }
                        let on = if o.auto_update { "displayAutoUpdate.enable" } else { "displayAutoUpdate.disable" };
                        (on, vec![Text::lit(*name), o.shown()])
                    }
                    ("numberformat", f) => {
                        o.format = format(g, f, 5)?;
                        (if o.format.is_some() { "objectiveFormat.set" } else { "objectiveFormat.clear" }, vec![Text::lit(*name)])
                    }
                    _ => return Err(unknown()),
                };
                if g.scoreboard.on_display(name) && *what != "displayautoupdate" {
                    tell(g, Scoreboard::objective_packet(&o, 2, comp));
                }
                if let Some(x) = g.scoreboard.objectives.iter_mut().find(|x| x.name == *name) {
                    *x = o;
                }
                g.survival_dirty = true;
                ok(g, &format!("objectives.modify.{key}"), args, 0, true);
            }
            ["players", "list"] => {
                let keys: Vec<&str> = g.scoreboard.holders.iter().map(|h| h.0.as_str()).collect();
                if keys.is_empty() {
                    ok(g, "players.list.empty", vec![], 0, false);
                    return Ok(());
                }
                let l: Vec<Text> = streamed(&keys).into_iter().map(|i| Text::lit(keys[i])).collect();
                let n = l.len() as i32;
                ok(g, "players.list.success", vec![num(n), super::cmd_admin::format_list(l)], n, false);
            }
            ["players", "list", who] => {
                let (who, shown) = self.holders(g, src, who, heard)?.swap_remove(0);
                let l: Vec<(Text, i32)> = g.scoreboard.holders.iter().filter(|h| h.0 == who).flat_map(|h| &h.1)
                    .filter_map(|(o, s)| Some((g.scoreboard.objective(o)?.shown(), s.value)))
                    .collect();
                if l.is_empty() {
                    ok(g, "players.list.entity.empty", vec![shown], 0, false);
                    return Ok(());
                }
                let n = l.len() as i32;
                ok(g, "players.list.entity.success", vec![shown, num(n)], n, false);
                for (o, v) in l {
                    ok(g, "players.list.entity.entry", vec![o, num(v)], n, false);
                }
            }
            ["players", "get", who, name] => {
                let (who, shown) = self.holders(g, src, who, heard)?.swap_remove(0);
                let o = objective(g, name, false)?;
                let v = g.scoreboard.score(&who, name).map(|s| s.value);
                let v = v.ok_or_else(|| err("commands.scoreboard.players.get.null", vec![Text::lit(*name), shown.clone()]))?;
                if !heard {
                    quietly(g, v);
                    return Ok(());
                }
                let args = vec![shown, num(v), o.shown()];
                ok(g, "players.get.success", args, v, false);
            }
            ["players", op @ ("set" | "add" | "remove"), who, name, v] => {
                let who = self.holders(g, src, who, heard)?;
                objective(g, name, true)?;
                let v: i32 = v.parse().map_err(|_| unknown())?;
                let mut sum = 0i32;
                for (h, _) in &who {
                    let now = self.set_score(g, h, name, |old| match *op {
                        "set" => v,
                        "add" => old.wrapping_add(v),
                        _ => old.wrapping_sub(v),
                    });
                    sum = sum.wrapping_add(now);
                }
                if !heard {
                    quietly(g, sum);
                    return Ok(());
                }
                let o = self.find_objective(g, name, true)?;
                let one = who.len() == 1;
                let target = if one { who[0].1.clone() } else { num(who.len()) };
                let args = match (*op, one) {
                    ("set", _) => vec![o.shown(), target, num(v)],
                    (_, true) => vec![num(v), o.shown(), target, num(sum)],
                    _ => vec![num(v), o.shown(), target],
                };
                let kind = if one { "single" } else { "multiple" };
                ok(g, &format!("players.{op}.success.{kind}"), args, sum, true);
            }
            ["players", "reset", who, rest @ ..] => {
                let who = self.holders(g, src, who, heard)?;
                let one = who.len() == 1;
                let target = if one { who[0].1.clone() } else { num(who.len()) };
                let kind = if one { "single" } else { "multiple" };
                let n = who.len() as i32;
                match rest.first() {
                    None => {
                        for (h, _) in &who {
                            if let Some(i) = g.scoreboard.place(h) {
                                g.scoreboard.remove(i);
                                tell(g, Scoreboard::reset_packet(h, None, comp));
                            }
                        }
                        ok(g, &format!("players.reset.all.{kind}"), vec![target], n, true);
                    }
                    Some(name) => {
                        let o = self.find_objective(g, name, false)?;
                        for (h, _) in &who {
                            let Some(i) = g.scoreboard.place(h) else { continue };
                            let l = &mut g.scoreboard.holders[i].1;
                            let had = l.len();
                            l.retain(|s| s.0 != *name);
                            let (gone, empty) = (l.len() < had, l.is_empty());
                            if empty {
                                g.scoreboard.remove(i);
                                tell(g, Scoreboard::reset_packet(h, None, comp));
                            } else if gone && g.scoreboard.on_display(name) {
                                tell(g, Scoreboard::reset_packet(h, Some(name), comp));
                            }
                        }
                        ok(g, &format!("players.reset.specific.{kind}"), vec![o.shown(), target], n, true);
                    }
                }
                g.survival_dirty = true;
            }
            ["players", "enable", who, name] => {
                let who = self.holders(g, src, who, heard)?;
                let o = self.find_objective(g, name, false)?;
                if o.criteria != "trigger" {
                    return Err(err("commands.scoreboard.players.enable.invalid", vec![]));
                }
                let mut n = 0;
                for (h, _) in &who {
                    let (s, _) = g.scoreboard.touch(h, name);
                    n += !std::mem::replace(&mut s.enabled, true) as i32;
                }
                if n == 0 {
                    return Err(err("commands.scoreboard.players.enable.failed", vec![]));
                }
                g.survival_dirty = true;
                if who.len() == 1 {
                    ok(g, "players.enable.success.single", vec![o.shown(), who[0].1.clone()], n, true);
                } else {
                    ok(g, "players.enable.success.multiple", vec![o.shown(), num(who.len())], n, true);
                }
            }
            ["players", "operation", who, name, op, other, other_name] => {
                let who = self.holders(g, src, who, heard)?;
                objective(g, name, true)?;
                let from = self.holders(g, src, other, false)?;
                objective(g, other_name, false)?;
                let mut sum = 0i32;
                for (h, _) in &who {
                    let mut v = g.scoreboard.touch(h, name).0.value;
                    for (f, _) in &from {
                        let b = g.scoreboard.touch(f, other_name).0.value;
                        v = match *op {
                            "=" => b,
                            "+=" => v.wrapping_add(b),
                            "-=" => v.wrapping_sub(b),
                            "*=" => v.wrapping_mul(b),
                            "/=" | "%=" if b == 0 => return Err(err("arguments.operation.div0", vec![])),
                            "/=" => v.wrapping_div_euclid(b) - (b < 0 && v.wrapping_rem_euclid(b) != 0) as i32,
                            "%=" => {
                                let m = v.wrapping_rem(b);
                                if m != 0 && (m < 0) != (b < 0) { m + b } else { m }
                            }
                            "<" => v.min(b),
                            ">" => v.max(b),
                            _ => {
                                let mine = v;
                                self.set_score(g, f, other_name, |_| mine);
                                b
                            }
                        };
                        self.set_score(g, h, name, |_| v);
                    }
                    sum = sum.wrapping_add(v);
                }
                if !heard {
                    quietly(g, sum);
                    return Ok(());
                }
                let o = self.find_objective(g, name, true)?;
                if who.len() == 1 {
                    ok(g, "players.operation.success.single", vec![o.shown(), who[0].1.clone(), num(sum)], sum, true);
                } else {
                    ok(g, "players.operation.success.multiple", vec![o.shown(), num(who.len())], sum, true);
                }
            }
            ["players", "display", what @ ("name" | "numberformat"), who, name, rest @ ..] => {
                let who = self.holders(g, src, who, heard)?;
                let o = self.find_objective(g, name, false)?;
                let shown = if *what == "name" && !rest.is_empty() { Some(text(g, tail(6))?) } else { None };
                let f = if *what == "numberformat" { format(g, rest, 6)? } else { None };
                for (h, _) in &who {
                    let s = g.scoreboard.touch(h, name).0;
                    if *what == "name" {
                        s.display = shown.as_ref().map(|s| s.1.clone());
                    } else {
                        s.format = f.clone();
                    }
                    self.show_score(g, h, name);
                }
                let one = who.len() == 1;
                let target = if one { who[0].1.clone() } else { num(who.len()) };
                let kind = if one { "single" } else { "multiple" };
                let set = if rest.is_empty() { "clear" } else { "set" };
                let what = if *what == "name" { "name" } else { "numberFormat" };
                let mut args: Vec<Text> = shown.into_iter().map(|s| s.0).collect();
                args.extend([target, o.shown()]);
                g.survival_dirty = true;
                ok(g, &format!("players.display.{what}.{set}.success.{kind}"), args, who.len() as i32, true);
            }
            _ => return Err(unknown()),
        }
        Ok(())
    }
}

/// Scores as saves from before had them.
pub fn from_old(objectives: Vec<(String, String, String)>, scores: Vec<(String, String, i32)>) -> Scoreboard {
    let mut s = Scoreboard::default();
    s.objectives.extend(objectives.into_iter().map(|(n, c, d)| Objective::new(&n, &c, Comp::lit(&d))));
    let mut by: FxHashMap<String, Vec<(String, Score)>> = FxHashMap::default();
    for (h, o, value) in scores {
        by.entry(h).or_default().push((o, Score { value, ..Default::default() }));
    }
    s.holders.extend(by);
    s
}

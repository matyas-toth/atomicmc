//! `/execute` (vanilla `ExecuteCommand`) and `/say`.
//!
//! Each modifier maps the current list of execution contexts (`CommandSourceStack`s); `run`
//! executes the sub-command once per context with that context installed as the source. What a
//! command came to is kept in `TenantInner::outcome` for `store`.

use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::section::SectionInterner;
use atomic_world::{ChunkPos, Dimension};
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::Arc;

use super::advancements::{holds, Scene};
use super::args::{parse_block_pos, parse_vec3, RangeI, Source};
use super::cmd_entity::Want;
use super::cmd_world::BlockPredicate;
use super::commands::from_word;
use super::data_access::Place;
use super::functions::Hear;
use super::gamerules::rule;
use super::nbt::{parse_snbt, Compound, Tag};
use super::nbt_path::NbtPath;
use super::selector::EntityView;
use crate::tenant::{TenantInner, TenantRuntime};

/// `minecraft:chat_type` registry index of `say_command`.
const CHAT_TYPE_SAY: i32 = 4;

/// Where `store` puts the outcome of a command.
pub(super) enum Store {
    Scores(Vec<String>, String),
    /// Boss bar and whether it is its maximum
    Bar(String, bool),
    Data(Place, NbtPath, String, f64),
}

/// A source, and the stores that hear about what it does.
#[derive(Clone)]
pub(super) struct Context {
    pub src: Source,
    stores: Vec<Arc<(Store, bool)>>,
}

/// An `/execute` that waits for the functions of an `if function`.
pub(super) struct Paused {
    line: String,
    /// The word it goes on with.
    at: usize,
    pub now: Vec<Context>,
    /// Those of `now` that go on.
    pub passed: Arc<Mutex<Vec<usize>>>,
    pub quiet: bool,
}

fn err(key: &str, args: &[&str]) -> Text {
    Text::tr(key, args.iter().map(|a| Text::lit(*a)).collect())
}

fn unknown() -> Text {
    err("command.unknown.command", &[])
}

fn wrap(v: f32) -> f32 {
    crate::mob::wrap_degrees(v)
}

/// `CommandSourceStack.facing`
pub fn facing(src: &Source, to: [f64; 3]) -> (f32, f32) {
    look(src.anchor_pos(), (to[0], to[1], to[2]))
}

/// Yaw and pitch from one place to another (`Entity.lookAt`).
pub fn look(from: (f64, f64, f64), to: (f64, f64, f64)) -> (f32, f32) {
    let d = [to.0 - from.0, to.1 - from.1, to.2 - from.2];
    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
    let deg = |v: f64| v * 180.0 / std::f32::consts::PI as f64;
    let pitch = wrap((-deg(crate::mob::atan2(d[1], flat))) as f32);
    let yaw = wrap(deg(crate::mob::atan2(d[2], d[0])) as f32 - 90.0);
    (yaw, pitch)
}

/// JSON of a tag as our predicates read it: ids without the namespace of the game.
pub fn json(t: &Tag) -> Value {
    match t {
        Tag::String(s) => Value::String(s.strip_prefix("minecraft:").map_or_else(|| s.replacen("#minecraft:", "#", 1), str::to_string)),
        Tag::List(l) => Value::Array(l.iter().map(json).collect()),
        Tag::Compound(c) => Value::Object(c.0.iter().map(|(k, v)| (k.trim_start_matches("minecraft:").to_string(), json(v))).collect()),
        Tag::Byte(v @ (0 | 1)) => Value::Bool(*v == 1),
        t => t.as_f64().and_then(serde_json::Number::from_f64).map_or(Value::Null, |n| match n.as_f64() {
            Some(v) if v.fract() == 0.0 && v.abs() < 9.0e15 => Value::from(v as i64),
            _ => Value::Number(n),
        }),
    }
}

/// `ItemPredicateArgument`: an id, a tag or `*`, and what its components have to be.
pub fn item_predicate(spec: &str) -> Option<Box<dyn Fn(&ItemStack) -> bool>> {
    let (base, tests) = spec.split_once('[').map_or((spec, ""), |(b, t)| (b, t.strip_suffix(']').unwrap_or(t)));
    let base = base.replacen("minecraft:", "", 1);
    let kind: Box<dyn Fn(&ItemStack) -> bool> = match base.strip_prefix('#') {
        _ if base == "*" => Box::new(|_| true),
        Some(t) => {
            let l: Vec<i32> = atomic_world::vdata::tag("item", t).iter().filter_map(|n| atomic_data::item_id_by_name(n)).map(|i| i as i32).collect();
            Box::new(move |s| l.contains(&s.item_id))
        }
        None => {
            let id = atomic_data::item_id_by_name(&base)? as i32;
            Box::new(move |s| s.item_id == id)
        }
    };
    // Parts between commas have to hold; of those between bars one is enough.
    type Test = (bool, String, char, Option<Tag>);
    let mut all: Vec<Vec<Test>> = vec![vec![]];
    let mut rest = tests.trim_start();
    while !rest.is_empty() {
        let not = rest.starts_with('!');
        rest = rest.trim_start_matches('!');
        let n = rest.find(['=', '~', ',', '|', ' ']).unwrap_or(rest.len());
        let name = rest[..n].trim_start_matches("minecraft:").to_string();
        rest = rest[n..].trim_start();
        let how = rest.chars().next().unwrap_or(',');
        let mut value = None;
        if matches!(how, '=' | '~') {
            rest = &rest[1..];
            let mut p = super::nbt::SnbtParser::new(rest);
            value = Some(p.parse_value().ok()?);
            rest = rest[p.pos..].trim_start();
        }
        all.last_mut()?.push((not, name, how, value));
        if rest.starts_with(',') {
            all.push(vec![]);
        }
        rest = rest.get(1..).unwrap_or("").trim_start();
    }
    Some(Box::new(move |s| {
        kind(s)
            && all.iter().filter(|l| !l.is_empty()).all(|l| {
                let have = super::entity_nbt::item_nbt(s);
                let have = have.get("components").and_then(Tag::as_compound);
                l.iter().any(|(not, name, how, value)| {
                    let mine = have.and_then(|h| h.get(&format!("minecraft:{name}")));
                    let ok = match (name.as_str(), how, value) {
                        ("count", _, Some(v)) => super::advancements::within(&json(v), s.count as f64),
                        ("damage", '~', Some(v)) => {
                            let v = json(v);
                            let left = s.max_damage() as f64 - s.damage as f64;
                            s.max_damage() > 0 && super::advancements::within(&v["damage"], s.damage as f64) && super::advancements::within(&v["durability"], left)
                        }
                        (n, '~', Some(v)) => super::advancements::item_matches(&serde_json::json!({ "predicates": { n: json(v) } }), s),
                        ("damage", _, Some(v)) => v.as_f64() == Some(s.damage as f64) && s.max_damage() > 0,
                        (n, _, Some(v)) => mine.is_some_and(|m| *m == super::components::canonical(n, v.clone())),
                        ("max_stack_size" | "lore" | "enchantments" | "repair_cost" | "attribute_modifiers" | "item_name" | "item_model" | "rarity", ..) => true,
                        ("damage" | "max_damage", ..) => s.max_damage() > 0,
                        _ => mine.is_some(),
                    };
                    ok != *not
                })
            })
    }))
}

/// Whether a line is an `/execute` that counts what it runs one by one.
pub fn counts_itself(line: &str) -> bool {
    line.strip_prefix("minecraft:").unwrap_or(line).starts_with("execute ") && line.contains(" run ")
}

impl TenantRuntime {
    /// Entities a selector finds from a context; none is no error here.
    pub(super) fn entities_for(&self, g: &TenantInner, src: &Source, tok: &str) -> Result<Vec<EntityView>, Text> {
        match self.targets(g, src, tok, Want::Entities) {
            Ok(l) => Ok(l),
            Err(e) if e.to_plain().starts_with("argument.entity.notfound") => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    pub fn vanilla_execute_command(&self, g: &mut TenantInner, src_eid: i32, line: &str, root: &str, a: &[&str], interner: &SectionInterner) -> bool {
        match root {
            "execute" => {
                if let Err(e) = self.cmd_execute(g, src_eid, line, a, interner) {
                    self.cmd_failure(g, src_eid, e);
                }
            }
            "say" => {
                let src = self.player_source(g, src_eid);
                self.cmd_say(g, &src, &a.join(" "));
            }
            _ => return false,
        }
        true
    }

    fn cmd_say(&self, g: &mut TenantInner, src: &Source, msg: &str) {
        // Sender display name: executing entity (player name / custom name / type), else "Server".
        let name = src.entity.and_then(|e| g.entity_view(e)).map_or_else(|| super::command_blocks::speaker_name(g), |e| e.display_name());
        let pkt = encode_disguised_chat(&Text::lit(msg), CHAT_TYPE_SAY, &name, self.compression());
        for p in g.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
        g.outcome = (true, 1);
    }

    /// The outcome of what ran last goes to whoever waits for it.
    fn stored(&self, g: &mut TenantInner, c: &Context) {
        let (ok, n) = g.outcome;
        for s in &c.stores {
            self.store_outcome(g, &s.0, if s.1 { ok as i32 } else { n });
        }
        g.outcome = (ok, n);
    }

    pub(super) fn store_outcome(&self, g: &mut TenantInner, to: &Store, v: i32) {
        match to {
            Store::Scores(who, o) => who.iter().for_each(|h| {
                self.set_score(g, h, o, |_| v);
            }),
            Store::Bar(id, max) => {
                self.set_bar(g, id, v, *max);
            }
            Store::Data(at, path, kind, scale) => {
                let x = v as f64 * scale;
                let t = match kind.as_str() {
                    "int" => Tag::Int(x as i32),
                    "float" => Tag::Float(x as f32),
                    "short" => Tag::Short(x as i32 as i16),
                    "long" => Tag::Long(x as i64),
                    "byte" => Tag::Byte(x as i32 as i8),
                    _ => Tag::Double(x),
                };
                let mut root = at.load(g);
                path.set(&mut root, &t);
                if let Tag::Compound(c) = root {
                    let _ = self.store_data(g, at, c);
                }
            }
        }
    }

    /// Where `store result|success ...` puts the outcome for this source, and how many words that takes.
    fn store_target(&self, g: &TenantInner, src: &Source, a: &[&str]) -> Result<(Store, usize), Text> {
        let word = |k: usize| a.get(k).copied().ok_or_else(unknown);
        Ok(match word(2)? {
            "score" => {
                let who = self.score_holders(g, src, word(3)?)?.into_iter().map(|h| h.0).collect();
                (Store::Scores(who, self.find_objective(g, word(4)?, false)?.name), 5)
            }
            "bossbar" => {
                let id = super::brigadier::shown_id(word(3)?);
                if !g.state.bars.iter().any(|b| b.id == id) {
                    return Err(err("commands.bossbar.unknown", &[&id]));
                }
                (Store::Bar(id, word(4)? == "max"), 5)
            }
            _ => {
                let (at, n) = self.data_place(g, src, &a[2..])?;
                let k = 2 + n;
                let scale = word(k + 2)?.parse().map_err(|_| unknown())?;
                (Store::Data(at, NbtPath::parse(word(k)?).ok_or_else(unknown)?, word(k + 1)?.into(), scale), k + 3)
            }
        })
    }

    fn cmd_execute(&self, g: &mut TenantInner, src_eid: i32, line: &str, a: &[&str], interner: &SectionInterner) -> Result<(), Text> {
        let now = vec![Context { src: self.player_source(g, src_eid), stores: Vec::new() }];
        self.execute_from(g, src_eid, line, a, now, 0, interner)
    }

    /// Go on after an `if function`; whether there is anybody who does.
    pub(super) fn resume_execute(&self, g: &mut TenantInner, src_eid: i32, p: Paused, interner: &SectionInterner) -> bool {
        let passed = std::mem::take(&mut *p.passed.lock());
        let now: Vec<Context> = passed.into_iter().map(|i| p.now[i].clone()).collect();
        // The rest counts for the limit even if nobody is left for it.
        let some = !now.is_empty();
        g.quiet |= !some;
        let words = super::commands::tokenize(&p.line);
        if let Err(e) = self.execute_from(g, src_eid, &p.line, words.get(1..).unwrap_or(&[]), now, p.at, interner) {
            self.cmd_failure(g, src_eid, e);
        }
        some
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_from(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        a: &[&str],
        mut now: Vec<Context>,
        mut i: usize,
        interner: &SectionInterner,
    ) -> Result<(), Text> {
        // Sources that came out of a fork keep their failures to themselves.
        let mut forked = i > 0;
        let most = g.gamerules.get_int(rule::MAX_COMMAND_FORK_COUNT);
        let mut came = false;
        while i < a.len() {
            // `command.forkLimit`: a modifier may not make that many sources out of those before it.
            if came && now.len() as i64 >= most as i64 {
                if !forked {
                    self.cmd_failure(g, src_eid, err("command.forkLimit", &[&most.to_string()]));
                }
                g.outcome = (false, 0);
                return Ok(());
            }
            came = a[i] != "run" && !now.is_empty();
            let word = |k: usize| a.get(i + k).copied().ok_or_else(unknown);
            let calls = matches!(a[i], "if" | "unless") && word(1)? == "function";
            g.flow.cost += (a[i] != "run" && !calls) as i32;
            // One context for each entity found
            let each = |f: &mut dyn FnMut(&Context, &EntityView) -> Source, tok: &str, now: &[Context]| -> Result<Vec<Context>, Text> {
                let mut next = Vec::new();
                for c in now {
                    for e in self.entities_for(g, &c.src, tok)? {
                        next.push(Context { src: f(c, &e), stores: c.stores.clone() });
                    }
                }
                Ok(next)
            };
            match a[i] {
                "run" => {
                    let words = &a[i + 1..];
                    let sub = from_word(line, words);
                    let saved = (g.exec_source, g.quiet);
                    g.quiet |= forked;
                    let waiting = g.flow.hears.len();
                    let mut later = false;
                    for c in &now {
                        g.exec_source = Some(c.src);
                        g.flow.later = false;
                        g.flow.hears.extend(c.stores.iter().cloned().map(Hear::Store));
                        (g.outcome, g.result) = ((false, 0), None);
                        let known = self.vanilla_words(g, src_eid, sub, words, interner);
                        g.flow.hears.truncate(waiting);
                        if !known {
                            (g.exec_source, g.quiet) = saved;
                            let cursor = line.len().saturating_sub(sub.len());
                            self.cmd_failure(g, src_eid, super::commands::syntax_error(unknown(), line, cursor));
                            return Ok(());
                        }
                        let ok = g.outcome.0;
                        if let Some(s) = g.speaker.as_mut().filter(|_| ok && !counts_itself(sub)) {
                            s.runs += 1;
                        }
                        later |= g.flow.later;
                        if !g.flow.later {
                            self.stored(g, c);
                        }
                        // Only the first one counts for `return run`, and `run return` ends it all.
                        if g.flow.over || g.flow.returning || g.flow.full {
                            break;
                        }
                    }
                    g.flow.later = later;
                    (g.exec_source, g.quiet) = saved;
                    return Ok(());
                }
                "as" => {
                    now = each(&mut |c, e| c.src.of(e.eid, g.eye_height(e)), word(1)?, &now)?;
                    forked = true;
                    i += 2;
                }
                "at" => {
                    now = each(&mut |c, e| Source { pos: e.pos, dim: e.dim, rot: g.rotation(e.eid), ..c.src }, word(1)?, &now)?;
                    forked = true;
                    i += 2;
                }
                "in" => {
                    let d = g.dimension_named(word(1)?).ok_or_else(|| err("argument.dimension.invalid", &[&super::brigadier::shown_id(a[i + 1])]))?;
                    for c in &mut now {
                        // Distances shrink in the nether.
                        let scale = |d: Dimension| if d.is_nether() { 8.0 } else { 1.0 };
                        let k = scale(c.src.dim) / scale(d);
                        c.src.pos = (c.src.pos.0 * k, c.src.pos.1, c.src.pos.2 * k);
                        c.src.dim = d;
                    }
                    i += 2;
                }
                "positioned" => match word(1)? {
                    "as" => {
                        now = each(&mut |c, e| Source { pos: e.pos, ..c.src }, word(2)?, &now)?;
                        forked = true;
                        i += 3;
                    }
                    "over" => {
                        let kind = height_kind(word(2)?).ok_or_else(unknown)?;
                        for c in &mut now {
                            let (x, z) = (c.src.pos.0, c.src.pos.2);
                            let y = g.world_for_mut(c.src.dim).height(kind, x.floor() as i32, z.floor() as i32);
                            c.src.pos = (x, y as f64, z);
                        }
                        i += 3;
                    }
                    _ => {
                        word(3)?;
                        for c in &mut now {
                            c.src.pos = parse_vec3(&a[i + 1..i + 4], &c.src, true).ok_or_else(unknown)?;
                            // A place of its own is measured from the feet.
                            c.src.eyes = false;
                        }
                        i += 4;
                    }
                },
                "rotated" => {
                    if word(1)? == "as" {
                        now = each(&mut |c, e| Source { rot: g.rotation(e.eid), ..c.src }, word(2)?, &now)?;
                        forked = true;
                    } else {
                        let part = |s: &str, base: f32| match s.strip_prefix('~') {
                            Some(r) => base + r.parse::<f32>().unwrap_or(0.0),
                            None => s.parse::<f32>().unwrap_or(base),
                        };
                        let (y, p) = (word(1)?, word(2)?);
                        now.iter_mut().for_each(|c| c.src.rot = (part(y, c.src.rot.0), part(p, c.src.rot.1)));
                    }
                    i += 3;
                }
                "facing" => {
                    if word(1)? == "entity" {
                        let eyes = word(3)? == "eyes";
                        let look = |c: &Context, e: &EntityView| {
                            let up = if eyes { g.eye_height(e) } else { 0.0 };
                            Source { rot: facing(&c.src, [e.pos.0, e.pos.1 + up, e.pos.2]), ..c.src }
                        };
                        now = each(&mut { look }, word(2)?, &now)?;
                        forked = true;
                    } else {
                        word(3)?;
                        for c in &mut now {
                            let to = parse_vec3(&a[i + 1..i + 4], &c.src, true).ok_or_else(unknown)?;
                            c.src.rot = facing(&c.src, [to.0, to.1, to.2]);
                        }
                    }
                    i += 4;
                }
                "align" => {
                    let axes = word(1)?;
                    for c in &mut now {
                        let p = &mut c.src.pos;
                        for (k, v) in [('x', &mut p.0), ('y', &mut p.1), ('z', &mut p.2)] {
                            if axes.contains(k) {
                                *v = v.floor();
                            }
                        }
                    }
                    i += 2;
                }
                "anchored" => {
                    let eyes = word(1)? == "eyes";
                    now.iter_mut().for_each(|c| c.src.eyes = eyes);
                    i += 2;
                }
                "on" => {
                    let mut next = Vec::new();
                    for c in &now {
                        let Some(e) = c.src.entity else { continue };
                        for r in self.related(g, e, word(1)?) {
                            if let Some(v) = g.entity_view(r) {
                                next.push(Context { src: c.src.of(r, g.eye_height(&v)), stores: c.stores.clone() });
                            }
                        }
                    }
                    now = next;
                    forked = true;
                    i += 2;
                }
                "summon" => {
                    let kind = word(1)?.trim_start_matches("minecraft:").to_string();
                    for c in &mut now {
                        let before = g.last_entity;
                        self.summon_entity(g, c.src.dim, &kind, c.src.pos, &Compound::new()).ok_or_else(|| err("commands.summon.failed", &[]))?;
                        if g.last_entity != before {
                            if let Some(v) = g.entity_view(g.last_entity) {
                                c.src = c.src.of(v.eid, g.eye_height(&v));
                            }
                        }
                    }
                    i += 2;
                }
                "store" => {
                    let wants_success = word(1)? == "success";
                    if now.is_empty() {
                        i += self.store_target(g, &self.player_source(g, src_eid), &a[i..])?.1;
                        continue;
                    }
                    // `@s` and `~` mean something else for each source. One without a target drops out.
                    let (mut n, mut wrong) = (0, None);
                    now.retain_mut(|c| match self.store_target(g, &c.src, &a[i..]) {
                        Ok((s, len)) => {
                            c.stores.push(Arc::new((s, wants_success)));
                            n = len;
                            true
                        }
                        Err(e) => {
                            wrong.get_or_insert(e);
                            false
                        }
                    });
                    if let (true, Some(e)) = (now.is_empty(), wrong) {
                        return Err(e);
                    }
                    i += n;
                }
                "if" | "unless" if calls && now.is_empty() => {
                    if g.functions(word(2)?)?.is_empty() {
                        return Ok(());
                    }
                    i += 3;
                }
                cond @ ("if" | "unless") if calls => {
                    let paused = Paused { line: line.to_string(), at: i + 3, now, passed: Default::default(), quiet: g.quiet || forked };
                    return self.queue_function_test(g, word(2)?, cond == "if", paused);
                }
                cond @ ("if" | "unless") => {
                    let want = cond == "if";
                    let mut found = Vec::new();
                    let mut n = 0;
                    for c in &now {
                        let (len, r) = self.condition(g, &c.src, &a[i + 1..])?;
                        found.push(r);
                        n = len;
                    }
                    if now.is_empty() {
                        n = self.condition(g, &self.player_source(g, src_eid), &a[i + 1..]).map_or(a.len(), |r| r.0);
                    }
                    i += 1 + n;
                    if i >= a.len() {
                        // Nothing to run: the answer itself is what comes out. It counts once for each source.
                        g.flow.cost += now.len() as i32 - 1;
                        for (c, r) in now.iter().zip(&found) {
                            (g.outcome, g.result) = ((false, 0), None);
                            self.answer(g, src_eid, want, r);
                            self.stored(g, c);
                        }
                        return Ok(());
                    }
                    now = now.into_iter().zip(found).filter(|(_, r)| r.holds() == want).map(|x| x.0).collect();
                    forked = true;
                }
                _ => return Err(unknown()),
            }
        }
        Err(unknown())
    }

    fn answer(&self, g: &mut TenantInner, src_eid: i32, want: bool, r: &Answer) {
        let n = |n: i32| vec![Text::arg(n)];
        let t = |k: &str, a| Text::tr(format!("commands.execute.conditional.{k}"), a);
        match (want, r) {
            (true, Answer::Count(Some(k))) if *k > 0 || matches!(r, Answer::Count(_)) && r.holds() => {
                g.result = Some(*k);
                self.cmd_success(g, src_eid, t("pass_count", n(*k)), false);
            }
            (false, Answer::Count(Some(k))) if r.holds() => self.cmd_failure(g, src_eid, t("fail_count", n(*k))),
            (true, Answer::Region(Some(k))) => {
                g.result = Some(*k);
                self.cmd_success(g, src_eid, t("pass_count", n(*k)), false);
            }
            (false, Answer::Region(Some(k))) => self.cmd_failure(g, src_eid, t("fail_count", n(*k))),
            _ if r.holds() == want => self.cmd_success(g, src_eid, t("pass", vec![]), false),
            _ => self.cmd_failure(g, src_eid, t("fail", vec![])),
        }
    }

    /// Entities in some relation to one (`execute on`).
    fn related(&self, g: &TenantInner, e: i32, how: &str) -> Vec<i32> {
        let mob = g.mobs.iter().find(|m| m.entity_id == e);
        let by_uuid = |u: uuid::Uuid| g.entity_view_by_uuid(u).map(|v| v.eid);
        let one = match how {
            "vehicle" => g.vehicle_of(e),
            "passengers" => return g.riding.passengers(e).to_vec(),
            "controller" => g.riding.passengers(e).first().copied().filter(|_| {
                g.vehicles.iter().any(|v| v.entity_id == e && v.kind == crate::mob_ai::VehicleKind::Boat) || mob.is_some_and(|m| m.saddled())
            }),
            "owner" => mob.and_then(|m| m.owner_uuid).and_then(by_uuid),
            "leasher" => g.holder_of(e),
            "target" => mob.and_then(|m| m.ai.as_ref()).and_then(|a| a.target),
            "attacker" => match g.players.get(&e) {
                Some(p) => p.last_hurt_by.map(|h| h.0),
                None => mob.and_then(|m| m.last_hurt_by).map(|h| h.0),
            },
            _ => g.arrows.iter().find(|a| a.entity_id == e).map(|a| a.shooter_id).filter(|s| *s >= 0),
        };
        one.into_iter().collect()
    }

    /// `if` and `unless`: how many words the condition takes, and what it comes to.
    fn condition(&self, g: &mut TenantInner, src: &Source, a: &[&str]) -> Result<(usize, Answer), Text> {
        let word = |k: usize| a.get(k).copied().ok_or_else(unknown);
        let block = |k: usize| -> Result<BlockPos, Text> {
            word(k + 2)?;
            let (x, y, z) = parse_block_pos(&a[k..k + 3], src).ok_or_else(unknown)?;
            Ok(BlockPos::new(x, y, z))
        };
        let yes = |n: usize, b: bool| Ok((n, Answer::Plain(b)));
        match word(0)? {
            "block" => {
                let p = block(1)?;
                let pred = BlockPredicate::parse(word(4)?)?;
                let (want, nbt) = (g.world_for(src.dim).map_or(0, |w| w.get_block(p)), word(4)?.find('{').map(|i| &a[4][i..]));
                let same = nbt.is_none_or(|n| {
                    let have = super::entity_nbt::be_nbt(g, src.dim, p);
                    parse_snbt(n).is_ok_and(|n| have.is_some_and(|h| n.matches_partial(&Tag::Compound(h))))
                });
                yes(5, pred.test(want) && same)
            }
            "biome" => {
                let p = block(1)?;
                let have = g.world_for(src.dim).map_or("", |w| atomic_world::worldgen::biome::biome_name(w.biome(p)));
                let want = word(4)?.replacen("minecraft:", "", 1);
                yes(5, match want.strip_prefix('#') {
                    Some(t) => atomic_world::worldgen::data::tag_entries("worldgen/biome", t).contains(&have),
                    None => want == have,
                })
            }
            "blocks" => {
                let (from, to, at) = (block(1)?, block(4)?, block(7)?);
                Ok((11, Answer::Region(self.same_blocks(g, src.dim, from, to, at, word(10)? == "masked")?)))
            }
            "data" => {
                let (at, n) = self.data_place(g, src, &a[1..])?;
                let path = NbtPath::parse(word(1 + n)?).ok_or_else(unknown)?;
                Ok((2 + n, Answer::Count(Some(path.count(&at.load(g)) as i32))))
            }
            "dimension" => {
                let d = g.dimension_named(word(1)?).ok_or_else(|| err("argument.dimension.invalid", &[&super::brigadier::shown_id(a[1])]))?;
                yes(2, d == src.dim)
            }
            "entity" => Ok((2, Answer::Count(Some(self.entities_for(g, src, word(1)?)?.len() as i32)))),
            "items" => {
                let test = item_predicate(word(if word(1)? == "entity" { 4 } else { 6 })?).ok_or_else(unknown)?;
                let count = |l: &[ItemStack]| l.iter().filter(|s| !s.is_empty() && test(s)).map(|s| s.count as i32).sum::<i32>();
                if word(1)? == "entity" {
                    let slot = word(3)?;
                    let n = self.targets(g, src, word(2)?, Want::Entities)?.iter().map(|e| count(&super::cmd_more::slot_ids(slot).into_iter().filter_map(|i| g.slot(e.eid, i)).collect::<Vec<_>>())).sum();
                    return Ok((5, Answer::Count(Some(n))));
                }
                let p = block(2)?;
                let c = self.container_at(g, src.dim, p, [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]);
                let c = c.ok_or_else(|| err("commands.item.source.not_a_container", &[&p.x.to_string(), &p.y.to_string(), &p.z.to_string()]))?;
                let i = word(5)?.rsplit('.').next().unwrap_or("");
                let l: Vec<ItemStack> = if i == "*" { c.items.clone() } else { i.parse::<usize>().ok().and_then(|i| c.items.get(i).copied()).into_iter().collect() };
                Ok((7, Answer::Count(Some(count(&l)))))
            }
            "loaded" => {
                let p = block(1)?;
                let c = ChunkPos::from_block(p.x, p.z);
                yes(4, g.players.values().any(|x| x.dimension == src.dim && x.loaded_chunks.contains(&c)) || g.state.forced.contains(&(src.dim, c.x, c.z)))
            }
            "predicate" => {
                let t = parse_snbt(word(1)?).map_err(|_| unknown())?;
                yes(2, self.predicate(g, src, &json(&t)))
            }
            "score" => {
                let one = |who: &str, o: &str| -> Result<Option<i32>, Text> {
                    let who = self.score_holder(g, src, who)?;
                    super::scoreboard::objective(g, o, false)?;
                    Ok(g.scoreboard.score(&who, o).map(|s| s.value))
                };
                let v = one(word(1)?, word(2)?)?;
                if word(3)? == "matches" {
                    let r = RangeI::parse(word(4)?).ok_or_else(unknown)?;
                    return yes(5, v.is_some_and(|v| r.matches(v as i64)));
                }
                let o = one(word(4)?, word(5)?)?;
                let ok = v.zip(o).is_some_and(|(a, b)| match word(3).unwrap_or("") {
                    "<" => a < b,
                    "<=" => a <= b,
                    ">" => a > b,
                    ">=" => a >= b,
                    _ => a == b,
                });
                yes(6, ok)
            }
            _ => Err(unknown()),
        }
    }

    /// `LootItemCondition` written out in a command.
    pub(crate) fn predicate(&self, g: &TenantInner, src: &Source, v: &Value) -> bool {
        let all = |l: &Value| l.as_array().into_iter().flatten().map(|t| self.predicate(g, src, t)).collect::<Vec<_>>();
        if v.is_array() {
            return all(v).into_iter().all(|x| x);
        }
        match v["condition"].as_str().unwrap_or("") {
            "random_chance" => {
                let r = super::nbt::java_string_hash(&format!("{:?}{}", src.pos, g.meta.world_age)) as u32;
                (r.wrapping_mul(0x9E37_79B9) >> 8) as f64 / (1u32 << 24) as f64 <= v["chance"].as_f64().unwrap_or(0.0) - 1.0e-9
            }
            "weather_check" => v["raining"].as_bool().is_none_or(|b| b == g.raining(src.dim)) && v["thundering"].as_bool().is_none_or(|b| b == g.thundering(src.dim)),
            "time_check" => {
                let t = g.day_time(src.dim);
                let t = v["period"].as_i64().filter(|p| *p > 0).map_or(t, |p| t % p);
                super::advancements::within(&v["value"], t as f64)
            }
            "inverted" => !self.predicate(g, src, &v["term"]),
            "any_of" => all(&v["terms"]).into_iter().any(|x| x),
            "all_of" => all(&v["terms"]).into_iter().all(|x| x),
            _ => {
                let this = src.entity.and_then(|e| g.subject(e));
                let from = [src.pos.0, src.pos.1, src.pos.2];
                let pos = BlockPos::new(from[0].floor() as i32, from[1].floor() as i32, from[2].floor() as i32);
                holds(g, v, &Scene { this: this.as_ref(), from, dim: src.dim, pos, state: 0, tool: ItemStack::EMPTY })
            }
        }
    }

    /// `checkRegions`: how many blocks are the same, if all are.
    fn same_blocks(&self, g: &TenantInner, dim: Dimension, a: BlockPos, b: BlockPos, to: BlockPos, masked: bool) -> Result<Option<i32>, Text> {
        let span = |x: i32, y: i32| (x.min(y), x.max(y));
        let (x, y, z) = (span(a.x, b.x), span(a.y, b.y), span(a.z, b.z));
        let n = (x.1 - x.0 + 1) as i64 * (y.1 - y.0 + 1) as i64 * (z.1 - z.0 + 1) as i64;
        if n > 32768 {
            return Err(err("commands.execute.blocks.toobig", &["32768", &n.to_string()]));
        }
        let Some(w) = g.world_for(dim) else { return Ok(None) };
        let mut same = 0;
        for z1 in z.0..=z.1 {
            for y1 in y.0..=y.1 {
                for x1 in x.0..=x.1 {
                    let (p, q) = (BlockPos::new(x1, y1, z1), BlockPos::new(x1 - x.0 + to.x, y1 - y.0 + to.y, z1 - z.0 + to.z));
                    let st = w.get_block(p);
                    if masked && st == 0 {
                        continue;
                    }
                    let nbt = |p: BlockPos| {
                        super::entity_nbt::be_nbt(g, dim, p).map(|mut c| {
                            ["x", "y", "z"].iter().for_each(|k| {
                                c.remove(k);
                            });
                            c
                        })
                    };
                    if st != w.get_block(q) || nbt(p) != nbt(q) {
                        return Ok(None);
                    }
                    same += 1;
                }
            }
        }
        Ok(Some(same))
    }
}

/// What a condition comes to.
enum Answer {
    Plain(bool),
    /// Something was counted; none is a no.
    Count(Option<i32>),
    /// Blocks compared; none that differ is a yes, even when none were looked at.
    Region(Option<i32>),
}

impl Answer {
    fn holds(&self) -> bool {
        match self {
            Answer::Plain(b) => *b,
            Answer::Count(n) => n.is_some_and(|n| n > 0),
            Answer::Region(n) => n.is_some(),
        }
    }
}

fn height_kind(name: &str) -> Option<atomic_world::worldgen::level::HeightmapKind> {
    use atomic_world::worldgen::level::HeightmapKind as H;
    match name {
        "world_surface" => Some(H::WorldSurface),
        "ocean_floor" => Some(H::OceanFloor),
        "motion_blocking" => Some(H::MotionBlocking),
        "motion_blocking_no_leaves" => Some(H::MotionBlockingNoLeaves),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_somewhere_uses_the_tables_of_the_game() {
        let src = Source { entity: None, dim: Dimension::OVERWORLD, pos: (0.5, 100.0, 0.5), rot: (0.0, 0.0), eye_height: 0.0, eyes: false };
        assert_eq!(facing(&src, [5.5, 105.0, 5.5]), (-45.000004, -35.26439));
    }

    #[test]
    fn items_are_told_apart_by_their_components() {
        let mut s = ItemStack::new(atomic_data::item_id_by_name("diamond_sword").unwrap() as i32, 1);
        s.damage = 3;
        let is = |p: &str| item_predicate(p).unwrap()(&s);
        assert!(is("*") && is("minecraft:diamond_sword") && is("#swords") && is("*[damage=3]") && is("*[damage~{damage:{min:1}}]"));
        assert!(!is("stone") && !is("*[damage=4]") && !is("*[!damage]") && !is("*[custom_name]") && is("*[custom_name|damage=3]"));
    }
}

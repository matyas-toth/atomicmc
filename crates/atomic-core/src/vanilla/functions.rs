//! Running functions (`ExecutionContext`, `CallFunction`, `FallthroughTask`), `/function`, `/schedule`,
//! `/return` and `/datapack`.
//!
//! A command never runs a function itself. It queues it, and [`TenantRuntime::run_queue`] goes through the
//! queue once the command is over. That way a function may call itself as often as `maxCommandChainLength`
//! lets it, and whoever waits for its result hears of it when it returns.

use super::args::Source;
use super::cmd_admin::format_list;
use super::cmd_execute::{Paused, Store};
use super::command_blocks::{BLOCK, Speaker};
use super::datapacks::{BUILT_IN, Choice, Function, Line};
use super::nbt::{Compound, Tag, parse_snbt_compound};
use super::nbt_path::NbtPath;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::text::Text;
use atomic_world::Dimension;
use atomic_world::section::SectionInterner;
use parking_lot::Mutex;
use std::sync::Arc;

pub(super) type R = Result<(), Text>;

/// `ExecutionContext.MAX_QUEUE_DEPTH`. Vanilla has room for ten million, but here all Instances share the memory.
const MAX_QUEUE: usize = 1_000_000;

/// Who hears what a function returned (`CommandResultCallback`).
#[derive(Clone)]
pub(super) enum Hear {
    /// `execute store`, and whether it wants the success.
    Store(Arc<(Store, bool)>),
    /// The one who called it, and what the function is called.
    Told(i32, Arc<str>),
    /// All functions of a tag together.
    Sum(Arc<Mutex<Option<i32>>>),
    /// `execute if function`: the sources that may go on, and which of them this is about.
    Passes(Arc<Mutex<Vec<usize>>>, usize, bool),
    /// What the whole line came to.
    Line,
}

/// A function that runs, or the line that was there first (`Frame`).
#[derive(Clone, Default)]
struct Frame {
    depth: u32,
    /// `return` ends everything from this depth on.
    stop: u32,
    /// Who hears what it returns.
    hears: Vec<Hear>,
}

enum Task {
    /// A function that was called. It belongs to the one that called it until it begins: a `return` in the function
    /// before it does not concern it.
    Call { lines: Arc<[Line]>, src: Source, frame: Frame, depth: u32 },
    /// A function from one of its lines on.
    Run { lines: Arc<[Line]>, at: usize, src: Source, frame: Frame },
    /// A function that has to return something did not.
    Fallthrough(Frame),
    /// What the functions of a tag returned together.
    Total { sum: Arc<Mutex<Option<i32>>>, hears: Vec<Hear>, depth: u32 },
    /// `execute if function` for one source: the first function that returns something decides.
    Test { calls: Vec<Arc<[Line]>>, src: Source, hear: Hear, depth: u32 },
    /// The rest of an `execute` after its `if function`.
    Resume { paused: Box<Paused>, hears: Vec<Hear>, returning: bool, frame: Frame },
}

impl Task {
    fn depth(&self) -> u32 {
        match self {
            Task::Run { frame, .. } | Task::Fallthrough(frame) | Task::Resume { frame, .. } => frame.depth,
            Task::Call { depth, .. } | Task::Total { depth, .. } | Task::Test { depth, .. } => *depth,
        }
    }
}

/// What goes on while a line runs. Empty, and without memory of its own, as long as no function is involved.
#[derive(Default)]
pub struct Flow {
    /// What comes next is last.
    tasks: Vec<Task>,
    /// What the command that runs right now has queued, in order.
    fresh: Vec<Task>,
    frame: Frame,
    /// Who waits for the outcome of the command that runs right now, beside the function it is in.
    pub(super) hears: Vec<Hear>,
    /// The outcome of the command is that of the function (`return run`).
    pub(super) returning: bool,
    /// The outcome of the command that just ran comes later, from the queue.
    pub(super) later: bool,
    /// What ran so far, as `maxCommandChainLength` counts it (`ExecutionContext.incrementCost`).
    pub(super) cost: i32,
    /// More is waiting than there is room for.
    pub(super) full: bool,
    /// The function that the command is in is over.
    pub(super) over: bool,
    /// Who still has to hear what.
    said: Vec<(Vec<Hear>, bool, i32)>,
    /// What the whole line came to.
    line: Option<(bool, i32)>,
}

impl Flow {
    /// For the line of a player or a block.
    pub(crate) fn of_line() -> Self {
        Flow { hears: vec![Hear::Line], ..Default::default() }
    }

    pub(crate) fn waits(&self) -> bool {
        !self.fresh.is_empty()
    }

    /// `ExecutionContext.queueNext`
    fn queue(&mut self, task: Task) {
        self.full |= self.tasks.len() + self.fresh.len() >= MAX_QUEUE;
        if !self.full {
            self.fresh.push(task);
        }
    }

    /// `Frame.returnSuccess` or `returnFailure`, and `discard`
    fn returns(&mut self, frame: &Frame, ok: bool, n: i32) {
        self.discard(frame.stop);
        if !frame.hears.is_empty() {
            self.said.push((frame.hears.clone(), ok, n));
        }
    }

    fn discard(&mut self, from: u32) {
        while self.tasks.last().is_some_and(|t| t.depth() >= from) {
            self.tasks.pop();
        }
    }

    fn inner(&self, hears: Vec<Hear>) -> Frame {
        let depth = self.frame.depth + 1;
        Frame { depth, stop: depth, hears }
    }
}

fn tr(key: &str, args: Vec<Text>) -> Text {
    Text::tr(format!("commands.{key}"), args)
}

fn unknown() -> Text {
    Text::tr("command.unknown.command", vec![])
}

/// `TagType.getName`
fn kind(t: &Tag) -> &'static str {
    [
        "END", "BYTE", "SHORT", "INT", "LONG", "FLOAT", "DOUBLE", "BYTE[]", "STRING", "LIST", "COMPOUND", "INT[]",
        "LONG[]",
    ][t.type_id() as usize]
}

impl TenantInner {
    /// `FunctionArgument`: a function or those of a tag.
    pub(super) fn functions(&self, name: &str) -> Result<Vec<Arc<Function>>, Text> {
        let id = super::brigadier::shown_id(name.trim_start_matches('#'));
        if name.starts_with('#') {
            return Ok(self.packs.tag(&id).to_vec());
        }
        let found = self.packs.function(&id).cloned();
        found.map(|f| vec![f]).ok_or_else(|| Text::tr("arguments.function.unknown", vec![Text::lit(id)]))
    }
}

impl TenantRuntime {
    // ---- the queue ----

    /// `ExecutionContext.runCommandQueue`, after a line that queued something. `src` is who gave that line.
    pub(crate) fn run_queue(&self, g: &mut TenantInner, src: i32, interner: &SectionInterner) {
        let most = g.gamerules.get_int(super::gamerules::rule::MAX_COMMAND_CHAIN_LENGTH).max(1);
        let name = super::command_blocks::speaker_name(g);
        // Nobody hears what the commands of a function answer (`withSuppressedOutput`).
        let mut other = Some(Speaker { name, listens: false, heard: None, runs: 0, silent: true });
        let (was_quiet, was_source) = (g.quiet, g.exec_source);
        loop {
            self.tell_returned(g);
            if g.flow.full {
                tracing::error!(
                    instance = self.whereabouts(),
                    "Command execution stopped due to command queue overflow (max {MAX_QUEUE})"
                );
                break;
            }
            let Flow { tasks, fresh, .. } = &mut g.flow;
            tasks.extend(fresh.drain(..).rev());
            let Some(task) = g.flow.tasks.pop() else { break };
            if g.flow.cost >= most {
                tracing::info!(
                    instance = self.whereabouts(),
                    "Command execution stopped due to limit (executed {most} commands)"
                );
                break;
            }
            match task {
                Task::Call { lines, src, frame, .. } => {
                    // The call is what counts, not the command that made it.
                    g.flow.cost += 1;
                    g.flow.tasks.push(Task::Run { lines, at: 0, src, frame });
                }
                Task::Run { lines, at, src, frame } => {
                    let Some(Line::Plain(line)) = lines.get(at).cloned() else { continue };
                    if at + 1 < lines.len() {
                        g.flow.tasks.push(Task::Run { lines, at: at + 1, src, frame: frame.clone() });
                    }
                    std::mem::swap(&mut g.speaker, &mut other);
                    (g.exec_source, g.quiet) = (Some(src), true);
                    self.begins(g, frame, Vec::new(), false);
                    self.vanilla_words(g, BLOCK, line.line(), &line.words(), interner);
                    self.moves_on(g);
                    std::mem::swap(&mut g.speaker, &mut other);
                }
                Task::Fallthrough(frame) => g.flow.returns(&frame, false, 0),
                Task::Total { sum, hears, .. } => {
                    if let Some(n) = *sum.lock() {
                        g.flow.said.push((hears, true, n));
                    }
                }
                Task::Test { calls, src, hear, depth } => {
                    let frame = Frame { depth: depth + 1, stop: depth + 1, hears: vec![hear] };
                    g.flow.tasks.push(Task::Fallthrough(frame.clone()));
                    for lines in calls.into_iter().rev() {
                        let inner = Frame { depth: depth + 2, ..frame.clone() };
                        g.flow.tasks.push(Task::Call { lines, src, frame: inner, depth: frame.depth });
                    }
                }
                Task::Resume { paused, hears, returning, frame } => {
                    let inside = frame.depth > 0;
                    if inside {
                        std::mem::swap(&mut g.speaker, &mut other);
                    }
                    (g.exec_source, g.quiet) = (was_source, inside || paused.quiet);
                    self.begins(g, frame.clone(), hears, returning);
                    let went_on = self.resume_execute(g, if inside { BLOCK } else { src }, *paused, interner);
                    self.moves_on(g);
                    if !g.flow.later && !g.flow.over {
                        let (ok, n) = g.outcome;
                        if went_on {
                            let hears = std::mem::take(&mut g.flow.hears);
                            g.flow.said.push((hears, ok, n));
                        }
                        if returning {
                            g.flow.returns(&frame, ok, n);
                        }
                    }
                    if inside {
                        std::mem::swap(&mut g.speaker, &mut other);
                    }
                }
            }
        }
        (g.quiet, g.exec_source) = (was_quiet, was_source);
        // Functions that return nothing have no outcome; they ran, though.
        g.outcome = g.flow.line.unwrap_or((true, 0));
        g.result = None;
    }

    fn begins(&self, g: &mut TenantInner, frame: Frame, hears: Vec<Hear>, returning: bool) {
        (g.outcome, g.result) = ((false, 0), None);
        let f = &mut g.flow;
        (f.frame, f.hears, f.returning, f.later, f.over) = (frame, hears, returning, false, false);
    }

    /// What was put off until the command is over.
    pub(crate) fn moves_on(&self, g: &mut TenantInner) {
        for (eid, dim, pos, rot) in std::mem::take(&mut g.pending_dim_teleports) {
            self.change_dimension(g, eid, dim, [pos.0, pos.1, pos.2], rot, 0);
        }
        for (eid, eyes, to, at) in std::mem::take(&mut g.pending_dim_looks) {
            self.look_at(g, eid, eyes, to, at);
        }
    }

    fn tell_returned(&self, g: &mut TenantInner) {
        for (hears, ok, n) in std::mem::take(&mut g.flow.said) {
            for h in hears {
                match h {
                    Hear::Store(s) => self.store_outcome(g, &s.0, if s.1 { ok as i32 } else { n }),
                    Hear::Sum(sum) => {
                        let mut sum = sum.lock();
                        *sum = Some(sum.unwrap_or(0).wrapping_add(n));
                    }
                    Hear::Passes(l, i, want) => {
                        if (n != 0) == want {
                            l.lock().push(i);
                        }
                    }
                    Hear::Line => {
                        g.flow.line = Some((ok, n));
                        if let Some(s) = g.speaker.as_mut().filter(|_| ok) {
                            s.runs += 1;
                        }
                    }
                    Hear::Told(to, id) => {
                        let msg = tr("function.result", vec![Text::lit(&*id), Text::arg(n)]);
                        self.cmd_success(g, to, msg, true);
                    }
                }
            }
        }
    }

    // ---- /function ----

    /// `CommandFunctionCustomExecutor.runGuarded`
    pub(super) fn cmd_function(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        let (name, with) = a.split_first().ok_or_else(unknown)?;
        let args = self.function_arguments(g, src, with)?;
        let list = g.functions(name)?;
        if list.is_empty() {
            return Err(tr(
                "function.scheduled.no_functions",
                vec![Text::lit(super::brigadier::shown_id(name.trim_start_matches('#')))],
            ));
        }
        let mut calls = Vec::new();
        for f in &list {
            let lines =
                f.with(args.as_ref()).map_err(|e| tr("function.instantiationFailure", vec![Text::lit(&f.id), e]))?;
            calls.push((lines, &f.id));
        }
        if !super::command_blocks::unheard(g, eid) {
            let msg = match &list[..] {
                [f] => tr("function.scheduled.single", vec![Text::lit(&f.id)]),
                l => tr("function.scheduled.multiple", vec![format_list(l.iter().map(|f| Text::lit(&f.id)).collect())]),
            };
            self.cmd_success(g, eid, msg, true);
        }
        // That it was called is no outcome yet.
        (g.outcome, g.result) = ((false, 0), None);

        let flow = &mut g.flow;
        flow.later = true;
        let hears = flow.hears.clone();
        // `decorateOutputIfNeeded`: inside of a function nobody is told.
        let told = (flow.frame.depth == 0).then_some(eid);
        let and_told = |mut l: Vec<Hear>, id: &String| {
            l.extend(told.map(|to| Hear::Told(to, id.as_str().into())));
            l
        };
        let src = *src;
        if flow.returning {
            let frame = flow.frame.clone();
            let all: Vec<Hear> = hears.into_iter().chain(frame.hears.iter().cloned()).collect();
            for (lines, id) in calls {
                let inner = Frame { depth: frame.depth + 1, stop: frame.stop, hears: and_told(all.clone(), id) };
                flow.queue(Task::Call { lines, src, frame: inner, depth: frame.depth });
            }
            flow.queue(Task::Fallthrough(frame));
            return Ok(());
        }
        let sum = (calls.len() > 1 && !hears.is_empty()).then(|| Arc::new(Mutex::new(None)));
        for (lines, id) in calls {
            let hears = sum.as_ref().map_or_else(|| hears.clone(), |s| vec![Hear::Sum(s.clone())]);
            let frame = flow.inner(and_told(hears, id));
            flow.queue(Task::Call { lines, src, frame, depth: flow.frame.depth });
        }
        if let Some(sum) = sum {
            flow.queue(Task::Total { sum, hears, depth: flow.frame.depth });
        }
        Ok(())
    }

    /// What stands behind the name: `{...}` or `with <place> [path]`.
    fn function_arguments(&self, g: &TenantInner, src: &Source, a: &[&str]) -> Result<Option<Compound>, Text> {
        let (place, path) = match a {
            [] => return Ok(None),
            ["with", place @ ..] => {
                let (at, n) = self.data_place(g, src, place)?;
                (at.load(g), place.get(n).copied())
            }
            _ => return parse_snbt_compound(&a.join(" ")).map(Some).map_err(|_| unknown()),
        };
        let Some(path) = path else {
            return Ok(Some(place.as_compound().cloned().unwrap_or_default()));
        };
        let found = NbtPath::parse(path).ok_or_else(unknown)?.get(&place)?;
        match &found[..] {
            [t] => match &**t {
                Tag::Compound(c) => Ok(Some(c.clone())),
                t => Err(tr("function.error.argument_not_compound", vec![Text::lit(kind(t))])),
            },
            _ => Err(tr("data.get.multiple", vec![])),
        }
    }

    /// `ExecuteCommand.scheduleFunctionConditionsAndTest`: the functions run for each source, then `paused` goes on
    /// with those for which one returned something else than 0, or did not.
    pub(super) fn queue_function_test(&self, g: &mut TenantInner, name: &str, want: bool, paused: Paused) -> R {
        let list = g.functions(name)?;
        let mut calls = Vec::new();
        for f in &list {
            calls.push(
                f.with(None).map_err(|e| tr("execute.function.instantiationFailure", vec![Text::lit(&f.id), e]))?,
            );
        }
        let flow = &mut g.flow;
        if calls.is_empty() || paused.now.is_empty() {
            return Ok(());
        }
        flow.later = true;
        for (i, c) in paused.now.iter().enumerate() {
            let hear = Hear::Passes(paused.passed.clone(), i, want);
            flow.queue(Task::Test { calls: calls.clone(), src: c.src, hear, depth: flow.frame.depth });
        }
        let task = Task::Resume {
            paused: Box::new(paused),
            hears: flow.hears.clone(),
            returning: flow.returning,
            frame: flow.frame.clone(),
        };
        flow.queue(task);
        Ok(())
    }

    // ---- /return ----

    pub(super) fn cmd_return(
        &self,
        g: &mut TenantInner,
        eid: i32,
        line: &str,
        a: &[&str],
        interner: &SectionInterner,
    ) -> R {
        let frame = g.flow.frame.clone();
        match a {
            // `ReturnFromCommandCustomModifier`
            ["run", rest @ ..] => {
                g.flow.discard(frame.stop);
                let was = std::mem::replace(&mut g.flow.returning, true);
                g.flow.later = false;
                self.vanilla_words(g, eid, super::commands::from_word(line, rest), rest, interner);
                g.flow.returning = was;
                if !g.flow.later && !g.flow.over {
                    let (ok, n) = g.outcome;
                    g.flow.returns(&frame, ok, n);
                }
            }
            ["fail"] => {
                g.outcome = (false, 0);
                g.flow.returns(&frame, false, 0);
            }
            [v] => {
                let n = v.parse().unwrap_or(0);
                g.outcome = (true, n);
                g.flow.returns(&frame, true, n);
            }
            _ => return Err(unknown()),
        }
        g.flow.over = true;
        Ok(())
    }

    // ---- the tags of the game, and /schedule ----

    /// `createCommandSourceStack` of the server
    fn server_source(g: &TenantInner) -> Source {
        let at = g.spawn_point(Dimension::OVERWORLD);
        Source {
            entity: None,
            dim: Dimension::OVERWORLD,
            pos: (at.x as f64, at.y as f64, at.z as f64),
            rot: (0.0, 0.0),
            eye_height: 0.0,
            eyes: false,
        }
    }

    /// `ServerFunctionManager.execute`, in the name of the server
    fn run_functions(&self, g: &mut TenantInner, list: &[Arc<Function>], interner: &SectionInterner) {
        for f in list {
            let lines = match f.with(None) {
                Ok(lines) => lines,
                Err(_) => {
                    tracing::warn!(
                        instance = self.whereabouts(),
                        "Failed to execute function {}: it needs arguments",
                        f.id
                    );
                    continue;
                }
            };
            let before = std::mem::take(&mut g.flow);
            let frame = g.flow.inner(Vec::new());
            g.flow.fresh.push(Task::Call { lines, src: Self::server_source(g), frame, depth: 0 });
            self.run_queue(g, BLOCK, interner);
            g.flow = before;
        }
    }

    /// `ServerFunctionManager.tick`
    pub(crate) fn tick_functions(&self, g: &mut TenantInner, interner: &SectionInterner) {
        if std::mem::take(&mut g.packs_new) {
            let l = g.packs.tag("minecraft:load").to_vec();
            self.run_functions(g, &l, interner);
        }
        let l = g.packs.tag("minecraft:tick");
        if !l.is_empty() {
            let l = l.to_vec();
            self.run_functions(g, &l, interner);
        }
    }

    /// `TimerQueue.tick`
    pub(crate) fn tick_timers(&self, g: &mut TenantInner, interner: &SectionInterner) {
        while g.state.timers.first().is_some_and(|t| t.0 <= g.meta.world_age) {
            let (_, name) = g.state.timers.remove(0);
            g.survival_dirty = true;
            let l = g.functions(&name).unwrap_or_default();
            self.run_functions(g, &l, interner);
        }
    }

    /// `ScheduleCommand`
    pub(super) fn cmd_schedule(&self, g: &mut TenantInner, eid: i32, a: &[&str]) -> R {
        let shown = |name: &str| super::brigadier::shown_id(name.trim_start_matches('#'));
        let (name, time, append) = match a {
            ["clear", name] => {
                let id = super::brigadier::shown_id(name);
                let n = g.state.timers.len();
                g.state.timers.retain(|t| t.1 != id);
                let n = (n - g.state.timers.len()) as i32;
                if n == 0 {
                    return Err(tr("schedule.cleared.failure", vec![Text::lit(id)]));
                }
                (g.survival_dirty, g.result) = (true, Some(n));
                self.cmd_success(g, eid, tr("schedule.cleared.success", vec![Text::arg(n), Text::lit(id)]), true);
                return Ok(());
            }
            ["function", name, time] => (*name, *time, false),
            ["function", name, time, how] => (*name, *time, *how == "append"),
            _ => return Err(unknown()),
        };
        let time = super::tick_rate::parse_time_argument(time, 0).ok_or_else(unknown)?;
        let (id, tag) = (shown(name), name.starts_with('#'));
        if tag && !g.packs.has_tag(&id) {
            return Err(Text::tr("arguments.function.tag.unknown", vec![Text::lit(id)]));
        }
        let list = g.functions(name)?;
        if time == 0 {
            return Err(tr("schedule.same_tick", vec![]));
        }
        if !tag && !list[0].params.is_empty() {
            return Err(tr("schedule.macro", vec![]));
        }
        let at = g.meta.world_age + time as i64;
        let key = if tag { format!("#{id}") } else { id.clone() };
        let l = &mut g.state.timers;
        if !append {
            l.retain(|t| t.1 != key);
        }
        if !l.iter().any(|t| t.0 == at && t.1 == key) {
            l.insert(l.partition_point(|t| t.0 <= at), (at, key));
        }
        (g.survival_dirty, g.result) = (true, Some(at.rem_euclid(i32::MAX as i64) as i32));
        let what = if tag { "tag" } else { "function" };
        let args = vec![Text::lit(id), Text::arg(time), Text::arg(at)];
        self.cmd_success(g, eid, tr(&format!("schedule.created.{what}"), args), true);
        Ok(())
    }

    // ---- /datapack ----

    /// `Pack.getChatLink`
    fn pack_link(g: &TenantInner, id: &str, on: bool) -> Text {
        let (title, about, source) = match id {
            "vanilla" => {
                (Text::tr("dataPack.vanilla.name", vec![]), Text::tr("dataPack.vanilla.description", vec![]), "builtin")
            }
            "paper" => (Text::lit("paper"), Text::lit("Built-in Paper Datapack"), "builtin"),
            "file/bukkit" => {
                (Text::lit("bukkit"), Text::lit("Data pack for resources provided by Bukkit plugins"), "world")
            }
            _ => (
                Text::lit(id.trim_start_matches("file/")),
                g.packs.known.get(id).cloned().unwrap_or(Text::lit("")),
                "world",
            ),
        };
        let quoted = if id.chars().all(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c)) {
            id.to_string()
        } else {
            format!("\"{id}\"")
        };
        let source = Text::tr(format!("pack.source.{source}"), vec![]);
        Text::tr(
            "chat.square_brackets",
            vec![Text::tr("pack.nameAndSource", vec![Text::lit(id), source]).color("gray")],
        )
        .color(if on { "green" } else { "red" })
        .insertion(&quoted)
        .hover_text(&Text::Concat(vec![title, Text::lit("\n"), about]))
    }

    /// Packs that are there but not on.
    pub(super) fn packs_off(g: &TenantInner) -> Vec<String> {
        let on = g.state.packs.selected();
        g.packs.known.keys().filter(|id| !on.contains(id)).cloned().collect()
    }

    pub(super) fn cmd_datapack(&self, g: &mut TenantInner, eid: i32, a: &[&str]) -> R {
        let on = g.state.packs.selected();
        let clean = |name: &str| name.trim_matches('"').to_string();
        match a {
            ["list", rest @ ..] => {
                let off = Self::packs_off(g);
                let links = |g: &TenantInner, l: &[String], on| {
                    format_list(l.iter().map(|id| Self::pack_link(g, id, on)).collect())
                };
                let count = |n: usize| Text::arg(n as i32);
                if rest.first() != Some(&"available") {
                    g.result = Some(on.len() as i32);
                    let l = links(g, &on, true);
                    self.cmd_success(g, eid, tr("datapack.list.enabled.success", vec![count(on.len()), l]), false);
                }
                if rest.first() != Some(&"enabled") {
                    g.result = Some((off.len() + on.len() * rest.is_empty() as usize) as i32);
                    let msg = match off.len() {
                        0 => tr("datapack.list.available.none", vec![]),
                        n => tr("datapack.list.available.success", vec![count(n), links(g, &off, false)]),
                    };
                    self.cmd_success(g, eid, msg, false);
                }
                Ok(())
            }
            [op @ ("enable" | "disable"), name, place @ ..] => {
                let name = clean(name);
                let is_on = on.contains(&name);
                let why = match *op {
                    _ if !BUILT_IN.contains(&name.as_str()) && !g.packs.known.contains_key(&name) => "datapack.unknown",
                    "enable" if is_on => "datapack.enable.failed",
                    "disable" if !is_on => "datapack.disable.failed",
                    // A server cannot go without what it is made of.
                    "disable" if BUILT_IN.contains(&name.as_str()) => "datapack.disable.failed.feature",
                    _ => "",
                };
                if !why.is_empty() {
                    return Err(tr(why, vec![Text::lit(name)]));
                }
                let mut to = Choice { on, off: g.state.packs.off.clone() };
                let link = Self::pack_link(g, &name, *op == "enable");
                if *op == "disable" {
                    to.on.retain(|p| *p != name);
                    to.off.push(name);
                } else {
                    let at = match place {
                        ["first"] => 0,
                        ["before" | "after", other] => {
                            let other = clean(other);
                            let at = to.on.iter().position(|p| *p == other);
                            let key = if g.packs.known.contains_key(&other) {
                                "datapack.disable.failed"
                            } else {
                                "datapack.unknown"
                            };
                            at.ok_or_else(|| tr(key, vec![Text::lit(other)]))? + (place[0] == "after") as usize
                        }
                        _ => to.on.len(),
                    };
                    to.off.retain(|p| *p != name);
                    to.on.insert(at, name);
                }
                self.cmd_success(g, eid, tr(&format!("datapack.modify.{op}"), vec![link]), true);
                // Known at once, also to those who ask before everything is read.
                g.state.packs = to.clone();
                g.survival_dirty = true;
                self.reload_datapacks(to);
                Ok(())
            }
            _ => Err(unknown()),
        }
    }
}

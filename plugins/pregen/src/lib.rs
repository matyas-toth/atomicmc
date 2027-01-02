//! `/pregen`: generates the world before anybody gets there, so that nobody has to wait for new land. The commands are
//! much like those of Chunky, which people know from Paper and Fabric.

mod area;

use area::{Area, Place, Shape};
use atomic_sdk::prelude::*;
use atomic_sdk::{Generated, Operation, fail};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// Requests that are under way at a time, so that the server always has something to do.
const AHEAD: usize = 4;
/// Blocks. A square of this size would take more than 20 TB.
const MAX_RADIUS: i32 = 500_000;
const EDGE: i32 = 29_999_984;
/// Bytes a chunk takes on the disk, for a guess before there is anything to go by.
const USUAL: u64 = 5_500;
/// Milliseconds between two times the progress is stored.
const SAVE_EVERY: u64 = 5_000;
/// The speed is that of the last minute.
const SPEED_OVER: u64 = 60_000;

/// `[plugin.pregen.config]` in the configuration of the server.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    /// Seconds between two lines about the progress in the log. 0 writes none.
    log_every: u64,
    /// Rest while so many players are in the Instance. 0 never rests.
    rest_at_players: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self { log_every: 60, rest_at_players: 0 }
    }
}

/// What somebody picked, before they start it.
#[derive(Clone, Copy)]
struct Selection {
    space: Space,
    area: Area,
}

/// A piece of work, as it is stored.
#[derive(Clone, Serialize, Deserialize)]
struct Task {
    world: World,
    dimension: Dimension,
    area: Area,
    at: Place,
    /// Chunks that are done, and how many of them were made for this.
    done: u64,
    made: u64,
    bytes: u64,
    /// Milliseconds it took so far.
    spent: u64,
    paused: bool,
    /// Who hears when it is done.
    owner: PlayerId,
}

impl Task {
    fn space(&self) -> Space {
        self.world.at(self.dimension)
    }

    fn total(&self) -> u64 {
        self.area.count()
    }
}

/// A task of this Instance.
struct Running {
    task: Task,
    total: u64,
    /// Goes up when it is paused or continued, so that whoever worked on it before notices.
    turn: u64,
    saved: u64,
    logged: u64,
    /// When how many chunks were done, for the speed.
    marks: VecDeque<(u64, u64)>,
}

impl Running {
    fn new(task: Task) -> Self {
        Self { total: task.total(), task, turn: 0, saved: 0, logged: 0, marks: VecDeque::new() }
    }

    fn mark(&mut self, now: u64) {
        self.marks.push_back((now, self.task.done));
        while self.marks.len() > 2 && self.marks[1].0 + SPEED_OVER < now {
            self.marks.pop_front();
        }
    }

    /// Chunks per second.
    fn speed(&self) -> Option<f64> {
        let (first, last) = (self.marks.front()?, self.marks.back()?);
        (last.0 > first.0 + 500).then(|| (last.1 - first.1) as f64 * 1000.0 / (last.0 - first.0) as f64)
    }

    fn progress(&self) -> String {
        let t = &self.task;
        let share = t.done as f64 * 100.0 / self.total.max(1) as f64;
        let mut line = format!("{} of {} chunks ({share:.2}%)", number(t.done), number(self.total));
        if t.paused {
            return line + ", paused";
        }
        if let Some(speed) = self.speed().filter(|s| *s > 0.0) {
            let left = (self.total - t.done) as f64 / speed;
            line += &format!(", {speed:.1} per second, {} left", time(left as u64));
        }
        line
    }
}

fn number(n: u64) -> String {
    let digits = n.to_string();
    let parts: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|p| std::str::from_utf8(p).unwrap_or("")).collect();
    parts.join(",")
}

fn time(seconds: u64) -> String {
    match (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60) {
        (0, 0, 0, s) => format!("{s}s"),
        (0, 0, m, s) => format!("{m}m {s}s"),
        (0, h, m, _) => format!("{h}h {m}m"),
        (d, h, ..) => format!("{d}d {h}h"),
    }
}

fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1000.0) } else { format!("{mb:.1} MB") }
}

fn dimension_name(d: Dimension) -> &'static str {
    match d {
        Dimension::Overworld => "overworld",
        Dimension::TheNether => "the_nether",
        Dimension::TheEnd => "the_end",
    }
}

/// `survival` for an overworld, `survival/the_nether` for the others.
fn name(space: Space) -> String {
    match space.dimension {
        Dimension::Overworld => space.world.to_string(),
        other => format!("{}/{}", space.world, dimension_name(other)),
    }
}

fn describe(area: &Area) -> String {
    let shape = if area.shape == Shape::Square { "square" } else { "circle" };
    format!("a {shape} of {} blocks around {} {}", number(area.radius as u64), area.x, area.z)
}

fn say(text: impl Into<Text>) -> Text {
    Text::new("pregen").gold().append(Text::new(" › ").dark_gray()).append(Text::new("").white().append(text))
}

/// Everything this copy knows.
struct Pregen {
    config: Config,
    /// Of this Instance in the storage, which a plugin of the Network has for all of them.
    prefix: String,
    /// By the name of the dimension.
    running: RefCell<BTreeMap<String, Running>>,
    selections: RefCell<BTreeMap<PlayerId, Selection>>,
}

impl Pregen {
    fn selection(&self, player: &Player) -> Result<Selection> {
        if let Some(s) = self.selections.borrow().get(&player.id) {
            return Ok(*s);
        }
        let area = Area { shape: Shape::Square, x: 0, z: 0, radius: 500 };
        // The console is nowhere, so it begins with the first World.
        let space = if player.is_console() { Space::default() } else { player.info()?.position.space() };
        Ok(Selection { space, area })
    }

    /// Change what somebody picked, and tell them how it looks now.
    fn select(&self, cx: &CommandContext, change: impl FnOnce(&mut Selection)) -> Result<()> {
        let mut s = self.selection(&cx.player)?;
        change(&mut s);
        self.selections.borrow_mut().insert(cx.player.id, s);
        cx.reply(say(format!("{}: {}, {} chunks", name(s.space), describe(&s.area), number(s.area.count()))));
        Ok(())
    }

    fn save(&self, key: &str) {
        let mut all = self.running.borrow_mut();
        let Some(r) = all.get_mut(key) else { return };
        r.saved = server::now_ms();
        if let Err(e) = storage::set(&format!("{}{key}", self.prefix), &r.task) {
            warn!("Cannot store how far {key} is: {}", e.message);
        }
    }

    fn forget(&self, key: &str) -> Result<()> {
        self.running.borrow_mut().remove(key);
        storage::remove(&format!("{}{key}", self.prefix))
    }

    /// Log something, and tell whoever started it if they are here.
    fn report(&self, owner: PlayerId, line: String) {
        info!("{line}");
        if let Some(p) = server::players().into_iter().find(|p| p.id == owner) {
            p.tell(say(line));
        }
    }

    /// Whether somebody works on a task in this turn.
    fn goes_on(&self, key: &str, turn: u64) -> bool {
        self.running.borrow().get(key).is_some_and(|r| r.turn == turn && !r.task.paused)
    }

    fn rests(&self) -> bool {
        let most = self.config.rest_at_players;
        most > 0 && server::players().len() >= most
    }

    /// Begin to work on a task that is in the list.
    fn launch(self: &Rc<Self>, key: String) {
        let turn = {
            let mut all = self.running.borrow_mut();
            let Some(r) = all.get_mut(&key) else { return };
            r.turn += 1;
            r.task.paused = false;
            r.marks.clear();
            r.logged = server::now_ms();
            r.turn
        };
        self.save(&key);
        let pregen = self.clone();
        spawn(async move { pregen.work(key, turn).await });
    }

    /// Generate one part after the other. After a pause or a restart it goes on behind the last part that was done;
    /// what the server made beyond that is there already, which takes next to no time.
    async fn work(&self, key: String, turn: u64) {
        let Some((space, area, mut next)) =
            self.running.borrow().get(&key).map(|r| (r.task.space(), r.task.area, r.task.at))
        else {
            return;
        };
        let mut ahead: VecDeque<(Operation<Generated>, u64, Place)> = VecDeque::new();
        let mut before = server::now_ms();
        if let Some(r) = self.running.borrow_mut().get_mut(&key) {
            r.mark(before);
        }
        loop {
            while ahead.len() < AHEAD && !self.rests() {
                let Some((chunks, after)) = area.next(next) else { break };
                let count = chunks.len() as u64;
                ahead.push_back((space.generate(chunks), count, after));
                next = after;
            }
            let Some((operation, count, after)) = ahead.pop_front() else {
                if area.next(next).is_none() {
                    return self.finish(&key);
                }
                // Too many players. That does not count as time.
                wait(20).await;
                if !self.goes_on(&key, turn) {
                    return;
                }
                before = server::now_ms();
                if let Some(r) = self.running.borrow_mut().get_mut(&key) {
                    r.marks.clear();
                    r.mark(before);
                }
                continue;
            };
            let result = operation.await;
            if !self.goes_on(&key, turn) {
                return;
            }
            let now = server::now_ms();
            match result {
                Ok(g) => {
                    let (save, log) = {
                        let mut all = self.running.borrow_mut();
                        let Some(r) = all.get_mut(&key) else { return };
                        let t = &mut r.task;
                        (t.at, t.done, t.made) = (after, t.done + count, t.made + u64::from(g.made));
                        (t.bytes, t.spent) = (t.bytes + g.bytes, t.spent + now.saturating_sub(before));
                        r.mark(now);
                        let every = self.config.log_every * 1000;
                        let log = every > 0 && now >= r.logged + every;
                        if log {
                            r.logged = now;
                        }
                        (now >= r.saved + SAVE_EVERY, log.then(|| r.progress()))
                    };
                    before = now;
                    if save {
                        self.save(&key);
                    }
                    if let Some(line) = log {
                        info!("{key}: {line}");
                    }
                }
                Err(e) => {
                    let owner = self.running.borrow_mut().get_mut(&key).map(|r| {
                        r.task.paused = true;
                        r.task.owner
                    });
                    self.save(&key);
                    if let Some(owner) = owner {
                        self.report(owner, format!("{key} is paused: {}", e.message));
                    }
                    return;
                }
            }
        }
    }

    fn finish(&self, key: &str) {
        let Some(t) = self.running.borrow().get(key).map(|r| r.task.clone()) else { return };
        if let Err(e) = self.forget(key) {
            warn!("Cannot store that {key} is done: {}", e.message);
        }
        let there = match t.done - t.made {
            0 => String::new(),
            n => format!(", {} were there already", number(n)),
        };
        let (made, took) = (number(t.made), time(t.spent / 1000));
        self.report(t.owner, format!("{key} is done: {made} new chunks in {took}, {} on the disk{there}", size(t.bytes)));
    }

    async fn start(self: &Rc<Self>, cx: &CommandContext, s: Selection) -> Result<()> {
        let key = name(s.space);
        let taken = |all: &BTreeMap<String, Running>| match all.get(&key) {
            Some(r) if r.task.paused => fail(format!("{key} is paused. Use /pregen continue {key}, or /pregen cancel {key} first")),
            Some(_) => fail(format!("{key} is being generated already. /pregen progress tells how far it is")),
            None => Ok(()),
        };
        taken(&self.running.borrow())?;
        if s.area.x.abs() + s.area.radius > EDGE || s.area.z.abs() + s.area.radius > EDGE {
            return fail("That reaches beyond the edge of the world");
        }
        // Whether there is any terrain to generate, and room for it.
        s.space.generate(Vec::new()).await?;
        taken(&self.running.borrow())?;
        let task = Task {
            world: s.space.world,
            dimension: s.space.dimension,
            area: s.area,
            at: Place::default(),
            done: 0,
            made: 0,
            bytes: 0,
            spent: 0,
            paused: false,
            owner: cx.player.id,
        };
        let count = task.total();
        self.running.borrow_mut().insert(key.clone(), Running::new(task));
        self.launch(key.clone());
        let line = format!("{key}: generating {}, {} chunks", describe(&s.area), number(count));
        // The console sees the answer in the log.
        if !cx.player.is_console() {
            info!("{line}, started by {}", cx.player.name);
        }
        cx.reply(say(format!("{line}. That may take about {} on the disk", size(count * USUAL))));
        Ok(())
    }

    /// The tasks a command is about: the one that is named, or all that are paused, or all that are not.
    fn pick(&self, which: Option<String>, paused: Option<bool>) -> Result<Vec<String>> {
        let all = self.running.borrow();
        let fits = |r: &Running| paused.is_none_or(|p| r.task.paused == p);
        let keys: Vec<String> = match which {
            Some(key) => match all.get(&key) {
                None => return fail(format!("There is no task for {key}")),
                Some(r) if !fits(r) => return fail(format!("{key} is {}", if r.task.paused { "paused already" } else { "not paused" })),
                Some(_) => vec![key],
            },
            None => all.iter().filter(|(_, r)| fits(r)).map(|(key, _)| key.clone()).collect(),
        };
        if keys.is_empty() {
            return fail(match paused {
                Some(true) => "Nothing is paused",
                Some(false) => "Nothing is being generated",
                None => "There are no tasks",
            });
        }
        Ok(keys)
    }

    /// One of the tasks there are. Its world may be gone.
    fn task_arg(self: &Rc<Self>) -> arg::Optional<arg::Custom<String>> {
        let pregen = self.clone();
        let all = move |_: &Player| Ok(pregen.running.borrow().keys().cloned().collect());
        arg::choice_by("task", all, String::clone).optional()
    }

    fn pause(&self, key: &str) {
        if let Some(r) = self.running.borrow_mut().get_mut(key) {
            r.task.paused = true;
        }
        self.save(key);
    }
}

/// A dimension, such as `survival` or `farms/the_nether`.
fn world_arg() -> arg::Custom<Space> {
    let all = |_: &Player| {
        let of = |w: WorldInfo| [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd].map(|d| w.world.at(d));
        Ok(worlds::list().into_iter().flat_map(of).collect())
    };
    arg::choice_by("world", all, |s: &Space| name(*s))
}

fn shape_of(text: &str) -> Shape {
    if text == "circle" { Shape::Circle } else { Shape::Square }
}

fn setup(app: &mut App) -> Result<()> {
    app.permission("pregen.use", "Generate the world ahead of the players", Access::Granted);
    let prefix = format!("task/{}/{}/", app.instance().service, app.instance().instance);
    let pregen = Rc::new(Pregen { config: app.config()?, prefix, running: RefCell::default(), selections: RefCell::default() });
    if !app.in_background() {
        // What was under way when the server stopped goes on.
        for (key, task) in storage::all::<Task>(&pregen.prefix)? {
            let key = key[pregen.prefix.len()..].to_string();
            let goes_on = !task.paused;
            pregen.running.borrow_mut().insert(key.clone(), Running::new(task));
            if goes_on {
                info!("{key} goes on");
                pregen.launch(key);
            }
        }
    }
    app.on_stop({
        let c = pregen.clone();
        move || {
            let keys: Vec<String> = c.running.borrow().keys().cloned().collect();
            keys.iter().for_each(|key| c.save(key));
        }
    });

    let shape = || arg::choice("shape", ["square", "circle"]);
    let coordinate = |name: &str| arg::integer(name).min(i64::from(-EDGE)).max(i64::from(EDGE));
    let radius = || arg::integer("radius").min(0).max(i64::from(MAX_RADIUS));
    let help = |cx: &CommandContext| {
        cx.reply(say("generates the world before anybody gets there"));
        for (command, what) in [
            ("world [world]", "where; farms/the_nether is a Nether"),
            ("shape <square|circle>", ""),
            ("center [x] [z]", "the middle; where you stand without any numbers"),
            ("spawn", "the middle is the spawn of the world"),
            ("radius <blocks>", "how far it goes in every direction"),
            ("selection", "what you picked"),
            ("start [world] [shape] [x] [z] [radius]", "what you picked, or what you type"),
            ("progress", "how far it is"),
            ("pause|continue|cancel [world]", "all of them without a world"),
        ] {
            let line = Text::new(format!("/pregen {command}")).yellow();
            let typed = command.split(' ').next().filter(|c| !c.contains('|')).unwrap_or("");
            let line = line.on_click_suggest(format!("/pregen {typed}"));
            cx.reply(if what.is_empty() { line } else { line.append(Text::new(format!("  {what}")).gray()) });
        }
    };
    let c = &pregen;
    app.command("pregen").about("Generate the world ahead of the players").permission("pregen.use").console().alone(help).group(|pregen| {
        let on = c.clone();
        pregen.command("world").about("Pick the world").arg(world_arg().optional()).run(move |cx, (space,)| {
            let space = match space {
                Some(space) => space,
                None => cx.player.info()?.position.space(),
            };
            on.select(cx, |s| s.space = space)
        });
        let on = c.clone();
        pregen.command("shape").about("Pick the shape").arg(shape()).run(move |cx, (shape,)| on.select(cx, |s| s.area.shape = shape_of(&shape)));
        let on = c.clone();
        pregen
            .command("center")
            .about("Pick the middle")
            .arg(coordinate("x").optional())
            .arg(coordinate("z").optional())
            .run(move |cx, (x, z)| {
                let (x, z) = match (x, z) {
                    (Some(x), Some(z)) => (x as i32, z as i32),
                    (None, _) => {
                        let at = cx.player.info()?.position.block();
                        (at.x, at.z)
                    }
                    _ => return fail("Type both x and z, or nothing for where you stand"),
                };
                on.select(cx, |s| (s.area.x, s.area.z) = (x, z))
            });
        let on = c.clone();
        pregen.command("spawn").about("The spawn of the world is the middle").run(move |cx, ()| {
            let world = on.selection(&cx.player)?.space.world;
            let at = worlds::get(world.name())?.spawn.block();
            on.select(cx, |s| (s.area.x, s.area.z) = (at.x, at.z))
        });
        let on = c.clone();
        pregen.command("radius").about("Pick how far it goes").arg(radius()).run(move |cx, (radius,)| on.select(cx, |s| s.area.radius = radius as i32));
        let on = c.clone();
        pregen.command("selection").about("What you picked").run(move |cx, ()| on.select(cx, |_| {}));
        let on = c.clone();
        pregen
            .command("start")
            .about("Generate what you picked, or what you type")
            .arg(world_arg().optional())
            .arg(shape().optional())
            .arg(coordinate("x").optional())
            .arg(coordinate("z").optional())
            .arg(radius().optional())
            .run_async(move |cx, (space, shape, x, z, radius)| {
                let on = on.clone();
                async move {
                    if x.is_some() && z.is_none() {
                        return fail("Type z as well");
                    }
                    let mut s = on.selection(&cx.player)?;
                    s.space = space.unwrap_or(s.space);
                    s.area.shape = shape.map_or(s.area.shape, |s| shape_of(&s));
                    s.area.x = x.map_or(s.area.x, |x| x as i32);
                    s.area.z = z.map_or(s.area.z, |z| z as i32);
                    s.area.radius = radius.map_or(s.area.radius, |r| r as i32);
                    on.start(&cx, s).await
                }
            });
        let on = c.clone();
        pregen.command("progress").about("How far it is").run(move |cx, ()| {
            for key in on.pick(None, None)? {
                let line = on.running.borrow().get(&key).map(Running::progress);
                let rests = if on.rests() { ", resting while players are here" } else { "" };
                cx.reply(say(format!("{key}: {}{rests}", line.unwrap_or_default())));
            }
            Ok(())
        });
        let on = c.clone();
        pregen.command("pause").about("Stop for now").arg(c.task_arg()).run(move |cx, (key,)| {
            for key in on.pick(key, Some(false))? {
                on.pause(&key);
                cx.reply(say(format!("{key} is paused. /pregen continue goes on with it")));
            }
            Ok(())
        });
        let on = c.clone();
        pregen.command("continue").about("Go on with what is paused").arg(c.task_arg()).run(move |cx, (key,)| {
            for key in on.pick(key, Some(true))? {
                on.launch(key.clone());
                cx.reply(say(format!("{key} goes on")));
            }
            Ok(())
        });
        let on = c.clone();
        pregen.command("cancel").about("Stop for good").arg(c.task_arg()).run(move |cx, (key,)| {
            for key in on.pick(key, None)? {
                on.forget(&key)?;
                cx.reply(say(format!("{key} is cancelled. What was generated stays")));
            }
            Ok(())
        });
    });
    Ok(())
}

atomic_sdk::plugin!(setup);

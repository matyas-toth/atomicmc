//! One match. The copy of the plugin in an arena lives as long as the match does.
//!
//! `Gathering` until both players are there, then rounds of `Caged` and `Playing`, then `Over` until everybody is sent
//! back and the arena is taken away. Time is counted in quarters of a second, because [`Game::step`] runs that often.

use crate::config::{Map, Team};
use crate::kit::{self, Layout};
use crate::matchmaking::{self, Match, PLAYERS, Stage, Tally};
use crate::profile::{self, End, Outcome};
use crate::{Here, go_to_lobby};
use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Steps in a second.
const SECOND: u32 = 4;
/// How long both players may take to arrive.
const GATHER: u32 = 12 * SECOND;
/// Who hit somebody last gets the kill if it happens within this time.
const CREDIT: u32 = 10 * SECOND;
/// How long people stand around afterwards.
const AFTER: u32 = 12 * SECOND;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Since how many steps.
    Gathering(u32),
    /// Steps until the cages open.
    Caged(u32),
    Playing,
    Over(u32),
}

struct Fighter {
    player: Player,
    team: Team,
    /// They came, and did not leave.
    here: bool,
    goals: u32,
    kills: u32,
    deaths: u32,
    level: u32,
    layout: Layout,
    /// Who hit them, and in which step.
    hit: Option<(PlayerId, u32)>,
    /// They have no health left, and come back in the next tick.
    dying: bool,
}

struct Game {
    here: Rc<Here>,
    map: Map,
    record: Match,
    fighters: Vec<Fighter>,
    phase: Phase,
    /// Steps since the arena is awake.
    clock: u32,
    /// Steps until the time is up.
    left: u32,
    /// Known when it is over, and nobody after a draw.
    winner: Option<Team>,
    /// Who scored just now. It stays on the screen while the cages are closed.
    headline: Option<Text>,
    /// The arena is being taken away.
    closed: bool,
}

type Shared = Rc<RefCell<Game>>;

thread_local! {
    static GAME: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// Whether somebody is in the middle of a match here.
pub fn is_playing(id: PlayerId) -> bool {
    GAME.with_borrow(|g| {
        g.as_ref().is_some_and(|g| {
            let g = g.borrow();
            !matches!(g.phase, Phase::Over(_)) && g.fighters.iter().any(|f| f.here && f.player.id == id)
        })
    })
}

pub fn setup(app: &mut App, here: &Rc<Here>, arena: &str) -> Result<()> {
    let record = matchmaking::find(arena);
    let Some((record, map)) = record.and_then(|r| here.config.map(&r.map).cloned().map(|map| (r, map))) else {
        // The match is over, or this Instance is none of ours.
        let h = here.clone();
        app.after::<PlayerJoin>(move |e| go_to_lobby(&h, &e.player));
        return Ok(());
    };
    if record.stage == Stage::Over {
        // Loaded anew after the end. Everybody has got what they get, so nothing may begin again.
        let h = here.clone();
        app.after::<PlayerJoin>(move |e| go_to_lobby(&h, &e.player));
        if !app.in_background() {
            spawn(send_everybody_home(here.clone(), record.arena));
        }
        return Ok(());
    }

    let fighter = |((player, team), tally): ((&Player, Team), Tally)| Fighter {
        player: player.clone(),
        team,
        here: false,
        goals: tally.goals,
        kills: tally.kills,
        deaths: tally.deaths,
        level: 1,
        layout: Layout::new(),
        hit: None,
        dying: false,
    };
    let fighters = record.players.iter().zip(Team::BOTH).zip(record.tallies).map(fighter).collect();
    let left = record.left * SECOND;
    let game = Game { here: here.clone(), map, record, fighters, phase: Phase::Gathering(0), clock: 0, left, winner: None, headline: None, closed: false };
    let game: Shared = Rc::new(RefCell::new(game));
    GAME.set(Some(game.clone()));
    watch(&game)?;

    let g = game.clone();
    app.after::<PlayerJoin>(move |e| g.borrow_mut().arrive(&e.player));
    let g = game.clone();
    app.after::<PlayerLeave>(move |e| g.borrow_mut().left(&e.player));
    let g = game.clone();
    app.every(20 / SECOND, move || g.borrow_mut().step());
    rules(app, &game);

    // When the plugin is loaded anew in the middle of a match, it goes on with another round.
    if !app.in_background() {
        spawn(async move {
            wait(1).await;
            for player in server::players() {
                game.borrow_mut().arrive(&player);
            }
        });
    }
    Ok(())
}

/// Goals, and the void below.
fn watch(game: &Shared) -> Result<()> {
    let map = game.borrow().map.clone();
    for team in Team::BOTH {
        let g = game.clone();
        map.space().watch(map.side(team).goal)?.on_enter(move |player| g.borrow_mut().in_goal(player, team));
    }
    let below = Area::new(BlockPos::new(-10_000, -2048, -10_000), BlockPos::new(10_000, map.void - 1, 10_000));
    let g = game.clone();
    map.space().watch(below)?.on_enter(move |player| g.borrow_mut().in_void(player));
    Ok(())
}

/// What is allowed, and what things do.
fn rules(app: &mut App, game: &Shared) {
    let g = game.clone();
    app.before::<PlayerDamage>(move |e| {
        let g = g.borrow();
        let fights = g.phase == Phase::Playing && g.fighters.iter().any(|f| f.player.id == e.player.id && f.here && !f.dying);
        if !fights || matches!(e.cause.as_str(), "minecraft:fall" | "minecraft:in_wall") {
            e.deny_silently();
        }
    });
    let g = game.clone();
    app.after::<PlayerDamage>(move |e| {
        if let Some(attacker) = e.attacker.as_ref().and_then(|a| a.player.as_ref()) {
            g.borrow_mut().was_hit(&e.player, attacker, &e.cause);
        }
    });
    // Nobody sees the screen of the dead. They are back at once.
    let g = game.clone();
    app.before::<PlayerDeath>(move |e| {
        e.deny_silently();
        let mut game = g.borrow_mut();
        let Some(f) = game.fighters.iter_mut().find(|f| f.player.id == e.player.id) else { return };
        f.dying = true;
        // The game cannot be changed while it is busy with this blow.
        let (g, player) = (g.clone(), e.player.clone());
        spawn(async move {
            wait(1).await;
            let mut g = g.borrow_mut();
            if g.fighter(player.id).is_some_and(|f| f.dying) {
                g.dies(player.id, "was killed", "died");
            }
        });
    });

    let g = game.clone();
    app.before::<BlockPlace>(move |e| {
        if !g.borrow().may_build(&e.player, e.world, e.pos) {
            e.deny(Text::new("You can't place blocks here").red());
        }
    });
    let g = game.clone();
    app.before::<BlockBreak>(move |e| {
        let clay = ["red_terracotta", "blue_terracotta", "white_terracotta"].iter().any(|c| e.block.is(c));
        if !clay || !g.borrow().may_build(&e.player, e.world, e.pos) {
            e.deny(Text::new("You can't break this").red());
        }
    });
    app.before::<ItemDrop>(|e| e.deny_silently());

    let g = game.clone();
    app.after::<ItemConsume>(move |e| {
        if e.item.is("golden_apple") && g.borrow().phase == Phase::Playing {
            let _ = e.player.set_health(20.0);
        }
    });
    let g = game.clone();
    app.after::<ItemShoot>(move |e| {
        let _ = e.player.set_cooldown("bow", g.borrow().here.config.bow_cooldown);
    });
    let g = game.clone();
    app.before::<ItemUse>(move |e| {
        let what = kit::mark(&e.item).unwrap_or_default().to_string();
        if what == "again" || what == "home" {
            e.deny_silently();
            if what == "again" {
                matchmaking::again(e.player.id);
            }
            go_to_lobby(&g.borrow().here, &e.player);
        }
    });
}

impl Game {
    fn fighter(&mut self, id: PlayerId) -> Option<&mut Fighter> {
        self.fighters.iter_mut().find(|f| f.player.id == id)
    }

    fn score(&self, team: Team) -> u32 {
        self.record.score[team as usize]
    }

    /// Somebody's name in the color of their team.
    fn name(&self, id: PlayerId) -> Text {
        self.fighters.iter().find(|f| f.player.id == id).map_or(Text::new("?"), |f| f.team.paint(&f.player.name))
    }

    /// Where somebody belongs who cannot stay where they are. The void and the goals tell of everybody who came in within
    /// a tick, so a new round may have begun since.
    fn place(&self, team: Team) -> Position {
        match self.phase {
            Phase::Gathering(_) | Phase::Caged(_) => self.map.cage(team),
            Phase::Playing | Phase::Over(_) => self.map.spawn(team),
        }
    }

    fn may_build(&self, player: &Player, world: World, pos: BlockPos) -> bool {
        self.phase == Phase::Playing
            && world == self.map.world
            && self.map.build.contains(pos)
            && self.fighters.iter().any(|f| f.player.id == player.id && f.here)
    }

    /// Let the lobby know how it stands, and whoever goes on after a reload.
    fn publish(&mut self) {
        self.record.left = self.left / SECOND;
        for (tally, f) in self.record.tallies.iter_mut().zip(&self.fighters) {
            *tally = Tally { goals: f.goals, kills: f.kills, deaths: f.deaths };
        }
        self.record.stage = match self.phase {
            Phase::Gathering(_) => Stage::Gathering,
            Phase::Over(_) => Stage::Over,
            _ => Stage::Running,
        };
        matchmaking::put(&self.record);
    }

    // ---- coming and going

    fn arrive(&mut self, player: &Player) {
        let gathering = matches!(self.phase, Phase::Gathering(_));
        let f = match self.fighters.iter_mut().find(|f| f.player.id == player.id) {
            Some(f) if f.here => return,
            Some(f) if gathering => f,
            _ => return self.watches(player),
        };
        let level = profile::level(&self.here.config.exp, profile::load(player.id).exp).number;
        (f.here, f.level, f.layout) = (true, level, kit::load(player.id));
        let team = f.team;
        // The names above the heads have the color of the team.
        let name = team.name();
        for line in [format!("team add {name}"), format!("team modify {name} color {name}"), format!("team join {name} {}", player.name)] {
            let _ = server::run_command(&line);
        }
        self.cage(team, true);
        self.ready(player.id, true);
        let _ = player.set_gamemode(GameMode::Survival);
        if self.fighters.iter().all(|f| f.here) {
            self.introduce();
            self.round();
        } else {
            player.title_for(Text::new(""), Text::new("Waiting for the other player").gray(), [0, 60, 10]);
        }
        self.sidebars();
    }

    /// Somebody who does not play.
    fn watches(&mut self, player: &Player) {
        let _ = player.set_gamemode(GameMode::Spectator);
        let _ = player.teleport(self.map.balcony());
        player.tell(Text::new("You are watching. ").yellow().append(Text::new("/leave").aqua().on_click_run("/leave")).append(" takes you back"));
        self.sidebars();
    }

    fn left(&mut self, player: &Player) {
        let id = player.id;
        if let Some(f) = self.fighter(id).filter(|f| f.here) {
            f.here = false;
            kit::save(id, &f.layout);
            let team = f.team;
            match self.phase {
                Phase::Caged(_) | Phase::Playing => {
                    server::broadcast(self.name(id).append(Text::new(" left the match").gray()));
                    let other = self.fighters.iter().find(|f| f.here).map(|f| f.team);
                    if other != Some(team) {
                        self.end(other);
                    }
                }
                Phase::Gathering(_) => self.call_off(),
                Phase::Over(_) => {}
            }
        }
        if server::players().is_empty() {
            // Also if they were sent home: the arena can fall asleep before `send_everybody_home` hears that they arrived.
            self.closed = true;
            take_away(&self.here, &self.record.arena);
        }
    }

    /// One of them never came. The other one goes on waiting in the lobby.
    fn call_off(&mut self) {
        if self.closed {
            return;
        }
        // Nobody is on the way here any more, so they may go back into the queue.
        self.record.stage = Stage::Over;
        matchmaking::put(&self.record);
        for f in self.fighters.iter().filter(|f| f.here) {
            f.player.tell(Text::new("The other player did not come. You are back in the queue").yellow());
            matchmaking::again(f.player.id);
        }
        self.send_home();
    }

    fn send_home(&mut self) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        spawn(send_everybody_home(self.here.clone(), self.record.arena.clone()));
    }

    // ---- rounds

    fn introduce(&self) {
        for f in &self.fighters {
            if let Some(other) = self.fighters.iter().find(|o| o.team != f.team) {
                let who = profile::star(other.level).append(Text::new(format!(" {}", other.player.name)).white());
                f.player.tell(Text::new("Your opponent: ").gray().append(who));
            }
            f.player.tell(Text::new("Jump into the goal of the other island ").gray().append(Text::new(format!("{} times", self.here.config.goals)).yellow()));
        }
    }

    /// Everybody into their cages.
    fn round(&mut self) {
        self.phase = Phase::Caged(self.here.config.countdown * SECOND);
        Team::BOTH.into_iter().for_each(|team| self.cage(team, true));
        let ids: Vec<PlayerId> = self.fighters.iter().filter(|f| f.here).map(|f| f.player.id).collect();
        ids.into_iter().for_each(|id| self.ready(id, true));
        let _ = server::run_command("kill @e[type=arrow]");
        self.publish();
    }

    /// Glass around where a player stands, or air again.
    fn cage(&self, team: Team, there: bool) {
        let at = self.map.cage(team).block();
        let block = if there { Block::from(format!("{}_stained_glass", team.name())) } else { Block::from("air") };
        // The middle is air all the time.
        let shell = |[x, y, z]: &[i32; 3]| x.abs() == 2 || z.abs() == 2 || *y == -1 || *y == 3;
        let all = (-2..=2).flat_map(|x| (-1..=3).flat_map(move |y| (-2..=2).map(move |z| [x, y, z])));
        let done = self.map.space().set_blocks(all.filter(shell).map(|[x, y, z]| (at.offset(x, y, z), block.clone())).collect());
        if let Err(e) = done {
            error!("The cage of {}: {e}", team.name());
        }
    }

    /// As new, in the cage or at the spawn, with the hotbar as the player left it.
    fn ready(&mut self, id: PlayerId, caged: bool) {
        let (map, here) = (self.map.clone(), self.here.clone());
        let Some(f) = self.fighter(id) else { return };
        if let Ok(inventory) = f.player.inventory() {
            kit::learn(&mut f.layout, &inventory);
        }
        (f.hit, f.dying) = (None, false);
        let to = if caged { map.cage(f.team) } else { map.spawn(f.team) };
        let slots = kit::full(&here.config, f.team, &f.layout);
        let player = &f.player;
        let done = player.teleport(to).and_then(|()| player.restore()).and_then(|()| player.set_inventory(slots));
        if let Err(e) = done {
            warn!("{} is not ready: {e}", player.name);
        }
    }

    fn step(&mut self) {
        self.clock += 1;
        match self.phase {
            Phase::Gathering(since) if since >= GATHER => self.call_off(),
            Phase::Gathering(since) => self.phase = Phase::Gathering(since + 1),
            Phase::Caged(0) => self.open(),
            Phase::Caged(left) => {
                if left % SECOND == 0 {
                    let seconds = left / SECOND;
                    let color = if seconds > 3 { "yellow" } else { "red" };
                    let count = Text::new(seconds.to_string()).color(color).bold();
                    let (title, below) = match &self.headline {
                        Some(headline) => (headline.clone(), Text::new("Cages open in ").gray().append(count)),
                        None => (count, Text::new("Cages open soon").gray()),
                    };
                    for player in server::players() {
                        player.title_for(title.clone(), below.clone(), [0, 25, 5]);
                        player.sound_at("block.note_block.hat", 1.0, 1.0);
                    }
                }
                self.phase = Phase::Caged(left - 1);
            }
            Phase::Playing => {
                self.left = self.left.saturating_sub(1);
                let seconds = self.left / SECOND;
                if self.left % SECOND == 0 && matches!(seconds, 300 | 60 | 30 | 10 | 1..=5) {
                    let time = if seconds >= 60 { format!("{} min", seconds / 60) } else { format!("{seconds} s") };
                    server::broadcast(Text::new("The match ends in ").gray().append(Text::new(time).red()));
                }
                if self.left == 0 {
                    let (red, blue) = (self.score(Team::Red), self.score(Team::Blue));
                    self.end(if red == blue { None } else if red > blue { Some(Team::Red) } else { Some(Team::Blue) });
                }
            }
            Phase::Over(since) if since >= AFTER => self.send_home(),
            Phase::Over(since) => {
                self.phase = Phase::Over(since + 1);
                if since < 6 * SECOND && since % 3 == 0 {
                    self.fireworks();
                }
            }
        }
        if self.clock % SECOND == 0 {
            self.sidebars();
        }
        if self.clock % (10 * SECOND) == 0 && self.phase == Phase::Playing {
            // Nobody has to eat here.
            self.fighters.iter().for_each(|f| drop(f.player.set_food(20)));
            self.publish();
        }
    }

    fn open(&mut self) {
        self.phase = Phase::Playing;
        for team in Team::BOTH {
            self.cage(team, false);
        }
        for player in server::players() {
            player.title_for(Text::new("GO!").green().bold(), "", [0, 15, 5]);
            player.sound_at("block.note_block.pling", 1.0, 2.0);
        }
    }

    // ---- fighting

    fn was_hit(&mut self, player: &Player, by: &Player, cause: &str) {
        let clock = self.clock;
        if player.id == by.id || self.phase != Phase::Playing {
            return;
        }
        if let Some(f) = self.fighter(player.id) {
            f.hit = Some((by.id, clock));
        }
        if cause == "minecraft:arrow" {
            let health = player.info().map_or(0.0, |i| i.health);
            by.action_bar(self.name(player.id).append(Text::new(format!(" has {:.1}❤ left", health / 2.0)).gray()));
        }
    }

    fn in_void(&mut self, player: &Player) {
        match self.phase {
            Phase::Playing => self.dies(player.id, "was knocked into the void", "fell into the void"),
            _ => {
                // Nobody falls out of the world, whenever it is.
                let team = self.fighter(player.id).map(|f| f.team);
                let _ = player.teleport(team.map_or(self.map.balcony(), |t| self.place(t)));
            }
        }
    }

    /// `by` is said when it is somebody's doing, `alone` otherwise.
    fn dies(&mut self, id: PlayerId, by: &str, alone: &str) {
        let clock = self.clock;
        if self.phase != Phase::Playing {
            return;
        }
        let Some(f) = self.fighter(id).filter(|f| f.here) else { return };
        f.deaths += 1;
        let killer = f.hit.take().filter(|(_, when)| clock - when <= CREDIT).map(|h| h.0);
        let victim = self.name(id);
        match killer {
            Some(killer) => {
                server::broadcast(victim.append(Text::new(format!(" {by} by ")).gray()).append(self.name(killer)));
                let exp = self.here.config.exp.kill;
                let counts = !self.record.trial;
                if let Some(k) = self.fighter(killer) {
                    k.kills += 1;
                    k.player.sound_at("entity.experience_orb.pickup", 1.0, 1.0);
                    let gets = if counts { format!("  +{exp} EXP") } else { String::new() };
                    k.player.action_bar(Text::new("KILL").red().bold().append(Text::new(gets).aqua()));
                }
            }
            None => server::broadcast(victim.append(Text::new(format!(" {alone}")).gray())),
        }
        self.ready(id, false);
        if let Some(f) = self.fighter(id) {
            f.player.sound_at("entity.player.hurt", 1.0, 0.8);
        }
        self.publish();
        self.sidebars();
    }

    fn in_goal(&mut self, player: &Player, of: Team) {
        let playing = self.phase == Phase::Playing;
        let Some(f) = self.fighter(player.id).filter(|f| f.here) else { return };
        if !playing {
            // There is no way out of a goal on foot.
            let team = f.team;
            let _ = player.teleport(self.place(team));
            return;
        }
        if f.team == of {
            // Nobody scores against themselves.
            f.hit = None;
            return self.dies(player.id, "", "jumped into their own goal");
        }
        f.goals += 1;
        let (team, goals) = (f.team, f.goals);
        self.record.score[team as usize] += 1;
        let ordinal = match goals {
            1 => "1st".into(),
            2 => "2nd".into(),
            3 => "3rd".into(),
            n => format!("{n}th"),
        };
        let health = player.info().map_or(0.0, |i| i.health);
        server::broadcast("");
        let who = Text::new("  ").append(team.paint(&player.name).bold()).append(Text::new(format!(" ({:.1}❤)", health / 2.0)).gray());
        server::broadcast(who.append(Text::new(" scored! ").yellow()).append(Text::new(format!("({ordinal} goal)")).gold()));
        server::broadcast(Text::new("  ").append(self.result()));
        server::broadcast("");
        for p in server::players() {
            let own = self.fighters.iter().any(|f| f.player.id == p.id && f.team != team);
            p.sound_at(if own { "entity.wither.hurt" } else { "entity.player.levelup" }, 0.7, 1.0);
        }
        self.headline = Some(team.paint(format!("{} scored!", player.name)).bold());
        self.burst(of);
        if self.score(team) >= self.here.config.goals {
            self.end(Some(team));
        } else {
            self.round();
        }
        self.sidebars();
    }

    /// `3 - 1`
    fn result(&self) -> Text {
        let one = |t: Team| t.paint(self.score(t).to_string()).bold();
        Text::new("").append(one(Team::Red)).append(Text::new(" - ").gray()).append(one(Team::Blue))
    }

    /// Something comes out of a goal.
    fn burst(&self, of: Team) {
        let goal = self.map.side(of).goal;
        let middle = |a: i32, b: i32| f64::from(a + b + 1) / 2.0;
        let (x, y, z) = (middle(goal.from.x, goal.to.x), goal.to.y + 2, middle(goal.from.z, goal.to.z));
        let world = self.map.world;
        let _ = server::run_command(&format!("execute in atomicmc:{world} run particle firework {x} {y} {z} 1 1 1 0.2 120 force"));
    }

    // ---- the end

    fn end(&mut self, winner: Option<Team>) {
        if matches!(self.phase, Phase::Over(_)) {
            return;
        }
        (self.phase, self.winner) = (Phase::Over(0), winner);
        // Before anybody gets anything, so that nothing can make them get it twice.
        self.publish();
        for team in Team::BOTH {
            self.cage(team, false);
        }
        let outcome = |f: &Fighter| Outcome {
            player: f.player.clone(),
            end: match winner {
                None => End::Draw,
                Some(team) if team == f.team => End::Win,
                _ => End::Loss,
            },
            goals: f.goals,
            kills: f.kills,
            deaths: f.deaths,
            quit: !f.here,
        };
        let outcomes: Vec<Outcome> = self.fighters.iter().map(outcome).collect();
        // Nobody gets better by playing alone.
        let real = !self.record.trial && self.fighters.len() == PLAYERS;
        let gains = if real { profile::award(&self.here.config, &outcomes) } else { Ok(Vec::new()) };
        let gains = gains.unwrap_or_else(|e| {
            error!("The match {} was not written down: {e}", self.record.arena);
            Vec::new()
        });

        let line = Text::new("▬".repeat(32)).dark_gray();
        let head = match self.fighters.iter().find(|f| Some(f.team) == winner) {
            Some(f) => Text::new("  Winner: ").yellow().append(f.team.paint(&f.player.name).bold()),
            None => Text::new("  A draw").yellow(),
        };
        for p in server::players() {
            p.tell(line.clone());
            p.tell(Text::new("  THE BRIDGE SOLO  ").bold().append(self.result()));
            p.tell(head.clone());
            for f in &self.fighters {
                let numbers = format!(": {} goals, {} kills, {} deaths", f.goals, f.kills, f.deaths);
                p.tell(Text::new("  ").append(f.team.paint(&f.player.name)).append(Text::new(numbers).gray()));
            }
            if winner.is_none() && !self.fighters.iter().any(|f| f.player.id == p.id) {
                p.title("DRAW", self.result());
            }
        }
        for (i, f) in self.fighters.iter().enumerate().filter(|(_, f)| f.here) {
            let title = match outcomes[i].end {
                End::Win => Text::new("VICTORY!").gold().bold(),
                End::Draw => Text::new("DRAW").yellow().bold(),
                End::Loss => Text::new("DEFEAT").red().bold(),
            };
            f.player.title_for(title, self.result(), [5, 70, 20]);
            f.player.sound_at(if outcomes[i].end == End::Win { "ui.toast.challenge_complete" } else { "block.beacon.deactivate" }, 0.8, 1.0);
            if let Some(gain) = gains.get(i) {
                let level = gain.after;
                f.player.tell(Text::new(format!("  +{} EXP  ", gain.exp)).aqua().append(Text::new(format!("{}/{} ", level.have, level.need)).gray()).append(profile::bar(level)));
                if level.number > gain.before.number {
                    let from = profile::star(gain.before.number).append(Text::new(" → ").gray()).append(profile::star(level.number));
                    f.player.tell(Text::new("  LEVEL UP! ").green().bold().append(from));
                    f.player.sound("entity.player.levelup");
                }
                if gain.streak > 1 {
                    f.player.tell(Text::new(format!("  {} wins in a row", gain.streak)).gold());
                }
            }
        }
        for p in server::players() {
            p.tell(line.clone());
        }
        for f in &mut self.fighters {
            if !f.here {
                continue;
            }
            if let Ok(inventory) = f.player.inventory() {
                kit::learn(&mut f.layout, &inventory);
            }
            kit::save(f.player.id, &f.layout);
            let use_it = |t: Text| t.append(Text::new(" (use)").gray());
            let mut slots: Vec<Option<Item>> = vec![None; 9];
            slots[3] = Some(kit::marked(Item::new("emerald").name(use_it(Text::new("Play again").green().bold())), "again"));
            slots[5] = Some(kit::marked(Item::new("red_bed").name(use_it(Text::new("Back to the lobby").red().bold())), "home"));
            // Whoever scored last is still down in the goal.
            let _ = f.player.teleport(self.map.spawn(f.team));
            let _ = f.player.restore();
            let _ = f.player.set_inventory(slots);
            let _ = f.player.set_gamemode(GameMode::Adventure);
        }
        self.sidebars();
    }

    /// In front of whoever won.
    fn fireworks(&self) {
        for f in self.fighters.iter().filter(|f| f.here && Some(f.team) == self.winner) {
            let color = f.team.dye();
            let rocket = format!(
                "{{LifeTime:18,FireworksItem:{{id:\"minecraft:firework_rocket\",count:1,components:{{\"minecraft:fireworks\":{{flight_duration:1b,explosions:[{{shape:\"large_ball\",colors:[I;{color},16777215],has_trail:true}}]}}}}}}}}"
            );
            let _ = server::run_command(&format!("execute at {} rotated ~ 0 run summon firework_rocket ^ ^1 ^8 {rocket}", f.player.name));
        }
    }

    // ---- what everybody sees

    fn sidebars(&self) {
        let seconds = self.left / SECOND;
        let goals = self.here.config.goals as usize;
        let dots = |team: Team| {
            let have = (self.score(team) as usize).min(goals);
            let head = team.paint(format!("[{}] ", &team.title()[..1]));
            head.append(team.paint("●".repeat(have))).append(Text::new("●".repeat(goals - have)).dark_gray())
        };
        let value = |name: &str, value: String| Text::new(format!("{name}: ")).white().append(Text::new(value).green());
        for player in server::players() {
            let mut lines = vec![
                value("Time", format!("{}:{:02}", seconds / 60, seconds % 60)),
                Text::new(""),
                dots(Team::Red),
                dots(Team::Blue),
                Text::new(""),
            ];
            if let Some(f) = self.fighters.iter().find(|f| f.player.id == player.id) {
                lines.push(value("Goals", f.goals.to_string()));
                lines.push(value("Kills", f.kills.to_string()));
                lines.push(value("Deaths", f.deaths.to_string()));
                lines.push(Text::new(""));
            }
            lines.push(value("Map", self.map.name.clone()));
            lines.push(value("Mode", if self.record.trial { "Test".into() } else { "Solo".into() }));
            player.sidebar(Text::new("THE BRIDGE").yellow().bold(), lines);
        }
    }
}

async fn send_everybody_home(here: Rc<Here>, arena: String) {
    // Whoever finds no way back goes to the entry Service when the arena ends.
    let _ = network::transfer_all(&server::players(), &here.config.lobby).await;
    take_away(&here, &arena);
}

fn take_away(here: &Rc<Here>, arena: &str) {
    matchmaking::forget(arena);
    drop(instances::retire(&format!("{}/{arena}", here.config.arenas)));
}

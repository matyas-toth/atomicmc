//! Every teleport of this plugin: wait for the countdown, look for a safe place, go there, and remember for `/back`
//! where it began.

use crate::Config;
use crate::look::{Told, above_hotbar, said, wrong};
use atomic_sdk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Without countdown and cooldown.
const INSTANT: &str = "essentials.instant";
const DEATH: &str = "essentials.back.death";
const NOWHERE: &str = "There is no safe place to stand there";

/// A place in an Instance.
#[derive(Clone, Serialize, Deserialize)]
pub struct Place {
    instance: String,
    at: Position,
}

pub enum Goal {
    Place(Place),
    Player(Player),
}

#[derive(Clone)]
pub struct Travel(Rc<Inner>);

struct Inner {
    here: String,
    /// Installed for one Instance only, so that every place is here, whatever it is called now.
    alone: bool,
    countdown: u32,
    cooldown: u64,
    back: bool,
    /// Who is waiting for the countdown, with the number of it. Whoever gets hurt is taken out.
    waiting: RefCell<HashMap<PlayerId, u64>>,
    number: Cell<u64>,
    /// Who is put right after they came from another Instance. That is part of the same way, so `/back` skips it.
    mending: RefCell<HashSet<PlayerId>>,
}

fn back(player: PlayerId) -> String {
    format!("back/{player}")
}

fn cooldown(player: PlayerId) -> String {
    format!("cooldown/{player}")
}

/// Somebody is on the way to another Instance, where the place has to be checked.
fn arriving(player: PlayerId) -> String {
    format!("arriving/{player}")
}

fn is_here(player: &Player) -> bool {
    server::find_player(&player.name).is_some_and(|p| p.id == player.id)
}

impl Travel {
    pub fn setup(app: &mut App, config: &Config) -> Self {
        let travel = Self(Rc::new(Inner {
            here: app.instance().address(),
            alone: matches!(app.scope(), Scope::Instance),
            countdown: config.countdown,
            cooldown: config.cooldown.into(),
            back: config.back,
            waiting: RefCell::default(),
            number: Cell::new(0),
            mending: RefCell::default(),
        }));
        app.permission(INSTANT, "Teleport without countdown and cooldown", Access::Granted);

        app.after::<PlayerDamage>({
            let travel = travel.clone();
            move |e| {
                if e.amount > 0.0 {
                    travel.0.waiting.borrow_mut().remove(&e.player.id);
                }
            }
        });
        app.after::<PlayerLeave>({
            let travel = travel.clone();
            move |e| {
                travel.0.waiting.borrow_mut().remove(&e.player.id);
                travel.0.mending.borrow_mut().remove(&e.player.id);
            }
        });
        app.after::<PlayerJoin>({
            let travel = travel.clone();
            move |e| {
                if let Err(why) = travel.arrive(&e.player) {
                    warn!("{} may not stand safely: {why}", e.player.name);
                }
            }
        });
        if config.back {
            travel.offer_back(app);
        }
        travel
    }

    fn offer_back(&self, app: &mut App) {
        app.permission("essentials.back", "Go back to where you were before a teleport", Access::Everyone);
        app.permission(DEATH, "Go back to where you died", Access::Everyone);
        app.after::<PlayerTeleport>({
            let travel = self.clone();
            move |e| {
                if travel.0.mending.borrow_mut().remove(&e.player.id) {
                    return;
                }
                if matches!(e.cause, TeleportCause::Command | TeleportCause::Plugin | TeleportCause::Action) {
                    travel.remember(&e.player, e.from);
                }
            }
        });
        app.after::<PlayerDeath>({
            let travel = self.clone();
            move |e| {
                if let (true, Ok(info)) = (e.player.has(DEATH), e.player.info()) {
                    travel.remember(&e.player, info.position);
                }
            }
        });
        let travel = self.clone();
        app.command("back")
            .about("Go back to where you died or were before a teleport")
            .permission("essentials.back")
            .run_async(move |cx, ()| {
                let travel = travel.clone();
                async move { travel.go_back(&cx.player).await.told(&cx.player, "back") }
            });
    }

    async fn go_back(&self, player: &Player) -> Result<()> {
        self.ready(player)?;
        match storage::get::<Place>(&back(player.id))? {
            Some(place) => {
                self.go(player, Goal::Place(place), "back", said("back", "You are back where you were", "")).await
            }
            None => atomic_sdk::fail("There is nowhere to go back to"),
        }
    }

    /// `20 64 -8 in farms`, for a list.
    pub fn describe(&self, place: &Place) -> String {
        let (pos, at) = (place.at.block(), &place.at);
        let mut all = format!("{} {} {}", pos.x, pos.y, pos.z);
        match at.dimension {
            Dimension::Overworld if at.world.is_first() => {}
            Dimension::Overworld => all += &format!(" in {}", at.world),
            Dimension::TheNether => all += " in the Nether",
            Dimension::TheEnd => all += " in the End",
        }
        if at.dimension != Dimension::Overworld && !at.world.is_first() {
            all += &format!(" of {}", at.world);
        }
        if !self.0.alone && place.instance != self.0.here {
            all += &format!(", {}", place.instance);
        }
        all
    }

    pub fn here(&self, at: Position) -> Place {
        Place { instance: self.0.here.clone(), at }
    }

    /// Where the player stands.
    pub fn place_of(&self, player: &Player) -> Result<Place> {
        Ok(self.here(player.info()?.position))
    }

    fn remember(&self, player: &Player, at: Position) {
        if self.0.back
            && let Err(why) = storage::set(&back(player.id), &self.here(at))
        {
            warn!("{} cannot go back: {why}", player.name);
        }
    }

    /// Fails while somebody has to wait for the next teleport.
    pub fn ready(&self, player: &Player) -> Result<()> {
        let until = memory::get::<u64>(&cooldown(player.id))?.unwrap_or(0);
        let now = server::now_ms();
        if until > now && !player.has(INSTANT) {
            return atomic_sdk::fail(format!("Wait {} more seconds", (until - now).div_ceil(1000)));
        }
        Ok(())
    }

    /// Counts down and goes. They hear `done` once they are there.
    pub async fn go(&self, player: &Player, goal: Goal, command: &str, done: Text) -> Result<()> {
        self.count_down(player).await?;
        let from = player.info()?.position;
        match goal {
            Goal::Place(place) if self.0.alone || place.instance == self.0.here => step(player, place.at)?,
            Goal::Place(place) => {
                self.leave(player, command, &done, player.transfer_to(&place.instance, place.at)).await?
            }
            Goal::Player(other) if is_here(&other) => step(player, other.info()?.position)?,
            Goal::Player(other) => self.leave(player, command, &done, player.teleport_to(&other)).await?,
        }
        self.remember(player, from);
        if self.0.cooldown > 0 {
            memory::set(&cooldown(player.id), &(server::now_ms() + self.0.cooldown * 1000))?;
        }
        // In another Instance, the copy there says so.
        if is_here(player) {
            player.tell(done);
        }
        Ok(())
    }

    async fn leave<W, T>(&self, player: &Player, command: &str, done: &Text, way: W) -> Result<()>
    where
        W: Future<Output = std::result::Result<T, TransferError>>,
    {
        memory::set(&arriving(player.id), &(command, done))?;
        if let Err(why) = way.await {
            memory::remove(&arriving(player.id))?;
            return atomic_sdk::fail(why.to_string());
        }
        Ok(())
    }

    async fn count_down(&self, player: &Player) -> Result<()> {
        let begun = player.info()?;
        if begun.health <= 0.0 {
            return atomic_sdk::fail("You are dead");
        }
        // A new teleport takes the place of the one before it.
        let number = self.0.number.get() + 1;
        self.0.number.set(number);
        if self.0.countdown == 0 || player.has(INSTANT) {
            self.0.waiting.borrow_mut().remove(&player.id);
            return Ok(());
        }
        self.0.waiting.borrow_mut().insert(player.id, number);
        for left in (1..=self.0.countdown).rev() {
            player.action_bar(above_hotbar("Teleport in ", &left.to_string(), ", do not move"));
            for _ in 0..4 {
                wait(5).await;
                match self.0.waiting.borrow().get(&player.id) {
                    Some(now) if *now == number => {}
                    Some(_) => return atomic_sdk::fail("You are going somewhere else instead"),
                    None => return atomic_sdk::fail("The teleport was cancelled because you got hurt"),
                }
                let now = player.info()?.position;
                if now.space() != begun.position.space() || now.distance(&begun.position) > 0.5 {
                    self.0.waiting.borrow_mut().remove(&player.id);
                    return atomic_sdk::fail("The teleport was cancelled because you moved");
                }
            }
        }
        self.0.waiting.borrow_mut().remove(&player.id);
        player.action_bar("");
        Ok(())
    }

    /// Only this copy can look at the blocks here, so whoever comes from another Instance is put right afterwards.
    fn arrive(&self, player: &Player) -> Result<()> {
        let Some((command, done)) = memory::get::<(String, Text)>(&arriving(player.id))? else { return Ok(()) };
        memory::remove(&arriving(player.id))?;
        let at = player.info()?.position;
        match server::landing(at)? {
            Some(better) => {
                if better.distance(&at) > 0.01 {
                    self.mend(player, better)?;
                }
                player.tell(done);
                Ok(())
            }
            None => {
                player.tell(wrong(&command, NOWHERE));
                self.mend(player, server::spawn_place()?)
            }
        }
    }

    fn mend(&self, player: &Player, to: Position) -> Result<()> {
        self.0.mending.borrow_mut().insert(player.id);
        let done = player.teleport(to);
        if done.is_err() {
            self.0.mending.borrow_mut().remove(&player.id);
        }
        done
    }
}

/// Teleport within this Instance, to where somebody can stand.
fn step(player: &Player, to: Position) -> Result<()> {
    match server::landing(to)? {
        Some(at) => player.teleport(at),
        None => atomic_sdk::fail(NOWHERE),
    }
}

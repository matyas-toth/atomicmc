//! Where those go who might be bots. First they fall onto a platform, which the game does by itself and nobody has to do
//! anything for. Then they find an item among others.
//!
//! The fall is for bots that only know how to log in. The client works out for itself how it falls and what it lands on,
//! and the platforms are of different heights. The items are for bots that are a whole client without a screen: what an
//! item is and what it looks like are two things here, and only the looks count.

use crate::config::Config;
use crate::door::PROTOCOL;
use crate::notes;
use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// What lies on the platforms, and how high it is.
const FLOORS: [(&str, f64); 6] =
    [("smooth_stone", 1.0), ("smooth_stone_slab", 0.5), ("white_carpet", 0.0625), ("soul_sand", 0.875), ("enchanting_table", 0.75), ("daylight_detector", 0.375)];
const FLOOR_Y: i32 = 100;
/// Blocks between the middles of two platforms, and from the middle of one to its edge.
const APART: i32 = 64;
const WIDE: i32 = 6;
/// How far off a height may be: what the game rounds away.
const ROUNDED: f64 = 0.005;
/// Heights that have to be seen on the way down. With a bad connection several arrive at once, and only the last counts.
const SEEN: u32 = 4;
/// Ticks a fall may be ahead of the time.
const AHEAD: u64 = 20;
/// Nobody finds an item in fewer ticks.
const TOO_FAST: u64 = 6;

/// Easy to tell apart, also for those who do not see colors well.
const LOOKS: [&str; 24] = [
    "diamond_sword", "apple", "bucket", "compass", "bone", "egg", "feather", "book", "bow", "carrot", "cookie", "fishing_rod", "arrow", "bread", "shears", "saddle",
    "iron_helmet", "oak_boat", "cake", "string", "ladder", "iron_pickaxe", "glass_bottle", "melon_slice",
];
/// The sample is in the middle of the first row, and the others begin in the third.
const SAMPLE: u16 = 4;
const FIRST: u16 = 18;
const CHOICES: usize = 18;

enum Stage {
    /// From this height onto that, `steps` of the fall so far, `seen` of them, since this tick.
    Falls { from: f64, onto: f64, steps: usize, seen: u32, since: u64 },
    /// The menu was opened in this tick. Without one, the next tick opens it.
    Looks { opened: Option<u64> },
    /// Or nothing has begun yet.
    Passed,
}

struct Guest {
    stage: Stage,
    found: u32,
    mistakes: u32,
    left: u32,
    /// Counts the menus, as an old one may still be on its way out.
    menu: u32,
}

struct Here {
    config: Rc<Config>,
    /// How far somebody is below where they began to fall, tick by tick.
    fall: Vec<f64>,
    guests: RefCell<BTreeMap<PlayerId, Guest>>,
    tick: std::cell::Cell<u64>,
    built: std::cell::Cell<bool>,
}

pub fn setup(app: &mut App, config: &Rc<Config>) {
    app.only_commands();
    let here = Rc::new(Here {
        config: config.clone(),
        fall: fall(),
        guests: RefCell::default(),
        tick: Default::default(),
        built: Default::default(),
    });
    app.before::<PlayerDamage>(|e| e.deny_silently());
    app.before::<Chat>(|e| e.deny("Pass the check first"));
    let h = here.clone();
    app.after::<PlayerJoin>(move |e| h.receive(&e.player));
    let h = here.clone();
    app.after::<PlayerLeave>(move |e| {
        h.guests.borrow_mut().remove(&e.player.id);
        if e.to.is_none() {
            notes::left(e.player.id);
        }
    });
    let h = here.clone();
    app.every(1, move || h.step());
    app.every(20, move || here.second());
}

/// `LivingEntity.travel` for somebody who was just put into the air.
fn fall() -> Vec<f64> {
    let (mut down, mut speed) = (0.0, 0.0);
    let mut all = Vec::new();
    while down < 30.0 {
        all.push(down);
        down += speed;
        speed = (speed + 0.08) * f64::from(0.98_f32);
    }
    // The first two are the same: nothing moves in the first tick.
    all.dedup();
    all
}

/// A number below `n` that nobody can guess.
fn random(n: usize) -> usize {
    let bytes = server::random(4).unwrap_or_default();
    bytes.iter().fold(0usize, |all, b| all << 8 | usize::from(*b)) % n
}

impl Here {
    fn with<R>(&self, player: &Player, look: impl FnOnce(&mut Guest) -> R) -> Option<R> {
        self.guests.borrow_mut().get_mut(&player.id).map(look)
    }

    fn build(&self) -> Result<()> {
        if self.built.replace(true) {
            return Ok(());
        }
        for (i, (block, _)) in FLOORS.iter().enumerate() {
            let x = i as i32 * APART;
            let layer = |y| Area::new(BlockPos::new(x - WIDE, y, -WIDE), BlockPos::new(x + WIDE, y, WIDE));
            Dimension::Overworld.fill(layer(FLOOR_Y - 1), "stone")?;
            Dimension::Overworld.fill(layer(FLOOR_Y), *block)?;
        }
        Ok(())
    }

    fn receive(&self, player: &Player) {
        let guest = Guest { stage: Stage::Passed, found: 0, mistakes: 0, left: self.config.seconds, menu: 0 };
        self.guests.borrow_mut().insert(player.id, guest);
        let _ = player.set_gamemode(GameMode::Adventure);
        player.title_for(Text::new("ONE MOMENT").yellow().bold(), "We make sure that you are no bot", [0, 60, 10]);
        // Players of Bedrock fall a little differently. Only a proxy gives names with a dot.
        let result = if player.name.contains('.') { self.look(player) } else { self.fall_down(player) };
        if let Err(e) = result {
            trouble(player, &e);
        }
    }

    fn fall_down(&self, player: &Player) -> Result<()> {
        self.build()?;
        let which = random(FLOORS.len());
        let onto = f64::from(FLOOR_Y) + FLOORS[which].1;
        let from = f64::from(FLOOR_Y) + 11.0 + random(5000) as f64 / 1000.0;
        player.teleport(Position::new(Dimension::Overworld, f64::from(which as i32 * APART) + 0.5, from, 0.5))?;
        self.with(player, |g| g.stage = Stage::Falls { from, onto, steps: 0, seen: 0, since: self.tick.get() });
        Ok(())
    }

    fn look(&self, player: &Player) -> Result<()> {
        self.with(player, |g| g.stage = Stage::Looks { opened: None });
        Ok(())
    }

    fn step(self: &Rc<Self>) {
        let now = self.tick.get() + 1;
        self.tick.set(now);
        for player in server::players() {
            let what = self.with(&player, |g| match &mut g.stage {
                Stage::Falls { from, onto, steps, seen, since } => {
                    let Ok(info) = player.info() else { return Next::Wait };
                    follow(&self.fall, *from, *onto, steps, seen, now - *since, info.position.y)
                }
                Stage::Looks { opened: opened @ None } => {
                    *opened = Some(now);
                    g.menu += 1;
                    Next::Show(g.menu)
                }
                Stage::Looks { .. } | Stage::Passed => Next::Wait,
            });
            let result = match what.unwrap_or(Next::Wait) {
                Next::Wait => Ok(()),
                Next::Landed if notes::here(player.id).is_none_or(|h| h.items) => self.look(&player),
                Next::Landed => {
                    self.pass(&player);
                    Ok(())
                }
                // The connection was too bad to see anything. That is nobody's mistake.
                Next::Again => self.fall_down(&player),
                Next::Wrong => match self.mistake(&player, "does not fall as the game does") {
                    true => self.fall_down(&player),
                    false => Ok(()),
                },
                Next::Show(menu) => self.show(&player, menu),
            };
            if let Err(e) = result {
                trouble(&player, &e);
            }
        }
    }

    fn second(&self) {
        for player in server::players() {
            // Those who were here before the plugin was loaded anew.
            if self.with(&player, |_| ()).is_none() {
                self.receive(&player);
            }
            let over = self.with(&player, |g| {
                g.left = g.left.saturating_sub(1);
                g.left == 0 && !matches!(g.stage, Stage::Passed)
            });
            if over == Some(true) {
                self.fail(&player, "took too long", "You took too long. Join again to try once more");
            }
        }
    }

    /// Whether they may go on.
    fn mistake(&self, player: &Player, what: &str) -> bool {
        let over = self.with(player, |g| {
            g.mistakes += 1;
            g.mistakes >= self.config.mistakes
        });
        if over == Some(true) {
            self.fail(player, what, "You did not pass the check");
        }
        over == Some(false)
    }

    fn fail(&self, player: &Player, what: &str, why: &str) {
        info!("{} did not pass: {what}", player.name);
        if let Some(here) = notes::here(player.id) {
            let until = server::now_ms() + self.config.block_seconds * 1000;
            let _ = memory::set(&format!("blocked/{}", here.address), &until);
        }
        let _ = player.kick(Text::new(why).red());
    }

    fn show(self: &Rc<Self>, player: &Player, menu: u32) -> Result<()> {
        // The first is the right one, the next are the wrong ones, and the rest is not there to be seen.
        let mut looks = LOOKS;
        for i in (1..looks.len()).rev() {
            looks.swap(i, random(i + 1));
        }
        // Clients of other versions may not know that an item can look like another one.
        let disguise = notes::here(player.id).is_none_or(|h| h.protocol == PROTOCOL);
        // The sample is in truth what one of the wrong ones is, so whoever compares what items are finds that one.
        let trap = 1 + random(CHOICES - 1);
        let item = |look: usize, is: usize| {
            let item = match disguise {
                true => Item::new(looks[is]).component("minecraft:item_model", format!("\"minecraft:{}\"", looks[look])),
                false => Item::new(looks[look]),
            };
            item.component("minecraft:tooltip_display", "{hide_tooltip:true}")
        };
        let turn = random(CHOICES);
        let mut screen = Menu::new(Text::new(&self.config.title)).rows(4).item(SAMPLE, item(0, trap));
        for place in 0..CHOICES {
            let look = (place + turn) % CHOICES;
            let is = if look == trap { trap } else { CHOICES + random(LOOKS.len() - CHOICES) };
            let here = self.clone();
            screen = screen.button(FIRST + place as u16, item(look, is), move |click| here.click(&click.player, menu, look == 0));
        }
        let here = self.clone();
        let who = player.clone();
        // Somebody pressed Escape.
        screen = screen.on_close(move |_| {
            here.with(&who, |g| {
                if let (Stage::Looks { opened }, true) = (&mut g.stage, g.menu == menu) {
                    *opened = None;
                }
            });
        });
        screen.show(player)?;
        Ok(())
    }

    fn click(self: &Rc<Self>, player: &Player, menu: u32, right: bool) {
        let now = self.tick.get();
        // A second click on the same menu means nothing.
        let opened = self.with(player, |g| match &mut g.stage {
            Stage::Looks { opened } if g.menu == menu => opened.take(),
            _ => None,
        });
        let Some(opened) = opened.flatten() else { return };
        if !right || now < opened + TOO_FAST {
            if self.mistake(player, if right { "clicks faster than anybody can" } else { "clicked the wrong item" }) {
                player.sound_at("block.note_block.bass", 1.0, 0.7);
            }
            return;
        }
        let done = self.with(player, |g| {
            g.found += 1;
            g.found >= self.config.rounds
        });
        if done == Some(true) {
            self.pass(player);
        }
    }

    fn pass(self: &Rc<Self>, player: &Player) {
        self.with(player, |g| g.stage = Stage::Passed);
        // Falling alone does not make anybody known. A bot that can do it would only have to come before the attack.
        if let Some(here) = notes::here(player.id).filter(|h| h.items) {
            if let Err(e) = notes::trust(player, &here.network) {
                error!("{} cannot be remembered: {e}", player.name);
            }
        }
        info!("{} passed the check", player.name);
        player.sound_at("entity.player.levelup", 0.6, 1.6);
        player.title_for(Text::new("THANK YOU").green().bold(), "", [0, 20, 10]);
        let (player, destination) = (player.clone(), self.config.destination.clone());
        spawn(async move {
            while let Err(why) = player.transfer(&destination).await {
                if player.info().is_err() {
                    return;
                }
                if why != TransferError::Busy {
                    warn!("{} cannot go to {destination}: {why}", player.name);
                    player.title_for(Text::new("ONE MOMENT").yellow().bold(), Text::new(why.to_string()), [0, 70, 0]);
                }
                wait(60).await;
            }
        });
    }
}

enum Next {
    Wait,
    Landed,
    Again,
    Wrong,
    Show(u32),
}

/// Compare a height with the fall. `steps` and `seen` go on with it.
fn follow(fall: &[f64], from: f64, onto: f64, steps: &mut usize, seen: &mut u32, time: u64, y: f64) -> Next {
    if (y - onto).abs() < ROUNDED {
        return if *seen >= SEEN { Next::Landed } else { Next::Again };
    }
    let down = from - y;
    if y < onto {
        return Next::Wrong;
    }
    let Some(more) = fall[*steps..].iter().position(|d| (d - down).abs() < ROUNDED) else { return Next::Wrong };
    if more > 0 {
        *steps += more;
        *seen += 1;
    }
    if *steps as u64 > time + AHEAD { Next::Wrong } else { Next::Wait }
}

/// Whoever left in the meantime is no trouble.
fn trouble(player: &Player, e: &Error) {
    if player.info().is_ok() {
        error!("{} cannot be checked: {e}", player.name);
    }
}

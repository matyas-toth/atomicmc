//! What the plugin knows about each player, and how edits begin.

use crate::select::Selection;
use crate::tools::Tool;
use crate::words::{Args, direction};
use atomic_sdk::edit::{Action, Edited, Region, Session};
use atomic_sdk::prelude::*;
use atomic_sdk::{PlayerInfo, fail};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

pub const UNLIMITED: &str = "worldedit.limit.unrestricted";

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The item that selects.
    pub wand: String,
    /// The item that travels, and how far it does. With 0 it is an ordinary item.
    pub navigation_wand: String,
    pub navigation_range: f64,
    /// Whether `/up` and `/ceil` put glass below the feet instead of letting those fly who can.
    pub navigation_glass: bool,
    /// How many blocks one edit may change, and how far brushes and other commands with a radius reach. Those with the
    /// permission `worldedit.limit.unrestricted` do not mind.
    pub limit: u64,
    pub max_radius: f64,
    pub max_brush_radius: f64,
    /// How far tools reach.
    pub range: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wand: "wooden_axe".into(),
            navigation_wand: "compass".into(),
            navigation_range: 50.0,
            navigation_glass: true,
            limit: 50_000_000,
            max_radius: 500.0,
            max_brush_radius: 50.0,
            range: 300.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pickaxe {
    Single,
    Area(i32),
    Recursive(f64),
}

/// A player's own settings.
#[derive(Default)]
pub struct User {
    pub selection: Selection,
    pub mask: Option<String>,
    pub fence: Option<String>,
    pub limit: Option<u64>,
    pub no_history: bool,
    /// Whether the wand does nothing.
    pub no_wand: bool,
    /// Whether the item that travels does nothing, unless it is bound again.
    pub no_navigation: bool,
    /// Whether commands around the player go around the first position instead.
    pub at_first: bool,
    pub pickaxe: Option<Pickaxe>,
    /// By item.
    pub tools: BTreeMap<String, Tool>,
    /// Where a brush was clicked that needs several points.
    pub points: Vec<BlockPos>,
    /// When a block was clicked, because the client then also uses the item.
    pub clicked: u64,
}

pub struct We {
    pub config: Config,
    users: RefCell<HashMap<PlayerId, User>>,
}

impl We {
    pub fn new(config: Config) -> Self {
        Self { config, users: RefCell::default() }
    }

    pub fn with<T>(&self, id: PlayerId, f: impl FnOnce(&mut User) -> T) -> T {
        f(self.users.borrow_mut().entry(id).or_default())
    }

    /// Whether a player ever used it, for events that happen all the time.
    pub fn knows(&self, id: PlayerId) -> bool {
        self.users.borrow().contains_key(&id)
    }
}

/// A command or click of a player.
#[derive(Clone)]
pub struct Cx {
    pub we: Rc<We>,
    pub player: Player,
    pub args: Args,
}

pub fn plural(n: u64, what: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    format!("{out} {what}{}", if n == 1 { "" } else { "s" })
}

pub fn time(done: &Edited) -> String {
    if done.millis < 1000.0 {
        format!("{:.0} ms", done.millis.max(1.0))
    } else {
        format!("{:.1} s", done.millis / 1000.0)
    }
}

/// Masks that all have to fit.
pub fn both(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}

/// Fill in what only the plugin knows: `hand` and `pos1` in a pattern.
pub fn fill_in(we: &We, player: &Player, pattern: &str) -> Result<String> {
    if !["hand", "pos1"].iter().any(|w| pattern.contains(w)) {
        return Ok(pattern.into());
    }
    let ends = |c: char| matches!(c, ',' | '%' | '[' | ']' | '(' | ')');
    let mut out = String::new();
    for part in pattern.split_inclusive(ends) {
        let word = part.trim_end_matches(ends);
        match word.trim_start_matches('#') {
            "hand" => {
                let item = player.held_item()?.map_or("minecraft:air".into(), |i| i.id);
                out += match item.as_str() {
                    "minecraft:water_bucket" => "water",
                    "minecraft:lava_bucket" => "lava",
                    "minecraft:powder_snow_bucket" => "powder_snow",
                    "minecraft:flint_and_steel" => "fire",
                    "minecraft:redstone" => "redstone_wire",
                    "minecraft:string" => "tripwire",
                    other => other,
                };
            }
            "pos1" => {
                let (space, at) = we.with(player.id, |u| (u.selection.space, u.selection.points.first().copied()));
                let Some(at) = at else { return fail("Set the first position first") };
                out += &space.block(at)?.0;
            }
            _ => out += word,
        }
        out += &part[word.len()..];
    }
    Ok(out)
}

impl Cx {
    pub fn tell(&self, text: impl Into<String>) {
        self.player.tell(Text::new(text).light_purple());
    }

    pub fn error(&self, text: impl Into<String>) {
        self.player.tell(Text::new(text).red());
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut User) -> T) -> T {
        self.we.with(self.player.id, f)
    }

    pub fn info(&self) -> Result<PlayerInfo> {
        self.player.info()
    }

    pub fn session(&self) -> Session {
        Session::of(&self.player)
    }

    pub fn space(&self) -> Result<Space> {
        Ok(self.info()?.position.space())
    }

    /// The block the player stands in, or the first position with `/toggleplace`.
    pub fn here(&self) -> Result<BlockPos> {
        let (at_first, first) = self.with(|u| (u.at_first, u.selection.points.first().copied()));
        match (at_first, first) {
            (true, Some(p)) => Ok(p),
            (true, None) => fail("Set the first position, or take /toggleplace back"),
            _ => Ok(self.info()?.position.block()),
        }
    }

    pub fn pattern(&self, i: usize) -> Result<String> {
        fill_in(&self.we, &self.player, self.args.need(i, "pattern")?)
    }

    pub fn pattern_or(&self, i: usize, default: &str) -> Result<String> {
        self.args.get(i).map_or(Ok(default.into()), |p| fill_in(&self.we, &self.player, p))
    }

    pub fn direction(&self, i: usize, diagonal: bool) -> Result<[i32; 3]> {
        let at = self.info()?.position;
        direction(self.args.get(i).unwrap_or("me"), at.yaw, at.pitch, diagonal)
    }

    /// A radius the player may use.
    pub fn radius(&self, i: usize, default: f64) -> Result<f64> {
        let r: f64 = self.args.number(i, default)?;
        self.check_radius(r, self.we.config.max_radius)
    }

    pub fn check_radius(&self, r: f64, most: f64) -> Result<f64> {
        if !r.is_finite() || r < 0.0 {
            return fail("That is no radius");
        }
        if r > most && !self.player.has(UNLIMITED) {
            return fail(format!("The largest radius is {most}"));
        }
        Ok(r)
    }

    /// The selection, if it is in the World the player is in.
    pub fn selection(&self) -> Result<Selection> {
        let s = self.with(|u| u.selection.clone());
        if !s.complete() {
            return fail("Make a selection first, with //wand or //pos1 and //pos2");
        }
        if s.space != self.space()? {
            return fail("Your selection is in another World");
        }
        Ok(s)
    }

    pub fn region(&self) -> Result<Region> {
        self.selection()?.region()
    }

    /// How many blocks an edit of this player may change.
    fn limit(&self) -> Option<u64> {
        let own = self.with(|u| u.limit);
        if self.player.has(UNLIMITED) { own } else { Some(own.unwrap_or(u64::MAX).min(self.we.config.limit)) }
    }

    /// Run an edit and say what came of it. `then` gets the result.
    pub fn edit_then(
        &self,
        region: Option<Region>,
        action: Action,
        mask: Option<String>,
        then: impl FnOnce(&Cx, Edited) + 'static,
    ) -> Result<()> {
        let (own, fence, forget) = self.with(|u| (u.mask.clone(), u.fence.clone(), u.no_history));
        let mask = both(both(fence, own), both(self.args.value('m'), mask));
        let mut task = self.session().edit(self.space()?, action);
        task.0.region = region;
        task.0.mask = mask;
        task.0.limit = self.limit();
        task.0.history = !forget;
        let (cx, task) = (self.clone(), task.start());
        spawn(async move {
            match task.await {
                Ok(done) => then(&cx, done),
                Err(e) => cx.error(e.message),
            }
        });
        Ok(())
    }

    pub fn edit(&self, region: impl Into<Option<Region>>, action: Action) -> Result<()> {
        self.edit_then(region.into(), action, None, |cx, done| {
            cx.tell(format!("{} changed in {}", plural(done.changed, "block"), time(&done)));
        })
    }

    /// Without a word about it unless it fails, for brushes.
    pub fn paint(&self, region: impl Into<Option<Region>>, action: Action, mask: Option<String>) -> Result<()> {
        self.edit_then(region.into(), action, mask, |_, _| {})
    }

    /// Change the selection and tell how large it is.
    pub fn select(&self, change: impl FnOnce(&mut Selection) -> Result<()>) -> Result<()> {
        let mut s = self.selection()?;
        change(&mut s)?;
        let (a, b) = s.corners();
        self.with(|u| u.selection = s);
        let n = (0..3).map(|i| ([b.x - a.x, b.y - a.y, b.z - a.z][i] + 1) as u64);
        let size: Vec<u64> = n.collect();
        self.tell(format!("The selection is {} x {} x {} now", size[0], size[1], size[2]));
        Ok(())
    }
}

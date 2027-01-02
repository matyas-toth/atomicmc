use crate::rt::{ask, handlers, tell};
use crate::{Click, Player, Position, Result, Text};
use atomic_plugin_api::{FigureType, Hologram, Request, Rig};
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

/// Shows an [`Npc`](crate::Npc) or a [`Hologram`]. Since 1.4.
///
/// ```
/// # use atomic_sdk::prelude::*;
/// # fn f(at: Position) -> Result<()> {
/// Npc::new("villager").line("&6&lShop").line("&7Click me").show(at)?.on_click(|c| c.player.tell("Welcome"));
/// Hologram::new().line("<rainbow>Hello</rainbow>, {NAME}!").show(at)?;
/// # Ok(())
/// # }
/// ```
pub trait FigureExt: FigureType {
    /// Put it somewhere for everybody. It is there until it is removed, or until the plugin stops: when the Instance
    /// falls asleep or the plugins are loaded anew. So do this in the setup for what is always there. The same one can
    /// be shown in several places.
    fn show(&self, at: Position) -> Result<Shown<Self>> {
        let id = ask(&Request::ShowFigure { figure: self.clone().into_figure(), at, only: None })?;
        Ok(Shown { id, kind: PhantomData })
    }

    /// Put it somewhere for one player. [`Shown::show_to`] lets others see it, too. When the last of them leaves the
    /// Instance, it is gone.
    fn show_to(&self, player: &Player, at: Position) -> Result<Shown<Self>> {
        let id = ask(&Request::ShowFigure { figure: self.clone().into_figure(), at, only: Some(player.id) })?;
        Ok(Shown { id, kind: PhantomData })
    }
}

impl<T: FigureType> FigureExt for T {}

/// An NPC or a hologram this plugin shows. Keep it to change it later. Nothing but [`change`](Self::change) and the
/// moves tells when it is gone. Since 1.4.
pub struct Shown<T> {
    id: u64,
    kind: PhantomData<fn() -> T>,
}

impl<T> Clone for Shown<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Shown<T> {}

impl<T> PartialEq for Shown<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> Eq for Shown<T> {}

impl<T> fmt::Debug for Shown<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Shown({})", self.id)
    }
}

impl<T: FigureType> Shown<T> {
    /// Put another one in its place. Players see no flicker when only its lines are different. Who may see it, what a
    /// click does and the values that were set stay.
    pub fn change(&self, to: &T) -> Result<()> {
        ask(&Request::ChangeFigure { id: self.id, figure: to.clone().into_figure() })
    }

    /// Move it, also to another dimension or World. Do it in every tick, and it walks or flies.
    pub fn move_to(&self, to: Position) -> Result<()> {
        ask(&Request::MoveFigure { id: self.id, to, ticks: 0 })
    }

    pub fn remove(&self) {
        tell(&Request::RemoveFigure { id: self.id, after: 0 });
        handlers(|h| h.figures.remove(&self.id));
    }

    /// Remove it after some ticks, without waiting for that.
    pub fn remove_after(&self, ticks: u32) {
        tell(&Request::RemoveFigure { id: self.id, after: ticks.max(1) });
    }

    /// Let a player see it. Does not count any more once they left the Instance.
    pub fn show_to(&self, player: &Player) {
        tell(&Request::LetSeeFigure { id: self.id, player: player.id, sees: true });
    }

    /// Hide it from a player until they leave the Instance.
    pub fn hide_from(&self, player: &Player) {
        tell(&Request::LetSeeFigure { id: self.id, player: player.id, sees: false });
    }

    /// Say what stands for a place such as `{coins}` in its lines, for everybody. Only what is
    /// different is sent, and only to those who see it. A figure can have 64 names; one more is a warning in the log.
    pub fn set(&self, name: &str, value: impl Into<Text>) {
        let values = BTreeMap::from([(name.to_string(), value.into())]);
        tell(&Request::SetFigureValues { id: self.id, player: None, values });
    }

    /// The same for one player, until they leave the Instance. The others go on seeing what is there for everybody.
    pub fn set_for(&self, player: &Player, name: &str, value: impl Into<Text>) {
        let values = BTreeMap::from([(name.to_string(), value.into())]);
        tell(&Request::SetFigureValues { id: self.id, player: Some(player.id), values });
    }

    /// Do something when a player clicks it, in place of what it did before.
    pub fn on_click(self, clicked: impl Fn(&FigureClick<T>) + 'static) -> Self {
        let run = move |player, click, page| clicked(&FigureClick { shown: self, player, click, page });
        handlers(|h| h.figures.insert(self.id, Rc::new(run)));
        tell(&Request::WatchFigure { id: self.id });
        self
    }
}

impl Shown<Hologram> {
    /// Let it glide to another place within so many ticks, up to 59. The clients do that by themselves, so it costs no
    /// more than one move. Mobs in it jump.
    pub fn glide_to(&self, to: Position, ticks: u8) -> Result<()> {
        ask(&Request::MoveFigure { id: self.id, to, ticks: ticks.max(1) })
    }

    /// Turn it to a page for one player. The first one is 1.
    pub fn turn_page(&self, player: &Player, page: u32) {
        tell(&Request::TurnFigurePage { id: self.id, player: player.id, page });
    }
}

impl Shown<Rig> {
    /// Let it glide to another place within so many ticks, up to 59, and turn on the way. Since 1.12.
    pub fn glide_to(&self, to: Position, ticks: u8) -> Result<()> {
        ask(&Request::MoveFigure { id: self.id, to, ticks: ticks.max(1) })
    }

    /// Go through one of its motions. One that does not repeat is followed by the usual one. Since 1.12.
    pub fn play(&self, motion: &str) {
        tell(&Request::PlayMotion { id: self.id, motion: Some(motion.into()) });
    }

    /// Back to the usual motion. Since 1.12.
    pub fn rest(&self) {
        tell(&Request::PlayMotion { id: self.id, motion: None });
    }
}

/// Somebody clicked something this plugin shows. Since 1.4.
#[derive(Clone, Debug)]
pub struct FigureClick<T> {
    pub shown: Shown<T>,
    pub player: Player,
    pub click: Click,
    /// Of a hologram, from 1.
    pub page: u32,
}

macro_rules! saved {
    ($(#[$doc:meta])* $module:ident: $type:ident) => {
        $(#[$doc])*
        pub mod $module {
            use crate::rt::ask;
            use crate::{$type, Position, Result, SavedFigure, World};
            use atomic_plugin_api::{Error, ErrorCode, FigureType, Request};

            /// All of a World by name, also those of people and other plugins.
            pub fn list(world: World) -> Result<Vec<SavedFigure>> {
                ask(&Request::SavedFigures { kind: $type::KIND, world })
            }

            /// One of them, to look at or to change and [`save`] again.
            pub fn get(world: World, name: &str) -> Result<$type> {
                let figure = ask(&Request::SavedFigure { kind: $type::KIND, world, name: name.into() })?;
                $type::of(figure).ok_or_else(|| Error::new(ErrorCode::Failed, "The server sent something else"))
            }

            /// Put one into the World of a position, or in the place of one this plugin saved before under this name.
            /// It is there without the plugin, too, and people can change it with commands. This writes a file, so
            /// [`show`](crate::FigureExt::show) is better for what changes often.
            pub fn save(name: &str, $module: &$type, at: Position) -> Result<()> {
                ask(&Request::SaveFigure { name: name.into(), figure: $module.clone().into_figure(), at })
            }

            /// Take one away that this plugin saved.
            pub fn delete(world: World, name: &str) -> Result<()> {
                ask(&Request::DeleteFigure { kind: $type::KIND, world, name: name.into() })
            }
        }
    };
}

saved! {
    /// The NPCs that are in the files of the Worlds, like those of `/npc`. Since 1.4.
    ///
    /// A plugin can look at all of them. It can change those it saved, and those that somebody gave it with
    /// `/npc set plugin <plugin>`; others are [`Forbidden`](crate::ErrorCode::Forbidden).
    /// [`NpcClick`](crate::event::NpcClick) tells who clicks them.
    npcs: Npc
}

saved! {
    /// The holograms that are in the files of the Worlds, like those of `/holo`. Since 1.4.
    ///
    /// A plugin can look at all of them. It can change those it saved, and those that somebody gave it with
    /// `/holo set <name> plugin <plugin>`; others are [`Forbidden`](crate::ErrorCode::Forbidden).
    /// [`HologramClick`](crate::event::HologramClick) tells who clicks them.
    holograms: Hologram
}

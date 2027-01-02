//! Write plugins for AtomicMC in Rust.
//!
//! A plugin is one function that says what it wants to do and hear:
//!
//! ```
//! use atomic_sdk::prelude::*;
//!
//! fn setup(app: &mut App) -> Result<()> {
//!     app.command("hello")
//!         .about("Say hello")
//!         .run(|cx, ()| cx.reply(format!("Hello, {}!", cx.player.name)));
//!
//!     app.before::<BlockBreak>(|e| {
//!         if e.block.is("diamond_block") {
//!             e.deny("Leave the diamonds alone");
//!         }
//!     });
//!     Ok(())
//! }
//!
//! atomic_sdk::plugin!(setup);
//! ```
//!
//! Every Instance runs its own copy of a plugin, on the thread that ticks this Instance. So there is
//! nothing to lock, and what a copy keeps in memory belongs to its Instance. Use [`storage`] for what has
//! to last or what copies share. The guide and the full reference are in `docs/sdk`.

mod app;
pub mod arg;
mod commands;
pub mod edit;
mod dialog;
mod events;
mod figures;
pub mod files;
pub mod instances;
pub mod memory;
mod menu;
pub mod network;
mod player;
mod rt;
pub mod server;
pub mod storage;
mod tasks;
mod world;
pub mod worlds;

pub use app::{App, Export, Job};
pub use atomic_plugin_api as api;
pub use atomic_plugin_api::{
    Access, Admission, Alignment, Arrived, BarColor, Billboard, BossBar, Block, BlockPos, Caller, Click, ClickAction, ClickDo, ClickOn, ClickOrder, CommandResult, Dimension, Entity,
    EquipmentSlot, Error, ErrorCode, Frame, GameMode, Generated, Hand, Hologram, Line, LookAt, Motion, Npc, Origin, Page, Pose, SavedFigure,
    InstanceInfo, InstanceName, Item, Level, Load, Login, Moved, NewInstance, Player, PlayerId, PlayerInfo, Position, RankInfo, Registry, Rig, RigPart, RigPose, RigShows, Route, Scope, Snapshot,
    Space, Stats, Target, Text, Timings, TransferError, Usage, World, WorldInfo, WorldSource,
};
pub use commands::{Command, CommandContext, Commands, Outcome};
pub use dialog::{Answer, Dialog};
pub use events::{Before, CanBefore, HasAfter};
pub use figures::{FigureClick, FigureExt, Shown, holograms, npcs};
pub use menu::{Menu, MenuClick, OpenMenu};
pub use player::PlayerExt;
pub use tasks::{Operation, spawn, wait};
pub use world::{Area, DimensionExt, Zone};

/// Events with their own types, for [`App::before`] and [`App::after`].
pub mod event {
    pub use atomic_plugin_api::{
        BlockBreak, BlockFire, BlockPlace, BlockUse, Chat, EntityAttack, EntityChangeBlock, EntityDamage, EntityDeath, EntityUse, Explosion, FireCause, HologramClick, Impossible, ImpossibleMove, ItemConsume,
        HandSwap, ItemDrop, ItemShoot, ItemUse, LeftClick, LiquidFlow, MobSpawn, NpcClick, PistonMove, PlayerCommand, PlayerDamage, PlayerDeath, PlayerInput, PlayerJoin, PlayerLeave, PlayerMove, PlayerRespawn,
        PlayerTeleport, SpawnCause, TeleportCause,
    };
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything a plugin usually needs.
pub mod prelude {
    pub use crate::arg::Arg as _;
    pub use crate::event::*;
    pub use crate::{
        Access, Admission, Answer, App, Area, BarColor, Before, Billboard, BossBar, Block, BlockPos, Click, ClickDo, ClickOn, CommandContext, Dialog, Dimension, DimensionExt, EquipmentSlot,
        Error, ErrorCode, FigureClick, FigureExt, Hologram, Line, Motion, Npc, Pose, Rig, RigPart, RigPose, Shown,
        Export, GameMode, Hand, Item, Job, Load, Login, Menu, MenuClick, NewInstance, OpenMenu, Player, PlayerExt, PlayerId, PlayerInfo, Position,
        Result, Route, Scope, Snapshot, Space, Stats, Target, Text, Timings, TransferError, Usage, World, WorldInfo, WorldSource, Zone, arg, edit, files, holograms, instances, memory, network, npcs, server, spawn,
        storage, wait, worlds,
    };
    pub use crate::{debug, error, info, warn};
    pub use serde::{Deserialize, Serialize};
}

/// Make an [`Error`] with a message for people: `return fail("You are too poor")`.
pub fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::failed(message))
}

#[doc(hidden)]
pub mod __private {
    pub use crate::rt::{alloc, handle};
}

/// Turn a setup function into a plugin. Use it once, at the root of the crate.
#[macro_export]
macro_rules! plugin {
    ($setup:path) => {
        #[cfg(target_arch = "wasm32")]
        const _: () = {
            #[unsafe(no_mangle)]
            extern "C" fn atomic_abi() -> i32 {
                $crate::api::ABI
            }

            #[unsafe(no_mangle)]
            extern "C" fn atomic_alloc(len: usize) -> *mut u8 {
                $crate::__private::alloc(len)
            }

            #[unsafe(no_mangle)]
            extern "C" fn atomic_handle(message: *mut u8, len: usize) -> u64 {
                unsafe { $crate::__private::handle(message, len, $setup, env!("CARGO_PKG_VERSION")) }
            }
        };

        // Keeps the setup function in use when the crate is built for tests.
        #[cfg(not(target_arch = "wasm32"))]
        const _: fn(&mut $crate::App) -> $crate::Result<()> = $setup;
    };
}

/// Write to the log of the server, like `println!`.
#[macro_export]
macro_rules! info {
    ($($t:tt)*) => { $crate::server::log($crate::Level::Info, format!($($t)*)) };
}

#[macro_export]
macro_rules! warn {
    ($($t:tt)*) => { $crate::server::log($crate::Level::Warn, format!($($t)*)) };
}

#[macro_export]
macro_rules! error {
    ($($t:tt)*) => { $crate::server::log($crate::Level::Error, format!($($t)*)) };
}

/// Only shows up when the server runs with `RUST_LOG=atomic_core=debug`.
#[macro_export]
macro_rules! debug {
    ($($t:tt)*) => { $crate::server::log($crate::Level::Debug, format!($($t)*)) };
}

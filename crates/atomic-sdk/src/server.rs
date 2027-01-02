//! The Instance this copy of the plugin runs in.

use crate::rt::{ask, tell};
use crate::{BlockPos, CommandResult, Level, Player, Position, Registry, Result, Snapshot, Stats, Text, Timings, Usage};
use atomic_plugin_api::Request;

/// Everybody in this Instance.
pub fn players() -> Vec<Player> {
    ask(&Request::Players).unwrap_or_default()
}

/// Somebody in this Instance, by name. Upper and lower case do not matter.
pub fn find_player(name: &str) -> Option<Player> {
    ask(&Request::FindPlayer { name: name.into() }).ok().flatten()
}

/// A line of chat for everybody in this Instance.
pub fn broadcast(text: impl Into<Text>) {
    tell(&Request::Tell { player: None, text: text.into() });
}

/// How the Instance is doing.
pub fn stats() -> Stats {
    ask(&Request::Stats).unwrap_or_default()
}

/// Where the time of the latest tick went. The server only measures it while a plugin asks: the first call fails with
/// `Unavailable`, and so does the next one after two seconds without any.
pub fn timings() -> Result<Timings> {
    ask(&Request::Timings)
}

/// What the server uses of its machine: processor, memory and network, with all of its Instances. Since 1.3.
///
/// ```
/// # use atomic_sdk::prelude::*;
/// # async fn f() -> Result<()> {
/// let before = server::usage()?;
/// wait(20).await;
/// if let Some(load) = server::usage()?.since(&before) {
///     info!("{:.0}% of the processor", load.cpu * 100.0);
/// }
/// # Ok(())
/// # }
/// ```
pub fn usage() -> Result<Usage> {
    ask(&Request::Usage)
}

/// Where players appear for the first time in the first World. `/setworldspawn` can move it. Not known in a
/// [`job`](crate::App::job).
pub fn spawn_point() -> Result<BlockPos> {
    ask(&Request::Spawn)
}

/// Where those come in who join this Instance for the first time: where `/setspawn` was typed, in any World, or otherwise
/// the spawn of the first World. Not known in a [`job`](crate::App::job). Since 1.14.
pub fn spawn_place() -> Result<Position> {
    ask(&Request::SpawnPlace)
}

/// Where somebody can stand who goes to this place: there, on the ground below it, above the blocks that fill it, or
/// nearby if that would hurt. `None` when there is no such place. Since 1.14.
pub fn landing(place: Position) -> Result<Option<Position>> {
    ask(&Request::Landing { to: place })
}

/// Milliseconds since 1970. Plugins have no other clock.
pub fn now_ms() -> u64 {
    ask(&Request::Now).unwrap_or_default()
}

/// Bytes nobody can guess, for keys, codes and the salt of passwords. At most 1024. Plugins have no other source of
/// chance they can rely on. Since 1.8.
///
/// ```
/// # use atomic_sdk::prelude::*;
/// # fn f() -> Result<()> {
/// let code: String = server::random(4)?.iter().map(|b| format!("{b:02x}")).collect();
/// # Ok(())
/// # }
/// ```
pub fn random(bytes: u32) -> Result<Vec<u8>> {
    ask(&Request::Random { bytes })
}

/// Run a vanilla command with the rights of a command block, at the spawn of the overworld. It can do much this SDK
/// has no function for, such as `summon`, `effect` or `particle`.
///
/// ```
/// # use atomic_sdk::prelude::*;
/// # fn f(player: &Player) -> Result<()> {
/// server::run_command(&format!("effect give {} speed 30 1", player.name))?;
/// # Ok(())
/// # }
/// ```
pub fn run_command(line: &str) -> Result<CommandResult> {
    ask(&Request::RunCommand { line: line.into(), at: None })
}

/// The same as if the command block stood at `at`, also in another World: `particle`, `playsound` and `summon` are about
/// that World then, and so are `time` and `weather`. Since 1.13.
pub fn run_command_at(at: &Position, line: &str) -> Result<CommandResult> {
    ask(&Request::RunCommand { line: line.into(), at: Some(*at) })
}

/// Only in a [`job`](crate::App::job): how the Instance was when the job was handed over.
pub fn snapshot() -> Result<Snapshot> {
    ask(&Request::Snapshot)
}

/// Only in a [`job`](crate::App::job): do nothing for a while.
pub fn sleep_ms(ms: u64) {
    tell(&Request::Sleep { ms });
}

/// Everything of a kind the game knows, in order, without `minecraft:`. Since 1.3.
///
/// ```
/// # use atomic_sdk::prelude::*;
/// use atomic_sdk::Registry;
///
/// # fn f(name: &str) -> bool {
/// server::names(Registry::Biome).iter().any(|biome| biome == name)
/// # }
/// ```
pub fn names(of: Registry) -> Vec<String> {
    ask(&Request::Names { of }).unwrap_or_default()
}

/// Write to the log of the server. The macros [`info!`](crate::info) and its siblings are shorter.
pub fn log(level: Level, message: String) {
    tell(&Request::Log { level, message });
}

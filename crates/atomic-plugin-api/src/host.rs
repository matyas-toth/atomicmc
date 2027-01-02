//! What a plugin can ask of the server. Every request is answered at once with
//! `{"Ok": ...}` or `{"Err": {"code": ..., "message": ...}}`. Requests that take a while answer with the
//! number of the operation, and its result arrives later as [`Call::Complete`](crate::Call::Complete).

use crate::{Block, BlockPos, BossBar, Dialog, Dimension, Edit, Figure, FigureKind, World, GameMode, Item, PlayerId, Position, Registry, Text};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Write to the log of the server.
    Log { level: Level, message: String },
    /// Milliseconds since 1970 → number.
    Now,
    /// So many bytes nobody can guess, at most 1024 → list of numbers. Since 1.8.
    Random { bytes: u32 },
    /// → [`Stats`](crate::Stats)
    Stats,
    /// Where the time of the latest tick went. The server only measures it while somebody asks → [`Timings`](crate::Timings)
    Timings,
    /// What the server uses of its machine, with all of its Instances → [`Usage`](crate::Usage). Since 1.3.
    Usage,
    /// Where players appear for the first time, in the overworld → [`BlockPos`]
    Spawn,
    /// Where those come in who join this Instance for the first time: the place of `/setspawn`, otherwise the spawn of the
    /// first World → [`Position`]. Since 1.14.
    SpawnPlace,
    /// Where somebody can stand who goes to this place: there, on the ground below it, or nearby → [`Position`] or null.
    /// Since 1.14.
    Landing { to: Position },

    /// Everybody in this Instance → list of [`Player`](crate::Player).
    Players,
    /// → [`PlayerInfo`](crate::PlayerInfo)
    Player { player: PlayerId },
    /// Find somebody in this Instance by name → [`Player`](crate::Player) or null.
    FindPlayer { name: String },
    /// A line of chat, to one player or to everybody in this Instance.
    Tell { player: Option<PlayerId>, text: Text },
    /// Text above the hotbar.
    ActionBar { player: PlayerId, text: Text },
    /// Large text in the middle of the screen. Times are in ticks.
    Title { player: PlayerId, title: Text, subtitle: Text, fade_in: i32, stay: i32, fade_out: i32 },
    /// Heard by this player only.
    Sound { player: PlayerId, sound: String, volume: f32, pitch: f32 },
    /// Within this Instance.
    Teleport { player: PlayerId, to: Position },
    Kick { player: PlayerId, reason: Text },
    SetGameMode { player: PlayerId, mode: GameMode },
    /// Half hearts, from 0 up to the player's maximum. 0 kills.
    SetHealth { player: PlayerId, health: f32 },
    /// From 0 to 20.
    SetFood { player: PlayerId, food: i32 },
    /// Health, food, breath and everything else as for somebody new: no effects, no fire, no cooldowns, and a fall
    /// begins anew. Items, experience and the place stay. Since 1.8.
    Restore { player: PlayerId },
    /// The bar above the hotbar and the number on it. `progress` goes from 0 to 1. Since 1.8.
    SetExperience { player: PlayerId, level: i32, progress: f32 },
    /// Nobody can use this item for some ticks, and the client draws that over it. 0 ends it. Since 1.8.
    SetCooldown { player: PlayerId, item: String, ticks: u32 },
    /// Keep a player where they are, in the air as well. They can look around. Counts until it is taken back or they
    /// leave the Instance. Since 1.8.
    Freeze { player: PlayerId, on: bool },
    /// Begin to fly, or stop it. Only in creative and spectator mode, and spectators cannot stop. Since 1.11.
    Fly { player: PlayerId, on: bool },
    /// While they are connected, nobody else can join with their name. Otherwise the newest connection counts, and the
    /// one before it ends. Counts in all Instances until it is taken back. Since 1.8.
    HoldName { player: PlayerId, on: bool },
    /// → true or false, by the rules that count in this Instance.
    HasPermission { player: PlayerId, permission: String },

    /// The 41 slots: 0–8 hotbar, 9–35 main part, 36–39 boots to helmet, 40 off hand → list of
    /// [`Item`](crate::Item) or null.
    Inventory { player: PlayerId },
    SetSlot { player: PlayerId, slot: u8, item: Option<Item> },
    /// All 41 slots at once. Those beyond the end of the list become empty, and so do the hand of the mouse and the
    /// crafting grid. Since 1.8.
    SetInventory { player: PlayerId, items: Vec<Option<Item>> },
    /// How many of these would fit → number.
    Fits { player: PlayerId, item: Item },
    /// → how many did not fit.
    Give { player: PlayerId, item: Item },
    /// Take items with this id and data → how many were taken. With `all_or_nothing`, none are taken
    /// unless there are enough.
    Take { player: PlayerId, item: Item, all_or_nothing: bool },

    /// Send a player to a Service or Instance → operation, done with a [`Moved`] or a [`TransferError`]. They arrive at
    /// the place `at`, which is there since 1.5, or where the destination puts them.
    Transfer { player: PlayerId, destination: String, #[serde(default, skip_serializing_if = "Option::is_none")] at: Option<Position> },
    /// Bring a player to another one, wherever that one is by then → operation, done with a [`Moved`] or a
    /// [`TransferError`]. Since 1.5.
    TeleportTo { player: PlayerId, target: PlayerId },
    /// Send several players to the same Instance → operation, done with a list of [`Arrived`]. Since 1.5.
    TransferGroup { players: Vec<PlayerId>, destination: String },

    /// Rows of nine slots. Replaces whatever the player has open → number of the menu.
    OpenMenu { player: PlayerId, title: Text, rows: u8, items: Vec<Option<Item>> },
    /// Change slots of an open menu.
    UpdateMenu { menu: u64, items: Vec<(u16, Option<Item>)> },
    CloseMenu { menu: u64 },

    /// A bar at the top of the screen. `name` tells the bars of this plugin apart. Without a bar, it goes away. Since 1.13.
    BossBar { player: PlayerId, name: String, bar: Option<BossBar> },
    /// Show a window, in place of whatever the player has open → its number, for
    /// [`Call::DialogAnswer`](crate::Call::DialogAnswer). Since 1.13.
    OpenDialog { player: PlayerId, dialog: Box<Dialog> },
    /// Close the window a player has open. Since 1.13.
    CloseDialog { player: PlayerId },

    /// The list at the right edge of the screen, at most 15 lines. No lines take it away.
    Sidebar { player: PlayerId, title: Text, lines: Vec<Text> },

    /// → [`Block`]
    Block { #[serde(default, skip_serializing_if = "World::is_first")] world: World, dimension: Dimension, pos: BlockPos },
    /// Fires no events → whether it changed anything.
    SetBlocks { #[serde(default, skip_serializing_if = "World::is_first")] world: World, dimension: Dimension, blocks: Vec<(BlockPos, Block)> },
    /// A box of up to 32,768 blocks, both corners included → how many changed.
    Fill { #[serde(default, skip_serializing_if = "World::is_first")] world: World, dimension: Dimension, from: BlockPos, to: BlockPos, block: Block },
    /// A box of up to 32,768 blocks → [`Area`]
    ReadArea { #[serde(default, skip_serializing_if = "World::is_first")] world: World, dimension: Dimension, from: BlockPos, to: BlockPos },
    /// The Worlds of this Instance that are open, the first one first → list of [`WorldInfo`](crate::WorldInfo).
    /// Since 1.1.
    Worlds,
    /// Make a World → operation, done with its [`WorldInfo`](crate::WorldInfo). Since 1.1.
    MakeWorld { world: World, from: WorldSource },
    /// Make a World as it was in the beginning. Who is in it goes to the spawn of the Instance. Since 1.1.
    ResetWorld { world: World },
    /// Take a World away. Who is in it goes to the spawn of the Instance. Since 1.1.
    DeleteWorld { world: World },
    /// Generate terrain before anybody is there and keep it on the disk for good. Chunks are `[x, z]`, which are blocks
    /// divided by 16, and at most 1024 → operation, done with a [`Generated`]. The Instance stays awake until then.
    /// Without any chunks it only tells whether that is possible there. Since 1.10.
    Generate { #[serde(default, skip_serializing_if = "World::is_first")] world: World, dimension: Dimension, chunks: Vec<(i32, i32)> },
    /// Change many blocks at once, beside the game → operation, done with an [`Edited`](crate::Edited). Edits of one
    /// session come one after the other. Since 1.3.
    Edit { edit: Box<Edit> },
    /// → [`EditSession`](crate::EditSession). Since 1.3.
    EditSession { session: String },
    /// Whether a pattern and a mask can be read; an error tells why not. Since 1.3.
    CheckEdit { pattern: Option<String>, mask: Option<String> },
    /// Everything of a kind the game knows, without `minecraft:` → list of names. Since 1.3.
    Names { of: Registry },
    /// The block somebody looks at, up to `range` blocks away → [`Target`](crate::Target) or null. `fluids` do not let
    /// the look through. Since 1.3.
    LookAt { player: PlayerId, range: f64, #[serde(default)] fluids: bool },
    /// Put an NPC or a hologram somewhere until it is removed or the plugin stops → its number. With `only`, nobody but
    /// this player sees it. Since 1.4.
    ShowFigure { figure: Figure, at: Position, #[serde(default, skip_serializing_if = "Option::is_none")] only: Option<PlayerId> },
    /// Put another one of the same kind in its place. Since 1.4.
    ChangeFigure { id: u64, figure: Figure },
    /// Within its dimension or beyond. Holograms glide there for so many `ticks`, up to 59. Since 1.4.
    MoveFigure { id: u64, to: Position, #[serde(default)] ticks: u8 },
    /// Now, or after some ticks. Since 1.4.
    RemoveFigure { id: u64, #[serde(default)] after: u32 },
    /// Whether a player sees it. Since 1.4.
    LetSeeFigure { id: u64, player: PlayerId, sees: bool },
    /// What stands for places of its own such as `{coins}`: for one player or for everybody. Since 1.4.
    SetFigureValues { id: u64, player: Option<PlayerId>, values: BTreeMap<String, Text> },
    /// Turn a hologram for a player. Pages count from 1. Since 1.4.
    TurnFigurePage { id: u64, player: PlayerId, page: u32 },
    /// Hear of clicks on it, as [`Call::FigureClick`](crate::Call::FigureClick). Since 1.4.
    WatchFigure { id: u64 },
    /// What stands in a World for good → list of [`SavedFigure`](crate::SavedFigure). Since 1.4.
    SavedFigures { kind: FigureKind, #[serde(default, skip_serializing_if = "World::is_first")] world: World },
    /// → [`Figure`]. Since 1.4.
    SavedFigure { kind: FigureKind, #[serde(default, skip_serializing_if = "World::is_first")] world: World, name: String },
    /// Put one into the World of `at` for good, or in the place of one this plugin saved. Writes a file. Since 1.4.
    SaveFigure { name: String, figure: Figure, at: Position },
    /// Take one away that this plugin saved. Writes a file. Since 1.4.
    DeleteFigure { kind: FigureKind, #[serde(default, skip_serializing_if = "World::is_first")] world: World, name: String },
    /// Hear who goes into a box of blocks and out of it, as [`Call::ZoneCrossed`](crate::Call::ZoneCrossed), until the
    /// plugin stops → its number. Both corners are inside. Since 1.8.
    WatchZone { #[serde(default, skip_serializing_if = "World::is_first")] world: World, dimension: Dimension, from: BlockPos, to: BlockPos },
    /// Since 1.8.
    UnwatchZone { id: u64 },
    /// Let a rig go through one of its motions. Without one, it goes back to its usual one. Since 1.13.
    PlayMotion { id: u64, motion: Option<String> },
    /// Run a vanilla command as a command block at the spawn would → [`CommandResult`]. With `at`, which is there since
    /// 1.13, as one that stands there.
    RunCommand { line: String, #[serde(default, skip_serializing_if = "Option::is_none")] at: Option<Position> },

    /// A file in the folder of this plugin, which is next to its `.wasm` and has the same name → its text, or with
    /// `table` what a `.toml` or `.json` says. They are read when the plugin is loaded. Since 1.13.
    File { path: String, #[serde(default)] table: bool },
    /// All files in that folder whose path begins like this → list of paths. Since 1.13.
    Files { prefix: String },

    /// Wait for some ticks of this Instance → operation.
    Wait { ticks: u32 },
    /// Run a job of this plugin in the background → operation, done with its output.
    RunJob { name: String, input: Value },
    /// In a job: how the Instance was when the job was handed over → [`Snapshot`](crate::Snapshot)
    Snapshot,
    /// In a job: do nothing for a while.
    Sleep { ms: u64 },

    /// → [`Stored`] for each key. With `memory`, which is there since 1.8, it is about what is only kept until the server
    /// stops, and has keys of its own.
    StorageGet { keys: Vec<String>, #[serde(default, skip_serializing_if = "std::ops::Not::not")] memory: bool },
    /// → list of keys that begin with this, in order; at most `limit`, after `after`.
    StorageList { prefix: String, after: Option<String>, limit: u32, #[serde(default, skip_serializing_if = "std::ops::Not::not")] memory: bool },
    /// Write everything or nothing. Fails with `conflict` when a key in `expect` has another version by now.
    StorageCommit {
        expect: Vec<(String, u64)>,
        write: Vec<(String, Option<Value>)>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        memory: bool,
    },

    /// Call what another plugin exports → its answer.
    CallExport { plugin: String, name: String, input: Value },

    /// Network and Service plugins: the Instances within reach → list of [`InstanceInfo`](crate::InstanceInfo).
    Instances,
    /// Network and Service plugins: make an Instance → operation, done with its [`InstanceInfo`](crate::InstanceInfo).
    /// With `now`, which only works in a job or a router, that is the answer. Since 1.5.
    CreateInstance { new: NewInstance, #[serde(default)] now: bool },
    /// Network and Service plugins: make an Instance anew out of its Template → like `create_instance`. Its players go to
    /// the entry Service first. Since 1.5.
    ResetInstance { instance: String, #[serde(default)] now: bool },
    /// Network and Service plugins: take an Instance away that a plugin made → operation, done with null once everybody
    /// has left. Its players go to the entry Service. Since 1.5.
    RetireInstance { instance: String, #[serde(default)] now: bool },
    /// Network and Service plugins: everybody within reach → list of [`Located`].
    NetworkPlayers,
    /// Network and Service plugins: tell the copy of this plugin in another Instance → operation, done
    /// with its answer.
    SendMessage { instance: String, topic: String, payload: Value },
}

/// An Instance to make out of a folder in `templates/`. Since 1.5.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NewInstance {
    /// The Service it belongs to, which has to be there already.
    pub service: String,
    pub template: String,
    /// Up to 32 lower case letters, digits, `-` and `_`. The server finds one otherwise, such as `lighthouse-12`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether it is still there after the server restarted.
    #[serde(default)]
    pub persistent: bool,
}

impl NewInstance {
    /// One that is gone when the server restarts.
    pub fn new(service: impl Into<String>, template: impl Into<String>) -> Self {
        Self { service: service.into(), template: template.into(), name: None, persistent: false }
    }

    pub fn named(self, name: impl Into<String>) -> Self {
        Self { name: Some(name.into()), ..self }
    }

    /// Keep it, with everything that happens in it, until a plugin retires it.
    pub fn persistent(self) -> Self {
        Self { persistent: true, ..self }
    }
}

/// Somebody is on the way to a Service. Since 1.5.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Route {
    pub service: String,
    /// All of them go to the same Instance.
    pub players: Vec<crate::Player>,
    /// Address of the Instance they come from. There is none when somebody joins the Network.
    pub from: Option<String>,
}

/// Somebody wants to come onto the server. They are in no Instance yet, and none was woken for them. Since 1.11.
///
/// What the client tells of itself can be made up, so it is a hint and never a proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Login {
    pub player: crate::Player,
    /// The IP address they come from, also behind a Velocity proxy.
    pub address: Option<String>,
    /// What they typed to get here. Behind a proxy it is the address the proxy uses.
    pub host: String,
    /// The protocol version of their client. 1.21.8 has 772.
    pub protocol: i32,
    /// They come through a Velocity proxy. It tells `brand` only later, so that is missing then.
    pub proxied: bool,
    /// Mojang said that they own this name. Otherwise they are whoever they say they are.
    pub verified: bool,
    /// What the client calls itself, such as `vanilla` or `fabric`.
    pub brand: Option<String>,
    /// The language of the client, such as `en_us`.
    pub language: Option<String>,
    /// The client has the data of this version of Minecraft, which the real one always does.
    pub knows_packs: bool,
    /// The client answers when it is asked for a cookie, which the real one does since 1.20.5.
    pub answers_cookies: bool,
}

/// Whether somebody may come onto the server, and how. Since 1.11.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Admission {
    /// They may not, and this is why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refuse: Option<crate::Text>,
    /// If there is a queue, they go before all others.
    pub first: bool,
    /// A Service or an Instance to go to, instead of the entry Service. Only in a Network.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl Admission {
    /// Like everybody else.
    pub fn welcome() -> Self {
        Self::default()
    }

    /// Before all others, if there is a queue.
    pub fn first() -> Self {
        Self { first: true, ..Self::default() }
    }

    pub fn refuse(why: impl Into<crate::Text>) -> Self {
        Self { refuse: Some(why.into()), ..Self::default() }
    }

    /// Let them begin in another Service or Instance.
    pub fn to(self, place: impl Into<String>) -> Self {
        Self { to: Some(place.into()), ..self }
    }
}

/// How somebody of a group got on. Since 1.5.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Arrived {
    pub player: PlayerId,
    pub result: Result<Moved, TransferError>,
}

/// What a new World is made of. Since 1.1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum WorldSource {
    /// `normal`, `flat`, `empty`, `nether` or `end`. Without a seed it is a random one.
    Terrain { kind: String, seed: Option<i64> },
    /// A file in `schematics/`.
    Schematic { file: String },
    /// Like another World of this Instance is right now.
    World { world: World },
}

impl WorldSource {
    pub fn terrain(kind: impl Into<String>) -> Self {
        Self::Terrain { kind: kind.into(), seed: None }
    }

    pub fn schematic(file: impl Into<String>) -> Self {
        Self::Schematic { file: file.into() }
    }

    pub fn copy_of(world: World) -> Self {
        Self::World { world }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

/// The player has arrived.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Moved {
    /// Address of the Instance, such as `survival/main`.
    pub to: String,
}

/// Why a player did not get to another Instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TransferError {
    /// No Service or Instance has that name.
    Unknown,
    /// The configuration of the plugin does not list this destination under `transfers`.
    Forbidden,
    /// The destination is private and the player has no permission for it.
    Private,
    AlreadyThere,
    Full,
    Banned,
    NotWhitelisted,
    /// Another transfer of this player is under way.
    Busy,
    /// The player left before it was done.
    PlayerLeft,
    /// The one to teleport to is not on the Network any more. Since 1.5.
    TargetLeft,
    /// A plugin did not allow the [teleport](crate::PlayerTeleport), as the player is there already. Since 1.7.
    Denied,
    /// The destination could not be loaded, or this server has no Network.
    Unavailable,
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unknown => "There is no such destination",
            Self::Forbidden => "This plugin may not send players there",
            Self::Private => "That destination is private",
            Self::AlreadyThere => "You are already in that Instance",
            Self::Full => "Server is full",
            Self::Banned => "You are banned from this server",
            Self::NotWhitelisted => "You are not whitelisted on this server",
            Self::Busy => "You are already on your way",
            Self::PlayerLeft => "The player left",
            Self::TargetLeft => "The player you want to go to has left",
            Self::Denied => "A plugin does not allow this teleport",
            Self::Unavailable => "The destination is not available right now",
        })
    }
}

impl std::error::Error for TransferError {}

/// What became of chunks that were generated ahead. Since 1.10.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Generated {
    /// Chunks that are on the disk now and were not before.
    pub made: u32,
    /// Chunks that were there already.
    pub there: u32,
    /// Bytes on the disk that the new ones take.
    pub bytes: u64,
}

/// A stored value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stored {
    pub value: Option<Value>,
    /// Goes up with every change. 0 when there never was a value.
    pub version: u64,
}

/// The blocks of a box, along x first, then z, then y.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Area {
    pub from: BlockPos,
    pub to: BlockPos,
    pub palette: Vec<Block>,
    /// Places in the palette.
    pub blocks: Vec<u16>,
}

impl Area {
    pub fn get(&self, pos: BlockPos) -> Option<&Block> {
        let size = |a: i32, b: i32| (b - a + 1) as usize;
        let at = |v: i32, a: i32, b: i32| (a..=b).contains(&v).then_some((v - a) as usize);
        let (x, y, z) = (
            at(pos.x, self.from.x, self.to.x)?,
            at(pos.y, self.from.y, self.to.y)?,
            at(pos.z, self.from.z, self.to.z)?,
        );
        let i = (y * size(self.from.z, self.to.z) + z) * size(self.from.x, self.to.x) + x;
        self.palette.get(*self.blocks.get(i)? as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandResult {
    pub success: bool,
    /// What `/execute store result` would store.
    pub result: i32,
}

/// Somebody and where they are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Located {
    pub player: crate::Player,
    /// Address of the Instance.
    pub instance: String,
}

/// How somebody clicked a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Click {
    Left,
    Right,
    ShiftLeft,
    ShiftRight,
    /// A number key, the drop key or anything else.
    Other,
}

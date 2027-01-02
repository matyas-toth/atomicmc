//! Players, places, items and text.

use crate::Data;
use crate::{Error, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stays the same across transfers, reconnects and renames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct PlayerId(pub uuid::Uuid);

impl PlayerId {
    /// Stands for the console where it runs a command. No player has this id. Since 1.12.
    pub const CONSOLE: Self = Self(uuid::Uuid::nil());
}

impl std::fmt::Display for PlayerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for PlayerId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

/// Somebody, by id and name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
}

impl Player {
    /// Whether this is no player but the console, which has all permissions and is nowhere. Since 1.12.
    pub fn is_console(&self) -> bool {
        self.id == PlayerId::CONSOLE
    }
}

/// What a player is like right now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlayerInfo {
    pub id: PlayerId,
    pub name: String,
    pub position: Position,
    pub gamemode: GameMode,
    pub health: f32,
    pub max_health: f32,
    pub food: i32,
    pub level: i32,
    pub sneaking: bool,
    pub ping_ms: u32,
    /// Hotbar slot in the hand, from 0 to 8.
    pub held_slot: u8,
    pub rank: RankInfo,
    /// Which connection this is: the same in all Instances, and another one whenever somebody joins the Network, until
    /// the server stops. Since 1.8.
    #[serde(default)]
    pub connection: u64,
    /// Whether they see the resource pack of the server. Since 1.13.
    #[serde(default)]
    pub resource_pack: bool,
}

/// The rank a player shows: the one with the highest weight.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RankInfo {
    pub name: String,
    pub prefix: Text,
    pub suffix: Text,
    pub weight: i32,
}

/// Where a plugin is installed, which decides how far it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Network,
    Service,
    Instance,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstanceName {
    pub service: String,
    pub instance: String,
}

impl InstanceName {
    /// `survival/main`
    pub fn address(&self) -> String {
        format!("{}/{}", self.service, self.instance)
    }
}

/// An Instance as others see it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstanceInfo {
    pub service: String,
    pub instance: String,
    pub players: u32,
    pub max_players: u32,
    /// Whether it runs. Nobody is in an Instance that sleeps.
    pub awake: bool,
    /// The Template a plugin made it from. There is none for those of the configuration. Since 1.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

impl InstanceInfo {
    /// `survival/main`, as [`transfer`](Request::Transfer) takes it. Since 1.5.
    pub fn address(&self) -> String {
        format!("{}/{}", self.service, self.instance)
    }
}

/// How an Instance is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stats {
    /// Ticks since the Instance came to be.
    pub tick: u64,
    /// Average time of the last ticks, in milliseconds. 50 is the limit.
    pub mspt: f64,
    pub tps: f64,
    pub players: u32,
    pub max_players: u32,
    /// Players in the whole Network.
    pub network_players: u32,
}

/// Where the time of one tick went.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Timings {
    /// Which one it was. Counts up with every tick of the server, also while the game is frozen.
    pub tick: u64,
    /// Milliseconds for the whole tick.
    pub total: f64,
    /// Milliseconds by name, such as `mobs`. Together they are the total. Later servers may tell more parts apart.
    pub parts: BTreeMap<String, f64>,
}

/// What the server uses of its machine, with all of its Instances. Times and bytes count up from its start, so compare
/// two of these with [`since`](Usage::since). Since 1.3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Usage {
    /// When this was measured, in milliseconds. Only good for comparing: it does not begin at a certain time.
    pub at: f64,
    /// Processor time of the server in milliseconds. Two busy cores make two seconds of it in one second.
    pub cpu: f64,
    /// How many cores the server may use at most, by the limits of its container or service, or all there are. Can be
    /// a part of one, such as 1.5.
    pub cores: f64,
    /// Bytes of memory the server has.
    pub memory: u64,
    /// Bytes of memory it may have at most, or all there are.
    pub memory_limit: u64,
    /// Bytes from players, and to them.
    pub received: u64,
    pub sent: u64,
    /// Processor time of everything that runs on the machine, in milliseconds.
    pub machine_cpu: f64,
    pub machine_cores: u32,
    /// Bytes of memory that are in use on the machine, and all it has.
    pub machine_memory: u64,
    pub machine_memory_total: u64,
}

impl Usage {
    /// How busy the server was between an earlier measurement and this one. Nothing if no time went by: answers can be
    /// up to 40 milliseconds old.
    pub fn since(&self, before: &Usage) -> Option<Load> {
        let ms = self.at - before.at;
        let part = |used: f64, cores: f64| (used / (ms * cores)).clamp(0.0, 1.0);
        let rate = |now: u64, then: u64| now.saturating_sub(then) as f64 * 1000.0 / ms;
        (ms > 0.0).then(|| Load {
            cpu: part(self.cpu - before.cpu, self.cores),
            machine_cpu: part(self.machine_cpu - before.machine_cpu, f64::from(self.machine_cores)),
            received: rate(self.received, before.received),
            sent: rate(self.sent, before.sent),
        })
    }
}

/// How busy the server was for a while. From [`Usage::since`]. Since 1.3.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// From 0 to 1, where 1 is all the server may use.
    pub cpu: f64,
    /// From 0 to 1, where 1 is every core of the machine.
    pub machine_cpu: f64,
    /// Bytes per second from players, and to them.
    pub received: f64,
    pub sent: f64,
}

/// What a background job sees of its Instance, as it was when the job was handed over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Snapshot {
    pub instance: InstanceName,
    pub stats: Stats,
    pub players: Vec<PlayerInfo>,
}

/// A World of an Instance by its name, such as `farms`. The first one, `survival`, is always there. Since 1.1.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct World {
    len: u8,
    name: [u8; 32],
}

impl World {
    /// The World every Instance has.
    pub const FIRST: Self = Self::of("survival");

    const fn of(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut out = Self { len: bytes.len() as u8, name: [0; 32] };
        let mut i = 0;
        while i < bytes.len() {
            out.name[i] = bytes[i];
            i += 1;
        }
        out
    }

    /// A World by its name. Whether the Instance has one shows once it is used. Names have up to 32 lower case letters,
    /// digits, `-` and `_`.
    pub fn named(name: &str) -> Result<Self, Error> {
        let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_');
        if (1..=32).contains(&name.len()) && name.bytes().all(fits) {
            Ok(Self::of(name))
        } else {
            Err(Error::new(ErrorCode::Invalid, format!("{name:?} cannot be the name of a World")))
        }
    }

    pub fn name(&self) -> &str {
        std::str::from_utf8(&self.name[..usize::from(self.len)]).unwrap_or_default()
    }

    pub fn is_first(&self) -> bool {
        *self == Self::FIRST
    }

    /// A dimension of this World.
    pub const fn at(self, dimension: Dimension) -> Space {
        Space { world: self, dimension }
    }
}

impl Default for World {
    fn default() -> Self {
        Self::FIRST
    }
}

impl std::fmt::Display for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::fmt::Debug for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "World({})", self.name())
    }
}

impl PartialEq<str> for World {
    fn eq(&self, name: &str) -> bool {
        self.name() == name
    }
}

impl PartialEq<&str> for World {
    fn eq(&self, name: &&str) -> bool {
        self.name() == *name
    }
}

impl Serialize for World {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for World {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Self::named(&name).map_err(|e| serde::de::Error::custom(e.message))
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for World {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "World".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": "^[a-z0-9_-]{1,32}$",
            "description": "A World of an Instance by its name, such as `farms`. The first one, `survival`, is always there. Since 1.1."
        })
    }
}

/// A dimension of a World. Since 1.1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Space {
    pub world: World,
    pub dimension: Dimension,
}

/// A World as `worlds::list` shows it. Since 1.1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorldInfo {
    pub world: World,
    /// `normal`, `flat`, `empty`, `nether` or `end`.
    pub kind: String,
    /// The schematic or folder it was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_from: Option<String>,
    /// Where players come in.
    pub spawn: Position,
    pub players: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    #[default]
    Overworld,
    TheNether,
    TheEnd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub const fn offset(self, x: i32, y: i32, z: i32) -> Self {
        Self { x: self.x + x, y: self.y + y, z: self.z + z }
    }
}

impl std::fmt::Display for BlockPos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.x, self.y, self.z)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Position {
    /// Not written for the first World. Since 1.1.
    #[serde(default, skip_serializing_if = "World::is_first")]
    pub world: World,
    #[serde(default)]
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
}

impl Position {
    /// A place in the first World.
    pub const fn new(dimension: Dimension, x: f64, y: f64, z: f64) -> Self {
        Self { world: World::FIRST, dimension, x, y, z, yaw: 0.0, pitch: 0.0 }
    }

    /// The same place in another World. Since 1.1.
    pub const fn in_world(self, world: World) -> Self {
        Self { world, ..self }
    }

    /// The dimension this is in, with its World. Since 1.1.
    pub const fn space(&self) -> Space {
        Space { world: self.world, dimension: self.dimension }
    }

    /// The block this point is in.
    pub fn block(&self) -> BlockPos {
        BlockPos::new(self.x.floor() as i32, self.y.floor() as i32, self.z.floor() as i32)
    }

    /// Ignores the World and the dimension.
    pub fn distance(&self, other: &Self) -> f64 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2) + (self.z - other.z).powi(2)).sqrt()
    }
}

/// A block with its properties, such as `minecraft:oak_log[axis=y]`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct Block(pub String);

impl Block {
    /// `minecraft:oak_log`
    pub fn name(&self) -> &str {
        self.0.split('[').next().unwrap_or_default()
    }

    /// Compares the name; `minecraft:` may be left out.
    pub fn is(&self, name: &str) -> bool {
        same_id(self.name(), name)
    }

    pub fn is_air(&self) -> bool {
        self.is("air") || self.is("cave_air") || self.is("void_air")
    }

    pub fn property(&self, name: &str) -> Option<&str> {
        let list = self.0.split_once('[')?.1.trim_end_matches(']');
        list.split(',').filter_map(|p| p.split_once('=')).find(|p| p.0 == name).map(|p| p.1)
    }
}

impl From<&str> for Block {
    fn from(s: &str) -> Self {
        Self(s.into())
    }
}

impl From<String> for Block {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::fmt::Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn same_id(a: &str, b: &str) -> bool {
    a.strip_prefix("minecraft:").unwrap_or(a) == b.strip_prefix("minecraft:").unwrap_or(b)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
    Adventure,
    Spectator,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Hand {
    #[default]
    Main,
    Off,
}

/// A stack of items. An empty slot is `None` wherever items are listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Item {
    /// Such as `minecraft:diamond`; the server also takes `diamond`.
    pub id: String,
    #[serde(default = "one")]
    pub count: u32,
    /// Vanilla item components as in `/give`, by name: `minecraft:unbreakable` → `{}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<String, String>,
    /// Values of plugins, which stay with the item and which players do not see.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data: Data,
}

fn one() -> u32 {
    1
}

impl Item {
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into(), count: 1, components: BTreeMap::new(), data: Data::new() }
    }

    pub fn count(mut self, count: u32) -> Self {
        self.count = count;
        self
    }

    pub fn name(self, name: impl Into<Text>) -> Self {
        // Names of items lean unless they are told not to.
        let name = name.into().or_upright();
        self.component("minecraft:custom_name", name.to_json())
    }

    /// Lines below the name.
    pub fn lore<T: Into<Text>>(self, lines: impl IntoIterator<Item = T>) -> Self {
        let lines: Vec<Text> = lines.into_iter().map(|l| l.into().or_upright()).collect();
        let lines = serde_json::to_string(&lines).unwrap_or_default();
        self.component("minecraft:lore", lines)
    }

    /// The shine of enchanted items.
    pub fn glint(self, on: bool) -> Self {
        self.component("minecraft:enchantment_glint_override", on.to_string())
    }

    /// Any vanilla component, with its value as SNBT.
    pub fn component(mut self, name: impl Into<String>, snbt: impl Into<String>) -> Self {
        self.components.insert(name.into(), snbt.into());
        self
    }

    /// Mark the item with a value only plugins see.
    pub fn with_data(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.data.insert(key.into(), value.into());
        self
    }

    pub fn data(&self, key: &str) -> Option<&str> {
        self.data.get(key).map(String::as_str)
    }

    /// Compares the id; `minecraft:` may be left out.
    pub fn is(&self, id: &str) -> bool {
        same_id(&self.id, id)
    }
}

/// An entity as an event saw it. Somebody else may have changed it since.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Entity {
    /// Number of the entity while it is loaded.
    pub id: i32,
    pub uuid: uuid::Uuid,
    /// Such as `minecraft:zombie`.
    pub kind: String,
    pub position: Position,
    /// Set when it is a player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<Player>,
}

impl Entity {
    /// Compares the kind; `minecraft:` may be left out.
    pub fn is(&self, kind: &str) -> bool {
        same_id(&self.kind, kind)
    }
}

/// Text with colors and actions, in the form of Minecraft's own text components.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Text {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// A key of the client's language, instead of `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underlined: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obfuscated: Option<bool>,
    /// A font of the resource pack, such as `mypack:icons`. Since 1.13.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Of the shadow, as `0xaarrggbb`. 0 is none. Since 1.13.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_color: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click_event: Option<ClickEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_event: Option<HoverEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<Text>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ClickEvent {
    RunCommand { command: String },
    SuggestCommand { command: String },
    OpenUrl { url: String },
    CopyToClipboard { value: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HoverEvent {
    ShowText { value: Box<Text> },
}

macro_rules! colors {
    ($($name:ident)*) => {
        $(pub fn $name(self) -> Self {
            self.color(stringify!($name))
        })*
    };
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: Some(text.into()), ..Self::default() }
    }

    /// Text in the language of whoever reads it, such as `item.minecraft.diamond`.
    pub fn translate(key: impl Into<String>, with: impl IntoIterator<Item = Text>) -> Self {
        Self { translate: Some(key.into()), with: with.into_iter().collect(), ..Self::default() }
    }

    /// A name such as `gold`, or `#rrggbb`.
    pub fn color(mut self, color: impl Into<String>) -> Self {
        self.color = Some(color.into());
        self
    }

    colors!(black dark_blue dark_green dark_aqua dark_red dark_purple gold gray dark_gray blue green aqua red light_purple yellow white);

    pub fn bold(mut self) -> Self {
        self.bold = Some(true);
        self
    }

    pub fn italic(mut self, on: bool) -> Self {
        self.italic = Some(on);
        self
    }

    pub fn underlined(mut self) -> Self {
        self.underlined = Some(true);
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = Some(true);
        self
    }

    /// Written in a font of the resource pack, such as `mypack:icons`, whose letters can be pictures. Since 1.13.
    pub fn font(mut self, font: impl Into<String>) -> Self {
        self.font = Some(font.into());
        self
    }

    /// Without the shadow that letters have in most places. Since 1.13.
    pub fn no_shadow(mut self) -> Self {
        self.shadow_color = Some(0);
        self
    }

    /// Add more behind this. It takes over the style unless it has its own.
    pub fn append(mut self, more: impl Into<Text>) -> Self {
        self.extra.push(more.into());
        self
    }

    /// Run a command as the player who clicks.
    pub fn on_click_run(mut self, command: impl Into<String>) -> Self {
        self.click_event = Some(ClickEvent::RunCommand { command: command.into() });
        self
    }

    /// Put a command into the chat line of the player who clicks.
    pub fn on_click_suggest(mut self, command: impl Into<String>) -> Self {
        self.click_event = Some(ClickEvent::SuggestCommand { command: command.into() });
        self
    }

    pub fn on_click_open(mut self, url: impl Into<String>) -> Self {
        self.click_event = Some(ClickEvent::OpenUrl { url: url.into() });
        self
    }

    pub fn on_hover(mut self, text: impl Into<Text>) -> Self {
        self.hover_event = Some(HoverEvent::ShowText { value: Box::new(text.into()) });
        self
    }

    fn or_upright(mut self) -> Self {
        self.italic.get_or_insert(false);
        self
    }

    /// The words without any style. Translations appear as their key.
    pub fn plain(&self) -> String {
        let mut out = self.text.clone().or_else(|| self.translate.clone()).unwrap_or_default();
        self.extra.iter().for_each(|t| out += &t.plain());
        out
    }

    /// The form Minecraft reads. A client that finds a single part it cannot read closes the connection, so whatever is
    /// wrong is put right or left out: parts without any words, colors that are none, links without `https://`.
    pub fn to_json(&self) -> String {
        let mut whole = self.clone();
        whole.put_right();
        serde_json::to_string(&whole).unwrap_or_default()
    }

    fn put_right(&mut self) {
        if self.text.is_none() && self.translate.is_none() {
            self.text = Some(String::new());
        }
        self.color = self.color.take().and_then(|c| known_color(&c));
        let in_a_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-:/".contains(c);
        self.font = self.font.take().filter(|f| !f.is_empty() && f.chars().all(in_a_name) && f.matches(':').count() < 2);
        match &mut self.click_event {
            Some(ClickEvent::RunCommand { command } | ClickEvent::SuggestCommand { command }) => {
                command.retain(|c| c != '\u{a7}' && c >= ' ' && c != '\u{7f}');
            }
            Some(ClickEvent::OpenUrl { url }) => match readable_url(url) {
                Some(good) => *url = good,
                None => self.click_event = None,
            },
            Some(ClickEvent::CopyToClipboard { .. }) | None => {}
        }
        if let Some(HoverEvent::ShowText { value }) = &mut self.hover_event {
            value.put_right();
        }
        self.with.iter_mut().chain(&mut self.extra).for_each(Text::put_right);
    }
}

/// `TextColor.parseColor`: one of the 16 names, or up to six digits behind a `#`.
fn known_color(color: &str) -> Option<String> {
    const NAMES: [&str; 16] = [
        "black", "dark_blue", "dark_green", "dark_aqua", "dark_red", "dark_purple", "gold", "gray", "dark_gray", "blue", "green", "aqua", "red",
        "light_purple", "yellow", "white",
    ];
    let color = color.trim().to_ascii_lowercase();
    if NAMES.contains(&color.as_str()) {
        return Some(color);
    }
    let digits = color.strip_prefix('#').or(Some(color.as_str()).filter(|c| c.len() == 6))?;
    ((1..=6).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("#{digits}"))
}

/// A link as `java.net.URI` takes it, which is strict about letters. The client only takes `http` and `https`.
fn readable_url(url: &str) -> Option<String> {
    let url = url.trim();
    let secure = url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let (scheme, rest) = match url.split_once("://") {
        Some((_, rest)) if secure => ("https", rest),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => ("http", rest),
        Some(_) => return None,
        None => ("https", url),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let fits = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '@');
    if host.is_empty() || !host.chars().all(fits) {
        return None;
    }
    let mut out = format!("{scheme}://{host}");
    let mut fragment = false;
    for (i, c) in path.char_indices() {
        let escape = c == '%' && path.as_bytes().get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit));
        let again = c == '#' && std::mem::replace(&mut fragment, true);
        if escape || !again && (c.is_ascii_alphanumeric() || "/?#-_.!~*'();:@&=+$,".contains(c)) {
            out.push(c);
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out += &format!("%{b:02X}"));
        }
    }
    Some(out)
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Text::new(s)
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Text::new(s)
    }
}

impl From<&String> for Text {
    fn from(s: &String) -> Self {
        Text::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_have_names_and_properties() {
        let log = Block::from("minecraft:oak_log[axis=y,lit=true]");
        assert!(log.is("oak_log") && log.is("minecraft:oak_log") && !log.is("oak"));
        assert_eq!((log.property("axis"), log.property("lit"), log.property("x")), (Some("y"), Some("true"), None));
        assert_eq!(Block::from("air").property("axis"), None);
    }

    #[test]
    fn text_has_the_form_of_the_game() {
        let text = Text::new("Hi ").gold().append(Text::new("you").bold().on_click_run("/spawn"));
        assert_eq!(
            text.to_json(),
            r#"{"text":"Hi ","color":"gold","extra":[{"text":"you","bold":true,"click_event":{"action":"run_command","command":"/spawn"}}]}"#
        );
        assert_eq!(text.plain(), "Hi you");
    }

    #[test]
    fn text_can_always_be_read() {
        // What every part of it becomes, however deep it is.
        let nothing = Text::default();
        let nested = Text::translate("chat.type.text", [nothing.clone()]).append(Text::new("a").append(nothing.clone())).on_hover(nothing);
        assert_eq!(
            nested.to_json(),
            r#"{"translate":"chat.type.text","with":[{"text":""}],"hover_event":{"action":"show_text","value":{"text":""}},"extra":[{"text":"a","extra":[{"text":""}]}]}"#
        );
        for (color, becomes) in [
            ("gold", Some("gold")), ("Dark_Red", Some("dark_red")), ("#ff8800", Some("#ff8800")), ("ff8800", Some("#ff8800")), ("#F80", Some("#f80")),
            ("bogus", None), ("", None), ("#", None), ("#ff88001", None), ("#gg0000", None), ("reset", None),
        ] {
            assert_eq!(known_color(color).as_deref(), becomes, "{color}");
        }
        for (url, becomes) in [
            ("https://discord.gg/abc", Some("https://discord.gg/abc")),
            ("HTTP://example.com", Some("http://example.com")),
            ("discord.gg/abc", Some("https://discord.gg/abc")),
            ("https://a.b/c d?e[]=1&f=%20%zz#g#h", Some("https://a.b/c%20d?e%5B%5D=1&f=%20%25zz#g%23h")),
            ("https://a.b/ä", Some("https://a.b/%C3%A4")),
            ("localhost:8080/x", Some("https://localhost:8080/x")),
            ("ftp://a.b/c", None), ("https://", None), ("", None), ("two words", None), ("file:///C:/x", None),
        ] {
            assert_eq!(readable_url(url).as_deref(), becomes, "{url}");
        }
        assert!(Text::new("x").on_click_run("/say \u{a7}ahi\n").to_json().contains(r#""command":"/say ahi""#));
        assert!(!Text::new("x").on_click_open("ftp://a.b").to_json().contains("click_event"));
    }
}

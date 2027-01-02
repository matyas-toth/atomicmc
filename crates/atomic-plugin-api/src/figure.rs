//! NPCs and holograms, which are both called figures here. `docs/npcs.md` and `docs/holograms.md` explain every setting;
//! they have the same names in these types, in the files of a World and in commands. Since 1.4.

use crate::{Item, Position, Text};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A line of a hologram or of the name of an NPC. Text is written as in `/holo`: with colors such as `&6`, places such
/// as `{ONLINE}` and effects such as `<rainbow>`. A [`Text`] becomes such a line, too. Since 1.4.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Line {
    pub text: String,
    /// How much room it takes, in blocks. Only in holograms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Blocks beside the middle. Only in holograms.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub x: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub z: f64,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// An item as in `/give`.
fn written(item: &Item) -> String {
    let parts: Vec<String> = item.components.iter().map(|(name, value)| format!("{name}={value}")).collect();
    if parts.is_empty() { item.id.clone() } else { format!("{}[{}]", item.id, parts.join(",")) }
}

impl Line {
    /// An item that floats and turns.
    pub fn icon(item: &Item) -> Self {
        format!("#ICON: {}", written(item)).into()
    }

    /// A block, an item or a head that stands still.
    pub fn head(item: &Item) -> Self {
        format!("#HEAD: {}", written(item)).into()
    }

    /// The same, but smaller.
    pub fn small_head(item: &Item) -> Self {
        format!("#SMALLHEAD: {}", written(item)).into()
    }

    /// The head of a player by name, or by the long text from a page such as minecraft-heads.com.
    pub fn player_head(who: &str) -> Self {
        format!("#HEAD: player_head ({who})").into()
    }

    /// A mob such as `axolotl`, also with NBT as in `/summon`: `pig{Saddle:1b}`.
    pub fn entity(kind: &str) -> Self {
        format!("#ENTITY: {kind}").into()
    }

    /// Room for a line.
    pub fn empty() -> Self {
        "{empty}".into()
    }

    /// How much room it takes, in blocks. Only in holograms.
    pub fn height(mut self, blocks: f64) -> Self {
        self.height = Some(blocks);
        self
    }

    /// Blocks beside the middle. Only in holograms.
    pub fn offset(mut self, x: f64, z: f64) -> Self {
        (self.x, self.z) = (x, z);
        self
    }

    /// Make text readable as it is, whatever is in it. Use it for what players typed:
    /// `format!("&6{}", Line::escape(name))`.
    pub fn escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if matches!(c, '\\' | '&' | '{' | '<' | '#') {
                out.push('\\');
            }
            out.push(if c == '\n' { ' ' } else { c });
        }
        out
    }
}

impl From<&str> for Line {
    fn from(text: &str) -> Self {
        Self { text: text.into(), ..Self::default() }
    }
}

impl From<String> for Line {
    fn from(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}

impl From<&String> for Line {
    fn from(text: &String) -> Self {
        text.as_str().into()
    }
}

const COLORS: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

/// Colors and styles are kept. Clicks and texts under the mouse are not, because there is no mouse.
impl From<Text> for Line {
    fn from(text: Text) -> Self {
        fn write(t: &Text, above: &Text, out: &mut String) {
            let style = Text {
                color: t.color.clone().or_else(|| above.color.clone()),
                bold: t.bold.or(above.bold),
                italic: t.italic.or(above.italic),
                underlined: t.underlined.or(above.underlined),
                strikethrough: t.strikethrough.or(above.strikethrough),
                obfuscated: t.obfuscated.or(above.obfuscated),
                ..Text::default()
            };
            let words = t.text.as_deref().or(t.translate.as_deref()).unwrap_or("");
            if !words.is_empty() {
                // A color begins with a plain style.
                match style.color.as_deref() {
                    Some(hex) if hex.starts_with('#') => *out += &format!("&{hex}"),
                    Some(name) => match COLORS.iter().position(|c| *c == name) {
                        Some(i) => *out += &format!("&{i:x}"),
                        None => *out += "&r",
                    },
                    None => *out += "&r",
                }
                let flags = [
                    (style.bold, "&l"),
                    (style.italic, "&o"),
                    (style.underlined, "&n"),
                    (style.strikethrough, "&m"),
                    (style.obfuscated, "&k"),
                ];
                flags.iter().filter(|f| f.0 == Some(true)).for_each(|f| *out += f.1);
                *out += &Line::escape(words);
            }
            t.extra.iter().for_each(|more| write(more, &style, out));
        }
        let mut out = String::new();
        write(&text, &Text::default(), &mut out);
        out.into()
    }
}

/// Which click an action is for. Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ClickOn {
    #[default]
    Any,
    Left,
    Right,
    ShiftLeft,
    ShiftRight,
}

/// What the server does by itself when somebody clicks a figure, in the words of `/npc action add`. Since 1.4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ClickDo {
    /// The player runs a command, with their own permissions.
    Command(String),
    /// Runs a vanilla command where the player is, with the rights of a command block, like `server::run_command`.
    Console(String),
    /// A line in the chat.
    Message(String),
    /// Text above the hotbar.
    Actionbar(String),
    /// Large text. A `|` begins the line below.
    Title(String),
    /// `entity.villager.yes`, with volume and pitch behind it.
    Sound(String),
    /// `x y z [yaw pitch] [world]`
    Teleport(String),
    /// To another Service or Instance.
    Connect(String),
    /// Nothing after it happens for those without this permission.
    Require(String),
    /// Turn a hologram to this page: `2`, or `shop:2` for a saved one.
    Page(String),
    /// Of this hologram if it is empty, or of a saved one by its name.
    NextPage(String),
    PreviousPage(String),
}

/// An action and when it happens. Since 1.4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClickAction {
    #[serde(default)]
    pub click: ClickOn,
    #[serde(flatten)]
    pub does: ClickDo,
    /// Those without this permission are passed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
    /// Ticks.
    #[serde(default)]
    pub delay: u32,
}

impl From<ClickDo> for ClickAction {
    fn from(does: ClickDo) -> Self {
        Self { click: ClickOn::Any, does, permission: None, delay: 0 }
    }
}

impl ClickDo {
    /// Only for this click.
    pub fn on(self, click: ClickOn) -> ClickAction {
        ClickAction { click, ..self.into() }
    }
}

impl ClickAction {
    /// Only for those who have this permission.
    pub fn needs(mut self, permission: impl Into<String>) -> Self {
        self.permission = Some(permission.into());
        self
    }

    /// So many ticks later.
    pub fn after(mut self, ticks: u32) -> Self {
        self.delay = ticks;
        self
    }
}

/// Which of the actions happen that fit a click. Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ClickOrder {
    #[default]
    All,
    Random,
    /// One after the other, for each player.
    Sequential,
}

/// Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LookAt {
    /// At the closest player, for everybody.
    #[default]
    Closest,
    /// Everybody sees it look at them.
    Each,
}

/// Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Pose {
    #[default]
    Standing,
    Sneaking,
    Sitting,
    Sleeping,
    Swimming,
    Gliding,
}

/// Where an NPC wears something. Since 1.4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum EquipmentSlot {
    MainHand,
    OffHand,
    Feet,
    Legs,
    Chest,
    Head,
    /// Armor of horses and wolves, carpets of llamas.
    Body,
    Saddle,
}

/// How a hologram turns to who looks at it. Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Billboard {
    /// Not at all. It faces where its position does.
    Fixed,
    /// Only sideways.
    Vertical,
    Horizontal,
    #[default]
    Center,
}

/// Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    #[default]
    Center,
    Left,
    Right,
}

/// Which end of a hologram is at its position, and stays there when lines are added. Since 1.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    Top,
    Bottom,
}

/// A player, a mob or a thing that stands somewhere without being part of the game. Since 1.4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Npc {
    /// `player`, or any entity such as `villager`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Above its head, from top to bottom.
    pub name: Vec<Line>,
    /// The name of a player, the address of an image, or `viewer`: everybody sees their own skin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin: Option<String>,
    /// Whether the image of the skin has slim arms.
    pub slim: bool,
    /// Its head follows players this many blocks away. `None` keeps it still.
    pub look: Option<f64>,
    pub look_at: LookAt,
    pub pose: Pose,
    /// A color such as `gold`, or `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glowing: Option<String>,
    /// From 0.0625 to 16.
    pub scale: f64,
    pub baby: bool,
    /// Only its name and what it wears can be seen.
    pub invisible: bool,
    /// NBT as in `/summon`, such as `{VillagerData:{profession:farmer}}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub equipment: BTreeMap<EquipmentSlot, Item>,
    /// Moves the name up or down.
    pub name_height: f64,
    /// Blocks. Who is farther away gets nothing.
    pub view_distance: f64,
    /// Only those who have it see this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
    /// Seconds before the same player can click again.
    pub cooldown: f64,
    pub order: ClickOrder,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ClickAction>,
    /// Can be clicked even if nothing happens then. Mobs and players always can.
    pub clickable: bool,
    /// `false` hides it from everybody.
    pub shown: bool,
    /// What stands for places such as `{coins}` in the name. Not for saved ones.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Text>,
}

impl Default for Npc {
    fn default() -> Self {
        Self {
            kind: "player".into(),
            name: Vec::new(),
            skin: None,
            slim: false,
            look: Some(8.0),
            look_at: LookAt::Closest,
            pose: Pose::Standing,
            glowing: None,
            scale: 1.0,
            baby: false,
            invisible: false,
            data: None,
            equipment: BTreeMap::new(),
            name_height: 0.0,
            view_distance: 48.0,
            permission: None,
            cooldown: 0.0,
            order: ClickOrder::All,
            actions: Vec::new(),
            clickable: false,
            shown: true,
            values: BTreeMap::new(),
        }
    }
}

/// Lines that are seen together. Since 1.4.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Page {
    /// From top to bottom.
    pub lines: Vec<Line>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ClickAction>,
}

/// Text, items and heads that float in the air. Since 1.4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Hologram {
    /// There is always at least one.
    pub pages: Vec<Page>,
    pub billboard: Billboard,
    /// `default` for the gray of Minecraft, `#rrggbb`, or `#aarrggbb` with its opacity in front.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// Of the letters.
    pub shadow: bool,
    /// Through blocks.
    pub see_through: bool,
    pub alignment: Alignment,
    /// From 0.1 to 20.
    pub scale: f64,
    /// Percent, from 10 to 100.
    pub opacity: u8,
    /// From 0 to 15. `None` for the light of the place.
    pub brightness: Option<u8>,
    /// Longer lines are wrapped after so many pixels. 0 for never.
    pub line_width: u32,
    pub origin: Origin,
    /// Ticks between two looks at places such as `{ONLINE}`.
    pub update_interval: u32,
    /// Blocks. Who is farther away gets nothing.
    pub view_distance: f64,
    /// Only those who have it see this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
    /// Seconds before the same player can click again.
    pub cooldown: f64,
    pub order: ClickOrder,
    /// Can be clicked even if nothing happens then.
    pub clickable: bool,
    /// `false` hides it from everybody.
    pub shown: bool,
    /// What stands for places such as `{coins}` in the lines. Not for saved ones.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Text>,
}

impl Default for Hologram {
    fn default() -> Self {
        Self {
            pages: vec![Page::default()],
            billboard: Billboard::Center,
            background: None,
            shadow: true,
            see_through: false,
            alignment: Alignment::Center,
            scale: 1.0,
            opacity: 100,
            brightness: Some(15),
            line_width: 0,
            origin: Origin::Top,
            update_interval: 20,
            view_distance: 48.0,
            permission: None,
            cooldown: 0.0,
            order: ClickOrder::All,
            clickable: false,
            shown: true,
            values: BTreeMap::new(),
        }
    }
}

macro_rules! settings {
    ($($(#[$doc:meta])* $name:ident: $type:ty),* $(,)?) => {
        $($(#[$doc])*
        pub fn $name(mut self, $name: $type) -> Self {
            self.$name = $name;
            self
        })*
    };
}

macro_rules! in_common {
    () => {
        settings! {
            /// Blocks. Who is farther away gets nothing.
            view_distance: f64,
            /// Seconds before the same player can click again.
            cooldown: f64,
            /// Which of its actions happen.
            order: ClickOrder,
            /// Can be clicked even if nothing happens then.
            clickable: bool,
        }

        /// Only those who have it see this.
        pub fn permission(mut self, permission: impl Into<String>) -> Self {
            self.permission = Some(permission.into());
            self
        }

        /// A place such as `{coins}` for the lines, and what stands there until it is set. Names have lower case
        /// letters, digits, `-` and `_`. Not for saved ones.
        pub fn value(mut self, name: impl Into<String>, value: impl Into<Text>) -> Self {
            self.values.insert(name.into(), value.into());
            self
        }
    };
}

/// A text of several lines becomes several of them.
fn add(lines: &mut Vec<Line>, line: Line) {
    if line.text.contains('\n') {
        lines.extend(line.text.split('\n').map(|text| Line { text: text.into(), ..line.clone() }));
    } else {
        lines.push(line);
    }
}

impl Npc {
    /// A mob or a thing such as `villager`, `armor_stand` or `end_crystal`.
    pub fn new(kind: impl Into<String>) -> Self {
        Self { kind: kind.into(), ..Self::default() }
    }

    pub fn player() -> Self {
        Self::default()
    }

    /// Another line of its name, below the last one.
    pub fn line(mut self, line: impl Into<Line>) -> Self {
        add(&mut self.name, line.into());
        self
    }

    /// The name of a player, the address of an image, or `viewer`: everybody sees their own skin.
    pub fn skin(mut self, skin: impl Into<String>) -> Self {
        self.skin = Some(skin.into());
        self
    }

    /// Its head follows players this many blocks away. `None` keeps it still.
    pub fn look(mut self, blocks: impl Into<Option<f64>>) -> Self {
        self.look = blocks.into();
        self
    }

    /// Shine through walls in a color such as `gold`.
    pub fn glowing(mut self, color: impl Into<String>) -> Self {
        self.glowing = Some(color.into());
        self
    }

    /// NBT as in `/summon`, such as `{VillagerData:{profession:farmer}}`.
    pub fn data(mut self, snbt: impl Into<String>) -> Self {
        self.data = Some(snbt.into());
        self
    }

    pub fn equip(mut self, slot: EquipmentSlot, item: Item) -> Self {
        self.equipment.insert(slot, item);
        self
    }

    /// Something the server does by itself when somebody clicks it.
    pub fn action(mut self, action: impl Into<ClickAction>) -> Self {
        self.actions.push(action.into());
        self
    }

    settings! {
        /// Whether the image of the skin has slim arms.
        slim: bool,
        /// Whether everybody sees it look at them, or at the closest player.
        look_at: LookAt,
        pose: Pose,
        /// From 0.0625 to 16.
        scale: f64,
        baby: bool,
        /// Only its name and what it wears can be seen.
        invisible: bool,
        /// Moves the name up or down.
        name_height: f64,
    }

    in_common!();
}

impl Hologram {
    pub fn new() -> Self {
        Self::default()
    }

    fn last(&mut self) -> &mut Page {
        if self.pages.is_empty() {
            self.pages.push(Page::default());
        }
        let last = self.pages.len() - 1;
        &mut self.pages[last]
    }

    /// Another line, below the last one.
    pub fn line(mut self, line: impl Into<Line>) -> Self {
        add(&mut self.last().lines, line.into());
        self
    }

    pub fn lines<L: Into<Line>>(self, lines: impl IntoIterator<Item = L>) -> Self {
        lines.into_iter().fold(self, |hologram, line| hologram.line(line))
    }

    /// Begin another page. Lines and actions go to the last one.
    pub fn page(mut self) -> Self {
        self.pages.push(Page::default());
        self
    }

    /// Something the server does by itself when somebody clicks the last page.
    pub fn action(mut self, action: impl Into<ClickAction>) -> Self {
        self.last().actions.push(action.into());
        self
    }

    /// `default` for the gray of Minecraft, `#rrggbb`, or `#aarrggbb` with its opacity in front.
    pub fn background(mut self, color: impl Into<String>) -> Self {
        self.background = Some(color.into());
        self
    }

    /// From 0 to 15. `None` for the light of the place.
    pub fn brightness(mut self, light: impl Into<Option<u8>>) -> Self {
        self.brightness = light.into();
        self
    }

    settings! {
        /// How it turns to who looks at it.
        billboard: Billboard,
        /// Of the letters.
        shadow: bool,
        /// Through blocks.
        see_through: bool,
        alignment: Alignment,
        /// From 0.1 to 20.
        scale: f64,
        /// Percent, from 10 to 100.
        opacity: u8,
        /// Longer lines are wrapped after so many pixels. 0 for never.
        line_width: u32,
        /// Which end is at its position.
        origin: Origin,
        /// Ticks between two looks at places such as `{ONLINE}`.
        update_interval: u32,
    }

    in_common!();
}

/// An NPC or a hologram. Since 1.4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Figure {
    Npc(Box<Npc>),
    Hologram(Box<Hologram>),
    /// Since 1.13.
    Rig(Box<crate::Rig>),
}

/// Since 1.4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FigureKind {
    Npc,
    Hologram,
    /// Since 1.13.
    Rig,
}

/// A kind of figure with its own type: [`Npc`], [`Hologram`] or [`Rig`](crate::Rig).
pub trait FigureType: Clone + Sized + 'static {
    const KIND: FigureKind;

    fn into_figure(self) -> Figure;

    fn of(figure: Figure) -> Option<Self>;
}

impl FigureType for Npc {
    const KIND: FigureKind = FigureKind::Npc;

    fn into_figure(self) -> Figure {
        Figure::Npc(Box::new(self))
    }

    fn of(figure: Figure) -> Option<Self> {
        if let Figure::Npc(npc) = figure { Some(*npc) } else { None }
    }
}

impl FigureType for Hologram {
    const KIND: FigureKind = FigureKind::Hologram;

    fn into_figure(self) -> Figure {
        Figure::Hologram(Box::new(self))
    }

    fn of(figure: Figure) -> Option<Self> {
        if let Figure::Hologram(hologram) = figure { Some(*hologram) } else { None }
    }
}

/// A saved figure in a list. Since 1.4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SavedFigure {
    /// No other of its kind has it in the same World.
    pub name: String,
    pub position: Position,
    /// The plugin that may change it. Without one, only people do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styled_text_becomes_a_line() {
        let more = Text::new(" <3").bold();
        let text = Text::new("Shop & more").gold().append(more).append(Text::new(" new").color("#ff8800"));
        assert_eq!(Line::from(text).text, r"&6Shop \& more&6&l \<3&#ff8800 new");
        assert_eq!(Line::from(Text::new("ICON: x")).text, "&rICON: x");
        assert_eq!(Line::escape("a\\b\n{NAME}"), r"a\\b \{NAME}");
    }

    #[test]
    fn actions_are_written_as_in_the_files() {
        let one = ClickDo::Command("help".into()).on(ClickOn::Right).needs("a.b").after(5);
        let json = serde_json::to_value(&one).unwrap();
        let same = serde_json::json!({"click": "right", "command": "help", "permission": "a.b", "delay": 5});
        assert_eq!(json, same);
        assert_eq!(serde_json::from_value::<ClickAction>(json).unwrap(), one);
        let next: ClickAction = serde_json::from_str(r#"{"next_page": ""}"#).unwrap();
        assert_eq!(next, ClickDo::NextPage(String::new()).into());
    }

    #[test]
    fn what_is_left_out_is_as_usual() {
        assert_eq!(serde_json::from_str::<Npc>("{}").unwrap(), Npc::player());
        assert_eq!(serde_json::from_str::<Hologram>("{}").unwrap(), Hologram::new());
        let two = Hologram::new().line("a\nb").page().line("c");
        assert_eq!(two.pages.iter().map(|p| p.lines.len()).collect::<Vec<_>>(), [2, 1]);
        let armed = Npc::new("zombie").equip(EquipmentSlot::MainHand, Item::new("stone_axe"));
        assert_eq!(serde_json::to_value(&armed).unwrap()["equipment"]["mainhand"]["id"], "stone_axe");
    }
}

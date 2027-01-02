//! Models made of parts that move: fish, pets, machines. Since 1.12.

use crate::{Billboard, Block, Figure, FigureKind, FigureType, Item, Text};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A model of items, blocks and texts that the server moves by itself. With a resource pack, an item can look like
/// anything.
///
/// Places are in blocks: x to its left, y up, z to where it looks. Turns are in degrees around x, y and z, and around the
/// middle of the part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Rig {
    pub parts: Vec<RigPart>,
    pub motions: BTreeMap<String, Motion>,
    /// The motion that goes on while no other one does.
    pub idle: Option<String>,
    pub scale: f32,
    /// Who is farther away gets nothing.
    pub view_distance: f64,
    /// Width and height of what can be clicked, from its place upwards.
    pub click: Option<[f32; 2]>,
    /// From 0 to 15, whatever light there is. `None` is that of the place.
    pub brightness: Option<u8>,
    /// Shines through walls in this color, such as `gold` or `#ff8800`.
    pub glowing: Option<String>,
}

impl Default for Rig {
    fn default() -> Self {
        Self {
            parts: Vec::new(),
            motions: BTreeMap::new(),
            idle: None,
            scale: 1.0,
            view_distance: 48.0,
            click: None,
            brightness: None,
            glowing: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RigPart {
    pub name: String,
    /// Goes along with this part, which has to come before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub shows: RigShows,
    #[serde(default)]
    pub pose: RigPose,
    /// How it turns to who looks.
    #[serde(default = "fixed")]
    pub billboard: Billboard,
}

fn fixed() -> Billboard {
    Billboard::Fixed
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RigShows {
    /// One block in size. What looks north in a model of a resource pack looks ahead here.
    Item(Item),
    Block(Block),
    Text(Text),
    /// Nothing, but other parts can go along with it.
    Nothing,
}

/// Where a part is, compared to its parent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct RigPose {
    pub at: [f32; 3],
    pub turn: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for RigPose {
    fn default() -> Self {
        Self { at: [0.0; 3], turn: [0.0; 3], scale: [1.0; 3] }
    }
}

/// Poses over time. Clients go smoothly from one to the next.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Motion {
    /// How long it takes. 20 are a second.
    pub ticks: u32,
    /// Whether it begins anew when it is over.
    pub repeat: bool,
    pub frames: Vec<Frame>,
}

/// How a part is at one moment, on top of its usual pose: places and turns are added, scales multiplied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Frame {
    pub tick: u32,
    pub part: String,
    pub pose: RigPose,
}

impl Motion {
    pub fn repeating(ticks: u32) -> Self {
        Self { ticks, repeat: true, frames: Vec::new() }
    }

    pub fn once(ticks: u32) -> Self {
        Self { ticks, repeat: false, frames: Vec::new() }
    }

    pub fn frame(mut self, tick: u32, part: &str, pose: RigPose) -> Self {
        self.frames.push(Frame { tick, part: part.into(), pose });
        self
    }

    /// A part turns to these degrees at a tick.
    pub fn turn(self, tick: u32, part: &str, turn: [f32; 3]) -> Self {
        self.frame(tick, part, RigPose { turn, ..RigPose::default() })
    }

    /// A part moves that far.
    pub fn shift(self, tick: u32, part: &str, at: [f32; 3]) -> Self {
        self.frame(tick, part, RigPose { at, ..RigPose::default() })
    }

    pub fn grow(self, tick: u32, part: &str, scale: f32) -> Self {
        self.frame(tick, part, RigPose { scale: [scale; 3], ..RigPose::default() })
    }
}

impl RigPart {
    fn new(name: &str, shows: RigShows) -> Self {
        Self { name: name.into(), parent: None, shows, pose: RigPose::default(), billboard: Billboard::Fixed }
    }

    pub fn item(name: &str, item: Item) -> Self {
        Self::new(name, RigShows::Item(item))
    }

    pub fn block(name: &str, block: impl Into<Block>) -> Self {
        Self::new(name, RigShows::Block(block.into()))
    }

    pub fn text(name: &str, text: impl Into<Text>) -> Self {
        Self::new(name, RigShows::Text(text.into())).billboard(Billboard::Center)
    }

    pub fn nothing(name: &str) -> Self {
        Self::new(name, RigShows::Nothing)
    }

    pub fn parent(self, part: &str) -> Self {
        Self { parent: Some(part.into()), ..self }
    }

    pub fn at(mut self, at: [f32; 3]) -> Self {
        self.pose.at = at;
        self
    }

    pub fn turn(mut self, turn: [f32; 3]) -> Self {
        self.pose.turn = turn;
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.pose.scale = [scale; 3];
        self
    }

    pub fn billboard(self, billboard: Billboard) -> Self {
        Self { billboard, ..self }
    }
}

impl Rig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn part(mut self, part: RigPart) -> Self {
        self.parts.push(part);
        self
    }

    pub fn motion(mut self, name: &str, motion: Motion) -> Self {
        self.motions.insert(name.into(), motion);
        self
    }

    pub fn idle(self, motion: &str) -> Self {
        Self { idle: Some(motion.into()), ..self }
    }

    pub fn scale(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    pub fn view_distance(self, view_distance: f64) -> Self {
        Self { view_distance, ..self }
    }

    pub fn clickable(self, width: f32, height: f32) -> Self {
        Self { click: Some([width, height]), ..self }
    }

    pub fn brightness(self, light: u8) -> Self {
        Self { brightness: Some(light), ..self }
    }

    pub fn glowing(self, color: &str) -> Self {
        Self { glowing: Some(color.into()), ..self }
    }
}

impl FigureType for Rig {
    const KIND: FigureKind = FigureKind::Rig;

    fn into_figure(self) -> Figure {
        Figure::Rig(Box::new(self))
    }

    fn of(figure: Figure) -> Option<Self> {
        if let Figure::Rig(rig) = figure { Some(*rig) } else { None }
    }
}

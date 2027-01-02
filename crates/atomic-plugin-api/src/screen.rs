//! What plugins put on the screen of a player beside text and menus.

use crate::{Item, Text};
use serde::{Deserialize, Serialize};

/// A bar at the top of the screen. Since 1.13.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BossBar {
    pub title: Text,
    /// How full it is, from 0 to 1.
    pub progress: f32,
    #[serde(default)]
    pub color: BarColor,
    /// Into how many pieces it is divided: 0, 6, 10, 12 or 20.
    #[serde(default)]
    pub notches: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BarColor {
    Pink,
    Blue,
    Red,
    Green,
    Yellow,
    Purple,
    #[default]
    White,
}

impl BossBar {
    pub fn new(title: impl Into<Text>, progress: f32) -> Self {
        Self { title: title.into(), progress, color: BarColor::White, notches: 0 }
    }

    pub fn color(self, color: BarColor) -> Self {
        Self { color, ..self }
    }

    pub fn notches(self, notches: u8) -> Self {
        Self { notches, ..self }
    }
}

/// A window with text, questions and buttons. Since 1.13.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Dialog {
    pub title: Text,
    #[serde(default)]
    pub body: Vec<DialogBody>,
    #[serde(default)]
    pub questions: Vec<Question>,
    /// At least one.
    pub buttons: Vec<DialogButton>,
    /// Buttons next to each other.
    #[serde(default = "two")]
    pub columns: u8,
    /// Whether Escape closes it.
    #[serde(default = "yes")]
    pub can_close: bool,
}

fn two() -> u8 {
    2
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DialogBody {
    /// `width` is in pixels, from 1 to 1024.
    Text { text: Text, width: u16 },
    /// An item, with its tooltip under the mouse.
    Item { item: Item, text: Option<Text> },
}

/// Something a player fills in. The answer has its name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Question {
    Text {
        name: String,
        label: Text,
        initial: String,
        max_length: u16,
        lines: u8,
    },
    Toggle {
        name: String,
        label: Text,
        initial: bool,
    },
    /// One of several: what the answer is, and what stands there.
    Choice {
        name: String,
        label: Text,
        options: Vec<(String, Text)>,
        initial: usize,
    },
    Slider {
        name: String,
        label: Text,
        from: f32,
        to: f32,
        step: f32,
        initial: f32,
    },
}

impl Question {
    pub fn name(&self) -> &str {
        match self {
            Self::Text { name, .. } | Self::Toggle { name, .. } | Self::Choice { name, .. } | Self::Slider { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DialogButton {
    pub label: Text,
    /// Shown under the mouse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<Text>,
    /// In pixels, from 1 to 1024.
    pub width: u16,
}

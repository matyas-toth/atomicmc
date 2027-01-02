//! Commands and their arguments. The server parses, checks and completes them from this description;
//! a handler only ever sees arguments that fit it.

use crate::{BlockPos, Dimension, Player};
use serde::{Deserialize, Serialize};

/// A command or a subcommand. It either has `subcommands`, or `args`; with subcommands it may also run
/// by itself without any argument.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct CommandSpec {
    /// Lower case, without the slash.
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    /// Who lacks it neither sees nor runs the command. It counts for the subcommands as well.
    pub permission: Option<String>,
    pub args: Vec<ArgSpec>,
    /// What [`Call::Command`](crate::Call::Command) names when this one is run.
    pub handler: Option<u32>,
    pub subcommands: Vec<CommandSpec>,
    /// What somebody types behind it is nobody's business: the log and other plugins only get to know the command, not
    /// its arguments. Counts for the subcommands as well. Since 1.8.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// The console may run it, too. Then the player is [`PlayerId::CONSOLE`](crate::PlayerId::CONSOLE). Counts for the
    /// subcommands as well. Since 1.12.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub console: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArgSpec {
    pub name: String,
    pub kind: ArgKind,
    /// May be left out. Only optional arguments can follow.
    #[serde(default)]
    pub optional: bool,
}

/// What may stand for an argument.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArgKind {
    Integer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<i64>,
    },
    Decimal {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
    },
    Boolean,
    /// One word, or several in quotes.
    Word,
    /// Everything up to the end of the line. Has to come last.
    Text,
    /// One of a fixed list of words.
    Choice { values: Vec<String> },
    /// One word the plugin proposes and checks itself.
    Dynamic { provider: u32 },
    /// Everything up to the end of the line, completed word by word by the plugin. Has to come last. The provider gets
    /// the word that is being typed as `input`, and the words before it as the last of `previous`. Since 1.3.
    Line { provider: u32 },
    /// Somebody who is in this Instance.
    Player,
    /// Anybody who has been on the Network, whether online or not.
    KnownPlayer,
    /// A Service or Instance the sender may go to.
    Destination,
    Item,
    Block,
    /// Three whole numbers, also relative ones such as `~ ~1 ~`.
    BlockPos,
    Dimension,
    /// Such as `90s`, `15m`, `12h`, `7d` or `1d12h`.
    Duration,
}

/// An argument as the handler gets it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ArgValue {
    Integer(i64),
    Decimal(f64),
    Boolean(bool),
    /// Of [`Word`](ArgKind::Word), [`Text`](ArgKind::Text), [`Choice`](ArgKind::Choice),
    /// [`Dynamic`](ArgKind::Dynamic), [`Line`](ArgKind::Line), [`Destination`](ArgKind::Destination), [`Item`](ArgKind::Item) and
    /// [`Block`](ArgKind::Block).
    Text(String),
    /// Of [`Player`](ArgKind::Player) and [`KnownPlayer`](ArgKind::KnownPlayer).
    Player(Player),
    BlockPos(BlockPos),
    Dimension(Dimension),
    Seconds(u64),
}

/// What could be typed next.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Suggestion {
    pub value: String,
    /// Shown next to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
}

impl From<String> for Suggestion {
    fn from(value: String) -> Self {
        Self { value, tooltip: None }
    }
}

impl From<&str> for Suggestion {
    fn from(value: &str) -> Self {
        value.to_string().into()
    }
}

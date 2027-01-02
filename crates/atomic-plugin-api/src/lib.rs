//! What AtomicMC and a plugin say to each other. The server and the SDK share these types; they are
//! written as JSON, so a plugin in any language can speak them. `docs/sdk/abi.md` describes how the
//! messages travel, and `docs/sdk/schema` has the JSON Schema of each published version.
//!
//! Changing anything here changes the SDK: update `docs/sdk` in the same commit. Fields, variants and
//! operations may be added within an [`ABI`]; removing or changing one needs a new number.

mod command;
mod edit;
mod event;
mod figure;
mod host;
mod rig;
mod screen;
mod types;

pub use command::*;
pub use edit::*;
pub use event::*;
pub use figure::*;
pub use host::*;
pub use rig::*;
pub use screen::*;
pub use types::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Version of the message format. A server runs plugins of this one and of those it still knows.
pub const ABI: i32 = 1;

/// Version of the plugin interface, as `docs/sdk/changelog.md` describes it. The first number is [`ABI`]; the second
/// goes up when something is added after a release. `docs/sdk/schema` keeps the schema of each version.
pub const VERSION: &str = "1.13";

/// What the server asks of a plugin.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Call {
    /// The first message to every copy of a plugin. Answered with a [`Registration`].
    Setup(Setup),
    /// Something is about to happen, or did. Answered with an [`EventReply`].
    Event { phase: Phase, event: Event },
    /// Somebody ran a command. `handler` is the number the plugin gave it.
    Command { handler: u32, player: Player, args: Vec<Option<ArgValue>> },
    /// Somebody is typing a [`ArgKind::Dynamic`] argument. Answered with a list of [`Suggestion`]s.
    Suggest { provider: u32, player: Player, input: String, previous: Vec<Option<ArgValue>> },
    /// An operation that takes a while is done: a transfer, a timer, a job or a message.
    Complete { op: u64, result: Result<serde_json::Value, Error> },
    /// A repeating timer of the registration is due.
    Timer { id: u32 },
    /// Work for a background copy of the plugin. Answered with the output of the job.
    Job { name: String, input: serde_json::Value },
    /// Another plugin calls something this one exports. Answered with the result.
    Export { name: String, caller: Caller, input: serde_json::Value },
    /// Somebody goes to a Service that is routed by this plugin. Answered with the name of one of its Instances, or null.
    /// Since 1.5.
    Route { name: String, ask: Route },
    /// Somebody wants to come onto the server. Answered with an [`Admission`]. Only for a plugin whose registration says
    /// `logins`, and always asked of the same background copy while the server has the same plugins. Since 1.11.
    Login(Login),
    /// A copy of this plugin in another Instance sent something. Answered with the reply.
    Message { topic: String, from: String, payload: serde_json::Value },
    /// Somebody clicked in a menu of this plugin.
    MenuClick { menu: u64, player: Player, slot: u16, click: Click },
    /// A menu is gone from the player's screen.
    MenuClosed { menu: u64, player: PlayerId },
    /// Somebody clicked a figure this plugin shows, after [`Request::WatchFigure`]. `page` counts from 1. Since 1.4.
    FigureClick { figure: u64, player: Player, click: Click, page: u32 },
    /// A figure this plugin showed is gone, because its time is over or its World was deleted. Since 1.4.
    FigureGone { figure: u64 },
    /// Somebody went into a zone this plugin watches, or out of it, after [`Request::WatchZone`]. Since 1.8.
    ZoneCrossed { zone: u64, player: Player, inside: bool },
    /// Somebody pressed a button of a dialog of this plugin. `values` has an answer for each question, by its name: text,
    /// true or false, or a number. Since 1.13.
    DialogAnswer { dialog: u64, player: Player, button: u32, values: BTreeMap<String, serde_json::Value> },
    /// Nobody can answer a dialog of this plugin any more: the player left the Instance, or has something else open.
    /// Clients do not tell when somebody closes one with Escape. Since 1.13.
    DialogGone { dialog: u64 },
    /// The Instance falls asleep, the server stops, or a new version of the plugin takes over.
    Stop,
}

/// What a copy of a plugin knows about where it runs.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Setup {
    /// Name of the plugin in the configuration.
    pub plugin: String,
    pub scope: Scope,
    pub instance: InstanceName,
    /// `[plugin.<name>.config]`
    pub config: serde_json::Value,
    /// Whether this copy runs in the background and cannot touch the world.
    pub background: bool,
}

/// What a plugin wants to do and hear.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Registration {
    /// Version of the plugin.
    pub version: String,
    /// The SDK it was built with, for diagnostics.
    pub sdk: String,
    pub commands: Vec<CommandSpec>,
    pub events: Vec<Subscription>,
    pub permissions: Vec<PermissionSpec>,
    pub timers: Vec<TimerSpec>,
    /// Names of the jobs that run in the background.
    pub jobs: Vec<String>,
    /// What other plugins may call.
    pub exports: Vec<String>,
    /// Topics this plugin listens to from its copies in other Instances.
    pub topics: Vec<String>,
    /// Names of the routers a `service.toml` can use as `handler = "plugin/router"`. Since 1.5.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub routers: Vec<String>,
    /// Nobody in this Instance has any commands but those of this plugin, nor any permission. Since 1.8.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub only_commands: bool,
    /// This plugin decides who may come onto the server. Since 1.11.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub logins: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Subscription {
    pub event: EventKind,
    pub phase: Phase,
}

/// A permission the plugin asks for, and who has it while no rule says otherwise.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PermissionSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default: Access,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Everyone,
    /// Only who gets it from a rank or a rule; `admin` has everything.
    #[default]
    Granted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TimerSpec {
    pub id: u32,
    pub ticks: u32,
}

/// The plugin that calls an export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Caller {
    pub plugin: String,
    pub scope: Scope,
    /// Address of the Instance the call comes from.
    pub instance: String,
}

/// What went wrong, for the program and for people.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The player left, the menu closed, or nothing has that name.
    Gone,
    /// The plugin was not given access to this.
    Forbidden,
    /// An argument makes no sense.
    Invalid,
    /// Not possible from here, such as touching the world in a background job.
    Unavailable,
    /// Too much is going on already. Try again later.
    Busy,
    /// Stored data changed in the meantime.
    Conflict,
    /// A plugin gave this error.
    Failed,
    /// The server does not know this operation: it is older than the plugin.
    #[serde(other)]
    Unsupported,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    /// An error of a plugin, with a message for people.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Failed, message)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// So that `?` takes any error along. `Error` is no `std::error::Error` itself because of this.
impl<E: std::error::Error> From<E> for Error {
    fn from(error: E) -> Self {
        Self::new(ErrorCode::Failed, error.to_string())
    }
}

/// Free-form values with a name.
pub type Data = BTreeMap<String, String>;

#[cfg(feature = "schema")]
pub mod schema {
    //! The machine-readable form of this crate.

    /// JSON Schemas of what crosses the border between server and plugin.
    pub fn all() -> serde_json::Value {
        serde_json::json!({
            "abi": super::ABI,
            "server_to_plugin": schemars::schema_for!(super::Call),
            "registration": schemars::schema_for!(super::Registration),
            "event_reply": schemars::schema_for!(super::EventReply),
            "suggestions": schemars::schema_for!(Vec<super::Suggestion>),
            "plugin_to_server": schemars::schema_for!(super::Request),
            "error": schemars::schema_for!(super::Error),
        })
    }
}

#[cfg(all(test, feature = "schema"))]
mod tests {
    use std::path::Path;

    /// The documentation has to say what the code does. After a change, run this once with `ATOMIC_UPDATE_DOCS=1`,
    /// and describe the change in `docs/sdk/changelog.md`. If the version was released already, raise it first: the
    /// files of released versions stay as they are.
    #[test]
    fn the_documentation_has_this_version() {
        let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/sdk");
        let file = docs.join(format!("schema/{}.json", super::VERSION));
        let now = serde_json::to_string_pretty(&super::schema::all()).unwrap() + "\n";
        if std::env::var_os("ATOMIC_UPDATE_DOCS").is_some() {
            std::fs::create_dir_all(docs.join("schema")).unwrap();
            std::fs::write(&file, &now).unwrap();
        }
        let written = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        assert!(written == now, "{} is not up to date. See the comment of this test", file.display());
        let changelog = std::fs::read_to_string(docs.join("changelog.md")).unwrap();
        assert!(changelog.contains(&format!("## {}", super::VERSION)), "docs/sdk/changelog.md has no entry for {}", super::VERSION);
        assert!(super::VERSION.starts_with(&format!("{}.", super::ABI)));
    }
}

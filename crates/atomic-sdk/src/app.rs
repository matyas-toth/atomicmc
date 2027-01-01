use crate::commands::Command;
use crate::events::{Before, CanBefore, HasAfter};
use crate::rt::{ask, handlers};
use crate::tasks::Operation;
use crate::{Error, Result};
use atomic_plugin_api::{
    Access, Caller, EventReply, InstanceName, PermissionSpec, Phase, Registration, Request, Scope, Setup, Subscription,
    TimerSpec,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::rc::Rc;

/// What a plugin registers during its setup. The server runs the setup once for every Instance the plugin
/// reaches, each time that Instance wakes up.
pub struct App {
    setup: Setup,
    pub(crate) registration: Registration,
}

impl App {
    pub(crate) fn new(setup: Setup, version: &str) -> Self {
        let registration = Registration {
            version: version.into(),
            sdk: format!("rust {}", atomic_plugin_api::VERSION),
            ..Registration::default()
        };
        Self { setup, registration }
    }

    /// `[plugin.<name>.config]` from the configuration file, in a type of the plugin. Give the type
    /// `#[serde(default, deny_unknown_fields)]`, and a typo in the file stops the start with a clear message.
    pub fn config<T: DeserializeOwned>(&self) -> Result<T> {
        T::deserialize(&self.setup.config).map_err(|e| {
            Error::new(crate::ErrorCode::Invalid, format!("[plugin.{}.config]: {e}", self.setup.plugin))
        })
    }

    /// The name of the plugin in the configuration.
    pub fn name(&self) -> &str {
        &self.setup.plugin
    }

    /// Where the plugin is installed.
    pub fn scope(&self) -> Scope {
        self.setup.scope
    }

    /// The Instance this copy runs in.
    pub fn instance(&self) -> &InstanceName {
        &self.setup.instance
    }

    /// Whether this copy only exists for a background job. Its handlers never run.
    pub fn in_background(&self) -> bool {
        self.setup.background
    }

    /// Tell the server about a permission, so that it completes the name and knows who has it by default.
    pub fn permission(&mut self, name: &str, description: &str, default: Access) {
        self.registration.permissions.push(PermissionSpec {
            name: name.into(),
            description: description.into(),
            default,
        });
    }

    /// Begin a command. It exists once [`Command::run`] or [`Command::group`] is called.
    pub fn command(&mut self, name: &str) -> Command<'_, ()> {
        Command::begin(&mut self.registration.commands, name)
    }

    /// In the Instance of this copy, leave nobody any command but those of this plugin: neither vanilla ones, nor those
    /// of the server and of other plugins. Nobody has a permission there either, whatever their rank. For a place where
    /// it is not known yet who somebody is. Since 1.8.
    pub fn only_commands(&mut self) {
        self.registration.only_commands = true;
    }

    /// Hear of something before it happens. The handler can deny it.
    pub fn before<E: CanBefore>(&mut self, handler: impl Fn(&mut Before<E>) + 'static) {
        self.subscribe(Subscription { event: E::KIND, phase: Phase::Before });
        let run = move |event| {
            let Some(event) = E::of(event) else { return EventReply::default() };
            let mut before = Before::new(event);
            handler(&mut before);
            before.reply()
        };
        handlers(|h| h.before.push((E::KIND, Rc::new(run))));
    }

    /// Hear of something that happened.
    pub fn after<E: HasAfter>(&mut self, handler: impl Fn(&E) + 'static) {
        self.subscribe(Subscription { event: E::KIND, phase: Phase::After });
        let run = move |event| {
            if let Some(event) = E::of(event) {
                handler(&event);
            }
        };
        handlers(|h| h.after.push((E::KIND, Rc::new(run))));
    }

    fn subscribe(&mut self, to: Subscription) {
        if !self.registration.events.contains(&to) {
            self.registration.events.push(to);
        }
    }

    /// Do something again and again while the Instance is awake. 20 ticks are a second.
    pub fn every(&mut self, ticks: u32, handler: impl Fn() + 'static) {
        let id = handlers(|h| {
            h.timers.push(Rc::new(handler));
            h.timers.len() as u32 - 1
        });
        self.registration.timers.push(TimerSpec { id, ticks: ticks.max(1) });
    }

    /// Work that may take long and runs in the background, away from the game. It runs in a fresh copy of the
    /// plugin: it does not see what the plugin keeps in memory and cannot touch the world. It gets its input,
    /// and can use [`server::snapshot`](crate::server::snapshot), [`storage`](crate::storage) and exports of
    /// other plugins.
    pub fn job<I, O>(&mut self, name: &str, work: impl Fn(I) -> Result<O> + 'static) -> Job<I, O>
    where
        I: Serialize + DeserializeOwned + 'static,
        O: Serialize + DeserializeOwned + 'static,
    {
        let run = move |input| Ok(serde_json::to_value(work(serde_json::from_value(input)?)?)?);
        handlers(|h| h.jobs.insert(name.into(), Rc::new(run)));
        self.registration.jobs.push(name.into());
        Job { name: name.into(), types: PhantomData }
    }

    /// Let other plugins call this. They can do so where this plugin reaches: a plugin of the Network from
    /// everywhere, one of an Instance only from there.
    pub fn export<I, O>(&mut self, export: &Export<I, O>, answer: impl Fn(&Caller, I) -> Result<O> + 'static)
    where
        I: Serialize + DeserializeOwned + 'static,
        O: Serialize + DeserializeOwned + 'static,
    {
        let run = move |caller: &Caller, input| {
            let input = serde_json::from_value(input)
                .map_err(|e| Error::new(crate::ErrorCode::Invalid, format!("The input does not fit: {e}")))?;
            Ok(serde_json::to_value(answer(caller, input)?)?)
        };
        handlers(|h| h.exports.insert(export.name.into(), Rc::new(run)));
        self.registration.exports.push(export.name.into());
    }

    /// Choose the Instance for everybody who goes to a Service, whose `service.toml` says so:
    ///
    /// ```toml
    /// routing = "plugin"
    /// handler = "bedwars/arena"
    /// ```
    ///
    /// The handler gives back the name of an Instance of that Service, or `None` when there is no place right now. Like a
    /// [`job`](Self::job) it runs in a fresh copy of the plugin in the background, because the Service may have no
    /// Instance yet. So it cannot touch the world, but it can look at [`network::instances`](crate::network::instances),
    /// use the [`storage`](crate::storage), and make an Instance with
    /// [`instances::create_now`](crate::instances::create_now). Somebody is waiting: it is stopped after ten seconds.
    /// Since 1.5.
    pub fn router(&mut self, name: &str, choose: impl Fn(&crate::Route) -> Result<Option<String>> + 'static) {
        handlers(|h| h.routers.insert(name.into(), Rc::new(choose)));
        self.registration.routers.push(name.into());
    }

    /// Decide who may come onto the server, before any Instance wakes up for them. Somebody waits, so be quick: after a
    /// second they are refused, as they are when the handler fails or crashes.
    ///
    /// It runs in a copy of its own in the background, which cannot touch the world. That copy stays as long as the
    /// server has the same plugins and is asked about everybody, one after the other, so it can remember things in its
    /// own variables. What other copies have to know belongs into [`memory`](crate::memory) or
    /// [`storage`](crate::storage). Only for plugins that reach the Service people join. Since 1.11.
    ///
    /// ```
    /// # use atomic_sdk::prelude::*;
    /// # fn setup(app: &mut App) -> Result<()> {
    /// app.login(|login| {
    ///     if storage::get::<bool>("closed")?.unwrap_or(false) && !login.verified {
    ///         return Ok(Admission::refuse("Only for those who bought the game right now"));
    ///     }
    ///     Ok(Admission::welcome())
    /// });
    /// # Ok(())
    /// # }
    /// ```
    pub fn login(&mut self, decide: impl Fn(&crate::Login) -> Result<crate::Admission> + 'static) {
        handlers(|h| h.login = Some(Rc::new(decide)));
        self.registration.logins = true;
    }

    /// Answer what [`network::send`](crate::network::send) sends from the copies of this plugin in other
    /// Instances. The handler gets the address of the sender and the payload.
    pub fn on_message<T, R>(&mut self, topic: &str, answer: impl Fn(&str, T) -> Result<R> + 'static)
    where
        T: DeserializeOwned + 'static,
        R: Serialize + 'static,
    {
        let run = move |from: &str, payload| Ok(serde_json::to_value(answer(from, serde_json::from_value(payload)?)?)?);
        handlers(|h| h.topics.insert(topic.into(), Rc::new(run)));
        self.registration.topics.push(topic.into());
    }

    /// The last chance to put something into the storage: the Instance falls asleep, the server stops, or the
    /// plugin is loaded anew. It does not run after a crash.
    pub fn on_stop(&mut self, handler: impl Fn() + 'static) {
        handlers(|h| h.stop.push(Rc::new(handler)));
    }
}

/// Work for the background, from [`App::job`].
pub struct Job<I, O> {
    name: String,
    types: PhantomData<fn(I) -> O>,
}

impl<I, O> Clone for Job<I, O> {
    fn clone(&self) -> Self {
        Self { name: self.name.clone(), types: PhantomData }
    }
}

impl<I: Serialize, O: DeserializeOwned> Job<I, O> {
    /// Hand it over. The result arrives in a later tick; `.await` it in [`spawn`](crate::spawn). Fails with
    /// [`Busy`](crate::ErrorCode::Busy) when too many jobs of the plugin wait already.
    pub fn run(&self, input: I) -> Operation<O> {
        let input = match serde_json::to_value(input) {
            Ok(input) => input,
            Err(e) => return Operation::failed(e.into()),
        };
        Operation::start(&Request::RunJob { name: self.name.clone(), input })
    }
}

/// Something a plugin offers to others. Put it as a constant into a crate both of them use, together with the
/// types of its input and output:
///
/// ```
/// use atomic_sdk::prelude::*;
///
/// #[derive(Serialize, Deserialize)]
/// pub struct Withdraw { pub player: PlayerId, pub amount: u64 }
///
/// /// Gives back the new balance.
/// pub const WITHDRAW: Export<Withdraw, u64> = Export::new("economy", "withdraw");
/// ```
pub struct Export<I, O> {
    pub plugin: &'static str,
    pub name: &'static str,
    types: PhantomData<fn(I) -> O>,
}

impl<I, O> Export<I, O> {
    /// The name the other plugin has in the configuration, and the name of what it exports.
    pub const fn new(plugin: &'static str, name: &'static str) -> Self {
        Self { plugin, name, types: PhantomData }
    }
}

impl<I: Serialize, O: DeserializeOwned> Export<I, O> {
    /// Ask the other plugin, and get its answer at once.
    pub fn call(&self, input: &I) -> Result<O> {
        ask(&Request::CallExport {
            plugin: self.plugin.into(),
            name: self.name.into(),
            input: serde_json::to_value(input)?,
        })
    }
}

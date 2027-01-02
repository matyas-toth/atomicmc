//! Takes messages from the server apart and calls the handlers of the plugin.

use crate::app::App;
use crate::menu::MenuClick;
use crate::{Error, Result, tasks};
use atomic_plugin_api::{
    ArgValue, Call, Caller, ErrorCode, Event, EventKind, EventReply, Level, Phase, Player, Request, Suggestion,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

type Args = Vec<Option<ArgValue>>;
pub(crate) type Provider = Rc<dyn Fn(&Player, &str, &Args) -> Result<Vec<Suggestion>>>;

/// The handlers of a plugin.
#[derive(Default)]
pub(crate) struct Handlers {
    pub commands: Vec<Rc<dyn Fn(Player, Args) -> Result<()>>>,
    pub providers: Vec<Provider>,
    pub before: Vec<(EventKind, Rc<dyn Fn(Event) -> EventReply>)>,
    pub after: Vec<(EventKind, Rc<dyn Fn(Event)>)>,
    pub timers: Vec<Rc<dyn Fn()>>,
    pub jobs: BTreeMap<String, Rc<dyn Fn(Value) -> Result<Value>>>,
    pub exports: BTreeMap<String, Rc<dyn Fn(&Caller, Value) -> Result<Value>>>,
    pub topics: BTreeMap<String, Rc<dyn Fn(&str, Value) -> Result<Value>>>,
    pub routers: BTreeMap<String, Rc<dyn Fn(&crate::Route) -> Result<Option<String>>>>,
    pub login: Option<Rc<dyn Fn(&crate::Login) -> Result<crate::Admission>>>,
    pub menus: BTreeMap<u64, MenuHandlers>,
    pub figures: BTreeMap<u64, Rc<dyn Fn(Player, atomic_plugin_api::Click, u32)>>,
    pub zones: BTreeMap<u64, ZoneHandlers>,
    /// Each player has one dialog at most: its number, and what its buttons do.
    pub dialogs: BTreeMap<crate::PlayerId, (u64, Vec<crate::dialog::Pressed>)>,
    pub stop: Vec<Rc<dyn Fn()>>,
}

#[derive(Clone, Default)]
pub(crate) struct ZoneHandlers {
    pub entered: Option<Rc<dyn Fn(&Player)>>,
    pub left: Option<Rc<dyn Fn(&Player)>>,
}

#[derive(Clone, Default)]
pub(crate) struct MenuHandlers {
    pub slots: BTreeMap<u16, Rc<dyn Fn(&MenuClick)>>,
    pub closed: Option<Rc<dyn Fn(crate::PlayerId)>>,
}

thread_local! {
    static HANDLERS: RefCell<Handlers> = RefCell::default();
}

/// Handlers may add others (a menu opens another one), so nothing stays borrowed while one runs.
pub(crate) fn handlers<R>(f: impl FnOnce(&mut Handlers) -> R) -> R {
    HANDLERS.with(|h| f(&mut h.borrow_mut()))
}

#[cfg(target_arch = "wasm32")]
mod border {
    #[link(wasm_import_module = "atomic")]
    unsafe extern "C" {
        /// Takes a request, gives an answer in memory from [`super::alloc`]: the address in the upper
        /// half, the length in the lower.
        fn call(request: *const u8, len: usize) -> u64;
    }

    pub fn ask(request: &[u8]) -> Vec<u8> {
        unsafe {
            let answer = call(request.as_ptr(), request.len());
            super::take((answer >> 32) as usize as *mut u8, answer as u32 as usize)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod border {
    pub fn ask(_: &[u8]) -> Vec<u8> {
        br#"{"Err":{"code":"unavailable","message":"There is no server here. Test plugins with atomic-test."}}"#.to_vec()
    }
}

pub(crate) fn ask<T: DeserializeOwned>(request: &Request) -> Result<T> {
    let request = serde_json::to_vec(request)?;
    serde_json::from_slice::<Result<T>>(&border::ask(&request))?
}

/// For requests that can only fail when the player is gone, which hardly any plugin cares about, or by a mistake of the
/// plugin. That is in the log then, but only once, because it may happen in every tick.
pub(crate) fn tell(request: &Request) {
    thread_local! {
        static KNOWN: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    }
    let Err(e) = ask::<Value>(request) else { return };
    if e.code == ErrorCode::Invalid && KNOWN.with_borrow_mut(|k| k.len() < 100 && k.insert(e.message.clone())) {
        let _: Result<Value> = ask(&Request::Log { level: Level::Warn, message: format!("Nothing changed. {e}") });
    }
}

pub fn alloc(len: usize) -> *mut u8 {
    let mut memory = Vec::<u8>::with_capacity(len.max(1));
    let address = memory.as_mut_ptr();
    std::mem::forget(memory);
    address
}

/// # Safety
/// The memory comes from [`alloc`] with the same length, is filled, and is given away.
unsafe fn take(address: *mut u8, len: usize) -> Vec<u8> {
    unsafe { Vec::from_raw_parts(address, len, len.max(1)) }
}

/// # Safety
/// `message` comes from [`alloc`] with this length, filled by the server, which forgets about it.
pub unsafe fn handle(message: *mut u8, len: usize, setup: fn(&mut App) -> Result<()>, version: &str) -> u64 {
    thread_local! {
        /// The answer stays here until the next message.
        static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    let message = unsafe { take(message, len) };
    let answer = serde_json::from_slice(&message).map_err(Error::from).and_then(|call| answer(call, setup, version));
    let answer = serde_json::to_vec(&answer).unwrap_or_default();
    ANSWER.with(|a| {
        *a.borrow_mut() = answer;
        let a = a.borrow();
        (a.as_ptr() as usize as u64) << 32 | a.len() as u64
    })
}

fn answer(call: Call, setup: fn(&mut App) -> Result<()>, version: &str) -> Result<Value> {
    let nothing = Ok(Value::Null);
    match call {
        Call::Setup(at) => {
            std::panic::set_hook(Box::new(|panic| crate::error!("{panic}")));
            let mut app = App::new(at, version);
            setup(&mut app)?;
            // Nothing is waited for in the background, so there a task that repeats something would never end.
            if !app.in_background() {
                tasks::run();
            }
            Ok(serde_json::to_value(app.registration)?)
        }
        Call::Event { phase: Phase::Before, event } => {
            let kind = event.kind();
            let list: Vec<_> = handlers(|h| h.before.iter().filter(|b| b.0 == kind).map(|b| b.1.clone()).collect());
            let mut reply = EventReply::default();
            let mut event = event;
            for handler in list {
                let r = handler(event.clone());
                if r.deny {
                    reply = r;
                    break;
                }
                if let Some(changed) = r.event {
                    event = changed.clone();
                    reply.event = Some(changed);
                }
            }
            tasks::run();
            Ok(serde_json::to_value(reply)?)
        }
        Call::Event { phase: Phase::After, event } => {
            let kind = event.kind();
            let list: Vec<_> = handlers(|h| h.after.iter().filter(|b| b.0 == kind).map(|b| b.1.clone()).collect());
            list.iter().for_each(|handler| handler(event.clone()));
            tasks::run();
            nothing
        }
        Call::Command { handler, player, args } => {
            let Some(run) = handlers(|h| h.commands.get(handler as usize).cloned()) else { return nothing };
            run(player, args)?;
            tasks::run();
            nothing
        }
        Call::Suggest { provider, player, input, previous } => {
            let Some(suggest) = handlers(|h| h.providers.get(provider as usize).cloned()) else { return nothing };
            Ok(serde_json::to_value(suggest(&player, &input, &previous)?)?)
        }
        Call::Complete { op, result } => {
            tasks::complete(op, result);
            tasks::run();
            nothing
        }
        Call::Timer { id } => {
            if let Some(run) = handlers(|h| h.timers.get(id as usize).cloned()) {
                run();
                tasks::run();
            }
            nothing
        }
        Call::Job { name, input } => match handlers(|h| h.jobs.get(&name).cloned()) {
            Some(job) => job(input),
            None => crate::fail(format!("There is no job {name}")),
        },
        Call::Export { name, caller, input } => match handlers(|h| h.exports.get(&name).cloned()) {
            Some(export) => {
                let result = export(&caller, input);
                tasks::run();
                result
            }
            None => crate::fail(format!("There is no export {name}")),
        },
        Call::Route { name, ask } => match handlers(|h| h.routers.get(&name).cloned()) {
            Some(choose) => Ok(serde_json::to_value(choose(&ask)?)?),
            None => crate::fail(format!("There is no router {name}")),
        },
        Call::Login(login) => match handlers(|h| h.login.clone()) {
            Some(decide) => Ok(serde_json::to_value(decide(&login)?)?),
            None => crate::fail("This plugin does not decide about logins"),
        },
        Call::Message { topic, from, payload } => match handlers(|h| h.topics.get(&topic).cloned()) {
            Some(hear) => {
                let result = hear(&from, payload);
                tasks::run();
                result
            }
            None => crate::fail(format!("Nobody listens to {topic}")),
        },
        Call::MenuClick { menu, player, slot, click } => {
            if let Some(run) = handlers(|h| h.menus.get(&menu).and_then(|m| m.slots.get(&slot).cloned())) {
                run(&MenuClick { menu: crate::OpenMenu { id: menu }, player, slot, click });
                tasks::run();
            }
            nothing
        }
        Call::MenuClosed { menu, player } => {
            if let Some(closed) = handlers(|h| h.menus.remove(&menu)).and_then(|m| m.closed) {
                closed(player);
                tasks::run();
            }
            nothing
        }
        Call::FigureClick { figure, player, click, page } => {
            if let Some(run) = handlers(|h| h.figures.get(&figure).cloned()) {
                run(player, click, page);
                tasks::run();
            }
            nothing
        }
        Call::FigureGone { figure } => {
            handlers(|h| h.figures.remove(&figure));
            nothing
        }
        Call::ZoneCrossed { zone, player, inside } => {
            let run = handlers(|h| h.zones.get(&zone).and_then(|z| if inside { z.entered.clone() } else { z.left.clone() }));
            if let Some(run) = run {
                run(&player);
                tasks::run();
            }
            nothing
        }
        Call::DialogAnswer { dialog, player, button, values } => {
            let pressed = handlers(|h| h.dialogs.get(&player.id).filter(|d| d.0 == dialog).and_then(|d| d.1.get(button as usize).cloned()));
            if let Some(pressed) = pressed {
                handlers(|h| h.dialogs.remove(&player.id));
                pressed(&crate::Answer { player, values });
                tasks::run();
            }
            nothing
        }
        Call::DialogGone { dialog } => {
            handlers(|h| h.dialogs.retain(|_, d| d.0 != dialog));
            nothing
        }
        Call::Stop => {
            let list = handlers(|h| h.stop.clone());
            list.iter().for_each(|stop| stop());
            nothing
        }
    }
}

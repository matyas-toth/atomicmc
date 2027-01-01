//! Who may come onto the server: plugins with `app.login` decide, before an Instance wakes up for anybody.
//!
//! One thread asks them, in copies that stay as long as the plugins do. Under an attack there are thousands of logins in
//! a second, far too many for a fresh copy each, and a plugin that looks for an attack has to remember the last ones.

use super::background::{Bench, nowhere};
use super::{Frozen, Map};
use crate::layout::Layout;
use crate::permissions::Place;
use atomic_plugin_api::{Admission, Call, Login};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// For all plugins together. The client shows a loading screen meanwhile, and everybody behind waits as well.
const LIMIT: Duration = Duration::from_secs(1);
/// Logins that can wait for an answer. Whoever comes after them is refused without one.
const WAITING: usize = 1024;

struct Knock {
    layout: Arc<Layout>,
    login: Login,
    answer: oneshot::Sender<Admission>,
}

/// The thread that asks. It begins with the first login a plugin wants to know of.
#[derive(Default)]
pub struct Door(OnceLock<SyncSender<Knock>>);

/// Where the copies believe to be: in the entry Service, but in none of its Instances. A server without a Network has
/// only one Instance, and its plugins may be installed on that.
pub(super) fn place(network: bool, map: &Map) -> Place {
    match map.places.first() {
        Some(only) if !network => Place::clone(only),
        _ => nowhere(&map.structure.entry_service),
    }
}

impl Layout {
    /// Whether any plugin wants to know who logs in.
    pub(crate) fn asks_at_the_door(&self) -> bool {
        self.plugins.set.read().logins.get().is_some_and(|l| !l.is_empty())
    }

    pub(crate) async fn admit(self: &Arc<Self>, login: Login) -> Admission {
        let door = self.plugins.door.0.get_or_init(|| {
            let (knock, knocks) = sync_channel(WAITING);
            std::thread::Builder::new().name("atomic-door".into()).spawn(move || keep(&knocks)).expect("failed to spawn a thread");
            knock
        });
        let (answer, answered) = oneshot::channel();
        if door.try_send(Knock { layout: self.clone(), login, answer }).is_err() {
            return Admission::refuse("Too many players are joining right now. Try again in a moment");
        }
        answered.await.unwrap_or_else(|_| closed())
    }
}

fn closed() -> Admission {
    Admission::refuse("The server cannot let you in right now. Try again in a moment")
}

fn keep(knocks: &Receiver<Knock>) {
    let Ok(mut knock) = knocks.recv() else { return };
    loop {
        // As long as the plugins stay the same.
        let layout = knock.layout.clone();
        let (set, place) = (layout.plugins.set(), place(layout.network, &layout.map()));
        let mut bench = Bench::new(&layout, &set, &place, Frozen::default());
        loop {
            // Whoever hung up while they waited needs no answer.
            if !knock.answer.is_closed() {
                let answer = ask(&mut bench, set.logins.get().map_or(&[], Vec::as_slice), &knock.login, &set);
                let _ = knock.answer.send(answer);
            }
            // Only the thread itself still has the server when that stopped.
            knock = loop {
                match knocks.recv_timeout(Duration::from_secs(1)) {
                    Ok(next) => break next,
                    Err(RecvTimeoutError::Timeout) if Arc::strong_count(&layout) > 1 => {}
                    Err(_) => return,
                }
            };
            if !Arc::ptr_eq(&knock.layout, &layout) || layout.plugins.number() != set.number || self::place(layout.network, &layout.map()) != place {
                break;
            }
        }
    }
}

/// The first plugin that refuses somebody or sends them somewhere decides that.
fn ask(bench: &mut Bench, plugins: &[usize], login: &Login, set: &super::Set) -> Admission {
    bench.until = Instant::now() + LIMIT;
    let mut all = Admission::welcome();
    for &index in plugins {
        let answer = bench.call(index, &Call::Login(login.clone())).and_then(|a| Ok(serde_json::from_value::<Admission>(a)?));
        bench.sweep();
        match answer {
            Ok(Admission { refuse: Some(why), .. }) => return Admission::refuse(why),
            Ok(one) => {
                all.first |= one.first;
                all.to = all.to.or(one.to);
            }
            Err(e) => {
                tracing::error!("[{}] {} was refused, because the plugin failed: {e}", set.plugins[index].config.name, login.player.name);
                return closed();
            }
        }
    }
    all
}

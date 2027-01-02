//! Where everybody comes first. They hang in the air, see nobody, and can do nothing but log in or register.

use crate::Here;
use crate::account;
use crate::words::{tr, tr_with};
use atomic_sdk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Somebody who is not logged in yet.
struct Guest {
    connection: u64,
    registered: bool,
    /// Seconds until they have to leave.
    left: u32,
    attempts: u32,
    /// A password is being checked.
    busy: bool,
    /// They are logged in and only wait for their place.
    passed: bool,
    /// What went wrong, and for how many seconds it is still shown.
    note: Option<(String, u32)>,
}

thread_local! {
    static GUESTS: RefCell<BTreeMap<PlayerId, Guest>> = RefCell::default();
}

fn with<R>(player: &Player, look: impl FnOnce(&mut Guest) -> R) -> Option<R> {
    GUESTS.with_borrow_mut(|all| all.get_mut(&player.id).map(look))
}

pub fn setup(app: &mut App, here: &Rc<Here>) {
    app.only_commands();
    let night = Rc::new(Cell::new(here.config.time));

    let (h, n) = (here.clone(), night.clone());
    app.after::<PlayerJoin>(move |e| receive(&h, &e.player, &n));
    app.after::<PlayerLeave>(|e| {
        GUESTS.with_borrow_mut(|all| all.remove(&e.player.id));
        let _ = server::run_command(&format!("bossbar remove {}", bar(&e.player)));
    });
    app.before::<Chat>(|e| {
        e.deny_silently();
        // Perhaps that was a password without the command.
        let command = with(&e.player, |g| usage(g.registered)).unwrap_or_default();
        refuse(&e.player, &tr_with("Type {}, with the slash", command));
    });

    let h = here.clone();
    app.command("login").alias("l").about("Log in").secret().arg(arg::text("password").optional()).run(move |cx, (typed,)| {
        login(&h, &cx.player, typed.unwrap_or_default());
    });
    // Two words, though the game takes them as one: passwords may have letters that need quotes otherwise.
    let h = here.clone();
    app.command("register").alias("reg").about("Choose a password").secret().arg(arg::text("password> <password").optional()).run(
        move |cx, (typed,)| {
            register(&h, &cx.player, typed.unwrap_or_default());
        },
    );

    let h = here.clone();
    app.every(20, move || {
        for player in server::players() {
            // Those who were here before the plugin was loaded anew.
            if with(&player, |_| ()).is_none() {
                receive(&h, &player, &night);
            }
            second(&h, &player);
        }
    });
}

fn usage(registered: bool) -> String {
    tr(if registered { "/login <password>" } else { "/register <password> <password>" })
}

fn bar(player: &Player) -> String {
    format!("auth:{}", player.id)
}

fn receive(here: &Rc<Here>, player: &Player, time: &Cell<Option<u32>>) {
    let Ok(info) = player.info() else { return };
    if let Some(time) = time.take() {
        let world = info.position.world;
        let name = if world.is_first() { "minecraft:overworld".into() } else { format!("atomicmc:{world}") };
        let _ = server::run_command(&format!("execute in {name} run time set {time}"));
    }
    let _ = player.freeze(true);
    let account = match account::find(&player.name) {
        Ok(account) => account,
        Err(e) => {
            error!("The account of {} cannot be read: {e}", player.name);
            let _ = player.kick(Text::new(tr("Your account cannot be read right now. Try again in a moment")).red());
            return;
        }
    };
    // For the server Alice and alice are two players. Nobody should take one for the other.
    if let Some(a) = account.as_ref().filter(|a| a.name != player.name) {
        let why = Text::new(tr("This name is registered as") + " ").red().append(Text::new(&a.name).yellow());
        let _ = player.kick(why.append(format!(".\n{}", tr("Join with exactly this spelling."))));
        return;
    }
    let registered = account.is_some();
    if !registered && !here.config.register {
        let _ = player.kick(Text::new(tr("New players cannot register right now")).red());
        return;
    }
    let passed = account::is_in(player);
    let guest = Guest {
        connection: info.connection,
        registered,
        left: here.config.seconds,
        attempts: here.config.attempts,
        busy: false,
        passed,
        note: None,
    };
    GUESTS.with_borrow_mut(|all| all.insert(player.id, guest));
    if passed {
        // Their arena has closed, for example.
        go_on(here, player);
        return;
    }
    let _ = player.set_gamemode(GameMode::Adventure);
    let _ = player.restore();
    let _ = player.set_inventory(Vec::new());
    let _ = player.set_experience(0, 0.0);

    let (name, command) = (bar(player), usage(registered));
    let begin = command.split_inclusive(' ').next().unwrap_or(&command).to_string();
    let _ = server::run_command(&format!("bossbar remove {name}"));
    let _ = server::run_command(&format!("bossbar add {name} \"\""));
    let _ = server::run_command(&format!("bossbar set {name} max {}", here.config.seconds));
    show(here, player, 10);
    let _ = server::run_command(&format!("bossbar set {name} players {}", player.name));

    let hello = tr(if registered { "Welcome back, {}!" } else { "Welcome, {}!" });
    let (before, after) = hello.split_once("{}").unwrap_or((&hello, ""));
    let command = Text::new(&command).yellow().on_click_suggest(begin).on_hover(tr("Click to type it"));
    player.tell("");
    player.tell(Text::new(format!("  {before}")).white().append(Text::new(&player.name).green()).append(after));
    let line = format!("  {} ", tr(if registered { "Log in with" } else { "Choose a password with" }));
    player.tell(Text::new(line).gray().append(command));
    if !registered {
        player.tell(Text::new(format!("  {}", tr("Take one you use nowhere else."))).gray());
    }
    player.tell("");
    player.sound_at("block.note_block.chime", 0.7, 1.2);
    if here.config.window {
        let (here, player) = (here.clone(), player.clone());
        spawn(async move {
            // The client shows the World first, and closes everything when it does.
            wait(15).await;
            if still(&player, info.connection) {
                window(&here, &player, None);
            }
        });
    }
}

/// The same as the commands, as a window to type into. Whoever closes it still has the commands.
fn window(here: &Rc<Here>, player: &Player, wrong: Option<&str>) {
    let Some(registered) = with(player, |g| (!g.busy && !g.passed).then_some(g.registered)).flatten() else { return };
    let hello = tr_with(if registered { "Welcome back, {}!" } else { "Welcome, {}!" }, &player.name);
    let mut w = Dialog::new(Text::new(tr(if registered { "LOG IN" } else { "REGISTER" })).yellow().bold()).text(Text::new(hello).white());
    w = match wrong {
        Some(why) => w.text(Text::new(why).red()),
        None if registered => w,
        None => w.text(Text::new(tr("Take one you use nowhere else.")).gray()),
    };
    let longest = here.config.max_length as u16;
    w = w.input("password", tr("Password"), "", longest);
    if !registered {
        w = w.input("again", tr("The same again"), "", longest);
    }
    let h = here.clone();
    let w = w.button(Text::new(tr(if registered { "Log in" } else { "Register" })).green(), move |a| {
        if registered {
            login(&h, &a.player, a.text("password").into());
        } else {
            register(&h, &a.player, format!("{} {}", a.text("password"), a.text("again")));
        }
    });
    if let Err(e) = w.show(player) {
        warn!("{} sees no window: {e}", player.name);
    }
}

/// Title and boss bar as they are now.
fn show(here: &Rc<Here>, player: &Player, comes_up: u32) {
    let Some((title, below, bar_name, left, color)) = with(player, |g| {
        let title = match (g.passed, g.registered) {
            (true, _) => Text::new(tr("LOGGED IN")).green().bold(),
            (_, true) => Text::new(tr("LOG IN")).yellow().bold(),
            _ => Text::new(tr("REGISTER")).yellow().bold(),
        };
        let below = match &g.note {
            Some((note, _)) if g.passed => Text::new(note).yellow(),
            Some((note, _)) => Text::new(note).red(),
            None if g.passed => Text::new(tr("One moment …")).gray(),
            None if g.busy => Text::new(tr("Checking your password …")).gray(),
            None => Text::new(usage(g.registered)).white(),
        };
        let time = if g.left == 1 { tr("1 second") } else { tr_with("{} seconds", g.left) };
        let hurry = g.left <= 10;
        let line = tr(if g.registered { "You have {} to log in" } else { "You have {} to register" });
        let (before, after) = line.split_once("{}").unwrap_or((&line, ""));
        let time = if hurry { Text::new(time).red() } else { Text::new(time).yellow() };
        let line = Text::new(before).white().append(time).append(after);
        (title, below, line, g.left, if hurry { "red" } else { "yellow" })
    }) else {
        return;
    };
    player.title_for(title, below, [comes_up, 45, 5]);
    let name = bar(player);
    for set in [format!("name {}", bar_name.to_json()), format!("value {}", left.min(here.config.seconds)), format!("color {color}")] {
        let _ = server::run_command(&format!("bossbar set {name} {set}"));
    }
}

/// What happens to everybody once a second.
fn second(here: &Rc<Here>, player: &Player) {
    let over = with(player, |g| {
        if let Some((_, seconds)) = &mut g.note {
            *seconds = seconds.saturating_sub(1);
            if *seconds == 0 {
                g.note = None;
            }
        }
        if !g.passed && !g.busy {
            g.left = g.left.saturating_sub(1);
        }
        g.left == 0 && !g.passed
    });
    match over {
        Some(true) => {
            let _ = player.kick(Text::new(tr("You took too long to log in.\nJoin again to try once more.")).red());
        }
        Some(false) => show(here, player, 0),
        None => {}
    }
}

/// Say what is wrong, in the chat and under the title.
fn refuse(player: &Player, why: &str) {
    with(player, |g| g.note = Some((why.into(), 4)));
    player.tell(Text::new(why).red());
    player.sound_at("block.note_block.bass", 1.0, 0.7);
}

fn refuse_and_show(here: &Rc<Here>, player: &Player, why: &str) {
    refuse(player, why);
    show(here, player, 0);
    if here.config.window {
        window(here, player, Some(why));
    }
}

/// Whether they are still here with the same connection, after something took a while.
fn still(player: &Player, connection: u64) -> bool {
    with(player, |g| g.connection == connection).unwrap_or(false)
}

/// Whether a password can be checked now. Gives back the connection.
fn begin(player: &Player) -> Option<u64> {
    with(player, |g| {
        if g.busy || g.passed {
            return None;
        }
        (g.busy, g.note) = (true, None);
        Some(g.connection)
    })
    .flatten()
}

fn login(here: &Rc<Here>, player: &Player, typed: String) {
    let account = match account::find(&player.name) {
        Ok(Some(account)) => account,
        Ok(None) => return refuse_and_show(here, player, &tr_with("You have no account yet. Type {}", usage(false))),
        Err(e) => return failed(here, player, &e),
    };
    // Spaces cannot be part of a password: they are what separates the two of /register.
    let password = match typed.split_whitespace().collect::<Vec<_>>()[..] {
        [password] => password.to_string(),
        [] => return refuse_and_show(here, player, &tr_with("Type {}", usage(true))),
        _ => return refuse_and_show(here, player, &tr("Your password has no spaces")),
    };
    let Some(connection) = begin(player) else { return };
    show(here, player, 0);
    let (here, player) = (here.clone(), player.clone());
    spawn(async move {
        let right = here.vault.check(&account, password).await;
        if !still(&player, connection) {
            return;
        }
        match right {
            Ok(true) => {
                if let Err(e) = account::update(&player.name, None) {
                    error!("The account of {} was not updated: {e}", player.name);
                }
                enter(&here, &player, &tr("Welcome back!"));
            }
            Ok(false) => wrong(&here, &player),
            Err(e) => failed(&here, &player, &e),
        }
    });
}

fn wrong(here: &Rc<Here>, player: &Player) {
    let left = with(player, |g| {
        g.busy = false;
        g.attempts = g.attempts.saturating_sub(1);
        g.attempts
    });
    info!("{} typed a wrong password", player.name);
    match left {
        Some(0) => {
            let _ = player.kick(Text::new(tr("Wrong password, too many times.\nIf you forgot it, ask the team of this server.")).red());
        }
        Some(1) => refuse_and_show(here, player, &tr("Wrong password. One attempt left")),
        Some(n) => refuse_and_show(here, player, &tr_with("Wrong password. {} attempts left", n)),
        None => {}
    }
}

fn failed(here: &Rc<Here>, player: &Player, why: &Error) {
    error!("{} cannot log in: {why}", player.name);
    with(player, |g| g.busy = false);
    refuse_and_show(here, player, &tr("Something went wrong. Try again"));
}

fn register(here: &Rc<Here>, player: &Player, typed: String) {
    match account::find(&player.name) {
        Ok(None) => {}
        Ok(Some(_)) => return refuse_and_show(here, player, &tr_with("You have an account already. Type {}", usage(true))),
        Err(e) => return failed(here, player, &e),
    }
    let password = match typed.split_whitespace().collect::<Vec<_>>()[..] {
        [a, b] if a == b => a.to_string(),
        [_, _] => return refuse_and_show(here, player, &tr("The two passwords are not the same")),
        [_] => return refuse_and_show(here, player, &tr("Type your password twice")),
        [] => return refuse_and_show(here, player, &tr_with("Type {}", usage(false))),
        _ => return refuse_and_show(here, player, &tr("A password cannot have spaces")),
    };
    if let Some(why) = account::weakness(&here.config, &player.name, &password) {
        return refuse_and_show(here, player, &why);
    }
    let Some(connection) = begin(player) else { return };
    show(here, player, 0);
    let (here, player) = (here.clone(), player.clone());
    spawn(async move {
        let made = here.vault.make(password).await;
        if !still(&player, connection) {
            return;
        }
        match made.and_then(|secret| account::create(&player.name, secret)) {
            Ok(()) => {
                info!("{} registered", player.name);
                enter(&here, &player, &tr("You are registered!"));
            }
            Err(e) => failed(&here, &player, &e),
        }
    });
}

/// The password was right.
fn enter(here: &Rc<Here>, player: &Player, hello: &str) {
    if let Err(e) = account::let_in(player) {
        return failed(here, player, &e);
    }
    with(player, |g| (g.busy, g.passed, g.note) = (false, true, None));
    let _ = server::run_command(&format!("bossbar remove {}", bar(player)));
    player.tell(Text::new("✔ ").green().append(hello));
    player.sound_at("entity.player.levelup", 0.6, 1.6);
    player.title_for(Text::new(tr("LOGGED IN")).green().bold(), Text::new(hello).white(), [0, 20, 10]);
    go_on(here, player);
}

/// To the destination, as soon as it has a place.
fn go_on(here: &Rc<Here>, player: &Player) {
    let (here, player) = (here.clone(), player.clone());
    spawn(async move {
        while let Err(why) = player.transfer(&here.config.destination).await {
            if player.info().is_err() || with(&player, |_| ()).is_none() {
                return;
            }
            if why != TransferError::Busy {
                warn!("{} cannot go to {}: {why}", player.name, here.config.destination);
                with(&player, |g| g.note = Some((tr("The lobby is not available right now. Trying again …"), 6)));
                show(&here, &player, 0);
            }
            wait(60).await;
        }
    });
}

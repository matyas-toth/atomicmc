//! The console of the server on stdin.

use atomic_core::layout::Layout;
use atomic_core::messages::Message;
use atomic_core::permissions::Place;
use atomic_core::Hypervisor;
use std::sync::Arc;

pub struct Said {
    pub lines: Vec<String>,
    /// The server is done.
    pub stop: bool,
}

const NO_PLUGINS: &str = "Plugins need server.toml or network.toml";

const HELP: [&str; 17] = [
    "op <player>, deop <player> – make somebody an admin of the whole Network, or not any more",
    "rank ... – ranks: list, info, create, delete, grant, revoke, parent, prefix, suffix, weight",
    "perm ... – permissions: rank, user, why, restrict, delegate, history",
    "plugins – plugins and where they are installed",
    "plugins load <plugin>, plugins unload <plugin> – start or stop a single plugin. In a Network, end with --network, --service survival or --instance survival/main",
    "plugins reload [plugin] – load a plugin and its configuration anew, or all of them",
    "network reload – read all configuration files again: settings, Services, Instances and plugins",
    "network reload --preview – only say what that would change",
    "network stats [place] [seconds] – TPS, MSPT, pings and load of the whole Network, a Service such as survival, or an Instance such as survival/main",
    "world ... – Worlds: list, info, create, schematic, import, clone, tp, set, gamerule, reset, delete. In a Network, end with --instance survival/main",
    "whitelist ... – who may join an Instance: on, off, list, add <player>, remove <player>, reload. In a Network, end with --instance survival/main",
    "npc ..., holo ... – NPCs and holograms. End with --id <npc>, --world farms and --instance survival/main to say which",
    "commands of plugins, such as tps. In a Network, end with --instance survival/main",
    "list – who is online, and where",
    "save-all – save everything now, and write region files for other programs",
    "stop – save everything and stop",
    "help – this list. `rank` or `perm` alone show how they go on",
];

/// What was answered, as plain text.
fn plain(lines: Vec<Message>) -> Vec<String> {
    lines.iter().map(Message::to_string).collect()
}

/// Change one plugin, or load all of them anew.
fn change_plugins(hv: &Hypervisor, line: &str) -> Vec<String> {
    let Some(layout) = &hv.layout else { return vec![NO_PLUGINS.into()] };
    plain(vec![atomic_core::commands::run::console_plugins(layout, line).unwrap_or_else(|why| why)])
}

fn plugins(hv: &Hypervisor) -> Vec<String> {
    let Some(layout) = &hv.layout else { return vec![NO_PLUGINS.into()] };
    let set = layout.plugins.set();
    let off = layout.plugins.switched_off();
    if set.plugins.is_empty() && off.is_empty() {
        return vec!["No plugins are configured".into()];
    }
    let one = |p: &std::sync::Arc<atomic_core::plugins::Plugin>| {
        let c = &p.config;
        let place = match (&c.instance, &c.service) {
            (Some(id), _) => format!("Instance {}", layout.address(id).unwrap_or_default()),
            (None, Some(service)) => format!("Service {service}"),
            _ => "the Network".into(),
        };
        format!("{} for {place}, from {}", c.name, c.file.display())
    };
    let off = off.iter().map(|(at, name)| format!("{name} is switched off for {}", layout.permissions.shown(at)));
    set.plugins.iter().map(one).chain(off).collect()
}

fn network(hv: &Hypervisor, line: &str) -> Vec<String> {
    match &hv.layout {
        Some(layout) => plain(atomic_core::commands::run::console_network(hv, layout, line).unwrap_or_else(|why| vec![why])),
        None => vec!["This needs server.toml or network.toml".into()],
    }
}

/// `... --instance survival/main`: the line before that, and the Instance. A server with one Instance need not name it.
fn placed<'a>(layout: &Layout, line: &'a str) -> Result<(&'a str, Arc<Place>), String> {
    let (line, address) = match line.split_once(" --instance ") {
        Some((line, address)) => (line, Some(address.trim())),
        None => (line, None),
    };
    let mut places: Vec<_> = layout.permissions.places().collect();
    let at = match address {
        Some(address) => places.iter().position(|p| p.address() == address),
        None if places.len() == 1 => Some(0),
        None => {
            let all: Vec<String> = places.iter().map(|p| p.address()).collect();
            return Err(format!("Say which Instance, such as `{line} --instance {}`. There are {}", all[0], all.join(", ")));
        }
    };
    at.map(|at| (line, places.swap_remove(at))).ok_or_else(|| format!("There is no Instance {}", address.unwrap_or_default()))
}

fn worlds(hv: &Hypervisor, line: &str) -> Vec<String> {
    let Some(layout) = &hv.layout else { return vec!["This needs server.toml or network.toml".into()] };
    let (line, place) = match placed(layout, line) {
        Ok(found) => found,
        Err(why) => return vec![why],
    };
    // It may have to wake up for this, and falls asleep again by itself.
    let Some((tenant, _awake)) = hv.wake_for_join(&place.id) else { return vec![format!("{} cannot be opened", place.address())] };
    let say = std::sync::Arc::new(|said: Message| crate::log::answer(&said.to_string()));
    plain(if atomic_core::scene::commands::is_one(line) { tenant.console_scene(line, say) } else { tenant.console_world(line, say) })
}

/// A command of a plugin, or nothing anybody knows.
fn of_plugin(hv: &Hypervisor, line: &str) -> Vec<String> {
    let unknown = || format!("Unknown console command: {line}. Try help");
    let Some(layout) = hv.layout.as_ref().filter(|l| !l.plugins.set().plugins.is_empty()) else { return vec![unknown()] };
    let (line, place) = match placed(layout, line) {
        Ok(found) => found,
        // Which commands plugins have is only known where they run.
        Err(why) => return vec![unknown(), format!("Is it a command of a plugin? {why}")],
    };
    if layout.plugins.running(&place).is_empty() {
        return vec![unknown()];
    }
    // It may have to wake up for this, and falls asleep again by itself.
    let Some((tenant, _awake)) = hv.wake_for_join(&place.id) else { return vec![format!("{} cannot be opened", place.address())] };
    tenant.console_plugin(line).map_or_else(|| vec![unknown()], plain)
}

/// Answers start with the Instance where there are several.
fn whitelist(hv: &Hypervisor, line: &str) -> Vec<String> {
    let Some(layout) = &hv.layout else { return vec!["This needs server.toml or network.toml".into()] };
    let (line, place) = match placed(layout, line) {
        Ok(found) => found,
        Err(why) => return vec![why],
    };
    let args: Vec<&str> = line.split_whitespace().skip(1).collect();
    let said = hv.console_whitelist(&place.id, &args);
    if layout.permissions.places().count() == 1 {
        return said;
    }
    said.iter().map(|line| format!("{}: {line}", place.address())).collect()
}

fn list(hv: &Hypervisor) -> Vec<String> {
    let mut lines: Vec<String> = hv
        .active_tenants
        .iter()
        .map(|t| {
            let g = t.inner.lock();
            let names: Vec<&str> = g.players.values().map(|p| p.username.as_str()).collect();
            let place = hv.layout.as_ref().and_then(|l| l.address(&t.host)).unwrap_or_else(|| t.host.clone());
            format!("{place}: {} of {} online: {}", names.len(), g.meta.max_players, names.join(", "))
        })
        .collect();
    lines.sort();
    if lines.is_empty() {
        lines.push("Nobody is online".into());
    }
    lines
}

pub fn run(hv: &Hypervisor, line: &str) -> Said {
    let line = line.trim_start_matches('/');
    let mut stop = false;
    if let Some(answer) = hv.layout.as_ref().and_then(|l| atomic_core::commands::run::console(&l.permissions, line)) {
        return Said { lines: plain(answer.unwrap_or_else(|why| vec![why])), stop };
    }
    if atomic_core::worlds::commands::is_one(line) || atomic_core::scene::commands::is_one(line) {
        return Said { lines: worlds(hv, line), stop };
    }
    let lines = match line.split_whitespace().collect::<Vec<_>>()[..] {
        [] => Vec::new(),
        ["help"] => HELP.map(String::from).to_vec(),
        ["plugins"] => plugins(hv),
        ["plugins", ..] => change_plugins(hv, line),
        ["network", ..] => network(hv, line),
        ["whitelist", ..] => whitelist(hv, line),
        ["list"] => list(hv),
        ["save-all", ..] => {
            crate::log::answer("Saving the game (this may take a moment!)");
            vec![format!("Saved the game ({} region files)", hv.save_all_vanilla())]
        }
        ["stop"] => {
            crate::log::answer("Stopping the server");
            // The region files of `save-all` are for other programs, and can take minutes in a large world.
            hv.stop();
            stop = true;
            vec!["Saved the game".into()]
        }
        _ => of_plugin(hv, line),
    };
    Said { lines, stop }
}

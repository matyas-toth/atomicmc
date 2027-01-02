//! The commands of AtomicMC itself: ranks, permissions, Instances and plugins.

use super::typed::{Arg, Kind, Needs, Owner, Spec, Value};
use crate::messages::{Message, Name, count, say};
use crate::permissions::{Actor, At, Change, Holder, NETWORK, PLUGINS, Permissions, SKIN, SWITCH, Target};
use atomic_plugin_api::{ArgKind, ArgValue};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Switch,
    Skin,
    Plugins,
    LoadPlugin,
    UnloadPlugin,
    /// One of them, or all.
    ReloadPlugins,
    ReloadNetwork,
    NetworkStats,
    RankList,
    RankInfo,
    RankCreate,
    RankDelete,
    ParentAdd,
    ParentRemove,
    PrefixSet,
    PrefixClear,
    SuffixSet,
    SuffixClear,
    Weight,
    Grant,
    Revoke,
    RankAllow,
    RankDeny,
    RankUnset,
    UserAllow,
    UserDeny,
    UserUnset,
    UserInfo,
    Why,
    RestrictAdd,
    RestrictRemove,
    RestrictList,
    DelegateRank,
    DelegateUser,
    UndelegateRank,
    UndelegateUser,
    DelegateList,
    History,
    World(crate::worlds::commands::WorldDo),
    Scene(crate::scene::commands::SceneDo),
}

fn arg(name: &str, kind: Kind) -> Arg {
    Arg { name: name.into(), kind, optional: false }
}

fn rank() -> Arg {
    arg("rank", Kind::Rank)
}

fn player() -> Arg {
    arg("player", Kind::Somebody)
}

fn permission() -> Arg {
    arg("permission", Kind::Permission)
}

fn options(time: bool) -> Arg {
    Arg { optional: true, ..arg("where", Kind::Options { time }) }
}

fn run(name: &str, about: &str, what: Do, args: Vec<Arg>) -> Spec {
    Spec { name: name.into(), about: about.into(), needs: Needs::Nothing, args, run: Some(Owner::Server(what)), subs: Vec::new(), secret: false, console: false }
}

fn group(name: &str, about: &str, subs: Vec<Spec>) -> Spec {
    Spec { name: name.into(), about: about.into(), needs: Needs::Nothing, args: Vec::new(), run: None, subs, secret: false, console: false }
}

/// `/rank` and `/perm`, also for the console.
pub fn managing() -> &'static [Spec] {
    static L: OnceLock<Vec<Spec>> = OnceLock::new();
    L.get_or_init(|| {
        let word = |name: &str| arg(name, Kind::Api(ArgKind::Word));
        let text = |name: &str| arg(name, Kind::Api(ArgKind::Text));
        let number = |name: &str| arg(name, Kind::Api(ArgKind::Integer { min: Some(-1_000_000), max: Some(1_000_000) }));
        let except = || Arg { optional: true, ..arg("except", Kind::Ranks) };
        let parent = || arg("parent", Kind::Rank);
        let count = Arg { optional: true, ..arg("count", Kind::Api(ArgKind::Integer { min: Some(1), max: Some(100) })) };
        let rank_command = group(
            "rank",
            "Ranks of the Network",
            vec![
                run("list", "All ranks", Do::RankList, vec![]),
                run("info", "What a rank has", Do::RankInfo, vec![rank()]),
                run("create", "Make a new rank", Do::RankCreate, vec![word("name")]),
                run("delete", "Take a rank away from everybody", Do::RankDelete, vec![rank()]),
                run("grant", "Give somebody a rank", Do::Grant, vec![player(), rank(), options(true)]),
                run("revoke", "Take a rank from somebody", Do::Revoke, vec![player(), rank(), options(false)]),
                group(
                    "parent",
                    "What a rank inherits",
                    vec![
                        run("add", "Inherit everything of another rank", Do::ParentAdd, vec![rank(), parent()]),
                        run("remove", "Stop inheriting", Do::ParentRemove, vec![rank(), parent()]),
                    ],
                ),
                group(
                    "prefix",
                    "What stands in front of a name",
                    vec![
                        run("set", "Colors such as &a and &#ff8800 work", Do::PrefixSet, vec![rank(), text("prefix")]),
                        run("clear", "", Do::PrefixClear, vec![rank()]),
                    ],
                ),
                group(
                    "suffix",
                    "What stands behind a name",
                    vec![
                        run("set", "Colors such as &a and &#ff8800 work", Do::SuffixSet, vec![rank(), text("suffix")]),
                        run("clear", "", Do::SuffixClear, vec![rank()]),
                    ],
                ),
                run("weight", "Of several ranks, the heaviest is shown", Do::Weight, vec![rank(), number("weight")]),
            ],
        );
        let rules = |about: &str, who: fn() -> Arg, what: [Do; 3]| {
            let names = ["allow", "deny", "unset"].into_iter().zip(what);
            (about.to_string(), names.map(|(name, what)| run(name, "", what, vec![who(), permission(), options(false)])).collect::<Vec<_>>())
        };
        let (about, of_rank) = rules("Rules of a rank", rank, [Do::RankAllow, Do::RankDeny, Do::RankUnset]);
        let of_rank = group("rank", &about, of_rank);
        let (about, mut of_user) = rules("Rules of a single player", player, [Do::UserAllow, Do::UserDeny, Do::UserUnset]);
        of_user.push(run("info", "Ranks and rules of a player", Do::UserInfo, vec![player()]));
        let of_user = group("user", &about, of_user);
        let delegate = |name: &str, about: &str, to_rank: Do, to_user: Do| {
            group(
                name,
                about,
                vec![
                    run("rank", "", to_rank, vec![rank(), permission(), options(false)]),
                    run("user", "", to_user, vec![player(), permission(), options(false)]),
                ],
            )
        };
        let perm_command = group(
            "perm",
            "Permissions of the Network",
            vec![
                of_rank,
                of_user,
                run("why", "Which rule decides, and why", Do::Why, vec![player(), permission(), options(false)]),
                group(
                    "restrict",
                    "What nobody can have, whatever other rules say",
                    vec![
                        run("add", "Except for these ranks, if somebody has them for the Network", Do::RestrictAdd, vec![permission(), except()]),
                        run("remove", "", Do::RestrictRemove, vec![permission()]),
                        run("list", "", Do::RestrictList, vec![]),
                    ],
                ),
                group(
                    "delegate",
                    "Who may hand out which permissions",
                    vec![
                        delegate("add", "", Do::DelegateRank, Do::DelegateUser),
                        delegate("remove", "", Do::UndelegateRank, Do::UndelegateUser),
                        run("list", "", Do::DelegateList, vec![]),
                    ],
                ),
                run("history", "Who changed what", Do::History, vec![count]),
            ],
        );
        [rank_command, perm_command].map(|c| Spec { needs: Needs::Managing, ..c }).to_vec()
    })
}

/// `/plugins`, also for the console.
pub fn plugins() -> &'static [Spec] {
    static L: OnceLock<Vec<Spec>> = OnceLock::new();
    L.get_or_init(|| {
        let plugin = |running| arg("plugin", Kind::Plugin { running });
        let one = Arg { optional: true, ..plugin(true) };
        let changes = vec![
            run("load", "Start a plugin, here unless you name a place", Do::LoadPlugin, vec![plugin(false), options(false)]),
            run("unload", "Stop a plugin, here unless you name a place", Do::UnloadPlugin, vec![plugin(true), options(false)]),
            run("reload", "Load a plugin and its configuration anew, or all of them", Do::ReloadPlugins, vec![one, options(false)]),
        ];
        let all = group("plugins", "Plugins of this Instance", changes);
        vec![Spec { run: Some(Owner::Server(Do::Plugins)), needs: Needs::Permission(PLUGINS.into()), ..all }]
    })
}

/// `/network`, also for the console.
pub fn network_commands() -> &'static [Spec] {
    static L: OnceLock<Vec<Spec>> = OnceLock::new();
    L.get_or_init(|| {
        let maybe = |name: &str, kind| Arg { optional: true, ..arg(name, kind) };
        let preview = maybe("preview", Kind::Api(ArgKind::Choice { values: vec!["--preview".into()] }));
        let seconds = maybe("seconds", Kind::Api(ArgKind::Integer { min: Some(1), max: Some(crate::stats::MOST_SECONDS.into()) }));
        let subs = vec![
            run("reload", "Read all configuration files again. --preview only says what would change", Do::ReloadNetwork, vec![preview]),
            run("stats", "TPS, MSPT, pings and load of all, a Service or an Instance", Do::NetworkStats, vec![maybe("place", Kind::Place), seconds]),
        ];
        let all = group("network", "The whole Network: its configuration, and how it is doing", subs);
        vec![Spec { needs: Needs::Permission(NETWORK.into()), ..all }]
    })
}

/// Everything an Instance has before plugins come. Only a Network has Instances to switch.
pub fn commands(network: bool) -> Vec<Spec> {
    let mut all = managing().to_vec();
    if network {
        let to = Arg { optional: true, ..arg("destination", Kind::Api(ArgKind::Destination)) };
        for name in ["instance", "server"] {
            let mut spec = run(name, "Go to another Instance", Do::Switch, vec![to.clone()]);
            spec.needs = Needs::Permission(SWITCH.into());
            all.push(spec);
        }
    }
    let about = "Wear the skin of a player or an image, or your usual one again";
    let skin = run("skin", about, Do::Skin, vec![arg("skin", Kind::Skin)]);
    all.push(Spec { needs: Needs::Permission(SKIN.into()), ..skin });
    all.extend_from_slice(plugins());
    all.extend_from_slice(crate::worlds::commands::specs());
    all.extend_from_slice(crate::scene::commands::specs());
    all.extend_from_slice(network_commands());
    all
}

/// Names no plugin can have for a command.
pub const RESERVED: [&str; 13] =
    ["instance", "server", "rank", "perm", "plugins", "network", "world", "setspawn", "unsetspawn", "npc", "holo", "hologram", "skin"];

/// Make somebody an admin of the whole Network, or stop them being one.
pub fn set_admin(permissions: &Permissions, actor: &Actor, who: &str, admin: bool) -> Result<Message, Message> {
    if !permissions.manages(actor) {
        return Err(say!(
            "/op and /deop change admins of the whole Network. You need {} for the whole Network to do that",
            Name(crate::permissions::MANAGE)
        ));
    }
    let (rank, at) = (crate::permissions::ADMIN.to_string(), At::Network);
    let who = permissions.target(who)?;
    permissions.change(actor, if admin { Change::Grant { to: who, rank, at, until: None } } else { Change::Revoke { from: who, rank, at } })
}

/// Carry out `/rank` or `/perm`. `here` is the Instance of the player, for `/perm why`.
pub fn manage(p: &Permissions, actor: &Actor, what: Do, values: &[Option<Value>], here: Option<&str>) -> Result<Vec<Message>, Message> {
    let text = |i: usize| values.get(i).and_then(Option::as_ref).map_or_else(String::new, |v| v.text().to_string());
    let target = |i: usize| match values.get(i) {
        Some(Some(Value::Somebody(target))) => target.clone(),
        _ => Target { id: None, name: String::new() },
    };
    let options = |i: usize| match values.get(i) {
        Some(Some(Value::Options { at, seconds })) => (at.clone(), *seconds),
        _ => (None, None),
    };
    let at = |i: usize| options(i).0.unwrap_or_default();
    let holder = |rank: bool| match target(0) {
        _ if rank => Ok(Holder::Rank(text(0))),
        Target { id: Some(id), .. } => Ok(Holder::Player(id)),
        Target { name, .. } => Err(say!("Nobody named {} has joined yet", Name(name))),
    };
    // How many there are, and below that all of them.
    let list = |list: Vec<Message>, (one, many): (&str, &str), none: &str| {
        if list.is_empty() {
            return vec![none.into()];
        }
        let head = count(list.len(), one, many);
        [head].into_iter().chain(list.into_iter().map(Message::row)).collect()
    };
    let rule = |allow| Change::RankRule { rank: text(0), permission: text(1), allow, at: at(2) };
    let own = |allow| Change::PlayerRule { player: target(0), permission: text(1), allow, at: at(2) };
    let change = match what {
        Do::RankList => {
            return Ok(list(p.describe_ranks(), ("rank", "ranks"), "There are no ranks"));
        }
        Do::RankInfo => return p.describe_rank(&text(0)),
        Do::UserInfo => return Ok(p.describe_player(&target(0))),
        Do::RestrictList => return Ok(list(p.describe_restrictions(), ("restriction", "restrictions"), "Nothing is restricted")),
        Do::DelegateList => {
            let none = "Only those who manage permissions hand them out";
            return Ok(list(p.describe_delegations(), ("delegation", "delegations"), none));
        }
        Do::History => {
            let latest = match values.first() {
                Some(Some(Value::Api(ArgValue::Integer(n)))) => *n as usize,
                _ => 10,
            };
            return Ok(list(p.history(latest), ("change", "changes"), "Nothing has changed yet"));
        }
        Do::Why => {
            let place = match options(2).0 {
                Some(At::Instance(id)) => p.places().find(|p| p.id == id),
                Some(At::Service(_)) => return Err("Ask about an Instance or the Network: rules of a Service count in its Instances".into()),
                Some(At::Network) => None,
                None => here.and_then(|id| p.places().find(|p| p.id == id)),
            };
            return Ok(p.explain(&target(0), &text(1), place.as_deref()));
        }
        Do::RankCreate => Change::CreateRank { rank: text(0) },
        Do::RankDelete => Change::DeleteRank { rank: text(0) },
        Do::ParentAdd => Change::AddParent { rank: text(0), parent: text(1) },
        Do::ParentRemove => Change::RemoveParent { rank: text(0), parent: text(1) },
        Do::PrefixSet | Do::PrefixClear => Change::Prefix { rank: text(0), prefix: unquoted(&text(1)) },
        Do::SuffixSet | Do::SuffixClear => Change::Suffix { rank: text(0), suffix: unquoted(&text(1)) },
        Do::Weight => {
            let Some(Some(Value::Api(ArgValue::Integer(weight)))) = values.get(1) else { return Err("A weight is a number".into()) };
            Change::Weight { rank: text(0), weight: *weight as i32 }
        }
        Do::Grant => {
            let (at, seconds) = options(2);
            let until = seconds.map(|s| crate::panel::now_epoch().saturating_add(s));
            Change::Grant { to: target(0), rank: text(1), at: at.unwrap_or_default(), until }
        }
        Do::Revoke => Change::Revoke { from: target(0), rank: text(1), at: at(2) },
        Do::RankAllow => rule(Some(true)),
        Do::RankDeny => rule(Some(false)),
        Do::RankUnset => rule(None),
        Do::UserAllow => own(Some(true)),
        Do::UserDeny => own(Some(false)),
        Do::UserUnset => own(None),
        Do::RestrictAdd => {
            let except = match values.get(1) {
                Some(Some(Value::Ranks(ranks))) => ranks.clone(),
                _ => Vec::new(),
            };
            Change::Restrict { permission: text(0), except }
        }
        Do::RestrictRemove => Change::Unrestrict { permission: text(0) },
        Do::DelegateRank | Do::DelegateUser => {
            Change::Delegate { to: holder(what == Do::DelegateRank)?, permission: text(1), at: at(2) }
        }
        Do::UndelegateRank | Do::UndelegateUser => {
            Change::Undelegate { to: holder(what == Do::UndelegateRank)?, permission: text(1), at: at(2) }
        }
        Do::Switch | Do::Skin | Do::Plugins | Do::LoadPlugin | Do::UnloadPlugin | Do::ReloadPlugins | Do::ReloadNetwork | Do::NetworkStats | Do::World(_) | Do::Scene(_) => return Err("Not here".into()),
    };
    p.change(actor, change).map(|did| vec![did])
}

/// `"[Mod] "` keeps its space, which would be lost without the quotes.
pub(crate) fn unquoted(s: &str) -> String {
    s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s).to_string()
}

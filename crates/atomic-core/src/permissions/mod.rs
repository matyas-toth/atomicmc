//! Who may do what in a Network: ranks, rules of single players, and where they count.
//!
//! One service answers for the whole Network, whatever its Instances are doing. Built-in commands and plugins ask
//! the same resolver, see [`Permissions::decide`].

mod book;
mod manage;

pub use book::{At, Book, Holder, Rule};
pub use manage::{Actor, Change, Target, duration, valid_permission, valid_rank};

use crate::disk::Disk;
use atomic_plugin_api::{Access, PermissionSpec, RankInfo};
use book::{Assignment, Subject};
use parking_lot::{Mutex, RwLock};
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use uuid::Uuid;

/// Lets a player change everything about ranks and permissions, if it is granted for the whole Network.
pub const MANAGE: &str = "atomicmc.permissions.manage";
/// `/instance` and `/server`
pub const SWITCH: &str = "atomicmc.instance.use";
/// `/skin`. Everybody has it unless a rule says otherwise.
pub const SKIN: &str = "atomicmc.skin.use";
/// `/plugins` with `load`, `unload` and `reload`
pub const PLUGINS: &str = "atomicmc.plugins.manage";
/// `/network reload`
pub const NETWORK: &str = "atomicmc.network.manage";
/// `/world` with everything in it
pub const WORLDS: &str = "atomicmc.worlds.manage";
/// `/setspawn` and `/unsetspawn`
pub const SPAWN: &str = "atomicmc.spawn.manage";
/// Everything with `/npc`.
pub const NPCS: &str = "atomicmc.npcs.manage";
/// Everything with `/holo`.
pub const HOLOGRAMS: &str = "atomicmc.holograms.manage";
/// Letting NPCs and holograms run commands as the console, if it is granted for the whole Network. The console can do
/// everything, so this is not a part of the two above.
pub const CONSOLE_ACTIONS: &str = "atomicmc.actions.console";
/// Joining although the whitelist does not have the player.
pub const SKIP_WHITELIST: &str = "atomicmc.whitelist.bypass";
/// What vanilla grants with permission level 2 and up apart from commands: command blocks, data tags of placed
/// blocks and spawn eggs, the game mode switcher.
pub const GAME_MASTER: &str = "minecraft.gamemaster";
/// Hearing what others do with their commands.
pub const HEARS_COMMANDS: &str = "minecraft.admin.command_feedback";

/// The rank everybody has.
pub const DEFAULT: &str = "default";
pub const ADMIN: &str = "admin";

/// Commands everybody may use in vanilla.
pub const OPEN_COMMANDS: [&str; 7] = ["help", "list", "me", "msg", "random", "teammsg", "trigger"];

/// The permission of a vanilla command, by any of its names.
pub fn of_command(root: &str) -> String {
    let name = match root {
        "tell" | "w" => "msg",
        "tm" => "teammsg",
        "tp" => "teleport",
        "xp" => "experience",
        "about" | "ver" => "version",
        other => other,
    };
    format!("minecraft.command.{name}")
}

/// Going to a private Service or Instance.
pub fn of_destination(service: &str, instance: &str) -> String {
    format!("atomicmc.join.{service}.{instance}")
}

/// Going to a World with `/world tp`, or to its spawn.
pub fn of_world(name: &str) -> String {
    format!("atomicmc.worlds.tp.{name}")
}

fn now() -> u64 {
    crate::panel::now_epoch()
}

/// An Instance as a place where rules count. `id` is its `storage_id`, which survives renaming.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub id: String,
    pub service: String,
    pub instance: String,
}

impl Place {
    pub fn address(&self) -> String {
        format!("{}/{}", self.service, self.instance)
    }
}

/// Where a decision comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A rule for exactly this player.
    Direct,
    /// A rule of a rank. The path leads from the rank the player has to the one with the rule.
    Rank { path: Vec<String>, granted: At, until: Option<u64> },
    /// A restriction of the Network.
    Restriction,
    /// No rule: a plugin or the server says who has it from the start.
    Declared(String),
    /// No rule: the server gives it to everybody.
    Open,
    /// No rule, and nobody knows this permission.
    Nothing,
}

/// A rule that applies, or what stands in for one.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub allow: bool,
    pub permission: String,
    /// Where it counts: the narrower one of the rule and the grant of its rank.
    pub at: At,
    pub source: Source,
}

/// The answer to `/perm why`.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub winner: Found,
    /// Other rules that apply, the strongest first.
    pub overruled: Vec<Found>,
}

/// Decisions of one player in one place.
type Known = FxHashMap<String, bool>;

pub struct Permissions {
    book: RwLock<Book>,
    /// In the order of their addresses.
    places: RwLock<Arc<Vec<Arc<Place>>>>,
    /// Services that may have no Instance at the moment.
    services: RwLock<BTreeSet<String>>,
    declared: RwLock<BTreeMap<String, (PermissionSpec, String)>>,
    /// Goes up with every change, so that Instances know when to look again.
    epoch: AtomicU64,
    next_expiry: AtomicU64,
    known: Mutex<HashMap<(Uuid, String), Known>>,
    disk: Arc<Disk>,
    folder: PathBuf,
    online_mode: bool,
}

const KNOWN_LIMIT: usize = 4096;

pub(crate) fn in_order(mut places: Vec<Place>) -> Arc<Vec<Arc<Place>>> {
    places.sort_by_key(Place::address);
    Arc::new(places.into_iter().map(Arc::new).collect())
}

impl Permissions {
    /// Read `permissions.json`, or begin with the built-in ranks.
    pub fn open(folder: &Path, places: Vec<Place>, online_mode: bool, disk: Arc<Disk>) -> Result<Self, String> {
        let path = folder.join("permissions.json");
        let (book, fresh) = match std::fs::read_to_string(&path) {
            Ok(text) => (serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?, false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Book::built_in(), true),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let book: Book = book;
        book.check().map_err(|e| format!("{}: {e}", path.display()))?;
        let this = Self {
            next_expiry: AtomicU64::new(book.next_expiry()),
            book: RwLock::new(book),
            places: RwLock::new(in_order(places)),
            services: RwLock::default(),
            declared: RwLock::default(),
            epoch: AtomicU64::new(1),
            known: Mutex::default(),
            disk,
            folder: folder.into(),
            online_mode,
        };
        if fresh {
            this.save(&this.book.read());
        }
        Ok(this)
    }

    fn save(&self, book: &Book) {
        let text = serde_json::to_vec_pretty(book).expect("a book is plain data");
        self.disk.replace(&self.folder.join("permissions.json"), text);
    }

    /// Whatever was decided before may be different now.
    fn changed(&self, book: &Book) {
        self.next_expiry.store(book.next_expiry(), Ordering::Relaxed);
        self.known.lock().clear();
        self.epoch.fetch_add(1, Ordering::Release);
    }

    /// A number that is another one after every change, and after a grant ran out.
    pub fn epoch(&self) -> u64 {
        if now() >= self.next_expiry.load(Ordering::Relaxed) {
            self.expire();
        }
        self.epoch.load(Ordering::Acquire)
    }

    fn expire(&self) {
        let mut book = self.book.write();
        let now = now();
        let mut gone = Vec::new();
        let Book { players, waiting, .. } = &mut *book;
        for subject in players.values_mut().chain(waiting.values_mut()) {
            let name = subject.name.clone();
            subject.ranks.retain(|a| {
                let over = a.until.is_some_and(|t| t <= now);
                if over {
                    gone.push(format!("rank grant {name} {} {}: it ran out", a.rank, self.flag(&a.at)));
                }
                !over
            });
        }
        if !gone.is_empty() {
            gone.iter().for_each(|what| self.audit(&Actor::Server, what));
            self.save(&book);
        }
        self.changed(&book);
    }

    /// Take note of somebody who joined. What was granted to the name before becomes theirs.
    pub fn joined(&self, id: Uuid, name: &str) {
        let same = |book: &Book| book.names.get(&id).is_some_and(|n| n == name);
        let waits = |book: &Book| book.waiting.contains_key(&name.to_ascii_lowercase());
        {
            let book = self.book.read();
            if same(&book) && !waits(&book) {
                return;
            }
        }
        let mut book = self.book.write();
        book.names.insert(id, name.into());
        if let Some(subject) = book.players.get_mut(&id) {
            subject.name = name.into();
        }
        if let Some(waiting) = book.waiting.remove(&name.to_ascii_lowercase()) {
            let subject = book.players.entry(id).or_insert_with(|| Subject::of(name));
            subject.take_over(waiting);
            self.audit(&Actor::Server, &format!("{name} ({id}) joined and got what was granted to the name"));
        }
        self.save(&book);
        self.changed(&book);
    }

    /// Everybody who has been on the Network.
    pub fn names(&self) -> Vec<String> {
        self.book.read().names.values().cloned().collect()
    }

    /// Somebody who has joined before, by name or id.
    pub fn known(&self, who: &str) -> Option<(Uuid, String)> {
        let book = self.book.read();
        let id = Uuid::parse_str(who).ok();
        let same = |(i, n): &(&Uuid, &String)| id == Some(**i) || n.eq_ignore_ascii_case(who);
        book.names.iter().find(same).map(|(id, name)| (*id, name.clone()))
    }

    /// Somebody by name or id. Without online mode, an id follows from the name, so nobody is unknown.
    pub fn find(&self, who: &str) -> Option<(Uuid, String)> {
        if let Some(known) = self.known(who) {
            return Some(known);
        }
        if let Ok(id) = Uuid::parse_str(who) {
            return Some((id, who.into()));
        }
        (!self.online_mode && crate::conn::valid_player_name(who)).then(|| (crate::conn::offline_uuid(who), who.into()))
    }

    /// Names of those who have a rank for the whole Network.
    pub fn holders(&self, rank: &str) -> Vec<String> {
        let book = self.book.read();
        let has = |s: &&Subject| s.ranks.iter().any(|a| a.rank == rank && a.at == At::Network);
        book.players.values().chain(book.waiting.values()).filter(has).map(|s| s.name.clone()).collect()
    }

    pub(crate) fn all_places(&self) -> Arc<Vec<Arc<Place>>> {
        self.places.read().clone()
    }

    pub fn places(&self) -> impl Iterator<Item = Arc<Place>> + use<> {
        let all = self.all_places();
        (0..all.len()).map(move |i| all[i].clone())
    }

    pub fn place(&self, address: &str) -> Option<Arc<Place>> {
        self.places().find(|p| p.address() == address)
    }

    pub(crate) fn know_services(&self, all: BTreeSet<String>) {
        *self.services.write() = all;
    }

    /// Every Service by name, also those without Instances.
    pub fn services(&self) -> BTreeSet<String> {
        self.places().map(|p| p.service.clone()).chain(self.services.read().iter().cloned()).collect()
    }

    /// There are other Instances now, or some have other names.
    pub(crate) fn set_places(&self, places: Arc<Vec<Arc<Place>>>) {
        *self.places.write() = places;
        self.changed(&self.book.read());
    }

    /// Instances came or went. Nobody has other permissions because of that, so no player has to hear of it.
    pub(crate) fn keep_places(&self, places: Arc<Vec<Arc<Place>>>) {
        *self.places.write() = places;
        self.known.lock().clear();
    }

    /// Replace what plugins say about their permissions.
    pub fn declare(&self, all: impl IntoIterator<Item = (String, PermissionSpec)>) {
        let all: BTreeMap<_, _> = all.into_iter().map(|(plugin, spec)| (spec.name.clone(), (spec, plugin))).collect();
        *self.declared.write() = all;
        self.changed(&self.book.read());
    }

    /// Permissions somebody knows about, for completion.
    pub fn known_names(&self) -> Vec<String> {
        let mut names: Vec<String> = [MANAGE, SWITCH, SKIN, SKIP_WHITELIST, GAME_MASTER, HEARS_COMMANDS, PLUGINS, NETWORK, WORLDS, SPAWN, NPCS, HOLOGRAMS, CONSOLE_ACTIONS].map(String::from).to_vec();
        names.extend(crate::vanilla::brigadier::roots(true).map(of_command));
        names.extend(self.declared.read().keys().cloned());
        names.extend(self.places().map(|p| of_destination(&p.service, &p.instance)));
        let book = self.book.read();
        names.extend(book.ranks.values().flat_map(|r| &r.rules).map(|r| r.permission.clone()));
        names.sort();
        names.dedup();
        names
    }

    pub fn rank_names(&self) -> Vec<String> {
        self.book.read().ranks.keys().cloned().collect()
    }

    /// Whether a player has a permission in a place, or for the whole Network with `None`.
    pub fn has(&self, id: Uuid, permission: &str, place: Option<&Place>) -> bool {
        let key = (id, place.map_or_else(String::new, |p| p.id.clone()));
        if let Some(known) = self.known.lock().get(&key).and_then(|k| k.get(permission)).copied() {
            return known;
        }
        let epoch = self.epoch.load(Ordering::Acquire);
        let allow = self.decide(id, permission, place).winner.allow;
        let mut known = self.known.lock();
        if self.epoch.load(Ordering::Acquire) == epoch {
            let known = known.entry(key).or_default();
            if known.len() >= KNOWN_LIMIT {
                known.clear();
            }
            known.insert(permission.into(), allow);
        }
        allow
    }

    /// Why a player has a permission, or lacks it.
    ///
    /// 1. A restriction of the Network beats everything.
    /// 2. A rule for an Instance beats one for its Service, which beats one for the Network.
    /// 3. In the same place, a rule for the player beats one of a rank.
    /// 4. If there are still rules that disagree, no wins.
    pub fn decide(&self, id: Uuid, permission: &str, place: Option<&Place>) -> Decision {
        let book = self.book.read();
        let now = now();
        let mut found = Vec::new();
        if let Some(r) = book.restriction(id, permission, now) {
            found.push(Found { allow: false, permission: r.permission.clone(), at: At::Network, source: Source::Restriction });
        }
        let mut rules = Vec::new();
        let direct = book.players.get(&id);
        for rule in direct.iter().flat_map(|s| &s.rules).filter(|r| r.applies(permission, place)) {
            rules.push(Found { allow: rule.allow, permission: rule.permission.clone(), at: rule.at.clone(), source: Source::Direct });
        }
        let everybody = Assignment { rank: DEFAULT.into(), at: At::Network, until: None };
        for grant in direct.iter().flat_map(|s| &s.ranks).chain([&everybody]).filter(|a| a.counts(place, now)) {
            for path in book.lineage(&grant.rank) {
                let Some(rank) = path.last().and_then(|r| book.ranks.get(r)) else { continue };
                for rule in rank.rules.iter().filter(|r| r.applies(permission, place)) {
                    let at = grant.at.clone().max(rule.at.clone());
                    let source = Source::Rank { path: path.clone(), granted: grant.at.clone(), until: grant.until };
                    rules.push(Found { allow: rule.allow, permission: rule.permission.clone(), at, source });
                }
            }
        }
        rules.sort_by_key(|f| (std::cmp::Reverse(f.at.depth()), f.source != Source::Direct, f.allow));
        found.append(&mut rules);
        if found.is_empty() {
            let declared = self.declared.read();
            let (allow, source) = match declared.get(permission) {
                Some((spec, plugin)) => (spec.default == Access::Everyone, Source::Declared(plugin.clone())),
                None if permission == SKIN => (true, Source::Open),
                None => (false, Source::Nothing),
            };
            found.push(Found { allow, permission: permission.into(), at: At::Network, source });
        }
        let winner = found.remove(0);
        Decision { winner, overruled: found }
    }

    /// The rank a player shows in a place: the heaviest one, by itself or inherited.
    pub fn shown_rank(&self, id: Uuid, place: Option<&Place>) -> RankInfo {
        let book = self.book.read();
        let now = now();
        let granted = book.players.get(&id).into_iter().flat_map(|s| &s.ranks).filter(|a| a.counts(place, now));
        let name = granted
            .map(|a| a.rank.as_str())
            .chain([DEFAULT])
            .filter_map(|name| Some((name, book.ranks.get(name)?.weight)))
            .reduce(|best, next| if next.1 > best.1 { next } else { best })
            .map_or(DEFAULT, |r| r.0);
        let text = |s: &str| if s.is_empty() { Default::default() } else { styled(s) };
        book.ranks.get(name).map_or_else(RankInfo::default, |r| RankInfo {
            name: name.into(),
            prefix: text(&r.prefix),
            suffix: text(&r.suffix),
            weight: r.weight,
        })
    }

    pub fn settle(&self) {
        self.disk.settle();
    }

    /// `--service survival`, as the commands take it.
    pub fn flag(&self, at: &At) -> String {
        match at {
            At::Network => "--network".into(),
            At::Service(s) => format!("--service {s}"),
            At::Instance(id) => format!("--instance {}", self.address(id)),
        }
    }

    /// `Service survival`, for people.
    pub fn shown(&self, at: &At) -> String {
        match at {
            At::Network => "the Network".into(),
            At::Service(s) => format!("Service {s}"),
            At::Instance(id) => format!("Instance {}", self.address(id)),
        }
    }

    fn address(&self, id: &str) -> String {
        self.places().find(|p| p.id == id).map_or_else(|| id.into(), |p| p.address())
    }
}

/// Text with the color codes people know: `&a` to `&f`, `&l` bold, `&o` leaning, `&n` underlined, `&m` struck out,
/// `&#rrggbb`, `&r` plain again.
pub fn styled(s: &str) -> atomic_plugin_api::Text {
    use atomic_plugin_api::Text;
    const COLORS: [&str; 16] = [
        "black", "dark_blue", "dark_green", "dark_aqua", "dark_red", "dark_purple", "gold", "gray", "dark_gray", "blue", "green", "aqua",
        "red", "light_purple", "yellow", "white",
    ];
    let mut parts: Vec<Text> = Vec::new();
    let mut style = Text::default();
    let mut word = String::new();
    let mut rest = s;
    let mut done = |word: &mut String, style: &Text| {
        if !word.is_empty() {
            parts.push(Text { text: Some(std::mem::take(word)), ..style.clone() });
        }
    };
    while let Some(c) = rest.chars().next() {
        let code = rest.strip_prefix('&').and_then(|r| r.chars().next());
        let hex = rest.get(2..8).filter(|h| rest.starts_with("&#") && h.bytes().all(|b| b.is_ascii_hexdigit()));
        if let Some(hex) = hex {
            done(&mut word, &style);
            style = Text::default().color(format!("#{hex}"));
            rest = &rest[8..];
            continue;
        }
        let next = match code.map(|c| c.to_ascii_lowercase()) {
            Some(c) if c.is_ascii_hexdigit() => Some(Text::default().color(COLORS[c.to_digit(16).unwrap_or(0) as usize])),
            Some('l') => Some(style.clone().bold()),
            Some('o') => Some(style.clone().italic(true)),
            Some('n') => Some(style.clone().underlined()),
            Some('m') => Some(style.clone().strikethrough()),
            Some('r') => Some(Text::default()),
            _ => None,
        };
        if let Some(next) = next {
            done(&mut word, &style);
            style = next;
            rest = &rest[2..];
        } else {
            word.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    done(&mut word, &style);
    if let [_] = parts[..] {
        return parts.remove(0);
    }
    Text { extra: parts, ..Text::new("") }
}

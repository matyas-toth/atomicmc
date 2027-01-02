//! Changing ranks, grants and rules, and who may do so.

use super::book::{Assignment, Delegation, Holder, Rank, Restriction, Rule, Subject, matches};
use super::{ADMIN, At, Book, DEFAULT, Decision, Found, MANAGE, Permissions, Place, Source, now};
use crate::messages::{Detail, Message, Name, Quiet, joined, say};
use uuid::Uuid;

/// Who changes something.
#[derive(Clone, Debug, PartialEq)]
pub enum Actor {
    /// The console of the server, or whoever can start it. Nothing is out of its reach.
    Console,
    Player { id: Uuid, name: String },
    /// Nobody: something ran out, or was carried over.
    Server,
}

impl Actor {
    fn name(&self) -> &str {
        match self {
            Actor::Console => "console",
            Actor::Player { name, .. } => name,
            Actor::Server => "server",
        }
    }
}

/// Somebody something is granted to.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// Unknown when nobody has joined with this name and the server checks accounts.
    pub id: Option<Uuid>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    CreateRank { rank: String },
    DeleteRank { rank: String },
    AddParent { rank: String, parent: String },
    RemoveParent { rank: String, parent: String },
    Prefix { rank: String, prefix: String },
    Suffix { rank: String, suffix: String },
    Weight { rank: String, weight: i32 },
    Grant { to: Target, rank: String, at: At, until: Option<u64> },
    Revoke { from: Target, rank: String, at: At },
    /// `allow` is `None` to take the rule away.
    RankRule { rank: String, permission: String, allow: Option<bool>, at: At },
    PlayerRule { player: Target, permission: String, allow: Option<bool>, at: At },
    Restrict { permission: String, except: Vec<String> },
    Unrestrict { permission: String },
    Delegate { to: Holder, permission: String, at: At },
    Undelegate { to: Holder, permission: String, at: At },
}

pub type Refused = Message;

pub fn valid_rank(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// Lower case words with dots between them. A `*` can be the last one.
pub fn valid_permission(name: &str) -> bool {
    let words: Vec<&str> = name.split('.').collect();
    let word = |w: &str| {
        !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    };
    name.len() <= 128
        && words.iter().enumerate().all(|(i, w)| word(w) || *w == "*" && i + 1 == words.len())
}

impl Permissions {
    pub fn target(&self, who: &str) -> Result<Target, Refused> {
        match self.find(who) {
            Some((id, name)) => Ok(Target { id: Some(id), name }),
            None if crate::conn::valid_forwarded_name(who) => Ok(Target { id: None, name: who.into() }),
            None => Err(say!("{} is no player name", Name(who))),
        }
    }

    /// Whether an actor may change everything.
    pub fn manages(&self, actor: &Actor) -> bool {
        match actor {
            Actor::Console | Actor::Server => true,
            Actor::Player { id, .. } => self.has(*id, MANAGE, None),
        }
    }

    /// Whether an actor may change anything at all, and so sees `/rank` and `/perm`.
    pub fn manages_something(&self, actor: &Actor) -> bool {
        self.manages(actor)
            || match actor {
                Actor::Player { id, .. } => !self.delegations(*id).is_empty(),
                _ => true,
            }
    }

    fn delegations(&self, id: Uuid) -> Vec<Delegation> {
        let book = self.book.read();
        let ranks = book.network_ranks(id, now());
        let mine = |d: &&Delegation| match &d.to {
            Holder::Player(p) => *p == id,
            Holder::Rank(r) => ranks.contains(r),
        };
        book.delegations.iter().filter(mine).cloned().collect()
    }

    pub(crate) fn within(&self, outer: &At, inner: &At) -> bool {
        match (outer, inner) {
            (At::Network, _) => true,
            (At::Service(a), At::Service(b)) => a == b,
            (At::Service(s), At::Instance(i)) => self.places().any(|p| p.id == *i && p.service == *s),
            (At::Instance(a), At::Instance(b)) => a == b,
            _ => false,
        }
    }

    /// Refuse what an actor may not do. Those who do not manage everything can only hand out and take away what was
    /// delegated to them, permissions a rank inherits included.
    fn authorize(&self, actor: &Actor, change: &Change) -> Result<(), Refused> {
        let Actor::Player { id, .. } = actor else { return Ok(()) };
        if self.manages(actor) {
            return Ok(());
        }
        let (target, at, permissions) = match change {
            Change::Grant { to: player, rank, at, .. } | Change::Revoke { from: player, rank, at } => {
                let book = self.book.read();
                let ranks: Vec<String> = book.lineage(rank).into_iter().filter_map(|p| p.last().cloned()).collect();
                let special = book.delegations.iter().any(|d| matches!(&d.to, Holder::Rank(r) if ranks.contains(r)))
                    || book.restrictions.iter().any(|r| r.except.iter().any(|e| ranks.contains(e)));
                if special {
                    return Err(say!(
                        "The rank {} comes with rights over other permissions. Only someone with {} can hand it out",
                        Name(rank),
                        Name(MANAGE)
                    ));
                }
                let rules = ranks.iter().filter_map(|r| book.ranks.get(r)).flat_map(|r| &r.rules);
                (player, at, rules.map(|r| r.permission.clone()).collect::<Vec<_>>())
            }
            Change::PlayerRule { player, permission, at, .. } => (player, at, vec![permission.clone()]),
            _ => return Err(say!("You need {} for the whole Network to do that", Name(MANAGE))),
        };
        if target.id.is_some_and(|t| self.has(t, MANAGE, None)) {
            return Err(say!("{} manages permissions, so you cannot change theirs", Name(&target.name)));
        }
        let mine: Vec<Delegation> = self.delegations(*id).into_iter().filter(|d| self.within(&d.at, at)).collect();
        if mine.is_empty() {
            return Err(say!("You may not hand out permissions for {}", self.placed(at)));
        }
        let covered = |p: &String| mine.iter().flat_map(|d| &d.permissions).any(|d| matches(d, p));
        match permissions.iter().find(|p| !covered(p)) {
            Some(p) => Err(say!("You may not hand out {} for {}", Name(p), self.placed(at))),
            None => Ok(()),
        }
    }

    /// Change something. Gives back what happened, for people.
    pub fn change(&self, actor: &Actor, change: Change) -> Result<Message, Refused> {
        self.authorize(actor, &change)?;
        let mut book = self.book.write();
        let mut next = book.clone();
        let (did, line) = self.apply(&mut next, &change)?;
        next.check()?;
        self.save(&next);
        *book = next;
        self.changed(&book);
        self.audit(actor, &line);
        Ok(did)
    }

    /// What happened, and the command that does it.
    fn apply(&self, book: &mut Book, change: &Change) -> Result<(Message, String), Refused> {
        fn rank<'a>(book: &'a mut Book, name: &str) -> Result<&'a mut Rank, Refused> {
            book.ranks.get_mut(name).ok_or_else(|| say!("There is no rank {}", Name(name)))
        }
        fn subject<'a>(book: &'a mut Book, target: &Target) -> &'a mut Subject {
            match target.id {
                Some(id) => {
                    book.players.entry(id).or_insert_with(|| Subject::of(&target.name))
                }
                None => book.waiting.entry(target.name.to_ascii_lowercase()).or_insert_with(|| Subject::of(&target.name)),
            }
        }
        let valid = |permission: &str| match valid_permission(permission) {
            true => Ok(()),
            false => Err(say!("{} is no permission. Use lower case words with dots, such as shop.buy or shop.*", Name(permission))),
        };
        let word = |allow: Option<bool>| match allow {
            Some(true) => "allow",
            Some(false) => "deny",
            None => "unset",
        };
        let outcome = match change {
            Change::CreateRank { rank } => {
                if !valid_rank(rank) {
                    return Err("The name of a rank has lower case letters, digits, - and _".into());
                }
                if book.ranks.contains_key(rank) {
                    return Err(say!("There is a rank {} already", Name(rank)));
                }
                book.ranks.insert(rank.clone(), Rank::default());
                (say!("Created the rank {}", Name(rank)), format!("rank create {rank}"))
            }
            Change::DeleteRank { rank } => {
                if [DEFAULT, ADMIN].contains(&rank.as_str()) {
                    return Err(say!("The rank {} is built in", Name(rank)));
                }
                if book.ranks.remove(rank).is_none() {
                    return Err(say!("There is no rank {}", Name(rank)));
                }
                book.ranks.values_mut().for_each(|r| r.parents.retain(|p| p != rank));
                for s in book.players.values_mut().chain(book.waiting.values_mut()) {
                    s.ranks.retain(|a| a.rank != *rank);
                }
                book.delegations.retain(|d| d.to != Holder::Rank(rank.clone()));
                book.restrictions.iter_mut().for_each(|r| r.except.retain(|e| e != rank));
                (say!("Deleted the rank {} and took it from everybody", Name(rank)), format!("rank delete {rank}"))
            }
            Change::AddParent { rank: name, parent } => {
                rank(book, parent)?;
                if let Some(path) = book.path(parent, name) {
                    let circle: Vec<&str> = [name.as_str()].into_iter().chain(path.iter().map(String::as_str)).collect();
                    return Err(say!("{} would inherit from itself: {}", Name(name), joined(circle.into_iter().map(Name), " → ")));
                }
                let rank = rank(book, name)?;
                if rank.parents.contains(parent) {
                    return Err(say!("{} inherits from {} already", Name(name), Name(parent)));
                }
                rank.parents.push(parent.clone());
                (say!("{} inherits from {} now", Name(name), Name(parent)), format!("rank parent add {name} {parent}"))
            }
            Change::RemoveParent { rank: name, parent } => {
                let rank = rank(book, name)?;
                let before = rank.parents.len();
                rank.parents.retain(|p| p != parent);
                if rank.parents.len() == before {
                    return Err(say!("{} does not inherit from {} directly", Name(name), Name(parent)));
                }
                (say!("{} no longer inherits from {}", Name(name), Name(parent)), format!("rank parent remove {name} {parent}"))
            }
            Change::Prefix { rank: name, prefix } => {
                rank(book, name)?.prefix.clone_from(prefix);
                (say!("{} has the prefix {} now", Name(name), Name(format!("{prefix:?}"))), format!("rank prefix set {name} {prefix:?}"))
            }
            Change::Suffix { rank: name, suffix } => {
                rank(book, name)?.suffix.clone_from(suffix);
                (say!("{} has the suffix {} now", Name(name), Name(format!("{suffix:?}"))), format!("rank suffix set {name} {suffix:?}"))
            }
            Change::Weight { rank: name, weight } => {
                rank(book, name)?.weight = *weight;
                (say!("{} weighs {} now", Name(name), Name(weight)), format!("rank weight {name} {weight}"))
            }
            Change::Grant { to, rank: name, at, until } => {
                rank(book, name)?;
                let left = until.map(|until| duration(until.saturating_sub(now())));
                let did = say!(
                    "{} has the rank {} for {} now{}{}",
                    &to.name,
                    Name(name),
                    self.placed(at),
                    left.as_ref().map(|left| say!(", for {}", Name(left))),
                    if to.id.is_none() { ". Nobody has joined with this name yet; it goes to the first who does" } else { "" }
                );
                let mut line = format!("rank grant {} {name} {}", to.name, self.flag(at));
                if let Some(left) = left {
                    line += &format!(" --for {left}");
                }
                subject(book, to).grant(Assignment { rank: name.clone(), at: at.clone(), until: *until });
                (did, line)
            }
            Change::Revoke { from, rank: name, at } => {
                let s = subject(book, from);
                let before = s.ranks.len();
                s.ranks.retain(|a| (&a.rank, &a.at) != (name, at));
                if s.ranks.len() == before {
                    let other: Vec<_> = s.ranks.iter().filter(|a| a.rank == *name).map(|a| self.flag(&a.at)).collect();
                    let hint = (!other.is_empty()).then(|| say!(". They have it with {}", joined(other.into_iter().map(Name), " and ")));
                    return Err(say!("{} does not have the rank {} for {}{}", &from.name, Name(name), self.placed(at), hint));
                }
                (
                    say!("{} no longer has the rank {} for {}", &from.name, Name(name), self.placed(at)),
                    format!("rank revoke {} {name} {}", from.name, self.flag(at)),
                )
            }
            Change::RankRule { rank: name, permission, allow, at } => {
                valid(permission)?;
                let rules = &mut rank(book, name)?.rules;
                let did = self.set_rule(rules, name, permission, *allow, at)?;
                (did, format!("perm rank {} {name} {permission} {}", word(*allow), self.flag(at)))
            }
            Change::PlayerRule { player, permission, allow, at } => {
                valid(permission)?;
                let rules = &mut subject(book, player).rules;
                let did = self.set_rule(rules, &player.name, permission, *allow, at)?;
                (did, format!("perm user {} {} {permission} {}", word(*allow), player.name, self.flag(at)))
            }
            Change::Restrict { permission, except } => {
                valid(permission)?;
                for name in except {
                    rank(book, name)?;
                }
                book.restrictions.retain(|r| r.permission != *permission);
                book.restrictions.push(Restriction { permission: permission.clone(), except: except.clone() });
                let but = (!except.is_empty()).then(|| say!(", except with the rank {}", joined(except.iter().map(Name), " or ")));
                (say!("Nobody can have {} on the Network now{}", Name(permission), but), format!("perm restrict add {permission} {}", except.join(" ")))
            }
            Change::Unrestrict { permission } => {
                let before = book.restrictions.len();
                book.restrictions.retain(|r| r.permission != *permission);
                if book.restrictions.len() == before {
                    return Err(say!("{} is not restricted", Name(permission)));
                }
                (say!("{} follows the other rules again", Name(permission)), format!("perm restrict remove {permission}"))
            }
            Change::Delegate { to, permission, at } => {
                valid(permission)?;
                let who = self.holder(book, to)?;
                match book.delegations.iter_mut().find(|d| d.to == *to && d.at == *at) {
                    Some(d) if d.permissions.contains(permission) => {
                        return Err(say!("{} may hand out {} for {} already", who, Name(permission), self.placed(at)));
                    }
                    Some(d) => d.permissions.push(permission.clone()),
                    None => {
                        book.delegations.push(Delegation { to: to.clone(), at: at.clone(), permissions: vec![permission.clone()] });
                    }
                }
                (
                    say!("{} may hand out {} for {} now", &who, Name(permission), self.placed(at)),
                    format!("perm delegate add {who} {permission} {}", self.flag(at)),
                )
            }
            Change::Undelegate { to, permission, at } => {
                let who = self.holder(book, to)?;
                let found = book.delegations.iter_mut().find(|d| d.to == *to && d.at == *at && d.permissions.contains(permission));
                let Some(d) = found else {
                    return Err(say!("{} may not hand out {} for {} anyway", who, Name(permission), self.placed(at)));
                };
                d.permissions.retain(|p| p != permission);
                book.delegations.retain(|d| !d.permissions.is_empty());
                (
                    say!("{} may no longer hand out {} for {}", &who, Name(permission), self.placed(at)),
                    format!("perm delegate remove {who} {permission} {}", self.flag(at)),
                )
            }
        };
        // Whoever has nothing any more needs no entry.
        book.players.retain(|_, s| !s.ranks.is_empty() || !s.rules.is_empty());
        book.waiting.retain(|_, s| !s.ranks.is_empty() || !s.rules.is_empty());
        Ok(outcome)
    }

    fn set_rule(&self, rules: &mut Vec<Rule>, who: &str, permission: &str, allow: Option<bool>, at: &At) -> Result<Message, Refused> {
        let (who, place, permission_name) = (Name(who), self.placed(at), Name(permission));
        let Some(allow) = allow else {
            let before = rules.len();
            rules.retain(|r| (r.permission.as_str(), &r.at) != (permission, at));
            return match rules.len() == before {
                true => Err(say!("{} has no rule for {} in {}", who, permission_name, place)),
                false => Ok(say!("{} has no rule of their own for {} in {} any more", who, permission_name, place)),
            };
        };
        Subject::set(rules, Rule { permission: permission.into(), allow, at: at.clone() });
        Ok(say!("{} is {} {} in {} now", who, if allow { "allowed" } else { "denied" }, permission_name, place))
    }

    fn holder(&self, book: &Book, to: &Holder) -> Result<String, Refused> {
        match to {
            Holder::Rank(r) if book.ranks.contains_key(r) => Ok(format!("rank {r}")),
            Holder::Rank(r) => Err(say!("There is no rank {}", Name(r))),
            Holder::Player(p) => {
                let name = book.names.get(p).or_else(|| book.players.get(p).map(|s| &s.name));
                Ok(format!("player {}", name.cloned().unwrap_or_else(|| p.to_string())))
            }
        }
    }

    /// Carry over what somebody had before there were ranks. Skips the checks of [`change`](Self::change).
    pub fn carry_over(&self, changes: Vec<Change>) -> Result<(), Refused> {
        changes.into_iter().try_for_each(|c| self.change(&Actor::Server, c).map(drop))
    }

    pub(super) fn audit(&self, actor: &Actor, what: &str) {
        let mut entry = serde_json::json!({ "time": now(), "by": actor.name(), "did": what });
        if let Actor::Player { id, .. } = actor {
            entry["id"] = id.to_string().into();
        }
        self.disk.append(&self.folder.join("audit.jsonl"), format!("{entry}\n").into_bytes());
        tracing::info!("{} {what}", actor.name());
    }

    /// The latest changes, the newest last.
    pub fn history(&self, count: usize) -> Vec<Message> {
        self.disk.settle();
        let text = std::fs::read_to_string(self.folder.join("audit.jsonl")).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(count)..]
            .iter()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .map(|e| {
                let ago = duration(now().saturating_sub(e["time"].as_u64().unwrap_or(0)));
                let (by, did) = (e["by"].as_str().unwrap_or("?"), e["did"].as_str().unwrap_or("?"));
                say!("{}{} {}", Quiet(format!("{ago} ago, ")), Name(format!("{by}:")), did)
            })
            .collect()
    }

    /// Every rank in a few words.
    pub fn describe_ranks(&self) -> Vec<Message> {
        let book = self.book.read();
        let line = |(name, rank): (&String, &Rank)| {
            let parents = (!rank.parents.is_empty()).then(|| say!(", inherits from {}", joined(rank.parents.iter().map(Detail), ", ")));
            let everybody = if name == DEFAULT { ", which everybody has" } else { "" };
            say!("{}{} weight {}{}{}", Name(name), Quiet(":"), Detail(rank.weight), parents, everybody)
        };
        book.ranks.iter().map(line).collect()
    }

    /// Everything about a rank, for people.
    pub fn describe_rank(&self, name: &str) -> Result<Vec<Message>, Refused> {
        let book = self.book.read();
        let rank = book.ranks.get(name).ok_or_else(|| say!("There is no rank {}", Name(name)))?;
        let mut out = vec![say!("Rank {}, weight {}", Name(name), Name(rank.weight))];
        if !rank.prefix.is_empty() || !rank.suffix.is_empty() {
            out.push(say!("shown as {}", Detail(format!("{}Name{}", rank.prefix, rank.suffix))).row());
        }
        if !rank.parents.is_empty() {
            out.push(say!("inherits from {}", joined(rank.parents.iter().map(Name), ", ")).row());
        }
        out.extend(rank.rules.iter().map(|r| self.rule(r).row()));
        for d in book.delegations.iter().filter(|d| d.to == Holder::Rank(name.into())) {
            out.push(say!("may hand out {} for {}", joined(d.permissions.iter().map(Name), ", "), self.placed(&d.at)).row());
        }
        Ok(out)
    }

    /// What a player was given, for people.
    pub fn describe_player(&self, target: &Target) -> Vec<Message> {
        let book = self.book.read();
        let subject = match target.id {
            Some(id) => book.players.get(&id),
            None => book.waiting.get(&target.name.to_ascii_lowercase()),
        };
        let mut out = vec![say!("{}{}", Name(&target.name), target.id.map(|id| Quiet(format!(" ({id})"))))];
        for a in subject.into_iter().flat_map(|s| &s.ranks) {
            let until = a.until.map(|t| say!(", for another {}", Detail(duration(t.saturating_sub(now())))));
            out.push(say!("rank {} for {}{}", Name(&a.rank), self.placed(&a.at), until).row());
        }
        out.push(say!("rank {} for the Network, like everybody", Name(DEFAULT)).row());
        out.extend(subject.into_iter().flat_map(|s| &s.rules).map(|r| self.rule(r).row()));
        for d in book.delegations.iter().filter(|d| target.id.is_some_and(|id| d.to == Holder::Player(id))) {
            out.push(say!("may hand out {} for {}", joined(d.permissions.iter().map(Name), ", "), self.placed(&d.at)).row());
        }
        out
    }

    fn rule(&self, r: &Rule) -> Message {
        say!("{} {} in {}", if r.allow { "allow" } else { "deny" }, Name(&r.permission), self.placed(&r.at))
    }

    /// `Instance survival/main`
    pub(crate) fn placed(&self, at: &At) -> Message {
        let shown = self.shown(at);
        match shown.split_once(' ') {
            Some((kind, name)) if *at != At::Network => say!("{} {}", kind, Name(name)),
            _ => shown.into(),
        }
    }

    pub fn describe_restrictions(&self) -> Vec<Message> {
        let book = self.book.read();
        let line = |r: &Restriction| match r.except.is_empty() {
            true => say!("{}", Name(&r.permission)),
            false => say!("{}, except with the rank {}", Name(&r.permission), joined(r.except.iter().map(Detail), " or ")),
        };
        book.restrictions.iter().map(line).collect()
    }

    pub fn describe_delegations(&self) -> Vec<Message> {
        let book = self.book.read();
        let line = |d: &Delegation| {
            let who = self.holder(&book, &d.to).unwrap_or_default();
            say!("{} may hand out {} for {}", Name(who), joined(d.permissions.iter().map(Detail), ", "), self.placed(&d.at))
        };
        book.delegations.iter().map(line).collect()
    }

    /// Whether anything is said for exactly this place.
    pub(crate) fn counts_at(&self, at: &At) -> bool {
        let book = self.book.read();
        let players = book.players.values().chain(book.waiting.values());
        book.ranks.values().any(|r| r.rules.iter().any(|r| r.at == *at))
            || players.into_iter().any(|s| s.rules.iter().any(|r| r.at == *at) || s.ranks.iter().any(|a| a.at == *at))
            || book.delegations.iter().any(|d| d.at == *at)
    }

    /// `/perm why`
    pub fn explain(&self, target: &Target, permission: &str, place: Option<&Place>) -> Vec<Message> {
        let place_name = place.map_or_else(|| "the whole Network".into(), Place::address);
        let Decision { winner, overruled } = self.decide(target.id.unwrap_or_default(), permission, place);
        let verdict = if winner.allow { "allowed" } else { "denied" };
        let mut out = vec![
            say!("{} is {} {} in {}", &target.name, verdict, Name(permission), Name(place_name)),
            say!("Decided by: {}", self.reason(&winner, &target.name)).row(),
        ];
        if !overruled.is_empty() {
            out.push(Message::from("It takes precedence over:").row());
            out.extend(overruled.iter().map(|f| say!("- {}", self.reason(f, &target.name)).row()));
        }
        out
    }

    fn reason(&self, f: &Found, who: &str) -> Message {
        let rule = say!("{} {}", if f.allow { "allow" } else { "deny" }, Name(&f.permission));
        match &f.source {
            Source::Direct => say!("{}, set on {} for {}", rule, who, self.placed(&f.at)),
            Source::Rank { path, granted, until } => {
                let owner = path.last().map_or("", String::as_str);
                let inherited = (path.len() > 1).then(|| say!(", inherited through {}", joined(path.iter().map(Name), " → ")));
                let from = match path[0] == DEFAULT {
                    true => ", which everybody has".into(),
                    false => say!(", granted for {}", self.placed(granted)),
                };
                let left = until.map(|until| say!(" for another {}", Detail(duration(until.saturating_sub(now())))));
                say!("{}, from the rank {} for {}{}{}{}", rule, Name(owner), self.placed(&f.at), inherited, from, left)
            }
            Source::Restriction => say!("the Network restricts {}, which no other rule can change", Name(&f.permission)),
            Source::Declared(plugin) => {
                let who = if f.allow { "everybody" } else { "nobody" };
                say!("no rule, and the plugin {} gives it to {} by default", Name(plugin), who)
            }
            Source::Open => "no rule, and the server gives it to everybody by default".into(),
            Source::Nothing => "no rule allows it".into(),
        }
    }
}

/// `1d12h`
pub fn duration(seconds: u64) -> String {
    let parts = [("d", seconds / 86400), ("h", seconds / 3600 % 24), ("m", seconds / 60 % 60), ("s", seconds % 60)];
    let out: String = parts.iter().filter(|p| p.1 > 0).take(2).map(|p| format!("{}{}", p.1, p.0)).collect();
    if out.is_empty() { "0s".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::Disk;
    use std::sync::Arc;

    struct Desk {
        p: Permissions,
        folder: std::path::PathBuf,
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            self.p.settle();
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn place(service: &str, instance: &str) -> Place {
        Place { id: format!("{service}.{instance}"), service: service.into(), instance: instance.into() }
    }

    fn open(folder: &std::path::Path, online: bool) -> Permissions {
        let places = vec![place("survival", "main"), place("survival", "two"), place("lobby", "main")];
        Permissions::open(folder, places, online, Arc::new(Disk::start().unwrap())).unwrap()
    }

    impl Desk {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("atomic-permissions-{}", Uuid::new_v4()));
            Self { p: open(&folder, false), folder }
        }

        fn id(&self, name: &str) -> Uuid {
            self.p.find(name).unwrap().0
        }

        fn by(&self, actor: &str, line: &str) -> Result<String, String> {
            let actor = match actor {
                "console" => Actor::Console,
                name => Actor::Player { id: self.id(name), name: name.into() },
            };
            let w: Vec<&str> = line.split(' ').collect();
            let at = |w: &[&str]| match w {
                [.., "--service", s] => At::Service((*s).into()),
                [.., "--instance", i] => At::Instance(i.replace('/', ".")),
                _ => At::Network,
            };
            let who = |n: &str| self.p.target(n).unwrap();
            let allow = |w: &str| match w {
                "allow" => Some(true),
                "deny" => Some(false),
                _ => None,
            };
            let change = match w[..] {
                ["create", rank] => Change::CreateRank { rank: rank.into() },
                ["parent", rank, parent] => Change::AddParent { rank: rank.into(), parent: parent.into() },
                ["grant", n, rank, ..] => Change::Grant { to: who(n), rank: rank.into(), at: at(&w), until: None },
                ["revoke", n, rank, ..] => Change::Revoke { from: who(n), rank: rank.into(), at: at(&w) },
                ["rank", a, rank, p, ..] => {
                    Change::RankRule { rank: rank.into(), permission: p.into(), allow: allow(a), at: at(&w) }
                }
                ["user", a, n, p, ..] => Change::PlayerRule { player: who(n), permission: p.into(), allow: allow(a), at: at(&w) },
                ["restrict", p, ref except @ ..] => {
                    Change::Restrict { permission: p.into(), except: except.iter().map(|s| (*s).into()).collect() }
                }
                ["delegate", rank, p, ..] => Change::Delegate { to: Holder::Rank(rank.into()), permission: p.into(), at: at(&w) },
                _ => panic!("{line}"),
            };
            Ok(self.p.change(&actor, change)?.plain())
        }

        fn run(&self, lines: &str) {
            for line in lines.lines().map(str::trim).filter(|l| !l.is_empty()) {
                self.by("console", line).unwrap();
            }
        }

        fn has(&self, name: &str, permission: &str, at: &str) -> bool {
            let place = self.p.place(at);
            assert!(place.is_some() || at.is_empty());
            self.p.has(self.id(name), permission, place.as_deref())
        }

        fn why(&self, name: &str, permission: &str, at: &str) -> String {
            let all = self.p.explain(&self.p.target(name).unwrap(), permission, self.p.place(at).as_deref());
            all.iter().map(Message::to_string).collect::<Vec<_>>().join("\n")
        }
    }

    const MODE: &str = "minecraft.command.gamemode";

    #[test]
    fn the_example_of_the_plan() {
        let d = Desk::new();
        d.run(&format!(
            "create member
             create moderator
             parent moderator member
             rank allow moderator {MODE}
             grant Alice moderator --service survival
             user deny Alice {MODE} --instance survival/main"
        ));
        assert!(!d.has("Alice", MODE, "survival/main"));
        assert!(d.has("Alice", MODE, "survival/two"));
        assert!(!d.has("Alice", MODE, "lobby/main") && !d.has("Alice", MODE, ""));
        assert_eq!(
            d.why("Alice", MODE, "survival/main"),
            format!(
                "Alice is denied {MODE} in survival/main\n\
                 \x20 Decided by: deny {MODE}, set on Alice for Instance survival/main\n\
                 \x20 It takes precedence over:\n\
                 \x20 - allow {MODE}, from the rank moderator for Service survival, granted for Service survival"
            )
        );
    }

    #[test]
    fn everybody_has_the_default_rank_and_admins_have_everything() {
        let d = Desk::new();
        assert!(d.has("Bob", "minecraft.command.list", "lobby/main") && d.has("Bob", super::super::SWITCH, ""));
        assert!(!d.has("Bob", "minecraft.command.op", "lobby/main") && !d.has("Bob", "some.plugin", "lobby/main"));
        d.run("grant Bob admin");
        assert!(d.has("Bob", "minecraft.command.op", "lobby/main") && d.has("Bob", "some.plugin", ""));
        d.run("revoke Bob admin");
        assert!(!d.has("Bob", "minecraft.command.op", "lobby/main"));
    }

    #[test]
    fn ties_go_to_the_player_and_then_to_no() {
        let d = Desk::new();
        d.run("create a\ncreate b\nrank allow a x.y\nrank deny b x.*\ngrant Bob a\ngrant Bob b");
        assert!(!d.has("Bob", "x.y", "lobby/main"));
        d.run("user allow Bob x.y");
        assert!(d.has("Bob", "x.y", "lobby/main"));
        // A narrower rule of a rank beats a wider one of the player.
        d.run("rank deny a x.y --service lobby");
        assert!(!d.has("Bob", "x.y", "lobby/main") && d.has("Bob", "x.y", "survival/main"));
    }

    #[test]
    fn inheritance_has_no_circles_and_is_explained() {
        let d = Desk::new();
        d.run("create a\ncreate b\ncreate c\ncreate d\nparent a b\nparent b c\nparent a d\nparent d c\nrank allow c x\ngrant Bob a");
        assert!(d.has("Bob", "x", ""));
        assert!(d.why("Bob", "x", "").contains("from the rank c for the Network, inherited through a → b → c"));
        assert_eq!(d.by("console", "parent c a").unwrap_err(), "c would inherit from itself: c → a → b → c");
        assert!(d.by("console", "parent a a").is_err());
        assert!(d.by("console", "parent a nobody").is_err());
        assert!(d.has("Bob", "x", ""));
    }

    #[test]
    fn restrictions_beat_local_rules() {
        let d = Desk::new();
        d.run("create staff\ngrant Eve staff\ngrant Bob staff --service lobby\ngrant Root admin");
        d.run("user allow Bob x --instance lobby/main\nuser allow Eve x\nuser allow Root x\nrestrict x staff");
        assert!(!d.has("Bob", "x", "lobby/main"), "the rank has to be for the whole Network");
        assert!(d.has("Eve", "x", "lobby/main") && !d.has("Root", "x", "lobby/main"));
        let why = d.why("Bob", "x", "lobby/main");
        assert!(why.contains("Decided by: the Network restricts x") && why.contains("- allow x, set on Bob for Instance lobby/main"), "{why}");
    }

    #[test]
    fn grants_run_out() {
        let d = Desk::new();
        d.run("create vip\nrank allow vip fly");
        let grant = |until| Change::Grant { to: d.p.target("Bob").unwrap(), rank: "vip".into(), at: At::Network, until };
        d.p.change(&Actor::Console, grant(Some(now() + 1))).unwrap();
        assert!(d.has("Bob", "fly", ""));
        let epoch = d.p.epoch();
        std::thread::sleep(std::time::Duration::from_millis(2100));
        assert_ne!(d.p.epoch(), epoch);
        assert!(!d.has("Bob", "fly", ""));
        assert!(d.p.history(1)[0].plain().contains("it ran out"));
    }

    #[test]
    fn delegates_only_hand_out_what_they_were_given() {
        let d = Desk::new();
        d.run(&format!(
            "create helper
             create mod
             create builder
             parent mod helper
             rank allow helper shop.refund
             rank allow mod {MODE}
             rank allow builder minecraft.command.fill
             grant Mia mod --network
             grant Root admin
             delegate mod shop.* --service survival
             delegate mod {MODE} --service survival"
        ));
        assert!(d.p.manages_something(&Actor::Player { id: d.id("Mia"), name: "Mia".into() }));
        assert!(!d.p.manages_something(&Actor::Player { id: d.id("Bob"), name: "Bob".into() }));
        d.by("Mia", "grant Bob helper --instance survival/two").unwrap();
        d.by("Mia", "user deny Bob shop.sell --service survival").unwrap();
        d.by("Mia", "revoke Bob helper --instance survival/two").unwrap();
        for (line, why) in [
            ("grant Bob helper", "for the Network"),
            ("grant Bob helper --service lobby", "for Service lobby"),
            ("grant Bob builder --service survival", "minecraft.command.fill"),
            // It would pass on the right to hand things out.
            ("grant Bob mod --service survival", "rights over other permissions"),
            ("grant Bob admin --service survival", "hand out *"),
            ("user allow Bob minecraft.command.op --service survival", "minecraft.command.op"),
            ("user allow Bob * --service survival", "hand out *"),
            ("user deny Root shop.sell --service survival", "Root manages permissions"),
            ("rank allow helper shop.free", "need atomicmc.permissions.manage"),
            ("create friends", "need atomicmc.permissions.manage"),
        ] {
            let refused = d.by("Mia", line).unwrap_err();
            assert!(refused.contains(why), "{line}: {refused}");
        }
        assert!(d.by("Bob", "grant Bob helper --service survival").is_err());
    }

    #[test]
    fn a_grant_for_one_place_does_not_manage_permissions() {
        let d = Desk::new();
        d.run("grant Bob admin --service survival");
        assert!(d.has("Bob", MANAGE, "survival/main"));
        assert!(d.by("Bob", "grant Bob admin").is_err());
        assert!(d.by("Bob", "grant Eve admin --service survival").is_err());
    }

    #[test]
    fn it_is_all_there_after_a_restart() {
        let d = Desk::new();
        d.run("create a\nrank allow a x --service lobby\ngrant Bob a\nrestrict y");
        d.p.settle();
        let again = open(&d.folder, false);
        assert_eq!(*again.book.read(), *d.p.book.read());
        assert!(again.has(d.id("Bob"), "x", again.place("lobby/main").as_deref()));
        std::fs::write(d.folder.join("permissions.json"), "{").unwrap();
        let places = Vec::new();
        assert!(Permissions::open(&d.folder, places, false, Arc::new(Disk::start().unwrap())).is_err());
    }

    #[test]
    fn unknown_names_get_theirs_when_they_join() {
        let folder = std::env::temp_dir().join(format!("atomic-permissions-{}", Uuid::new_v4()));
        let d = Desk { p: open(&folder, true), folder };
        let target = d.p.target("Carol").unwrap();
        assert_eq!(target.id, None);
        let grant = Change::Grant { to: target, rank: "admin".into(), at: At::Network, until: None };
        assert!(d.p.change(&Actor::Console, grant).unwrap().plain().contains("the first who does"));
        let id = Uuid::new_v4();
        assert!(!d.p.has(id, "x", None));
        d.p.joined(id, "CAROL");
        assert!(d.p.has(id, "x", None));
        assert_eq!(d.p.find("carol"), Some((id, "CAROL".into())));
    }

    #[test]
    fn the_heaviest_rank_is_shown() {
        let d = Desk::new();
        d.run("create vip\ncreate mod\ngrant Bob vip\ngrant Bob mod --service lobby");
        let set = |rank: &str, weight, prefix: &str| {
            d.p.change(&Actor::Console, Change::Weight { rank: rank.into(), weight }).unwrap();
            d.p.change(&Actor::Console, Change::Prefix { rank: rank.into(), prefix: prefix.into() }).unwrap();
        };
        set("vip", 5, "&6VIP ");
        set("mod", 9, "[&aMod&r] ");
        let shown = |at| d.p.shown_rank(d.id("Bob"), d.p.place(at).as_deref());
        assert_eq!((shown("survival/main").name.as_str(), shown("lobby/main").name.as_str()), ("vip", "mod"));
        assert_eq!(shown("survival/main").prefix.to_json(), r#"{"text":"VIP ","color":"gold"}"#);
        assert_eq!(shown("lobby/main").prefix.plain(), "[Mod] ");
        assert_eq!(d.p.shown_rank(d.id("Eve"), None).name, "default");
    }

    #[test]
    fn players_of_bedrock_get_a_rank_before_they_join() {
        // The proxy decides their id, so it cannot be worked out from the name.
        let d = Desk::new();
        d.run("create vip\ngrant .Other_2 vip");
        let id = Uuid::from_u128(7);
        d.p.joined(id, ".Other_2");
        assert_eq!(d.p.shown_rank(id, None).name, "vip");
        assert!(d.p.target("../x").is_err());
    }

    #[test]
    fn names_of_permissions() {
        for good in ["*", "a", "a.b", "a.*", "shop.buy-1_x.*"] {
            assert!(valid_permission(good), "{good}");
        }
        for bad in ["", "A", "a..b", ".a", "a.", "*.a", "a*", "a b", "a.**"] {
            assert!(!valid_permission(bad), "{bad}");
        }
        assert!(matches("a.*", "a.b.c") && !matches("a.*", "a") && !matches("a.*", "ab.c") && matches("*", "a"));
    }
}

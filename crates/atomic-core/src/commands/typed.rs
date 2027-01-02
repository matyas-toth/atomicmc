//! Commands from a description: the server's own ones and those of plugins. The same description parses a line,
//! completes it, and becomes part of the command tree clients get.

use crate::messages::{Message, Name, Quiet, Translated, say};
use crate::permissions::{At, Permissions, Target};
use atomic_plugin_api::{ArgKind, ArgValue, BlockPos, CommandSpec, Dimension, Player, PlayerId, Suggestion};
use atomic_protocol::types::PacketWriter;
use std::ops::Range;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Api(ArgKind),
    /// A player by name or id, also one who has not joined yet.
    Somebody,
    Rank,
    /// A Service or an Instance, such as `survival` or `survival/main`.
    Place,
    /// Several ranks up to the end of the line.
    Ranks,
    Permission,
    /// `--service survival --for 7d`
    Options { time: bool },
    /// A World of the Instance, also one that is not loaded.
    World,
    /// A plugin that runs here, or one that could. Whether it exists is found out when something is done with it.
    Plugin { running: bool },
    /// Something in this folder of the server.
    File(&'static str),
    Npc,
    /// What `/skin` can be: a name, an address, or `clear`.
    Skin,
    /// With `page`, one page of it can be meant: `shop:2`.
    Hologram { page: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Api(ArgValue),
    Somebody(Target),
    Ranks(Vec<String>),
    Options { at: Option<At>, seconds: Option<u64> },
}

impl Value {
    pub fn text(&self) -> &str {
        match self {
            Value::Api(ArgValue::Text(s)) => s,
            _ => "",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: String,
    pub kind: Kind,
    pub optional: bool,
}

/// Who carries a command out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Server(super::builtin::Do),
    /// By place in the list of plugins of the Instance, and the number the plugin gave it.
    Plugin(usize, u32),
}

/// What is asked of somebody who wants to use a command.
#[derive(Clone, Debug, PartialEq)]
pub enum Needs {
    Nothing,
    Permission(String),
    /// Managing at least some permissions.
    Managing,
    /// Managing Worlds, or going to at least one of them.
    SomeWorld,
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub name: String,
    pub about: String,
    pub needs: Needs,
    pub args: Vec<Arg>,
    pub run: Option<Owner>,
    pub subs: Vec<Spec>,
    /// What is typed behind it stays between the player and the plugin.
    pub secret: bool,
    /// Whether a plugin lets the console run it. Those of the server have their own way there.
    pub console: bool,
}

/// A slash in front is part of the name, as in `//set`.
pub fn valid_name(name: &str) -> bool {
    let name = name.strip_prefix('/').unwrap_or(name);
    (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

impl Spec {
    /// The commands of a plugin with their other names, checked.
    pub fn of_plugin(plugin: usize, spec: &CommandSpec) -> Result<Vec<Spec>, String> {
        fn one(plugin: usize, spec: &CommandSpec, path: &str, console: bool) -> Result<Vec<Spec>, String> {
            let path = format!("{path}{}", spec.name);
            let console = console || spec.console;
            let bad = |why: &str| Err(format!("command {path}: {why}"));
            if let Some(name) = [&spec.name].into_iter().chain(&spec.aliases).find(|n| !valid_name(n)) {
                return bad(&format!("{name:?} is no command name. Use lower case letters, digits, - and _"));
            }
            if !spec.subcommands.is_empty() && !spec.args.is_empty() {
                return bad("it has subcommands, so it cannot have arguments of its own");
            }
            if spec.subcommands.is_empty() && spec.handler.is_none() {
                return bad("it does nothing. Give it a handler or subcommands");
            }
            for (i, arg) in spec.args.iter().enumerate() {
                let rest = &spec.args[i + 1..];
                if matches!(arg.kind, ArgKind::Text | ArgKind::Line { .. }) && !rest.is_empty() {
                    return bad(&format!("the text {:?} has to be the last argument", arg.name));
                }
                if arg.optional && rest.iter().any(|a| !a.optional) {
                    return bad(&format!("only optional arguments can follow the optional {:?}", arg.name));
                }
                if arg.name.is_empty() || spec.args[..i].iter().any(|a| a.name == arg.name) {
                    return bad(&format!("the argument name {:?} is empty or used twice", arg.name));
                }
            }
            if let Some(p) = spec.permission.as_ref().filter(|p| !crate::permissions::valid_permission(p)) {
                return bad(&format!("{p:?} is no permission"));
            }
            let mut subs = Vec::new();
            for sub in &spec.subcommands {
                subs.extend(one(plugin, sub, &format!("{path} "), console)?);
            }
            for (i, sub) in subs.iter().enumerate() {
                if subs[..i].iter().any(|s| s.name == sub.name) {
                    return bad(&format!("there are two subcommands {}", sub.name));
                }
            }
            let args = spec.args.iter().map(|a| Arg { name: a.name.clone(), kind: Kind::Api(a.kind.clone()), optional: a.optional });
            let main = Spec {
                name: spec.name.clone(),
                about: spec.description.clone(),
                needs: spec.permission.clone().map_or(Needs::Nothing, Needs::Permission),
                args: args.collect(),
                run: spec.handler.map(|h| Owner::Plugin(plugin, h)),
                subs,
                secret: spec.secret,
                console,
            };
            let others = spec.aliases.iter().map(|name| Spec { name: name.clone(), ..main.clone() }).collect::<Vec<_>>();
            Ok([main].into_iter().chain(others).collect())
        }
        one(plugin, spec, "/", false)
    }

    /// `<player> [<amount>]`
    fn usage(&self) -> String {
        if !self.subs.is_empty() {
            let names: Vec<&str> = self.subs.iter().map(|s| s.name.as_str()).collect();
            let names = names.join("|");
            return if self.run.is_some() { format!("[{names}]") } else { format!("({names})") };
        }
        let one = |a: &Arg| match (&a.kind, a.optional) {
            (Kind::Options { time }, _) => {
                format!("[--network|--service <name>|--instance <name>]{}", if *time { " [--for <time>]" } else { "" })
            }
            (_, true) => format!("[<{}>]", a.name),
            _ => format!("<{}>", a.name),
        };
        self.args.iter().map(one).collect::<Vec<_>>().join(" ")
    }
}

/// What the arguments are read against.
pub trait World {
    fn permissions(&self) -> &Permissions;
    /// Whether whoever types may use this.
    fn may(&self, needs: &Needs) -> bool;
    /// Everybody in the same Instance.
    fn players(&self) -> Vec<(Uuid, String)>;
    /// Services and Instances one can go to.
    fn destinations(&self) -> Vec<String>;
    /// Worlds of the Instance one can go to.
    fn worlds(&self) -> Vec<String> {
        Vec::new()
    }
    /// Plugins that run here, or those that could and do not.
    fn plugins(&self, _running: bool) -> Vec<String> {
        Vec::new()
    }
    /// What there is in a folder of the server.
    fn files(&self, _folder: &str) -> Vec<String> {
        Vec::new()
    }
    fn npcs(&self) -> Vec<String> {
        Vec::new()
    }
    fn holograms(&self) -> Vec<String> {
        Vec::new()
    }
    /// Where `~` counts from.
    fn position(&self) -> Option<[f64; 3]>;
}

/// What is wrong with a line, and where.
#[derive(Debug, PartialEq)]
pub struct Wrong {
    pub message: Message,
    pub at: usize,
}

pub struct Parsed<'a> {
    pub spec: &'a Spec,
    pub values: Vec<Option<Value>>,
}

/// What could go on where a line ends.
#[derive(Debug, PartialEq)]
pub enum Next {
    List(Vec<Suggestion>),
    /// Ask the plugin: the number of the provider and what came before.
    Plugin { plugin: usize, provider: u32, previous: Vec<Option<ArgValue>> },
}

fn wrong<T>(at: usize, message: impl Into<Message>) -> Result<T, Wrong> {
    Err(Wrong { message: message.into(), at })
}

/// A word up to the next space, or something in quotes. The second is the place behind it.
fn word(line: &str, from: usize) -> Result<(String, usize), Wrong> {
    let rest = &line[from..];
    let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        let end = rest.find(' ').map_or(line.len(), |i| from + i);
        return Ok((line[from..end].into(), end));
    };
    let mut out = String::new();
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            let end = from + i + 1;
            return if line[end..].is_empty() || line[end..].starts_with(' ') { Ok((out, end)) } else { wrong(end, "Expected a space here") };
        } else {
            out.push(c);
        }
    }
    wrong(line.len(), "The quotes are not closed")
}

fn skip(line: &str, from: usize) -> usize {
    from + line[from..].len() - line[from..].trim_start_matches(' ').len()
}

/// `1d12h` as seconds.
pub fn seconds(s: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut number = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            'w' => 604_800,
            _ => return None,
        };
        total = total.checked_add(number.parse::<u64>().ok()?.checked_mul(unit)?)?;
        number.clear();
    }
    (number.is_empty() && total > 0).then_some(total)
}

fn dimension(name: &str) -> Option<Dimension> {
    match name.trim_start_matches("minecraft:") {
        "overworld" => Some(Dimension::Overworld),
        "the_nether" => Some(Dimension::TheNether),
        "the_end" => Some(Dimension::TheEnd),
        _ => None,
    }
}

const FLAGS: [&str; 4] = ["--network", "--service", "--instance", "--for"];

struct Line<'a, W> {
    line: &'a str,
    world: &'a W,
}

impl<W: World> Line<'_, W> {
    /// Read an argument. Gives back where it ends.
    fn read(&self, kind: &Kind, from: usize) -> Result<(Value, usize), Wrong> {
        let line = self.line;
        let text = |s: String| Value::Api(ArgValue::Text(s));
        let to_end = || line[from..].trim_end().to_string();
        let api = match kind {
            Kind::Api(api) => api,
            Kind::Somebody => {
                let (who, end) = word(line, from)?;
                return match self.world.permissions().target(&who) {
                    Ok(t) => Ok((Value::Somebody(t), end)),
                    Err(why) => wrong(from, why),
                };
            }
            Kind::Rank => {
                let (name, end) = word(line, from)?;
                if !self.world.permissions().rank_names().contains(&name) {
                    return wrong(from, say!("There is no rank {}", Name(name)));
                }
                return Ok((text(name), end));
            }
            Kind::Place => {
                let (name, end) = word(line, from)?;
                let permissions = self.world.permissions();
                if !permissions.services().contains(&name) && permissions.place(&name).is_none() {
                    return wrong(from, say!("There is no Service or Instance {}", Name(name)));
                }
                return Ok((text(name), end));
            }
            Kind::Ranks => {
                let names: Vec<String> = to_end().split_whitespace().map(String::from).collect();
                let known = self.world.permissions().rank_names();
                if let Some(name) = names.iter().find(|n| !known.contains(n)) {
                    return wrong(from, say!("There is no rank {}", Name(name)));
                }
                return Ok((Value::Ranks(names), line.len()));
            }
            Kind::Permission => {
                let (name, end) = word(line, from)?;
                if !crate::permissions::valid_permission(&name) {
                    return wrong(from, "A permission is lower case words with dots, such as shop.buy or shop.*");
                }
                return Ok((text(name), end));
            }
            Kind::Options { time } => return self.options(*time, from),
            Kind::World => {
                let (name, end) = word(line, from)?;
                if !self.world.worlds().contains(&name) {
                    return wrong(from, say!("There is no World {}", Name(name)));
                }
                return Ok((text(name), end));
            }
            Kind::Plugin { .. } => {
                let (name, end) = word(line, from)?;
                if name.starts_with('-') {
                    return wrong(from, "The name of the plugin comes first");
                }
                return Ok((text(name), end));
            }
            // Whether it is there shows when the command looks for it.
            Kind::Npc | Kind::Hologram { .. } => {
                let (name, end) = word(line, from)?;
                return Ok((text(name), end));
            }
            // Names of files may have spaces.
            Kind::File(_) | Kind::Skin => return Ok((text(to_end().trim_matches('"').to_string()), line.len())),
        };
        if let ArgKind::Text | ArgKind::Line { .. } = api {
            return Ok((text(to_end()), line.len()));
        }
        if let ArgKind::BlockPos = api {
            return self.block_pos(from);
        }
        let (typed, end) = word(line, from)?;
        let value = match api {
            ArgKind::Integer { min, max } => {
                let Ok(n) = typed.parse::<i64>() else { return wrong(from, say!("Expected a whole number, not {}", Name(typed))) };
                if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                    return wrong(from, say!("Expected a number {}, not {}", range(min, max), Name(n)));
                }
                ArgValue::Integer(n)
            }
            ArgKind::Decimal { min, max } => {
                let Some(n) = typed.parse::<f64>().ok().filter(|n| n.is_finite()) else {
                    return wrong(from, say!("Expected a number, not {}", Name(typed)));
                };
                if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                    return wrong(from, say!("Expected a number {}, not {}", range(min, max), Name(n)));
                }
                ArgValue::Decimal(n)
            }
            ArgKind::Boolean => match typed.as_str() {
                "true" => ArgValue::Boolean(true),
                "false" => ArgValue::Boolean(false),
                _ => return wrong(from, say!("Expected true or false, not {}", Name(typed))),
            },
            ArgKind::Choice { values } => match values.iter().find(|v| v.eq_ignore_ascii_case(&typed)) {
                Some(v) => ArgValue::Text(v.clone()),
                None => return wrong(from, say!("Expected one of {}, not {}", values.join(", "), Name(typed))),
            },
            ArgKind::Player => match self.world.players().into_iter().find(|p| p.1.eq_ignore_ascii_case(&typed)) {
                Some((id, name)) => ArgValue::Player(Player { id: PlayerId(id), name }),
                None => return wrong(from, say!("{} is not here", Name(typed))),
            },
            ArgKind::KnownPlayer => match self.world.permissions().known(&typed) {
                Some((id, name)) => ArgValue::Player(Player { id: PlayerId(id), name }),
                None => return wrong(from, say!("Nobody named {} has joined yet", Name(typed))),
            },
            ArgKind::Destination => {
                let typed = typed.to_ascii_lowercase();
                if !self.world.destinations().contains(&typed) {
                    return wrong(from, say!("Unknown Instance or Service: {}", Name(typed)));
                }
                ArgValue::Text(typed)
            }
            ArgKind::Item => match atomic_data::item_id_by_name(typed.trim_start_matches("minecraft:")).filter(|i| *i != 0) {
                Some(_) => ArgValue::Text(format!("minecraft:{}", typed.trim_start_matches("minecraft:"))),
                None => return wrong(from, say!("There is no item {}", Name(typed))),
            },
            ArgKind::Block => match atomic_data::block_state::parse_block_state(&typed) {
                Ok(state) => ArgValue::Text(crate::plugins::values::block(state).0),
                Err(_) => return wrong(from, say!("There is no block {}", Name(typed))),
            },
            ArgKind::Dimension => match dimension(&typed) {
                Some(d) => ArgValue::Dimension(d),
                None => return wrong(from, say!("There is no dimension {}", Name(typed))),
            },
            ArgKind::Duration => match seconds(&typed) {
                Some(s) => ArgValue::Seconds(s),
                None => return wrong(from, say!("Expected a time such as 90s, 15m, 12h or 7d, not {}", Name(typed))),
            },
            // The plugin checks a dynamic one itself.
            ArgKind::Word | ArgKind::Dynamic { .. } | ArgKind::Text | ArgKind::Line { .. } | ArgKind::BlockPos => ArgValue::Text(typed),
        };
        Ok((Value::Api(value), end))
    }

    fn block_pos(&self, from: usize) -> Result<(Value, usize), Wrong> {
        let mut at = from;
        let mut out = [0; 3];
        for (k, axis) in ["x", "y", "z"].iter().enumerate() {
            at = skip(self.line, at);
            let (typed, end) = word(self.line, at)?;
            let (base, rest) = match typed.strip_prefix('~') {
                Some(rest) => match self.world.position() {
                    Some(p) => (p[k], if rest.is_empty() { "0" } else { rest }),
                    None => return wrong(at, "~ needs somebody in the world"),
                },
                None => (0.0, typed.as_str()),
            };
            let value = if typed.starts_with('~') { rest.parse::<f64>().ok() } else { rest.parse::<i32>().ok().map(f64::from) };
            let Some(value) = value.filter(|v| v.abs() < 3.0e7) else {
                return wrong(at, if typed.is_empty() { say!("The {} coordinate is missing", *axis) } else { say!("{} is no {} coordinate", Name(typed), *axis) });
            };
            out[k] = (base + value).floor() as i32;
            at = end;
        }
        Ok((Value::Api(ArgValue::BlockPos(BlockPos::new(out[0], out[1], out[2]))), at))
    }

    fn options(&self, time: bool, from: usize) -> Result<(Value, usize), Wrong> {
        let (mut place, mut duration) = (None, None);
        let mut at = from;
        while at < self.line.len() {
            let start = at;
            let (flag, end) = word(self.line, at)?;
            let value = skip(self.line, end);
            let mut take = |what: &str| {
                let (v, end) = word(self.line, value)?;
                at = end;
                if v.is_empty() { wrong(value, say!("{} needs {}", Name(&flag), what)) } else { Ok(v) }
            };
            let new = match flag.as_str() {
                "--network" => {
                    at = end;
                    At::Network
                }
                "--service" => {
                    let name = take("the name of a Service")?;
                    if !self.world.permissions().services().contains(&name) {
                        return wrong(value, say!("There is no Service {}", Name(name)));
                    }
                    At::Service(name)
                }
                "--instance" => {
                    let name = take("an Instance such as survival/main")?;
                    match self.world.permissions().place(&name) {
                        Some(p) => At::Instance(p.id.clone()),
                        None => return wrong(value, say!("There is no Instance {}", Name(name))),
                    }
                }
                "--for" if time => {
                    let typed = take("a time such as 7d")?;
                    let Some(s) = seconds(&typed) else {
                        return wrong(value, say!("Expected a time such as 90s, 15m, 12h or 7d, not {}", Name(typed)));
                    };
                    duration = Some(s);
                    at = skip(self.line, at);
                    continue;
                }
                _ => return wrong(start, say!("Expected --network, --service, --instance{}, not {}", if time { " or --for" } else { "" }, Name(flag))),
            };
            if place.replace(new).is_some() {
                return wrong(start, "Only one place at a time");
            }
            at = skip(self.line, at);
        }
        Ok((Value::Options { at: place, seconds: duration }, self.line.len()))
    }

    fn proposals(&self, kind: &Kind, typed: &str) -> (usize, Vec<Suggestion>) {
        let ids = |l: &mut dyn Iterator<Item = &'static str>| l.map(|n| format!("minecraft:{n}").into()).collect::<Vec<Suggestion>>();
        let permissions = self.world.permissions();
        let list = match kind {
            Kind::Somebody => permissions.names().into_iter().map(Into::into).collect(),
            Kind::Rank => permissions.rank_names().into_iter().map(Into::into).collect(),
            Kind::Ranks => {
                let start = typed.rfind(' ').map_or(0, |i| i + 1);
                return (start, permissions.rank_names().into_iter().map(Into::into).collect());
            }
            Kind::Permission => permissions.known_names().into_iter().map(Into::into).collect(),
            Kind::Options { time } => {
                let start = typed.rfind(' ').map_or(0, |i| i + 1);
                let before = typed[..start].split_whitespace().next_back().unwrap_or("");
                let words: Vec<String> = match before {
                    "--service" => permissions.services().into_iter().collect(),
                    "--instance" => permissions.places().map(|p| p.address()).collect(),
                    "--for" => ["1h", "1d", "7d", "30d"].map(String::from).to_vec(),
                    _ => FLAGS[..if *time { 4 } else { 3 }].iter().filter(|f| !typed.contains(**f)).map(|f| (*f).into()).collect(),
                };
                return (start, words.into_iter().map(Into::into).collect());
            }
            Kind::Place => {
                let services = permissions.services().into_iter();
                services.chain(permissions.places().map(|p| p.address())).map(Into::into).collect()
            }
            Kind::World => self.world.worlds().into_iter().map(Into::into).collect(),
            Kind::Plugin { running } => self.world.plugins(*running).into_iter().map(Into::into).collect(),
            Kind::Skin => {
                let names = self.world.players().into_iter().map(|p| p.1.into());
                ["clear".into(), "url".into()].into_iter().chain(names).collect()
            }
            Kind::Npc => self.world.npcs().into_iter().map(Into::into).collect(),
            Kind::Hologram { .. } => self.world.holograms().into_iter().map(Into::into).collect(),
            Kind::File(folder) => self.world.files(folder).into_iter().map(Into::into).collect(),
            Kind::Api(api) => match api {
                ArgKind::Boolean => vec!["true".into(), "false".into()],
                ArgKind::Choice { values } => values.iter().map(|v| v.as_str().into()).collect(),
                ArgKind::Player => self.world.players().into_iter().map(|p| p.1.into()).collect(),
                ArgKind::KnownPlayer => permissions.names().into_iter().map(Into::into).collect(),
                ArgKind::Destination => self.world.destinations().into_iter().map(Into::into).collect(),
                ArgKind::Item => ids(&mut atomic_data::ITEMS.iter().map(|d| d.name).filter(|n| *n != "air")),
                ArgKind::Block => ids(&mut atomic_data::BLOCKS.iter().map(|d| d.name)),
                ArgKind::Dimension => ids(&mut ["overworld", "the_nether", "the_end"].into_iter()),
                ArgKind::Duration => vec!["10m".into(), "1h".into(), "1d".into(), "7d".into()],
                ArgKind::BlockPos => {
                    let start = typed.rfind(' ').map_or(0, |i| i + 1);
                    let left = 3usize.saturating_sub(typed[..start].split_whitespace().count());
                    return (start, (1..=left).map(|n| vec!["~"; n].join(" ").into()).collect());
                }
                _ => Vec::new(),
            },
        };
        (0, list)
    }
}

fn range<T: std::fmt::Display>(min: &Option<T>, max: &Option<T>) -> String {
    match (min, max) {
        (Some(a), Some(b)) => format!("from {a} to {b}"),
        (Some(a), None) => format!("of at least {a}"),
        (None, Some(b)) => format!("of at most {b}"),
        _ => String::new(),
    }
}

fn allowed<'a, W: World>(list: &'a [Spec], world: &W, name: &str) -> Option<&'a Spec> {
    list.iter().find(|s| s.name == name && world.may(&s.needs))
}

/// Whether a line begins with one of these commands, for somebody who may use it.
pub fn knows<W: World>(list: &[Spec], world: &W, line: &str) -> bool {
    allowed(list, world, line.split(' ').next().unwrap_or("")).is_some()
}

/// Read a line without its slash. The first word is one of the commands.
pub fn parse<'a, W: World>(list: &'a [Spec], world: &W, line: &str) -> Result<Parsed<'a>, Wrong> {
    let reader = Line { line, world };
    let (name, mut at) = word(line, 0)?;
    let Some(mut spec) = allowed(list, world, &name) else {
        return Err(Wrong { message: say!("{}", Translated("command.unknown.command")), at: 0 });
    };
    at = skip(line, at);
    while !spec.subs.is_empty() && at < line.len() {
        let (name, end) = word(line, at)?;
        let Some(sub) = allowed(&spec.subs, world, &name) else {
            return wrong(at, format!("Expected {}", spec.usage().trim_matches(['(', ')', '[', ']'])));
        };
        spec = sub;
        at = skip(line, end);
    }
    let missing = |spec: &Spec, at: usize| {
        let begun = line[..at].trim_end();
        wrong(line.len(), say!("Usage: `/{} {}`", begun, spec.usage()))
    };
    let mut values = Vec::with_capacity(spec.args.len());
    for (i, arg) in spec.args.iter().enumerate() {
        if at >= line.len() {
            if arg.optional {
                values.push(None);
                continue;
            }
            let name = Spec { args: spec.args[i..].to_vec(), ..spec.clone() };
            return missing(&name, at);
        }
        let (value, end) = reader.read(&arg.kind, at)?;
        values.push(Some(value));
        at = skip(line, end);
    }
    if at < line.len() {
        return Err(Wrong { message: say!("{}", Translated("command.unknown.argument")), at });
    }
    if spec.run.is_none() {
        return missing(spec, at);
    }
    Ok(Parsed { spec, values })
}

/// The names a line begins with, if what comes behind them is a secret. It does not matter who typed it.
pub fn secret(list: &[Spec], line: &str) -> Option<String> {
    let (mut specs, mut path) = (list, Vec::new());
    for name in line.split_whitespace() {
        let spec = specs.iter().find(|s| s.name == name)?;
        path.push(name);
        if spec.secret {
            return Some(path.join(" "));
        }
        specs = &spec.subs;
    }
    None
}

/// The plugin a command belongs to.
pub fn plugin_of(spec: &Spec) -> Option<usize> {
    match spec.run {
        Some(Owner::Plugin(plugin, _)) => Some(plugin),
        Some(Owner::Server(_)) => None,
        None => spec.subs.iter().find_map(plugin_of),
    }
}

/// Whether the command a line begins with comes from a plugin.
pub fn is_of_plugin<W: World>(list: &[Spec], world: &W, line: &str) -> bool {
    fn of_plugin(s: &Spec) -> bool {
        matches!(s.run, Some(Owner::Plugin(..))) || s.subs.iter().any(of_plugin)
    }
    allowed(list, world, line.split(' ').next().unwrap_or("")).is_some_and(of_plugin)
}

/// The commands a line begins with, without their arguments: `world tp`. They stand in front of the answer.
pub fn path<W: World>(list: &[Spec], world: &W, line: &str) -> String {
    let (mut specs, mut out) = (list, Vec::new());
    for name in line.split_whitespace() {
        let Some(spec) = allowed(specs, world, name) else { break };
        out.push(spec.name.as_str());
        specs = &spec.subs;
    }
    out.join(" ")
}

/// What could be typed at the end of a line, and the part of the line it stands for.
pub fn suggest<W: World>(list: &[Spec], world: &W, line: &str) -> Option<(Range<usize>, Next)> {
    let reader = Line { line, world };
    let mut specs = list;
    let mut at = 0;
    let spec = loop {
        let (name, end) = word(line, at).ok()?;
        if end == line.len() {
            let names = specs.iter().filter(|s| world.may(&s.needs)).map(|s| {
                Suggestion { value: s.name.clone(), tooltip: (!s.about.is_empty()).then(|| s.about.clone()) }
            });
            return Some((at..line.len(), Next::List(fitting(names.collect(), &line[at..]))));
        }
        let spec = allowed(specs, world, &name)?;
        at = skip(line, end);
        if spec.subs.is_empty() {
            break spec;
        }
        specs = &spec.subs;
    };
    let mut previous = Vec::new();
    for arg in &spec.args {
        if let (Kind::Api(ArgKind::Line { provider }), Some(Owner::Plugin(plugin, _))) = (&arg.kind, spec.run) {
            let word = at + line[at..].rfind(' ').map_or(0, |i| i + 1);
            previous.push(Some(ArgValue::Text(line[at..word].trim_end().to_string())));
            return Some((word..line.len(), Next::Plugin { plugin, provider: *provider, previous }));
        }
        // What is still being typed may be wrong; it is only passed over once something comes after it.
        if let Ok((value, end)) = reader.read(&arg.kind, at) {
            if end < line.len() && !matches!(arg.kind, Kind::Options { .. } | Kind::Ranks | Kind::File(_) | Kind::Skin) {
                previous.push(match value {
                    Value::Api(v) => Some(v),
                    _ => None,
                });
                at = skip(line, end);
                continue;
            }
        }
        if let (Kind::Api(ArgKind::Dynamic { provider }), Some(Owner::Plugin(plugin, _))) = (&arg.kind, spec.run) {
            return Some((at..line.len(), Next::Plugin { plugin, provider: *provider, previous }));
        }
        let (start, list) = reader.proposals(&arg.kind, &line[at..]);
        at += start;
        return Some((at..line.len(), Next::List(fitting(list, &line[at..]))));
    }
    None
}

/// Those that go on from what is typed. Something after a `:`, `.`, `_` or `/` counts as a beginning, too.
pub fn fitting(list: Vec<Suggestion>, typed: &str) -> Vec<Suggestion> {
    let typed = typed.to_lowercase();
    let fits = |s: &str| {
        let s = s.to_lowercase();
        s.starts_with(&typed) || s.match_indices([':', '.', '_', '/']).any(|(i, _)| s[i + 1..].starts_with(&typed))
    };
    let mut list: Vec<Suggestion> = list.into_iter().filter(|s| fits(&s.value) && s.value != typed).collect();
    list.truncate(1000);
    list
}

/// `<arguments>` after `/line`, for `/help`.
pub fn help<W: World>(list: &[Spec], world: &W, line: &str) -> Option<Vec<Message>> {
    let show = |begin: &str, s: &Spec| {
        let about = (!s.about.is_empty()).then(|| say!("{}{}", Quiet(" – "), &s.about));
        let usage = s.usage();
        say!("`/{}{}{}{}`{}", begin, &s.name, if usage.is_empty() { "" } else { " " }, usage, about)
    };
    let mut words = line.split_whitespace();
    let Some(first) = words.next() else {
        return Some(list.iter().filter(|s| world.may(&s.needs)).map(|s| show("", s)).collect());
    };
    let mut spec = allowed(list, world, first)?;
    let mut begin = String::new();
    for name in words {
        begin += &format!("{} ", spec.name);
        spec = allowed(&spec.subs, world, name)?;
    }
    if spec.subs.is_empty() {
        return Some(vec![show(&begin, spec)]);
    }
    begin += &format!("{} ", spec.name);
    Some(spec.subs.iter().filter(|s| world.may(&s.needs)).map(|s| show(&begin, s)).collect())
}

/// Nodes of the tree in `ClientboundCommandsPacket`, behind `first` others. Gives back the new roots.
pub fn write_nodes<W: World>(list: &[Spec], world: &W, first: usize, nodes: &mut Vec<Vec<u8>>) -> Vec<i32> {
    list.iter().filter(|s| world.may(&s.needs)).map(|s| write_node(s, world, first, nodes)).collect()
}

fn write_node<W: World>(spec: &Spec, world: &W, first: usize, nodes: &mut Vec<Vec<u8>>) -> i32 {
    let place = nodes.len();
    nodes.push(Vec::new());
    let mut children = write_nodes(&spec.subs, world, first, nodes);
    // From the last argument to the first, because each names the next.
    let mut next: Option<i32> = None;
    for (i, arg) in spec.args.iter().enumerate().rev() {
        let runs = spec.args[i + 1..].iter().all(|a| a.optional);
        next = Some(write_argument(arg, i + 1 == spec.args.len(), runs, next, first, nodes));
    }
    children.extend(next);
    let runs = spec.run.is_some() && spec.args.iter().all(|a| a.optional);
    let mut w = PacketWriter::new();
    w.write_u8(1 | if runs { 4 } else { 0 });
    w.write_varint(children.len() as i32);
    children.iter().for_each(|c| w.write_varint(*c));
    w.write_str(&spec.name);
    nodes[place] = w.into_bytes();
    (first + place) as i32
}

fn write_argument(arg: &Arg, last: bool, runs: bool, next: Option<i32>, first: usize, nodes: &mut Vec<Vec<u8>>) -> i32 {
    let mut w = PacketWriter::new();
    // How the client reads it. It asks the server for suggestions where it cannot know them.
    let asks = !matches!(
        arg.kind,
        Kind::Api(
            ArgKind::Integer { .. } | ArgKind::Decimal { .. } | ArgKind::Boolean | ArgKind::Word | ArgKind::Text | ArgKind::Block
                | ArgKind::BlockPos | ArgKind::Dimension | ArgKind::Item
        )
    );
    w.write_u8(2 | if runs { 4 } else { 0 } | if asks { 16 } else { 0 });
    w.write_varint(next.is_some() as i32);
    next.iter().for_each(|n| w.write_varint(*n));
    w.write_str(&arg.name);
    let (greedy, phrase) = (2, 1);
    match &arg.kind {
        Kind::Api(ArgKind::Integer { min, max }) => {
            let clamp = |v: &Option<i64>| v.map(|v| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
            // What does not fit into 32 bits is a long.
            let long = [min, max].into_iter().flatten().any(|v| i32::try_from(*v).is_err());
            w.write_varint(if long { 4 } else { 3 });
            w.write_u8(min.is_some() as u8 | (max.is_some() as u8) << 1);
            for (exact, clamped) in [(min, clamp(min)), (max, clamp(max))] {
                if let (Some(exact), Some(clamped)) = (exact, clamped) {
                    if long { w.write_i64(*exact) } else { w.write_i32(clamped) }
                }
            }
        }
        Kind::Api(ArgKind::Decimal { min, max }) => {
            w.write_varint(2);
            w.write_u8(min.is_some() as u8 | (max.is_some() as u8) << 1);
            [min, max].into_iter().flatten().for_each(|v| w.write_f64(*v));
        }
        Kind::Api(ArgKind::Boolean) => w.write_varint(0),
        Kind::Api(ArgKind::Word) => [5, phrase].iter().for_each(|v| w.write_varint(*v)),
        Kind::Api(ArgKind::Text | ArgKind::Line { .. }) | Kind::Ranks | Kind::Options { .. } | Kind::File(_) | Kind::Skin => [5, greedy].iter().for_each(|v| w.write_varint(*v)),
        Kind::Api(ArgKind::Block) => w.write_varint(12),
        Kind::Api(ArgKind::BlockPos) => w.write_varint(8),
        Kind::Api(ArgKind::Dimension) => w.write_varint(41),
        Kind::Api(ArgKind::Item) => {
            w.write_varint(46);
            w.write_str("minecraft:item");
        }
        _ if last => [5, greedy].iter().for_each(|v| w.write_varint(*v)),
        // The name of a score holder may have any letters but a space.
        _ => {
            w.write_varint(31);
            w.write_u8(0);
        }
    }
    if asks {
        w.write_str("minecraft:ask_server");
    }
    nodes.push(w.into_bytes());
    (first + nodes.len() - 1) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::Place;
    use crate::disk::Disk;
    use atomic_plugin_api::ArgSpec;
    use std::sync::Arc;

    struct Room(Permissions);

    impl World for Room {
        fn permissions(&self) -> &Permissions {
            &self.0
        }
        fn may(&self, needs: &Needs) -> bool {
            *needs != Needs::Permission("secret".into())
        }
        fn players(&self) -> Vec<(Uuid, String)> {
            vec![(Uuid::nil(), "Alice".into()), (Uuid::max(), "Bob".into())]
        }
        fn destinations(&self) -> Vec<String> {
            vec!["survival".into(), "survival/main".into()]
        }
        fn position(&self) -> Option<[f64; 3]> {
            Some([-1.5, 64.0, 10.5])
        }
    }

    fn room() -> Room {
        let folder = std::env::temp_dir().join(format!("atomic-typed-{}", Uuid::new_v4()));
        let places = vec![Place { id: "s".into(), service: "survival".into(), instance: "main".into() }];
        Room(Permissions::open(&folder, places, false, Arc::new(Disk::start().unwrap())).unwrap())
    }

    fn command(name: &str, args: Vec<(&str, ArgKind, bool)>) -> CommandSpec {
        let args = args.into_iter().map(|(name, kind, optional)| ArgSpec { name: name.into(), kind, optional }).collect();
        CommandSpec { name: name.into(), args, handler: Some(1), ..Default::default() }
    }

    fn number(min: i64, max: i64) -> ArgKind {
        ArgKind::Integer { min: Some(min), max: Some(max) }
    }

    fn commands() -> Vec<Spec> {
        let mut eco = command("eco", vec![]);
        eco.handler = None;
        eco.subcommands = vec![command("give", vec![("to", ArgKind::Player, false), ("n", number(1, 9), false)]), command("hidden", vec![])];
        eco.subcommands[1].permission = Some("secret".into());
        let all = [
            command("pay", vec![("to", ArgKind::Player, false), ("amount", number(1, 100), false), ("note", ArgKind::Text, true)]),
            command("at", vec![("pos", ArgKind::BlockPos, false), ("time", ArgKind::Duration, true)]),
            command("say2", vec![("a", ArgKind::Word, false), ("b", ArgKind::Block, false)]),
            command("mode", vec![("mode", ArgKind::Choice { values: vec!["Easy".into(), "hard".into()] }, false)]),
            command("warp", vec![("x", number(0, 5), false), ("warp", ArgKind::Dynamic { provider: 3 }, false)]),
            command("replace", vec![("what", ArgKind::Line { provider: 4 }, true)]),
            eco,
        ];
        let mut out: Vec<Spec> = all.iter().flat_map(|c| Spec::of_plugin(0, c).unwrap()).collect();
        let rank = Arg { name: "rank".into(), kind: Kind::Rank, optional: false };
        let options = Arg { name: "options".into(), kind: Kind::Options { time: true }, optional: true };
        out.push(Spec { name: "grant".into(), args: vec![rank, options], ..out[0].clone() });
        out
    }

    fn values(line: &str) -> Result<Vec<Option<Value>>, String> {
        let (room, commands) = (room(), commands());
        parse(&commands, &room, line).map(|p| p.values).map_err(|w| format!("{}@{}", w.message, w.at))
    }

    fn api(v: ArgValue) -> Option<Value> {
        Some(Value::Api(v))
    }

    #[test]
    fn lines_become_values() {
        let bob = Player { id: PlayerId(Uuid::max()), name: "Bob".into() };
        assert_eq!(values("pay bob 5"), Ok(vec![api(ArgValue::Player(bob.clone())), api(ArgValue::Integer(5)), None]));
        let note = api(ArgValue::Text("for the  cake".into()));
        assert_eq!(values("pay  Bob 5 for the  cake "), Ok(vec![api(ArgValue::Player(bob)), api(ArgValue::Integer(5)), note]));
        let pos = api(ArgValue::BlockPos(BlockPos::new(-2, 65, 7)));
        assert_eq!(values("at ~ ~1 7 1d12h"), Ok(vec![pos, api(ArgValue::Seconds(129_600))]));
        let log = "minecraft:oak_log[axis=x]".to_string();
        assert_eq!(values(r#"say2 "a \"b\" c" oak_log[axis=x]"#), Ok(vec![api(ArgValue::Text("a \"b\" c".into())), api(ArgValue::Text(log))]));
        assert_eq!(values("mode easy"), Ok(vec![api(ArgValue::Text("Easy".into()))]));
        let at = Some(Value::Options { at: Some(At::Instance("s".into())), seconds: Some(60) });
        assert_eq!(values("grant admin --for 1m --instance survival/main").unwrap()[1], at);
    }

    #[test]
    fn mistakes_are_named_with_their_place() {
        for (line, expected) in [
            ("pay", "Usage: /pay <to> <amount> [<note>]@3"),
            ("pay bob", "Usage: /pay bob <amount> [<note>]@7"),
            ("pay carl 5", "carl is not here@4"),
            ("pay bob many", "Expected a whole number, not many@8"),
            ("pay bob 101", "Expected a number from 1 to 100, not 101@8"),
            ("at 1 2", "The z coordinate is missing@6"),
            ("mode soft", "Expected one of Easy, hard, not soft@5"),
            ("mode hard x", "Incorrect argument for command@10"),
            ("eco", "Usage: /eco (give|hidden)@3"),
            ("eco hidden", "Expected give|hidden@4"),
            ("say2 \"a", "The quotes are not closed@7"),
            ("nope", "Unknown or incomplete command, see below for error@0"),
            ("grant nobody", "There is no rank nobody@6"),
            ("grant admin --service lobby", "There is no Service lobby@22"),
            ("grant admin --network --service survival", "Only one place at a time@22"),
        ] {
            assert_eq!(values(line).unwrap_err(), expected, "{line}");
        }
    }

    #[test]
    fn lines_are_completed() {
        let (room, commands) = (room(), commands());
        let next = |line: &str| match suggest(&commands, &room, line) {
            Some((r, Next::List(l))) => (line[r].to_string(), l.into_iter().map(|s| s.value).collect::<Vec<_>>()),
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(next("pay "), ("".into(), vec!["Alice".into(), "Bob".into()]));
        assert_eq!(next("pay al"), ("al".into(), vec!["Alice".into()]));
        assert_eq!(next("eco "), ("".into(), vec!["give".into()]));
        assert_eq!(next("at 1 ~"), ("~".into(), vec!["~ ~".into()]));
        assert_eq!(next("grant admin --ser"), ("--ser".into(), vec!["--service".into()]));
        assert_eq!(next("grant admin --service "), ("".into(), vec!["survival".into()]));
        assert_eq!(next("grant admin --instance surv"), ("surv".into(), vec!["survival/main".into()]));
        assert!(next("grant a").1 == ["admin"]);
        assert_eq!(
            suggest(&commands, &room, "warp 3 ho"),
            Some((7..9, Next::Plugin { plugin: 0, provider: 3, previous: vec![Some(ArgValue::Integer(3))] }))
        );
        for (line, range, before) in [("replace ", 8..8, ""), ("replace a  b", 11..12, "a")] {
            let previous = vec![Some(ArgValue::Text(before.into()))];
            assert_eq!(suggest(&commands, &room, line), Some((range, Next::Plugin { plugin: 0, provider: 4, previous })));
        }
        assert_eq!(suggest(&commands, &room, "warp x ho").map(|s| s.0), Some(5..9));
    }

    #[test]
    fn descriptions_that_make_no_sense_are_refused() {
        let bad = |c: CommandSpec| Spec::of_plugin(0, &c).unwrap_err();
        assert!(bad(command("Pay", vec![])).contains("no command name"));
        assert!(bad(command("a", vec![("t", ArgKind::Text, false), ("n", ArgKind::Word, false)])).contains("last argument"));
        assert!(bad(command("a", vec![("t", ArgKind::Word, true), ("n", ArgKind::Word, false)])).contains("optional"));
        assert!(bad(command("a", vec![("t", ArgKind::Word, false), ("t", ArgKind::Word, false)])).contains("used twice"));
        assert!(bad(CommandSpec { handler: None, ..command("a", vec![]) }).contains("does nothing"));
    }
}

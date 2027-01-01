//! `CommandDispatcher.parse`: checks a whole line against the command tree clients are sent, so that
//! every command complains about bad input as vanilla does and handlers only see lines that parse.
//!
//! The arguments are read, not kept; the handlers take the line apart again themselves.

use super::nbt::{Compound, SnbtParser, Tag};
use atomic_protocol::text::Text;
use atomic_protocol::types::PacketReader;
use atomic_world::vdata;
use rustc_hash::FxHashMap;
use std::sync::OnceLock;

/// What is wrong, and where. Some errors have no place.
pub type Error = (Text, Option<usize>);
type Res<T> = Result<T, Error>;

/// Names of `command_argument_type`, by id.
const PARSERS: [&str; 57] = [
    "bool", "float", "double", "integer", "long", "string", "entity", "game_profile", "block_pos", "column_pos", "vec3", "vec2", "block_state",
    "block_predicate", "item_stack", "item_predicate", "color", "hex_color", "component", "style", "message", "nbt_compound_tag", "nbt_tag",
    "nbt_path", "objective", "objective_criteria", "operation", "particle", "angle", "rotation", "scoreboard_slot", "score_holder", "swizzle",
    "team", "item_slot", "item_slots", "resource_location", "function", "entity_anchor", "int_range", "float_range", "dimension", "gamemode",
    "time", "resource_or_tag", "resource_or_tag_key", "resource", "resource_key", "resource_selector", "template_mirror", "template_rotation",
    "heightmap", "loot_table", "loot_predicate", "loot_modifier", "dialog", "uuid",
];

#[derive(Default, Debug)]
pub(super) struct Kind {
    pub name: String,
    pub parser: &'static str,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub flags: u8,
    pub registry: String,
    /// The provider of suggestions, when it is not the one of the type.
    pub provider: String,
}

pub(super) enum What {
    Root,
    Literal(String),
    Argument(Kind),
}

pub(super) struct Node {
    pub what: What,
    children: Vec<usize>,
    redirect: Option<usize>,
    runs: bool,
    /// As in the packet: the flags, and what comes behind the redirect.
    flags: u8,
    rest: Vec<u8>,
}

/// `ClientboundCommandsPacket`
fn read_tree(body: &[u8]) -> Option<Vec<Node>> {
    let mut r = PacketReader::new(body);
    let mut out = Vec::new();
    for _ in 0..r.read_varint().ok()? {
        let flags = r.read_u8().ok()?;
        let children = (0..r.read_varint().ok()?).map(|_| r.read_varint().ok().map(|c| c as usize)).collect::<Option<Vec<_>>>()?;
        let redirect = if flags & 8 != 0 { Some(r.read_varint().ok()? as usize) } else { None };
        let begin = r.pos;
        let what = match flags & 3 {
            0 => What::Root,
            1 => What::Literal(r.read_str(32767).ok()?),
            _ => {
                let name = r.read_str(32767).ok()?;
                let mut k = Kind { name, parser: PARSERS.get(r.read_varint().ok()? as usize)?, ..Default::default() };
                match k.parser {
                    "float" | "double" | "integer" | "long" => {
                        let f = r.read_u8().ok()?;
                        let mut n = || match k.parser {
                            "float" => r.read_f32().ok().map(|v| v as f64),
                            "double" => r.read_f64().ok(),
                            "integer" => r.read_i32().ok().map(|v| v as f64),
                            _ => r.read_i64().ok().map(|v| v as f64),
                        };
                        k.min = if f & 1 != 0 { n() } else { None };
                        k.max = if f & 2 != 0 { n() } else { None };
                    }
                    "string" => k.flags = r.read_varint().ok()? as u8,
                    "entity" | "score_holder" => k.flags = r.read_u8().ok()?,
                    "time" => k.min = Some(r.read_i32().ok()? as f64),
                    "resource_or_tag" | "resource_or_tag_key" | "resource" | "resource_key" | "resource_selector" => {
                        k.registry = r.read_str(32767).ok()?;
                    }
                    _ => {}
                }
                if flags & 16 != 0 {
                    k.provider = r.read_str(32767).ok()?.trim_start_matches("minecraft:").to_string();
                }
                What::Argument(k)
            }
        };
        out.push(Node { what, children, redirect, runs: flags & 4 != 0, flags, rest: body[begin..r.pos].to_vec() });
    }
    // The root comes first; its index follows the nodes.
    (r.read_varint().ok()? == 0).then_some(out)
}

pub(super) fn tree(op: bool) -> &'static [Node] {
    static T: OnceLock<[Vec<Node>; 2]> = OnceLock::new();
    &T.get_or_init(|| [false, true].map(|op| read_tree(&atomic_protocol::shared::command_tree(op)).unwrap_or_default()))[op as usize]
}

/// The names of all commands, of operators or of everybody.
pub fn roots(op: bool) -> impl Iterator<Item = &'static str> {
    let t = tree(op);
    let named = |n: &'static Node| if let What::Literal(l) = &n.what { Some(l.as_str()) } else { None };
    t.first().into_iter().flat_map(|root| &root.children).filter_map(move |c| named(&t[*c]))
}

/// The commands in the body of a `ClientboundCommandsPacket`, for whoever plays the client.
pub fn root_names(body: &[u8]) -> Vec<String> {
    let nodes = read_tree(body).unwrap_or_default();
    let name = |c: &usize| match &nodes.get(*c)?.what {
        What::Literal(l) => Some(l.clone()),
        _ => None,
    };
    nodes.first().map_or_else(Vec::new, |root| root.children.iter().filter_map(name).collect())
}

/// Commands of permission level 0.
pub fn is_open(root: &str) -> bool {
    matches!(root, "list" | "me" | "msg" | "tell" | "w" | "teammsg" | "tm" | "trigger" | "random" | "help")
}

/// The body of `ClientboundCommandsPacket`: the vanilla commands to `keep`, and others. `more` appends nodes behind
/// as many as it is told and gives back the indices of its commands.
pub fn write_tree(keep: &dyn Fn(&str) -> bool, more: &dyn Fn(usize, &mut Vec<Vec<u8>>) -> Vec<i32>) -> Vec<u8> {
    let t = tree(true);
    let kept = |c: &usize| !matches!(&t[*c].what, What::Literal(l) if !keep(l));
    let mut roots: Vec<usize> = t.first().map_or_else(Vec::new, |r| r.children.iter().copied().filter(kept).collect());
    // `/help` comes with the tree of the others, where the game has it from Bukkit.
    roots.dedup();
    let mut place = vec![usize::MAX; t.len()];
    let mut order = vec![0];
    place[0] = 0;
    let mut next = roots.clone();
    while let Some(i) = next.pop() {
        if place[i] == usize::MAX {
            place[i] = order.len();
            order.push(i);
            next.extend(t[i].children.iter().chain(&t[i].redirect).filter(|c| **c != 0));
        }
    }
    let mut own = Vec::new();
    let added = more(order.len(), &mut own);
    let mut w = atomic_protocol::types::PacketWriter::new();
    w.write_varint((order.len() + own.len()) as i32);
    for (at, i) in order.iter().enumerate() {
        let Some(n) = t.get(*i) else { continue };
        w.write_u8(n.flags);
        let children = if at == 0 { &roots } else { &n.children };
        let added = if at == 0 { &added[..] } else { &[] };
        w.write_varint((children.len() + added.len()) as i32);
        children.iter().for_each(|c| w.write_varint(place[*c] as i32));
        added.iter().for_each(|c| w.write_varint(*c));
        if let Some(to) = n.redirect {
            w.write_varint(place[to] as i32);
        }
        w.write_bytes(&n.rest);
    }
    own.iter().for_each(|n| w.write_bytes(n));
    w.write_varint(0);
    w.into_bytes()
}

/// What could stand where reading stopped (the `suggestions` of the parsers of the game).
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) enum Hint {
    #[default]
    None,
    NameOrSelector,
    Name(usize),
    Selector,
    OpenOptions,
    Option,
    NextOption,
    Sort,
    GameMode,
    Type,
    BlockOrTag,
    Block,
    BlockTag,
    OpenBlock,
    OpenTagged,
    PropertyOrEnd,
    Property,
    Equals,
    Value(String),
    NextProperty,
    OpenNbt,
    AnyPropertyOrEnd,
    AnyProperty,
    AnyValue(String),
    Item,
    OpenItem,
    ComponentOrGone,
    Component,
    Assign,
    NextComponent,
}

/// `StringReader`, and what was understood on the way.
#[derive(Default)]
pub(super) struct Reader<'a> {
    pub s: &'a str,
    pub i: usize,
    pub hint: Hint,
    /// Options of a selector that were given, and whether they were turned around.
    pub given: FxHashMap<&'static str, bool>,
    pub myself: bool,
    pub not_type: bool,
    pub state: Option<u16>,
    pub tag: String,
    pub seen: Vec<String>,
}

fn unquoted(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

fn tr(key: &str, args: &[&str]) -> Text {
    Text::tr(key, args.iter().map(|a| Text::lit(*a)).collect())
}

fn full(s: &str) -> String {
    if s.contains(':') { s.into() } else { format!("minecraft:{s}") }
}

fn java_double(v: f64) -> String {
    super::nbt::java_double_to_string(v)
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn at(&self, c: char) -> bool {
        self.peek() == Some(c)
    }

    fn skip(&mut self) {
        self.i += self.peek().map_or(0, char::len_utf8);
    }

    fn more(&self) -> bool {
        self.i < self.s.len()
    }

    /// Something of this argument is still to come.
    fn inside(&self) -> bool {
        self.more() && !self.at(' ')
    }

    fn ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.skip();
        }
    }

    fn err<T>(&self, t: Text) -> Res<T> {
        Err((t, Some(self.i)))
    }

    fn err_at<T>(&mut self, i: usize, t: Text) -> Res<T> {
        self.i = i;
        Err((t, Some(i)))
    }

    pub fn take(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let from = self.i;
        while self.peek().is_some_and(&f) {
            self.skip();
        }
        &self.s[from..self.i]
    }

    fn word(&mut self) -> &'a str {
        self.take(|c| c != ' ')
    }

    fn unquoted(&mut self) -> &'a str {
        self.take(unquoted)
    }

    fn expect(&mut self, c: char) -> Res<()> {
        if !self.at(c) {
            return self.err(tr("parsing.expected", &[&c.to_string()]));
        }
        self.skip();
        Ok(())
    }

    /// `readString`
    fn string(&mut self) -> Res<String> {
        let Some(q @ ('"' | '\'')) = self.peek() else { return Ok(self.unquoted().into()) };
        self.skip();
        let mut out = String::new();
        let mut escaped = false;
        while let Some(c) = self.peek() {
            self.skip();
            if escaped {
                if c != q && c != '\\' {
                    let i = self.i - c.len_utf8();
                    return self.err_at(i, tr("parsing.quote.escape", &[&c.to_string()]));
                }
                out.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                return Ok(out);
            } else {
                out.push(c);
            }
        }
        self.err(tr("parsing.quote.expected.end", &[]))
    }

    fn number(&mut self, kind: &str, ok: impl Fn(&str) -> Option<f64>) -> Res<f64> {
        let from = self.i;
        let s = self.take(|c| c.is_ascii_digit() || matches!(c, '.' | '-'));
        if s.is_empty() {
            return self.err(tr(&format!("parsing.{kind}.expected"), &[]));
        }
        match ok(s) {
            Some(v) => Ok(v),
            None => self.err_at(from, tr(&format!("parsing.{kind}.invalid"), &[s])),
        }
    }

    fn int(&mut self) -> Res<f64> {
        self.number("int", |s| s.parse::<i32>().ok().map(|v| v as f64))
    }

    fn double(&mut self) -> Res<f64> {
        self.number("double", |s| s.parse().ok())
    }

    fn bool(&mut self) -> Res<()> {
        let from = self.i;
        let s = self.string()?;
        match s.as_str() {
            "" => self.err(tr("parsing.bool.expected", &[])),
            "true" | "false" => Ok(()),
            _ => self.err_at(from, tr("parsing.bool.invalid", &[&s])),
        }
    }

    /// `ResourceLocation.read`
    fn location(&mut self) -> Res<String> {
        let from = self.i;
        let s = self.take(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ':' | '/' | '.' | '-'));
        let (ns, path) = s.split_once(':').unwrap_or(("minecraft", s));
        if path.contains(':') || ns.contains('/') {
            return self.err_at(from, tr("argument.id.invalid", &[]));
        }
        Ok(format!("{}:{path}", if ns.is_empty() { "minecraft" } else { ns }))
    }

    /// `TagParser.parseAsArgument`
    fn snbt(&mut self, compound: bool) -> Res<()> {
        let mut p = SnbtParser::new(self.rest());
        let r = if compound { p.parse_compound().map(|_| ()) } else { p.parse_value().map(|_| ()) };
        let from = self.i;
        self.i += p.pos.min(self.rest().len());
        if r.is_ok() {
            return Ok(());
        }
        // The rules of the grammar complain where they stand; the ones met most often:
        self.ws();
        match self.peek() {
            _ if compound && self.s[from..].starts_with('[') => {
                let mut p = SnbtParser::new(&self.s[from..]);
                let _ = p.parse_value();
                self.i = from + p.pos;
                self.err(tr("argument.nbt.expected.compound", &[]))
            }
            _ if compound && !self.s[from..].starts_with('{') => self.err_at(from, tr("argument.literal.incorrect", &["{"])),
            None if self.s[..self.i].trim_end().ends_with(['{', ',']) => self.err(tr("argument.literal.incorrect", &["\""])),
            // A name without a value
            None if self.s[..self.i].ends_with(|c: char| c.is_alphanumeric() || c == '_') && self.name_last(from) => {
                self.err(tr("argument.literal.incorrect", &[":"]))
            }
            None => self.err(tr("argument.literal.incorrect", &["}"])),
            Some(_) => self.err(tr("snbt.parser.expected_unquoted_string", &[])),
        }
    }

    /// Whether what was read ends in the name of an entry.
    fn name_last(&self, from: usize) -> bool {
        let s = self.s[from..self.i].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '"').trim_end();
        s.ends_with('{') || s.ends_with(',') && s.rfind('{') > s.rfind('[')
    }

    /// `MinMaxBounds.fromReader`
    fn range(&mut self, ints: bool) -> Res<(Option<f64>, Option<f64>)> {
        let from = self.i;
        match self.span(ints)? {
            (Some(a), Some(b)) if a > b => self.err_at(from, tr("argument.range.swapped", &[])),
            r => Ok(r),
        }
    }

    /// Two numbers, whichever is larger.
    fn span(&mut self, ints: bool) -> Res<(Option<f64>, Option<f64>)> {
        if !self.more() {
            return self.err(tr("argument.range.empty", &[]));
        }
        let from = self.i;
        let one = |r: &mut Self| -> Res<Option<f64>> {
            let start = r.i;
            while let Some(c) = r.peek() {
                let next = r.rest().chars().nth(1);
                if c.is_ascii_digit() || c == '-' || c == '.' && next != Some('.') {
                    r.skip();
                } else {
                    break;
                }
            }
            let s = &r.s[start..r.i];
            if s.is_empty() {
                return Ok(None);
            }
            let v = if ints { s.parse::<i32>().ok().map(|v| v as f64) } else { s.parse::<f64>().ok() };
            match v {
                Some(v) => Ok(Some(v)),
                None => r.err_at(from, tr(if ints { "parsing.int.invalid" } else { "parsing.double.invalid" }, &[s])),
            }
        };
        let lo = one(self)?;
        let hi = if self.rest().starts_with("..") {
            self.i += 2;
            one(self)?
        } else {
            lo
        };
        match (lo, hi) {
            (None, None) => self.err_at(from, tr("argument.range.empty", &[])),
            r => Ok(r),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Coordinates
    // -----------------------------------------------------------------------------------------

    fn world_coordinate(&mut self, ints: bool) -> Res<()> {
        if self.at('^') {
            return self.err(tr("argument.pos.mixed", &[]));
        }
        if !self.more() {
            return self.err(tr(if ints { "argument.pos.missing.int" } else { "argument.pos.missing.double" }, &[]));
        }
        let relative = self.at('~');
        if relative {
            self.skip();
        }
        if self.inside() {
            if ints && !relative { self.int()? } else { self.double()? };
        }
        Ok(())
    }

    fn coordinates(&mut self, n: usize, ints: bool, short: &str) -> Res<()> {
        let from = self.i;
        let local = n == 3 && self.at('^');
        if n == 2 && !self.more() {
            return self.err(tr(short, &[]));
        }
        for k in 0..n {
            if k > 0 {
                if !self.at(' ') {
                    return self.err_at(from, tr(short, &[]));
                }
                self.skip();
            }
            if local {
                if !self.more() {
                    return self.err(tr("argument.pos.missing.double", &[]));
                }
                if !self.at('^') {
                    return self.err_at(from, tr("argument.pos.mixed", &[]));
                }
                self.skip();
                if self.inside() {
                    self.double()?;
                }
            } else {
                self.world_coordinate(ints)?;
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Selectors
    // -----------------------------------------------------------------------------------------

    /// `EntitySelectorParser.parse`
    pub fn selector(&mut self) -> Res<Selected> {
        let mut p = Selected { most: 1, entities: true, myself: false };
        self.hint = Hint::NameOrSelector;
        if !self.at('@') {
            let from = self.i;
            if self.more() {
                self.hint = Hint::Name(from);
            }
            let s = self.string()?;
            if uuid::Uuid::parse_str(&s).is_ok() && s.contains('-') {
                return Ok(p);
            }
            if s.is_empty() || s.chars().count() > 16 {
                return self.err_at(from, tr("argument.entity.invalid", &[]));
            }
            p.entities = false;
            return Ok(p);
        }
        self.skip();
        self.hint = Hint::Selector;
        let from = self.i;
        let Some(c) = self.peek() else { return self.err(tr("argument.entity.selector.missing", &[])) };
        self.skip();
        let mut typed = false;
        match c {
            'a' => (p.most, p.entities, typed) = (i32::MAX, false, true),
            'e' => p.most = i32::MAX,
            'n' => {}
            'p' | 'r' => (p.entities, typed) = (false, true),
            's' => p.myself = true,
            _ => return self.err_at(from, tr("argument.entity.selector.unknown", &[&format!("@{c}")])),
        }
        self.hint = Hint::OpenOptions;
        self.myself = p.myself;
        self.not_type = false;
        // Options that can only be given once, and whether they were turned around
        self.given = FxHashMap::default();
        if typed {
            self.given.insert("type", false);
        }
        if !self.at('[') {
            return Ok(p);
        }
        self.skip();
        self.hint = Hint::Option;
        self.ws();
        while self.more() && !self.at(']') {
            self.ws();
            let from = self.i;
            let name = self.string()?;
            let Some(name) = OPTIONS.iter().find(|o| **o == name).copied() else {
                return self.err_at(from, tr("argument.entity.options.unknown", &[&name]));
            };
            if !self.usable(name) {
                return self.err(tr("argument.entity.options.inapplicable", &[name]));
            }
            self.ws();
            if !self.at('=') {
                return self.err_at(from, tr("argument.entity.options.valueless", &[name]));
            }
            self.skip();
            self.ws();
            self.hint = Hint::None;
            let was = self.given.get(name).copied();
            let inverse = self.option(name, was, &mut p)?;
            if let Some(inverse) = inverse {
                self.given.insert(name, inverse);
            }
            self.ws();
            self.hint = Hint::NextOption;
            if self.at(',') {
                self.skip();
                self.hint = Hint::Option;
            } else if self.more() && !self.at(']') {
                return self.err(tr("argument.entity.options.unterminated", &[]));
            }
        }
        if !self.more() {
            return self.err(tr("argument.entity.options.unterminated", &[]));
        }
        self.skip();
        self.hint = Hint::None;
        Ok(p)
    }

    /// Whether an option may be given (again).
    pub fn usable(&self, name: &str) -> bool {
        match name {
            "tag" | "nbt" | "predicate" => true,
            "limit" | "sort" if self.myself => false,
            n => self.given.get(n).is_none_or(|inverse| *inverse),
        }
    }

    /// The value of an option of a selector; true when it was turned around with `!`, None when
    /// that settles nothing.
    fn option(&mut self, name: &str, was: Option<bool>, p: &mut Selected) -> Res<Option<bool>> {
        let from = self.i;
        let mut not = false;
        self.hint = match name {
            "gamemode" => Hint::GameMode,
            "type" => Hint::Type,
            _ => Hint::None,
        };
        if matches!(name, "name" | "gamemode" | "team" | "type" | "tag" | "nbt" | "predicate") {
            self.ws();
            if self.at('!') {
                self.skip();
                self.ws();
                not = true;
            }
        }
        // After a `!`, a plain value makes no sense.
        let clash = was == Some(true) && !not;
        match name {
            "name" => {
                self.string()?;
                if clash {
                    return self.err_at(from, tr("argument.entity.options.inapplicable", &[name]));
                }
            }
            "distance" | "level" => {
                let (a, b) = self.range(name == "level")?;
                if a.is_some_and(|v| v < 0.0) || b.is_some_and(|v| v < 0.0) {
                    return self.err_at(from, tr(&format!("argument.entity.options.{name}.negative"), &[]));
                }
                if name == "level" {
                    p.entities = false;
                }
            }
            "x" | "y" | "z" | "dx" | "dy" | "dz" => {
                self.double()?;
            }
            "x_rotation" | "y_rotation" => {
                self.span(false)?;
            }
            "limit" => {
                let v = self.int()?;
                if v < 1.0 {
                    return self.err_at(from, tr("argument.entity.options.limit.toosmall", &[]));
                }
                p.most = v as i32;
            }
            "sort" => {
                let s = self.unquoted();
                self.hint = Hint::Sort;
                if !matches!(s, "nearest" | "furthest" | "random" | "arbitrary") {
                    return self.err_at(from, tr("argument.entity.options.sort.irreversible", &[s]));
                }
            }
            "gamemode" => {
                if clash {
                    return self.err_at(from, tr("argument.entity.options.inapplicable", &[name]));
                }
                let s = self.unquoted();
                if !GAMEMODES.contains(&s) {
                    return self.err_at(from, tr("argument.entity.options.mode.invalid", &[s]));
                }
                p.entities = false;
            }
            "team" | "tag" => {
                self.unquoted();
            }
            "type" => {
                if clash {
                    return self.err_at(from, tr("argument.entity.options.inapplicable", &[name]));
                }
                self.not_type |= not;
                self.ws();
                if self.at('#') {
                    self.skip();
                    self.ws();
                    self.location()?;
                    // A tag does not settle the type.
                    return Ok(not.then_some(true));
                }
                let id = self.location()?;
                if !exists("entity_type", &id) {
                    return self.err_at(from, tr("argument.entity.options.type.invalid", &[&id]));
                }
                if id == "minecraft:player" && !not {
                    p.entities = false;
                }
            }
            "nbt" => self.snbt(true)?,
            "predicate" => {
                self.location()?;
            }
            "scores" => {
                self.expect('{')?;
                self.ws();
                while self.more() && !self.at('}') {
                    self.ws();
                    self.unquoted();
                    self.ws();
                    self.expect('=')?;
                    self.ws();
                    self.range(true)?;
                    self.ws();
                    if self.at(',') {
                        self.skip();
                    }
                }
                self.expect('}')?;
            }
            _ => {
                self.expect('{')?;
                self.ws();
                let empty = self.at('}');
                while self.more() && !self.at('}') {
                    self.ws();
                    self.location()?;
                    self.ws();
                    self.expect('=')?;
                    self.ws();
                    if self.at('{') {
                        self.skip();
                        self.ws();
                        while self.more() && !self.at('}') {
                            self.ws();
                            self.unquoted();
                            self.ws();
                            self.expect('=')?;
                            self.ws();
                            self.bool()?;
                            self.ws();
                            if self.at(',') {
                                self.skip();
                            }
                        }
                        self.ws();
                        self.expect('}')?;
                    } else {
                        self.bool()?;
                    }
                    self.ws();
                    if self.at(',') {
                        self.skip();
                    }
                }
                self.expect('}')?;
                if !empty {
                    p.entities = false;
                }
            }
        }
        Ok(Some(not))
    }

    // -----------------------------------------------------------------------------------------
    // Blocks, items and paths
    // -----------------------------------------------------------------------------------------

    /// `BlockStateParser`
    fn block(&mut self, testing: bool) -> Res<()> {
        let from = self.i;
        let r = self.block_parts(testing);
        if r.is_err() {
            self.i = from;
        }
        r
    }

    pub fn block_parts(&mut self, testing: bool) -> Res<()> {
        self.hint = if testing { Hint::BlockOrTag } else { Hint::Block };
        self.seen.clear();
        let from = self.i;
        let mut def = None;
        let mut id = String::new();
        if self.at('#') {
            if !testing {
                return self.err(tr("argument.block.tag.disallowed", &[]));
            }
            self.skip();
            self.hint = Hint::BlockTag;
            let t = self.location()?;
            if !tag_exists("block", &t) {
                return self.err_at(from, tr("arguments.block.tag.unknown", &[&t]));
            }
            self.tag = t;
            self.hint = Hint::OpenTagged;
        } else {
            id = self.location()?;
            def = atomic_data::default_state_by_name(id.trim_start_matches("minecraft:")).filter(|_| id.starts_with("minecraft:"));
            if def.is_none() {
                return self.err_at(from, tr("argument.block.id.invalid", &[&id]));
            }
            self.hint = Hint::OpenBlock;
        }
        self.state = def;
        if self.at('[') {
            self.skip();
            self.hint = if def.is_some() { Hint::PropertyOrEnd } else { Hint::AnyPropertyOrEnd };
            self.ws();
            while self.more() && !self.at(']') {
                self.ws();
                let at = self.i;
                let k = self.string()?;
                let known = def.is_none_or(|d| atomic_data::block_state::get_property(d, &k).is_some());
                if !known {
                    return self.err_at(at, tr("argument.block.property.unknown", &[&id, &k]));
                }
                if self.seen.contains(&k) {
                    return self.err_at(at, tr("argument.block.property.duplicate", &[&k, &id]));
                }
                self.ws();
                if def.is_some() {
                    self.hint = Hint::Equals;
                }
                if !self.at('=') {
                    return if def.is_some() {
                        self.err(tr("argument.block.property.novalue", &[&id, &k]))
                    } else {
                        self.err_at(at, tr("argument.block.property.novalue", &["", &k]))
                    };
                }
                self.skip();
                self.ws();
                self.hint = if def.is_some() { Hint::Value(k.clone()) } else { Hint::AnyValue(k.clone()) };
                let at = self.i;
                let v = self.string()?;
                if def.is_some_and(|d| atomic_data::block_state::with_property(d, &k, &v).is_none()) {
                    return self.err_at(at, tr("argument.block.property.invalid", &[&id, &v, &k]));
                }
                self.seen.push(k);
                if def.is_some() {
                    self.hint = Hint::NextProperty;
                }
                self.ws();
                if self.at(',') {
                    self.skip();
                    self.hint = if def.is_some() { Hint::Property } else { Hint::AnyProperty };
                } else if !self.more() && def.is_none() {
                    return self.err_at(at, tr("argument.block.property.unclosed", &[]));
                } else if self.more() && !self.at(']') {
                    return self.err(tr("argument.block.property.unclosed", &[]));
                } else {
                    break;
                }
            }
            if !self.at(']') {
                return self.err(tr("argument.block.property.unclosed", &[]));
            }
            self.skip();
            self.hint = Hint::OpenNbt;
        }
        if self.at('{') {
            self.hint = Hint::None;
            self.snbt(true)?;
        }
        Ok(())
    }

    /// `ItemParser`
    fn item(&mut self) -> Res<()> {
        let from = self.i;
        let r = self.item_parts();
        if r.is_err() {
            self.i = from;
        }
        r
    }

    fn component(&mut self) -> Res<&'static str> {
        if !self.more() {
            return self.err(tr("arguments.item.component.expected", &[]));
        }
        let from = self.i;
        let id = self.location()?;
        match atomic_data::DATA_COMPONENTS.iter().find(|c| Some(**c) == id.strip_prefix("minecraft:")) {
            Some(c) if !matches!(*c, "creative_slot_lock" | "map_post_processing") => Ok(c),
            _ => self.err_at(from, tr("arguments.item.component.unknown", &[&id])),
        }
    }

    pub fn item_parts(&mut self) -> Res<()> {
        self.hint = Hint::Item;
        let from = self.i;
        let id = self.location()?;
        if !exists("item", &id) {
            return self.err_at(from, tr("argument.item.id.invalid", &[&id]));
        }
        self.hint = Hint::OpenItem;
        if !self.at('[') {
            return Ok(());
        }
        self.skip();
        self.hint = Hint::ComponentOrGone;
        let mut seen: Vec<&str> = Vec::new();
        while self.more() && !self.at(']') {
            self.ws();
            let gone = self.at('!');
            if gone {
                self.skip();
                self.hint = Hint::Component;
            }
            let c = self.component()?;
            if seen.contains(&c) {
                return Err((tr("arguments.item.component.repeated", &[&format!("minecraft:{c}")]), None));
            }
            seen.push(c);
            self.hint = if gone { Hint::None } else { Hint::Assign };
            self.ws();
            if !gone {
                self.expect('=')?;
                self.hint = Hint::None;
                self.ws();
                self.snbt(false)?;
                self.ws();
            }
            self.hint = Hint::NextComponent;
            if !self.at(',') {
                break;
            }
            self.skip();
            self.ws();
            self.hint = Hint::ComponentOrGone;
            if !self.more() {
                return self.err(tr("arguments.item.component.expected", &[]));
            }
        }
        self.expect(']')?;
        self.hint = Hint::None;
        Ok(())
    }

    /// `ItemPredicateArgument`
    fn item_predicate(&mut self) -> Res<()> {
        let from = self.i;
        if self.at('*') {
            self.skip();
        } else if self.at('#') {
            self.skip();
            let t = self.location()?;
            if !tag_exists("item", &t) {
                return self.err_at(from, tr("arguments.item.tag.unknown", &[&t]));
            }
        } else {
            let id = self.location()?;
            if !exists("item", &id) {
                return self.err_at(from, tr("argument.item.id.invalid", &[&id]));
            }
        }
        if !self.at('[') {
            return Ok(());
        }
        self.skip();
        self.ws();
        while self.more() && !self.at(']') {
            self.ws();
            if self.at('!') {
                self.skip();
            }
            let at = self.i;
            let id = self.location()?;
            let bare = id.trim_start_matches("minecraft:").to_string();
            self.ws();
            match self.peek() {
                Some('~') => {
                    let known = ["count", "damage", "enchantments", "stored_enchantments", "potion_contents", "custom_data", "container", "bundle_contents",
                        "firework_explosion", "fireworks", "writable_book_content", "written_book_content", "attribute_modifiers", "trim", "jukebox_playable"];
                    if !known.contains(&bare.as_str()) {
                        return self.err_at(at, tr("arguments.item.predicate.unknown", &[&id]));
                    }
                    self.skip();
                    self.ws();
                    self.snbt(false)?;
                }
                c => {
                    if bare != "count" && !atomic_data::DATA_COMPONENTS.contains(&bare.as_str()) {
                        return self.err_at(at, tr("arguments.item.component.unknown", &[&id]));
                    }
                    if c == Some('=') {
                        self.skip();
                        self.ws();
                        self.snbt(false)?;
                    }
                }
            }
            self.ws();
            if matches!(self.peek(), Some(',' | '|')) {
                self.skip();
            } else {
                break;
            }
        }
        self.ws();
        self.expect(']')
    }

    /// `NbtPathArgument`
    fn path(&mut self) -> Res<()> {
        let mut first = true;
        while self.inside() {
            let named = match self.peek() {
                Some('"' | '\'') => !self.string()?.is_empty(),
                Some('[') => {
                    self.skip();
                    match self.peek() {
                        None => {
                            // The original looks past the end here.
                            let n = self.s.len().to_string();
                            return self.err(tr("command.exception", &[&format!("Index {n} out of bounds for length {n}")]));
                        }
                        Some('{') => {
                            self.snbt(true)?;
                            self.expect(']')?;
                        }
                        Some(']') => self.skip(),
                        Some(_) => {
                            self.int()?;
                            self.expect(']')?;
                        }
                    }
                    first = false;
                    if self.inside() && !matches!(self.peek(), Some('[' | '{')) {
                        self.expect('.')?;
                    }
                    continue;
                }
                Some('{') => {
                    if !first {
                        return self.err(tr("arguments.nbtpath.node.invalid", &[]));
                    }
                    self.snbt(true)?;
                    first = false;
                    if self.inside() && !matches!(self.peek(), Some('[' | '{')) {
                        self.expect('.')?;
                    }
                    continue;
                }
                _ => !self.take(|c| !matches!(c, ' ' | '"' | '\'' | '[' | ']' | '.' | '{' | '}')).is_empty(),
            };
            if !named {
                return self.err(tr("arguments.nbtpath.node.invalid", &[]));
            }
            if self.at('{') {
                self.snbt(true)?;
            }
            first = false;
            if self.inside() && !matches!(self.peek(), Some('[' | '{')) {
                self.expect('.')?;
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Any argument
    // -----------------------------------------------------------------------------------------

    pub fn argument(&mut self, k: &Kind) -> Res<()> {
        let from = self.i;
        let one_of = |r: &mut Self, l: &[&str], key: &str, back: bool| -> Res<()> {
            let s = r.unquoted();
            if l.contains(&s) {
                return Ok(());
            }
            let i = if back { from } else { r.i };
            r.err_at(i, tr(key, &[s]))
        };
        match k.parser {
            "bool" => self.bool()?,
            p @ ("float" | "double" | "integer" | "long") => {
                let v = match p {
                    "integer" => self.int()?,
                    "long" => self.number("long", |s| s.parse::<i64>().ok().map(|v| v as f64))?,
                    "float" => self.number("float", |s| s.parse::<f32>().ok().map(|v| v as f64))?,
                    _ => self.double()?,
                };
                let shown = |v: f64| match p {
                    "integer" | "long" => (v as i64).to_string(),
                    "float" => super::nbt::java_float_to_string(v as f32),
                    _ => java_double(v),
                };
                if let Some(m) = k.min.filter(|m| v < *m) {
                    return self.err_at(from, tr(&format!("argument.{p}.low"), &[&shown(m), &shown(v)]));
                }
                if let Some(m) = k.max.filter(|m| v > *m) {
                    return self.err_at(from, tr(&format!("argument.{p}.big"), &[&shown(m), &shown(v)]));
                }
            }
            "string" => match k.flags {
                0 => {
                    self.unquoted();
                }
                1 => {
                    self.string()?;
                }
                _ => self.i = self.s.len(),
            },
            "entity" => {
                let e = self.selector()?;
                let (single, players) = (k.flags & 1 != 0, k.flags & 2 != 0);
                if single && e.most > 1 {
                    return self.err_at(0, tr(if players { "argument.player.toomany" } else { "argument.entity.toomany" }, &[]));
                }
                if players && e.entities && !e.myself {
                    return self.err_at(0, tr("argument.player.entities", &[]));
                }
            }
            "game_profile" => {
                if !self.at('@') {
                    self.word();
                } else if self.selector()?.entities {
                    return self.err(tr("argument.player.entities", &[]));
                }
            }
            "score_holder" => {
                if !self.at('@') {
                    self.word();
                } else if self.selector()?.most > 1 && k.flags & 1 == 0 {
                    return self.err(tr("argument.entity.toomany", &[]));
                }
            }
            "block_pos" => self.coordinates(3, true, "argument.pos3d.incomplete")?,
            "vec3" => self.coordinates(3, false, "argument.pos3d.incomplete")?,
            "column_pos" => self.coordinates(2, true, "argument.pos2d.incomplete")?,
            "vec2" => self.coordinates(2, false, "argument.pos2d.incomplete")?,
            "rotation" => self.coordinates(2, false, "argument.rotation.incomplete")?,
            "angle" => {
                if !self.more() {
                    return self.err(tr("argument.angle.incomplete", &[]));
                }
                self.world_coordinate(false)?;
            }
            "block_state" => self.block(false)?,
            "block_predicate" => self.block(true)?,
            "item_stack" => self.item()?,
            "item_predicate" => self.item_predicate()?,
            "color" => one_of(self, &COLORS, "argument.color.invalid", false)?,
            "hex_color" => {
                let s = self.unquoted();
                if !matches!(s.len(), 3 | 6) || !s.chars().all(|c| c.is_ascii_hexdigit()) {
                    return self.err(tr("argument.hexcolor.invalid", &[s]));
                }
            }
            "component" | "style" | "nbt_tag" => self.snbt(false)?,
            "nbt_compound_tag" => self.snbt(true)?,
            "message" => {
                if self.rest().chars().count() > 256 {
                    let n = self.rest().chars().count().to_string();
                    return Err((tr("argument.message.too_long", &[&n, "256"]), None));
                }
                while self.more() {
                    if !self.at('@') {
                        self.skip();
                        continue;
                    }
                    let at = self.i;
                    if let Err(e) = self.selector() {
                        let k = e.0.to_plain();
                        if !k.starts_with("argument.entity.selector.missing") && !k.starts_with("argument.entity.selector.unknown") {
                            return Err(e);
                        }
                        self.i = at + 1;
                    }
                }
            }
            "nbt_path" => self.path()?,
            "objective" | "team" => {
                self.unquoted();
            }
            "objective_criteria" => {
                let s = self.word();
                if !super::cmd_misc::criteria_exists(s) {
                    return self.err_at(from, tr("argument.criteria.invalid", &[s]));
                }
            }
            "operation" => {
                if !self.more() {
                    return self.err(tr("arguments.operation.invalid", &[]));
                }
                if !matches!(self.word(), "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "<" | ">" | "><") {
                    return Err((tr("arguments.operation.invalid", &[]), None));
                }
            }
            "particle" => {
                let id = self.location()?;
                let name = id.trim_start_matches("minecraft:");
                if !super::cmd_admin::particle_exists(name) {
                    return self.err(tr("particle.notFound", &[&id]));
                }
                let at = self.i;
                if self.at('{') {
                    self.snbt(true)?;
                }
                let tag = super::nbt::parse_snbt_compound(&self.s[at..self.i]).unwrap_or_default();
                if let Some(why) = particle_problem(name, &tag) {
                    return Err((tr("particle.invalidOptions", &[&why]), None));
                }
            }
            "scoreboard_slot" => {
                let s = self.unquoted();
                let team = s.strip_prefix("sidebar.team.").is_some_and(|c| COLORS[..16].contains(&c));
                if !team && !matches!(s, "list" | "sidebar" | "below_name") {
                    return self.err(tr("argument.scoreboardDisplaySlot.invalid", &[s]));
                }
            }
            "swizzle" => {
                let mut seen = String::new();
                while self.inside() {
                    let c = self.peek().unwrap_or(' ');
                    self.skip();
                    if !matches!(c, 'x' | 'y' | 'z') || seen.contains(c) {
                        return self.err(tr("arguments.swizzle.invalid", &[]));
                    }
                    seen.push(c);
                }
            }
            "item_slot" | "item_slots" => {
                let s = self.word();
                match slots(s) {
                    0 => return self.err(tr("slot.unknown", &[s])),
                    1 => {}
                    _ if k.parser == "item_slots" => {}
                    _ => return self.err(tr("slot.only_single_allowed", &[s])),
                }
            }
            "resource_location" | "dimension" | "resource_key" => {
                self.location()?;
            }
            "function" | "resource_or_tag_key" => {
                if self.at('#') {
                    self.skip();
                }
                if let Err(e) = self.location() {
                    self.i = from;
                    return Err(e);
                }
            }
            "resource" | "resource_or_tag" => {
                let registry = k.registry.trim_start_matches("minecraft:");
                if k.parser == "resource_or_tag" && self.at('#') {
                    self.skip();
                    let t = self.location()?;
                    if !tag_exists(registry, &t) {
                        let e = self.err(tr("argument.resource_tag.not_found", &[&t, &k.registry]));
                        self.i = from;
                        return e;
                    }
                    return Ok(());
                }
                let id = self.location()?;
                if !exists(registry, &id) {
                    return self.err(tr("argument.resource.not_found", &[&id, &k.registry]));
                }
            }
            "resource_selector" => {
                let s = self.word();
                return if s.is_empty() { self.err(tr("argument.resource_selector.not_found", &["minecraft:", &k.registry])) } else { Ok(()) };
            }
            "entity_anchor" => one_of(self, &["eyes", "feet"], "argument.anchor.invalid", true)?,
            "gamemode" => one_of(self, &GAMEMODES, "argument.gamemode.invalid", false)?,
            "template_mirror" => one_of(self, &["none", "left_right", "front_back"], "argument.enum.invalid", false)?,
            "template_rotation" => one_of(self, &["none", "clockwise_90", "180", "counterclockwise_90"], "argument.enum.invalid", false)?,
            "heightmap" => one_of(self, &["world_surface", "ocean_floor", "motion_blocking", "motion_blocking_no_leaves"], "argument.enum.invalid", false)?,
            "int_range" => {
                self.range(true)?;
            }
            "float_range" => {
                self.range(false)?;
            }
            "time" => {
                let v = self.number("float", |s| s.parse::<f32>().ok().map(|v| v as f64))?;
                let unit = match self.unquoted() {
                    "d" => 24000.0,
                    "s" => 20.0,
                    "t" | "" => 1.0,
                    _ => return self.err(tr("argument.time.invalid_unit", &[])),
                };
                let (n, min) = ((v * unit + 0.5).floor(), k.min.unwrap_or(0.0));
                if n < min {
                    return self.err(tr("argument.time.tick_count_too_low", &[&(min as i64).to_string(), &(n as i64).to_string()]));
                }
            }
            "loot_table" | "loot_predicate" | "loot_modifier" | "dialog" => {
                if self.at('{') || self.at('[') {
                    self.snbt(false)?;
                } else {
                    let id = self.location()?;
                    let bare = id.trim_start_matches("minecraft:");
                    let known = match k.parser {
                        "loot_table" => atomic_world::loot::table(bare).is_some(),
                        "dialog" => matches!(bare, "server_links" | "custom_options" | "quick_actions"),
                        _ => false,
                    };
                    let registry = match k.parser {
                        "loot_table" => "minecraft:loot_table",
                        "loot_predicate" => "minecraft:predicate",
                        "loot_modifier" => "minecraft:item_modifier",
                        _ => "minecraft:dialog",
                    };
                    if !known {
                        return self.err(tr("argument.resource_or_id.no_such_element", &[&id, registry]));
                    }
                }
            }
            "uuid" => {
                let s = self.take(|c| c.is_ascii_hexdigit() || c == '-');
                if s.split('-').count() != 5 {
                    return self.err_at(from, tr("argument.uuid.invalid", &[]));
                }
            }
            _ => {
                self.word();
            }
        }
        Ok(())
    }
}

/// Options of selectors, in the order they are registered.
pub(super) const OPTIONS: [&str; 21] = [
    "name", "distance", "level", "x", "y", "z", "dx", "dy", "dz", "x_rotation", "y_rotation", "limit", "sort", "gamemode", "team", "type", "tag", "nbt",
    "scores", "advancements", "predicate",
];

/// What the codec of a particle's options says is wrong with them. Fields are looked at from the
/// last to the first.
fn particle_problem(name: &str, tag: &Compound) -> Option<String> {
    let fields: &[&str] = match name {
        "dust" => &["scale", "color"],
        "dust_color_transition" => &["scale", "to_color", "from_color"],
        "block" | "block_marker" | "falling_dust" | "dust_pillar" | "block_crumble" => &["block_state"],
        "item" => &["item"],
        "entity_effect" | "tinted_leaves" => &["color"],
        "sculk_charge" => &["roll"],
        "shriek" => &["delay"],
        "vibration" => &["arrival_in_ticks", "destination"],
        "trail" => &["duration", "color", "target"],
        _ => return None,
    };
    let snbt = super::nbt::compact;
    let color = |v: &Tag, n: usize| -> Option<String> {
        let second = match v {
            v if v.as_f64().is_some() => return None,
            Tag::List(l) if l.len() == n => return None,
            Tag::List(_) => format!("Input is not a list of {n} elements"),
            v => format!("Not a list: {}", snbt(v)),
        };
        Some(format!("Failed to parse either. First: Not a number; Second: {second}"))
    };
    let named = |v: &Tag, registry: &str| -> Option<String> {
        let Tag::String(s) = v else { return None };
        let id = full(s);
        (!exists(registry, &id)).then(|| {
            format!("Failed to parse either. First: Not a map: {}; Second: Unknown registry key in ResourceKey[minecraft:root / minecraft:{registry}]: {id}", snbt(v))
        })
    };
    let wrong: Vec<String> = fields
        .iter()
        .filter_map(|k| {
            let Some(v) = tag.get(k) else { return Some(format!("No key {k} in MapLike[{}]", snbt(&Tag::Compound(tag.clone())))) };
            match *k {
                "scale" => v.as_f64().filter(|v| !(0.01..=4.0).contains(v)).map(|v| format!("Value must be within range [0.01;4.0]: {}", super::nbt::java_float_to_string(v as f32))),
                "color" | "to_color" | "from_color" => color(v, if matches!(name, "entity_effect" | "tinted_leaves") { 4 } else { 3 }),
                "block_state" => named(v, "block"),
                "item" => named(v, "item"),
                _ => None,
            }
        })
        .collect();
    (!wrong.is_empty()).then(|| wrong.join("; "))
}

/// What a selector may find.
pub(super) struct Selected {
    most: i32,
    entities: bool,
    myself: bool,
}

pub(super) const GAMEMODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
pub(super) const COLORS: [&str; 17] = [
    "black", "dark_blue", "dark_green", "dark_aqua", "dark_red", "dark_purple", "gold", "gray", "dark_gray", "blue", "green", "aqua", "red", "light_purple",
    "yellow", "white", "reset",
];

/// How many slots a name stands for (`SlotRanges.nameToIds`).
pub fn slots(name: &str) -> usize {
    let n = |s: &str, max: usize| if s == "*" { max } else { s.parse::<usize>().is_ok_and(|v| v < max && s == v.to_string()) as usize };
    match name.split_once('.') {
        None => (matches!(name, "contents" | "weapon")) as usize,
        Some(("container", i)) => n(i, 54),
        Some(("hotbar", i)) => n(i, 9),
        Some(("inventory", i)) => n(i, 27),
        Some(("enderchest", i)) => n(i, 27),
        Some(("villager", i)) => n(i, 8),
        Some(("horse", "chest")) => 1,
        Some(("horse", i)) => n(i, 15),
        Some(("weapon", "mainhand" | "offhand" | "*")) => 1 + name.ends_with('*') as usize,
        Some(("armor", "*")) => 5,
        Some(("armor", s)) => matches!(s, "head" | "chest" | "legs" | "feet" | "body") as usize,
        Some(("player", "cursor")) => 1,
        Some(("player", s)) if s.starts_with("crafting.") => n(&s[9..], 4),
        _ => (name == "saddle") as usize,
    }
}

/// Whether a registry has an entry; unknown registries are taken at their word.
fn exists(registry: &str, id: &str) -> bool {
    let Some(n) = id.strip_prefix("minecraft:") else { return false };
    match registry {
        "item" => atomic_data::item_id_by_name(n).is_some(),
        "block" => atomic_data::block_id_by_name(n).is_some(),
        "entity_type" => atomic_data::entity_id_by_name(n).is_some(),
        "mob_effect" => atomic_data::status_effect_by_name(n).is_some(),
        "enchantment" => atomic_data::enchantment_by_name(n).is_some(),
        "attribute" => super::attributes::attr_id(n).is_some(),
        "damage_type" => super::damage_data::DAMAGE_SEMANTICS.iter().any(|d| d.0 == n),
        "worldgen/biome" => atomic_world::worldgen::biome::biome_name(atomic_world::worldgen::biome::biome_id(n)) == n,
        "worldgen/configured_feature" => atomic_world::worldgen::data::list("worldgen/configured_feature").iter().any(|e| e.0 == n),
        _ => true,
    }
}

fn tag_exists(registry: &str, id: &str) -> bool {
    let Some(n) = id.strip_prefix("minecraft:") else { return false };
    match registry {
        "item" => vdata::get(&format!("tags/item/{n}")).is_some(),
        "block" => atomic_data::generated::tags::BLOCK_TAG_NAMES.iter().any(|t| t.0 == n),
        "entity_type" => atomic_data::entity_tag_id_by_name(n).is_some(),
        "enchantment" => vdata::get(&format!("tags/enchantment/{n}")).is_some(),
        _ => true,
    }
}

/// `ParseResults`: how far a branch got, what went wrong, and whether something can be run there.
struct Parsed {
    at: usize,
    errors: Vec<Error>,
    /// Something was understood at all.
    some: bool,
    runs: bool,
    /// The last context: the node it began at, where, and what was read in it.
    root: (usize, usize),
    steps: Vec<Step>,
    /// The last node of the first context, when there are more.
    outer: Option<usize>,
}

/// A node that was read, and where.
#[derive(Clone, Copy)]
pub(super) struct Step {
    pub node: usize,
    pub from: usize,
    pub to: usize,
}

/// `CommandDispatcher.parseNodes`
fn parse(t: &[Node], node: usize, line: &str, from: usize, some: bool, runs: bool, root: (usize, usize), steps: &[Step]) -> Parsed {
    let mut errors = Vec::new();
    let mut found: Vec<Parsed> = Vec::new();
    // getRelevantNodes: a literal that is there leaves no room for arguments.
    let word = line[from..].split(' ').next().unwrap_or("");
    let children = &t[node].children;
    let literal = children.iter().copied().find(|c| matches!(&t[*c].what, What::Literal(n) if n == word));
    let arguments = children.iter().copied().filter(|c| matches!(t[*c].what, What::Argument(_)));
    let relevant: Vec<usize> = literal.map_or_else(|| arguments.collect(), |l| vec![l]);
    for c in relevant {
        let child = &t[c];
        let mut r = Reader { s: line, i: from, ..Default::default() };
        let ok = match &child.what {
            What::Argument(k) => r.argument(k),
            _ => {
                r.i += word.len();
                Ok(())
            }
        };
        let ok = ok.and_then(|_| if r.inside() { r.err(tr("command.expected.separator", &[])) } else { Ok(()) });
        if let Err(e) = ok {
            errors.push(e);
            continue;
        }
        let mut steps = steps.to_vec();
        steps.push(Step { node: c, from, to: r.i });
        let rest = line.len() - r.i;
        if rest >= if child.redirect.is_none() { 2 } else { 1 } {
            r.skip();
            if let Some(to) = child.redirect {
                return Parsed { outer: Some(c), ..parse(t, to, line, r.i, true, false, (to, r.i), &[]) };
            }
            found.push(parse(t, c, line, r.i, true, child.runs, root, &steps));
        } else {
            found.push(Parsed { at: r.i, errors: Vec::new(), some: true, runs: child.runs, root, steps, outer: None });
        }
    }
    // Branches that got to the end come first, then those without complaints.
    if let Some(best) = found.into_iter().reduce(|a, b| {
        let rank = |p: &Parsed| (p.at < line.len(), !p.errors.is_empty());
        if rank(&b) < rank(&a) { b } else { a }
    }) {
        return best;
    }
    Parsed { at: from, errors, some, runs, root, steps: steps.to_vec(), outer: None }
}

/// `CommandContextBuilder.findSuggestionContext`: the node whose children may come next, where they
/// begin, and what was read before.
pub(super) fn next(line: &str, from: usize, op: bool) -> (usize, usize, Vec<Step>) {
    let t = tree(op);
    if t.is_empty() {
        return (0, from, Vec::new());
    }
    let named = line[from..].starts_with("minecraft:") && line[from..].contains(' ');
    let first = if named { from + 10 } else { from };
    let p = parse(t, 0, line, first, false, false, (0, from), &[]);
    let end = p.steps.last().map_or(p.root.1, |s| s.to);
    if end < line.len() {
        return match p.steps.last() {
            Some(s) => (s.node, s.to + 1, p.steps),
            None => (p.root.0, p.root.1, p.steps),
        };
    }
    let mut before = p.root.0;
    for (i, s) in p.steps.iter().enumerate() {
        if s.from <= line.len() && line.len() <= s.to {
            return (before, s.from, p.steps[..i].to_vec());
        }
        before = s.node;
    }
    (before, p.root.1, p.steps)
}

pub(super) fn children(t: &'static [Node], node: usize) -> impl Iterator<Item = &'static Node> {
    t[node].children.iter().map(move |c| &t[*c])
}

/// `Commands.validateParseResults`, and whether there is anything to run at the end. None when the
/// line is fine, or when the tree does not know the command at all.
pub fn check(line: &str, op: bool) -> Option<Error> {
    let t = tree(op);
    if t.is_empty() {
        return None;
    }
    let from = if line.starts_with("minecraft:") { 10 } else { 0 };
    let mut p = parse(t, 0, line, from, false, false, (0, 0), &[]);
    if !p.some {
        return None;
    }
    let unknown = |k: &str, at: usize| Some((tr(k, &[]), Some(at)));
    if p.at < line.len() {
        return match p.errors.len() {
            1 => p.errors.pop(),
            _ => unknown("command.unknown.argument", p.at),
        };
    }
    if !p.runs { unknown("command.unknown.command", p.at) } else { None }
}

/// What the line runs in the end: the command behind the last `run` of an `/execute` or `/return`.
pub fn innermost(line: &str) -> &str {
    let from = if line.starts_with("minecraft:") { 10 } else { 0 };
    let t = tree(true);
    if t.is_empty() {
        return &line[from..];
    }
    match parse(t, 0, line, from, false, false, (0, from), &[]).root {
        (0, at) => &line[at..],
        _ => &line[from..],
    }
}

/// `CommandNode.getUsageText`
fn usage_text(n: &Node) -> String {
    match &n.what {
        What::Literal(l) => l.clone(),
        What::Argument(k) => format!("<{}>", k.name),
        What::Root => String::new(),
    }
}

/// `CommandDispatcher.getSmartUsage`
fn usage(t: &[Node], n: usize, optional: bool, deep: bool) -> String {
    let node = &t[n];
    let own = if optional { format!("[{}]", usage_text(node)) } else { usage_text(node) };
    if deep {
        return own;
    }
    if let Some(to) = node.redirect {
        return if to == 0 { format!("{own} ...") } else { format!("{own} -> {}", usage_text(&t[to])) };
    }
    let more = node.runs;
    match node.children[..] {
        [] => own,
        [c] => format!("{own} {}", usage(t, c, more, more)),
        _ => {
            let mut each: Vec<String> = Vec::new();
            for c in &node.children {
                let u = usage(t, *c, more, true);
                if !each.contains(&u) {
                    each.push(u);
                }
            }
            if let [one] = &each[..] {
                return format!("{own} {}", if more { format!("[{one}]") } else { one.clone() });
            }
            let l: Vec<String> = node.children.iter().map(|c| usage_text(&t[*c])).collect();
            format!("{own} {}{}{}", if more { '[' } else { '(' }, l.join("|"), if more { ']' } else { ')' })
        }
    }
}

/// `HelpCommand`: how to go on from a command, or from the start. None when there is no such command.
pub fn help(line: &str, op: bool, may: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let t = tree(op);
    if !line.is_empty() && !may(line.split(' ').next().unwrap_or("")) {
        return None;
    }
    let (from, before) = if line.is_empty() {
        (0, "/".to_string())
    } else {
        let p = parse(t, 0, line, 0, false, false, (0, 0), &[]);
        (p.outer.or(p.steps.last().map(|s| s.node))?, format!("/{line} "))
    };
    let runs = t[from].runs;
    let shown = |c: &&usize| from != 0 || !matches!(&t[**c].what, What::Literal(l) if !may(l));
    Some(t[from].children.iter().filter(shown).map(|c| format!("{before}{}", usage(t, *c, runs, false))).collect())
}

/// Where the nodes of an NBT path end.
pub fn path_ends(s: &str) -> Vec<usize> {
    let mut r = Reader { s, ..Default::default() };
    let mut out = Vec::new();
    while r.inside() {
        let from = r.i;
        match r.peek() {
            Some('[') => {
                r.skip();
                if r.at('{') {
                    let _ = r.snbt(true);
                } else {
                    r.take(|c| c != ']');
                }
                r.skip();
            }
            Some('{') => {
                let _ = r.snbt(true);
            }
            c => {
                if matches!(c, Some('"' | '\'')) {
                    let _ = r.string();
                } else {
                    r.take(|c| !matches!(c, ' ' | '"' | '\'' | '[' | ']' | '.' | '{' | '}'));
                }
                if r.at('{') {
                    let _ = r.snbt(true);
                }
            }
        }
        out.push(r.i);
        if r.at('.') || r.i == from {
            r.skip();
        }
    }
    out
}

/// Ids as commands print them.
pub fn shown_id(s: &str) -> String {
    full(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(line: &str) -> String {
        check(line, true).map_or("ok".into(), |e| format!("{}@{}", e.0.to_plain(), e.1.map_or(-1, |i| i as i32)))
    }

    #[test]
    fn lines_are_checked_like_brigadier_does() {
        assert_eq!(said("kill @e[type=cow,limit=2]"), "ok");
        assert_eq!(said("kill @x"), "argument.entity.selector.unknown(@x)@6");
        assert_eq!(said("kill @e[limit=0]"), "argument.entity.options.limit.toosmall@14");
        assert_eq!(said("tp @s 1 2"), "command.unknown.argument@6");
        assert_eq!(said("give @s"), "command.unknown.command@7");
        assert_eq!(said("give @s stone x"), "parsing.int.expected@14");
        assert_eq!(said("execute as @a at @s if block ~ ~-1 ~ stone run say hi there"), "ok");
        assert_eq!(said("execute as @a run give @s nonsense"), "argument.item.id.invalid(minecraft:nonsense)@26");
        assert_eq!(said("setblock 1 2 3 oak_stairs[facing=up]"), "argument.block.property.invalid(minecraft:oak_stairs, up, facing)@33");
        assert_eq!(said("data get entity @s Pos[0]"), "ok");
        assert_eq!(said("summon cow ~ ~"), "argument.pos3d.incomplete@11");
    }
}

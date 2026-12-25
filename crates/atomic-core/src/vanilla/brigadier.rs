//! `CommandDispatcher.parse`: checks a whole line against the command tree clients are sent, so that
//! every command complains about bad input as vanilla does and handlers only see lines that parse.
//!
//! The arguments are read, not kept; the handlers take the line apart again themselves.

use super::nbt::SnbtParser;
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
struct Kind {
    parser: &'static str,
    min: Option<f64>,
    max: Option<f64>,
    flags: u8,
    registry: String,
}

enum What {
    Root,
    Literal(String),
    Argument(Kind),
}

struct Node {
    what: What,
    children: Vec<usize>,
    redirect: Option<usize>,
    runs: bool,
}

/// `ClientboundCommandsPacket`
fn read_tree(body: &[u8]) -> Option<Vec<Node>> {
    let mut r = PacketReader::new(body);
    let mut out = Vec::new();
    for _ in 0..r.read_varint().ok()? {
        let flags = r.read_u8().ok()?;
        let children = (0..r.read_varint().ok()?).map(|_| r.read_varint().ok().map(|c| c as usize)).collect::<Option<Vec<_>>>()?;
        let redirect = if flags & 8 != 0 { Some(r.read_varint().ok()? as usize) } else { None };
        let what = match flags & 3 {
            0 => What::Root,
            1 => What::Literal(r.read_str(32767).ok()?),
            _ => {
                r.read_str(32767).ok()?;
                let mut k = Kind { parser: PARSERS.get(r.read_varint().ok()? as usize)?, ..Default::default() };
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
                    r.read_str(32767).ok()?;
                }
                What::Argument(k)
            }
        };
        out.push(Node { what, children, redirect, runs: flags & 4 != 0 });
    }
    // The root comes first; its index follows the nodes.
    (r.read_varint().ok()? == 0).then_some(out)
}

fn tree(op: bool) -> &'static [Node] {
    static T: OnceLock<[Vec<Node>; 2]> = OnceLock::new();
    &T.get_or_init(|| [false, true].map(|op| read_tree(&atomic_protocol::shared::command_tree(op)).unwrap_or_default()))[op as usize]
}

/// `StringReader`
struct Reader<'a> {
    s: &'a str,
    i: usize,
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

    fn take(&mut self, f: impl Fn(char) -> bool) -> &'a str {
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
            (Some(a), Some(b)) if a > b => self.err_at(from, tr("argument.range.swapped", &[])),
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
    fn selector(&mut self) -> Res<Selected> {
        let mut p = Selected { most: 1, entities: true, myself: false };
        if !self.at('@') {
            let from = self.i;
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
        if !self.at('[') {
            return Ok(p);
        }
        self.skip();
        self.ws();
        // Options that can only be given once, and whether they were turned around
        let mut given: FxHashMap<&str, bool> = FxHashMap::default();
        if typed {
            given.insert("type", false);
        }
        while self.more() && !self.at(']') {
            self.ws();
            let from = self.i;
            let name = self.string()?;
            const OPTIONS: [&str; 21] = [
                "name", "distance", "level", "x", "y", "z", "dx", "dy", "dz", "x_rotation", "y_rotation", "limit", "sort", "gamemode", "team", "type", "tag",
                "nbt", "scores", "advancements", "predicate",
            ];
            let Some(name) = OPTIONS.iter().find(|o| **o == name).copied() else {
                return self.err_at(from, tr("argument.entity.options.unknown", &[&name]));
            };
            let used = match name {
                "tag" | "nbt" | "predicate" => false,
                "limit" | "sort" if p.myself => true,
                n => given.get(n).is_some_and(|inverse| !*inverse),
            };
            if used {
                return self.err(tr("argument.entity.options.inapplicable", &[name]));
            }
            self.ws();
            if !self.at('=') {
                return self.err_at(from, tr("argument.entity.options.valueless", &[name]));
            }
            self.skip();
            self.ws();
            let was = given.get(name).copied();
            let inverse = self.option(name, was, &mut p)?;
            given.insert(name, inverse);
            self.ws();
            if self.at(',') {
                self.skip();
            } else if self.more() && !self.at(']') {
                return self.err(tr("argument.entity.options.unterminated", &[]));
            }
        }
        if !self.more() {
            return self.err(tr("argument.entity.options.unterminated", &[]));
        }
        self.skip();
        Ok(p)
    }

    /// The value of an option of a selector; true when it was turned around with `!`.
    fn option(&mut self, name: &str, was: Option<bool>, p: &mut Selected) -> Res<bool> {
        let from = self.i;
        let mut not = false;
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
                self.range(false).or_else(|e| if e.0.to_plain() == "argument.range.swapped" { Ok((None, None)) } else { Err(e) })?;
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
                self.ws();
                if self.at('#') {
                    self.skip();
                    self.ws();
                    self.location()?;
                    // A tag does not settle the type.
                    return Ok(true);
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
        Ok(not)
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

    fn block_parts(&mut self, testing: bool) -> Res<()> {
        let from = self.i;
        let mut def = None;
        let mut id = String::new();
        if self.at('#') {
            if !testing {
                return self.err(tr("argument.block.tag.disallowed", &[]));
            }
            self.skip();
            let t = self.location()?;
            if !tag_exists("block", &t) {
                return self.err_at(from, tr("arguments.block.tag.unknown", &[&t]));
            }
        } else {
            id = self.location()?;
            def = atomic_data::default_state_by_name(id.trim_start_matches("minecraft:")).filter(|_| id.starts_with("minecraft:"));
            if def.is_none() {
                return self.err_at(from, tr("argument.block.id.invalid", &[&id]));
            }
        }
        if self.at('[') {
            self.skip();
            self.ws();
            let mut seen: Vec<String> = Vec::new();
            while self.more() && !self.at(']') {
                self.ws();
                let at = self.i;
                let k = self.string()?;
                let known = def.is_none_or(|d| atomic_data::block_state::get_property(d, &k).is_some());
                if !known {
                    return self.err_at(at, tr("argument.block.property.unknown", &[&id, &k]));
                }
                if seen.contains(&k) {
                    return self.err_at(at, tr("argument.block.property.duplicate", &[&k, &id]));
                }
                self.ws();
                if !self.at('=') {
                    return if def.is_some() {
                        self.err(tr("argument.block.property.novalue", &[&id, &k]))
                    } else {
                        self.err_at(at, tr("argument.block.property.novalue", &["", &k]))
                    };
                }
                self.skip();
                self.ws();
                let at = self.i;
                let v = self.string()?;
                if def.is_some_and(|d| atomic_data::block_state::with_property(d, &k, &v).is_none()) {
                    return self.err_at(at, tr("argument.block.property.invalid", &[&id, &v, &k]));
                }
                seen.push(k);
                self.ws();
                if self.at(',') {
                    self.skip();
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
        }
        if self.at('{') {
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

    fn item_parts(&mut self) -> Res<()> {
        let from = self.i;
        let id = self.location()?;
        if !exists("item", &id) {
            return self.err_at(from, tr("argument.item.id.invalid", &[&id]));
        }
        if !self.at('[') {
            return Ok(());
        }
        self.skip();
        let mut seen: Vec<&str> = Vec::new();
        while self.more() && !self.at(']') {
            self.ws();
            let gone = self.at('!');
            if gone {
                self.skip();
            }
            let c = self.component()?;
            if seen.contains(&c) {
                return Err((tr("arguments.item.component.repeated", &[&format!("minecraft:{c}")]), None));
            }
            seen.push(c);
            self.ws();
            if !gone {
                self.expect('=')?;
                self.ws();
                self.snbt(false)?;
                self.ws();
            }
            if !self.at(',') {
                break;
            }
            self.skip();
            self.ws();
            if !self.more() {
                return self.err(tr("arguments.item.component.expected", &[]));
            }
        }
        self.expect(']')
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

    fn argument(&mut self, k: &Kind) -> Res<()> {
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
                if self.at('{') {
                    self.snbt(true)?;
                }
                if !super::cmd_admin::particle_exists(id.trim_start_matches("minecraft:")) {
                    return self.err(tr("particle.notFound", &[&id]));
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

/// What a selector may find.
struct Selected {
    most: i32,
    entities: bool,
    myself: bool,
}

const GAMEMODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
const COLORS: [&str; 17] = [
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
}

/// `CommandDispatcher.parseNodes`
fn parse(t: &[Node], node: usize, line: &str, from: usize, some: bool, runs: bool) -> Parsed {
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
        let mut r = Reader { s: line, i: from };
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
        let rest = line.len() - r.i;
        if rest >= if child.redirect.is_none() { 2 } else { 1 } {
            r.skip();
            if let Some(to) = child.redirect {
                return parse(t, to, line, r.i, true, false);
            }
            found.push(parse(t, c, line, r.i, true, child.runs));
        } else {
            found.push(Parsed { at: r.i, errors: Vec::new(), some: true, runs: child.runs });
        }
    }
    // Branches that got to the end come first, then those without complaints.
    if let Some(best) = found.into_iter().reduce(|a, b| {
        let rank = |p: &Parsed| (p.at < line.len(), !p.errors.is_empty());
        if rank(&b) < rank(&a) { b } else { a }
    }) {
        return best;
    }
    Parsed { at: from, errors, some, runs }
}

/// `Commands.validateParseResults`, and whether there is anything to run at the end. None when the
/// line is fine, or when the tree does not know the command at all.
pub fn check(line: &str, op: bool) -> Option<Error> {
    let t = tree(op);
    if t.is_empty() {
        return None;
    }
    let mut p = parse(t, 0, line, 0, false, false);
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

/// Where the nodes of an NBT path end.
pub fn path_ends(s: &str) -> Vec<usize> {
    let mut r = Reader { s, i: 0 };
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

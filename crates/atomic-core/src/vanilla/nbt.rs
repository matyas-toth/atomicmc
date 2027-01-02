//! NBT tags, vanilla SNBT parsing, `/data get` pretty-printing and NBT paths.
//!
//! Pretty-printing mirrors `TextComponentTagVisitor("")` exactly, including the iteration order of
//! `CompoundTag` keys, which in vanilla is `java.util.HashMap` order (bucket index of the Java
//! `String.hashCode`, insertion order within a bucket), and Java `Float/Double.toString` numbers.

use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List(Vec<Tag>),
    Compound(Compound),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

/// Insertion-ordered compound (iteration order for printing follows Java HashMap rules).
#[derive(Debug, Clone, Default)]
pub struct Compound(pub Vec<(String, Tag)>, /** Entries its table was made for, plus one; 0 for the usual eight. */ pub u32);

impl PartialEq for Compound {
    fn eq(&self, o: &Self) -> bool {
        self.0.len() == o.0.len() && self.0.iter().zip(&o.0).all(|(a, b)| a == b || o.get(&a.0) == Some(&a.1))
    }
}

impl Compound {
    pub fn new() -> Self {
        Self(Vec::new(), 0)
    }

    pub fn put(&mut self, k: impl Into<String>, v: Tag) -> &mut Self {
        let k = k.into();
        if let Some(e) = self.0.iter_mut().find(|(n, _)| *n == k) {
            e.1 = v;
        } else {
            self.0.push((k, v));
        }
        self
    }

    pub fn get(&self, k: &str) -> Option<&Tag> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, k: &str) -> Option<&mut Tag> {
        self.0.iter_mut().find(|(n, _)| n == k).map(|(_, v)| v)
    }

    pub fn remove(&mut self, k: &str) -> Option<Tag> {
        let i = self.0.iter().position(|(n, _)| n == k)?;
        Some(self.0.remove(i).1)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Entries in vanilla `CompoundTag` iteration order: a fresh fastutil
    /// `Object2ObjectOpenHashMap(8, 0.8f)` filled in insertion order (linear probing over
    /// `HashCommon.mix(String.hashCode())`, growth via `rehash`), iterated from the highest slot down.
    pub fn java_order(&self) -> Vec<&(String, Tag)> {
        let mut n = if self.1 > 0 { fastutil_array_size(self.1 as usize - 1) } else { 16usize };
        let mut table: Vec<Option<usize>> = vec![None; n];
        let mut max_fill = fastutil_max_fill(n);
        let mut size = 0usize;
        for (idx, (k, _)) in self.0.iter().enumerate() {
            let mask = n - 1;
            let mut pos = fastutil_mix(java_string_hash(k)) as usize & mask;
            while table[pos].is_some() {
                pos = (pos + 1) & mask;
            }
            table[pos] = Some(idx);
            let before = size;
            size += 1;
            if before >= max_fill {
                // rehash(arraySize(size + 1, f)): re-insert old slots from the top down.
                let new_n = fastutil_array_size(size + 1);
                let mut nt: Vec<Option<usize>> = vec![None; new_n];
                let nmask = new_n - 1;
                for slot in (0..n).rev() {
                    if let Some(e) = table[slot] {
                        let mut p = fastutil_mix(java_string_hash(&self.0[e].0)) as usize & nmask;
                        while nt[p].is_some() {
                            p = (p + 1) & nmask;
                        }
                        nt[p] = Some(e);
                    }
                }
                n = new_n;
                table = nt;
                max_fill = fastutil_max_fill(n);
            }
        }
        table.iter().rev().filter_map(|e| e.map(|i| &self.0[i])).collect()
    }
}

impl Tag {
    /// `Tag.copy`: compounds are filled anew in the order they had.
    pub fn copied(&self) -> Tag {
        match self {
            Tag::Compound(c) => Tag::Compound(Compound(c.java_order().into_iter().map(|(k, v)| (k.clone(), v.copied())).collect(), c.0.len() as u32 + 1)),
            Tag::List(l) => Tag::List(l.iter().map(Tag::copied).collect()),
            t => t.clone(),
        }
    }
}

/// fastutil `HashCommon.mix(int)`.
fn fastutil_mix(x: i32) -> u32 {
    let h = (x as u32).wrapping_mul(0x9E37_79B9);
    h ^ (h >> 16)
}

/// fastutil `HashCommon.arraySize(expected, 0.8f)`.
fn fastutil_array_size(expected: usize) -> usize {
    let need = ((expected as f64) / 0.8).ceil() as usize;
    need.max(2).next_power_of_two()
}

/// fastutil `HashCommon.maxFill(n, 0.8f)`.
fn fastutil_max_fill(n: usize) -> usize {
    (((n as f64) * 0.8).ceil() as usize).min(n - 1)
}

/// Java `String.hashCode` (UTF-16 code units).
pub fn java_string_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for u in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(u as i32);
    }
    h
}

/// Format shortest round-trip digits per Java `Double.toString` / `Float.toString` rules.
fn java_fmt(neg: bool, sci: &str) -> String {
    // `sci` is Rust `{:e}` output without sign, e.g. "1.605e2" / "5e-1".
    let (mant, exp) = sci.split_once('e').unwrap_or((sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    if (-3..7).contains(&exp) {
        let point = exp + 1; // digits before the decimal point
        let s = if point <= 0 {
            format!("0.{}{}", "0".repeat((-point) as usize), digits)
        } else if (point as usize) >= digits.len() {
            format!("{}{}.0", digits, "0".repeat(point as usize - digits.len()))
        } else {
            format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
        };
        format!("{sign}{s}")
    } else {
        let frac = if digits.len() > 1 { &digits[1..] } else { "0" };
        format!("{sign}{}.{}E{}", &digits[..1], frac, exp)
    }
}

pub fn java_double_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    java_fmt(v < 0.0, &format!("{:e}", v.abs()))
}

pub fn java_float_to_string(v: f32) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    java_fmt(v < 0.0, &format!("{:e}", v.abs()))
}

fn escape_control(c: char) -> Option<&'static str> {
    match c {
        '\u{8}' => Some("b"),
        '\t' => Some("t"),
        '\n' => Some("n"),
        '\u{c}' => Some("f"),
        '\r' => Some("r"),
        _ => None,
    }
}

/// Vanilla `StringTag.quoteAndEscape`.
pub fn quote_and_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    let mut q: Option<char> = None;
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' | '\'' => {
                let qc = *q.get_or_insert(if c == '"' { '\'' } else { '"' });
                if qc == c {
                    out.push('\\');
                }
                out.push(c);
            }
            _ => match escape_control(c) {
                Some(e) => {
                    out.push('\\');
                    out.push_str(e);
                }
                None => out.push(c),
            },
        }
    }
    let q = q.unwrap_or('"');
    format!("{q}{out}{q}")
}

fn is_simple(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

fn is_numeric(t: &Tag) -> bool {
    matches!(t, Tag::Byte(_) | Tag::Short(_) | Tag::Int(_) | Tag::Long(_) | Tag::Float(_) | Tag::Double(_))
}

/// `NbtUtils.toPrettyComponent(tag)` flattened to plain text.
pub fn pretty(tag: &Tag) -> String {
    let mut out = String::new();
    pretty_into(tag, &mut out, 0, true);
    out
}

/// Lossless SNBT (same syntax as [`pretty`] but never folds long arrays/lists or deep nesting).
pub fn to_snbt(tag: &Tag) -> String {
    let mut out = String::new();
    pretty_into(tag, &mut out, 0, false);
    out
}

/// `NbtAccounter.MAX_STACK_DEPTH`: how many lists and compounds may stand in one another.
pub const MAX_DEPTH: usize = 512;

/// The value of a tag of type `kind` from its binary form.
pub fn read_payload(kind: u8, r: &mut atomic_protocol::types::PacketReader) -> Option<Tag> {
    read_payload_in(kind, r, 0)
}

/// [`read_payload`] of a value that already stands in `outer` lists and compounds.
pub fn read_payload_in(kind: u8, r: &mut atomic_protocol::types::PacketReader, outer: usize) -> Option<Tag> {
    if matches!(kind, 9 | 10) && outer >= MAX_DEPTH {
        return None;
    }
    let string = |r: &mut atomic_protocol::types::PacketReader| -> Option<String> {
        let n = r.read_u16().ok()? as usize;
        Some(String::from_utf8_lossy(r.read_bytes(n).ok()?).into_owned())
    };
    let many = |r: &mut atomic_protocol::types::PacketReader| r.read_i32().ok().map(|n| n.max(0));
    Some(match kind {
        1 => Tag::Byte(r.read_u8().ok()? as i8),
        2 => Tag::Short(r.read_u16().ok()? as i16),
        3 => Tag::Int(r.read_i32().ok()?),
        4 => Tag::Long(r.read_i64().ok()?),
        5 => Tag::Float(r.read_f32().ok()?),
        6 => Tag::Double(r.read_f64().ok()?),
        7 => {
            let n = many(r)?;
            Tag::ByteArray((0..n).map(|_| r.read_u8().ok().map(|b| b as i8)).collect::<Option<_>>()?)
        }
        8 => Tag::String(string(r)?),
        9 => {
            let of = r.read_u8().ok()?;
            let n = many(r)?;
            let mut l = (0..n).map(|_| read_payload_in(of, r, outer + 1)).collect::<Option<Vec<_>>>()?;
            // `ListTag.tryUnwrap`: what stands among compounds without being one.
            for t in &mut l {
                if let Tag::Compound(c) = t {
                    if c.0.len() == 1 && c.0[0].0.is_empty() {
                        *t = c.0.remove(0).1;
                    }
                }
            }
            Tag::List(l)
        }
        10 => {
            let mut c = Compound::new();
            loop {
                let of = r.read_u8().ok()?;
                if of == 0 {
                    break Tag::Compound(c);
                }
                let name = string(r)?;
                c.put(name, read_payload_in(of, r, outer + 1)?);
            }
        }
        11 => {
            let n = many(r)?;
            Tag::IntArray((0..n).map(|_| r.read_i32().ok()).collect::<Option<_>>()?)
        }
        12 => {
            let n = many(r)?;
            Tag::LongArray((0..n).map(|_| r.read_i64().ok()).collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

/// A text as it is kept in NBT.
pub fn text_tag(t: &atomic_protocol::text::Text) -> Tag {
    let mut w = atomic_protocol::types::PacketWriter::new();
    t.write_nbt(&mut w);
    let b = w.into_bytes();
    read_payload(b[0], &mut atomic_protocol::types::PacketReader::new(&b[1..])).unwrap_or_else(|| Tag::String(t.to_plain()))
}

/// `Tag.toString`: SNBT without any blanks, keys in order.
pub fn compact(tag: &Tag) -> String {
    let list = |l: Vec<String>, open: &str| format!("[{open}{}]", l.join(","));
    match tag {
        Tag::List(l) => list(l.iter().map(compact).collect(), ""),
        Tag::ByteArray(a) => list(a.iter().map(|v| format!("{v}B")).collect(), "B;"),
        Tag::IntArray(a) => list(a.iter().map(|v| v.to_string()).collect(), "I;"),
        Tag::LongArray(a) => list(a.iter().map(|v| format!("{v}L")).collect(), "L;"),
        Tag::Compound(c) => {
            let mut l: Vec<(&String, String)> = c.0.iter().map(|(k, v)| (k, compact(v))).collect();
            l.sort();
            let name = |k: &str| if is_simple(k) { k.to_string() } else { quote_and_escape(k) };
            format!("{{{}}}", l.iter().map(|(k, v)| format!("{}:{v}", name(k))).collect::<Vec<_>>().join(","))
        }
        t => pretty(t),
    }
}

/// `TextComponentTagVisitor`: [`pretty`] with colours.
pub fn pretty_text(tag: &Tag) -> atomic_protocol::text::Text {
    let mut out = Vec::new();
    coloured(tag, &mut out, 0);
    atomic_protocol::text::Text::Concat(out)
}

fn coloured(tag: &Tag, out: &mut Vec<atomic_protocol::text::Text>, depth: usize) {
    use atomic_protocol::text::Text;
    let plain = |out: &mut Vec<Text>, s: &str| match out.last_mut() {
        Some(Text::Literal(l)) => l.push_str(s),
        _ => out.push(Text::lit(s)),
    };
    let quoted = |out: &mut Vec<Text>, s: &str, c: &str| {
        let q = quote_and_escape(s);
        plain(out, &q[..1]);
        out.push(Text::lit(&q[1..q.len() - 1]).color(c));
        plain(out, &q[..1]);
    };
    let array = |out: &mut Vec<Text>, kind: &str, suffix: &str, l: Vec<String>| {
        plain(out, "[");
        out.push(Text::lit(kind).color("red"));
        plain(out, ";");
        for (i, v) in l.iter().take(128).enumerate() {
            plain(out, " ");
            out.push(Text::lit(v).color("gold"));
            if !suffix.is_empty() {
                out.push(Text::lit(suffix).color("red"));
            }
            if i != l.len() - 1 {
                plain(out, ",");
            }
        }
        plain(out, if l.len() > 128 { "<...>]" } else { "]" });
    };
    match tag {
        Tag::String(s) => quoted(out, s, "green"),
        Tag::Int(v) => out.push(Text::lit(v.to_string()).color("gold")),
        Tag::Byte(_) | Tag::Short(_) | Tag::Long(_) | Tag::Float(_) | Tag::Double(_) => {
            let s = pretty(tag);
            let (n, kind) = s.split_at(s.len() - 1);
            out.push(Text::lit(n).color("gold"));
            out.push(Text::lit(kind).color("red"));
        }
        Tag::ByteArray(a) => array(out, "B", "B", a.iter().map(|v| v.to_string()).collect()),
        Tag::IntArray(a) => array(out, "I", "", a.iter().map(|v| v.to_string()).collect()),
        Tag::LongArray(a) => array(out, "L", "L", a.iter().map(|v| v.to_string()).collect()),
        Tag::List(l) if l.is_empty() || depth >= 64 => plain(out, if l.is_empty() { "[]" } else { "[<...>]" }),
        Tag::List(l) => {
            plain(out, "[");
            for (i, t) in l.iter().enumerate() {
                if i != 0 {
                    plain(out, ", ");
                }
                coloured(t, out, depth + 1);
            }
            plain(out, "]");
        }
        Tag::Compound(c) if c.is_empty() || depth >= 64 => plain(out, if c.is_empty() { "{}" } else { "{<...>}" }),
        Tag::Compound(c) => {
            plain(out, "{");
            for (i, (k, v)) in c.java_order().iter().enumerate() {
                if i != 0 {
                    plain(out, ", ");
                }
                if is_simple(k) {
                    out.push(Text::lit(k.to_string()).color("aqua"));
                } else {
                    quoted(out, k, "aqua");
                }
                plain(out, ": ");
                coloured(v, out, depth + 1);
            }
            plain(out, "}");
        }
    }
}

fn pretty_into(tag: &Tag, out: &mut String, depth: usize, fold: bool) {
    let lim = if fold { 128 } else { usize::MAX };
    match tag {
        Tag::String(s) => out.push_str(&quote_and_escape(s)),
        Tag::Byte(v) => {
            out.push_str(&v.to_string());
            out.push('b');
        }
        Tag::Short(v) => {
            out.push_str(&v.to_string());
            out.push('s');
        }
        Tag::Int(v) => out.push_str(&v.to_string()),
        Tag::Long(v) => {
            out.push_str(&v.to_string());
            out.push('L');
        }
        Tag::Float(v) => {
            out.push_str(&java_float_to_string(*v + 0.0));
            out.push('f');
        }
        Tag::Double(v) => {
            out.push_str(&java_double_to_string(*v + 0.0));
            out.push('d');
        }
        Tag::ByteArray(a) => {
            out.push_str("[B;");
            for (i, v) in a.iter().take(lim).enumerate() {
                out.push(' ');
                out.push_str(&v.to_string());
                out.push('B');
                if i != a.len() - 1 {
                    out.push(',');
                }
            }
            if fold && a.len() > 128 {
                out.push_str("<...>");
            }
            out.push(']');
        }
        Tag::IntArray(a) => {
            out.push_str("[I;");
            for (i, v) in a.iter().take(lim).enumerate() {
                out.push(' ');
                out.push_str(&v.to_string());
                if i != a.len() - 1 {
                    out.push(',');
                }
            }
            if fold && a.len() > 128 {
                out.push_str("<...>");
            }
            out.push(']');
        }
        Tag::LongArray(a) => {
            out.push_str("[L;");
            for (i, v) in a.iter().take(lim).enumerate() {
                out.push(' ');
                out.push_str(&v.to_string());
                out.push('L');
                if i != a.len() - 1 {
                    out.push(',');
                }
            }
            if fold && a.len() > 128 {
                out.push_str("<...>");
            }
            out.push(']');
        }
        Tag::List(l) => {
            if l.is_empty() {
                out.push_str("[]");
            } else if fold && depth >= 64 {
                out.push_str("[<...>]");
            } else {
                let wrap = l.len() < 8 && l.iter().any(|t| !is_numeric(t));
                out.push('[');
                let n = if wrap && fold { l.len().min(128) } else { l.len() };
                for (i, t) in l.iter().take(n).enumerate() {
                    if i != 0 {
                        out.push_str(", ");
                    }
                    pretty_into(t, out, depth + 1, fold);
                }
                if fold && wrap && l.len() > 128 {
                    out.push_str("<...>");
                }
                out.push(']');
            }
        }
        Tag::Compound(c) => {
            if c.is_empty() {
                out.push_str("{}");
            } else if fold && depth >= 64 {
                out.push_str("{<...>}");
            } else {
                out.push('{');
                let ord = c.java_order();
                for (i, (k, v)) in ord.iter().enumerate() {
                    if is_simple(k) {
                        out.push_str(k);
                    } else {
                        out.push_str(&quote_and_escape(k));
                    }
                    out.push_str(": ");
                    pretty_into(v, out, depth + 1, fold);
                    if i + 1 != ord.len() {
                        out.push_str(", ");
                    }
                }
                out.push('}');
            }
        }
    }
}

// ============================== SNBT parsing ==============================

pub struct SnbtParser<'a> {
    s: &'a [u8],
    pub pos: usize,
    /// Lists and compounds around `pos`.
    outer: usize,
}

impl<'a> SnbtParser<'a> {
    pub fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), pos: 0, outer: 0 }
    }

    fn ws(&mut self) {
        while self.pos < self.s.len() && (self.s[self.pos] as char).is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.peek() == Some(c) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at {}", c as char, self.pos))
        }
    }

    fn quoted(&mut self) -> Result<String, String> {
        let q = self.s[self.pos];
        self.pos += 1;
        let mut out = String::new();
        let start = self.pos;
        let _ = start;
        loop {
            let Some(c) = self.peek() else {
                return Err("unterminated string".into());
            };
            self.pos += 1;
            if c == b'\\' {
                let Some(e) = self.peek() else {
                    return Err("bad escape".into());
                };
                self.pos += 1;
                match e {
                    b'n' => out.push('\n'),
                    b't' => out.push('\t'),
                    b'r' => out.push('\r'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b's' => out.push(' '),
                    other => out.push(other as char),
                }
            } else if c == q {
                break;
            } else {
                // Re-decode UTF-8 multi-byte sequences.
                let len = utf8_len(c);
                let end = (self.pos - 1 + len).min(self.s.len());
                out.push_str(std::str::from_utf8(&self.s[self.pos - 1..end]).unwrap_or("?"));
                self.pos = end;
            }
        }
        Ok(out)
    }

    fn unquoted(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'+') {
                self.pos += 1;
            } else {
                break;
            }
        }
        String::from_utf8_lossy(&self.s[start..self.pos]).into_owned()
    }

    pub fn parse_value(&mut self) -> Result<Tag, String> {
        self.ws();
        match self.peek() {
            Some(b'{') => self.parse_compound().map(Tag::Compound),
            Some(b'[') => self.nested(Self::list_or_array),
            Some(b'"') | Some(b'\'') => self.quoted().map(Tag::String),
            Some(_) => {
                let tok = self.unquoted();
                if tok.is_empty() {
                    return Err(format!("unexpected char at {}", self.pos));
                }
                Ok(parse_scalar(&tok))
            }
            None => Err("unexpected end".into()),
        }
    }

    /// Reads a list or compound with `f`, unless it stands in too many others.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        if self.outer >= MAX_DEPTH {
            return Err(format!("more than {MAX_DEPTH} levels at {}", self.pos));
        }
        self.outer += 1;
        let v = f(self);
        self.outer -= 1;
        v
    }

    pub fn parse_compound(&mut self) -> Result<Compound, String> {
        self.nested(Self::compound)
    }

    fn compound(&mut self) -> Result<Compound, String> {
        self.expect(b'{')?;
        let mut c = Compound::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(c);
        }
        loop {
            self.ws();
            let key = match self.peek() {
                Some(b'"') | Some(b'\'') => self.quoted()?,
                _ => self.unquoted(),
            };
            if key.is_empty() {
                return Err(format!("expected key at {}", self.pos));
            }
            self.expect(b':')?;
            let v = self.parse_value()?;
            c.put(key, v);
            self.ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        return Ok(c);
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(c);
                }
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
    }

    fn list_or_array(&mut self) -> Result<Tag, String> {
        self.expect(b'[')?;
        self.ws();
        let save = self.pos;
        if let (Some(t), Some(b';')) = (self.peek(), self.s.get(self.pos + 1).copied()) {
            if matches!(t, b'B' | b'I' | b'L') {
                self.pos += 2;
                let mut vals: Vec<Tag> = Vec::new();
                loop {
                    self.ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        break;
                    }
                    vals.push(self.parse_value()?);
                    self.ws();
                    if self.peek() == Some(b',') {
                        self.pos += 1;
                    }
                }
                let as_i64 = |t: &Tag| -> i64 {
                    match t {
                        Tag::Byte(v) => *v as i64,
                        Tag::Short(v) => *v as i64,
                        Tag::Int(v) => *v as i64,
                        Tag::Long(v) => *v,
                        _ => 0,
                    }
                };
                return Ok(match t {
                    b'B' => Tag::ByteArray(vals.iter().map(|v| as_i64(v) as i8).collect()),
                    b'I' => Tag::IntArray(vals.iter().map(|v| as_i64(v) as i32).collect()),
                    _ => Tag::LongArray(vals.iter().map(as_i64).collect()),
                });
            }
        }
        self.pos = save;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Tag::List(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        break;
                    }
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
        Ok(Tag::List(items))
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// Unquoted scalar: number with optional type suffix, boolean, or bare string.
fn parse_scalar(tok: &str) -> Tag {
    match tok {
        "true" => return Tag::Byte(1),
        "false" => return Tag::Byte(0),
        _ => {}
    }
    let lower = tok.to_ascii_lowercase();
    let (body, suf) = match lower.chars().last() {
        Some(c @ ('b' | 's' | 'l' | 'f' | 'd')) => (&tok[..tok.len() - 1], Some(c)),
        _ => (tok, None),
    };
    // 1.21.5+ allows `u`/`s` signedness prefixes on integer suffixes (e.g. `1ub`).
    let body = body.strip_suffix(['u', 'U']).unwrap_or(body);
    let body_clean = body.replace('_', "");
    match suf {
        Some('b') => body_clean.parse::<i64>().map(|v| Tag::Byte(v as i8)).unwrap_or_else(|_| Tag::String(tok.into())),
        Some('s') => body_clean.parse::<i64>().map(|v| Tag::Short(v as i16)).unwrap_or_else(|_| Tag::String(tok.into())),
        Some('l') => body_clean.parse::<i64>().map(Tag::Long).unwrap_or_else(|_| Tag::String(tok.into())),
        Some('f') => body_clean.parse::<f32>().map(Tag::Float).unwrap_or_else(|_| Tag::String(tok.into())),
        Some('d') => body_clean.parse::<f64>().map(Tag::Double).unwrap_or_else(|_| Tag::String(tok.into())),
        _ => {
            if let Ok(v) = body_clean.parse::<i32>() {
                Tag::Int(v)
            } else if body_clean.contains(['.', 'e', 'E']) {
                body_clean.parse::<f64>().map(Tag::Double).unwrap_or_else(|_| Tag::String(tok.into()))
            } else {
                Tag::String(tok.into())
            }
        }
    }
}

pub fn parse_snbt(s: &str) -> Result<Tag, String> {
    let mut p = SnbtParser::new(s);
    let v = p.parse_value()?;
    p.ws();
    if p.pos != s.len() {
        return Err(format!("trailing data at {}", p.pos));
    }
    Ok(v)
}

pub fn parse_snbt_compound(s: &str) -> Result<Compound, String> {
    match parse_snbt(s)? {
        Tag::Compound(c) => Ok(c),
        _ => Err("expected compound".into()),
    }
}

impl Tag {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Tag::Byte(v) => Some(*v as f64),
            Tag::Short(v) => Some(*v as f64),
            Tag::Int(v) => Some(*v as f64),
            Tag::Long(v) => Some(*v as f64),
            Tag::Float(v) => Some(*v as f64),
            Tag::Double(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Tag::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_compound(&self) -> Option<&Compound> {
        match self {
            Tag::Compound(c) => Some(c),
            _ => None,
        }
    }

    /// Vanilla `/data get` result value: numeric floor, collection/compound size, string length.
    pub fn data_get_result(&self) -> Option<i32> {
        match self {
            Tag::List(l) => Some(l.len() as i32),
            Tag::ByteArray(a) => Some(a.len() as i32),
            Tag::IntArray(a) => Some(a.len() as i32),
            Tag::LongArray(a) => Some(a.len() as i32),
            Tag::Compound(c) => Some(c.len() as i32),
            Tag::String(s) => Some(s.encode_utf16().count() as i32),
            t => t.as_f64().map(|v| v.floor() as i32),
        }
    }

    /// `NbtUtils.compareNbt(expected, actual, partial=true)` — used by `nbt=` selectors and
    /// `execute if data` style matching.
    pub fn matches_partial(&self, actual: &Tag) -> bool {
        match (self, actual) {
            (Tag::Compound(e), Tag::Compound(a)) => e
                .0
                .iter()
                .all(|(k, ev)| a.get(k).is_some_and(|av| ev.matches_partial(av))),
            (Tag::List(e), Tag::List(a)) => {
                if e.is_empty() {
                    a.is_empty()
                } else {
                    e.iter().all(|ev| a.iter().any(|av| ev.matches_partial(av)))
                }
            }
            (e, a) => e == a,
        }
    }
}

// ============================== NBT paths ==============================

#[derive(Debug, Clone, PartialEq)]
pub enum PathNode {
    Key(String),
    Index(i32),
    AllElements,
    MatchElement(Compound),
    MatchKey(String, Compound),
}

/// Parse a vanilla `NbtPathArgument` (`a.b[0].c`, `"quoted key"`, `[]`, `[{..}]`, `a{..}`).
pub fn parse_path(s: &str) -> Result<Vec<PathNode>, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        match b[i] {
            b'.' => i += 1,
            b'[' => {
                let end = find_bracket_end(b, i).ok_or("unterminated [")?;
                let inner = s[i + 1..end].trim();
                if inner.is_empty() {
                    out.push(PathNode::AllElements);
                } else if inner.starts_with('{') {
                    out.push(PathNode::MatchElement(parse_snbt_compound(inner)?));
                } else {
                    out.push(PathNode::Index(inner.parse().map_err(|_| "bad index")?));
                }
                i = end + 1;
            }
            b'"' | b'\'' => {
                let q = b[i];
                let mut j = i + 1;
                let mut key = String::new();
                while j < b.len() && b[j] != q {
                    if b[j] == b'\\' && j + 1 < b.len() {
                        j += 1;
                    }
                    let c = s[j..].chars().next().unwrap_or(' ');
                    key.push(c);
                    j += c.len_utf8();
                }
                i = j + 1;
                out.push(PathNode::Key(key));
            }
            _ => {
                let start = i;
                while i < b.len() && !matches!(b[i], b'.' | b'[' | b'{' | b' ') {
                    i += 1;
                }
                let key = s[start..i].to_string();
                if i < b.len() && b[i] == b'{' {
                    let end = find_brace_end(b, i).ok_or("unterminated {")?;
                    out.push(PathNode::MatchKey(key, parse_snbt_compound(&s[i..=end])?));
                    i = end + 1;
                } else {
                    out.push(PathNode::Key(key));
                }
            }
        }
    }
    Ok(out)
}

fn find_bracket_end(b: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0;
    for (j, &c) in b.iter().enumerate().skip(start) {
        match c {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_brace_end(b: &[u8], start: usize) -> Option<usize> {
    find_bracket_end(b, start)
}

/// Collect all tags matched by `path` under `root`. Numbers in arrays are made as they are asked for.
pub fn path_get<'a>(root: &'a Tag, path: &[PathNode]) -> Vec<Cow<'a, Tag>> {
    let mut cur: Vec<Cow<Tag>> = vec![Cow::Borrowed(root)];
    for node in path {
        let mut next: Vec<Cow<Tag>> = Vec::new();
        // What is made here is a number, which leads nowhere.
        for t in cur.into_iter().filter_map(|t| if let Cow::Borrowed(t) = t { Some(t) } else { None }) {
            match (node, t) {
                (PathNode::Key(k), Tag::Compound(c)) => next.extend(c.get(k).map(Cow::Borrowed)),
                (PathNode::MatchKey(k, m), Tag::Compound(c)) => {
                    next.extend(c.get(k).filter(|v| Tag::Compound(m.clone()).matches_partial(v)).map(Cow::Borrowed));
                }
                (PathNode::Index(i), Tag::List(l)) => {
                    let i = if *i < 0 { l.len() as i32 + i } else { *i };
                    next.extend(usize::try_from(i).ok().and_then(|i| l.get(i)).map(Cow::Borrowed));
                }
                (PathNode::Index(i), t) => {
                    let mut l = t.array().unwrap_or_default();
                    let i = if *i < 0 { l.len() as i32 + i } else { *i };
                    if (0..l.len() as i32).contains(&i) {
                        next.push(Cow::Owned(l.swap_remove(i as usize)));
                    }
                }
                (PathNode::AllElements, Tag::List(l)) => next.extend(l.iter().map(Cow::Borrowed)),
                (PathNode::AllElements, t) => next.extend(t.array().unwrap_or_default().into_iter().map(Cow::Owned)),
                (PathNode::MatchElement(m), Tag::List(l)) => {
                    let mt = Tag::Compound(m.clone());
                    next.extend(l.iter().filter(|v| mt.matches_partial(v)).map(Cow::Borrowed));
                }
                _ => {}
            }
        }
        cur = next;
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_numbers() {
        assert_eq!(java_double_to_string(120.0), "120.0");
        assert_eq!(java_double_to_string(160.5), "160.5");
        assert_eq!(java_double_to_string(1.0e7), "1.0E7");
        assert_eq!(java_double_to_string(0.001), "0.001");
        assert_eq!(java_double_to_string(0.0001), "1.0E-4");
        assert_eq!(java_float_to_string(20.0), "20.0");
        assert_eq!(java_float_to_string(0.1), "0.1");
        assert_eq!(java_float_to_string(1.5e-5), "1.5E-5");
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_and_escape("Bessie"), "\"Bessie\"");
        assert_eq!(quote_and_escape("\"Bessie\""), "'\"Bessie\"'");
        assert_eq!(quote_and_escape("it's"), "\"it's\"");
    }

    #[test]
    fn pretty_item_compound_java_order() {
        let mut c = Compound::new();
        c.put("id", Tag::String("minecraft:stone".into()));
        c.put("count", Tag::Int(1));
        c.put("Slot", Tag::Byte(1));
        // Matches Paper: `{Slot: 1b, id: "minecraft:coal", count: 1}` ordering.
        assert_eq!(pretty(&Tag::Compound(c)), "{Slot: 1b, id: \"minecraft:stone\", count: 1}");
        let l = Tag::List(vec![Tag::Double(160.5), Tag::Double(120.0), Tag::Double(0.5)]);
        assert_eq!(pretty(&l), "[160.5d, 120.0d, 0.5d]");
    }

    #[test]
    fn snbt_roundtrip() {
        let t = parse_snbt("{NoAI:1b,PersistenceRequired:1b,Health:6.0f,CustomName:'\"Bessie\"',Item:{id:\"minecraft:stone\",count:1}}").unwrap();
        let c = t.as_compound().unwrap();
        assert_eq!(c.get("NoAI"), Some(&Tag::Byte(1)));
        assert_eq!(c.get("Health"), Some(&Tag::Float(6.0)));
        assert_eq!(c.get("CustomName"), Some(&Tag::String("\"Bessie\"".into())));
        let p = parse_path("Item.count").unwrap();
        assert_eq!(path_get(&t, &p), vec![Cow::Borrowed(&Tag::Int(1))]);
    }

    #[test]
    fn lists_of_different_things() {
        let tag = |s: &str| parse_snbt(s).unwrap();
        let bytes = |t: &Tag| {
            let mut b = Vec::new();
            t.write_payload(&mut b);
            b
        };
        assert_eq!(bytes(&tag("[1b,2b]")), [1, 0, 0, 0, 2, 1, 2]);
        // The byte stands in a compound under an empty name
        assert_eq!(bytes(&tag("[1b,{a:2b}]")), [10, 0, 0, 0, 2, 1, 0, 0, 1, 0, 1, 0, 1, b'a', 2, 0]);
        // One that looks like that is put into another, so that it stays
        let mut nameless = Compound::new();
        nameless.put("", Tag::Int(1));
        let nameless = Tag::Compound(nameless);
        let mut all = ["[]", "[\"a\",{text:\"b\"}]", "[{text:\"a\"},\"b\",3,[1,\"c\"]]"].map(tag).to_vec();
        all.extend([Tag::List(vec![nameless.clone()]), Tag::List(vec![nameless, tag("{a:2}")])]);
        for t in all {
            let b = bytes(&t);
            let mut r = atomic_protocol::types::PacketReader::new(&b);
            assert_eq!(read_payload(9, &mut r).as_ref(), Some(&t));
            assert_eq!(r.remaining(), 0);
        }
    }

    /// `NbtAccounter.pushDepth`: 512 lists and compounds in one another, in either form.
    #[test]
    fn nests_up_to_the_limit() {
        let binary = |n: usize| {
            let mut b = [9, 0, 0, 0, 1].repeat(n - 1);
            b.extend([1, 0, 0, 0, 1, 5]);
            read_payload(9, &mut atomic_protocol::types::PacketReader::new(&b))
        };
        let text = |n: usize| parse_snbt(&format!("{}5b{}", "[".repeat(n), "]".repeat(n)));
        assert_eq!(binary(MAX_DEPTH), text(MAX_DEPTH).ok());
        assert!(binary(MAX_DEPTH).is_some());
        assert!(binary(MAX_DEPTH + 1).is_none());
        assert!(text(MAX_DEPTH + 1).is_err());
        let compounds = |n: usize| parse_snbt_compound(&format!("{}5b{}", "{a:".repeat(n), "}".repeat(n)));
        assert!(compounds(MAX_DEPTH).is_ok());
        assert!(compounds(MAX_DEPTH + 1).is_err());
        // One after the other is not in one another.
        assert!(parse_snbt(&format!("[{}]", vec!["{a:[]}"; MAX_DEPTH * 2].join(","))).is_ok());
    }
}

// ============================== Binary NBT ==============================

impl Tag {
    /// The numbers of an array one by one
    pub fn array(&self) -> Option<Vec<Tag>> {
        Some(match self {
            Tag::ByteArray(a) => a.iter().map(|v| Tag::Byte(*v)).collect(),
            Tag::IntArray(a) => a.iter().map(|v| Tag::Int(*v)).collect(),
            Tag::LongArray(a) => a.iter().map(|v| Tag::Long(*v)).collect(),
            _ => return None,
        })
    }

    /// `f` on what a list or an array has in it; arrays only take numbers, and make them their own kind.
    pub fn with_elements<R>(&mut self, f: impl FnOnce(&mut Vec<Tag>) -> R) -> Option<R> {
        if let Tag::List(l) = self {
            return Some(f(l));
        }
        let mut l = self.array()?;
        let r = f(&mut l);
        let whole = |t: &Tag| match t {
            Tag::Long(v) => Some(*v),
            t => t.as_f64().map(|v| v.floor() as i64),
        };
        let l: Vec<i64> = l.iter().filter_map(whole).collect();
        match self {
            Tag::ByteArray(a) => *a = l.iter().map(|v| *v as i8).collect(),
            Tag::IntArray(a) => *a = l.iter().map(|v| *v as i32).collect(),
            Tag::LongArray(a) => *a = l,
            _ => {}
        }
        Some(r)
    }

    /// Whether a list or array can have `v` in it.
    pub fn takes(&self, v: &Tag) -> bool {
        !matches!(self, Tag::ByteArray(_) | Tag::IntArray(_) | Tag::LongArray(_)) || v.as_f64().is_some()
    }

    pub fn type_id(&self) -> u8 {
        match self {
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::ByteArray(_) => 7,
            Tag::String(_) => 8,
            Tag::List(_) => 9,
            Tag::Compound(_) => 10,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
        }
    }

    /// Write the payload (no type byte / name) in big-endian Java NBT.
    pub fn write_payload(&self, out: &mut Vec<u8>) {
        match self {
            Tag::Byte(v) => out.push(*v as u8),
            Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
            Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
            Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
            // `valueOf` knows one zero.
            Tag::Float(v) => out.extend_from_slice(&(v + 0.0).to_be_bytes()),
            Tag::Double(v) => out.extend_from_slice(&(v + 0.0).to_be_bytes()),
            Tag::ByteArray(a) => {
                out.extend_from_slice(&(a.len() as i32).to_be_bytes());
                out.extend(a.iter().map(|b| *b as u8));
            }
            Tag::String(s) => write_nbt_string(s, out),
            Tag::List(l) => {
                // `ListTag.identifyRawElementType`: different things stand as compounds.
                let first = l.first().map_or(0, Tag::type_id);
                let of = if l.iter().all(|t| t.type_id() == first) { first } else { 10 };
                out.push(of);
                out.extend_from_slice(&(l.len() as i32).to_be_bytes());
                for t in l {
                    // `ListTag.wrapIfNeeded`
                    let as_it_is = of != 10 || matches!(t, Tag::Compound(c) if !(c.len() == 1 && c.get("").is_some()));
                    if as_it_is {
                        t.write_payload(out);
                    } else {
                        write_named("", t, out);
                        out.push(0);
                    }
                }
            }
            Tag::Compound(c) => {
                for (k, v) in &c.0 {
                    write_named(k, v, out);
                }
                out.push(0);
            }
            Tag::IntArray(a) => {
                out.extend_from_slice(&(a.len() as i32).to_be_bytes());
                for v in a {
                    out.extend_from_slice(&v.to_be_bytes());
                }
            }
            Tag::LongArray(a) => {
                out.extend_from_slice(&(a.len() as i32).to_be_bytes());
                for v in a {
                    out.extend_from_slice(&v.to_be_bytes());
                }
            }
        }
    }
}

fn write_nbt_string(s: &str, out: &mut Vec<u8>) {
    let b = atomic_protocol::text::java_mutf8(s);
    let n = b.len().min(u16::MAX as usize);
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&b[..n]);
}

/// Write a named tag (`type`, `name`, payload).
pub fn write_named(name: &str, tag: &Tag, out: &mut Vec<u8>) {
    out.push(tag.type_id());
    write_nbt_string(name, out);
    tag.write_payload(out);
}

/// Encode a root compound file payload (`TAG_Compound ""`).
pub fn encode_root(c: &Compound) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    write_named("", &Tag::Compound(c.clone()), &mut out);
    out
}

/// Deep merge `src` into `dst` (vanilla `CompoundTag.merge`).
pub fn merge_into(dst: &mut Compound, src: &Compound) {
    for (k, v) in src.java_order() {
        match (dst.get_mut(k), v) {
            (Some(Tag::Compound(d)), Tag::Compound(s)) => merge_into(d, s),
            _ => {
                dst.put(k.clone(), v.copied());
            }
        }
    }
}

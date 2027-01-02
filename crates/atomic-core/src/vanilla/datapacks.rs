//! Data packs: which there are, which are on, and the functions and function tags in them
//! (`PackRepository`, `ServerFunctionLibrary`, `CommandFunction.fromLines`, `TagLoader`).
//!
//! They are in the folder `datapacks` of an Instance, as folders or as .zip files. Everything is read
//! beside the game and then takes the place of what was there. An Instance without any pays nothing.

use super::nbt::Tag;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::text::Text;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const FOLDER: &str = "datapacks";
/// What the game and Paper bring along, in the order they are on.
pub const BUILT_IN: [&str; 3] = ["vanilla", "file/bukkit", "paper"];
/// `SharedConstants.DATA_PACK_FORMAT` of 1.21.8
const FORMAT: i64 = 81;
/// More than that is no pack but a mistake.
const MAX_FILE: u64 = 16 << 20;
const MAX_PACK: u64 = 256 << 20;
/// `CommandFunction.checkCommandLineLength`
const MAX_LINE: usize = 2_000_000;

/// Which packs are on, in their order, and which somebody switched off. New ones are switched on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// Empty as long as nobody changed anything and no pack was there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<String>,
}

impl Choice {
    pub fn is_empty(&self) -> bool {
        self.on.is_empty() && self.off.is_empty()
    }

    /// Those that are on.
    pub fn selected(&self) -> Vec<String> {
        if self.on.is_empty() { BUILT_IN.map(String::from).to_vec() } else { self.on.clone() }
    }
}

/// A command that was split into its words, so that it only takes that once however often it runs.
#[derive(Debug, PartialEq)]
pub struct Split {
    line: Box<str>,
    /// Where each word begins and ends.
    words: Box<[(u32, u32)]>,
}

impl Split {
    fn new(line: &str) -> Self {
        let line = line.trim();
        let place = |w: &str| {
            let at = w.as_ptr() as usize - line.as_ptr() as usize;
            (at as u32, (at + w.len()) as u32)
        };
        Split { words: super::commands::tokenize(line).into_iter().map(place).collect(), line: line.into() }
    }

    pub fn line(&self) -> &str {
        &self.line
    }

    pub fn words(&self) -> Vec<&str> {
        self.words.iter().map(|(from, to)| &self.line[*from as usize..*to as usize]).collect()
    }
}

/// A line of a function.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Plain(Arc<Split>),
    /// `StringTemplate`: the text around its variables, and which parameter of the function each of them is.
    Macro {
        parts: Vec<String>,
        vars: Vec<usize>,
    },
}

/// `MacroFunction.MAX_CACHE_ENTRIES`
const REMEMBERED: usize = 8;

#[derive(Debug)]
pub struct Function {
    pub id: String,
    pub lines: Arc<[Line]>,
    /// What its macros ask for; empty when it has none.
    pub params: Vec<String>,
    /// What it was filled in with lately and what came out, the latest last.
    filled: Mutex<Vec<Filled>>,
}

type Filled = (Vec<String>, Arc<[Line]>);

/// What all packs that are on have together.
#[derive(Debug, Default)]
pub struct Packs {
    /// All packs there are, with what they say about themselves.
    pub known: BTreeMap<String, Text>,
    functions: BTreeMap<String, Arc<Function>>,
    tags: BTreeMap<String, Vec<Arc<Function>>>,
}

impl Packs {
    pub fn function(&self, id: &str) -> Option<&Arc<Function>> {
        self.functions.get(id)
    }

    /// The functions of a tag.
    pub fn tag(&self, id: &str) -> &[Arc<Function>] {
        self.tags.get(id).map_or(&[], |l| l)
    }

    pub fn has_tag(&self, id: &str) -> bool {
        self.tags.contains_key(id)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.functions.keys()
    }

    pub fn tag_names(&self) -> impl Iterator<Item = &String> {
        self.tags.keys()
    }
}

/// Packs that were read, and take effect with the next tick.
#[derive(Default)]
pub struct Ready {
    newest: AtomicU64,
    done: AtomicU64,
    packs: Mutex<Option<(Packs, Choice)>>,
}

/// `ResourceLocation.isValidPath`
fn valid(name: &str, path: bool) -> bool {
    !name.is_empty()
        && name.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.') || path && c == b'/')
}

// ---- functions ----

/// `StringTemplate.fromString`
fn template(line: &str, params: &mut Vec<String>) -> Result<Line, String> {
    let (mut parts, mut vars, mut from, mut at) = (Vec::new(), Vec::new(), 0, 0);
    while let Some(i) = line[at..].find("$(").map(|i| at + i) {
        let end = line[i..].find(')').map(|e| i + e).ok_or("Unterminated macro variable")?;
        let name = &line[i + 2..end];
        if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!("Invalid macro variable name '{name}'"));
        }
        parts.push(line[from..i].to_string());
        vars.push(params.iter().position(|p| p == name).unwrap_or_else(|| {
            params.push(name.to_string());
            params.len() - 1
        }));
        (from, at) = (end + 1, end + 1);
    }
    if vars.is_empty() {
        return Err("No variables in macro".into());
    }
    parts.push(line[from..].to_string());
    Ok(Line::Macro { parts, vars })
}

/// Why a line is no command that functions may run.
pub fn problem(line: &str) -> Option<String> {
    let root = match super::brigadier::innermost(line, true) {
        Ok(command) => command.split(' ').next().unwrap_or(""),
        Err((what, at)) => {
            let at = at.map_or(String::new(), |at| format!(" at position {at}"));
            return Some(format!("{}{at}", super::english::english(&what).replace('\n', ": ")));
        }
    };
    let known = super::brigadier::roots(true).any(|r| r == root) && TenantRuntime::block_may(root);
    (!known).then(|| format!("Unknown command, or one that functions may not run: {root}"))
}

impl Function {
    /// `CommandFunction.fromLines`
    pub fn parse(id: &str, text: &str) -> Result<Self, String> {
        let text: Vec<&str> = text.strip_prefix('\u{feff}').unwrap_or(text).lines().collect();
        let (mut lines, mut params, mut i) = (Vec::new(), Vec::new(), 0);
        while i < text.len() {
            let first = i + 1;
            let mut line = std::borrow::Cow::Borrowed(text[i].trim());
            while line.ends_with('\\') {
                i += 1;
                let next = text.get(i).ok_or("Line continuation at end of file")?;
                let whole = line.to_mut();
                whole.pop();
                whole.push_str(next.trim());
                if whole.len() > MAX_LINE {
                    break;
                }
            }
            i += 1;
            if line.len() > MAX_LINE {
                return Err(format!(
                    "Command too long: {} characters, contents: {}...",
                    line.len(),
                    line.chars().take(50).collect::<String>()
                ));
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with("//") {
                return Err(format!(
                    "Unknown or invalid command '{line}' on line {first} (if you intended to make a comment, use '#' not '//')"
                ));
            }
            if let Some(rest) = line.strip_prefix('/') {
                let word = rest.split(' ').next().unwrap_or("");
                return Err(format!(
                    "Unknown or invalid command '{line}' on line {first} (did you mean '{word}'? Do not use a preceding forwards slash.)"
                ));
            }
            lines.push(match line.strip_prefix('$') {
                Some(rest) => template(rest, &mut params)
                    .map_err(|e| format!("Can't parse function line {first}: '{rest}': {e}"))?,
                None => match problem(&line) {
                    Some(why) => return Err(format!("Whilst parsing command on line {first}: {why}")),
                    None => Line::Plain(Split::new(&line).into()),
                },
            });
        }
        Ok(Function { id: id.to_string(), lines: lines.into(), params, filled: Mutex::default() })
    }

    /// `MacroFunction.instantiate`; a function without macros does not care what it is given.
    pub fn with(&self, args: Option<&super::nbt::Compound>) -> Result<Arc<[Line]>, Text> {
        let id = || Text::lit(&self.id);
        if self.params.is_empty() {
            return Ok(self.lines.clone());
        }
        let args = args.ok_or_else(|| Text::tr("commands.function.error.missing_arguments", vec![id()]))?;
        let mut given = Vec::new();
        for p in &self.params {
            let t = args
                .get(p)
                .ok_or_else(|| Text::tr("commands.function.error.missing_argument", vec![id(), Text::lit(p)]))?;
            given.push(written(t));
        }
        let mut filled = self.filled.lock();
        if let Some(i) = filled.iter().position(|f| f.0 == given) {
            filled[i..].rotate_left(1);
            return Ok(filled[filled.len() - 1].1.clone());
        }
        let fill = |l: &Line| match l {
            Line::Plain(_) => Ok(l.clone()),
            Line::Macro { parts, vars } => {
                let mut line = parts[0].clone();
                for (v, part) in vars.iter().zip(&parts[1..]) {
                    line.push_str(&given[*v]);
                    line.push_str(part);
                }
                let why = if line.len() > MAX_LINE { Some("Command too long".into()) } else { problem(&line) };
                match why {
                    Some(why) => {
                        Err(Text::tr("commands.function.error.parse", vec![id(), Text::lit(line), Text::lit(why)]))
                    }
                    None => Ok(Line::Plain(Split::new(&line).into())),
                }
            }
        };
        let lines: Arc<[Line]> = self.lines.iter().map(fill).collect::<Result<_, _>>()?;
        if filled.len() == REMEMBERED {
            filled.remove(0);
        }
        filled.push((given, lines.clone()));
        Ok(lines)
    }
}

/// `MacroFunction.stringify`
fn written(t: &Tag) -> String {
    match t {
        // `DoubleTag.valueOf` knows no negative zero.
        Tag::Float(v) => decimal(*v as f64 + 0.0),
        Tag::Double(v) => decimal(*v + 0.0),
        Tag::Byte(v) => v.to_string(),
        Tag::Short(v) => v.to_string(),
        Tag::Long(v) => v.to_string(),
        Tag::String(s) => s.clone(),
        t => super::nbt::compact(t),
    }
}

/// `DecimalFormat("#")`: the shortest digits that mean this number, with up to 15 of them behind the point and no
/// zero in front of it.
fn decimal(v: f64) -> String {
    let mut s = v.to_string();
    if s.split_once('.').is_some_and(|(_, behind)| behind.len() > 15) {
        s = format!("{v:.15}").trim_end_matches('0').trim_end_matches('.').to_string();
    }
    let s = s.as_str();
    match s.strip_prefix('-') {
        Some(r) if r.starts_with("0.") => format!("-{}", &r[1..]),
        None if s.starts_with("0.") => s[1..].to_string(),
        _ => s.to_string(),
    }
}

// ---- files of a pack ----

type Files = BTreeMap<String, Vec<u8>>;

/// What is read of a pack. Overlays have the same folders below their own.
fn wanted(path: &str) -> bool {
    path == "pack.mcmeta"
        || path.ends_with(".mcfunction")
        || path.ends_with(".json") && path.contains("/tags/function/")
}

fn walk(folder: &Path, at: &str, found: &mut dyn FnMut(&str, &Path) -> Result<(), String>) -> Result<(), String> {
    let all = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for entry in all.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        let path = if at.is_empty() { name } else { format!("{at}/{name}") };
        // Links could lead out of the folder of this Instance, which vanilla does not allow either.
        if kind.is_dir() {
            walk(&entry.path(), &path, found)?;
        } else if kind.is_file() {
            found(&path, &entry.path())?;
        }
    }
    Ok(())
}

/// The files of a pack that matter, and the names of all.
fn files(pack: &Path) -> Result<(Files, Vec<String>), String> {
    let (mut l, mut names, mut total) = (Files::new(), Vec::new(), 0);
    if pack.is_dir() {
        walk(pack, "", &mut |path, file| {
            names.push(path.to_string());
            if wanted(path) {
                let mut bytes = Vec::new();
                let read = std::fs::File::open(file).and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes));
                read.map_err(|e| format!("{path}: {e}"))?;
                total = fits(path, bytes.len() as u64, total)?;
                l.insert(path.to_string(), bytes);
            }
            Ok(())
        })?;
        return Ok((l, names));
    }
    let size = std::fs::metadata(pack).map_err(|e| e.to_string())?.len();
    fits("The file", 0, size)?;
    let zip = std::fs::read(pack).map_err(|e| e.to_string())?;
    for (path, entry) in entries(&zip).ok_or("This is no .zip file that can be read")? {
        if wanted(&path) {
            let bytes = entry.read(&zip).map_err(|e| format!("{path}: {e}"))?;
            total = fits(&path, bytes.len() as u64, total)?;
            l.insert(path.clone(), bytes);
        }
        names.push(path);
    }
    Ok((l, names))
}

fn fits(path: &str, size: u64, total: u64) -> Result<u64, String> {
    if size > MAX_FILE || total + size > MAX_PACK {
        return Err(format!("{path}: too big"));
    }
    Ok(total + size)
}

/// Where a file is in a .zip.
struct Packed {
    method: u16,
    encrypted: bool,
    crc: u32,
    size: usize,
    at: usize,
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

/// The central directory of a .zip, without folders.
fn entries(zip: &[u8]) -> Option<Vec<(String, Packed)>> {
    let last = zip.len().checked_sub(22)?;
    let end = (last.saturating_sub(65_535)..=last).rev().find(|i| zip[*i..].starts_with(b"PK\x05\x06"))?;
    let (count, mut at) = (u16_at(zip, end + 10)?, u32_at(zip, end + 16)?);
    let mut l = Vec::new();
    for _ in 0..count {
        if !zip.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (name, extra, comment) = (u16_at(zip, at + 28)?, u16_at(zip, at + 30)?, u16_at(zip, at + 32)?);
        let path = String::from_utf8_lossy(zip.get(at + 46..at + 46 + name)?).into_owned();
        if !path.ends_with('/') {
            let packed = Packed {
                encrypted: u16_at(zip, at + 8)? & 1 != 0,
                method: u16_at(zip, at + 10)? as u16,
                crc: u32_at(zip, at + 16)? as u32,
                size: u32_at(zip, at + 20)?,
                at: u32_at(zip, at + 42)?,
            };
            l.push((path, packed));
        }
        at += 46 + name + extra + comment;
    }
    Some(l)
}

impl Packed {
    fn read(&self, zip: &[u8]) -> Result<Vec<u8>, String> {
        let data = || {
            zip.get(self.at..)?.starts_with(b"PK\x03\x04").then_some(())?;
            let from = self.at + 30 + u16_at(zip, self.at + 26)? + u16_at(zip, self.at + 28)?;
            zip.get(from..from.checked_add(self.size)?)
        };
        let data = data().ok_or("the .zip file is broken here")?;
        let mut out = Vec::new();
        match (self.encrypted, self.method) {
            (false, 0) => out.extend_from_slice(data),
            (false, 8) => {
                flate2::read::DeflateDecoder::new(data)
                    .take(MAX_FILE + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| e.to_string())?;
            }
            _ => return Err("it is packed in a way that cannot be read".into()),
        }
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        if out.len() as u64 <= MAX_FILE && crc.sum() != self.crc {
            return Err("the .zip file is broken here".into());
        }
        Ok(out)
    }
}

// ---- packs ----

/// `InclusiveRange` of formats: a number, two of them, or the lowest and the highest.
fn covers(v: &Value, format: i64) -> bool {
    let (from, to) = match v {
        Value::Array(l) => (l.first().and_then(Value::as_i64), l.last().and_then(Value::as_i64)),
        Value::Object(o) => {
            (o.get("min_inclusive").and_then(Value::as_i64), o.get("max_inclusive").and_then(Value::as_i64))
        }
        v => (v.as_i64(), v.as_i64()),
    };
    from.zip(to).is_some_and(|(a, b)| (a..=b).contains(&format))
}

/// A tag in a file (`TagFile`).
#[derive(Default)]
struct TagEntries(Vec<(String, bool)>);

/// A name with its namespace, and with the `#` of a tag.
fn whole(id: &str) -> Option<String> {
    let (sign, name) = id.strip_prefix('#').map_or(("", id), |n| ("#", n));
    let (space, path) = name.split_once(':').unwrap_or(("minecraft", name));
    (valid(space, false) && valid(path, true)).then(|| format!("{sign}{space}:{path}"))
}

fn tag_file(bytes: &[u8]) -> Result<(bool, Vec<(String, bool)>), String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let values = v["values"].as_array().ok_or("it has no values")?;
    let one = |v: &Value| {
        let (id, required) = match v {
            Value::String(s) => (Some(s.as_str()), true),
            v => (v["id"].as_str(), v["required"].as_bool().unwrap_or(true)),
        };
        id.and_then(whole).map(|id| (id, required)).ok_or_else(|| format!("{v} is no function"))
    };
    Ok((v["replace"].as_bool().unwrap_or(false), values.iter().map(one).collect::<Result<_, _>>()?))
}

/// Read all packs of a folder. Gives back what is on by then, and what the owner should know.
pub fn load(folder: &Path, choice: &Choice) -> (Packs, Choice, Vec<String>) {
    let (mut packs, mut notes) = (Packs::default(), Vec::new());
    let mut there: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && entry.path().join("pack.mcmeta").is_file() || kind.is_file() && name.ends_with(".zip") {
            there.insert(format!("file/{name}"), entry.path());
        } else if kind.is_dir() {
            notes.push(format!("{FOLDER}/{name} is left out: it has no pack.mcmeta"));
        }
    }
    if there.is_empty() && choice.is_empty() {
        return (packs, Choice::default(), notes);
    }
    let mut read: BTreeMap<String, (Files, Value)> = BTreeMap::new();
    for (id, path) in &there {
        let pack = files(path).and_then(|(files, names)| {
            let meta = files.get("pack.mcmeta").ok_or("it has no pack.mcmeta")?;
            let meta: Value = serde_json::from_slice(meta).map_err(|e| format!("pack.mcmeta: {e}"))?;
            Ok((files, names, meta))
        });
        match pack {
            Ok((files, names, meta)) => {
                let about = super::nbt::parse_snbt(&meta["pack"]["description"].to_string())
                    .unwrap_or(Tag::String(String::new()));
                packs.known.insert(id.clone(), super::server_state::component(&about));
                let mut others = not_read(&names);
                let old = others.len();
                others.retain(|kind| !matches!(kind.as_str(), "functions" | "tags/functions"));
                if others.len() < old && !choice.off.contains(id) {
                    notes.push(format!(
                        "{FOLDER}/{}: since Minecraft 1.21 the folder functions is called function, also in tags. Rename it, or its functions are not read",
                        &id[5..]
                    ));
                }
                if !others.is_empty() && !choice.off.contains(id) {
                    notes.push(format!(
                        "{FOLDER}/{}: only functions and their tags are used so far, not {}",
                        &id[5..],
                        others.join(", ")
                    ));
                }
                read.insert(id.clone(), (files, meta));
            }
            Err(e) => notes.push(format!("{FOLDER}/{} is left out: {e}", &id[5..])),
        }
    }
    let there = |id: &String| BUILT_IN.contains(&id.as_str()) || read.contains_key(id);
    let mut now = Choice { on: choice.selected().into_iter().filter(there).collect(), off: choice.off.clone() };
    for id in read.keys() {
        if !now.on.contains(id) && !now.off.contains(id) {
            now.on.push(id.clone());
        }
    }

    // Later packs win over those before them, and add to their tags.
    let (mut functions, mut tags): (BTreeMap<String, &[u8]>, BTreeMap<String, TagEntries>) = Default::default();
    for id in &now.on {
        let Some((files, meta)) = read.get(id) else { continue };
        let mut roots = vec![String::new()];
        for o in meta["overlays"]["entries"].as_array().into_iter().flatten() {
            if let Some(dir) = o["directory"].as_str().filter(|_| covers(&o["formats"], FORMAT)) {
                roots.push(format!("{dir}/"));
            }
        }
        // An overlay takes the place of files with the same name, also of tags.
        let mut all: BTreeMap<&str, &[u8]> = BTreeMap::new();
        for root in &roots {
            let data = format!("{root}data/");
            all.extend(files.iter().filter_map(|(path, b)| Some((path.strip_prefix(&data)?, b.as_slice()))));
        }
        for (path, bytes) in all {
            let Some((space, rest)) = path.split_once('/') else { continue };
            let (name, tag) = match (rest.strip_prefix("function/"), rest.strip_prefix("tags/function/")) {
                (Some(n), _) => (n.strip_suffix(".mcfunction"), false),
                (_, Some(n)) => (n.strip_suffix(".json"), true),
                _ => continue,
            };
            let Some(name) = name else { continue };
            if !valid(space, false) || !valid(name, true) {
                notes.push(format!(
                    "{FOLDER}/{}: data/{path} is left out: names are lower case, without spaces",
                    &id[5..]
                ));
                continue;
            }
            let name = format!("{space}:{name}");
            if !tag {
                functions.insert(name, bytes);
                continue;
            }
            match tag_file(bytes) {
                Ok((replace, l)) => {
                    let t = tags.entry(name).or_default();
                    if replace {
                        t.0.clear();
                    }
                    t.0.extend(l);
                }
                Err(e) => notes.push(format!("{FOLDER}/{}: data/{path} cannot be read: {e}", &id[5..])),
            }
        }
    }
    for (id, bytes) in functions {
        let parsed = std::str::from_utf8(bytes).map_err(|e| e.to_string()).and_then(|text| Function::parse(&id, text));
        match parsed {
            Ok(f) => {
                packs.functions.insert(id, Arc::new(f));
            }
            Err(e) => notes.push(format!("Failed to load function {id}: {e}")),
        }
    }
    for id in tags.keys() {
        let mut done = BTreeMap::new();
        match resolve(id, &tags, &packs.functions, &mut done, &mut BTreeSet::new()) {
            Ok(l) => {
                packs.tags.insert(id.clone(), l);
            }
            Err(missing) => notes
                .push(format!("Couldn't load tag {id} as it is missing following references: {}", missing.join(", "))),
        }
    }
    (packs, now, notes)
}

/// `TagLoader.build`: each function once, where it comes first. What is missing makes the whole tag fail, unless it is
/// not required.
fn resolve(
    id: &str,
    tags: &BTreeMap<String, TagEntries>,
    functions: &BTreeMap<String, Arc<Function>>,
    done: &mut BTreeMap<String, Result<Vec<Arc<Function>>, Vec<String>>>,
    under_way: &mut BTreeSet<String>,
) -> Result<Vec<Arc<Function>>, Vec<String>> {
    if let Some(r) = done.get(id) {
        return r.clone();
    }
    let Some(entries) = tags.get(id).filter(|_| under_way.insert(id.to_string())) else {
        return Err(vec![format!("#{id}")]);
    };
    let (mut l, mut missing): (Vec<Arc<Function>>, Vec<String>) = (Vec::new(), Vec::new());
    for (name, required) in &entries.0 {
        let found = match name.strip_prefix('#') {
            Some(tag) => resolve(tag, tags, functions, done, under_way).ok(),
            None => functions.get(name).map(|f| vec![f.clone()]),
        };
        match found {
            Some(found) => {
                for f in found {
                    if !l.iter().any(|x| Arc::ptr_eq(x, &f)) {
                        l.push(f);
                    }
                }
            }
            None if *required => missing.push(name.clone()),
            None => {}
        }
    }
    under_way.remove(id);
    let r = if missing.is_empty() { Ok(l) } else { Err(missing) };
    done.insert(id.to_string(), r.clone());
    r
}

/// Kinds of files a pack has that do nothing here.
fn not_read(names: &[String]) -> Vec<String> {
    let kind = |path: &String| {
        let rest = path
            .split_once("data/")
            .filter(|(before, _)| before.is_empty() || before.ends_with('/'))?
            .1
            .split_once('/')?
            .1;
        let (kind, more) = rest.split_once('/')?;
        let kind = if kind == "tags" || kind == "worldgen" {
            format!("{kind}/{}", more.split_once('/')?.0)
        } else {
            kind.to_string()
        };
        (!matches!(kind.as_str(), "function" | "tags/function")).then_some(kind)
    };
    names.iter().filter_map(kind).collect::<BTreeSet<_>>().into_iter().collect()
}

// ---- of an Instance ----

impl TenantRuntime {
    fn datapack_folder(&self) -> PathBuf {
        match &self.home {
            Some(home) => home.instance().config.with_file_name(FOLDER),
            None => crate::panel::tenant_root_dir(&self.saver.1, &self.host).join(FOLDER),
        }
    }

    /// When an Instance wakes up, before anybody is there.
    pub(crate) fn first_datapacks(&self) {
        let folder = self.datapack_folder();
        let choice = self.inner.lock().state.packs.clone();
        if folder.is_dir() || !choice.is_empty() {
            let (packs, choice, notes) = load(&folder, &choice);
            self.tell_notes(&notes);
            self.take_datapacks(&mut self.inner.lock(), packs, choice);
        }
    }

    fn tell_notes(&self, notes: &[String]) {
        notes.iter().for_each(|n| tracing::warn!(instance = self.whereabouts(), "{n}"));
    }

    fn take_datapacks(&self, g: &mut TenantInner, packs: Packs, choice: Choice) {
        if g.state.packs != choice {
            g.state.packs = choice;
            g.survival_dirty = true;
        }
        if !packs.known.is_empty() {
            let on = g.state.packs.on.iter().filter(|id| !BUILT_IN.contains(&id.as_str())).count();
            tracing::info!(
                instance = self.whereabouts(),
                "Loaded {} functions. Data packs that are on: {on} of {}",
                packs.functions.len(),
                packs.known.len()
            );
        }
        g.packs = packs;
        g.packs_new = true;
    }

    /// `MinecraftServer.reloadResources`: read everything again beside the game.
    pub(crate) fn reload_datapacks(&self, choice: Choice) {
        let (folder, ready, place) = (self.datapack_folder(), self.packs_ready.clone(), self.whereabouts().to_string());
        let mine = ready.newest.fetch_add(1, Ordering::Relaxed) + 1;
        let work = move || {
            let (packs, choice, notes) = load(&folder, &choice);
            let mut to = ready.packs.lock();
            // Somebody may have asked again meanwhile.
            if ready.newest.load(Ordering::Relaxed) == mine {
                notes.iter().for_each(|n| tracing::warn!(instance = place, "{n}"));
                *to = Some((packs, choice));
                ready.done.store(mine, Ordering::Release);
            }
        };
        if let Err(e) = std::thread::Builder::new().name("atomic-datapacks".into()).spawn(work) {
            tracing::error!("Could not start a thread to read data packs: {e}");
        }
    }

    /// Between two ticks: what was read takes effect.
    pub(crate) fn new_datapacks(&self, g: &mut TenantInner) {
        if self.packs_ready.done.load(Ordering::Acquire) != g.packs_taken {
            g.packs_taken = self.packs_ready.done.load(Ordering::Acquire);
            if let Some((packs, choice)) = self.packs_ready.packs.lock().take() {
                self.take_datapacks(g, packs, choice);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::nbt::parse_snbt_compound;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("atomic-datapacks-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(folder: &Path, path: &str, text: &str) {
        let to = folder.join(path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
    }

    fn lines(f: &Function) -> Vec<&str> {
        f.lines.iter().map(|l| if let Line::Plain(l) = l { l.line() } else { "$" }).collect()
    }

    fn names(l: &[Arc<Function>]) -> Vec<&str> {
        l.iter().map(|f| f.id.as_str()).collect()
    }

    #[test]
    fn functions_are_read_line_by_line() {
        let f = Function::parse("a:b", "\u{feff}# hello\r\n\r\n  say one  \nsay \\\n   two \\\n three\n").unwrap();
        assert_eq!(lines(&f), ["say one", "say two three"]);
        let fails = |t: &str| Function::parse("a:b", t).unwrap_err();
        assert!(fails("say a\n//no").contains("use '#' not '//'"));
        assert!(fails("/say a").contains("did you mean 'say'"));
        assert!(fails("say a\\").contains("continuation"));
        assert!(fails("say a\nnonsense").contains("line 2"), "{}", fails("say a\nnonsense"));
        assert!(fails("op somebody").contains("may not run"));
        assert!(fails("execute as @a run return run op somebody").contains("may not run: op"));
        assert!(Function::parse("a:b", "execute if score run op matches 1 run say hi").is_ok());
        assert!(fails("$say nothing").contains("No variables"));
        assert!(fails("$say $(a b)").contains("Invalid macro variable name 'a b'"));
        assert!(fails("$say $(a").contains("Unterminated"));
    }

    #[test]
    fn macros_take_what_they_are_given() {
        let f = Function::parse("a:b", "$say $(x) and $(y), $(x)$\nsay plain").unwrap();
        assert_eq!(f.params, ["x", "y"]);
        let with = |args: &str| {
            let l = f.with(Some(&parse_snbt_compound(args).unwrap()))?;
            Ok::<_, Text>(
                l.iter()
                    .map(|l| if let Line::Plain(l) = l { l.line().to_string() } else { "$".into() })
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(with("{x:1.50d,y:\"a b\"}").unwrap(), ["say 1.5 and a b, 1.5$", "say plain"]);
        assert_eq!(with("{x:5b,y:[1,2]}").unwrap()[0], "say 5 and [1,2], 5$");
        assert_eq!(with("{x:-0.0d,y:-0.0f}").unwrap()[0], "say 0 and 0, 0$");
        // What was filled in lately is not made again, and neither is what has no macros in it.
        let fill = |n: usize| f.with(Some(&parse_snbt_compound(&format!("{{x:{n},y:0}}")).unwrap())).unwrap();
        let first = fill(0);
        (1..REMEMBERED).for_each(|n| drop(fill(n)));
        assert!(Arc::ptr_eq(&first, &fill(0)));
        fill(REMEMBERED);
        assert!(Arc::ptr_eq(&first, &fill(0)), "the one that was not used for longest goes first");
        (20..20 + REMEMBERED).for_each(|n| drop(fill(n)));
        assert!(!Arc::ptr_eq(&first, &fill(0)));
        assert_eq!(f.filled.lock().len(), REMEMBERED);
        assert_eq!(with("{x:1}").unwrap_err().to_plain(), "commands.function.error.missing_argument(a:b, y)");
        assert_eq!(f.with(None).unwrap_err().to_plain(), "commands.function.error.missing_arguments(a:b)");
    }

    #[test]
    fn numbers_look_like_those_of_java() {
        // What DecimalFormat("#") with 15 digits gave.
        for (v, s) in [
            (0.5, ".5"),
            (-0.5, "-.5"),
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0, "1"),
            (1e20, "100000000000000000000"),
            (1e-16, "0"),
            (1e-5, ".00001"),
            (160.1, "160.1"),
            (12.7, "12.7"),
            (99999.99, "99999.99"),
            (1.0 / 3.0, ".333333333333333"),
        ] {
            assert_eq!(decimal(v), s);
        }
        assert_eq!(decimal(0.1f32 as f64), ".100000001490116");
    }

    #[test]
    fn packs_build_on_each_other() {
        let dir = Folder::new();
        let at = &dir.0;
        write(
            at,
            "a/pack.mcmeta",
            r#"{"pack":{"pack_format":81,"description":"First"},"overlays":{"entries":[{"formats":[80,90],"directory":"new"},{"formats":48,"directory":"old"}]}}"#,
        );
        write(at, "a/data/x/function/one.mcfunction", "say a");
        write(at, "a/data/x/function/deep/two.mcfunction", "say two");
        write(at, "a/new/data/x/function/deep/two.mcfunction", "say new");
        write(at, "a/old/data/x/function/deep/two.mcfunction", "say old");
        write(at, "a/data/x/function/broken.mcfunction", "nonsense");
        write(at, "a/data/x/function/Bad.mcfunction", "say a");
        write(at, "a/data/x/recipe/cake.json", "{}");
        write(at, "a/data/minecraft/tags/function/tick.json", r##"{"values":["x:one","#x:more"]}"##);
        write(
            at,
            "a/data/x/tags/function/more.json",
            r#"{"values":["x:deep/two","x:one",{"id":"x:gone","required":false}]}"#,
        );
        write(at, "a/data/x/tags/function/incomplete.json", r#"{"values":["x:one","x:broken"]}"#);
        write(at, "a/data/x/tags/function/circle.json", r##"{"values":["#x:circle"]}"##);
        write(at, "b/pack.mcmeta", r#"{"pack":{"pack_format":81,"description":"Second"}}"#);
        write(at, "b/data/x/function/one.mcfunction", "say b");
        write(at, "b/data/x/function/three.mcfunction", "say three");
        write(at, "b/data/minecraft/tags/function/tick.json", r#"{"values":["x:three"]}"#);
        write(at, "c/readme.txt", "no pack");

        let (p, choice, notes) = load(at, &Choice::default());
        assert_eq!(choice.on, ["vanilla", "file/bukkit", "paper", "file/a", "file/b"]);
        assert_eq!(lines(p.function("x:one").unwrap()), ["say b"]);
        assert_eq!(lines(p.function("x:deep/two").unwrap()), ["say new"]);
        assert_eq!(names(p.tag("minecraft:tick")), ["x:one", "x:deep/two", "x:three"]);
        assert!(!p.has_tag("x:incomplete") && !p.has_tag("x:circle"));
        let notes = notes.join("\n");
        for what in ["x:broken", "Bad.mcfunction", "not recipe", "x:incomplete", "x:circle", "c is left out"] {
            assert!(notes.contains(what), "{what} in {notes}");
        }

        // One that is switched off stays so, and the order is kept.
        let off =
            Choice { on: vec!["file/b".into(), "vanilla".into(), "file/gone".into()], off: vec!["file/a".into()] };
        let (p, choice, _) = load(at, &off);
        assert_eq!(choice.on, ["file/b", "vanilla"]);
        assert_eq!(names(p.tag("minecraft:tick")), ["x:three"]);
        assert_eq!(p.known.len(), 2);
    }

    /// A .zip with one file stored and the others deflated.
    fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (i, (name, text)) in files.iter().enumerate() {
            let mut crc = flate2::Crc::new();
            crc.update(text.as_bytes());
            let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            packed.write_all(text.as_bytes()).unwrap();
            let (method, data) = if i == 0 { (0u16, text.as_bytes().to_vec()) } else { (8, packed.finish().unwrap()) };
            let mut head = Vec::new();
            head.extend([20, 0, 0, 0]);
            head.extend(method.to_le_bytes());
            head.extend([0; 4]);
            head.extend(crc.sum().to_le_bytes());
            head.extend((data.len() as u32).to_le_bytes());
            head.extend((text.len() as u32).to_le_bytes());
            head.extend((name.len() as u16).to_le_bytes());
            head.extend([0; 2]);
            dir.extend(b"PK\x01\x02\x14\x00");
            dir.extend(&head);
            dir.extend([0; 10]);
            dir.extend((out.len() as u32).to_le_bytes());
            dir.extend(name.as_bytes());
            out.extend(b"PK\x03\x04");
            out.extend(&head);
            out.extend(name.as_bytes());
            out.extend(data);
        }
        let (at, n) = (out.len() as u32, files.len() as u16);
        out.extend(&dir);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(n.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0; 2]);
        out
    }

    #[test]
    fn packs_can_be_zip_files() {
        let dir = Folder::new();
        let whole = zip(&[
            ("pack.mcmeta", r#"{"pack":{"pack_format":81,"description":"Z"}}"#),
            ("data/z/function/a.mcfunction", "say a\nsay a\nsay a\n"),
        ]);
        std::fs::write(dir.0.join("z.zip"), &whole).unwrap();
        // Nothing that is broken may bring the server down.
        for n in 0..whole.len() {
            let mut broken = whole.clone();
            broken[n] ^= 0x55;
            for (_, e) in entries(&broken).into_iter().flatten() {
                let _ = e.read(&broken);
            }
            let _ = entries(&whole[..n]);
        }
        std::fs::write(dir.0.join("broken.zip"), &whole[..whole.len() - 30]).unwrap();
        let (p, choice, notes) = load(&dir.0, &Choice::default());
        assert_eq!(lines(p.function("z:a").unwrap()), ["say a"; 3]);
        assert_eq!(choice.on.last().unwrap(), "file/z.zip");
        assert!(notes.iter().any(|n| n.contains("broken.zip")), "{notes:?}");
    }
}

//! `world.toml`: what a World is, and what is different there than in the rest of its Instance.

use crate::vanilla::gamerules::{GameRules, RULES, RuleKind};
use atomic_protocol::types::BlockPos;
use atomic_world::DimensionKind;
use atomic_world::source::LevelType;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use toml_edit::{DocumentMut, InlineTable, Item, Table, TableLike, Value};

pub const FILE: &str = "world.toml";
pub const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const HEADER: &str = "# A World of this Instance. Every setting that is not here is that of the Instance.\n# `network reload` takes changes over.\n\n";

/// A place to stand, and where to look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
}

impl Spot {
    pub fn block(&self) -> BlockPos {
        BlockPos::new(self.x.floor() as i32, self.y.floor() as i32, self.z.floor() as i32)
    }

    pub fn of([x, y, z]: [f64; 3], (yaw, pitch): (f32, f32)) -> Self {
        Self { x, y, z, yaw, pitch }
    }

    /// The middle of a block.
    pub fn on(p: BlockPos) -> Self {
        Self { x: p.x as f64 + 0.5, y: p.y as f64, z: p.z as f64 + 0.5, yaw: 0.0, pitch: 0.0 }
    }

    pub fn is_possible(&self) -> bool {
        self.x.abs() < 3.0e7 && self.z.abs() < 3.0e7 && self.y.abs() < 2.0e7 && self.yaw.is_finite() && self.pitch.is_finite()
    }

    /// Without a tail of digits nobody typed.
    pub fn rounded(self) -> Self {
        let r = |v: f64| (v * 1000.0).round() / 1000.0;
        let a = |v: f32| ((v as f64 * 10.0).round() / 10.0) as f32;
        Self { x: r(self.x), y: r(self.y), z: r(self.z), yaw: a(self.yaw), pitch: a(self.pitch) }
    }

    pub fn to_toml(self) -> InlineTable {
        let mut t = InlineTable::new();
        t.insert("x", self.x.into());
        t.insert("y", self.y.into());
        t.insert("z", self.z.into());
        for (k, v) in [("yaw", self.yaw), ("pitch", self.pitch)] {
            if v != 0.0 {
                // By its shortest text, or 0.1 becomes 0.10000000149.
                t.insert(k, v.to_string().parse::<f64>().unwrap_or_default().into());
            }
        }
        t
    }
}

impl std::fmt::Display for Spot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.x, self.y, self.z)
    }
}

/// Settings a World can have of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overrides {
    pub difficulty: Option<u8>,
    pub pvp: Option<bool>,
    pub hunger: Option<bool>,
    pub spawn_monsters: Option<bool>,
    pub spawn_animals: Option<bool>,
    pub allow_nether: Option<bool>,
    pub view_distance: Option<i32>,
    /// Number of the rule and its value.
    pub gamerules: Vec<(usize, i32)>,
}

/// Names of the settings in [`Overrides`] apart from game rules.
pub const SETTINGS: [&str; 7] = ["difficulty", "pvp", "hunger", "spawn_monsters", "spawn_animals", "allow_nether", "view_distance"];

impl Overrides {
    /// Change a setting by its name; `None` gives it back to the Instance.
    pub fn set(&mut self, name: &str, value: Option<&str>) -> Result<(), String> {
        let yes_or_no = |v: &str| match v {
            "true" | "on" => Ok(true),
            "false" | "off" => Ok(false),
            _ => Err(format!("{name} is true or false, not {v:?}")),
        };
        match name {
            "difficulty" => {
                let find = |v: &str| DIFFICULTIES.iter().position(|d| *d == v).map(|i| i as u8);
                self.difficulty = value.map(|v| find(v).ok_or(format!("difficulty is one of {}, not {v:?}", DIFFICULTIES.join(", ")))).transpose()?;
            }
            "view_distance" => {
                let find = |v: &str| v.parse().ok().filter(|v| (2..=32).contains(v)).ok_or(format!("view_distance is a number from 2 to 32, not {v:?}"));
                self.view_distance = value.map(find).transpose()?;
            }
            "pvp" => self.pvp = value.map(yes_or_no).transpose()?,
            "hunger" => self.hunger = value.map(yes_or_no).transpose()?,
            "spawn_monsters" => self.spawn_monsters = value.map(yes_or_no).transpose()?,
            "spawn_animals" => self.spawn_animals = value.map(yes_or_no).transpose()?,
            "allow_nether" => self.allow_nether = value.map(yes_or_no).transpose()?,
            _ => return Err(format!("There is no setting {name}. A World can have {}", SETTINGS.join(", "))),
        }
        Ok(())
    }

    /// A setting as it stands in the file.
    pub fn get(&self, name: &str) -> Option<String> {
        match name {
            "difficulty" => self.difficulty.map(|d| DIFFICULTIES[usize::from(d.min(3))].to_string()),
            "view_distance" => self.view_distance.map(|v| v.to_string()),
            "pvp" => self.pvp.map(|v| v.to_string()),
            "hunger" => self.hunger.map(|v| v.to_string()),
            "spawn_monsters" => self.spawn_monsters.map(|v| v.to_string()),
            "spawn_animals" => self.spawn_animals.map(|v| v.to_string()),
            "allow_nether" => self.allow_nether.map(|v| v.to_string()),
            _ => None,
        }
    }

    pub fn set_rule(&mut self, idx: usize, value: Option<i32>) {
        self.gamerules.retain(|r| r.0 != idx);
        self.gamerules.extend(value.map(|v| (idx, v)));
        self.gamerules.sort_unstable();
    }

    pub fn rule(&self, idx: usize) -> Option<i32> {
        self.gamerules.iter().find(|r| r.0 == idx).map(|r| r.1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldConfig {
    /// Terrain around what comes from a file, or all of it.
    pub level: LevelType,
    /// The dimension players come into.
    pub entry: DimensionKind,
    pub seed: u64,
    /// `/world unload` turns this off, and then nobody can go there.
    pub loaded: bool,
    pub spawn: Option<Spot>,
    /// The schematic or world it was made from.
    pub made_from: Option<String>,
    pub own: Overrides,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            level: LevelType::Normal,
            entry: DimensionKind::Overworld,
            seed: 0,
            loaded: true,
            spawn: None,
            made_from: None,
            own: Overrides::default(),
        }
    }
}

/// What `/world create` and `type` can be.
pub const TYPES: [&str; 5] = ["normal", "flat", "empty", "nether", "end"];

impl WorldConfig {
    pub fn of_type(name: &str) -> Option<Self> {
        let (level, entry) = match name {
            "normal" => (LevelType::Normal, DimensionKind::Overworld),
            "flat" => (LevelType::Flat, DimensionKind::Overworld),
            "empty" => (LevelType::Empty, DimensionKind::Overworld),
            "nether" => (LevelType::Normal, DimensionKind::TheNether),
            "end" => (LevelType::Normal, DimensionKind::TheEnd),
            _ => return None,
        };
        Some(Self { level, entry, ..Self::default() })
    }

    pub fn type_name(&self) -> &'static str {
        match (self.entry, self.level) {
            (DimensionKind::TheNether, _) => "nether",
            (DimensionKind::TheEnd, _) => "end",
            (_, LevelType::Normal) => "normal",
            (_, LevelType::Flat) => "flat",
            (_, LevelType::Empty) => "empty",
        }
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct File {
            #[serde(rename = "type")]
            kind: String,
            seed: Option<i64>,
            loaded: Option<bool>,
            spawn: Option<Spot>,
            made_from: Option<String>,
            #[serde(default)]
            settings: BTreeMap<String, toml::Value>,
            #[serde(default)]
            gamerules: BTreeMap<String, toml::Value>,
        }
        let file: File = toml::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|e| e.to_string())?;
        let mut config = Self::of_type(&file.kind).ok_or_else(|| format!("type is one of {}, not {:?}", TYPES.join(", "), file.kind))?;
        config.seed = file.seed.unwrap_or_default() as u64;
        config.loaded = file.loaded.unwrap_or(true);
        config.made_from = file.made_from;
        config.spawn = file.spawn;
        if file.spawn.is_some_and(|s| !s.is_possible()) {
            return Err("the spawn is outside of the World".into());
        }
        let plain = |v: &toml::Value| match v {
            toml::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        for (name, value) in &file.settings {
            config.own.set(name, Some(&plain(value)))?;
        }
        for (name, value) in &file.gamerules {
            let idx = GameRules::index_of(name).ok_or_else(|| format!("There is no game rule {name}"))?;
            config.own.set_rule(idx, Some(GameRules::value_of(idx, &plain(value)).ok_or_else(|| wrong_value(idx))?));
        }
        Ok(config)
    }

    /// Bring a file up to date. Comments, order and what is not known here stay.
    pub fn store(&self, path: &Path) -> Result<(), String> {
        let store = || -> Result<(), Box<dyn std::error::Error>> {
            let before = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e.into()),
            };
            let after = self.edit(before.strip_prefix('\u{feff}').unwrap_or(&before))?;
            let windows = before.contains("\r\n");
            let after = if windows { after.replace("\r\n", "\n").replace('\n', "\r\n") } else { after };
            let temp = path.with_extension("toml.tmp");
            std::fs::write(&temp, after)?;
            std::fs::rename(&temp, path)?;
            Ok(())
        };
        store().map_err(|e| format!("{}: {e}", path.display()))
    }

    fn edit(&self, before: &str) -> Result<String, toml_edit::TomlError> {
        let new = before.trim().is_empty();
        let mut doc: DocumentMut = before.parse()?;
        put(&mut *doc, "type", Some(self.type_name().into()));
        put(&mut *doc, "seed", Some((self.seed as i64).into()));
        put(&mut *doc, "loaded", (!self.loaded).then(|| false.into()));
        put(&mut *doc, "made_from", self.made_from.as_deref().map(Into::into));
        put(&mut *doc, "spawn", self.spawn.map(|s| Value::InlineTable(s.to_toml())));
        let mut table = |name: &str, all: Vec<(&str, Option<Value>)>| {
            if !doc.contains_key(name) {
                if all.iter().all(|a| a.1.is_none()) {
                    return;
                }
                doc.insert(name, Item::Table(Table::new()));
            }
            if let Some(t) = doc.get_mut(name).and_then(Item::as_table_like_mut) {
                all.into_iter().for_each(|(key, value)| put(t, key, value));
                if t.is_empty() {
                    doc.remove(name);
                }
            }
        };
        let o = &self.own;
        let settings = vec![
            ("difficulty", o.get("difficulty").map(Into::into)),
            ("pvp", o.pvp.map(Into::into)),
            ("hunger", o.hunger.map(Into::into)),
            ("spawn_monsters", o.spawn_monsters.map(Into::into)),
            ("spawn_animals", o.spawn_animals.map(Into::into)),
            ("allow_nether", o.allow_nether.map(Into::into)),
            ("view_distance", o.view_distance.map(|v| i64::from(v).into())),
        ];
        table("settings", settings);
        let rule = |(i, r): (usize, &(&'static str, RuleKind, i32))| {
            let value = o.rule(i).map(|v| match r.1 {
                RuleKind::Bool => Value::from(v != 0),
                RuleKind::Int => Value::from(i64::from(v)),
            });
            (r.0, value)
        };
        table("gamerules", RULES.iter().enumerate().map(rule).collect());
        let text = doc.to_string();
        Ok(if new { format!("{HEADER}{text}") } else { text })
    }
}

/// What a game rule can be, for somebody who tried something else.
pub fn wrong_value(idx: usize) -> String {
    match RULES[idx].1 {
        RuleKind::Bool => format!("{} is true or false", RULES[idx].0),
        RuleKind::Int => format!("{} is a number", RULES[idx].0),
    }
}

/// Set a value and leave the comments next to it alone, or take it out.
pub fn put(table: &mut dyn TableLike, key: &str, value: Option<Value>) {
    let Some(mut value) = value else {
        table.remove(key);
        return;
    };
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) if same(old, &value) => {}
        Some(old) => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        None => {
            table.insert(key, Item::Value(value));
        }
    }
}

/// Whether two values are the same, however they are written.
fn same(a: &Value, b: &Value) -> bool {
    let number = |v: &Value| v.as_float().or(v.as_integer().map(|i| i as f64));
    match (a, b) {
        (Value::InlineTable(a), Value::InlineTable(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w))),
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => x == y,
            _ => a.as_str().is_some() && a.as_str() == b.as_str() || a.as_bool().is_some() && a.as_bool() == b.as_bool(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_what_its_owner_wrote() {
        let mut c = WorldConfig::of_type("empty").unwrap();
        c.seed = (-5i64) as u64;
        c.spawn = Some(Spot { x: 0.5, y: 64.0, z: 0.5, yaw: 90.1, pitch: 0.0 });
        let fresh = c.edit("").unwrap();
        assert_eq!(WorldConfig::parse(&fresh).unwrap(), c);
        assert!(!fresh.contains("[settings]") && fresh.contains("yaw = 90.1"), "{fresh}");

        let mine = "type = \"empty\" # nothing here\nseed = -5\nspawn = { x = 0.5, y = 64, z = 0.5, yaw = 90.1 }\n\n[settings]\npvp = false # no fights\nview_distance = 6\n";
        let mut c = WorldConfig::parse(mine).unwrap();
        c.own.set("view_distance", None).unwrap();
        c.own.set("difficulty", Some("hard")).unwrap();
        c.own.set("hunger", Some("off")).unwrap();
        c.own.set_rule(GameRules::index_of("doDaylightCycle").unwrap(), Some(0));
        c.own.set_rule(GameRules::index_of("randomTickSpeed").unwrap(), Some(9));
        let after = c.edit(mine).unwrap();
        assert!(after.starts_with("type = \"empty\" # nothing here\nseed = -5\nspawn = { x = 0.5, y = 64, z = 0.5, yaw = 90.1 }\n"), "{after}");
        assert!(after.contains("pvp = false # no fights") && after.contains("hunger = false") && after.contains("doDaylightCycle = false") && !after.contains("view_distance"), "{after}");
        assert_eq!(WorldConfig::parse(&after).unwrap(), c);
        c.own = Overrides::default();
        assert!(!c.edit(&after).unwrap().contains("[gamerules]"));
    }

    #[test]
    fn mistakes_are_named() {
        let fails = |text: &str, part: &str| {
            let e = WorldConfig::parse(text).unwrap_err();
            assert!(e.contains(part), "{e}");
        };
        fails("type = \"round\"", "normal, flat, empty");
        fails("type = \"flat\"\ncolor = 1", "color");
        fails("type = \"flat\"\n[settings]\nmotd = \"x\"", "There is no setting motd");
        fails("type = \"flat\"\n[settings]\npvp = 3", "pvp is true or false");
        fails("type = \"flat\"\n[settings]\nview_distance = 99", "from 2 to 32");
        fails("type = \"flat\"\n[gamerules]\nfly = true", "no game rule fly");
        fails("type = \"flat\"\n[gamerules]\npvp = 1", "no game rule pvp");
        fails("type = \"flat\"\n[gamerules]\nkeepInventory = 1", "keepInventory is true or false");
        fails("type = \"flat\"\nspawn = { x = nan, y = 0, z = 0 }", "outside");
    }
}

//! Loot tables: vanilla's `net.minecraft.world.level.storage.loot`, evaluated with the same random
//! draws in the same order.
//!
//! Tables are compiled once per process on first use. What a table draws from is a named random
//! sequence of the world ([`Sequences`]), so drops follow the same course as on a vanilla server
//! with the same seed; containers draw from their own seed.

use crate::overlay::TenantWorld;
use crate::vdata;
use crate::worldgen::md5::md5_bytes;
use crate::worldgen::random::{mix_stafford_13, LegacyRandom, RandomSource, Xoroshiro};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::types::BlockPos;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::sync::OnceLock;

/// `RandomSequences` of a world.
#[derive(Debug, Default)]
pub struct Sequences {
    seed: i64,
    map: Mutex<FxHashMap<String, Xoroshiro>>,
    /// `setSeedDefaults(salt, includeWorldSeed, includeSequenceId)`
    defaults: Mutex<Option<(i32, bool, bool)>>,
}

impl Sequences {
    pub fn new(seed: i64, saved: &[(String, u64, u64)]) -> Self {
        let map = saved.iter().map(|(k, lo, hi)| (k.clone(), Xoroshiro::from_parts(*lo, *hi))).collect();
        Sequences { seed, map: Mutex::new(map), defaults: Mutex::default() }
    }

    pub fn save(&self) -> Vec<(String, u64, u64)> {
        let mut v: Vec<_> = self.map.lock().iter().map(|(k, r)| (k.clone(), r.parts().0, r.parts().1)).collect();
        v.sort();
        v
    }

    /// Draw from the sequence `name`.
    pub fn with<R>(&self, name: &str, f: impl FnOnce(&mut Xoroshiro) -> R) -> R {
        // Taken out while in use: tables may draw from other sequences.
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let mut r = self.map.lock().remove(name).unwrap_or_else(|| self.start(name, None));
        let out = f(&mut r);
        self.map.lock().insert(name.to_string(), r);
        out
    }

    fn start(&self, name: &str, with: Option<(i32, bool, bool)>) -> Xoroshiro {
        let (salt, world, id) = with.or(*self.defaults.lock()).unwrap_or((0, true, true));
        start(if world { self.seed } else { 0 } ^ salt as i64, id.then_some(name))
    }

    /// `/random reset <sequence> [seed ...]`
    pub fn reset(&self, name: &str, with: Option<(i32, bool, bool)>) {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let r = self.start(name, with);
        self.map.lock().insert(name.to_string(), r);
    }

    /// `/random reset * <seed> ...`
    pub fn set_defaults(&self, salt: i32, world_seed: bool, id: bool) {
        *self.defaults.lock() = Some((salt, world_seed, id));
    }

    pub fn clear(&self) -> usize {
        let mut m = self.map.lock();
        let n = m.len();
        m.clear();
        n
    }
}

/// `RandomSequence.createSequence`
fn start(seed: i64, name: Option<&str>) -> Xoroshiro {
    let lo = seed as u64 ^ 0x6A09_E667_F3BC_C909;
    let hi = lo.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let Some(name) = name else {
        return Xoroshiro::from_parts(mix_stafford_13(lo), mix_stafford_13(hi));
    };
    let full = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
    let h = md5_bytes(full.as_bytes());
    let part = |i: usize| u64::from_be_bytes(h[i..i + 8].try_into().unwrap());
    Xoroshiro::from_parts(mix_stafford_13(lo ^ part(0)), mix_stafford_13(hi ^ part(8)))
}

/// An entity as loot conditions see it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Who<'a> {
    /// Registry name; empty for none.
    pub kind: &'a str,
    pub burning: bool,
    pub baby: bool,
    pub size: i32,
    pub sheared: bool,
    pub color: u8,
    /// `<kind>/variant` component.
    pub variant: &'a str,
    pub captain: bool,
    pub vehicle: &'a str,
    pub open_water: bool,
    pub weapon: ItemStack,
}

/// `LootParams`
#[derive(Default, Clone, Copy)]
pub struct Params<'a> {
    pub world: Option<&'a TenantWorld>,
    pub origin: Option<BlockPos>,
    pub tool: Option<ItemStack>,
    pub block: Option<u16>,
    pub explosion: Option<f32>,
    pub this: Who<'a>,
    pub attacker: Who<'a>,
    pub direct: Who<'a>,
    /// `LAST_DAMAGE_PLAYER`
    pub by_player: bool,
    /// Tags of the damage type (`is_projectile`, ...).
    pub damage_tags: &'a [&'a str],
    pub luck: f32,
    /// What `copy_components` takes from the block entity.
    pub block_entity: Option<&'a dyn Fn(&mut ItemStack, &[&str])>,
    /// `dynamic` entries (sherds of a pot).
    pub dynamic: &'a [ItemStack],
    /// Who does what takes more than the item.
    pub game: Option<&'a dyn Game>,
}

/// The parts of loot functions that need to know components, entities or data of the game.
pub trait Game {
    /// Does one of the functions in [`Func::Game`].
    fn change(&self, s: &mut ItemStack, f: &'static Value, r: &mut dyn RandomSource);
    /// The `item_filter` of `filtered`
    fn fits(&self, s: &ItemStack, f: &'static Value) -> bool;
    /// A condition that is not one of ours
    fn holds(&self, v: &'static Value) -> bool;
    /// `ContainerComponentManipulator.getContents`, each with its slot; none without the component
    fn contents(&self, s: &ItemStack, component: &str) -> Option<Vec<(u8, ItemStack)>>;
    /// `ContainerComponentManipulator.setContents`
    fn set_contents(&self, s: &mut ItemStack, component: &str, l: Vec<(u8, ItemStack)>);
}

#[derive(Debug)]
enum Num {
    Const(f32),
    Uniform(Box<Num>, Box<Num>),
    Binomial(Box<Num>, Box<Num>),
}

#[derive(Debug)]
enum Items {
    Tag(u16),
    List(Vec<i32>),
}

#[derive(Debug, Default)]
struct EntityPred {
    kinds: Option<Vec<&'static str>>,
    burning: Option<bool>,
    baby: Option<bool>,
    weapon: Option<Vec<u8>>,
    size: Option<(i32, i32)>,
    sheared: Option<bool>,
    color: Option<u8>,
    variant: Option<&'static str>,
    captain: bool,
    vehicle: Option<&'static str>,
    open_water: bool,
}

#[derive(Debug, Clone, Copy)]
enum Target {
    This,
    Attacker,
    Direct,
}

#[derive(Debug)]
enum Cond {
    Survives,
    Block { name: &'static str, props: Vec<(&'static str, &'static str)> },
    Tool { items: Option<Items>, enchants: Vec<(Vec<u8>, i32)> },
    Entity(Target, EntityPred),
    Any(Vec<Cond>),
    All(Vec<Cond>),
    Table(u8, Vec<f32>),
    ByPlayer,
    Chance(Num),
    Not(Box<Cond>),
    ChanceEnchanted { plain: f32, base: f32, per: f32, ench: u8 },
    Damage { source: Option<EntityPred>, direct: Option<EntityPred>, tags: Vec<(&'static str, bool)> },
    Game(&'static Value),
    Location { dy: i32, block: Option<(&'static str, Vec<(&'static str, &'static str)>)>, biomes: Vec<&'static str> },
}

#[derive(Debug)]
enum Func {
    Count(Num, bool),
    Decay,
    Looting(u8, Num, i32),
    EnchantRandomly(Vec<u8>, bool),
    EnchantLevels(Num, Vec<u8>),
    Copy(Vec<&'static str>),
    Potion(u8),
    Ores(u8),
    BonusUniform(u8, i32),
    BonusBinomial(u8, i32, f32),
    Damage(Num, bool),
    Smelt,
    Enchants(Vec<(u8, Num)>, bool),
    Limit(Option<i32>, Option<i32>),
    Components(Vec<(String, String)>),
    /// Left to [`Game::change`]
    Game(&'static Value),
    Filtered(&'static Value, Vec<Apply>),
    ModifyContents(&'static str, Vec<Apply>),
    SetContents(&'static str, Vec<Entry>),
    Stew(Vec<(u8, Num, bool)>),
    Ominous(Num),
    Instrument(Vec<&'static str>),
    CopyState(Vec<&'static str>),
    /// What an explorer map leads to, as SNBT.
    Map(String),
    Item(i32),
    Several(Vec<Apply>),
}

#[derive(Debug)]
struct Apply {
    f: Func,
    when: Vec<Cond>,
}

#[derive(Debug)]
enum Kind {
    Item(i32),
    Empty,
    Tag(&'static str, bool),
    Table(&'static str),
    Inline(Box<Table>),
    Dynamic,
    Alternatives(Vec<Entry>),
    Group(Vec<Entry>),
    Sequence(Vec<Entry>),
}

#[derive(Debug)]
struct Entry {
    kind: Kind,
    weight: i32,
    quality: i32,
    when: Vec<Cond>,
    apply: Vec<Apply>,
}

#[derive(Debug)]
struct Pool {
    rolls: Num,
    bonus: Num,
    entries: Vec<Entry>,
    when: Vec<Cond>,
    apply: Vec<Apply>,
}

#[derive(Debug)]
pub struct Table {
    sequence: Option<&'static str>,
    pools: Vec<Pool>,
    apply: Vec<Apply>,
}

// ---- compiling ----

fn s(v: &'static Value) -> &'static str {
    v.as_str().unwrap_or("")
}

fn arr(v: &'static Value) -> impl Iterator<Item = &'static Value> {
    v.as_array().into_iter().flatten()
}

fn item_id(n: &str) -> i32 {
    atomic_data::item_id_by_name(n).map_or(0, |i| i as i32)
}

pub fn enchant_id(n: &str) -> u8 {
    atomic_data::ENCHANTMENTS.iter().find(|e| e.name == n).map_or(255, |e| e.id)
}

/// Enchantments of a `HolderSet`; none given means all of them.
fn enchants(v: &'static Value) -> Vec<u8> {
    match v {
        Value::Null => atomic_data::ENCHANTMENTS.iter().map(|e| e.id).collect(),
        Value::String(n) => match n.strip_prefix('#') {
            Some(t) => vdata::tag("enchantment", t).into_iter().map(enchant_id).collect(),
            None => vec![enchant_id(n)],
        },
        _ => arr(v).map(|n| enchant_id(s(n))).collect(),
    }
}

/// A `NumberProvider` as a float, drawn now.
pub fn number(v: &'static Value, r: &mut dyn RandomSource) -> f32 {
    num(v, 0.0).float(r)
}

/// A `NumberProvider` as an int, drawn now.
pub fn whole_number(v: &'static Value, r: &mut dyn RandomSource) -> i32 {
    num(v, 0.0).int(r)
}

fn num(v: &'static Value, default: f32) -> Num {
    match v {
        Value::Null => Num::Const(default),
        Value::Number(n) => Num::Const(n.as_f64().unwrap_or(0.0) as f32),
        _ => match s(&v["type"]) {
            "binomial" => Num::Binomial(Box::new(num(&v["n"], 0.0)), Box::new(num(&v["p"], 0.0))),
            "constant" => num(&v["value"], default),
            _ => Num::Uniform(Box::new(num(&v["min"], 0.0)), Box::new(num(&v["max"], 0.0))),
        },
    }
}

fn props(v: &'static Value) -> Vec<(&'static str, &'static str)> {
    v.as_object().into_iter().flatten().map(|(k, v)| (k.as_str(), s(v))).collect()
}

fn entity_pred(v: &'static Value) -> EntityPred {
    let mut p = EntityPred::default();
    if let Some(t) = v["type"].as_str() {
        p.kinds = Some(match t.strip_prefix('#') {
            Some(tag) => {
                let id = atomic_data::entity_tag_id_by_name(tag);
                let all = atomic_data::ENTITY_TYPES.iter();
                all.filter(|e| id.is_some_and(|t| atomic_data::entity_has_tag(t, e.id))).map(|e| e.name).collect()
            }
            None => vec![t],
        });
    }
    p.burning = v["flags"]["is_on_fire"].as_bool();
    p.baby = v["flags"]["is_baby"].as_bool();
    p.vehicle = v["vehicle"]["type"].as_str();
    if let Some(l) = v["equipment"]["mainhand"]["predicates"]["enchantments"].as_array() {
        p.weapon = Some(l.iter().flat_map(|e| enchants(&e["enchantments"])).collect());
    }
    for (k, c) in v["components"].as_object().into_iter().flatten() {
        if k == "sheep/color" {
            p.color = COLORS.iter().position(|n| *n == s(c)).map(|i| i as u8);
        } else {
            p.variant = c.as_str();
        }
    }
    let t = &v["type_specific"];
    if p.kinds.is_none() {
        p.kinds = match s(&t["type"]) {
            "sheep" => Some(vec!["sheep"]),
            "slime" => Some(vec!["slime", "magma_cube"]),
            "fishing_hook" => Some(vec!["fishing_bobber"]),
            "raider" => Some(vec!["evoker", "illusioner", "pillager", "ravager", "vindicator", "witch"]),
            _ => None,
        };
    }
    p.sheared = t["sheared"].as_bool();
    p.captain = t["is_captain"].as_bool().unwrap_or(false);
    p.open_water = t["in_open_water"].as_bool().unwrap_or(false);
    let size = &t["size"];
    if let Some(n) = size.as_i64() {
        p.size = Some((n as i32, n as i32));
    } else if size.is_object() {
        let n = |k: &str, d: i32| size[k].as_i64().map_or(d, |v| v as i32);
        p.size = Some((n("min", i32::MIN), n("max", i32::MAX)));
    }
    p
}

pub const COLORS: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green",
    "red", "black",
];

fn cond(v: &'static Value) -> Cond {
    let terms = || arr(&v["terms"]).map(cond).collect();
    match s(&v["condition"]) {
        "survives_explosion" => Cond::Survives,
        "block_state_property" => Cond::Block { name: s(&v["block"]), props: props(&v["properties"]) },
        "match_tool" => {
            let p = &v["predicate"];
            let items = match &p["items"] {
                Value::Null => None,
                Value::String(n) => Some(match n.strip_prefix('#') {
                    Some(t) => Items::Tag(atomic_data::item_tag_id_by_name(t).unwrap_or(u16::MAX)),
                    None => Items::List(vec![item_id(n)]),
                }),
                l => Some(Items::List(arr(l).map(|n| item_id(s(n))).collect())),
            };
            let enchants = arr(&p["predicates"]["enchantments"])
                .map(|e| (enchants(&e["enchantments"]), e["levels"]["min"].as_i64().unwrap_or(1) as i32))
                .collect();
            Cond::Tool { items, enchants }
        }
        "entity_properties" => {
            let who = match s(&v["entity"]) {
                "attacker" => Target::Attacker,
                "direct_attacker" => Target::Direct,
                _ => Target::This,
            };
            Cond::Entity(who, entity_pred(&v["predicate"]))
        }
        "any_of" => Cond::Any(terms()),
        "all_of" => Cond::All(terms()),
        "table_bonus" => Cond::Table(enchant_id(s(&v["enchantment"])), arr(&v["chances"]).map(|c| c.as_f64().unwrap_or(0.0) as f32).collect()),
        "killed_by_player" => Cond::ByPlayer,
        "random_chance" => Cond::Chance(num(&v["chance"], 0.0)),
        "inverted" => Cond::Not(Box::new(cond(&v["term"]))),
        "random_chance_with_enchanted_bonus" => {
            let e = &v["enchanted_chance"];
            let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
            let (base, per) = if e.is_number() { (f(e), 0.0) } else { (f(&e["base"]), f(&e["per_level_above_first"])) };
            Cond::ChanceEnchanted { plain: f(&v["unenchanted_chance"]), base, per, ench: enchant_id(s(&v["enchantment"])) }
        }
        "damage_source_properties" => {
            let p = &v["predicate"];
            let who = |v: &'static Value| (!v.is_null()).then(|| entity_pred(v));
            Cond::Damage {
                source: who(&p["source_entity"]),
                direct: who(&p["direct_entity"]),
                tags: arr(&p["tags"]).map(|t| (s(&t["id"]), t["expected"].as_bool().unwrap_or(true))).collect(),
            }
        }
        "location_check" => {
            let p = &v["predicate"];
            let block = p["block"]["blocks"].as_str().map(|b| (b, props(&p["block"]["state"])));
            let biomes = match &p["biomes"] {
                Value::String(b) => vec![b.as_str()],
                l => arr(l).map(s).collect(),
            };
            Cond::Location { dy: v["offsetY"].as_i64().unwrap_or(0) as i32, block, biomes }
        }
        _ => Cond::Game(v),
    }
}

fn conds(v: &'static Value) -> Vec<Cond> {
    arr(v).map(cond).collect()
}

fn func(v: &'static Value) -> Apply {
    let add = v["add"].as_bool().unwrap_or(false);
    let ench = || enchant_id(s(&v["enchantment"]));
    let f = match s(&v["function"]) {
        "set_count" => Func::Count(num(&v["count"], 1.0), add),
        "explosion_decay" => Func::Decay,
        "enchanted_count_increase" => Func::Looting(ench(), num(&v["count"], 0.0), v["limit"].as_i64().unwrap_or(0) as i32),
        "enchant_randomly" => Func::EnchantRandomly(enchants(&v["options"]), v["only_compatible"].as_bool().unwrap_or(true)),
        "enchant_with_levels" => Func::EnchantLevels(num(&v["levels"], 0.0), enchants(&v["options"])),
        "copy_components" => Func::Copy(arr(&v["include"]).map(s).collect()),
        "set_potion" => Func::Potion(atomic_data::POTIONS.iter().find(|p| p.name == s(&v["id"])).map_or(0, |p| p.id)),
        "apply_bonus" => {
            let p = &v["parameters"];
            match s(&v["formula"]) {
                "ore_drops" => Func::Ores(ench()),
                "uniform_bonus_count" => Func::BonusUniform(ench(), p["bonusMultiplier"].as_i64().unwrap_or(1) as i32),
                _ => Func::BonusBinomial(ench(), p["extra"].as_i64().unwrap_or(0) as i32, p["probability"].as_f64().unwrap_or(0.0) as f32),
            }
        }
        "set_damage" => Func::Damage(num(&v["damage"], 0.0), add),
        "furnace_smelt" => Func::Smelt,
        "set_enchantments" => {
            let l = v["enchantments"].as_object().into_iter().flatten();
            Func::Enchants(l.map(|(k, n)| (enchant_id(k), num(n, 0.0))).collect(), add)
        }
        "limit_count" => {
            let l = &v["limit"];
            let n = |v: &Value| v.as_f64().map(|v| v as i32);
            if l.is_number() { Func::Limit(n(l), n(l)) } else { Func::Limit(n(&l["min"]), n(&l["max"])) }
        }
        // Written out in a command, with numbers of other kinds than JSON has.
        "set_components" if v["own"].is_number() => Func::Game(v),
        "set_components" => {
            Func::Components(v["components"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.to_string())).collect())
        }
        "set_lore" | "copy_custom_data" | "copy_name" | "fill_player_head" | "set_attributes" | "set_banner_pattern" | "set_book_cover" | "set_custom_data"
        | "set_custom_model_data" | "set_firework_explosion" | "set_fireworks" | "set_loot_table" | "set_writable_book_pages"
        | "set_written_book_pages" | "toggle_tooltips" => Func::Game(v),
        "set_name" if !v["entity"].is_null() => Func::Game(v),
        "set_name" => {
            let key = if s(&v["target"]) == "item_name" { "item_name" } else { "custom_name" };
            Func::Components(vec![(key.into(), v["name"].to_string())])
        }
        "set_stew_effect" => Func::Stew(
            arr(&v["effects"])
                .filter_map(|e| {
                    let d = atomic_data::STATUS_EFFECTS.iter().find(|d| d.name == s(&e["type"]))?;
                    Some((d.id, num(&e["duration"], 0.0), d.instantaneous))
                })
                .collect(),
        ),
        "set_ominous_bottle_amplifier" => Func::Ominous(num(&v["amplifier"], 0.0)),
        "set_instrument" => Func::Instrument(vdata::tag("instrument", s(&v["options"]).trim_start_matches('#'))),
        "copy_state" => Func::CopyState(arr(&v["properties"]).map(s).collect()),
        "exploration_map" => {
            let or = |k: &str, d: &str| v[k].as_str().unwrap_or(d).trim_start_matches("minecraft:").to_string();
            let n = |k: &str, d: i64| v[k].as_i64().unwrap_or(d);
            Func::Map(format!(
                "{{to:\"{}\",mark:\"{}\",zoom:{},radius:{}}}",
                or("destination", "on_treasure_maps"),
                or("decoration", "mansion"),
                n("zoom", 2),
                n("search_radius", 50)
            ))
        }
        "set_item" => Func::Item(item_id(s(&v["item"]))),
        "sequence" => return Apply { f: Func::Several(funcs(&v["functions"])), when: Vec::new() },
        "filtered" => Func::Filtered(v, funcs(&v["modifier"])),
        "modify_contents" => Func::ModifyContents(s(&v["component"]), funcs(&v["modifier"])),
        "set_contents" => Func::SetContents(s(&v["component"]), arr(&v["entries"]).map(entry).collect()),
        "reference" | "discard" => Func::Several(Vec::new()),
        other => {
            debug_assert!(false, "loot function {other}");
            Func::Several(Vec::new())
        }
    };
    Apply { f, when: conds(&v["conditions"]) }
}

/// Some functions, or just one.
fn funcs(v: &'static Value) -> Vec<Apply> {
    if v.is_object() { vec![func(v)] } else { arr(v).map(func).collect() }
}

fn entry(v: &'static Value) -> Entry {
    let kind = match s(&v["type"]) {
        "item" => Kind::Item(item_id(s(&v["name"]))),
        "empty" => Kind::Empty,
        "tag" => Kind::Tag(s(&v["name"]), v["expand"].as_bool().unwrap_or(false)),
        "loot_table" => match &v["value"] {
            Value::String(n) => Kind::Table(n),
            t => Kind::Inline(Box::new(compile(t))),
        },
        "dynamic" => Kind::Dynamic,
        "alternatives" => Kind::Alternatives(arr(&v["children"]).map(entry).collect()),
        "group" => Kind::Group(arr(&v["children"]).map(entry).collect()),
        "sequence" => Kind::Sequence(arr(&v["children"]).map(entry).collect()),
        // Only in what someone wrote in a command.
        _ => Kind::Empty,
    };
    Entry {
        kind,
        weight: v["weight"].as_i64().unwrap_or(1) as i32,
        quality: v["quality"].as_i64().unwrap_or(0) as i32,
        when: conds(&v["conditions"]),
        apply: funcs(&v["functions"]),
    }
}

fn compile(v: &'static Value) -> Table {
    Table {
        sequence: v["random_sequence"].as_str(),
        pools: arr(&v["pools"])
            .map(|p| Pool {
                rolls: num(&p["rolls"], 1.0),
                bonus: num(&p["bonus_rolls"], 0.0),
                entries: arr(&p["entries"]).map(entry).collect(),
                when: conds(&p["conditions"]),
                apply: funcs(&p["functions"]),
            })
            .collect(),
        apply: funcs(&v["functions"]),
    }
}

/// Table by path (`entities/zombie`).
pub fn table(name: &str) -> Option<&'static Table> {
    static T: OnceLock<Mutex<FxHashMap<String, Option<&'static Table>>>> = OnceLock::new();
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let map = T.get_or_init(Default::default);
    if let Some(t) = map.lock().get(name) {
        return *t;
    }
    let t = vdata::get(&format!("loot_table/{name}")).map(|v| &*Box::leak(Box::new(compile(v))));
    map.lock().insert(name.to_string(), t);
    t
}

/// Table of a block (`Block.getLootTable`); wall variants share the one of the standing block.
pub fn block_table(state: u16) -> Option<&'static Table> {
    static T: OnceLock<Vec<OnceLock<Option<&'static Table>>>> = OnceLock::new();
    let def = atomic_data::block_def_for_state(state);
    let t = T.get_or_init(|| (0..atomic_data::BLOCKS.len()).map(|_| OnceLock::new()).collect());
    *t.get(def.id as usize)?.get_or_init(|| {
        let n = def.name;
        table(&format!("blocks/{n}")).or_else(|| n.contains("wall_").then(|| table(&format!("blocks/{}", n.replacen("wall_", "", 1)))).flatten())
    })
}

// ---- rolling ----

struct Ctx<'a, 'p> {
    p: &'a Params<'p>,
    r: &'a mut dyn RandomSource,
    depth: u8,
}

/// `Mth.nextInt`
fn next_int(r: &mut dyn RandomSource, min: i32, max: i32) -> i32 {
    if min >= max { min } else { r.next_int(max - min + 1) + min }
}

/// `Math.round(float)`
fn round(v: f32) -> i32 {
    (v as f64 + 0.5).floor() as i32
}

impl Num {
    fn int(&self, r: &mut dyn RandomSource) -> i32 {
        match self {
            Num::Const(v) => round(*v),
            Num::Uniform(a, b) => {
                let (a, b) = (a.int(r), b.int(r));
                next_int(r, a, b)
            }
            Num::Binomial(n, p) => {
                let (n, p) = (n.int(r), p.float(r));
                (0..n).filter(|_| r.next_f32() < p).count() as i32
            }
        }
    }

    fn float(&self, r: &mut dyn RandomSource) -> f32 {
        match self {
            Num::Const(v) => *v,
            Num::Uniform(a, b) => {
                let (a, b) = (a.float(r), b.float(r));
                if a >= b { a } else { r.next_f32() * (b - a) + a }
            }
            Num::Binomial(..) => self.int(r) as f32,
        }
    }
}

fn state_matches(st: u16, name: &str, props: &[(&str, &str)]) -> bool {
    atomic_data::block_def_for_state(st).name == name && props.iter().all(|(k, v)| atomic_data::block_state::get_property(st, k) == Some(*v))
}

impl EntityPred {
    fn matches(&self, w: &Who) -> bool {
        !w.kind.is_empty()
            && self.kinds.as_ref().is_none_or(|k| k.contains(&w.kind))
            && self.burning.is_none_or(|b| b == w.burning)
            && self.baby.is_none_or(|b| b == w.baby)
            && self.weapon.as_ref().is_none_or(|l| l.iter().any(|e| w.weapon.enchant_level(*e) > 0))
            && self.size.is_none_or(|(a, b)| w.size >= a && w.size <= b)
            && self.sheared.is_none_or(|b| b == w.sheared)
            && self.color.is_none_or(|c| c == w.color)
            && self.variant.is_none_or(|v| v == w.variant)
            && (!self.captain || w.captain)
            && self.vehicle.is_none_or(|v| v == w.vehicle)
            && (!self.open_water || w.open_water)
    }

    fn is_empty(&self) -> bool {
        self.kinds.is_none()
            && self.burning.is_none()
            && self.baby.is_none()
            && self.weapon.is_none()
            && self.size.is_none()
            && self.sheared.is_none()
            && self.color.is_none()
            && self.variant.is_none()
            && !self.captain
            && self.vehicle.is_none()
            && !self.open_water
    }
}

impl Cond {
    fn test(&self, c: &mut Ctx) -> bool {
        match self {
            Cond::Survives => match c.p.explosion {
                Some(r) => c.r.next_f32() < 1.0 / r,
                None => true,
            },
            Cond::Block { name, props } => c.p.block.is_some_and(|st| state_matches(st, name, props)),
            Cond::Tool { items, enchants } => c.p.tool.is_some_and(|t| {
                items.as_ref().is_none_or(|i| match i {
                    Items::Tag(tag) => !t.is_empty() && atomic_data::item_has_tag(*tag, t.item_id as u16),
                    Items::List(l) => l.contains(&t.item_id),
                }) && enchants.iter().all(|(ids, min)| ids.iter().any(|e| t.enchant_level(*e) as i32 >= *min))
            }),
            Cond::Entity(who, p) => {
                let w = match who {
                    Target::This => &c.p.this,
                    Target::Attacker => &c.p.attacker,
                    Target::Direct => &c.p.direct,
                };
                p.is_empty() || p.matches(w)
            }
            Cond::Any(l) => l.iter().any(|x| x.test(c)),
            Cond::All(l) => l.iter().all(|x| x.test(c)),
            Cond::Table(_, l) if l.is_empty() => false,
            Cond::Table(e, l) => {
                let lvl = c.p.tool.map_or(0, |t| t.enchant_level(*e)) as usize;
                c.r.next_f32() < l[lvl.min(l.len() - 1)]
            }
            Cond::ByPlayer => c.p.by_player,
            Cond::Chance(n) => {
                let p = n.float(c.r);
                c.r.next_f32() < p
            }
            Cond::Not(x) => !x.test(c),
            Cond::ChanceEnchanted { plain, base, per, ench } => {
                let lvl = c.p.attacker.weapon.enchant_level(*ench) as i32;
                let p = if lvl > 0 { base + per * (lvl - 1) as f32 } else { *plain };
                c.r.next_f32() < p
            }
            Cond::Damage { source, direct, tags } => {
                tags.iter().all(|(t, want)| c.p.damage_tags.contains(t) == *want)
                    && direct.as_ref().is_none_or(|d| d.matches(&c.p.direct))
                    && source.as_ref().is_none_or(|s| s.matches(&c.p.attacker))
            }
            Cond::Game(v) => c.p.game.is_some_and(|g| g.holds(v)),
            Cond::Location { dy, block, biomes } => {
                let (Some(w), Some(p)) = (c.p.world, c.p.origin) else { return false };
                let q = BlockPos::new(p.x, p.y + dy, p.z);
                block.as_ref().is_none_or(|(n, props)| state_matches(w.get_block(q), n, props))
                    && (biomes.is_empty() || biomes.contains(&crate::worldgen::biome::biome_name(w.biome(q))))
            }
        }
    }
}

fn all(when: &[Cond], c: &mut Ctx) -> bool {
    when.iter().all(|x| x.test(c))
}

/// An item with an unbounded count.
#[derive(Clone, Copy)]
struct Drop {
    item: ItemStack,
    n: i32,
}

impl Func {
    fn run(&'static self, d: &mut Drop, c: &mut Ctx) {
        // getCount() of an empty stack is 0 even when a table set a negative count.
        d.n = d.n.max(0);
        let tool = |e: u8| c.p.tool.map(|t| t.enchant_level(e) as i32);
        match self {
            Func::Count(n, add) => d.n = n.int(c.r) + if *add { d.n } else { 0 },
            Func::Decay => {
                if let Some(r) = c.p.explosion {
                    d.n = (0..d.n).filter(|_| c.r.next_f32() <= 1.0 / r).count() as i32;
                }
            }
            Func::Looting(e, n, limit) => {
                let lvl = c.p.attacker.weapon.enchant_level(*e) as i32;
                if !c.p.attacker.kind.is_empty() && lvl > 0 {
                    d.n += round(lvl as f32 * n.float(c.r));
                    if *limit > 0 {
                        d.n = d.n.min(*limit);
                    }
                }
            }
            Func::EnchantRandomly(l, compatible) => {
                let book = item_name(d.item.item_id) == "book";
                let l: Vec<u8> = l.iter().copied().filter(|e| book || !compatible || supports(*e, d.item.item_id)).collect();
                if l.is_empty() {
                    return;
                }
                let e = l[c.r.next_int(l.len() as i32) as usize];
                let max = atomic_data::ENCHANTMENTS.iter().find(|d| d.id == e).map_or(1, |d| d.max_level);
                let lvl = next_int(c.r, 1, max as i32);
                enchant(&mut d.item, e, lvl as u8);
            }
            Func::EnchantLevels(n, l) => {
                let lvl = n.int(c.r);
                d.item = enchant_item(c.r, d.item, lvl, l);
            }
            Func::Copy(names) => {
                if let Some(f) = c.p.block_entity {
                    f(&mut d.item, names);
                }
            }
            Func::Potion(p) => d.item.set_potion(Some(*p)),
            Func::Ores(e) => {
                if let Some(lvl) = tool(*e).filter(|l| *l > 0) {
                    d.n *= (c.r.next_int(lvl + 2) - 1).max(0) + 1;
                }
            }
            Func::BonusUniform(e, m) => {
                if let Some(lvl) = tool(*e) {
                    d.n += c.r.next_int(m * lvl + 1);
                }
            }
            Func::BonusBinomial(e, extra, p) => {
                if let Some(lvl) = tool(*e) {
                    d.n += (0..lvl + extra).filter(|_| c.r.next_f32() < *p).count() as i32;
                }
            }
            Func::Damage(n, add) => {
                let max = d.item.max_damage();
                if max > 0 {
                    let f = if *add { 1.0 - d.item.damage as f32 / max as f32 } else { 0.0 };
                    let f1 = 1.0 - (n.float(c.r) + f).clamp(0.0, 1.0);
                    d.item.damage = ((f1 * max as f32).floor() as i32).clamp(0, max as i32) as u16;
                }
            }
            Func::Smelt => {
                if let Some(id) = atomic_data::smelt_result(d.item.item_id as u16) {
                    d.item = ItemStack::new(id as i32, 1);
                }
            }
            Func::Enchants(l, add) => {
                if item_name(d.item.item_id) == "book" {
                    d.item = ItemStack::new(item_id("enchanted_book"), 1);
                }
                for (e, n) in l {
                    let old = if *add { d.item.enchant_level(*e) as i32 } else { 0 };
                    let lvl = (old + n.int(c.r)).clamp(0, 255);
                    enchant(&mut d.item, *e, lvl as u8);
                }
            }
            Func::Limit(min, max) => d.n = d.n.max(min.unwrap_or(i32::MIN)).min(max.unwrap_or(i32::MAX)),
            Func::Components(l) => {
                for (k, v) in l {
                    d.item.set_component(k, v);
                }
            }
            Func::Game(v) => {
                if let Some(g) = c.p.game {
                    g.change(&mut d.item, v, c.r);
                }
            }
            Func::Filtered(v, l) => {
                let s = ItemStack { count: d.n.clamp(0, 255) as u8, ..d.item };
                if c.p.game.is_some_and(|g| g.fits(&s, v)) {
                    apply(l, d, c);
                }
            }
            Func::ModifyContents(what, l) => {
                let Some((g, mut inside)) = c.p.game.filter(|_| d.n > 0).and_then(|g| Some((g, g.contents(&d.item, what)?))) else { return };
                for (_, s) in inside.iter_mut().filter(|(_, s)| !s.is_empty()) {
                    *s = applied(l, *s, c);
                }
                g.set_contents(&mut d.item, what, inside);
            }
            Func::SetContents(what, l) => {
                let Some(g) = c.p.game.filter(|_| d.n > 0 && c.depth <= 8) else { return };
                let mut inside = Vec::new();
                c.depth += 1;
                for e in l {
                    let mut drawn = Vec::new();
                    expand(e, c, &mut drawn);
                    for (e, one) in drawn {
                        e.create(one, c, &mut |mut d, c| {
                            apply(&e.apply, &mut d, c);
                            stacks(d, &mut |s| {
                                // `ItemContainerContents.MAX_SIZE`
                                if inside.len() < 256 {
                                    inside.push(s);
                                }
                            });
                        });
                    }
                }
                c.depth -= 1;
                g.set_contents(&mut d.item, what, inside.into_iter().enumerate().map(|(i, s)| (i as u8, s)).collect());
            }
            Func::Stew(l) if l.is_empty() => {}
            Func::Stew(l) => {
                let (e, n, instant) = &l[c.r.next_int(l.len() as i32) as usize];
                let t = n.int(c.r) * if *instant { 1 } else { 20 };
                d.item.modify_extra(|x| x.stew_effects.push((*e, t)));
            }
            Func::Ominous(n) => {
                let a = n.int(c.r).clamp(0, 4);
                if a > 0 {
                    d.item.set_component("ominous_bottle_amplifier", &a.to_string());
                }
            }
            Func::Instrument(l) if l.is_empty() => {}
            Func::Instrument(l) => {
                let i = l[c.r.next_int(l.len() as i32) as usize];
                d.item.set_component("instrument", i);
            }
            Func::CopyState(l) => {
                if let Some(st) = c.p.block {
                    let v: Vec<String> = l
                        .iter()
                        .filter_map(|p| Some(format!("\"{p}\":\"{}\"", atomic_data::block_state::get_property(st, p)?)))
                        .collect();
                    d.item.set_component("block_state", &format!("{{{}}}", v.join(",")));
                }
            }
            // Whoever rolls the table finds the place (`TenantRuntime::resolve_explorer`).
            Func::Map(how) => {
                if atomic_data::item_def(d.item.item_id.max(0) as u16).name == "map" {
                    d.item.set_component("atomic_explore", how);
                }
            }
            Func::Item(i) => d.item.item_id = *i,
            Func::Several(l) => apply(l, d, c),
        }
    }
}

fn apply(l: &'static [Apply], d: &mut Drop, c: &mut Ctx) {
    for a in l {
        if all(&a.when, c) {
            a.f.run(d, c);
        }
    }
}

/// Functions of an item modifier written out in a command. What was written stays in memory, so
/// only so many different ones are taken.
pub fn modify(v: &Value, item: ItemStack, p: &Params, r: &mut dyn RandomSource) -> ItemStack {
    type Known = std::sync::Mutex<std::collections::HashMap<String, &'static [Apply]>>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    let l = {
        let mut known = KNOWN.get_or_init(Default::default).lock().unwrap();
        let key = v.to_string();
        match known.get(&key) {
            Some(l) => *l,
            None if known.len() >= 4096 => return item,
            None => {
                let v: &'static Value = Box::leak(Box::new(v.clone()));
                let l: &'static [Apply] = Box::leak(funcs(v).into_boxed_slice());
                known.insert(key, l);
                l
            }
        }
    };
    applied(l, item, &mut Ctx { p, r, depth: 0 })
}

/// The functions done to a stack, which stays a stack.
fn applied(l: &'static [Apply], item: ItemStack, c: &mut Ctx) -> ItemStack {
    let mut d = Drop { item, n: item.count as i32 };
    apply(l, &mut d, c);
    d.item.count = d.n.clamp(0, d.item.max_stack_size().max(1) as i32) as u8;
    if d.n <= 0 { ItemStack::EMPTY } else { d.item }
}

/// An entry that can be drawn: its functions, and one item of an expanded tag.
type Choice<'t> = (&'t Entry, Option<i32>);

fn expand<'t>(e: &'t Entry, c: &mut Ctx, out: &mut Vec<Choice<'t>>) -> bool {
    if !all(&e.when, c) {
        return false;
    }
    match &e.kind {
        Kind::Alternatives(l) => return l.iter().any(|x| expand(x, c, out)),
        Kind::Sequence(l) => return l.iter().all(|x| expand(x, c, out)),
        Kind::Group(l) => l.iter().for_each(|x| {
            expand(x, c, out);
        }),
        Kind::Tag(t, true) => out.extend(tag_items(t).into_iter().map(|i| (e, Some(i)))),
        _ => out.push((e, None)),
    }
    true
}

/// `LootTable.createStackSplitter`
fn stacks(mut d: Drop, out: &mut dyn FnMut(ItemStack)) {
    let max = d.item.max_stack_size().max(1) as i32;
    while d.n > 0 {
        d.item.count = d.n.min(max) as u8;
        out(d.item);
        d.n -= max;
    }
}

impl Entry {
    /// `LootPoolEntry.createItemStack`, before the functions of the entry
    fn create(&'static self, one: Option<i32>, c: &mut Ctx, give: &mut dyn FnMut(Drop, &mut Ctx)) {
        let item = |id: i32| Drop { item: ItemStack::new(id, 1), n: 1 };
        match (&self.kind, one) {
            (_, Some(i)) => give(item(i), c),
            (Kind::Item(i), _) => give(item(*i), c),
            (Kind::Tag(t, _), _) => tag_items(t).into_iter().for_each(|i| give(item(i), c)),
            (Kind::Table(n), _) => {
                if let Some(t) = table(n) {
                    t.roll(c, give);
                }
            }
            (Kind::Inline(t), _) => t.roll(c, give),
            (Kind::Dynamic, _) => c.p.dynamic.iter().for_each(|i| give(Drop { item: *i, n: i.count as i32 }, c)),
            (Kind::Empty | Kind::Alternatives(_) | Kind::Group(_) | Kind::Sequence(_), _) => {}
        }
    }
}

/// Items of a tag in the order of its file.
fn tag_items(t: &str) -> Vec<i32> {
    vdata::tag("item", t).into_iter().map(item_id).collect()
}

impl Table {
    fn roll(&'static self, c: &mut Ctx, out: &mut dyn FnMut(Drop, &mut Ctx)) {
        if c.depth > 8 {
            return;
        }
        c.depth += 1;
        for p in &self.pools {
            if !all(&p.when, c) {
                continue;
            }
            let n = p.rolls.int(c.r) + (p.bonus.float(c.r) * c.p.luck).floor() as i32;
            for _ in 0..n {
                let mut l: Vec<Choice> = Vec::new();
                for e in &p.entries {
                    expand(e, c, &mut l);
                }
                let weight = |e: &Entry| ((e.weight as f32 + e.quality as f32 * c.p.luck).floor() as i32).max(0);
                l.retain(|e| weight(e.0) > 0);
                let total: i32 = l.iter().map(|e| weight(e.0)).sum();
                let Some(mut pick) = l.first().copied() else { continue };
                if l.len() > 1 {
                    let mut n = c.r.next_int(total);
                    for e in &l {
                        n -= weight(e.0);
                        if n < 0 {
                            pick = *e;
                            break;
                        }
                    }
                }
                let (e, one) = pick;
                let mut give = |mut d: Drop, c: &mut Ctx| {
                    apply(&e.apply, &mut d, c);
                    apply(&p.apply, &mut d, c);
                    apply(&self.apply, &mut d, c);
                    out(d, c);
                };
                e.create(one, c, &mut give);
            }
        }
        c.depth -= 1;
    }

    /// `getRandomItems` with a given random source.
    pub fn items_with(&'static self, p: &Params, r: &mut dyn RandomSource) -> Vec<ItemStack> {
        let mut out = Vec::new();
        self.roll(&mut Ctx { p, r, depth: 0 }, &mut |d, _| stacks(d, &mut |s| out.push(s)));
        out
    }

    /// `getRandomItems`: drawn from the table's sequence, or from `seed` unless that is 0.
    pub fn items(&'static self, p: &Params, seq: &Sequences, seed: i64) -> Vec<ItemStack> {
        if seed != 0 {
            return self.items_with(p, &mut LegacyRandom::new(seed));
        }
        match self.sequence {
            Some(n) => seq.with(n, |r| self.items_with(p, r)),
            None => seq.with("", |r| self.items_with(p, r)),
        }
    }

    /// `LootTable.fill`: scatter the items over the empty slots of a container.
    pub fn fill(&'static self, p: &Params, seq: &Sequences, seed: i64, slots: &mut [ItemStack]) {
        let mut go = |r: &mut dyn RandomSource| {
            let mut items = self.items_with(p, r);
            let mut free: Vec<usize> = (0..slots.len()).filter(|i| slots[*i].is_empty()).collect();
            shuffle(&mut free, r);
            split(&mut items, free.len() as i32, r);
            for i in items {
                let Some(k) = free.pop() else { return };
                slots[k] = i;
            }
        };
        match self.sequence {
            _ if seed != 0 => go(&mut LegacyRandom::new(seed)),
            Some(n) => seq.with(n, |r| go(r)),
            None => seq.with("", |r| go(r)),
        }
    }
}

/// `Util.shuffle`
pub fn shuffle<T>(l: &mut [T], r: &mut dyn RandomSource) {
    for i in (2..=l.len()).rev() {
        l.swap(i - 1, r.next_int(i as i32) as usize);
    }
}

/// `shuffleAndSplitItems`
fn split(stacks: &mut Vec<ItemStack>, free: i32, r: &mut dyn RandomSource) {
    stacks.retain(|s| !s.is_empty());
    let mut list: Vec<ItemStack> = stacks.iter().copied().filter(|s| s.count > 1).collect();
    stacks.retain(|s| s.count <= 1);
    while free - stacks.len() as i32 - list.len() as i32 > 0 && !list.is_empty() {
        let mut a = list.remove(next_int(r, 0, list.len() as i32 - 1) as usize);
        let n = next_int(r, 1, a.count as i32 / 2) as u8;
        let mut b = a;
        b.count = n;
        a.count -= n;
        for s in [a, b] {
            if s.count > 1 && r.next_bool() {
                list.push(s);
            } else {
                stacks.push(s);
            }
        }
    }
    stacks.append(&mut list);
    shuffle(stacks, r);
}

// ---- enchanting ----

struct Ench {
    id: u8,
    weight: i32,
    max: i32,
    min_cost: (i32, i32),
    max_cost: (i32, i32),
    supported: Vec<u16>,
    primary: Option<Vec<u16>>,
    exclusive: Vec<u8>,
}

fn item_set(v: &'static Value) -> Vec<u16> {
    match v {
        Value::String(n) => match n.strip_prefix('#') {
            Some(t) => tag_items(t).into_iter().map(|i| i as u16).collect(),
            None => vec![item_id(n) as u16],
        },
        _ => arr(v).map(|n| item_id(s(n)) as u16).collect(),
    }
}

fn ench(id: u8) -> Option<&'static Ench> {
    static T: OnceLock<Vec<Ench>> = OnceLock::new();
    let t = T.get_or_init(|| {
        let cost = |v: &Value| (v["base"].as_i64().unwrap_or(0) as i32, v["per_level_above_first"].as_i64().unwrap_or(0) as i32);
        atomic_data::ENCHANTMENTS
            .iter()
            .map(|e| {
                let v = vdata::require(&format!("enchantment/{}", e.name));
                Ench {
                    id: e.id,
                    weight: v["weight"].as_i64().unwrap_or(1) as i32,
                    max: v["max_level"].as_i64().unwrap_or(1) as i32,
                    min_cost: cost(&v["min_cost"]),
                    max_cost: cost(&v["max_cost"]),
                    supported: item_set(&v["supported_items"]),
                    primary: (!v["primary_items"].is_null()).then(|| item_set(&v["primary_items"])),
                    exclusive: if v["exclusive_set"].is_null() { vec![] } else { enchants(&v["exclusive_set"]) },
                }
            })
            .collect()
    });
    t.iter().find(|e| e.id == id)
}

/// `Enchantment.canEnchant`
pub fn supports(e: u8, item: i32) -> bool {
    ench(e).is_some_and(|x| x.supported.contains(&(item as u16)))
}

/// `Enchantment.areCompatible`
pub fn compatible(a: u8, b: u8) -> bool {
    a != b && !ench(a).is_some_and(|x| x.exclusive.contains(&b)) && !ench(b).is_some_and(|x| x.exclusive.contains(&a))
}

fn enchant(i: &mut ItemStack, e: u8, lvl: u8) {
    if item_name(i.item_id) == "book" {
        *i = ItemStack::new(item_id("enchanted_book"), 1);
    }
    if item_name(i.item_id) == "enchanted_book" {
        i.set_stored_enchant(e, lvl);
    } else {
        i.set_enchant(e, lvl);
    }
}

/// `EnchantmentHelper.selectEnchantment`
pub fn select_enchantments(r: &mut dyn RandomSource, item: &ItemStack, level: i32, from: &[u8]) -> Vec<(u8, u8)> {
    let mut out: Vec<(u8, u8)> = Vec::new();
    let value = atomic_data::item_def(item.item_id.max(0) as u16).enchantability as i32;
    if value == 0 {
        return out;
    }
    let mut level = level + 1 + r.next_int(value / 4 + 1) + r.next_int(value / 4 + 1);
    let f = (r.next_f32() + r.next_f32() - 1.0) * 0.15;
    level = round(level as f32 + level as f32 * f).max(1);
    let book = item_name(item.item_id) == "book";
    let id = item.item_id as u16;
    let mut can: Vec<(u8, u8, i32)> = from
        .iter()
        .filter_map(|e| ench(*e))
        .filter(|e| book || e.supported.contains(&id) && e.primary.as_ref().is_none_or(|p| p.contains(&id)))
        .filter_map(|e| {
            let cost = |c: (i32, i32), l: i32| c.0 + c.1 * (l - 1);
            (1..=e.max).rev().find(|l| level >= cost(e.min_cost, *l) && level <= cost(e.max_cost, *l)).map(|l| (e.id, l as u8, e.weight))
        })
        .collect();
    let mut pick = |r: &mut dyn RandomSource, can: &[(u8, u8, i32)]| {
        let mut n = r.next_int(can.iter().map(|c| c.2).sum());
        for c in can {
            n -= c.2;
            if n < 0 {
                out.push((c.0, c.1));
                break;
            }
        }
        out.last().map(|l| l.0)
    };
    if can.is_empty() {
        return out;
    }
    let mut last = pick(r, &can);
    while r.next_int(50) <= level {
        if let Some(l) = last {
            can.retain(|c| compatible(l, c.0));
        }
        if can.is_empty() {
            break;
        }
        last = pick(r, &can);
        level /= 2;
    }
    out
}

/// `EnchantmentHelper.enchantItem`
pub fn enchant_item(r: &mut dyn RandomSource, mut item: ItemStack, level: i32, from: &[u8]) -> ItemStack {
    for (e, l) in select_enchantments(r, &item, level, from) {
        enchant(&mut item, e, l);
    }
    if item_name(item.item_id) == "book" {
        item = ItemStack::new(item_id("enchanted_book"), 1);
    }
    item
}

/// Enchantments of a tag, in vanilla's order.
pub fn enchantment_tag(t: &str) -> Vec<u8> {
    vdata::tag("enchantment", t).into_iter().map(enchant_id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_compiles_and_rolls() {
        fn no_game(c: &[Cond]) {
            assert!(!c.iter().any(|c| matches!(c, Cond::Game(_))), "{c:?}");
        }
        let seq = Sequences::new(42, &[]);
        let mut n = 0;
        for name in vdata::list("loot_table/") {
            let t = table(name).unwrap();
            for p in &t.pools {
                no_game(&p.when);
                p.entries.iter().for_each(|e| no_game(&e.when));
            }
            for _ in 0..3 {
                t.items(&Params { luck: 1.0, by_player: true, ..Default::default() }, &seq, 0);
            }
            n += 1;
        }
        assert!(n > 1200, "{n}");
        assert!(seq.save().len() > 1000);
    }

    #[test]
    fn every_block_with_drops_has_its_table() {
        let missing: Vec<&str> = atomic_data::BLOCKS.iter().filter(|b| b.loot_len > 0 && block_table(b.default_state).is_none()).map(|b| b.name).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}

//! What an item can do as its data components have it: those it has by itself, shared by all
//! worlds, and those a stack has instead (`ItemStack.get(DataComponents...)`).

use super::nbt::{parse_snbt, Compound, Tag};
use crate::combat::ActiveEffect;
use atomic_data::DATA_COMPONENTS;
use atomic_protocol::items::ItemStack;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

/// Components every item has, whose usual values are not listed.
const EVERYWHERE: &[&str] =
    &["max_stack_size", "repair_cost", "rarity", "lore", "enchantments", "attribute_modifiers", "tooltip_display", "break_sound", "item_name", "item_model"];

fn tag_of(v: &Value) -> Tag {
    match v {
        Value::Null => Tag::Compound(Compound::new()),
        Value::Bool(b) => Tag::Byte(*b as i8),
        Value::Number(n) => n.as_i64().map_or_else(|| Tag::Float(n.as_f64().unwrap_or(0.0) as f32), |i| Tag::Int(i as i32)),
        Value::String(s) => Tag::String(s.clone()),
        Value::Array(l) => Tag::List(l.iter().map(tag_of).collect()),
        Value::Object(o) => {
            let mut c = Compound::new();
            for (k, v) in o {
                c.put(k.clone(), tag_of(v));
            }
            Tag::Compound(c)
        }
    }
}

type Own = FxHashMap<&'static str, Arc<Tag>>;

/// What items have by themselves, by item id.
fn own() -> &'static [Own] {
    static T: OnceLock<Vec<Own>> = OnceLock::new();
    T.get_or_init(|| {
        let mut out: Vec<Own> = Vec::new();
        for (name, l) in atomic_world::vdata::require("item_components").as_object().into_iter().flatten() {
            let Some(id) = atomic_data::item_id_by_name(name) else { continue };
            if out.len() <= id as usize {
                out.resize_with(id as usize + 1, Own::default);
            }
            let known = |k: &str| DATA_COMPONENTS.iter().find(|c| **c == k).copied();
            out[id as usize] = l.as_object().into_iter().flatten().filter_map(|(k, v)| Some((known(k)?, Arc::new(tag_of(v))))).collect();
        }
        out
    })
}

/// The value an item has by itself.
pub fn default_of(item_id: i32, name: &str) -> Option<Arc<Tag>> {
    own().get(item_id.max(0) as usize)?.get(name).cloned()
}

/// Whether an item has the component by itself, whatever it says.
pub fn has_default(item_id: i32, name: &str) -> bool {
    EVERYWHERE.contains(&name) || own().get(item_id.max(0) as usize).is_some_and(|o| o.contains_key(name))
}

/// Whether two values say the same, whatever numbers and names they are written with.
pub(super) fn same(a: &Tag, b: &Tag) -> bool {
    match (a, b) {
        (Tag::Compound(a), Tag::Compound(b)) => a.0.len() == b.0.len() && a.0.iter().all(|(k, v)| b.get(k).is_some_and(|o| same(v, o))),
        (Tag::List(a), Tag::List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Tag::String(a), Tag::String(b)) => a.trim_start_matches("minecraft:") == b.trim_start_matches("minecraft:"),
        (a, b) => matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if a as f32 == b as f32),
    }
}

/// Whether this is what the item has anyway.
pub fn is_default(item_id: i32, name: &str, v: &Tag) -> bool {
    default_of(item_id, name).is_some_and(|d| same(&d, v)) || name == "max_stack_size" && default_of(item_id, name).is_none() && v.as_f64() == Some(64.0)
}

/// What a stack says itself: nothing, that it has none, or a value.
fn changed(s: &ItemStack, name: &str) -> Option<Option<Arc<Tag>>> {
    let x = s.extra()?;
    for (k, v) in &x.components {
        if k == name {
            let t = parse_snbt(v).unwrap_or_else(|_| Tag::String(v.trim_matches('"').into()));
            return Some(Some(Arc::new(t)));
        }
        if k.strip_prefix('!') == Some(name) {
            return Some(None);
        }
    }
    None
}

/// `ItemStack.get`
pub fn get(s: &ItemStack, name: &str) -> Option<Arc<Tag>> {
    if s.is_empty() {
        return None;
    }
    changed(s, name).unwrap_or_else(|| default_of(s.item_id, name))
}

/// The title of a written book, which is its name.
pub fn book_title(s: &ItemStack) -> Option<String> {
    let c = get(s, "written_book_content")?;
    let t = match c.as_compound()?.get("title")? {
        Tag::Compound(t) => t.get("raw")?.as_str()?.to_string(),
        t => t.as_str()?.to_string(),
    };
    (!t.trim().is_empty()).then_some(t)
}

/// `ItemStack.has`
pub fn has(s: &ItemStack, name: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    match s.extra().and_then(|x| x.components.iter().find_map(|(k, _)| (k.trim_start_matches('!') == name).then(|| !k.starts_with('!')))) {
        Some(b) => b,
        None => has_default(s.item_id, name),
    }
}

fn num(c: &Compound, k: &str, d: f64) -> f64 {
    c.get(k).and_then(Tag::as_f64).unwrap_or(d)
}

fn text<'a>(c: &'a Compound, k: &str) -> Option<&'a str> {
    match c.get(k)? {
        Tag::Compound(s) => s.get("sound_id"),
        t => Some(t),
    }?
    .as_str()
    .map(|s| s.trim_start_matches("minecraft:"))
}

fn on(c: &Compound, k: &str, d: bool) -> bool {
    num(c, k, d as i32 as f64) != 0.0
}

/// A compound component, with nothing in it when it is none.
fn compound(s: &ItemStack, name: &str) -> Option<Arc<Tag>> {
    get(s, name).map(|t| if t.as_compound().is_some() { t } else { Arc::new(Tag::Compound(Compound::new())) })
}

fn list(t: Option<&Tag>) -> Vec<Tag> {
    match t {
        Some(Tag::List(l)) => l.clone(),
        Some(t) => vec![t.clone()],
        None => Vec::new(),
    }
}

fn tagged(registry: &str, tag: &str) -> Vec<&'static str> {
    match registry {
        "block" => {
            let Some(t) = atomic_data::BLOCK_TAG_NAMES.iter().find(|(n, _)| *n == tag).map(|n| n.1) else { return Vec::new() };
            let has = |(i, _): &(usize, &atomic_data::BlockDef)| atomic_data::block_has_tag(t, *i as u16);
            atomic_data::BLOCKS.iter().enumerate().filter(has).map(|(_, b)| b.name).collect()
        }
        "entity_type" => {
            let Some(t) = atomic_data::entity_tag_id_by_name(tag) else { return Vec::new() };
            let has = |(i, _): &(usize, &super::entity_data::VanillaEntityType)| atomic_data::entity_has_tag(t, *i as u16);
            super::entity_data::VANILLA_ENTITY_TYPES.iter().enumerate().filter(has).map(|(_, e)| e.name).collect()
        }
        _ => atomic_world::vdata::tag(registry, tag),
    }
}

/// Names of a holder set, tags resolved.
pub fn holders(registry: &str, t: Option<&Tag>) -> Vec<Cow<'static, str>> {
    let mut out = Vec::new();
    for t in list(t) {
        let Some(s) = t.as_str() else { continue };
        match s.strip_prefix('#') {
            Some(tag) => out.extend(tagged(registry, tag.trim_start_matches("minecraft:")).into_iter().map(Cow::Borrowed)),
            None => out.push(Cow::Owned(s.trim_start_matches("minecraft:").to_string())),
        }
    }
    out
}

/// `FoodProperties`
pub struct Food {
    pub nutrition: i32,
    pub saturation: f32,
    pub always: bool,
}

pub fn food(s: &ItemStack) -> Option<Food> {
    let t = compound(s, "food")?;
    let c = t.as_compound()?;
    Some(Food { nutrition: num(c, "nutrition", 0.0) as i32, saturation: num(c, "saturation", 0.0) as f32, always: on(c, "can_always_eat", false) })
}

/// `Consumable`
pub struct Consumable {
    pub ticks: u32,
    pub drink: bool,
    pub sound: String,
    pub effects: Vec<Tag>,
}

pub fn consumable(s: &ItemStack) -> Option<Consumable> {
    let t = compound(s, "consumable")?;
    let c = t.as_compound()?;
    Some(Consumable {
        ticks: (num(c, "consume_seconds", 1.6) as f32 * 20.0) as u32,
        drink: text(c, "animation") == Some("drink"),
        sound: text(c, "sound").unwrap_or("entity.generic.eat").to_string(),
        effects: list(c.get("on_consume_effects")),
    })
}

/// `UseCooldown`: whose cooldown it is and how long it takes.
pub fn cooldown(s: &ItemStack) -> Option<i32> {
    let t = compound(s, "use_cooldown")?;
    Some((num(t.as_compound()?, "seconds", 0.0) as f32 * 20.0) as i32)
}

/// `ItemCooldowns.getCooldownGroup`
pub fn cooldown_group(s: &ItemStack) -> String {
    let own = changed(s, "use_cooldown").flatten();
    match own.as_ref().and_then(|t| t.as_compound()?.get("cooldown_group")?.as_str()) {
        None => format!("minecraft:{}", atomic_protocol::items::item_name(s.item_id)),
        Some(n) if n.contains(':') => n.to_string(),
        Some(n) => format!("minecraft:{n}"),
    }
}

/// `Tool`
pub struct Tool {
    /// Blocks as bits, how fast it is with them, whether they drop something
    rules: Vec<(Vec<u64>, Option<f32>, Option<bool>)>,
    speed: f32,
    pub wear: u16,
    pub creative: bool,
}

fn tool_from(c: &Compound) -> Tool {
    let rules = list(c.get("rules"));
    let rules = rules.iter().filter_map(Tag::as_compound).map(|r| {
        let mut bits = vec![0u64; atomic_data::BLOCKS.len() / 64 + 1];
        for id in holders("block", r.get("blocks")).iter().filter_map(|n| atomic_data::block_id_by_name(n)) {
            bits[id as usize / 64] |= 1 << (id % 64);
        }
        (bits, r.get("speed").and_then(Tag::as_f64).map(|v| v as f32), r.get("correct_for_drops").and_then(Tag::as_f64).map(|v| v != 0.0))
    });
    Tool {
        rules: rules.collect(),
        speed: num(c, "default_mining_speed", 1.0) as f32,
        wear: num(c, "damage_per_block", 1.0) as u16,
        creative: on(c, "can_destroy_blocks_in_creative", true),
    }
}

impl Tool {
    fn rule<T: Copy>(&self, st: u16, f: impl Fn(&(Vec<u64>, Option<f32>, Option<bool>)) -> Option<T>) -> Option<T> {
        let id = atomic_data::state_to_block_id(st);
        self.rules.iter().filter(|r| r.0[id as usize / 64] >> (id % 64) & 1 != 0).find_map(f)
    }

    /// `getMiningSpeed`
    pub fn speed(&self, st: u16) -> f32 {
        self.rule(st, |r| r.1).unwrap_or(self.speed)
    }

    /// `isCorrectForDrops`
    pub fn correct(&self, st: u16) -> bool {
        self.rule(st, |r| r.2).unwrap_or(false)
    }
}

pub fn tool(s: &ItemStack) -> Option<Arc<Tool>> {
    static OWN: OnceLock<FxHashMap<i32, Arc<Tool>>> = OnceLock::new();
    if s.is_empty() {
        return None;
    }
    match changed(s, "tool") {
        Some(t) => t.and_then(|t| t.as_compound().map(tool_from)).map(Arc::new),
        None => {
            let all = OWN.get_or_init(|| {
                let l = own().iter().enumerate().filter_map(|(i, o)| Some((i as i32, Arc::new(tool_from(o.get("tool")?.as_compound()?)))));
                l.collect()
            });
            all.get(&s.item_id).cloned()
        }
    }
}

/// `Weapon`: what an attack costs, and for how many seconds it breaks through shields.
pub fn weapon(s: &ItemStack) -> Option<(u16, f32)> {
    let t = compound(s, "weapon")?;
    let c = t.as_compound()?;
    Some((num(c, "item_damage_per_attack", 1.0) as u16, num(c, "disable_blocking_for_seconds", 0.0) as f32))
}

/// `Equippable`
pub struct Equippable {
    /// Of [`super::equipment::SLOT_NAMES`]
    pub slot: usize,
    pub sound: String,
    /// Who may wear it
    pub kinds: Option<Vec<Cow<'static, str>>>,
    pub dispensable: bool,
    pub swappable: bool,
    pub worn_down: bool,
    pub on_mobs: bool,
    pub shearable: bool,
    pub shear_sound: String,
}

pub fn equippable(s: &ItemStack) -> Option<Equippable> {
    let t = compound(s, "equippable")?;
    let c = t.as_compound()?;
    let slot = text(c, "slot").unwrap_or("");
    Some(Equippable {
        slot: super::equipment::SLOT_NAMES.iter().position(|n| *n == slot)?,
        sound: text(c, "equip_sound").unwrap_or("item.armor.equip_generic").to_string(),
        kinds: c.get("allowed_entities").map(|t| holders("entity_type", Some(t))),
        dispensable: on(c, "dispensable", true),
        swappable: on(c, "swappable", true),
        worn_down: on(c, "damage_on_hurt", true),
        on_mobs: on(c, "equip_on_interact", false),
        shearable: on(c, "can_be_sheared", false),
        shear_sound: text(c, "shearing_sound").unwrap_or("item.shears.snip").to_string(),
    })
}

/// The slot of a player's inventory an item is worn in.
pub fn armor_slot(s: &ItemStack) -> Option<usize> {
    let e = equippable(s).filter(|e| e.kinds.as_ref().is_none_or(|k| k.iter().any(|k| k == "player")))?;
    [None, Some(45), Some(8), Some(7), Some(6), Some(5), None, None][e.slot]
}

/// `BlocksAttacks`
pub struct Guard {
    pub delay: u64,
    pub scale: f32,
    pub threshold: f32,
    pub base: f32,
    pub factor: f32,
    pub sound: Option<String>,
    pub broken_sound: Option<String>,
    bypassed: Option<String>,
    /// How far to the side it reaches, against what, and how much it takes
    reductions: Vec<(f32, Option<Vec<Cow<'static, str>>>, f32, f32)>,
}

pub fn guard(s: &ItemStack) -> Option<Guard> {
    let t = compound(s, "blocks_attacks")?;
    let c = t.as_compound()?;
    let none = Compound::new();
    let wear = c.get("item_damage").and_then(Tag::as_compound).unwrap_or(&none);
    let reductions = match c.get("damage_reductions") {
        None => vec![(90.0, None, 0.0, 1.0)],
        l => {
            let one = |r: &Compound| {
                let f = |k: &str, d: f64| num(r, k, d) as f32;
                (f("horizontal_blocking_angle", 90.0), r.get("type").map(|t| holders("damage_type", Some(t))), f("base", 0.0), f("factor", 0.0))
            };
            list(l).iter().filter_map(Tag::as_compound).map(one).collect()
        }
    };
    Some(Guard {
        delay: (num(c, "block_delay_seconds", 0.0) as f32 * 20.0).round() as u64,
        scale: num(c, "disable_cooldown_scale", 1.0) as f32,
        threshold: num(wear, "threshold", 1.0) as f32,
        base: num(wear, "base", 0.0) as f32,
        factor: num(wear, "factor", 1.0) as f32,
        sound: text(c, "block_sound").map(str::to_string),
        broken_sound: text(c, "disabled_sound").map(str::to_string),
        bypassed: text(c, "bypassed_by").map(|s| s.trim_start_matches('#').trim_start_matches("minecraft:").to_string()),
        reductions,
    })
}

impl Guard {
    /// What it does against a kind of damage from this angle: base and factor of each part.
    pub fn against(&self, kind: &str, angle: f64) -> Vec<(f32, f32)> {
        if self.bypassed.as_ref().is_some_and(|t| tagged("damage_type", t).contains(&kind)) {
            return Vec::new();
        }
        let fits = |r: &&(f32, Option<Vec<Cow<str>>>, f32, f32)| {
            angle <= (std::f32::consts::PI / 180.0 * r.0) as f64 && r.1.as_ref().is_none_or(|l| l.iter().any(|k| k == kind))
        };
        self.reductions.iter().filter(fits).map(|r| (r.2, r.3)).collect()
    }

    /// `ItemDamageFunction`
    pub fn wear(&self, blocked: f32) -> u16 {
        if blocked < self.threshold { 0 } else { (self.base + self.factor * blocked).floor().clamp(0.0, u16::MAX as f32) as u16 }
    }
}

/// `BlocksAttacks.resolveBlockedDamage`
pub fn held_back(parts: &[(f32, f32)], amount: f32) -> f32 {
    parts.iter().map(|(b, f)| (b + f * amount).clamp(0.0, amount)).sum::<f32>().clamp(0.0, amount)
}

/// What `ConsumeEffect`s do, one after another.
pub enum Outcome {
    Give(Vec<ActiveEffect>, f32),
    Remove(Vec<Cow<'static, str>>),
    Clear,
    Teleport(f64),
    Sound(String),
}

pub fn outcomes(l: &[Tag]) -> Vec<Outcome> {
    let one = |c: &Compound| {
        Some(match text(c, "type")? {
            "apply_effects" => Outcome::Give(super::entity_state::read_effects(c.get("effects")), num(c, "probability", 1.0) as f32),
            "remove_effects" => Outcome::Remove(holders("mob_effect", c.get("effects"))),
            "clear_all_effects" => Outcome::Clear,
            "teleport_randomly" => Outcome::Teleport(num(c, "diameter", 16.0) as f32 as f64),
            "play_sound" => Outcome::Sound(text(c, "sound")?.to_string()),
            _ => return None,
        })
    };
    l.iter().filter_map(Tag::as_compound).filter_map(one).collect()
}

/// `UseRemainder`
pub fn remainder(s: &ItemStack) -> Option<ItemStack> {
    super::cmd_data::item_from_nbt(get(s, "use_remainder")?.as_compound()?)
}

/// `EitherHolder` and the like: the name of an entry.
pub fn name(s: &ItemStack, component: &str) -> Option<String> {
    get(s, component)?.as_str().map(|n| n.trim_start_matches("minecraft:").to_string())
}

/// `ItemStack.canBreakBlockInAdventureMode`, `canPlaceOnBlockInAdventureMode`
pub fn allows(s: &ItemStack, component: &str, st: u16) -> bool {
    let Some(t) = changed(s, component).flatten() else { return false };
    let l = match &*t {
        Tag::Compound(c) if c.get("predicates").is_some() => list(c.get("predicates")),
        t => list(Some(t)),
    };
    let block = atomic_data::block_def_for_state(st).name;
    l.iter().filter_map(Tag::as_compound).any(|c| {
        let kind = c.get("blocks").is_none_or(|b| holders("block", Some(b)).iter().any(|n| n == block));
        let state = c.get("state").and_then(Tag::as_compound).is_none_or(|w| {
            w.0.iter().all(|(k, v)| {
                let Some(have) = atomic_data::block_state::get_property(st, k) else { return false };
                match v {
                    Tag::Compound(r) => {
                        let n = |k: &str| r.get(k).and_then(|t| t.as_str().map_or_else(|| t.as_f64(), |s| s.parse().ok()));
                        have.parse::<f64>().is_ok_and(|h| n("min").is_none_or(|m| h >= m) && n("max").is_none_or(|m| h <= m))
                    }
                    Tag::String(s) => s == have,
                    v => super::nbt::to_snbt(v).trim_end_matches(char::is_alphabetic) == have || matches!((v, have), (Tag::Byte(1), "true") | (Tag::Byte(0), "false")),
                }
            })
        });
        kind && state
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::cmd_items::parse_item_arg;

    #[test]
    fn items_by_themselves() {
        let item = |n: &str| parse_item_arg(n).unwrap();
        assert_eq!(food(&item("bread")).map(|f| f.nutrition), Some(5));
        assert_eq!(consumable(&item("potion")).map(|c| (c.ticks, c.drink)), Some((32, true)));
        assert!(food(&item("stick")).is_none() && food(&item("bread[!food]")).is_none() && consumable(&item("bread[!food]")).is_some());
        assert_eq!(cooldown(&item("ender_pearl")), Some(20));
        assert_eq!(armor_slot(&item("elytra")), Some(6));
        let stone = atomic_data::default_state_by_name("stone").unwrap();
        let t = tool(&item("iron_pickaxe")).unwrap();
        assert!(t.speed(stone) == 6.0 && t.correct(stone) && t.creative && t.wear == 1);
        assert_eq!(remainder(&item("mushroom_stew")).map(|s| atomic_protocol::items::item_name(s.item_id)), Some("bowl"));
        assert_eq!(item("stone[max_stack_size=64]"), item("stone"));
    }
}

//! Advancements: `PlayerAdvancements`, `CriteriaTriggers` with their predicates, the rewards and
//! `/advancement`.
//!
//! The tree is shared by every world of the process. A player only keeps the criteria they met, so
//! worlds nobody plays in cost nothing, and a trigger that has nothing left to give is a lookup.

use super::args::Source;
use super::gamerules::rule;
use super::cmd_entity::Want;
use super::selector::EntityView;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::{encode_system_chat_text, write_slot};
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos, PacketWriter};
use atomic_world::{vdata, Dimension};
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::sync::OnceLock;

pub struct Criterion {
    pub name: &'static str,
    when: &'static Value,
}

pub struct Display {
    title: &'static str,
    description: &'static str,
    icon: ItemStack,
    /// 0 task, 1 challenge, 2 goal
    frame: u8,
    toast: bool,
    announce: bool,
    hidden: bool,
    background: Option<&'static str>,
    at: (f32, f32),
}

pub struct Advancement {
    pub id: &'static str,
    parent: Option<u16>,
    children: Vec<u16>,
    pub criteria: Vec<Criterion>,
    needs: Vec<Vec<u8>>,
    display: Option<Display>,
    rewards: &'static Value,
}

struct Tree {
    all: Vec<Advancement>,
    ids: FxHashMap<&'static str, u16>,
    triggers: FxHashMap<&'static str, Vec<(u16, u8)>>,
    /// Criteria of `inventory_changed` that ask for one item.
    items: FxHashMap<u16, Vec<(u16, u8)>>,
    /// The others of `inventory_changed`.
    inventories: Vec<(u16, u8)>,
}

fn icon(v: &Value) -> ItemStack {
    let name = v["id"].as_str().unwrap_or("stone");
    let mut s = ItemStack::new(atomic_data::item_id_by_name(name).unwrap_or(1) as i32, 1);
    for (k, c) in v["components"].as_object().into_iter().flatten() {
        s.set_component(k, &c.to_string());
    }
    s
}

/// Items named by an id, a `#tag` or a list.
fn item_ids(v: &Value) -> Vec<u16> {
    let one = |s: &str| match s.strip_prefix('#') {
        Some(t) => vdata::tag("item", t).iter().filter_map(|n| atomic_data::item_id_by_name(n)).collect(),
        None => atomic_data::item_id_by_name(s).into_iter().collect::<Vec<u16>>(),
    };
    match v {
        Value::String(s) => one(s),
        Value::Array(l) => l.iter().filter_map(Value::as_str).flat_map(one).collect(),
        _ => Vec::new(),
    }
}

fn tree() -> &'static Tree {
    static T: OnceLock<Tree> = OnceLock::new();
    T.get_or_init(|| {
        let rows = vdata::require("advancements").as_array().expect("advancements");
        let mut t = Tree { all: Vec::new(), ids: Default::default(), triggers: Default::default(), items: Default::default(), inventories: Vec::new() };
        for (i, r) in rows.iter().enumerate() {
            let id = r[0].as_str().unwrap_or("");
            let mut criteria = Vec::new();
            for (k, c) in r[2].as_array().into_iter().flatten().enumerate() {
                let (at, when) = ((i as u16, k as u8), &c[2]);
                let trigger = c[1].as_str().unwrap_or("");
                if trigger == "inventory_changed" {
                    match when["items"].as_array().map(Vec::as_slice) {
                        Some([one]) if one.as_object().is_some_and(|o| o.len() == 1) && when["slots"].is_null() => {
                            item_ids(&one["items"]).into_iter().for_each(|n| t.items.entry(n).or_default().push(at));
                        }
                        _ => t.inventories.push(at),
                    }
                }
                t.triggers.entry(trigger).or_default().push(at);
                criteria.push(Criterion { name: c[0].as_str().unwrap_or(""), when });
            }
            let needs = r[3].as_array().into_iter().flatten();
            let needs = needs.map(|g| g.as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n as u8).collect()).collect();
            let d = &r[4];
            let key = |v: &'static Value| v["translate"].as_str().unwrap_or("");
            let display = (!d.is_null()).then(|| Display {
                title: key(&d["title"]),
                description: key(&d["description"]),
                icon: icon(&d["icon"]),
                frame: match d["frame"].as_str() {
                    Some("challenge") => 1,
                    Some("goal") => 2,
                    _ => 0,
                },
                toast: d["show_toast"].as_bool().unwrap_or(true),
                announce: d["announce_to_chat"].as_bool().unwrap_or(true),
                hidden: d["hidden"].as_bool().unwrap_or(false),
                background: d["background"].as_str(),
                at: (d["x"].as_f64().unwrap_or(0.0) as f32, d["y"].as_f64().unwrap_or(0.0) as f32),
            });
            t.ids.insert(id, i as u16);
            t.all.push(Advancement { id, parent: r[1].as_u64().map(|p| p as u16), children: Vec::new(), criteria, needs, display, rewards: &r[5] });
        }
        for i in 0..t.all.len() {
            if let Some(p) = t.all[i].parent {
                t.all[p as usize].children.push(i as u16);
            }
        }
        t
    })
}

/// What a player has achieved (`PlayerAdvancements`).
#[derive(Debug, Default, Clone)]
pub struct Progress {
    /// Advancement, criterion and when it was met (milliseconds since 1970), sorted.
    got: Vec<(u16, u8, i64)>,
    /// Advancements the client has been shown.
    visible: Vec<u16>,
    changed: Vec<u16>,
    roots: Vec<u16>,
    told: bool,
    tab: Option<u16>,
    ticks: u32,
    /// The inventory as `inventory_changed` last saw it.
    seen: Option<Box<[ItemStack; 46]>>,
    /// Where levitation, a fall, a ride through lava and a stay in the nether began.
    rising: Option<[f64; 3]>,
    falling: Option<[f64; 3]>,
    lava: Option<[f64; 3]>,
    nether: Option<[f64; 3]>,
    /// Kinds of effects as of the last tick.
    effects: u64,
    /// Names of the recipes in the recipe book, sorted.
    pub recipes: Vec<&'static str>,
}

impl Progress {
    fn has(&self, a: u16, c: u8) -> bool {
        self.got.binary_search_by_key(&(a, c), |g| (g.0, g.1)).is_ok()
    }

    fn of(&self, a: u16) -> &[(u16, u8, i64)] {
        let from = self.got.partition_point(|g| g.0 < a);
        &self.got[from..from + self.got[from..].partition_point(|g| g.0 == a)]
    }

    pub fn done(&self, a: u16) -> bool {
        let got = self.of(a);
        !got.is_empty() && tree().all[a as usize].needs.iter().all(|g| g.iter().any(|c| got.iter().any(|x| x.1 == *c)))
    }

    fn mark(&mut self, a: u16) {
        if !self.changed.contains(&a) {
            self.changed.push(a);
        }
    }

    fn mark_root(&mut self, a: u16) {
        let mut a = a;
        while let Some(p) = tree().all[a as usize].parent {
            a = p;
        }
        if !self.roots.contains(&a) {
            self.roots.push(a);
        }
    }

    pub fn save(&self) -> Vec<(String, String, i64)> {
        let t = tree();
        self.got.iter().map(|g| (t.all[g.0 as usize].id.into(), t.all[g.0 as usize].criteria[g.1 as usize].name.into(), g.2)).collect()
    }

    pub fn load(saved: &[(String, String, i64)], recipes: &[String]) -> Self {
        let mut p = Progress::default();
        if saved.is_empty() && recipes.is_empty() {
            return p;
        }
        let t = tree();
        for (a, c, at) in saved {
            let Some(a) = t.ids.get(a.as_str()) else { continue };
            if let Some(c) = t.all[*a as usize].criteria.iter().position(|x| x.name == c) {
                p.got.push((*a, c as u8, *at));
                p.mark(*a);
                p.mark_root(*a);
            }
        }
        p.got.sort_unstable();
        p.recipes = recipes.iter().filter_map(|r| t.ids_of_recipe(r)).collect();
        p.recipes.sort_unstable();
        p
    }

    /// `AdvancementVisibilityEvaluator`: what is new on the screen and what is gone from it.
    fn look_again(&mut self) -> (Vec<u16>, Vec<u16>) {
        let (mut new, mut gone) = (Vec::new(), Vec::new());
        for r in std::mem::take(&mut self.roots) {
            // Rules of the ancestors: Some(true) shows, Some(false) hides.
            self.walk(r, &mut vec![None; 3], &mut new, &mut gone);
        }
        new.sort_unstable();
        (new, gone)
    }

    fn walk(&mut self, a: u16, rules: &mut Vec<Option<bool>>, new: &mut Vec<u16>, gone: &mut Vec<u16>) -> bool {
        let adv = &tree().all[a as usize];
        let done = self.done(a);
        rules.push(match &adv.display {
            None => Some(false),
            Some(_) if done => Some(true),
            Some(d) => d.hidden.then_some(false),
        });
        let mut any = done;
        for c in &adv.children {
            any |= self.walk(*c, rules, new, gone);
        }
        let shown = any || rules.iter().rev().take(3).find_map(|r| *r).unwrap_or(false);
        rules.pop();
        match (shown, self.visible.binary_search(&a)) {
            (true, Err(i)) => {
                self.visible.insert(i, a);
                new.push(a);
                self.mark(a);
            }
            (false, Ok(i)) => {
                self.visible.remove(i);
                gone.push(a);
            }
            _ => {}
        }
        any
    }
}

impl Tree {
    /// The name of a recipe some advancement gives, for as long as the process lives.
    fn ids_of_recipe(&self, name: &str) -> Option<&'static str> {
        static R: OnceLock<FxHashMap<&'static str, u16>> = OnceLock::new();
        let m = R.get_or_init(|| {
            let recipes = |a: &Advancement| a.rewards["recipes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
            self.all.iter().enumerate().flat_map(|(i, a)| recipes(a).into_iter().map(move |r| (r, i as u16))).collect()
        });
        m.get_key_value(name).map(|(k, _)| *k)
    }
}

/// `Advancement.name`
fn name(a: u16) -> Text {
    let adv = &tree().all[a as usize];
    let Some(d) = &adv.display else { return Text::lit(format!("minecraft:{}", adv.id)) };
    let color = if d.frame == 1 { "dark_purple" } else { "green" };
    let title = || Text::tr(d.title, vec![]);
    let about = title().color(color).append(vec![Text::lit("\n"), Text::tr(d.description, vec![])]);
    Text::tr("chat.square_brackets", vec![title().hover_text(&about)]).color(color)
}

fn id(w: &mut PacketWriter, name: &str) {
    w.write_str(&format!("minecraft:{name}"));
}

fn write_advancement(w: &mut PacketWriter, a: u16) {
    let t = tree();
    let adv = &t.all[a as usize];
    id(w, adv.id);
    w.write_bool(adv.parent.is_some());
    if let Some(p) = adv.parent {
        id(w, t.all[p as usize].id);
    }
    w.write_bool(adv.display.is_some());
    if let Some(d) = &adv.display {
        Text::tr(d.title, vec![]).write_nbt(w);
        Text::tr(d.description, vec![]).write_nbt(w);
        write_slot(w, d.icon);
        w.write_varint(d.frame as i32);
        w.write_i32(d.background.is_some() as i32 | (d.toast as i32) << 1 | (d.hidden as i32) << 2);
        if let Some(b) = d.background {
            id(w, b);
        }
        w.write_f32(d.at.0);
        w.write_f32(d.at.1);
    }
    w.write_varint(adv.needs.len() as i32);
    for g in &adv.needs {
        w.write_varint(g.len() as i32);
        g.iter().for_each(|c| w.write_str(adv.criteria[*c as usize].name));
    }
    // Only things of the game itself are reported to Mojang.
    w.write_bool(true);
}

/// An entity as predicates see it, taken while it is still there.
#[derive(Debug, Clone)]
pub struct Subject {
    pub kind: &'static str,
    pub eid: i32,
    pub dim: Dimension,
    pub pos: [f64; 3],
    pub baby: bool,
    /// Main hand, off hand, feet, legs, chest, head, body, saddle
    pub gear: [ItemStack; 8],
    pub variant: Option<&'static str>,
}

impl TenantInner {
    pub fn subject(&self, eid: i32) -> Option<Subject> {
        let none = [ItemStack::EMPTY; 8];
        if let Some(p) = self.players.get(&eid) {
            let mut gear = none;
            gear[..6].copy_from_slice(&super::equipment::of_player(p));
            return Some(Subject { kind: "player", eid, dim: p.dimension, pos: [p.x, p.y, p.z], baby: false, gear, variant: None });
        }
        if let Some(m) = self.mobs.iter().find(|m| m.entity_id == eid) {
            return Some(mob_subject(m));
        }
        let v = self.entity_view(eid)?;
        Some(Subject { kind: v.type_name, eid, dim: v.dim, pos: [v.pos.0, v.pos.1, v.pos.2], baby: false, gear: none, variant: None })
    }
}

pub fn mob_subject(m: &crate::mob_ai::WorldMob) -> Subject {
    let kind = m.def().name;
    let variant = crate::mob_ai::variants(kind).get(m.variant.max(0) as usize).copied();
    let gear = m.equipment.as_deref().copied().unwrap_or([ItemStack::EMPTY; 8]);
    Subject { kind, eid: m.entity_id, dim: m.dimension, pos: [m.x, m.y, m.z], baby: m.is_baby, gear, variant }
}

/// `MinMaxBounds`: a number, or an object with `min` and `max`.
pub fn within(v: &Value, x: f64) -> bool {
    match v {
        Value::Null => true,
        Value::Number(n) => n.as_f64() == Some(x),
        v => v["min"].as_f64().is_none_or(|m| x >= m) && v["max"].as_f64().is_none_or(|m| x <= m),
    }
}

/// `DistancePredicate`
pub fn apart(v: &Value, a: [f64; 3], b: [f64; 3]) -> bool {
    let d: [f64; 3] = std::array::from_fn(|i| (a[i] - b[i]) as f32 as f64);
    v.is_null()
        || within(&v["x"], d[0].abs())
            && within(&v["y"], d[1].abs())
            && within(&v["z"], d[2].abs())
            && within(&v["horizontal"], (d[0] * d[0] + d[2] * d[2]).sqrt())
            && within(&v["absolute"], (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
}

/// `ItemPredicate`
pub fn item_matches(v: &Value, s: &ItemStack) -> bool {
    if v.is_null() {
        return true;
    }
    if !v["items"].is_null() && (s.is_empty() || !item_ids(&v["items"]).contains(&(s.item_id as u16))) {
        return false;
    }
    if !within(&v["count"], if s.is_empty() { 0.0 } else { s.count as f64 }) {
        return false;
    }
    let exact = v["components"].as_object().into_iter().flatten().all(|(k, c)| match k.as_str() {
        "damage" => c.as_u64() == Some(s.damage as u64),
        "item_name" => s.component(k).is_some_and(|x| x.contains(c["translate"].as_str().unwrap_or("?"))),
        _ => s.component(k).is_some(),
    });
    let enchants = v["predicates"]["enchantments"].as_array().into_iter().flatten().all(|e| {
        let known = |n: &str| atomic_data::ENCHANTMENTS.iter().find(|d| d.name == n).is_some_and(|d| s.enchant_level(d.id) > 0 && within(&e["levels"], s.enchant_level(d.id) as f64));
        match &e["enchantments"] {
            Value::String(n) => known(n),
            Value::Array(l) => l.iter().filter_map(Value::as_str).any(known),
            _ => s.has_enchantments(),
        }
    });
    exact && enchants
}

fn state_has(v: &Value, st: u16) -> bool {
    let prop = |k: &str| atomic_data::block_state::get_property(st, k);
    v.as_object().into_iter().flatten().all(|(k, x)| match x {
        Value::String(s) => prop(k) == Some(s.as_str()),
        x => prop(k).and_then(|p| p.parse::<f64>().ok()).is_some_and(|p| within(x, p)),
    })
}

/// `BlockPredicate`
pub fn block_matches(v: &Value, st: u16) -> bool {
    let is = |n: &str| match n.strip_prefix('#') {
        Some(t) => atomic_world::vredstone::tagged(st, t),
        None => atomic_data::block_def_for_state(st).name == n,
    };
    let named = match &v["blocks"] {
        Value::String(s) => is(s),
        Value::Array(l) => l.iter().filter_map(Value::as_str).any(is),
        _ => true,
    };
    named && state_has(&v["state"], st)
}

fn listed(v: &Value, dir: &str, name: &str) -> bool {
    let is = |s: &str| match s.strip_prefix('#') {
        Some(t) => vdata::tag(dir, t).contains(&name),
        None => s == name,
    };
    match v {
        Value::String(s) => is(s),
        Value::Array(l) => l.iter().filter_map(Value::as_str).any(is),
        _ => true,
    }
}

/// `LocationPredicate`
pub fn place_matches(g: &TenantInner, v: &Value, dim: Dimension, at: [f64; 3]) -> bool {
    if v.is_null() {
        return true;
    }
    let p = &v["position"];
    if !(within(&p["x"], at[0]) && within(&p["y"], at[1]) && within(&p["z"], at[2])) {
        return false;
    }
    if v["dimension"].as_str().is_some_and(|d| d != dim.registry_name().trim_start_matches("minecraft:")) {
        return false;
    }
    let pos = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
    let Some(w) = g.world_for(dim) else { return false };
    if !v["biomes"].is_null() && !listed(&v["biomes"], "worldgen/biome", atomic_world::worldgen::biome::biome_name(w.biome(pos))) {
        return false;
    }
    if !v["structures"].is_null() {
        let inside = w.source.generator().is_some_and(|s| {
            let near = s.structures.references(s, pos.x >> 4, pos.z >> 4);
            near.iter().filter(|(d, _)| listed(&v["structures"], "worldgen/structure", d.name)).any(|(_, l)| {
                l.iter().any(|x| x.pieces.iter().any(|p| p.bb.contains(pos)))
            })
        });
        if !inside {
            return false;
        }
    }
    if !v["block"].is_null() && !block_matches(&v["block"], w.get_block(pos)) {
        return false;
    }
    if let Some(want) = v["smokey"].as_bool() {
        // CampfireBlock.isSmokeyPos: a lit campfire up to five blocks below
        let smoke = (1..=5).any(|d| {
            let st = w.get_block(BlockPos::new(pos.x, pos.y - d, pos.z));
            atomic_world::vredstone::tagged(st, "campfires") && atomic_data::block_state::get_property(st, "lit") == Some("true")
        });
        if smoke != want {
            return false;
        }
    }
    true
}

/// `EntityPredicate`; `from` is where distances are measured from.
pub fn entity_matches(g: &TenantInner, v: &Value, s: &Subject, from: [f64; 3]) -> bool {
    if v.is_null() {
        return true;
    }
    let kind = |k: &Value| {
        let is = |n: &str| match n.strip_prefix('#') {
            Some(t) => {
                let id = atomic_data::entity_id_by_name(s.kind).unwrap_or(0);
                atomic_data::entity_tag_id_by_name(t).is_some_and(|t| atomic_data::entity_has_tag(t, id))
            }
            None => n == s.kind,
        };
        match k {
            Value::String(n) => is(n),
            Value::Array(l) => l.iter().filter_map(Value::as_str).any(is),
            _ => true,
        }
    };
    if !kind(&v["type"]) || !apart(&v["distance"], from, s.pos) || !place_matches(g, &v["location"], s.dim, s.pos) {
        return false;
    }
    if !v["stepping_on"].is_null() && !place_matches(g, &v["stepping_on"], s.dim, [s.pos[0], s.pos[1] - 0.2, s.pos[2]]) {
        return false;
    }
    if v["flags"]["is_baby"].as_bool().is_some_and(|b| b != s.baby) {
        return false;
    }
    const SLOTS: [&str; 8] = ["mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle"];
    if !SLOTS.iter().zip(&s.gear).all(|(k, i)| item_matches(&v["equipment"][*k], i)) {
        return false;
    }
    if !v["components"].as_object().into_iter().flatten().all(|(_, x)| x.as_str() == s.variant) {
        return false;
    }
    let other = |v: &Value, eid: Option<i32>| v.is_null() || eid.and_then(|e| g.subject(e)).is_some_and(|o| entity_matches(g, v, &o, from));
    if !other(&v["vehicle"], g.vehicle_of(s.eid)) {
        return false;
    }
    if !v["passenger"].is_null() && !g.riding.passengers(s.eid).iter().any(|p| other(&v["passenger"], Some(*p))) {
        return false;
    }
    let special = &v["type_specific"];
    if !special["looking_at"].is_null() && !g.looked_at(s.eid).is_some_and(|e| other(&special["looking_at"], Some(e))) {
        return false;
    }
    true
}

/// What the conditions of a criterion are about.
pub struct Scene<'a> {
    pub this: Option<&'a Subject>,
    pub from: [f64; 3],
    pub dim: Dimension,
    pub pos: BlockPos,
    pub state: u16,
    pub tool: ItemStack,
}

/// Loot conditions as advancements use them.
pub fn holds(g: &TenantInner, v: &Value, c: &Scene) -> bool {
    match v["condition"].as_str().unwrap_or("") {
        "entity_properties" => c.this.is_some_and(|s| entity_matches(g, &v["predicate"], s, c.from)),
        "inverted" => !holds(g, &v["term"], c),
        "any_of" => v["terms"].as_array().into_iter().flatten().any(|t| holds(g, t, c)),
        "all_of" => v["terms"].as_array().into_iter().flatten().all(|t| holds(g, t, c)),
        "block_state_property" => {
            atomic_data::block_def_for_state(c.state).name == v["block"].as_str().unwrap_or("") && state_has(&v["properties"], c.state)
        }
        "location_check" => {
            let o = |k: &str| v[k].as_i64().unwrap_or(0) as f64;
            let at = [c.pos.x as f64 + o("offsetX"), c.pos.y as f64 + o("offsetY"), c.pos.z as f64 + o("offsetZ")];
            place_matches(g, &v["predicate"], c.dim, at)
        }
        "match_tool" => item_matches(&v["predicate"], &c.tool),
        _ => false,
    }
}

/// A list of conditions about an entity; empty when there is none.
pub fn about(g: &TenantInner, v: &Value, s: &Subject, from: [f64; 3]) -> bool {
    let c = Scene { this: Some(s), from, dim: s.dim, pos: BlockPos::new(0, 0, 0), state: 0, tool: ItemStack::EMPTY };
    v.as_array().into_iter().flatten().all(|x| holds(g, x, &c))
}

/// A list of conditions about a block a player did something to.
pub fn there(g: &TenantInner, v: &Value, by: &Subject, pos: BlockPos, tool: ItemStack) -> bool {
    let state = g.world_for(by.dim).map_or(0, |w| w.get_block(pos));
    let c = Scene { this: Some(by), from: by.pos, dim: by.dim, pos, state, tool };
    v.as_array().into_iter().flatten().all(|x| holds(g, x, &c))
}

/// `DamagePredicate` and `DamageSourcePredicate`
pub struct Blow<'a> {
    pub kind: i32,
    pub direct: Option<&'a Subject>,
    pub source: Option<&'a Subject>,
    pub dealt: f32,
    pub blocked: bool,
}

impl Blow<'_> {
    pub fn is(&self, g: &TenantInner, v: &Value, from: [f64; 3]) -> bool {
        let ent = |v: &Value, s: Option<&Subject>| v.is_null() || s.is_some_and(|s| entity_matches(g, v, s, from));
        let tags = v["tags"].as_array().into_iter().flatten().all(|t| {
            let has = super::damage_data::has_tag(self.kind, t["id"].as_str().unwrap_or(""));
            has == t["expected"].as_bool().unwrap_or(true)
        });
        tags && ent(&v["direct_entity"], self.direct) && ent(&v["source_entity"], self.source)
    }

    pub fn matches(&self, g: &TenantInner, v: &Value, from: [f64; 3]) -> bool {
        v.is_null()
            || within(&v["dealt"], self.dealt as f64)
                && v["blocked"].as_bool().is_none_or(|b| b == self.blocked)
                && (v["type"].is_null() || self.is(g, &v["type"], from))
    }
}

impl TenantInner {
    /// `EntityPredicate` of `looking_at`: what a player's view meets first within a hundred blocks.
    fn looked_at(&self, eid: i32) -> Option<i32> {
        let p = self.players.get(&eid)?;
        let (yaw, pitch) = ((p.yaw as f64).to_radians(), (p.pitch as f64).to_radians());
        let d = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
        let from = [p.x, p.y + 1.62, p.z];
        let mut best: Option<(f64, i32)> = None;
        for m in self.mobs.iter().filter(|m| m.dimension == p.dimension) {
            let b = crate::mob::mob_ent(m).bb();
            let (mut lo, mut hi) = (0.0f64, 100.0f64);
            for i in 0..3 {
                if d[i].abs() < 1.0e-9 {
                    if from[i] < b.min[i] || from[i] > b.max[i] {
                        hi = -1.0;
                    }
                    continue;
                }
                let (a, z) = ((b.min[i] - from[i]) / d[i], (b.max[i] - from[i]) / d[i]);
                lo = lo.max(a.min(z));
                hi = hi.min(a.max(z));
            }
            if lo <= hi && best.is_none_or(|x| lo < x.0) {
                best = Some((lo, m.entity_id));
            }
        }
        let (far, id) = best?;
        let to: [f64; 3] = std::array::from_fn(|i| from[i] + d[i] * far);
        let w = self.world_for(p.dimension)?;
        atomic_world::physics::clip_blocks(w, from, to).is_none().then_some(id)
    }
}

/// The rest of the conditions, given what the call site knows; the player is looked at already.
type Test<'a> = &'a dyn Fn(&TenantInner, &Value, &Subject) -> bool;

impl TenantRuntime {
    /// `SimpleCriterionTrigger.trigger`
    pub(crate) fn criterion(&self, g: &mut TenantInner, eid: i32, trigger: &str, test: Test) {
        let Some(p) = g.players.get(&eid) else { return };
        let Some(l) = tree().triggers.get(trigger) else { return };
        let open: Vec<(u16, u8)> = l.iter().filter(|c| !p.adv.has(c.0, c.1) && !p.adv.done(c.0)).copied().collect();
        self.judge(g, eid, open, test);
    }

    fn judge(&self, g: &mut TenantInner, eid: i32, open: Vec<(u16, u8)>, test: Test) {
        if open.is_empty() {
            return;
        }
        let Some(me) = g.subject(eid) else { return };
        let met: Vec<(u16, u8)> = open
            .into_iter()
            .filter(|(a, c)| {
                let when = tree().all[*a as usize].criteria[*c as usize].when;
                about(g, &when["player"], &me, me.pos) && test(g, when, &me)
            })
            .collect();
        for (a, c) in met {
            self.award(g, eid, a, c);
        }
    }

    /// `PlayerAdvancements.award`
    fn award(&self, g: &mut TenantInner, eid: i32, a: u16, c: u8) -> bool {
        let Some(p) = g.players.get_mut(&eid) else { return false };
        let Err(i) = p.adv.got.binary_search_by_key(&(a, c), |x| (x.0, x.1)) else { return false };
        let was = p.adv.done(a);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        p.adv.got.insert(i, (a, c, now));
        p.adv.mark(a);
        g.survival_dirty = true;
        if was || !g.players[&eid].adv.done(a) {
            return true;
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.adv.mark_root(a);
        }
        let adv = &tree().all[a as usize];
        // AdvancementRewards.grant
        if let Some(n) = adv.rewards["experience"].as_i64() {
            if let Some(p) = g.players.get_mut(&eid) {
                p.vitals.add_xp(n as i32);
                p.vitals.dirty_xp = true;
            }
        }
        let recipes: Vec<&'static str> = adv.rewards["recipes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !recipes.is_empty() {
            self.award_recipes(g, eid, &recipes);
        }
        if let Some(d) = adv.display.as_ref().filter(|d| d.announce && g.gamerules.get_bool(rule::ANNOUNCE_ADVANCEMENTS)) {
            let who = g.entity_view(eid).map_or(Text::lit(""), |v| v.display_name());
            let key = ["task", "challenge", "goal"][d.frame as usize];
            let msg = Text::tr(format!("chat.type.advancement.{key}"), vec![who, name(a)]);
            let pkt = encode_system_chat_text(&msg, false, self.compression());
            g.players.values().for_each(|p| {
                let _ = p.tx.try_send(pkt.clone());
            });
        }
        true
    }

    /// `PlayerAdvancements.revoke`
    fn revoke(&self, g: &mut TenantInner, eid: i32, a: u16, c: u8) -> bool {
        let Some(p) = g.players.get_mut(&eid) else { return false };
        let Ok(i) = p.adv.got.binary_search_by_key(&(a, c), |x| (x.0, x.1)) else { return false };
        let was = p.adv.done(a);
        p.adv.got.remove(i);
        p.adv.mark(a);
        if was && !p.adv.done(a) {
            p.adv.mark_root(a);
        }
        // `inventory_changed` waits for the next change.
        g.survival_dirty = true;
        true
    }

    /// `ServerRecipeBook.addRecipes`
    pub(crate) fn award_recipes(&self, g: &mut TenantInner, eid: i32, names: &[&'static str]) -> usize {
        let mut new = Vec::new();
        if let Some(p) = g.players.get_mut(&eid) {
            for n in names {
                if let Err(i) = p.adv.recipes.binary_search(n) {
                    p.adv.recipes.insert(i, n);
                    new.push(*n);
                }
            }
        }
        for n in &new {
            self.criterion(g, eid, "recipe_unlocked", &|_, w, _| w["recipe"].as_str() == Some(n));
        }
        new.len()
    }

    /// A trigger that is only about an item.
    pub(crate) fn criterion_item(&self, g: &mut TenantInner, eid: i32, trigger: &str, s: &ItemStack) {
        self.criterion(g, eid, trigger, &|_, w, _| item_matches(&w["item"], s));
    }

    /// A trigger about an entity and perhaps an item.
    pub(crate) fn criterion_entity(&self, g: &mut TenantInner, eid: i32, trigger: &str, e: &Subject, s: &ItemStack) {
        self.criterion(g, eid, trigger, &|g, w, me| about(g, &w["entity"], e, me.pos) && item_matches(&w["item"], s));
    }

    /// A trigger about a block a player did something to with an item.
    pub(crate) fn criterion_block(&self, g: &mut TenantInner, eid: i32, trigger: &str, pos: BlockPos, s: ItemStack) {
        self.criterion(g, eid, trigger, &|g, w, me| there(g, &w["location"], me, pos, s));
    }

    /// Players near something that was built or summoned (`getNearbyPlayers`).
    pub(crate) fn criterion_near(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], reach: [f64; 3], trigger: &str, test: Test) {
        let near = |p: &&crate::tenant::ConnectedPlayer| {
            p.dimension == dim && (p.x - at[0]).abs() <= reach[0] && (p.y - at[1]).abs() <= reach[1] && (p.z - at[2]).abs() <= reach[2]
        };
        let ids: Vec<i32> = g.players.values().filter(near).map(|p| p.entity_id).collect();
        ids.into_iter().for_each(|e| self.criterion(g, e, trigger, test));
    }

    /// `PLAYER_HURT_ENTITY` and `PLAYER_KILLED_ENTITY`
    pub(crate) fn criterion_blow(&self, g: &mut TenantInner, eid: i32, trigger: &str, victim: &Subject, kind: i32, dealt: f32) {
        let Some(me) = g.subject(eid) else { return };
        let direct = match super::damage_data::DAMAGE_SEMANTICS.get(kind as usize).map_or("", |d| d.0) {
            k @ ("arrow" | "trident" | "fireball" | "wind_charge" | "wither_skull" | "spit") => {
                let k = if k == "wind_charge" { "breeze_wind_charge" } else { k };
                Subject { kind: k, eid: -1, baby: false, gear: [ItemStack::EMPTY; 8], variant: None, ..me.clone() }
            }
            _ => me.clone(),
        };
        self.criterion(g, eid, trigger, &|g, w, p| {
            let b = Blow { kind, direct: Some(&direct), source: Some(p), dealt, blocked: false };
            about(g, &w["entity"], victim, p.pos) && b.matches(g, &w["damage"], p.pos) && (w["killing_blow"].is_null() || b.is(g, &w["killing_blow"], p.pos))
        });
    }

    /// What depends on where a player is and was, every tick.
    fn tick_places(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let at = [p.x, p.y, p.z];
        let dim = p.dimension;
        let fx = p.vitals.effects.list.iter().fold(1u64, |h, e| h.wrapping_mul(0x100_0000_01B3) ^ (e.effect_id as u64) << 8 ^ e.amplifier as u64);
        let fx = if p.vitals.effects.list.is_empty() { 0 } else { fx };
        if std::mem::replace(&mut p.adv.effects, fx) != fx {
            self.effects_changed(g, eid, None);
        }
        let feet = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        let wet = g.world_for(dim).is_some_and(|w| atomic_data::state_bits::fluid_kind(w.get_block(feet)) == 1);
        let Some(p) = g.players.get_mut(&eid) else { return };
        // levitation
        let floats = p.vitals.effects.has(crate::combat::effect_id::LEVITATION);
        let from = if floats { Some(*p.adv.rising.get_or_insert(at)) } else { p.adv.rising.take().and(None) };
        // startingToFallPosition
        if p.vitals.fall_distance > 0.0 && p.adv.falling.is_none() {
            p.adv.falling = Some(at);
        }
        // trackEnteredOrExitedLavaOnVehicle
        let vehicle = p.riding_vehicle;
        if wet {
            self.criterion(g, eid, "enter_block", &|_, w, _| w["block"].as_str() == Some("water"));
        }
        if let Some(from) = from {
            self.criterion(g, eid, "levitation", &|_, w, me| apart(&w["distance"], from, me.pos));
        }
        if let Some(v) = vehicle {
            let hot = g.subject(v).is_some_and(|v| {
                let q = BlockPos::new(v.pos[0].floor() as i32, v.pos[1].floor() as i32, v.pos[2].floor() as i32);
                g.world_for(dim).is_some_and(|w| atomic_data::state_bits::fluid_kind(w.get_block(q)) == 2)
            });
            let Some(p) = g.players.get_mut(&eid) else { return };
            let from = if hot { Some(*p.adv.lava.get_or_insert(at)) } else { p.adv.lava.take().and(None) };
            if let Some(from) = from {
                self.criterion(g, eid, "ride_entity_in_lava", &|_, w, me| apart(&w["distance"], from, me.pos));
            }
        } else if let Some(p) = g.players.get_mut(&eid) {
            p.adv.lava = None;
        }
    }

    /// `ServerPlayer.checkFallDamage` on the ground.
    pub(crate) fn landed(&self, g: &mut TenantInner, eid: i32) {
        let Some(from) = g.players.get_mut(&eid).and_then(|p| p.adv.falling.take()) else { return };
        self.criterion(g, eid, "fall_from_height", &|g, w, me| {
            place_matches(g, &w["start_position"], me.dim, from) && apart(&w["distance"], from, me.pos)
        });
    }

    /// `ServerPlayer.triggerDimensionChangeTriggers`
    pub(crate) fn changed_dimension(&self, g: &mut TenantInner, eid: i32, from: Dimension, at: [f64; 3]) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let to = p.dimension;
        // The place in the nether is told in overworld blocks.
        let came = match (from, to) {
            (Dimension::Overworld, Dimension::TheNether) => {
                p.adv.nether = Some(at);
                None
            }
            (Dimension::TheNether, Dimension::Overworld) => p.adv.nether.take(),
            _ => None,
        };
        let bare = |d: Dimension| d.registry_name().trim_start_matches("minecraft:").to_string();
        let (a, b) = (bare(from), bare(to));
        self.criterion(g, eid, "changed_dimension", &|_, w, _| {
            w["from"].as_str().is_none_or(|f| f == a) && w["to"].as_str().is_none_or(|t| t == b)
        });
        if let Some(came) = came {
            self.criterion(g, eid, "nether_travel", &|_, w, me| apart(&w["distance"], came, me.pos));
        }
    }

    /// `EffectsChangedTrigger`
    pub(crate) fn effects_changed(&self, g: &mut TenantInner, eid: i32, source: Option<&Subject>) {
        let Some(p) = g.players.get(&eid) else { return };
        let have: Vec<(&'static str, u8, i32)> = p
            .vitals
            .effects
            .list
            .iter()
            .filter_map(|e| Some((atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == e.effect_id)?.name, e.amplifier, e.duration_ticks)))
            .collect();
        self.criterion(g, eid, "effects_changed", &|g, w, me| {
            w["effects"].as_object().into_iter().flatten().all(|(k, v)| {
                have.iter().any(|e| e.0 == k && within(&v["amplifier"], e.1 as f64) && within(&v["duration"], e.2 as f64))
            }) && (w["source"].is_null() || source.is_some_and(|s| about(g, &w["source"], s, me.pos)))
        });
    }

    /// The part of `ServerPlayer.tick` that concerns advancements.
    pub(crate) fn tick_advancements(&self, g: &mut TenantInner) {
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let Some(p) = g.players.get_mut(&eid) else { continue };
            p.adv.ticks = p.adv.ticks.wrapping_add(1);
            let (ticks, alive) = (p.adv.ticks, !p.vitals.is_dead);
            if ticks == 1 {
                self.criterion(g, eid, "tick", &|_, _, _| true);
            }
            if alive {
                self.inventory_seen(g, eid);
                self.tick_places(g, eid);
                if ticks % 20 == 0 {
                    self.criterion(g, eid, "location", &|_, _, _| true);
                }
            }
            self.flush_advancements(g, eid);
        }
    }

    /// `InventoryChangeTrigger`
    fn inventory_seen(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let slots = &p.inventory.slots;
        let seen = p.adv.seen.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 46]));
        if seen[5..] == slots[5..46] {
            return;
        }
        let changed: Vec<ItemStack> = (5..46).filter(|i| seen[*i] != slots[*i]).map(|i| slots[i]).collect();
        seen.copy_from_slice(&slots[..46]);
        let t = tree();
        let all: Vec<ItemStack> = slots[5..46].iter().filter(|s| !s.is_empty()).copied().collect();
        let mut met: Vec<(u16, u8)> = Vec::new();
        for s in changed.iter().filter(|s| !s.is_empty()) {
            met.extend(t.items.get(&(s.item_id as u16)).into_iter().flatten());
        }
        for (a, c) in &t.inventories {
            let w = t.all[*a as usize].criteria[*c as usize].when;
            let full = all.iter().filter(|s| s.count as i32 >= s.max_stack_size() as i32).count() as f64;
            let slots = &w["slots"];
            let fits = within(&slots["full"], full) && within(&slots["empty"], (41 - all.len()) as f64) && within(&slots["occupied"], all.len() as f64);
            let items = w["items"].as_array().map_or(&[][..], Vec::as_slice);
            let has = match items {
                [] => true,
                [one] => changed.iter().any(|s| !s.is_empty() && item_matches(one, s)),
                l => l.iter().all(|v| all.iter().any(|s| item_matches(v, s))),
            };
            if fits && has {
                met.push((*a, *c));
            }
        }
        for (a, c) in met {
            if g.players.get(&eid).is_some_and(|p| !p.adv.has(a, c) && !p.adv.done(a)) {
                self.award(g, eid, a, c);
            }
        }
    }

    /// `PlayerAdvancements.flushDirty`
    fn flush_advancements(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let first = !std::mem::replace(&mut p.adv.told, true);
        if p.adv.roots.is_empty() && p.adv.changed.is_empty() {
            return;
        }
        let (new, gone) = p.adv.look_again();
        let mut news = std::mem::take(&mut p.adv.changed);
        news.retain(|a| p.adv.visible.binary_search(a).is_ok());
        if new.is_empty() && gone.is_empty() && news.is_empty() {
            return;
        }
        let t = tree();
        let pkt = build_packet(play_cb::UPDATE_ADVANCEMENTS, self.compression(), |w| {
            w.write_bool(first);
            w.write_varint(new.len() as i32);
            new.iter().for_each(|a| write_advancement(w, *a));
            w.write_varint(gone.len() as i32);
            gone.iter().for_each(|a| id(w, t.all[*a as usize].id));
            w.write_varint(news.len() as i32);
            for a in &news {
                let adv = &t.all[*a as usize];
                id(w, adv.id);
                w.write_varint(adv.criteria.len() as i32);
                for (k, c) in adv.criteria.iter().enumerate() {
                    w.write_str(c.name);
                    let at = p.adv.of(*a).iter().find(|g| g.1 == k as u8).map(|g| g.2);
                    w.write_bool(at.is_some());
                    if let Some(at) = at {
                        w.write_i64(at);
                    }
                }
            }
            w.write_bool(true);
        });
        let _ = p.tx.try_send(pkt);
    }

    /// `ServerGamePacketListenerImpl.handleSeenAdvancements`
    pub fn handle_seen_advancements(&self, eid: i32, tab: &str) {
        let mut g = self.inner.lock();
        let Some(p) = g.players.get_mut(&eid) else { return };
        let t = tree();
        let new = t.ids.get(tab.trim_start_matches("minecraft:")).copied().filter(|a| {
            let a = &t.all[*a as usize];
            a.parent.is_none() && a.display.is_some()
        });
        if std::mem::replace(&mut p.adv.tab, new) != new {
            let _ = p.tx.try_send(build_packet(play_cb::SELECT_ADVANCEMENTS_TAB, self.compression(), |w| {
                w.write_bool(new.is_some());
                if let Some(a) = new {
                    id(w, t.all[a as usize].id);
                }
            }));
        }
    }

    /// `AdvancementCommands`
    pub(crate) fn cmd_advancement(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let bad = |rt: &Self, g: &mut TenantInner| {
            rt.cmd_failure(g, src_eid, super::commands::syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
        };
        let [verb @ ("grant" | "revoke"), who, mode, rest @ ..] = a else { return bad(self, g) };
        let t = tree();
        let list: Vec<u16> = match (*mode, rest) {
            ("everything", []) => (0..t.all.len() as u16).collect(),
            ("only", [n, ..]) | ("from" | "until" | "through", [n]) => {
                let Some(at) = t.ids.get(n.trim_start_matches("minecraft:")).copied() else {
                    let n = if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
                    return self.cmd_failure(g, src_eid, Text::tr("advancement.advancementNotFound", vec![Text::lit(n)]));
                };
                let mut l = Vec::new();
                let mut up = t.all[at as usize].parent.filter(|_| matches!(*mode, "until" | "through"));
                while let Some(p) = up {
                    l.push(p);
                    up = t.all[p as usize].parent;
                }
                l.push(at);
                if matches!(*mode, "from" | "through") {
                    let mut i = l.len() - 1;
                    while i < l.len() {
                        l.extend(&t.all[l[i] as usize].children);
                        i += 1;
                    }
                }
                l
            }
            _ => return bad(self, g),
        };
        let Some(targets): Option<Vec<EntityView>> = self.resolve_targets(g, src_eid, src, who, Want::Players, line) else { return };
        let grant = *verb == "grant";
        let key = format!("commands.advancement.{verb}");
        let one = (targets.len() == 1).then(|| targets[0].display_name());
        let many = Text::lit(targets.len().to_string());
        let to = if one.is_some() { "one" } else { "many" };
        let whom = one.unwrap_or(many);
        if let ("only", [_, criterion @ ..]) = (*mode, rest) {
            if !criterion.is_empty() {
                let wanted = criterion.join(" ");
                let Some(c) = t.all[list[0] as usize].criteria.iter().position(|c| c.name == wanted) else {
                    return self.cmd_failure(g, src_eid, Text::tr("commands.advancement.criterionNotFound", vec![name(list[0]), Text::lit(wanted)]));
                };
                let mut n = 0;
                for e in &targets {
                    n += if grant { self.award(g, e.eid, list[0], c as u8) } else { self.revoke(g, e.eid, list[0], c as u8) } as i32;
                }
                let args = vec![Text::lit(wanted), name(list[0]), whom];
                return if n == 0 {
                    self.cmd_failure(g, src_eid, Text::tr(format!("{key}.criterion.to.{to}.failure"), args))
                } else {
                    self.cmd_success(g, src_eid, Text::tr(format!("{key}.criterion.to.{to}.success"), args), true)
                };
            }
        }
        let mut n = 0;
        for e in &targets {
            for a in &list {
                let Some(p) = g.players.get(&e.eid) else { continue };
                if grant {
                    if p.adv.done(*a) {
                        continue;
                    }
                    let left: Vec<u8> = (0..t.all[*a as usize].criteria.len() as u8).filter(|c| !p.adv.has(*a, *c)).collect();
                    left.into_iter().for_each(|c| {
                        self.award(g, e.eid, *a, c);
                    });
                } else {
                    let had: Vec<u8> = p.adv.of(*a).iter().map(|x| x.1).collect();
                    if had.is_empty() {
                        continue;
                    }
                    had.into_iter().for_each(|c| {
                        self.revoke(g, e.eid, *a, c);
                    });
                }
                n += 1;
            }
        }
        let (how, what) = if list.len() == 1 { ("one", name(list[0])) } else { ("many", Text::lit(list.len().to_string())) };
        let args = vec![what, whom];
        if n == 0 {
            self.cmd_failure(g, src_eid, Text::tr(format!("{key}.{how}.to.{to}.failure"), args));
        } else {
            self.cmd_success(g, src_eid, Text::tr(format!("{key}.{how}.to.{to}.success"), args), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_is_whole() {
        let t = tree();
        assert_eq!(t.all.len(), 1520);
        assert_eq!(t.all.iter().filter(|a| a.display.is_some()).count(), 124);
        assert!(t.all.iter().all(|a| !a.criteria.is_empty() && !a.needs.is_empty()));
        assert!(t.items.len() > 500);
    }

    #[test]
    fn progress_survives_saving() {
        let t = tree();
        let a = t.ids["story/mine_stone"];
        let mut p = Progress::default();
        p.got.push((a, 0, 5));
        assert!(p.done(a));
        let q = Progress::load(&p.save(), &["crafting_table".into()]);
        assert!(q.done(a) && q.recipes == ["crafting_table"]);
    }

    #[test]
    fn children_of_a_done_root_show_up() {
        let t = tree();
        let a = t.ids["story/root"];
        let mut p = Progress::default();
        p.got.push((a, 0, 5));
        p.mark_root(a);
        let (new, gone) = p.look_again();
        let names: Vec<_> = new.iter().map(|a| t.all[*a as usize].id).collect();
        assert_eq!(names, ["story/mine_stone", "story/root", "story/upgrade_tools"]);
        assert!(gone.is_empty());
    }
}

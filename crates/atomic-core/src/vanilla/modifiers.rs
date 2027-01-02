//! Loot functions an item modifier is written with in a command, where they need more than the item
//! (`net.minecraft.world.level.storage.loot.functions`).

use super::advancements::item_matches;
use super::args::Source;
use super::cmd_execute::json;
use super::cmd_items::apply_components;
use super::components::canonical;
use super::data_access::Place;
use super::nbt::{Compound, Tag, merge_into, parse_snbt, parse_snbt_compound};
use super::nbt_path::NbtPath;
use super::resolve::lines_with;
use super::traits;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{Inside, ItemStack, item_name};
use atomic_world::loot::{Game, number, whole_number};
use atomic_world::worldgen::random::RandomSource;
use serde_json::Value;

/// What the functions are done with.
pub(super) struct Modifying<'a> {
    /// The functions as they were written, where `own` in their JSON says.
    pub own: Vec<Compound>,
    pub rt: &'a TenantRuntime,
    pub g: &'a TenantInner,
    pub src: &'a Source,
}

/// JSON of a modifier, and its functions as they were written: JSON knows less kinds of numbers and no order, and [`json`]
/// shortens names. Each has its place among them as `own`.
pub(super) fn modifier_json(t: &Tag) -> (Value, Vec<Compound>) {
    let (mut v, mut own) = (json(t), Vec::new());
    keep(t, &mut v, &mut own);
    (v, own)
}

fn keep(t: &Tag, v: &mut Value, own: &mut Vec<Compound>) {
    match (t, v) {
        (Tag::List(l), Value::Array(a)) => l.iter().zip(a).for_each(|(t, v)| keep(t, v, own)),
        (Tag::Compound(c), Value::Object(o)) => {
            for (k, t) in &c.0 {
                if let Some(v) = o.get_mut(k.trim_start_matches("minecraft:")) {
                    keep(t, v, own);
                }
            }
            if c.get("function").is_some() {
                o.insert("own".into(), own.len().into());
                own.push(c.clone());
            }
        }
        _ => {}
    }
}

fn list(t: Option<&Tag>) -> Vec<Tag> {
    match t {
        Some(Tag::List(l)) => l.clone(),
        t => t.and_then(Tag::array).unwrap_or_default(),
    }
}

/// The value of a component that is a compound, or `or` when there is none.
fn current(s: &ItemStack, name: &str, or: &str) -> Compound {
    let c = traits::get(s, name).and_then(|t| t.as_compound().cloned());
    c.unwrap_or_else(|| parse_snbt_compound(or).unwrap_or_default())
}

/// `ItemStack.set`
fn set(s: &mut ItemStack, name: &str, v: Tag) {
    let mut c = Compound::new();
    c.put(name, v);
    let _ = apply_components(s, &c);
}

/// `ListOperation.StandAlone.apply`: a field of a component that is a list.
fn operate(c: &mut Compound, k: &str, f: &Value, new: Vec<Tag>, most: usize) {
    c.put(k, Tag::List(lines_with(list(c.get(k)), new, f, most)));
}

/// `CustomData.set`: an empty one is none.
fn set_custom_data(s: &mut ItemStack, c: Compound) {
    if c.is_empty() { s.remove_component("custom_data") } else { set(s, "custom_data", Tag::Compound(c)) }
}

fn set_attributes(s: &mut ItemStack, f: &'static Value, own: &Compound, r: &mut dyn RandomSource) {
    let mut l = match f["replace"].as_bool().unwrap_or(true) {
        true => Vec::new(),
        false => list(traits::get(s, "attribute_modifiers").as_deref()),
    };
    let full = |t: Option<&Tag>| {
        let n = t.and_then(Tag::as_str).unwrap_or("").to_string();
        if n.contains(':') { n } else { format!("minecraft:{n}") }
    };
    for (v, c) in f["modifiers"].as_array().into_iter().flatten().zip(list(own.get("modifiers"))) {
        let Some(c) = c.as_compound() else { continue };
        let slot = match &v["slot"] {
            Value::Array(l) if !l.is_empty() => &l[r.next_int(l.len() as i32) as usize],
            v => {
                r.next_int(1);
                v
            }
        };
        let (id, attribute) = (full(c.get("id")), full(c.get("attribute")));
        l.retain(|o| o.as_compound().is_none_or(|o| full(o.get("type")) != attribute || full(o.get("id")) != id));
        let mut new = Compound::new();
        new.put("type", Tag::String(attribute));
        new.put("id", Tag::String(id));
        new.put("amount", Tag::Double(number(&v["amount"], r) as f64));
        new.put("operation", Tag::String(v["operation"].as_str().unwrap_or("add_value").into()));
        new.put("slot", Tag::String(slot.as_str().unwrap_or("any").into()));
        l.push(Tag::Compound(new));
    }
    set(s, "attribute_modifiers", Tag::List(l));
}

fn set_custom_model_data(s: &mut ItemStack, f: &'static Value, own: &Compound, r: &mut dyn RandomSource) {
    let mut c = current(s, "custom_model_data", "{}");
    for k in ["floats", "flags", "strings", "colors"] {
        let Some(l) = f[k]["values"].as_array() else { continue };
        let new = match k {
            "floats" => l.iter().map(|v| Tag::Float(number(v, r))).collect(),
            "colors" => l.iter().map(|v| Tag::Int(color(v, r))).collect(),
            _ => list(own.get(k).and_then(Tag::as_compound).and_then(|c| c.get("values"))),
        };
        operate(&mut c, k, &f[k], new, usize::MAX);
    }
    set(s, "custom_model_data", Tag::Compound(c));
}

/// A number, or the parts of a color from 0 to 1.
fn color(v: &'static Value, r: &mut dyn RandomSource) -> i32 {
    let Some(l) = v.as_array() else { return whole_number(v, r) };
    let part = |i: usize| (l.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32 * 255.0).floor() as i32 & 255;
    let all = 255 << 24 | part(0) << 16 | part(1) << 8 | part(2);
    // ConstantValue keeps it as a float.
    all as f32 as i32
}

/// Fields of a function that take the place of those of a component.
fn replace_fields(c: &mut Compound, f: &Compound, fields: &[(&str, &str)]) {
    for (from, to) in fields {
        if let Some(v) = f.get(from) {
            c.put(*to, v.clone());
        }
    }
}

fn toggle_tooltips(s: &mut ItemStack, f: &Compound) {
    let mut c = current(s, "tooltip_display", "{}");
    let mut hidden = list(c.get("hidden_components"));
    let plain = |t: &Tag| t.as_str().unwrap_or("").trim_start_matches("minecraft:").to_string();
    // Decoding copies them once.
    let toggles = f.get("toggles").map(Tag::copied);
    for (k, shown) in toggles.as_ref().and_then(Tag::as_compound).into_iter().flat_map(Compound::java_order) {
        let k = k.trim_start_matches("minecraft:");
        let had = hidden.iter().position(|h| plain(h) == k);
        match (had, shown.as_f64() == Some(0.0)) {
            (None, true) => hidden.push(Tag::String(format!("minecraft:{k}"))),
            (Some(i), false) => {
                hidden.remove(i);
            }
            _ => {}
        }
    }
    c.remove("hidden_components");
    if !hidden.is_empty() {
        c.put("hidden_components", Tag::List(hidden));
    }
    let hides_all = c.get("hide_tooltip").and_then(Tag::as_f64).is_some_and(|v| v != 0.0);
    if c.get("hidden_components").is_none() && !hides_all {
        // What every item has anyway
        return s.remove_component("tooltip_display");
    }
    set(s, "tooltip_display", Tag::Compound(c));
}

impl Modifying<'_> {
    /// A function the way it was written
    fn written(&self, f: &Value) -> Compound {
        f["own"].as_u64().and_then(|i| self.own.get(i as usize)).cloned().unwrap_or_default()
    }

    /// `NbtProvider.get`
    fn source(&self, v: &Value) -> Option<Tag> {
        if v["type"] == "storage" {
            let id = v["source"].as_str()?;
            return Some(Place::Storage(super::brigadier::shown_id(id)).load(self.g));
        }
        let who = if v.is_string() { v } else { &v["target"] };
        let e = self.src.entity.filter(|_| who == "this")?;
        Some(Place::Entity(Box::new(self.g.entity_view(e)?)).load(self.g))
    }

    fn copy_custom_data(&self, s: &mut ItemStack, f: &Value) {
        let Some(from) = self.source(&f["source"]) else { return };
        let own = self.written(f);
        let mut to = None;
        for op in list(own.get("ops")) {
            let word = |k: &str| op.as_compound().and_then(|c| c.get(k)).and_then(Tag::as_str);
            let (Some(a), Some(b)) = (word("source").and_then(NbtPath::parse), word("target").and_then(NbtPath::parse))
            else {
                continue;
            };
            let Ok(found) = a.get(&from) else { continue };
            let found: Vec<Tag> = found.into_iter().map(|t| t.into_owned()).collect();
            let Some(last) = found.last() else { continue };
            let to = to.get_or_insert_with(|| Tag::Compound(current(s, "custom_data", "{}")));
            // What does not fit is left out, like there.
            match word("op") {
                Some("append") => {
                    let _ = b.insert(to, -1, &found);
                }
                Some("merge") => {
                    let found: Vec<Tag> = found.into_iter().filter(|t| t.as_compound().is_some()).collect();
                    let _ = b.merge(to, &found);
                }
                _ => {
                    b.set(to, last);
                }
            }
        }
        if let Some(Tag::Compound(c)) = to {
            set_custom_data(s, c);
        }
    }

    fn fill_player_head(&self, s: &mut ItemStack, f: &Value) {
        let this = self.src.entity.filter(|_| f["entity"] == "this" && item_name(s.item_id) == "player_head");
        let Some(p) = this.and_then(|e| self.g.players.get(&e)) else { return };
        let mut c = Compound::new();
        c.put("name", Tag::String(p.username.clone()));
        c.put("id", super::entity_nbt::uuid_tag(p.uuid));
        let properties = p.properties.iter().map(|(name, value, signature)| {
            let mut c = Compound::new();
            c.put("name", Tag::String(name.clone()));
            c.put("value", Tag::String(value.clone()));
            if let Some(s) = signature {
                c.put("signature", Tag::String(s.clone()));
            }
            Tag::Compound(c)
        });
        let properties: Vec<Tag> = properties.collect();
        if !properties.is_empty() {
            c.put("properties", Tag::List(properties));
        }
        set(s, "profile", Tag::Compound(c));
    }
}

impl Game for Modifying<'_> {
    fn change(&self, s: &mut ItemStack, f: &'static Value, r: &mut dyn RandomSource) {
        const BOOK: &str = "{title:\"\",author:\"\",resolved:1b}";
        let own = || self.written(f);
        match f["function"].as_str().unwrap_or("") {
            "set_name" | "set_lore" => self.rt.set_texts(self.g, self.src.entity, s, f),
            "set_components" => {
                if let Some(c) = own().get("components").and_then(Tag::as_compound) {
                    for (k, v) in &c.0 {
                        set(s, k, v.clone());
                    }
                }
            }
            "copy_custom_data" => self.copy_custom_data(s, f),
            // Players have no name of their own.
            "copy_name" => {
                let named = self.src.entity.filter(|_| f["source"] == "this").and_then(|e| self.g.entity_view(e));
                if let Some(e) = named {
                    match Place::Entity(Box::new(e)).load(self.g).as_compound().and_then(|c| c.get("CustomName")) {
                        Some(n) => set(s, "custom_name", n.clone()),
                        None => set(s, "!custom_name", Tag::Compound(Compound::new())),
                    }
                }
            }
            "fill_player_head" => self.fill_player_head(s, f),
            "set_attributes" => set_attributes(s, f, &own(), r),
            "set_banner_pattern" => {
                let mut l = list(traits::get(s, "banner_patterns").as_deref().filter(|_| f["append"] == true));
                l.extend(list(own().get("patterns")));
                set(s, "banner_patterns", canonical("banner_patterns", Tag::List(l)));
            }
            "set_book_cover" => {
                let mut c = current(s, "written_book_content", BOOK);
                replace_fields(
                    &mut c,
                    &own(),
                    &[("title", "title"), ("author", "author"), ("generation", "generation")],
                );
                set(s, "written_book_content", canonical("written_book_content", Tag::Compound(c)));
            }
            "set_written_book_pages" => {
                let mut c = current(s, "written_book_content", BOOK);
                operate(&mut c, "pages", f, list(own().get("pages")), usize::MAX);
                // `withReplacedPages`
                c.remove("resolved");
                set(s, "written_book_content", canonical("written_book_content", Tag::Compound(c)));
            }
            "set_writable_book_pages" => {
                let mut c = current(s, "writable_book_content", "{}");
                operate(&mut c, "pages", f, list(own().get("pages")), 100);
                set(s, "writable_book_content", canonical("writable_book_content", Tag::Compound(c)));
            }
            "set_custom_data" => {
                let mut c = current(s, "custom_data", "{}");
                // `TagParser.LENIENT_CODEC`
                let new = match own().get("tag") {
                    Some(Tag::String(s)) => parse_snbt(s).ok(),
                    t => t.cloned(),
                };
                if let Some(Tag::Compound(new)) = new {
                    merge_into(&mut c, &new);
                }
                set_custom_data(s, c);
            }
            "set_custom_model_data" => set_custom_model_data(s, f, &own(), r),
            "set_firework_explosion" => {
                let mut c = current(s, "firework_explosion", "{shape:\"small_ball\"}");
                let fields = [
                    ("shape", "shape"),
                    ("colors", "colors"),
                    ("fade_colors", "fade_colors"),
                    ("trail", "has_trail"),
                    ("twinkle", "has_twinkle"),
                ];
                replace_fields(&mut c, &own(), &fields);
                set(s, "firework_explosion", canonical("firework_explosion", Tag::Compound(c)));
            }
            "set_fireworks" => {
                let mut c = current(s, "fireworks", "{}");
                let own = own();
                replace_fields(&mut c, &own, &[("flight_duration", "flight_duration")]);
                if let Some(e) = own.get("explosions").and_then(Tag::as_compound) {
                    operate(&mut c, "explosions", &f["explosions"], list(e.get("values")), 256);
                }
                set(s, "fireworks", canonical("fireworks", Tag::Compound(c)));
            }
            "set_loot_table" => {
                let own = own();
                let mut c = Compound::new();
                c.put(
                    "loot_table",
                    Tag::String(super::brigadier::shown_id(own.get("name").and_then(Tag::as_str).unwrap_or(""))),
                );
                if let Some(seed) = own.get("seed").and_then(Tag::as_f64).filter(|s| *s != 0.0) {
                    let seed = if let Some(Tag::Long(l)) = own.get("seed") { *l } else { seed as i64 };
                    c.put("seed", Tag::Long(seed));
                }
                set(s, "container_loot", Tag::Compound(c));
            }
            "toggle_tooltips" => toggle_tooltips(s, &own()),
            _ => {}
        }
    }

    fn fits(&self, s: &ItemStack, f: &'static Value) -> bool {
        let own = self.written(f);
        let filter = own.get("item_filter").and_then(Tag::as_compound).cloned().unwrap_or_default();
        let mine = super::entity_nbt::item_nbt(s);
        let mine = |k: &str| {
            let k = k.trim_start_matches("minecraft:");
            let own = mine
                .get("components")
                .and_then(Tag::as_compound)
                .and_then(|c| c.get(&format!("minecraft:{k}")))
                .cloned();
            own.or_else(|| traits::get(s, k).map(|t| (*t).clone()))
        };
        let of = |k: &str| filter.get(k).and_then(Tag::as_compound).map(|c| c.0.clone()).unwrap_or_default();
        let exact = of("components").iter().all(|(k, v)| {
            let n = k.trim_start_matches("minecraft:");
            mine(k).is_some_and(|m| m == canonical(n, v.clone()) || traits::same(&m, v))
        });
        let partly = of("predicates").iter().all(|(k, v)| match k.trim_start_matches("minecraft:") {
            "custom_data" => {
                let v = if let Tag::String(s) = v {
                    parse_snbt_compound(s).map(Tag::Compound).unwrap_or_else(|_| v.clone())
                } else {
                    v.clone()
                };
                mine(k).is_some_and(|m| v.matches_partial(&m))
            }
            "damage" => {
                let v = json(v);
                let within = super::advancements::within;
                s.max_damage() > 0
                    && within(&v["damage"], s.damage as f64)
                    && within(&v["durability"], s.max_damage() as f64 - s.damage as f64)
            }
            _ => true,
        });
        let mut rest = f["item_filter"].clone();
        if let Some(o) = rest.as_object_mut() {
            o.remove("components");
        }
        exact && partly && item_matches(&rest, s)
    }

    fn holds(&self, v: &'static Value) -> bool {
        self.rt.predicate(self.g, self.src, v)
    }

    fn contents(&self, s: &ItemStack, component: &str) -> Option<Vec<(u8, ItemStack)>> {
        let of = |l: &[Inside]| l.iter().map(|i| (i.slot, i.item)).collect::<Vec<_>>();
        let l = match component {
            "container" => s.extra().map_or_else(Vec::new, |x| of(&x.container_items)),
            "charged_projectiles" => s.extra().map_or_else(Vec::new, |x| of(&x.charged)),
            "bundle_contents" => super::bundles::inside(s)?.into_iter().map(|s| (0, s)).collect(),
            _ => return None,
        };
        (!l.is_empty()).then_some(l)
    }

    fn set_contents(&self, s: &mut ItemStack, component: &str, mut l: Vec<(u8, ItemStack)>) {
        l.retain(|(_, s)| !s.is_empty());
        match component {
            "container" => {
                s.remove_component("!container");
                s.modify_extra(|x| {
                    x.container_items = l.iter().map(|(slot, item)| Inside { slot: *slot, item: *item }).collect()
                });
            }
            "charged_projectiles" => {
                s.remove_component("!charged_projectiles");
                s.modify_extra(|x| x.charged = l.iter().map(|(_, item)| Inside { slot: 0, item: *item }).collect());
            }
            "bundle_contents" => super::bundles::fill(s, l.into_iter().map(|(_, s)| s)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_keep_how_they_were_written() {
        let t = parse_snbt("[{function:'minecraft:filtered',modifier:{function:set_custom_data,tag:{a:5b,'minecraft:b':'minecraft:c'}}}]").unwrap();
        let (v, own) = modifier_json(&t);
        let inner = &v[0]["modifier"];
        assert_eq!((&v[0]["function"], &inner["function"]), (&"filtered".into(), &"set_custom_data".into()));
        let tag = own[inner["own"].as_u64().unwrap() as usize].get("tag").cloned();
        assert_eq!(tag, parse_snbt("{a:5b,'minecraft:b':'minecraft:c'}").ok());
    }

    #[test]
    fn tooltips_are_hidden_and_shown() {
        let mut s = ItemStack::new(1, 1);
        let mut toggle = |f: &str| {
            toggle_tooltips(&mut s, &parse_snbt_compound(f).unwrap());
            list(current(&s, "tooltip_display", "{}").get("hidden_components"))
                .iter()
                .filter_map(|t| Some(t.as_str()?.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(toggle("{toggles:{lore:false}}"), ["minecraft:lore"]);
        assert_eq!(toggle("{toggles:{'minecraft:lore':false,damage:false}}"), ["minecraft:lore", "minecraft:damage"]);
        assert_eq!(toggle("{toggles:{lore:true}}"), ["minecraft:damage"]);
        assert!(toggle("{toggles:{damage:true}}").is_empty());
        assert!(s.component("tooltip_display").is_none());
    }

    #[test]
    fn colors_come_as_numbers_or_parts() {
        let r = &mut atomic_world::worldgen::random::LegacyRandom::new(1);
        let of = |s: &str| &*Box::leak(Box::new(serde_json::from_str::<Value>(s).unwrap()));
        assert_eq!(color(of("255"), r), 255);
        assert_eq!(color(of("[1.0,0.5,0.0]"), r), 0xFFFF7F00u32 as i32);
    }
}

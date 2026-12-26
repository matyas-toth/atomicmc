//! Recipes: what a crafting grid makes (`CraftingRecipe` and its special cases), and the recipe book
//! (`ServerRecipeBook`, `RecipeDisplay`, `ServerPlaceRecipe`, `/recipe`).
//!
//! One table for the whole process; players only keep the names of the recipes they know.

use super::advancements::item_matches;
use super::components::{DYES, SHAPES};
use super::nbt::{parse_snbt, to_snbt, Compound, Tag};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::write_slot;
use atomic_protocol::types::{build_packet, PacketWriter};
use atomic_world::vdata;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::sync::OnceLock;

pub struct Ingredient {
    tag: Option<&'static str>,
    items: Vec<u16>,
}

impl Ingredient {
    fn new(v: &'static Value) -> Self {
        let id = |s: &str| atomic_data::item_id_by_name(s);
        match v {
            Value::String(s) => match s.strip_prefix('#') {
                Some(t) => Ingredient { tag: Some(t), items: vdata::tag("item", t).into_iter().filter_map(id).collect() },
                None => Ingredient { tag: None, items: id(s).into_iter().collect() },
            },
            v => Ingredient { tag: None, items: v.as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(id).collect() },
        }
    }

    pub fn test(&self, s: &ItemStack) -> bool {
        !s.is_empty() && self.items.contains(&(s.item_id as u16))
    }

    /// `ByteBufCodecs.holderSet`
    fn write(&self, w: &mut PacketWriter) {
        match self.tag {
            Some(t) => {
                w.write_varint(0);
                w.write_str(&format!("minecraft:{t}"));
            }
            None => {
                w.write_varint(self.items.len() as i32 + 1);
                self.items.iter().for_each(|i| w.write_varint(*i as i32));
            }
        }
    }

    /// `Ingredient.display`
    fn display(&self, w: &mut PacketWriter) {
        if let Some(t) = self.tag {
            w.write_varint(4);
            w.write_str(&format!("minecraft:{t}"));
            return;
        }
        w.write_varint(7);
        w.write_varint(self.items.len() as i32);
        for i in &self.items {
            let rest = atomic_data::item_def(*i).crafting_remainder;
            if rest != 0 {
                w.write_varint(6);
            }
            show_item(w, *i);
            if rest != 0 {
                show_stack(w, ItemStack::new(rest as i32, 1));
            }
        }
    }
}

fn show_item(w: &mut PacketWriter, id: u16) {
    w.write_varint(2);
    w.write_varint(id as i32);
}

fn show_stack(w: &mut PacketWriter, s: ItemStack) {
    w.write_varint(3);
    write_slot(w, s);
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Shaped { w: u8, h: u8 },
    Shapeless,
    Transmute,
    Special(&'static str),
    /// Furnace, blast furnace, smoker, campfire
    Cooking(u8),
    Stonecutting,
    Smithing,
    Trim(&'static str),
}

pub struct Recipe {
    pub id: &'static str,
    pub kind: Kind,
    /// What has to be put in, and where: an index into `needs` for each cell.
    pub needs: Vec<Ingredient>,
    cells: Vec<Option<u8>>,
    pub result: ItemStack,
    category: u8,
    group: Option<i32>,
    notify: bool,
    /// Ticks and experience of cooking
    cooking: (i32, f32),
    /// `RecipeDisplayId`
    pub display: Option<i32>,
}

struct Book {
    all: Vec<Recipe>,
    ids: FxHashMap<&'static str, u16>,
    displays: Vec<u16>,
}

fn stack(v: &Value) -> ItemStack {
    if let Some(s) = v.as_str() {
        return item(s, 1);
    }
    let c = parse_snbt(&v.to_string()).ok();
    c.as_ref().and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt).unwrap_or(ItemStack::EMPTY)
}

fn item(name: &str, n: u8) -> ItemStack {
    ItemStack::new(atomic_data::item_id_by_name(name).unwrap_or(0) as i32, n)
}

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() { "air" } else { atomic_data::item_def(s.item_id as u16).name }
}

fn book() -> &'static Book {
    static B: OnceLock<Book> = OnceLock::new();
    B.get_or_init(|| {
        let mut b = Book { all: Vec::new(), ids: Default::default(), displays: Vec::new() };
        let mut groups: Vec<&str> = Vec::new();
        for row in vdata::require("recipes").as_array().expect("recipes") {
            let (id, v) = (row[0].as_str().unwrap_or(""), &row[1]);
            let kind = v["type"].as_str().unwrap_or("");
            let mut needs = Vec::new();
            let mut cells = Vec::new();
            let need = |needs: &mut Vec<Ingredient>, x: &'static Value| {
                needs.push(Ingredient::new(x));
                Some(needs.len() as u8 - 1)
            };
            let ringed = kind == "crafting_special_mapextending";
            let (mut kind, mut result) = (
                match kind {
                    "crafting_shaped" => {
                        let rows: Vec<&str> = v["pattern"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                        // ShapedRecipePattern.shrink
                        let blank = |x: usize| rows.iter().all(|r| r.as_bytes()[x] == b' ');
                        let (mut from, mut to) = (0, rows.first().map_or(0, |r| r.len()));
                        while from < to && blank(from) {
                            from += 1;
                        }
                        while to > from && blank(to - 1) {
                            to -= 1;
                        }
                        let first = rows.iter().position(|r| !r.trim().is_empty()).unwrap_or(0);
                        let last = rows.iter().rposition(|r| !r.trim().is_empty()).unwrap_or(0);
                        let rows: Vec<&str> = rows[first..=last].iter().map(|r| &r[from..to]).collect();
                        for c in rows.iter().flat_map(|r| r.chars()) {
                            let x = &v["key"][c.to_string().as_str()];
                            cells.push(if x.is_null() { None } else { need(&mut needs, x) });
                        }
                        Kind::Shaped { w: rows.first().map_or(0, |r| r.len()) as u8, h: rows.len() as u8 }
                    }
                    "crafting_shapeless" => {
                        v["ingredients"].as_array().into_iter().flatten().for_each(|x| cells.push(need(&mut needs, x)));
                        Kind::Shapeless
                    }
                    "crafting_transmute" => {
                        cells.extend([need(&mut needs, &v["input"]), need(&mut needs, &v["material"])]);
                        Kind::Transmute
                    }
                    "smelting" | "blasting" | "smoking" | "campfire_cooking" => {
                        cells.push(need(&mut needs, &v["ingredient"]));
                        Kind::Cooking(["smelting", "blasting", "smoking", "campfire_cooking"].iter().position(|k| *k == kind).unwrap_or(0) as u8)
                    }
                    "stonecutting" => {
                        cells.push(need(&mut needs, &v["ingredient"]));
                        Kind::Stonecutting
                    }
                    "smithing_transform" | "smithing_trim" => {
                        for k in ["template", "base", "addition"] {
                            let x = &v[k];
                            cells.push(if x.is_null() { None } else { need(&mut needs, x) });
                        }
                        if kind == "smithing_trim" { Kind::Trim(v["pattern"].as_str().unwrap_or("")) } else { Kind::Smithing }
                    }
                    k => Kind::Special(k.trim_start_matches("crafting_special_")),
                },
                stack(&v["result"]),
            );
            if ringed {
                static PAPER: OnceLock<[Value; 2]> = OnceLock::new();
                let [paper, map] = PAPER.get_or_init(|| ["paper".into(), "filled_map".into()]);
                cells = (0..9).map(|i| need(&mut needs, if i == 4 { map } else { paper })).collect();
                (kind, result) = (Kind::Special("mapextending"), item("map", 1));
            }
            let category = match (kind, v["category"].as_str().unwrap_or("misc")) {
                (Kind::Cooking(0), "food") => 4,
                (Kind::Cooking(0), "blocks") => 5,
                (Kind::Cooking(0), _) => 6,
                (Kind::Cooking(1), "blocks") => 7,
                (Kind::Cooking(1), _) => 8,
                (Kind::Cooking(2), _) => 9,
                (Kind::Stonecutting, _) => 10,
                (Kind::Smithing | Kind::Trim(_), _) => 11,
                (Kind::Cooking(_), _) => 12,
                (_, "building") => 0,
                (_, "redstone") => 1,
                (_, "equipment") => 2,
                _ => 3,
            };
            let group = v["group"].as_str().filter(|g| !g.is_empty()).map(|g| {
                groups.iter().position(|x| *x == g).unwrap_or_else(|| {
                    groups.push(g);
                    groups.len() - 1
                }) as i32
            });
            let display = (!matches!(kind, Kind::Special(_)) || ringed).then(|| {
                b.displays.push(b.all.len() as u16);
                b.displays.len() as i32 - 1
            });
            let time = v["cookingtime"].as_i64().map_or(if kind == Kind::Cooking(0) { 200 } else { 100 }, |t| t as i32);
            b.ids.insert(id, b.all.len() as u16);
            b.all.push(Recipe {
                id,
                kind,
                needs,
                cells,
                result,
                category,
                group,
                notify: v["show_notification"].as_bool().unwrap_or(true),
                cooking: (time, v["experience"].as_f64().unwrap_or(0.0) as f32),
                display,
            });
        }
        b
    })
}

/// Ids of all recipes.
pub fn names() -> impl Iterator<Item = &'static str> {
    book().ids.keys().map(|k| &**k)
}

pub fn get(i: u16) -> &'static Recipe {
    &book().all[i as usize]
}

pub fn by_id(name: &str) -> Option<&'static Recipe> {
    let b = book();
    b.ids.get(name).map(|i| &b.all[*i as usize])
}

/// The filled part of a grid (`CraftingInput.ofPositioned`).
struct Input<'a> {
    w: usize,
    h: usize,
    cells: Vec<&'a ItemStack>,
    full: Vec<&'a ItemStack>,
}

impl<'a> Input<'a> {
    fn new(w: usize, h: usize, grid: &'a [ItemStack]) -> Option<Self> {
        let used = |x: usize, y: usize| !grid[y * w + x].is_empty();
        let (xs, ys): (Vec<usize>, Vec<usize>) =
            ((0..w).filter(|x| (0..h).any(|y| used(*x, y))).collect(), (0..h).filter(|y| (0..w).any(|x| used(x, *y))).collect());
        let (x0, x1, y0, y1) = (*xs.first()?, *xs.last()?, *ys.first()?, *ys.last()?);
        let cells: Vec<&ItemStack> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| &grid[y * w + x])).collect();
        let full = cells.iter().copied().filter(|s| !s.is_empty()).collect();
        Some(Input { w: x1 - x0 + 1, h: y1 - y0 + 1, cells, full })
    }

    /// The one item that fits, when every other one is of the second sort.
    fn one_and(&self, one: impl Fn(&ItemStack) -> bool, others: impl Fn(&ItemStack) -> bool) -> Option<(&'a ItemStack, usize)> {
        let mut found = None;
        for s in &self.full {
            if one(s) {
                if found.replace(*s).is_some() {
                    return None;
                }
            } else if !others(s) {
                return None;
            }
        }
        found.filter(|_| self.full.len() > 1).map(|f| (f, self.full.len() - 1))
    }
}

/// Whether every ingredient gets an item of its own; `room` says how often an item may be used.
fn assign(needs: &[Ingredient], items: &[ItemStack], room: &[usize]) -> Option<Vec<usize>> {
    fn place(k: usize, needs: &[Ingredient], items: &[ItemStack], room: &[usize], of: &mut Vec<Option<usize>>, seen: &mut [bool]) -> bool {
        for (i, s) in items.iter().enumerate() {
            if seen[i] || !needs[k].test(s) {
                continue;
            }
            seen[i] = true;
            let users: Vec<usize> = (0..of.len()).filter(|n| of[*n] == Some(i)).collect();
            if users.len() < room[i] {
                of[k] = Some(i);
                return true;
            }
            for u in users {
                if place(u, needs, items, room, of, seen) {
                    of[k] = Some(i);
                    return true;
                }
            }
        }
        false
    }
    let mut of = vec![None; needs.len()];
    for k in 0..needs.len() {
        if !place(k, needs, items, room, &mut of, &mut vec![false; items.len()]) {
            return None;
        }
    }
    of.into_iter().collect()
}

impl Recipe {
    pub fn special(&self) -> bool {
        matches!(self.kind, Kind::Special(_))
    }

    /// `ShapedRecipePattern.matches`, `ShapelessRecipe.matches`
    fn fits(&self, i: &Input) -> bool {
        match self.kind {
            Kind::Shaped { .. } | Kind::Special("mapextending") => {
                let (w, h) = if let Kind::Shaped { w, h } = self.kind { (w as usize, h as usize) } else { (3, 3) };
                let ok = |mirror: bool| {
                    (0..w * h).all(|k| {
                        let (x, y) = (k % w, k / w);
                        let s = i.cells[y * w + if mirror { w - 1 - x } else { x }];
                        match self.cells[k] {
                            Some(n) => self.needs[n as usize].test(s),
                            None => s.is_empty(),
                        }
                    })
                };
                i.full.len() == self.needs.len() && (i.w, i.h) == (w, h) && (ok(false) || ok(true))
            }
            Kind::Shapeless => {
                i.full.len() == self.needs.len() && {
                    let items: Vec<ItemStack> = i.full.iter().map(|s| **s).collect();
                    assign(&self.needs, &items, &vec![1; items.len()]).is_some()
                }
            }
            _ => false,
        }
    }

    /// `matches` and `assemble`
    fn make(&self, i: &Input) -> Option<ItemStack> {
        match self.kind {
            Kind::Shaped { .. } | Kind::Shapeless => self.fits(i).then_some(self.result),
            Kind::Transmute => {
                let [a, b] = i.full[..] else { return None };
                let (input, dye) = if self.needs[0].test(a) { (a, b) } else { (b, a) };
                if !self.needs[0].test(input) || !self.needs[1].test(dye) || input.item_id == self.result.item_id {
                    return None;
                }
                let mut out = *input;
                (out.item_id, out.count) = (self.result.item_id, self.result.count);
                Some(out)
            }
            Kind::Special(k) => self.make_special(k, i),
            _ => None,
        }
    }

    fn make_special(&self, kind: &str, i: &Input) -> Option<ItemStack> {
        let dye = |s: &ItemStack| name(s).strip_suffix("_dye").and_then(|n| DYES.iter().position(|d| *d == n));
        let banner = |s: &ItemStack| name(s).strip_suffix("_banner").and_then(|n| DYES.iter().position(|d| *d == n));
        let patterns = |s: &ItemStack| match s.component("banner_patterns").map(|c| parse_snbt(&c)) {
            Some(Ok(Tag::List(l))) => l,
            _ => Vec::new(),
        };
        let is = |n: &'static str| move |s: &ItemStack| name(s) == n;
        match kind {
            "armordye" => {
                let dyeable = vdata::tag("item", "dyeable");
                let (what, _) = i.one_and(|s| dyeable.contains(&name(s)), |s| dye(s).is_some())?;
                let mut out = *what;
                out.count = 1;
                let dyes: Vec<u8> = i.full.iter().filter_map(|s| dye(s)).map(|d| d as u8).collect();
                out.set_dyed_color(Some(super::villager::mix_dyes(what.dyed_color(), &dyes)));
                Some(out)
            }
            "bannerduplicate" => {
                let [a, b] = i.full[..] else { return None };
                let (x, y) = (patterns(a).len(), patterns(b).len());
                if banner(a).is_none() || banner(a) != banner(b) || x > 6 || y > 6 || (x == 0) == (y == 0) {
                    return None;
                }
                let mut out = *if x > 0 { a } else { b };
                out.count = 1;
                Some(out)
            }
            "bookcloning" => {
                let written = |s: &ItemStack| s.component("written_book_content").is_some();
                let targets = vdata::tag("item", "book_cloning_target");
                let (book, n) = i.one_and(written, |s| targets.contains(&name(s)))?;
                let Ok(Tag::Compound(mut c)) = parse_snbt(&book.component("written_book_content")?) else { return None };
                let age = c.get("generation").and_then(Tag::as_f64).unwrap_or(0.0) as i32;
                if age >= 2 {
                    return None;
                }
                c.put("generation", Tag::Int(age + 1));
                let mut out = *book;
                out.count = n as u8;
                out.set_component("written_book_content", &to_snbt(&Tag::Compound(c)));
                Some(out)
            }
            "firework_rocket" => {
                let (_, _) = i.one_and(is("paper"), |s| matches!(name(s), "gunpowder" | "firework_star"))?;
                let powder = i.full.iter().filter(|s| name(s) == "gunpowder").count();
                if !(1..=3).contains(&powder) {
                    return None;
                }
                let stars: Vec<Tag> = i.full.iter().filter_map(|s| s.component("firework_explosion")).filter_map(|c| parse_snbt(&c).ok()).collect();
                let mut c = Compound::new();
                if !stars.is_empty() {
                    c.put("explosions", Tag::List(stars));
                }
                c.put("flight_duration", Tag::Byte(powder as i8));
                let mut out = item("firework_rocket", 3);
                out.set_component("fireworks", &to_snbt(&Tag::Compound(c)));
                Some(out)
            }
            "firework_star" => {
                let shape = |s: &ItemStack| match name(s) {
                    "fire_charge" => Some("large_ball"),
                    "feather" => Some("burst"),
                    "gold_nugget" => Some("star"),
                    "skeleton_skull" | "wither_skeleton_skull" | "creeper_head" | "player_head" | "dragon_head" | "zombie_head" | "piglin_head" => Some("creeper"),
                    _ => None,
                };
                let count = |f: &dyn Fn(&ItemStack) -> bool| i.full.iter().filter(|s| f(s)).count();
                let (twinkle, trail) = (count(&is("glowstone_dust")), count(&is("diamond")));
                let shapes: Vec<&str> = i.full.iter().filter_map(|s| shape(s)).collect();
                let colors: Vec<i32> = i.full.iter().filter_map(|s| dye(s)).map(|d| FIREWORK_COLORS[d]).collect();
                let known = count(&is("gunpowder")) + twinkle + trail + shapes.len() + colors.len();
                if count(&is("gunpowder")) != 1 || twinkle > 1 || trail > 1 || shapes.len() > 1 || colors.is_empty() || known != i.full.len() {
                    return None;
                }
                let mut c = Compound::new();
                c.put("shape", Tag::String(shapes.first().copied().unwrap_or(SHAPES[0]).into()));
                c.put("colors", Tag::IntArray(colors));
                for (k, n) in [("has_trail", trail), ("has_twinkle", twinkle)] {
                    if n > 0 {
                        c.put(k, Tag::Byte(1));
                    }
                }
                let mut out = item("firework_star", 1);
                out.set_component("firework_explosion", &to_snbt(&Tag::Compound(c)));
                Some(out)
            }
            "firework_star_fade" => {
                let (star, _) = i.one_and(is("firework_star"), |s| dye(s).is_some())?;
                let mut c = match star.component("firework_explosion").map(|c| parse_snbt(&c)) {
                    Some(Ok(Tag::Compound(c))) => c,
                    _ => Compound(vec![("shape".into(), Tag::String(SHAPES[0].into()))], 0),
                };
                c.put("fade_colors", Tag::IntArray(i.full.iter().filter_map(|s| dye(s)).map(|d| FIREWORK_COLORS[d]).collect()));
                let mut out = *star;
                out.count = 1;
                out.set_component("firework_explosion", &to_snbt(&Tag::Compound(c)));
                Some(out)
            }
            "mapextending" => {
                let map = i.full.get(4).filter(|s| i.full.len() == 9 && name(s) == "filled_map")?;
                if i.full.iter().filter(|s| name(s) == "paper").count() != 8 {
                    return None;
                }
                let mut out = **map;
                out.count = 1;
                out.set_component("map_post_processing", "1");
                Some(out)
            }
            "mapcloning" => {
                let (map, n) = i.one_and(|s| s.component("map_id").is_some(), is("map"))?;
                let mut out = *map;
                out.count = n as u8 + 1;
                Some(out)
            }
            "repairitem" => {
                let [a, b] = i.full[..] else { return None };
                if a.item_id != b.item_id || a.count != 1 || b.count != 1 || a.max_damage() == 0 || a.component("max_damage").is_some() {
                    return None;
                }
                let max = a.max_damage() as i32;
                let left = (max - a.damage as i32) + (max - b.damage as i32) + max * 5 / 100;
                let mut out = ItemStack::new(a.item_id, 1);
                out.damage = (max - left).max(0) as u16;
                for e in atomic_world::loot::enchantment_tag("curse") {
                    let l = a.enchant_level(e).max(b.enchant_level(e));
                    if l > 0 {
                        out.set_enchant(e, l);
                    }
                }
                Some(out)
            }
            "shielddecoration" => {
                let [a, b] = i.full[..] else { return None };
                let (flag, shield) = if banner(a).is_some() { (a, b) } else { (b, a) };
                let color = banner(flag)?;
                if name(shield) != "shield" || !patterns(shield).is_empty() {
                    return None;
                }
                let mut out = *shield;
                if let Some(p) = flag.component("banner_patterns") {
                    out.set_component("banner_patterns", &p);
                }
                out.set_component("base_color", &format!("\"{}\"", DYES[color]));
                Some(out)
            }
            "tippedarrow" => {
                if i.full.len() != 9 || (0..9).any(|k| name(i.cells[k]) != if k == 4 { "lingering_potion" } else { "arrow" }) {
                    return None;
                }
                let mut out = item("tipped_arrow", 8);
                out.set_potion(i.cells[4].potion());
                if let Some(c) = i.cells[4].component("potion_contents") {
                    out.set_component("potion_contents", &c);
                }
                Some(out)
            }
            "crafting_decorated_pot" => {
                let sherds = vdata::tag("item", "decorated_pot_ingredients");
                if (i.w, i.h) != (3, 3) || i.full.len() != 4 || [1, 3, 5, 7].iter().any(|k| !sherds.contains(&name(i.cells[*k]))) {
                    return None;
                }
                let sides = [1, 3, 5, 7].map(|k| name(i.cells[k]));
                let mut out = item("decorated_pot", 1);
                if sides.iter().any(|s| *s != "brick") {
                    out.set_component("pot_decorations", &format!("[{}]", sides.map(|s| format!("\"minecraft:{s}\"")).join(",")));
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// `RecipeDisplay.STREAM_CODEC`
    fn write_display(&self, w: &mut PacketWriter) {
        let station = |w: &mut PacketWriter, n: &str| show_item(w, atomic_data::item_id_by_name(n).unwrap_or(0));
        let need = |w: &mut PacketWriter, c: Option<u8>| match c {
            Some(n) => self.needs[n as usize].display(w),
            None => w.write_varint(0),
        };
        match self.kind {
            Kind::Shaped { .. } | Kind::Special(_) => {
                let (x, y) = if let Kind::Shaped { w, h } = self.kind { (w, h) } else { (3, 3) };
                w.write_varint(1);
                w.write_varint(x as i32);
                w.write_varint(y as i32);
                w.write_varint(self.cells.len() as i32);
                self.cells.iter().for_each(|c| need(w, *c));
                show_stack(w, self.result);
                station(w, "crafting_table");
            }
            Kind::Shapeless | Kind::Transmute => {
                w.write_varint(0);
                w.write_varint(self.needs.len() as i32);
                self.needs.iter().for_each(|n| n.display(w));
                show_stack(w, self.result);
                station(w, "crafting_table");
            }
            Kind::Cooking(k) => {
                w.write_varint(2);
                self.needs[0].display(w);
                w.write_varint(1);
                show_stack(w, self.result);
                station(w, ["furnace", "blast_furnace", "smoker", "campfire"][k as usize]);
                w.write_varint(self.cooking.0);
                w.write_f32(self.cooking.1);
            }
            Kind::Stonecutting => {
                w.write_varint(3);
                self.needs[0].display(w);
                show_stack(w, self.result);
                station(w, "stonecutter");
            }
            Kind::Smithing | Kind::Trim(_) => {
                w.write_varint(4);
                self.cells.iter().for_each(|c| need(w, *c));
                if let Kind::Trim(pattern) = self.kind {
                    w.write_varint(5);
                    need(w, self.cells[1]);
                    need(w, self.cells[2]);
                    w.write_varint(atomic_protocol::shared::registry_index("trim_pattern", pattern).unwrap_or(0) + 1);
                } else {
                    show_stack(w, self.result);
                }
                station(w, "smithing_table");
            }
        }
    }

    /// `RecipeDisplayEntry.STREAM_CODEC`
    fn write_entry(&self, w: &mut PacketWriter) {
        w.write_varint(self.display.unwrap_or(0));
        self.write_display(w);
        w.write_varint(self.group.map_or(0, |g| g + 1));
        w.write_varint(self.category as i32);
        w.write_bool(!self.special());
        if !self.special() {
            w.write_varint(self.needs.len() as i32);
            self.needs.iter().for_each(|n| n.write(w));
        }
    }
}

/// `DyeColor.getFireworkColor`
const FIREWORK_COLORS: [i32; 16] = [
    15790320, 15435844, 12801229, 6719955, 14602026, 4312372, 14188952, 4408131, 11250603, 2651799, 8073150, 2437522, 5320730, 3887386, 11743532,
    1973019,
];

/// What a grid makes, and by which recipe.
pub fn craft(w: usize, h: usize, grid: &[ItemStack]) -> Option<(u16, ItemStack)> {
    let i = Input::new(w, h, grid)?;
    // Of several that match the last one counts.
    book().all.iter().enumerate().rev().find_map(|(k, r)| r.make(&i).filter(|s| !s.is_empty()).map(|s| (k as u16, s)))
}

/// The cooking recipe a kind of furnace has for an item.
pub fn cooked(station: u8, input: u16) -> Option<u16> {
    let ok = |r: &Recipe| r.kind == Kind::Cooking(station) && r.needs[0].items.contains(&input);
    book().all.iter().rposition(ok).map(|i| i as u16)
}

/// The recipe behind a stonecutter's or smithing table's result.
pub fn shaped_by(input: &[ItemStack], out: &ItemStack) -> Option<u16> {
    let ok = |r: &Recipe| match r.kind {
        Kind::Stonecutting => input.len() == 1 && r.needs[0].test(&input[0]) && r.result.item_id == out.item_id,
        Kind::Smithing => input.len() == 3 && r.needs.iter().zip(input).all(|(n, s)| n.test(s)) && r.result.item_id == out.item_id,
        Kind::Trim(_) => input.len() == 3 && r.needs.iter().zip(input).all(|(n, s)| n.test(s)),
        _ => false,
    };
    book().all.iter().rposition(ok).map(|i| i as u16)
}

/// `getRemainingItems`: what stays behind in each cell.
fn remainder(recipe: u16, s: &ItemStack, first_book: &mut bool) -> Option<ItemStack> {
    if s.is_empty() {
        return None;
    }
    let rest = atomic_data::item_def(s.item_id as u16).crafting_remainder;
    if rest != 0 {
        return Some(ItemStack::new(rest as i32, 1));
    }
    let keep = match get(recipe).kind {
        Kind::Special("bannerduplicate") => s.component("banner_patterns").is_some_and(|p| p != "[]"),
        Kind::Special("bookcloning") => s.component("written_book_content").is_some() && std::mem::replace(first_book, false),
        _ => false,
    };
    keep.then(|| ItemStack { count: 1, ..*s })
}

/// `ResultSlot.onTake`: use up a grid; what does not fit back into its cell is returned.
pub fn use_up(recipe: u16, grid: &mut [ItemStack]) -> Vec<ItemStack> {
    let mut out = Vec::new();
    let mut first = true;
    for s in grid.iter_mut().filter(|s| !s.is_empty()) {
        let rest = remainder(recipe, s, &mut first);
        s.count -= 1;
        if s.count == 0 {
            *s = rest.unwrap_or(ItemStack::EMPTY);
        } else if let Some(r) = rest {
            if s.can_stack_with(&r) {
                s.count += r.count;
            } else {
                out.push(r);
            }
        }
    }
    out
}

/// Packs what recipe-book packets say about recipes.
fn add_packet(l: &[(u16, bool, bool)], replace: bool, comp: Option<usize>) -> bytes::Bytes {
    build_packet(play_cb::RECIPE_BOOK_ADD, comp, |w| {
        w.write_varint(l.len() as i32);
        for (r, notify, highlight) in l {
            get(*r).write_entry(w);
            w.write_u8(*notify as u8 | (*highlight as u8) << 1);
        }
        w.write_bool(replace);
    })
}

/// Item stacks recipes may take from an inventory (`Inventory.isUsableForCrafting`).
fn usable(s: &ItemStack) -> bool {
    !s.is_empty() && s.damage == 0 && !s.has_enchantments() && s.custom_name().is_none()
}

impl TenantRuntime {
    /// `ServerRecipeBook.addRecipes`
    pub(crate) fn award_recipes(&self, g: &mut TenantInner, eid: i32, names: &[&str]) -> usize {
        let b = book();
        let mut new = Vec::new();
        let Some(p) = g.players.get_mut(&eid) else { return 0 };
        for n in names {
            let Some(k) = b.ids.get(n) else { continue };
            let id = &b.all[*k as usize].id;
            if b.all[*k as usize].special() {
                continue;
            }
            if let Err(i) = p.adv.recipes.binary_search(id) {
                p.adv.recipes.insert(i, id);
                p.adv.fresh.push(*id);
                new.push(*k);
            }
        }
        if new.is_empty() {
            return 0;
        }
        g.survival_dirty = true;
        let l: Vec<_> = new.iter().map(|k| (*k, get(*k).notify, true)).collect();
        for k in &new {
            let id = get(*k).id;
            self.criterion(g, eid, "recipe_unlocked", &|_, w, _| w["recipe"].as_str() == Some(id));
        }
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(add_packet(&l, false, self.compression()));
        }
        new.len()
    }

    /// `ServerRecipeBook.removeRecipes`
    fn forget_recipes(&self, g: &mut TenantInner, eid: i32, names: &[&'static str]) -> usize {
        let Some(p) = g.players.get_mut(&eid) else { return 0 };
        let mut gone = Vec::new();
        for n in names {
            if let Ok(i) = p.adv.recipes.binary_search(n) {
                p.adv.recipes.remove(i);
                p.adv.fresh.retain(|f| f != n);
                gone.extend(by_id(n).and_then(|r| r.display));
            }
        }
        if !gone.is_empty() {
            let _ = p.tx.try_send(build_packet(play_cb::RECIPE_BOOK_REMOVE, self.compression(), |w| {
                w.write_varint(gone.len() as i32);
                gone.iter().for_each(|d| w.write_varint(*d));
            }));
            g.survival_dirty = true;
        }
        gone.len()
    }

    /// `ServerRecipeBook.sendInitialRecipeBook`
    pub(crate) fn recipe_book(&self, p: &crate::tenant::ConnectedPlayer) -> [bytes::Bytes; 2] {
        let comp = self.compression();
        let ids = &book().ids;
        let l: Vec<_> = p.adv.recipes.iter().filter_map(|r| Some((*ids.get(r)?, false, p.adv.fresh.contains(r)))).collect();
        let settings = build_packet(play_cb::RECIPE_BOOK_SETTINGS, comp, |w| (0..8).for_each(|i| w.write_bool(p.adv.book >> i & 1 != 0)));
        [settings, add_packet(&l, true, comp)]
    }

    /// `RecipeCraftingHolder.awardUsedRecipes`: something was made from these.
    pub(crate) fn crafted(&self, g: &mut TenantInner, eid: i32, recipe: u16, from: &[ItemStack]) {
        let r = get(recipe);
        self.criterion(g, eid, "recipe_crafted", &|_, w, _| {
            let mut left: Vec<&ItemStack> = from.iter().collect();
            w["recipe_id"].as_str() == Some(r.id)
                && w["ingredients"].as_array().into_iter().flatten().all(|v| match left.iter().position(|s| item_matches(v, s)) {
                    Some(i) => {
                        left.remove(i);
                        true
                    }
                    None => false,
                })
        });
        if !r.special() {
            self.award_recipes(g, eid, &[r.id]);
        }
    }

    pub fn handle_recipe_settings(&self, eid: i32, kind: i32, open: bool, filtering: bool) {
        let mut g = self.inner.lock();
        if let Some(p) = g.players.get_mut(&eid).filter(|_| (0..4).contains(&kind)) {
            p.adv.book = p.adv.book & !(3 << (kind * 2)) | (open as u8 | (filtering as u8) << 1) << (kind * 2);
        }
    }

    pub fn handle_recipe_seen(&self, eid: i32, display: i32) {
        let mut g = self.inner.lock();
        let Some(r) = book().displays.get(display as usize).map(|i| get(*i)) else { return };
        if let Some(p) = g.players.get_mut(&eid) {
            p.adv.fresh.retain(|f| *f != r.id);
        }
    }

    /// The packet with the ghost of a recipe that cannot be laid out.
    pub(crate) fn ghost_recipe(&self, window: i32, r: &Recipe) -> bytes::Bytes {
        build_packet(play_cb::PLACE_GHOST_RECIPE, self.compression(), |w| {
            w.write_varint(window);
            r.write_display(w);
        })
    }

    /// `RecipeCommand`
    pub(crate) fn cmd_recipe(&self, g: &mut TenantInner, eid: i32, src: &super::args::Source, line: &str, a: &[&str]) {
        use atomic_protocol::text::Text;
        let [verb @ ("give" | "take"), who, what] = a else {
            return self.cmd_failure(g, eid, super::commands::syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
        };
        let l: Vec<&'static str> = if *what == "*" {
            book().all.iter().map(|r| r.id).collect()
        } else {
            match by_id(what.trim_start_matches("minecraft:")) {
                Some(r) => vec![r.id],
                None => {
                    let n = if what.contains(':') { what.to_string() } else { format!("minecraft:{what}") };
                    return self.cmd_failure(g, eid, Text::tr("recipe.notFound", vec![Text::lit(n)]));
                }
            }
        };
        let Some(targets) = self.resolve_targets(g, eid, src, who, super::cmd_entity::Want::Players, line) else { return };
        let mut n = 0;
        for t in &targets {
            n += if *verb == "give" { self.award_recipes(g, t.eid, &l) } else { self.forget_recipes(g, t.eid, &l) };
        }
        if n == 0 {
            return self.cmd_failure(g, eid, Text::tr(format!("commands.recipe.{verb}.failed"), vec![]));
        }
        let count = Text::lit(l.len().to_string());
        let (to, whom) = if targets.len() == 1 { ("single", targets[0].display_name()) } else { ("multiple", Text::lit(targets.len().to_string())) };
        self.cmd_success(g, eid, Text::tr(format!("commands.recipe.{verb}.success.{to}"), vec![count, whom]), true);
    }
}

/// `ServerPlaceRecipe`: lay a recipe out in the `grid` (of `w` by `h` cells), taking from the 36
/// slots of an inventory. False when there is not enough: then only a ghost of it is shown.
pub fn lay_out(r: &Recipe, w: usize, h: usize, grid: &mut [ItemStack], inv: &mut [ItemStack], all: bool, creative: bool) -> Option<bool> {
    let clear = |grid: &mut [ItemStack], inv: &mut [ItemStack]| {
        for s in grid.iter_mut() {
            put_back(inv, std::mem::replace(s, ItemStack::EMPTY));
        }
    };
    if !creative {
        // testClearGrid: whatever lies there has to fit into the inventory.
        let mut try_inv = inv.to_vec();
        if grid.iter().any(|s| !put_back(&mut try_inv, *s).is_empty()) {
            return None;
        }
    }
    let mut kinds: Vec<(ItemStack, usize)> = Vec::new();
    for s in inv.iter().chain(grid.iter()).filter(|s| usable(s)) {
        match kinds.iter_mut().find(|k| k.0.item_id == s.item_id) {
            Some(k) => k.1 += s.count as usize,
            None => kinds.push((*s, s.count as usize)),
        }
    }
    let items: Vec<ItemStack> = kinds.iter().map(|k| k.0).collect();
    let pick = |n: usize| assign(&r.needs, &items, &kinds.iter().map(|k| k.1 / n.max(1)).collect::<Vec<_>>());
    if pick(1).is_none() {
        clear(grid, inv);
        return Some(false);
    }
    let most = (1..=kinds.iter().map(|k| k.1).max().unwrap_or(1)).rev().find(|n| pick(*n).is_some()).unwrap_or(1);
    let matches = Input::new(w, h, grid).is_some_and(|i| match r.kind {
        Kind::Transmute => r.needs[0].test(i.cells[0]),
        Kind::Cooking(_) => r.needs[0].test(i.cells[0]),
        _ => r.fits(&i),
    });
    let full = |s: &ItemStack| !s.is_empty() && most.min(s.max_stack_size() as usize) < s.count as usize + 1;
    if matches && grid.iter().any(full) {
        return Some(true);
    }
    let mut n = match (all, matches) {
        (true, _) => most,
        (_, true) => grid.iter().filter(|s| !s.is_empty()).map(|s| s.count as usize + 1).min().unwrap_or(1),
        _ => 1,
    };
    let of = pick(n)?;
    n = of.iter().map(|i| items[*i].max_stack_size() as usize).fold(n, usize::min);
    let of = pick(n)?;
    clear(grid, inv);
    for (cell, need) in cells_of(r, w, h) {
        let want = items[of[need as usize]].item_id;
        let mut left = n;
        while left > 0 {
            let to = grid[cell];
            let Some(from) = inv.iter().position(|s| usable(s) && s.item_id == want && (to.is_empty() || s.can_stack_with(&to))) else { break };
            let take = left.min(inv[from].count as usize);
            let moved = ItemStack { count: take as u8, ..inv[from] };
            inv[from].count -= take as u8;
            if inv[from].count == 0 {
                inv[from] = ItemStack::EMPTY;
            }
            if to.is_empty() {
                grid[cell] = moved;
            } else {
                grid[cell].count += take as u8;
            }
            left -= take;
        }
    }
    Some(true)
}

/// `Inventory.placeItemBackInInventory`; what is left over.
fn put_back(inv: &mut [ItemStack], mut s: ItemStack) -> ItemStack {
    while !s.is_empty() {
        let fits = |x: &ItemStack| !x.is_empty() && x.can_stack_with(&s) && x.count < x.max_stack_size();
        let Some(i) = inv.iter().position(fits).or_else(|| inv.iter().position(ItemStack::is_empty)) else { return s };
        let room = if inv[i].is_empty() { s.max_stack_size() } else { inv[i].max_stack_size() - inv[i].count };
        let n = room.min(s.count);
        inv[i] = ItemStack { count: if inv[i].is_empty() { n } else { inv[i].count + n }, ..s };
        s.count -= n;
        if s.count == 0 {
            s = ItemStack::EMPTY;
        }
    }
    s
}

/// `PlaceRecipeHelper.placeRecipe`: grid cells and the ingredient that goes there.
fn cells_of(r: &Recipe, gw: usize, gh: usize) -> Vec<(usize, u8)> {
    let (w, h) = if let Kind::Shaped { w, h } = r.kind { (w as usize, h as usize) } else { (gw, gh) };
    let mut it = r.cells.iter();
    let mut out = Vec::new();
    let (mut i, mut y) = (0, 0);
    let off = |g: usize, n: usize| ((g as f32 / 2.0 - n as f32 / 2.0).floor().max(0.0) as usize, (n as f32) < g as f32 / 2.0);
    while y < gh {
        let (top, small) = off(gh, h);
        if small && top > y {
            i += gw;
            y += 1;
        }
        for x in 0..gw {
            if it.len() == 0 {
                return out;
            }
            let (left, small) = off(gw, w);
            let (end, inside) = if small { (left + w, left <= x && x < left + w) } else { (w, x < w) };
            if inside {
                if let Some(Some(n)) = it.next() {
                    out.push((i, *n));
                }
            } else if end == x {
                i += gw - x;
                break;
            }
            i += 1;
        }
        y += 1;
    }
    out
}

/// The recipe behind a `RecipeDisplayId`.
pub fn displayed(id: i32) -> Option<&'static Recipe> {
    book().displays.get(usize::try_from(id).ok()?).map(|i| get(*i))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(rows: &[&str], key: &[(char, &str)]) -> Vec<ItemStack> {
        let of = |c: char| key.iter().find(|k| k.0 == c).map_or(ItemStack::EMPTY, |k| item(k.1, 1));
        rows.iter().flat_map(|r| r.chars()).map(of).collect()
    }

    fn made(rows: &[&str], key: &[(char, &str)]) -> Option<&'static str> {
        let g = grid(rows, key);
        let i = Input::new(3, 3, &g)?;
        book().all.iter().rev().find(|r| r.fits(&i)).map(|r| r.id)
    }

    #[test]
    fn shapes_match_anywhere_and_mirrored() {
        let k = [('#', "oak_planks"), ('|', "stick"), ('i', "iron_ingot")];
        assert_eq!(made(&["ii ", "i| ", " | "], &k), Some("iron_axe"));
        assert_eq!(made(&[" ii", " |i", " | "], &k), Some("iron_axe"));
        assert_eq!(made(&["   ", " # ", " # "], &k), Some("stick"));
        assert_eq!(made(&["#  ", "   ", " # "], &k), None);
    }

    #[test]
    fn every_recipe_is_read() {
        let b = book();
        assert!(b.all.len() > 1300);
        for r in &b.all {
            assert!(r.needs.iter().all(|n| !n.items.is_empty()), "{}", r.id);
            assert!(matches!(r.kind, Kind::Special(_) | Kind::Trim(_)) || !r.result.is_empty(), "{}", r.id);
            if r.display.is_some() {
                r.write_entry(&mut PacketWriter::new());
            }
        }
    }

    #[test]
    fn laying_out_takes_from_the_inventory() {
        let mut inv = vec![ItemStack::EMPTY; 36];
        inv[3] = item("oak_planks", 5);
        inv[9] = item("birch_planks", 1);
        let mut cells = vec![ItemStack::EMPTY; 9];
        let r = by_id("stick").unwrap();
        assert_eq!(lay_out(r, 3, 3, &mut cells, &mut inv, false, false), Some(true));
        assert_eq!(cells.iter().filter(|s| !s.is_empty()).count(), 2);
        // Once more adds to it
        assert_eq!(lay_out(r, 3, 3, &mut cells, &mut inv, false, false), Some(true));
        assert!(cells.iter().filter(|s| !s.is_empty()).all(|s| s.count == 2));
        assert_eq!(lay_out(by_id("furnace").unwrap(), 3, 3, &mut cells, &mut inv, false, false), Some(false));
        assert!(cells.iter().all(ItemStack::is_empty));
    }
}

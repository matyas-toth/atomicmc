//! Item components on the wire: the stream codecs of `DataComponents`, for the components a stack
//! keeps as text (see `ItemExtra::components`).

use super::nbt::{parse_snbt, Compound, Tag};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::write_slot;
use atomic_protocol::shared::registry_index;
use atomic_protocol::types::PacketWriter;

pub const DYES: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red",
    "black",
];
pub const SHAPES: [&str; 5] = ["small_ball", "large_ball", "star", "creeper", "burst"];
pub(super) const ANIMATIONS: [&str; 11] = ["none", "eat", "drink", "block", "bow", "spear", "crossbow", "spyglass", "toot_horn", "brush", "bundle"];
pub(super) const SLOT_GROUPS: [&str; 11] = ["any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor", "body", "saddle"];
pub(super) const SLOTS: [&str; 8] = ["mainhand", "feet", "legs", "chest", "head", "offhand", "body", "saddle"];
/// Kinds of tropical fish with their packed ids (`TropicalFish.Pattern`).
pub const FISH: [(&str, i32); 12] = [
    ("kob", 0),
    ("sunstreak", 256),
    ("snooper", 512),
    ("dasher", 768),
    ("brinely", 1024),
    ("spotty", 1280),
    ("flopper", 1),
    ("stripey", 257),
    ("glitter", 513),
    ("blockfish", 769),
    ("betty", 1025),
    ("clayfish", 1281),
];

/// Components whose encoded form is cached and handed out as a copy (`cacheEncoding`).
const CACHED: &str = " custom_name item_name item_model lore enchantments can_place_on can_break attribute_modifiers tooltip_display food consumable \
    use_remainder use_cooldown damage_resistant tool weapon enchantable equippable repairable tooltip_style death_protection blocks_attacks \
    stored_enchantments map_decorations charged_projectiles bundle_contents potion_contents potion_duration_scale suspicious_stew_effects \
    writable_book_content written_book_content trim debug_stick_state instrument provides_trim_material provides_banner_patterns recipes \
    lodestone_tracker firework_explosion fireworks profile banner_patterns pot_decorations container block_state bees break_sound ";

/// Runs `f`, which makes a value with items or components in it neat, unless that is going on for some around it already: what
/// stands further in stays as it is.
pub(super) fn inside<T>(f: impl FnOnce() -> T) -> Option<T> {
    const MOST: u8 = 2;
    thread_local!(static AROUND: std::cell::Cell<u8> = const { std::cell::Cell::new(0) });
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            AROUND.set(AROUND.get() - 1);
        }
    }
    if AROUND.get() >= MOST {
        return None;
    }
    AROUND.set(AROUND.get() + 1);
    let _leave = Leave;
    Some(f())
}

/// The value as its codec writes it: defaults left out, ids in full, fields in their order.
pub fn canonical(name: &str, t: Tag) -> Tag {
    let ns = |t: Option<&Tag>| t.and_then(Tag::as_str).map(|s| Tag::String(full(s)));
    let numbers = |t: Option<&Tag>| Some(list(t)).filter(|l| !l.is_empty()).map(|l| Tag::List(l.iter().map(|v| Tag::Int(num(Some(v), 0.0) as i32)).collect()));
    let yes = |t: Option<&Tag>| flag(t, false).then_some(Tag::Byte(1));
    let fields = |l: Vec<(&str, Option<Tag>)>| {
        let mut c = Compound::new();
        for (k, v) in l {
            if let Some(v) = v {
                c.put(k, v);
            }
        }
        Tag::Compound(c)
    };
    let raw = |t: &Tag| match t {
        Tag::Compound(c) if c.get("raw").is_some() => t.clone(),
        t => fields(vec![("raw", Some(t.clone()))]),
    };
    let none = Compound::new();
    let c = t.as_compound().unwrap_or(&none);
    let out = match name {
        "banner_patterns" => Tag::List(
            list(Some(&t))
                .iter()
                .filter_map(Tag::as_compound)
                .map(|l| fields(vec![("pattern", ns(l.get("pattern"))), ("color", l.get("color").cloned())]))
                .collect(),
        ),
        "firework_explosion" => fields(vec![
            ("shape", c.get("shape").cloned()),
            ("colors", numbers(c.get("colors"))),
            ("fade_colors", numbers(c.get("fade_colors"))),
            ("has_trail", yes(c.get("has_trail"))),
            ("has_twinkle", yes(c.get("has_twinkle"))),
        ]),
        "fireworks" => fields(vec![
            ("flight_duration", c.get("flight_duration").map(|v| Tag::Byte(num(Some(v), 0.0) as i8)).filter(|v| *v != Tag::Byte(0))),
            (
                "explosions",
                c.get("explosions").map(|l| Tag::List(list(Some(l)).into_iter().map(|e| canonical("firework_explosion", e)).collect())),
            ),
        ]),
        "written_book_content" => fields(vec![
            ("title", c.get("title").map(raw)),
            ("author", c.get("author").cloned()),
            ("generation", c.get("generation").cloned().filter(|g| num(Some(g), 0.0) != 0.0)),
            ("pages", Some(list(c.get("pages"))).filter(|l| !l.is_empty()).map(|l| Tag::List(l.iter().map(raw).collect()))),
            ("resolved", yes(c.get("resolved"))),
        ]),
        "writable_book_content" => fields(vec![("pages", Some(Tag::List(list(c.get("pages")).iter().map(raw).collect())))]),
        "potion_contents" => fields(vec![
            ("potion", ns(c.get("potion").or(t.as_str().and(Some(&t))))),
            ("custom_color", c.get("custom_color").map(|v| Tag::Int(num(Some(v), 0.0) as i32))),
            ("custom_effects", Some(super::clouds::own_effects(c)).filter(|l| !l.is_empty()).map(|l| super::entity_state::effects_list(&l))),
            ("custom_name", c.get("custom_name").cloned()),
        ]),
        "use_remainder" => c.get("id").map_or_else(|| t.clone(), |_| {
            let s = inside(|| super::cmd_data::item_from_nbt(c).map(|s| super::entity_nbt::item_nbt(&s)));
            s.flatten().map_or_else(|| t.clone(), Tag::Compound)
        }),
        "trim" => fields(vec![("material", ns(c.get("material"))), ("pattern", ns(c.get("pattern")))]),
        _ => t.clone(),
    };
    if CACHED.contains(&format!(" {name} ")) { out.copied() } else { out }
}

/// Components of a bucket that tell what kind of its kind swims in it (`saveToBucketTag`).
pub fn bucketed(kind: &str, variant: i32) -> Vec<(&'static str, &'static str)> {
    match kind {
        "axolotl" | "salmon" => {
            let n = crate::mob_ai::variants(kind).get(variant.max(0) as usize).copied().unwrap_or("wild");
            vec![(if kind == "salmon" { "salmon/size" } else { "axolotl/variant" }, n)]
        }
        "tropical_fish" => {
            let dye = |shift: i32| DYES[(variant >> shift & 15) as usize];
            let pattern = FISH.iter().find(|f| f.1 == variant & 0xFFFF).map_or("kob", |f| f.0);
            vec![("tropical_fish/pattern", pattern), ("tropical_fish/base_color", dye(16)), ("tropical_fish/pattern_color", dye(24))]
        }
        _ => Vec::new(),
    }
}

/// NBT of the mob in a bucket (`loadFromBucketTag`).
pub fn unbucketed(kind: &str, s: &ItemStack) -> Compound {
    let mut c = Compound::new();
    if let Some(Ok(Tag::Compound(d))) = s.component("bucket_entity_data").map(|v| parse_snbt(&v)) {
        for (k, v) in d.0 {
            if matches!(k.as_str(), "NoAI" | "Silent" | "NoGravity" | "Glowing" | "Invulnerable" | "Health" | "Age" | "AgeLocked" | "HuntingCooldown") {
                c.put(k, v);
            }
        }
    }
    let name = |k: &str| s.component(k).map(|v| bare(v.trim_matches('"')).to_string());
    let dye = |k: &str| name(k).map_or(0, |n| position(&DYES, &n));
    if let Some(p) = name("tropical_fish/pattern") {
        let p = FISH.iter().find(|f| f.0 == p).map_or(0, |f| f.1);
        c.put("Variant", Tag::Int(p | dye("tropical_fish/base_color") << 16 | dye("tropical_fish/pattern_color") << 24));
    }
    if let Some(v) = name("axolotl/variant") {
        c.put("Variant", Tag::Int(position(crate::mob_ai::variants(kind), &v)));
    }
    if let Some(v) = name("salmon/size") {
        c.put("type", Tag::String(v));
    }
    c.put("FromBucket", Tag::Byte(1));
    c
}

/// Have the protocol crate ask here for the components it does not know itself.
pub fn install() {
    atomic_protocol::packets::set_component_encoder(encode);
}

fn bare(s: &str) -> &str {
    s.strip_prefix("minecraft:").unwrap_or(s)
}

fn full(s: &str) -> String {
    if s.contains(':') { s.into() } else { format!("minecraft:{s}") }
}

/// Reads fields of a value, writes them out.
struct Out<'a> {
    w: &'a mut PacketWriter,
}

fn num(t: Option<&Tag>, d: f64) -> f64 {
    t.and_then(Tag::as_f64).unwrap_or(d)
}

fn flag(t: Option<&Tag>, d: bool) -> bool {
    t.and_then(Tag::as_f64).map_or(d, |v| v != 0.0)
}

fn list(t: Option<&Tag>) -> Vec<Tag> {
    match t {
        Some(Tag::List(l)) => l.clone(),
        Some(Tag::IntArray(l)) => l.iter().map(|v| Tag::Int(*v)).collect(),
        Some(t) => vec![t.clone()],
        None => Vec::new(),
    }
}

fn position(names: &[&str], n: &str) -> i32 {
    names.iter().position(|x| *x == bare(n)).unwrap_or(0) as i32
}

impl Out<'_> {
    fn nbt(&mut self, t: &Tag) {
        let mut v = vec![t.type_id()];
        t.write_payload(&mut v);
        self.w.write_bytes(&v);
    }

    fn text(&mut self, t: &Tag) {
        super::server_state::component(t).write_nbt(self.w);
    }

    fn id(&mut self, s: &str) {
        self.w.write_str(&full(s));
    }

    fn opt(&mut self, t: Option<&Tag>, f: impl FnOnce(&mut Self, &Tag)) {
        self.w.write_bool(t.is_some());
        if let Some(t) = t {
            f(self, t);
        }
    }

    fn many(&mut self, t: Option<&Tag>, mut f: impl FnMut(&mut Self, &Tag)) {
        let l = list(t);
        self.w.write_varint(l.len() as i32);
        l.iter().for_each(|t| f(self, t));
    }

    fn float(&mut self, t: Option<&Tag>, d: f64) {
        self.w.write_f32(num(t, d) as f32);
    }

    fn int(&mut self, t: Option<&Tag>, d: i32) {
        self.w.write_varint(num(t, d as f64) as i32);
    }

    fn bool(&mut self, t: Option<&Tag>, d: bool) {
        self.w.write_bool(flag(t, d));
    }

    fn string(&mut self, t: Option<&Tag>) {
        self.w.write_str(t.and_then(Tag::as_str).unwrap_or(""));
    }

    fn stack(&mut self, t: &Tag) {
        let s = t.as_compound().and_then(super::cmd_data::item_from_nbt).unwrap_or(ItemStack::EMPTY);
        write_slot(self.w, s);
    }

    /// `SoundEvent.STREAM_CODEC`: a known sound, or one spelled out.
    fn sound(&mut self, t: &Tag) {
        let (name, range) = match t {
            Tag::Compound(c) => (c.get("sound_id").and_then(Tag::as_str).unwrap_or(""), c.get("range")),
            t => (t.as_str().unwrap_or(""), None),
        };
        match atomic_data::sound_event_id(bare(name)).filter(|_| range.is_none()) {
            Some(i) => self.w.write_varint(i + 1),
            None => {
                self.w.write_varint(0);
                self.id(name);
                self.opt(range, |o, r| o.float(Some(r), 16.0));
            }
        }
    }

    /// `ByteBufCodecs.holderSet`: a tag, or ids.
    fn holders(&mut self, t: Option<&Tag>, id: impl Fn(&str) -> Option<i32>) {
        if let Some(tag) = t.and_then(Tag::as_str).and_then(|s| s.strip_prefix('#')) {
            self.w.write_varint(0);
            return self.id(tag);
        }
        let ids: Vec<i32> = list(t).iter().filter_map(Tag::as_str).filter_map(|s| id(bare(s))).collect();
        self.w.write_varint(ids.len() as i32 + 1);
        ids.into_iter().for_each(|i| self.w.write_varint(i));
    }

    /// `ByteBufCodecs.holder` for an entry of a synchronized registry.
    fn holder(&mut self, registry: &str, t: Option<&Tag>) {
        let i = t.and_then(Tag::as_str).and_then(|s| registry_index(registry, bare(s))).unwrap_or(0);
        self.w.write_varint(i + 1);
    }

    /// `ByteBufCodecs.holderRegistry`
    fn entry(&mut self, registry: &str, t: &Tag) {
        self.w.write_varint(t.as_str().and_then(|s| registry_index(registry, bare(s))).unwrap_or(0));
    }

    /// `EitherHolder.streamCodec`
    fn either(&mut self, registry: &str, t: &Tag) {
        self.w.write_bool(true);
        self.holder(registry, Some(t));
    }

    fn dye(&mut self, t: Option<&Tag>) {
        self.w.write_varint(position(&DYES, t.and_then(Tag::as_str).unwrap_or("white")));
    }

    /// `MobEffectInstance.STREAM_CODEC`
    fn effect(&mut self, t: &Tag) {
        let none = Compound::new();
        let c = t.as_compound().unwrap_or(&none);
        let id = c.get("id").and_then(Tag::as_str).and_then(|n| atomic_data::status_effect_by_name(bare(n))).map_or(0, |d| d.id as i32);
        self.w.write_varint(id);
        self.effect_details(c);
    }

    fn effect_details(&mut self, c: &Compound) {
        self.int(c.get("amplifier"), 0);
        self.int(c.get("duration"), 0);
        self.bool(c.get("ambient"), false);
        let particles = flag(c.get("show_particles"), true);
        self.w.write_bool(particles);
        self.bool(c.get("show_icon"), particles);
        self.opt(c.get("hidden_effect"), |o, h| {
            if let Some(h) = h.as_compound() {
                o.effect_details(h);
            }
        });
    }

    /// `ConsumeEffect.STREAM_CODEC`
    fn consume_effect(&mut self, t: &Tag) {
        let none = Compound::new();
        let c = t.as_compound().unwrap_or(&none);
        let kind = c.get("type").and_then(Tag::as_str).unwrap_or("");
        let kind = position(&["apply_effects", "remove_effects", "clear_all_effects", "teleport_randomly", "play_sound"], kind);
        self.w.write_varint(kind);
        match kind {
            0 => {
                self.many(c.get("effects"), |o, e| o.effect(e));
                self.float(c.get("probability"), 1.0);
            }
            1 => self.holders(c.get("effects"), |n| atomic_data::status_effect_by_name(n).map(|d| d.id as i32)),
            3 => self.float(c.get("diameter"), 16.0),
            4 => self.sound(c.get("sound").unwrap_or(&Tag::Byte(0))),
            _ => {}
        }
    }

    fn explosion(&mut self, t: &Tag) {
        let none = Compound::new();
        let c = t.as_compound().unwrap_or(&none);
        self.w.write_varint(position(&SHAPES, c.get("shape").and_then(Tag::as_str).unwrap_or("")));
        for k in ["colors", "fade_colors"] {
            self.many(c.get(k), |o, v| o.w.write_i32(num(Some(v), 0.0) as i32));
        }
        self.bool(c.get("has_trail"), false);
        self.bool(c.get("has_twinkle"), false);
    }

    /// `Filterable.streamCodec`: what was written and what a filter left of it.
    fn filterable(&mut self, t: Option<&Tag>, f: impl Fn(&mut Self, &Tag)) {
        let empty = Tag::String(String::new());
        let (raw, filtered) = match t {
            Some(Tag::Compound(c)) if c.get("raw").is_some() => (c.get("raw").unwrap_or(&empty), c.get("filtered")),
            t => (t.unwrap_or(&empty), None),
        };
        f(self, raw);
        self.opt(filtered, |o, t| f(o, t));
    }

    /// `BlockPredicate.STREAM_CODEC`
    fn block_predicate(&mut self, t: &Tag) {
        let none = Compound::new();
        let c = t.as_compound().unwrap_or(&none);
        self.opt(c.get("blocks"), |o, b| o.holders(Some(b), |n| atomic_data::block_id_by_name(n).map(|i| i as i32)));
        self.opt(c.get("state"), |o, s| {
            let l = s.as_compound().map(|c| c.0.clone()).unwrap_or_default();
            o.w.write_varint(l.len() as i32);
            for (k, v) in l {
                o.w.write_str(&k);
                match &v {
                    Tag::Compound(r) => {
                        o.w.write_bool(false);
                        o.opt(r.get("min"), |o, v| o.string(Some(v)));
                        o.opt(r.get("max"), |o, v| o.string(Some(v)));
                    }
                    v => {
                        o.w.write_bool(true);
                        o.w.write_str(&v.as_str().map_or_else(|| super::nbt::to_snbt(v), str::to_string));
                    }
                }
            }
        });
        self.opt(c.get("nbt"), |o, n| match n.as_str().map(parse_snbt) {
            Some(Ok(t)) => o.nbt(&t),
            _ => o.nbt(n),
        });
        // DataComponentMatchers: exact components, then predicates
        let exact = c.get("components").and_then(Tag::as_compound).map(|c| c.0.clone()).unwrap_or_default();
        let known: Vec<Vec<u8>> = exact.iter().filter_map(|(k, v)| bytes(bare(k), v)).collect();
        self.w.write_varint(known.len() as i32);
        known.iter().for_each(|b| self.w.write_bytes(b));
        self.w.write_varint(0);
    }
}

/// The type id and value of a component (`TypedDataComponent.STREAM_CODEC`), if there is one.
pub fn encode(name: &str, value: &str) -> Option<Vec<u8>> {
    if let Some(gone) = name.strip_prefix('!') {
        let mut w = PacketWriter::new();
        w.write_varint(atomic_data::DATA_COMPONENTS.iter().position(|c| *c == gone)? as i32);
        return Some(w.into_bytes());
    }
    let t = match parse_snbt(value) {
        Ok(t) => t,
        Err(_) => Tag::String(value.trim_matches('"').to_string()),
    };
    bytes(name, &t)
}

pub(super) fn bytes(name: &str, t: &Tag) -> Option<Vec<u8>> {
    let id = atomic_data::DATA_COMPONENTS.iter().position(|c| *c == name)?;
    let mut w = PacketWriter::new();
    w.write_varint(id as i32);
    write(&mut Out { w: &mut w }, name, t);
    Some(w.into_bytes())
}

fn write(o: &mut Out, name: &str, t: &Tag) {
    let none = Compound::new();
    let c = t.as_compound().unwrap_or(&none);
    let some = Some(t);
    match name {
        "max_stack_size" | "max_damage" | "damage" | "repair_cost" | "map_id" | "ominous_bottle_amplifier" => o.int(some, 0),
        "map_post_processing" => o.w.write_varint(match t.as_str() {
            Some("scale") => 1,
            Some(_) => 0,
            None => num(some, 0.0) as i32,
        }),
        "enchantable" => o.int(c.get("value"), 1),
        "unbreakable" | "glider" | "creative_slot_lock" => {}
        "custom_name" | "item_name" => o.text(t),
        "item_model" | "tooltip_style" | "note_block_sound" => o.id(t.as_str().unwrap_or("")),
        "lore" => o.many(some, |o, t| o.text(t)),
        "rarity" => o.w.write_varint(position(&["common", "uncommon", "rare", "epic"], t.as_str().unwrap_or(""))),
        "enchantments" | "stored_enchantments" => {
            let m = c.get("levels").and_then(Tag::as_compound).unwrap_or(c);
            let l: Vec<(i32, i32)> =
                m.0.iter().filter_map(|(k, v)| Some((atomic_data::enchantment_by_name(bare(k))?.id as i32, v.as_f64()? as i32))).collect();
            o.w.write_varint(l.len() as i32);
            for (id, n) in l {
                o.w.write_varint(id);
                o.w.write_varint(n);
            }
        }
        "can_place_on" | "can_break" => o.many(c.get("predicates").or(some), |o, p| o.block_predicate(p)),
        "attribute_modifiers" => o.many(c.get("modifiers").or(some), |o, m| {
            let none = Compound::new();
            let m = m.as_compound().unwrap_or(&none);
            let attr = m.get("type").and_then(Tag::as_str).and_then(|n| super::attributes::attr_id(bare(n))).unwrap_or(0);
            o.w.write_varint(attr as i32);
            o.id(m.get("id").and_then(Tag::as_str).unwrap_or(""));
            o.w.write_f64(num(m.get("amount"), 0.0));
            let op = m.get("operation").and_then(Tag::as_str).unwrap_or("");
            o.w.write_varint(position(&["add_value", "add_multiplied_base", "add_multiplied_total"], op));
            o.w.write_varint(position(&SLOT_GROUPS, m.get("slot").and_then(Tag::as_str).unwrap_or("any")));
            let shown = m.get("display").and_then(Tag::as_compound);
            let kind = shown.and_then(|d| d.get("type")).and_then(Tag::as_str).unwrap_or("default");
            let kind = position(&["default", "hidden", "override"], kind);
            o.w.write_varint(kind);
            if let (2, Some(v)) = (kind, shown.and_then(|d| d.get("value"))) {
                o.text(v);
            }
        }),
        "custom_model_data" => {
            o.many(c.get("floats"), |o, v| o.float(Some(v), 0.0));
            o.many(c.get("flags"), |o, v| o.bool(Some(v), false));
            o.many(c.get("strings"), |o, v| o.string(Some(v)));
            o.many(c.get("colors"), |o, v| {
                let v = match v {
                    // Fractions of red, green and blue
                    Tag::List(l) if l.len() == 3 => l.iter().fold(0xFF, |a, x| a << 8 | (num(Some(x), 0.0) * 255.0) as i32 & 0xFF),
                    v => num(Some(v), 0.0) as i32,
                };
                o.w.write_i32(v);
            });
        }
        "tooltip_display" => {
            o.bool(c.get("hide_tooltip"), false);
            o.many(c.get("hidden_components"), |o, v| {
                let n = v.as_str().map_or("", bare);
                o.w.write_varint(atomic_data::DATA_COMPONENTS.iter().position(|c| *c == n).unwrap_or(0) as i32);
            });
        }
        "enchantment_glint_override" => o.bool(some, false),
        "food" => {
            o.int(c.get("nutrition"), 0);
            o.float(c.get("saturation"), 0.0);
            o.bool(c.get("can_always_eat"), false);
        }
        "consumable" => {
            o.float(c.get("consume_seconds"), 1.6);
            o.w.write_varint(position(&ANIMATIONS, c.get("animation").and_then(Tag::as_str).unwrap_or("eat")));
            o.sound(c.get("sound").unwrap_or(&Tag::String("entity.generic.eat".into())));
            o.bool(c.get("has_consume_particles"), true);
            o.many(c.get("on_consume_effects"), |o, e| o.consume_effect(e));
        }
        "use_remainder" => o.stack(t),
        "use_cooldown" => {
            o.float(c.get("seconds"), 0.0);
            o.opt(c.get("cooldown_group"), |o, v| o.id(v.as_str().unwrap_or("")));
        }
        "damage_resistant" => o.id(c.get("types").and_then(Tag::as_str).unwrap_or("").trim_start_matches('#')),
        "tool" => {
            o.many(c.get("rules"), |o, r| {
                let none = Compound::new();
                let r = r.as_compound().unwrap_or(&none);
                o.holders(r.get("blocks"), |n| atomic_data::block_id_by_name(n).map(|i| i as i32));
                o.opt(r.get("speed"), |o, v| o.float(Some(v), 1.0));
                o.opt(r.get("correct_for_drops"), |o, v| o.bool(Some(v), false));
            });
            o.float(c.get("default_mining_speed"), 1.0);
            o.int(c.get("damage_per_block"), 1);
            o.bool(c.get("can_destroy_blocks_in_creative"), true);
        }
        "weapon" => {
            o.int(c.get("item_damage_per_attack"), 1);
            o.float(c.get("disable_blocking_for_seconds"), 0.0);
        }
        "equippable" => {
            let sound = |n: &str| Tag::String(n.into());
            o.w.write_varint(position(&SLOTS, c.get("slot").and_then(Tag::as_str).unwrap_or("")));
            o.sound(c.get("equip_sound").unwrap_or(&sound("item.armor.equip_generic")));
            for k in ["asset_id", "camera_overlay"] {
                o.opt(c.get(k), |o, v| o.id(v.as_str().unwrap_or("")));
            }
            o.opt(c.get("allowed_entities"), |o, v| o.holders(Some(v), |n| atomic_data::entity_id_by_name(n).map(|i| i as i32)));
            for (k, d) in [("dispensable", true), ("swappable", true), ("damage_on_hurt", true), ("equip_on_interact", false), ("can_be_sheared", false)] {
                o.bool(c.get(k), d);
            }
            o.sound(c.get("shearing_sound").unwrap_or(&sound("item.shears.snip")));
        }
        "repairable" => o.holders(c.get("items"), |n| atomic_data::item_id_by_name(n).map(|i| i as i32)),
        "death_protection" => o.many(c.get("death_effects"), |o, e| o.consume_effect(e)),
        "blocks_attacks" => {
            o.float(c.get("block_delay_seconds"), 0.0);
            o.float(c.get("disable_cooldown_scale"), 1.0);
            let damage = |n: &str| super::damage_data::DAMAGE_SEMANTICS.iter().position(|d| d.0 == n).map(|i| i as i32);
            match c.get("damage_reductions") {
                None => {
                    // Everything from the front
                    o.w.write_varint(1);
                    o.w.write_f32(90.0);
                    o.w.write_bool(false);
                    o.w.write_f32(0.0);
                    o.w.write_f32(1.0);
                }
                l => o.many(l, |o, r| {
                    let none = Compound::new();
                    let r = r.as_compound().unwrap_or(&none);
                    o.float(r.get("horizontal_blocking_angle"), 90.0);
                    o.opt(r.get("type"), |o, v| o.holders(Some(v), damage));
                    o.float(r.get("base"), 0.0);
                    o.float(r.get("factor"), 0.0);
                }),
            }
            let d = c.get("item_damage").and_then(Tag::as_compound);
            for (k, x) in [("threshold", 1.0), ("base", 0.0), ("factor", 1.0)] {
                o.float(d.and_then(|d| d.get(k)), x);
            }
            o.opt(c.get("bypassed_by"), |o, v| o.id(v.as_str().unwrap_or("").trim_start_matches('#')));
            o.opt(c.get("block_sound"), |o, v| o.sound(v));
            o.opt(c.get("disabled_sound"), |o, v| o.sound(v));
        }
        "dyed_color" | "map_color" => o.w.write_i32(num(c.get("rgb").or(some), 0.0) as i32),
        "charged_projectiles" | "bundle_contents" => o.many(some, |o, s| o.stack(s)),
        "container" => {
            let l = list(some);
            let at = |t: &Tag| num(t.as_compound().and_then(|c| c.get("slot")), 0.0) as usize;
            let n = l.iter().map(|t| at(t) + 1).max().unwrap_or(0);
            o.w.write_varint(n as i32);
            for i in 0..n {
                match l.iter().find(|t| at(t) == i).and_then(|t| t.as_compound()?.get("item")) {
                    Some(s) => o.stack(s),
                    None => o.w.write_varint(0),
                }
            }
        }
        "potion_contents" => {
            let potion = c.get("potion").or(t.as_str().and(some)).and_then(Tag::as_str);
            let potion = potion.and_then(|n| atomic_data::POTIONS.iter().find(|p| p.name == bare(n)));
            o.w.write_bool(potion.is_some());
            if let Some(p) = potion {
                o.w.write_varint(p.id as i32);
            }
            o.opt(c.get("custom_color"), |o, v| o.w.write_i32(num(Some(v), 0.0) as i32));
            o.many(c.get("custom_effects"), |o, e| o.effect(e));
            o.opt(c.get("custom_name"), |o, v| o.string(Some(v)));
        }
        "potion_duration_scale" => o.float(some, 1.0),
        "suspicious_stew_effects" => o.many(some, |o, e| {
            let none = Compound::new();
            let e = e.as_compound().unwrap_or(&none);
            let id = e.get("id").and_then(Tag::as_str).and_then(|n| atomic_data::status_effect_by_name(bare(n))).map_or(0, |d| d.id as i32);
            o.w.write_varint(id);
            o.int(e.get("duration"), 160);
        }),
        "writable_book_content" => o.many(c.get("pages"), |o, p| o.filterable(Some(p), |o, t| o.string(Some(t)))),
        "written_book_content" => {
            o.filterable(c.get("title"), |o, t| o.string(Some(t)));
            o.string(c.get("author"));
            o.int(c.get("generation"), 0);
            o.many(c.get("pages"), |o, p| o.filterable(Some(p), |o, t| o.text(t)));
            o.bool(c.get("resolved"), false);
        }
        "trim" => {
            o.holder("trim_material", c.get("material"));
            o.holder("trim_pattern", c.get("pattern"));
        }
        "entity_data" | "bucket_entity_data" | "block_entity_data" => o.nbt(t),
        "instrument" => o.either("instrument", t),
        "provides_trim_material" => o.either("trim_material", t),
        "jukebox_playable" => o.either("jukebox_song", t),
        "provides_banner_patterns" => o.id(t.as_str().unwrap_or("").trim_start_matches('#')),
        "lodestone_tracker" => {
            o.opt(c.get("target"), |o, v| {
                let none = Compound::new();
                let v = v.as_compound().unwrap_or(&none);
                o.id(v.get("dimension").and_then(Tag::as_str).unwrap_or("overworld"));
                let p: Vec<i32> = list(v.get("pos")).iter().map(|x| num(Some(x), 0.0) as i32).collect();
                let at = |i: usize| p.get(i).copied().unwrap_or(0);
                o.w.write_position(atomic_protocol::types::BlockPos::new(at(0), at(1), at(2)));
            });
            o.bool(c.get("tracked"), true);
        }
        "firework_explosion" => o.explosion(t),
        "fireworks" => {
            o.int(c.get("flight_duration"), 0);
            o.many(c.get("explosions"), |o, e| o.explosion(e));
        }
        "profile" => {
            o.opt(c.get("name").or(t.as_str().and(some)), |o, v| o.string(Some(v)));
            o.opt(c.get("id"), |o, v| {
                let l = list(Some(v));
                (0..4).for_each(|i| o.w.write_i32(num(l.get(i), 0.0) as i32));
            });
            let l: Vec<(String, String, Option<String>)> = list(c.get("properties"))
                .iter()
                .filter_map(Tag::as_compound)
                .map(|p| {
                    let s = |k: &str| p.get(k).and_then(Tag::as_str).map(str::to_string);
                    (s("name").unwrap_or_default(), s("value").unwrap_or_default(), s("signature"))
                })
                .collect();
            o.w.write_varint(l.len() as i32);
            for (n, v, s) in l {
                o.w.write_str(&n);
                o.w.write_str(&v);
                o.w.write_bool(s.is_some());
                if let Some(s) = s {
                    o.w.write_str(&s);
                }
            }
        }
        "banner_patterns" => o.many(some, |o, l| {
            let none = Compound::new();
            let l = l.as_compound().unwrap_or(&none);
            o.holder("banner_pattern", l.get("pattern"));
            o.dye(l.get("color"));
        }),
        "base_color" | "wolf/collar" | "cat/collar" | "sheep/color" | "shulker/color" | "tropical_fish/base_color" | "tropical_fish/pattern_color" => {
            o.dye(some)
        }
        "pot_decorations" => o.many(some, |o, v| {
            o.w.write_varint(v.as_str().and_then(|n| atomic_data::item_id_by_name(bare(n))).unwrap_or(0) as i32);
        }),
        "block_state" => {
            o.w.write_varint(c.0.len() as i32);
            for (k, v) in &c.0 {
                o.w.write_str(k);
                o.w.write_str(&v.as_str().map_or_else(|| super::nbt::to_snbt(v), str::to_string));
            }
        }
        "bees" => o.many(some, |o, b| {
            let none = Compound::new();
            let b = b.as_compound().unwrap_or(&none);
            o.nbt(b.get("entity_data").unwrap_or(&Tag::Compound(Compound::new())));
            o.int(b.get("ticks_in_hive"), 0);
            o.int(b.get("min_ticks_in_hive"), 0);
        }),
        "break_sound" => o.sound(t),
        "villager/variant" => o.w.write_varint(position(&["desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga"], t.as_str().unwrap_or(""))),
        "wolf/variant" => o.entry("wolf_variant", t),
        "wolf/sound_variant" => o.entry("wolf_sound_variant", t),
        "pig/variant" => o.entry("pig_variant", t),
        "cow/variant" => o.entry("cow_variant", t),
        "frog/variant" => o.entry("frog_variant", t),
        "cat/variant" => o.entry("cat_variant", t),
        "chicken/variant" => {
            o.w.write_bool(true);
            o.entry("chicken_variant", t);
        }
        "painting/variant" => o.holder("painting_variant", some),
        "fox/variant" => o.w.write_varint(position(&["red", "snow"], t.as_str().unwrap_or(""))),
        "salmon/size" => o.w.write_varint(position(&["small", "medium", "large"], t.as_str().unwrap_or(""))),
        "parrot/variant" => o.w.write_varint(position(&["red_blue", "blue", "green", "yellow_blue", "gray"], t.as_str().unwrap_or(""))),
        "mooshroom/variant" => o.w.write_varint(position(&["red", "brown"], t.as_str().unwrap_or(""))),
        "axolotl/variant" => o.w.write_varint(position(&["lucy", "wild", "gold", "cyan", "blue"], t.as_str().unwrap_or(""))),
        "llama/variant" => o.w.write_varint(position(&["creamy", "white", "brown", "gray"], t.as_str().unwrap_or(""))),
        "horse/variant" => {
            o.w.write_varint(position(&["white", "creamy", "chestnut", "brown", "black", "gray", "dark_brown"], t.as_str().unwrap_or("")))
        }
        "rabbit/variant" => o.w.write_varint(match t.as_str().unwrap_or("") {
            "evil" => 99,
            n => position(&["brown", "white", "black", "white_splotched", "gold", "salt"], n),
        }),
        "tropical_fish/pattern" => o.w.write_varint(FISH.iter().find(|f| Some(f.0) == t.as_str()).map_or(0, |f| f.1)),
        // Without a stream codec of its own a component travels as NBT.
        _ => o.nbt(t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(name: &str, value: &str) -> String {
        encode(name, value).unwrap().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Bytes captured from Paper.
    #[test]
    fn bytes_are_those_of_paper() {
        assert_eq!(hex("fireworks", "{flight_duration:2b}"), "3c0200");
        assert_eq!(hex("axolotl/variant", "\"gold\""), "5b02");
        assert_eq!(hex("salmon/size", "\"large\""), "4d02");
        assert_eq!(hex("tropical_fish/pattern", "\"stripey\""), "4f8102");
        assert_eq!(
            hex("bucket_entity_data", "{Health:3.0f,NoGravity:1b,NoAI:1b}"),
            "320a0500064865616c7468404000000100094e6f47726176697479010100044e6f41490100"
        );
    }
}

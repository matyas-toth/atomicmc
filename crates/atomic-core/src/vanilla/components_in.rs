//! Item components as clients send them (creative inventory): the way back of `components`.

use super::components::{ANIMATIONS, DYES, FISH, SHAPES, SLOTS, SLOT_GROUPS};
use super::nbt::{read_payload_in, Compound, Tag, MAX_DEPTH};
use atomic_protocol::items::ItemStack;
use atomic_protocol::shared::registry_names;
use atomic_protocol::types::PacketReader;

type Got = Option<Tag>;

/// How many of the [`MAX_DEPTH`] levels a stack takes up. That is more than its NBT has, as it is more work to read; some 20 can
/// stand in one another, and bundles hold no more than 16.
const ITEM_LEVELS: usize = 24;
/// The same for what is left of a stack, and for components in a predicate: there is no use in more than one or two.
const RARE_LEVELS: usize = 96;

struct In<'a, 'b> {
    r: &'a mut PacketReader<'b>,
    /// Levels taken up by what stands around what is read next.
    outer: usize,
}

fn full(s: &str) -> Tag {
    Tag::String(if s.contains(':') { s.into() } else { format!("minecraft:{s}") })
}

/// A compound of the fields that are there
fn fields<const N: usize>(l: [(&str, Got); N]) -> Tag {
    let mut c = Compound::new();
    for (k, v) in l {
        if let Some(v) = v {
            c.put(k, v);
        }
    }
    Tag::Compound(c)
}

impl In<'_, '_> {
    fn n(&mut self) -> Option<i32> {
        self.r.read_varint().ok()
    }

    fn int(&mut self) -> Got {
        self.n().map(Tag::Int)
    }

    fn float(&mut self) -> Got {
        self.r.read_f32().ok().map(Tag::Float)
    }

    fn yes(&mut self) -> Option<bool> {
        self.r.read_bool().ok()
    }

    fn bool(&mut self) -> Got {
        self.yes().map(|b| Tag::Byte(b as i8))
    }

    fn string(&mut self) -> Got {
        self.r.read_str(32767 * 3).ok().map(Tag::String)
    }

    fn nbt(&mut self) -> Got {
        let kind = self.r.read_u8().ok()?;
        read_payload_in(kind, self.r, self.outer)
    }

    /// Reads with `f` what stands `levels` further in, unless that is too deep.
    fn nested<T>(&mut self, levels: usize, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.outer + levels > MAX_DEPTH {
            return None;
        }
        self.outer += levels;
        let v = f(self);
        self.outer -= levels;
        v
    }

    /// Nothing or something; the outer option is whether it could be read.
    fn opt(&mut self, f: impl FnOnce(&mut Self) -> Got) -> Option<Got> {
        Some(if self.yes()? { Some(f(self)?) } else { None })
    }

    fn many(&mut self, mut f: impl FnMut(&mut Self) -> Got) -> Got {
        let n = self.n()?;
        // Every element takes at least a byte.
        if n < 0 || n as usize > self.r.remaining() {
            return None;
        }
        (0..n).map(|_| f(self)).collect::<Option<Vec<_>>>().map(Tag::List)
    }

    fn one_of(&mut self, names: &[&str]) -> Got {
        let i = self.n()?;
        names.get(i as usize).map(|n| Tag::String(n.to_string()))
    }

    fn of_registry(&mut self, registry: &str, i: i32) -> Got {
        registry_names(registry).get(usize::try_from(i).ok()?).map(|n| full(n))
    }

    fn entry(&mut self, registry: &str) -> Got {
        let i = self.n()?;
        self.of_registry(registry, i)
    }

    /// Entries spelled out by the client are not taken.
    fn holder(&mut self, registry: &str) -> Got {
        let i = self.n()?;
        self.of_registry(registry, i - 1)
    }

    fn either(&mut self, registry: &str) -> Got {
        if self.yes()? { self.holder(registry) } else { self.string() }
    }

    fn sound(&mut self) -> Got {
        match self.n()? {
            0 => {
                let id = self.string()?;
                let range = self.opt(Self::float)?;
                Some(fields([("sound_id", Some(id)), ("range", range)]))
            }
            i => atomic_data::sound_event_names().nth(i as usize - 1).map(full),
        }
    }

    fn holders(&mut self, name: impl Fn(i32) -> Got) -> Got {
        match self.n()? {
            0 => Some(Tag::String(format!("#{}", self.string()?.as_str()?))),
            n if n as usize > self.r.remaining() + 1 => None,
            n => (1..n).map(|_| self.n().and_then(&name)).collect::<Option<Vec<_>>>().map(Tag::List),
        }
    }

    fn blocks(&mut self) -> Got {
        self.holders(|i| atomic_data::BLOCKS.get(i as usize).map(|b| full(b.name)))
    }

    fn stack(&mut self) -> Got {
        read(self.r, false, self.outer).map(|s| if s.is_empty() { Tag::Compound(Compound::new()) } else { Tag::Compound(super::entity_nbt::item_nbt(&s)) })
    }

    fn details(&mut self) -> Option<Compound> {
        let Tag::Compound(mut c) = fields([
            ("amplifier", self.int()),
            ("duration", self.int()),
            ("ambient", self.bool()),
            ("show_particles", self.bool()),
            ("show_icon", self.bool()),
        ]) else {
            return None;
        };
        if let Some(h) = self.opt(|r| r.nested(1, Self::details).map(Tag::Compound))? {
            c.put("hidden_effect", h);
        }
        Some(c)
    }

    fn effect_name(i: i32) -> Got {
        atomic_data::STATUS_EFFECTS.iter().find(|d| d.id as i32 == i).map(|d| full(d.name))
    }

    fn effect(&mut self) -> Got {
        let id = self.n().and_then(Self::effect_name)?;
        let mut c = self.details()?;
        c.put("id", id);
        Some(Tag::Compound(c))
    }

    fn consume_effect(&mut self) -> Got {
        let kinds = ["apply_effects", "remove_effects", "clear_all_effects", "teleport_randomly", "play_sound"];
        let kind = self.one_of(&kinds)?;
        let l = match kind.as_str()? {
            "apply_effects" => [("effects", Some(self.many(Self::effect)?)), ("probability", Some(self.float()?))],
            "remove_effects" => [("effects", Some(self.holders(Self::effect_name)?)), ("", None)],
            "teleport_randomly" => [("diameter", Some(self.float()?)), ("", None)],
            "play_sound" => [("sound", Some(self.sound()?)), ("", None)],
            _ => [("", None), ("", None)],
        };
        let [a, b] = l;
        Some(fields([("type", full(kind.as_str()?).into()), a, b]))
    }

    fn explosion(&mut self) -> Got {
        let ints = |r: &mut Self| r.many(|r| r.r.read_i32().ok().map(Tag::Int));
        Some(fields([
            ("shape", Some(self.one_of(&SHAPES)?)),
            ("colors", Some(ints(self)?)),
            ("fade_colors", Some(ints(self)?)),
            ("has_trail", Some(self.bool()?)),
            ("has_twinkle", Some(self.bool()?)),
        ]))
    }

    fn filterable(&mut self, f: impl Fn(&mut Self) -> Got) -> Got {
        let raw = f(self)?;
        let filtered = self.opt(&f)?;
        Some(fields([("raw", Some(raw)), ("filtered", filtered)]))
    }

    fn block_predicate(&mut self) -> Got {
        let blocks = self.opt(Self::blocks)?;
        let state = self.opt(|r| {
            let mut c = Compound::new();
            for _ in 0..r.n()?.clamp(0, 256) {
                let k = r.r.read_str(32767).ok()?;
                let v = if r.yes()? { r.string()? } else { fields([("min", r.opt(Self::string)?), ("max", r.opt(Self::string)?)]) };
                c.put(k, v);
            }
            Some(Tag::Compound(c))
        })?;
        let nbt = self.opt(Self::nbt)?;
        let mut exact = Compound::new();
        for _ in 0..self.n()?.clamp(0, 256) {
            let k = *atomic_data::DATA_COMPONENTS.get(self.n()? as usize)?;
            let v = self.nested(RARE_LEVELS, |r| r.value(k))?;
            exact.put(format!("minecraft:{k}"), v);
        }
        // Predicates of components are not read.
        if self.n()? != 0 {
            return None;
        }
        let exact = (!exact.0.is_empty()).then_some(Tag::Compound(exact));
        Some(fields([("blocks", blocks), ("state", state), ("nbt", nbt), ("components", exact)]))
    }

    fn levels(&mut self) -> Got {
        let mut c = Compound::new();
        for _ in 0..self.n()?.clamp(0, 256) {
            let (id, level) = (self.n()?, self.n()?);
            let e = atomic_data::ENCHANTMENTS.iter().find(|e| e.id as i32 == id)?;
            c.put(format!("minecraft:{}", e.name), Tag::Int(level));
        }
        Some(Tag::Compound(c))
    }

    /// The value of the component `name`.
    fn value(&mut self, name: &str) -> Got {
        let unit = Some(Tag::Compound(Compound::new()));
        Some(match name {
            "max_stack_size" | "max_damage" | "damage" | "repair_cost" | "map_id" | "ominous_bottle_amplifier" => self.int()?,
            "map_post_processing" => self.one_of(&["lock", "scale"])?,
            "enchantable" => fields([("value", Some(self.int()?))]),
            "unbreakable" | "glider" | "creative_slot_lock" => unit?,
            "custom_name" | "item_name" => self.nbt()?,
            "item_model" | "tooltip_style" | "note_block_sound" => self.string()?,
            "lore" => self.many(Self::nbt)?,
            "rarity" => self.one_of(&["common", "uncommon", "rare", "epic"])?,
            "enchantments" | "stored_enchantments" => self.levels()?,
            "can_place_on" | "can_break" => self.many(Self::block_predicate)?,
            "attribute_modifiers" => self.many(|r| {
                let attr = r.n()?;
                let attr = super::attributes::ATTRIBUTES.get(attr as usize).map(|a| full(a.0))?;
                let (id, amount) = (r.string()?, Tag::Double(r.r.read_f64().ok()?));
                let op = r.one_of(&["add_value", "add_multiplied_base", "add_multiplied_total"])?;
                let slot = Some(r.one_of(&SLOT_GROUPS)?).filter(|s| s.as_str() != Some("any"));
                let shown = match r.n()? {
                    0 => None,
                    1 => Some(fields([("type", Some(Tag::String("hidden".into())))])),
                    _ => Some(fields([("type", Some(Tag::String("override".into()))), ("value", Some(r.nbt()?))])),
                };
                Some(fields([("type", Some(attr)), ("id", Some(id)), ("operation", Some(op)), ("amount", Some(amount)), ("slot", slot), ("display", shown)]))
            })?,
            "custom_model_data" => fields([
                ("floats", Some(self.many(Self::float)?)),
                ("flags", Some(self.many(Self::bool)?)),
                ("strings", Some(self.many(Self::string)?)),
                ("colors", Some(self.many(|r| r.r.read_i32().ok().map(Tag::Int))?)),
            ]),
            "tooltip_display" => fields([
                ("hide_tooltip", Some(self.bool()?)),
                ("hidden_components", Some(self.many(|r| r.n().and_then(|i| atomic_data::DATA_COMPONENTS.get(i as usize)).map(|n| full(n)))?)),
            ]),
            "enchantment_glint_override" => self.bool()?,
            // It cannot be saved; what matters is that it is there.
            "intangible_projectile" => {
                self.nbt()?;
                unit?
            }
            "food" => fields([("nutrition", Some(self.int()?)), ("saturation", Some(self.float()?)), ("can_always_eat", Some(self.bool()?))]),
            "consumable" => fields([
                ("consume_seconds", Some(self.float()?)),
                ("animation", Some(self.one_of(&ANIMATIONS)?)),
                ("sound", Some(self.sound()?)),
                ("has_consume_particles", Some(self.bool()?)),
                ("on_consume_effects", Some(self.many(Self::consume_effect)?)),
            ]),
            "use_remainder" => self.nested(RARE_LEVELS - ITEM_LEVELS, Self::stack)?,
            "use_cooldown" => fields([("seconds", Some(self.float()?)), ("cooldown_group", self.opt(Self::string)?)]),
            "damage_resistant" => fields([("types", Some(Tag::String(format!("#{}", self.string()?.as_str()?))))]),
            "tool" => fields([
                (
                    "rules",
                    Some(self.many(|r| {
                        Some(fields([("blocks", Some(r.blocks()?)), ("speed", r.opt(Self::float)?), ("correct_for_drops", r.opt(Self::bool)?)]))
                    })?),
                ),
                ("default_mining_speed", Some(self.float()?)),
                ("damage_per_block", Some(self.int()?)),
                ("can_destroy_blocks_in_creative", Some(self.bool()?)),
            ]),
            "weapon" => fields([("item_damage_per_attack", Some(self.int()?)), ("disable_blocking_for_seconds", Some(self.float()?))]),
            "equippable" => fields([
                ("slot", Some(self.one_of(&SLOTS)?)),
                ("equip_sound", Some(self.sound()?)),
                ("asset_id", self.opt(Self::string)?),
                ("camera_overlay", self.opt(Self::string)?),
                (
                    "allowed_entities",
                    self.opt(|r| r.holders(|i| super::entity_data::VANILLA_ENTITY_TYPES.get(i as usize).map(|e| full(e.name))))?,
                ),
                ("dispensable", Some(self.bool()?)),
                ("swappable", Some(self.bool()?)),
                ("damage_on_hurt", Some(self.bool()?)),
                ("equip_on_interact", Some(self.bool()?)),
                ("can_be_sheared", Some(self.bool()?)),
                ("shearing_sound", Some(self.sound()?)),
            ]),
            "repairable" => fields([("items", Some(self.holders(|i| Some(full(atomic_protocol::items::item_name(i))))?))]),
            "death_protection" => fields([("death_effects", Some(self.many(Self::consume_effect)?))]),
            "blocks_attacks" => {
                let (delay, scale) = (self.float()?, self.float()?);
                let l = self.many(|r| {
                    let of = |i: i32| super::damage_data::DAMAGE_SEMANTICS.get(i as usize).map(|d| full(d.0));
                    Some(fields([
                        ("horizontal_blocking_angle", Some(r.float()?)),
                        ("type", r.opt(|r| r.holders(of))?),
                        ("base", Some(r.float()?)),
                        ("factor", Some(r.float()?)),
                    ]))
                })?;
                let wear = fields([("threshold", Some(self.float()?)), ("base", Some(self.float()?)), ("factor", Some(self.float()?))]);
                let bypassed = self.opt(Self::string)?.and_then(|t| t.as_str().map(|s| Tag::String(format!("#{s}"))));
                fields([
                    ("block_delay_seconds", Some(delay)),
                    ("disable_cooldown_scale", Some(scale)),
                    ("damage_reductions", Some(l)),
                    ("item_damage", Some(wear)),
                    ("bypassed_by", bypassed),
                    ("block_sound", self.opt(Self::sound)?),
                    ("disabled_sound", self.opt(Self::sound)?),
                ])
            }
            "dyed_color" | "map_color" => Tag::Int(self.r.read_i32().ok()?),
            "charged_projectiles" | "bundle_contents" => self.many(Self::stack)?,
            "container" => {
                let Tag::List(l) = self.many(Self::stack)? else { return None };
                let there = |t: &Tag| t.as_compound().is_some_and(|c| !c.0.is_empty());
                let l = l.into_iter().enumerate().filter(|(_, t)| there(t));
                Tag::List(l.map(|(i, t)| fields([("slot", Some(Tag::Int(i as i32))), ("item", Some(t))])).collect())
            }
            "potion_contents" => {
                let potion = self.opt(|r| {
                    let i = r.n()?;
                    atomic_data::POTIONS.iter().find(|p| p.id as i32 == i).map(|p| full(p.name))
                })?;
                fields([
                    ("potion", potion),
                    ("custom_color", self.opt(|r| r.r.read_i32().ok().map(Tag::Int))?),
                    ("custom_effects", Some(self.many(Self::effect)?).filter(|l| *l != Tag::List(Vec::new()))),
                    ("custom_name", self.opt(Self::string)?),
                ])
            }
            "potion_duration_scale" => self.float()?,
            "suspicious_stew_effects" => {
                self.many(|r| Some(fields([("id", Some(r.n().and_then(Self::effect_name)?)), ("duration", Some(r.int()?))])))?
            }
            "writable_book_content" => fields([("pages", Some(self.many(|r| r.filterable(Self::string))?))]),
            "written_book_content" => fields([
                ("title", Some(self.filterable(Self::string)?)),
                ("author", Some(self.string()?)),
                ("generation", Some(self.int()?)),
                ("pages", Some(self.many(|r| r.filterable(Self::nbt))?)),
                ("resolved", Some(self.bool()?)),
            ]),
            "trim" => fields([("material", Some(self.holder("trim_material")?)), ("pattern", Some(self.holder("trim_pattern")?))]),
            "entity_data" | "bucket_entity_data" | "block_entity_data" => self.nbt()?,
            "instrument" => self.either("instrument")?,
            "provides_trim_material" => self.either("trim_material")?,
            "jukebox_playable" => self.either("jukebox_song")?,
            "provides_banner_patterns" => Tag::String(format!("#{}", self.string()?.as_str()?)),
            "lodestone_tracker" => fields([
                (
                    "target",
                    self.opt(|r| {
                        let (d, p) = (r.string()?, r.r.read_position().ok()?);
                        Some(fields([("dimension", Some(d)), ("pos", Some(Tag::IntArray(vec![p.x, p.y, p.z])))]))
                    })?,
                ),
                ("tracked", Some(self.bool()?)),
            ]),
            "firework_explosion" => self.explosion()?,
            "fireworks" => fields([("flight_duration", Some(Tag::Byte(self.n()? as i8))), ("explosions", Some(self.many(Self::explosion)?))]),
            "profile" => {
                let name = self.opt(Self::string)?;
                let id = self.opt(|r| r.r.read_uuid().ok().map(super::entity_nbt::uuid_tag))?;
                let l = self.many(|r| Some(fields([("name", Some(r.string()?)), ("value", Some(r.string()?)), ("signature", r.opt(Self::string)?)])))?;
                fields([("name", name), ("id", id), ("properties", Some(l).filter(|l| *l != Tag::List(Vec::new())))])
            }
            "banner_patterns" => self.many(|r| Some(fields([("pattern", Some(r.holder("banner_pattern")?)), ("color", Some(r.one_of(&DYES)?))])))?,
            "base_color" | "wolf/collar" | "cat/collar" | "sheep/color" | "shulker/color" | "tropical_fish/base_color" | "tropical_fish/pattern_color" => {
                self.one_of(&DYES)?
            }
            "pot_decorations" => self.many(|r| Some(full(atomic_protocol::items::item_name(r.n()?))))?,
            "block_state" => {
                let mut c = Compound::new();
                for _ in 0..self.n()?.clamp(0, 256) {
                    let k = self.r.read_str(32767).ok()?;
                    c.put(k, self.string()?);
                }
                Tag::Compound(c)
            }
            "bees" => self.many(|r| {
                Some(fields([("entity_data", Some(r.nbt()?)), ("ticks_in_hive", Some(r.int()?)), ("min_ticks_in_hive", Some(r.int()?))]))
            })?,
            "break_sound" => self.sound()?,
            "villager/variant" => full(self.one_of(&["desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga"])?.as_str()?),
            "wolf/variant" => self.entry("wolf_variant")?,
            "wolf/sound_variant" => self.entry("wolf_sound_variant")?,
            "pig/variant" => self.entry("pig_variant")?,
            "cow/variant" => self.entry("cow_variant")?,
            "frog/variant" => self.entry("frog_variant")?,
            "cat/variant" => self.entry("cat_variant")?,
            "chicken/variant" => {
                if self.yes()? {
                    self.entry("chicken_variant")?
                } else {
                    self.string()?
                }
            }
            "painting/variant" => self.holder("painting_variant")?,
            "fox/variant" => self.one_of(&["red", "snow"])?,
            "salmon/size" => self.one_of(&["small", "medium", "large"])?,
            "parrot/variant" => self.one_of(&["red_blue", "blue", "green", "yellow_blue", "gray"])?,
            "mooshroom/variant" => self.one_of(&["red", "brown"])?,
            "axolotl/variant" => self.one_of(&["lucy", "wild", "gold", "cyan", "blue"])?,
            "llama/variant" => self.one_of(&["creamy", "white", "brown", "gray"])?,
            "horse/variant" => self.one_of(&["white", "creamy", "chestnut", "brown", "black", "gray", "dark_brown"])?,
            "rabbit/variant" => match self.n()? {
                99 => Tag::String("evil".into()),
                i => Tag::String(["brown", "white", "black", "white_splotched", "gold", "salt"].get(i as usize)?.to_string()),
            },
            "tropical_fish/pattern" => {
                let i = self.n()?;
                Tag::String(FISH.iter().find(|f| f.1 == i)?.0.into())
            }
            _ => self.nbt()?,
        })
    }
}

/// `ItemStack.OPTIONAL_STREAM_CODEC`, or its untrusted form with the length before each value.
/// `outer` is how many levels what it stands in takes up.
fn read(r: &mut PacketReader, delimited: bool, outer: usize) -> Option<ItemStack> {
    let count = r.read_varint().ok()?;
    if count <= 0 {
        return Some(ItemStack::EMPTY);
    }
    let mut s = ItemStack::new(r.read_varint().ok()?, count.min(99) as u8);
    let (more, gone) = (r.read_varint().ok()?, r.read_varint().ok()?);
    let outer = outer + ITEM_LEVELS;
    if more > 0 && outer > MAX_DEPTH {
        return None;
    }
    for _ in 0..more {
        let name = *atomic_data::DATA_COMPONENTS.get(usize::try_from(r.read_varint().ok()?).ok()?)?;
        let v = if delimited {
            let n = usize::try_from(r.read_varint().ok()?).ok()?;
            let mut inner = PacketReader::new(r.read_bytes(n).ok()?);
            let v = In { r: &mut inner, outer }.value(name)?;
            (inner.remaining() == 0).then_some(v)?
        } else {
            In { r, outer }.value(name)?
        };
        let mut c = Compound::new();
        c.put(name, super::components::canonical(name, v));
        super::cmd_items::apply_components(&mut s, &c).ok()?;
    }
    for _ in 0..gone {
        r.read_varint().ok()?;
    }
    Some(s)
}

/// Leaves out what is as it is without saying so.
fn usual(c: &mut Compound, l: &[(&str, Tag)]) {
    for (k, d) in l {
        let same = match (c.get(k), d) {
            (Some(a), b) if a == b => true,
            (Some(a), b) => matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if a as f32 == b as f32),
            _ => false,
        };
        if same {
            c.remove(k);
        }
    }
}

fn list_mut<'a>(c: &'a mut Compound, k: &str) -> impl Iterator<Item = &'a mut Compound> {
    let l = match c.get_mut(k) {
        Some(Tag::List(l)) => l.iter_mut(),
        _ => [].iter_mut(),
    };
    l.filter_map(|t| if let Tag::Compound(c) = t { Some(c) } else { None })
}

/// A holder set with one in it is written as that one.
fn single(c: &mut Compound, k: &str) {
    if let Some(Tag::List(l)) = c.get_mut(k) {
        if l.len() == 1 {
            let one = l.remove(0);
            c.put(k, one);
        }
    }
}

fn neat_effects(c: &mut Compound, k: &str) {
    for e in list_mut(c, k) {
        let l = super::entity_state::read_effects(e.get("effects"));
        if !l.is_empty() {
            e.put("effects", super::entity_state::effects_list(&l));
        }
        single(e, if l.is_empty() { "effects" } else { "" });
        usual(e, &[("probability", Tag::Float(1.0)), ("diameter", Tag::Float(16.0))]);
    }
}

fn neat_explosion(c: &mut Compound) {
    let none = || Tag::List(Vec::new());
    usual(c, &[("colors", none()), ("fade_colors", none()), ("has_trail", Tag::Byte(0)), ("has_twinkle", Tag::Byte(0))]);
}

/// The value as the codec of a component writes it: names in full, numbers of the right kind,
/// what goes without saying left out.
pub fn neat(name: &str, t: &Tag) -> Option<Tag> {
    if matches!(name, "use_remainder" | "can_place_on" | "can_break") {
        return super::components::inside(|| neat_one(name, t))?;
    }
    neat_one(name, t)
}

fn neat_one(name: &str, t: &Tag) -> Option<Tag> {
    const AS_IT_IS: &[&str] = &[
        "custom_data", "entity_data", "block_entity_data", "bucket_entity_data", "container_loot", "recipes", "debug_stick_state",
        "map_decorations", "container", "bundle_contents", "charged_projectiles", "potion_contents", "bees", "custom_name", "item_name", "lore",
    ];
    if name == "lock" {
        let mut c = t.as_compound()?.clone();
        match c.get("items") {
            Some(Tag::String(s)) if !s.starts_with('#') => {
                let s = full(s);
                c.put("items", s);
            }
            Some(Tag::List(l)) => {
                let l = l.iter().filter_map(Tag::as_str).map(full).collect();
                c.put("items", Tag::List(l));
            }
            _ => {}
        }
        return Some(Tag::Compound(c));
    }
    if AS_IT_IS.contains(&name) {
        return None;
    }
    let b = super::components::bytes(name, t)?;
    let mut r = PacketReader::new(&b);
    r.read_varint().ok()?;
    let mut v = In { r: &mut r, outer: 0 }.value(name)?;
    if r.remaining() != 0 {
        return None;
    }
    let (yes, no, none) = (Tag::Byte(1), Tag::Byte(0), || Tag::List(Vec::new()));
    match &mut v {
        Tag::Compound(c) => match name {
            "food" => usual(c, &[("can_always_eat", no)]),
            "consumable" => {
                neat_effects(c, "on_consume_effects");
                let sound = full("entity.generic.eat");
                usual(
                    c,
                    &[
                        ("consume_seconds", Tag::Float(1.6)),
                        ("animation", Tag::String("eat".into())),
                        ("sound", sound),
                        ("has_consume_particles", yes),
                        ("on_consume_effects", none()),
                    ],
                );
            }
            "death_protection" => {
                neat_effects(c, "death_effects");
                usual(c, &[("death_effects", none())]);
            }
            "tool" => {
                list_mut(c, "rules").for_each(|r| single(r, "blocks"));
                usual(c, &[("default_mining_speed", Tag::Float(1.0)), ("damage_per_block", Tag::Int(1)), ("can_destroy_blocks_in_creative", yes)]);
            }
            "weapon" => usual(c, &[("item_damage_per_attack", Tag::Int(1)), ("disable_blocking_for_seconds", no)]),
            "equippable" => {
                single(c, "allowed_entities");
                usual(
                    c,
                    &[
                        ("equip_sound", full("item.armor.equip_generic")),
                        ("dispensable", yes.clone()),
                        ("swappable", yes.clone()),
                        ("damage_on_hurt", yes),
                        ("equip_on_interact", no.clone()),
                        ("can_be_sheared", no),
                        ("shearing_sound", full("item.shears.snip")),
                    ],
                );
            }
            "repairable" => single(c, "items"),
            "blocks_attacks" => {
                for r in list_mut(c, "damage_reductions") {
                    single(r, "type");
                    usual(r, &[("horizontal_blocking_angle", Tag::Float(90.0))]);
                }
                let whole = |c: &Compound| matches!(c.get("damage_reductions"), Some(Tag::List(l)) if l.len() == 1 && l[0] == fields([("base", Some(Tag::Float(0.0))), ("factor", Some(Tag::Float(1.0)))]));
                if whole(c) {
                    c.remove("damage_reductions");
                }
                let wear = fields([("threshold", Some(Tag::Float(1.0))), ("base", Some(Tag::Float(0.0))), ("factor", Some(Tag::Float(1.0)))]);
                usual(c, &[("block_delay_seconds", Tag::Float(0.0)), ("disable_cooldown_scale", Tag::Float(1.0)), ("item_damage", wear)]);
            }
            "custom_model_data" => usual(c, &[("floats", none()), ("flags", none()), ("strings", none()), ("colors", none())]),
            "tooltip_display" => usual(c, &[("hide_tooltip", no), ("hidden_components", none())]),
            "fireworks" => {
                list_mut(c, "explosions").for_each(neat_explosion);
                usual(c, &[("flight_duration", no), ("explosions", none())]);
            }
            "firework_explosion" => neat_explosion(c),
            "lodestone_tracker" => usual(c, &[("tracked", yes)]),
            "written_book_content" => usual(c, &[("generation", no.clone()), ("resolved", no), ("pages", none())]),
            "writable_book_content" => usual(c, &[("pages", none())]),
            _ => {}
        },
        Tag::List(l) => {
            for c in l.iter_mut().filter_map(|t| if let Tag::Compound(c) = t { Some(c) } else { None }) {
                match name {
                    "suspicious_stew_effects" => usual(c, &[("duration", Tag::Int(160))]),
                    "can_place_on" | "can_break" => single(c, "blocks"),
                    _ => {}
                }
            }
            if matches!(name, "can_place_on" | "can_break") && l.len() == 1 {
                return Some(l.remove(0));
            }
        }
        _ => {}
    }
    Some(v)
}

/// A stack out of a client's creative inventory.
pub fn untrusted(r: &mut PacketReader) -> Option<ItemStack> {
    read(r, true, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::cmd_items::parse_item_arg;
    use atomic_protocol::types::PacketWriter;

    /// What is written is read back the same.
    #[test]
    fn there_and_back() {
        super::super::components::install();
        for s in [
            "goat_horn[instrument=\"minecraft:sing_goat_horn\"]",
            "firework_rocket[fireworks={flight_duration:3b,explosions:[{shape:\"star\",colors:[I;1,2],has_trail:1b}]}]",
            "potion[potion_contents={potion:\"minecraft:swiftness\",custom_color:5,custom_effects:[{id:\"minecraft:glowing\",duration:20,amplifier:2b}]}]",
            "white_banner[banner_patterns=[{pattern:\"minecraft:stripe_top\",color:\"red\"}],item_name={text:\"a\",color:\"gold\"}]",
            "diamond_sword[enchantments={sharpness:3},damage=5,lore=[\"x\",\"y\"],attribute_modifiers=[{type:\"minecraft:armor\",id:\"a:b\",amount:2.0d,operation:\"add_value\",slot:\"head\"}]]",
            "shulker_box[container=[{slot:2,item:{id:\"minecraft:stone\",count:3}}]]",
            "apple[consumable={consume_seconds:1.0f,on_consume_effects:[{type:\"minecraft:clear_all_effects\"}]},food={nutrition:2,saturation:1.5f}]",
        ] {
            let a = parse_item_arg(s).unwrap();
            let mut w = PacketWriter::new();
            atomic_protocol::packets::write_slot(&mut w, a);
            let bytes = w.into_bytes();
            let b = read(&mut PacketReader::new(&bytes), false, 0).unwrap_or_else(|| panic!("{s}"));
            let mut w = PacketWriter::new();
            atomic_protocol::packets::write_slot(&mut w, b);
            assert_eq!(bytes, w.into_bytes(), "{s}");
        }
    }

    /// Items and components in other components are made neat as well.
    #[test]
    fn inner_ones_are_neat() {
        super::super::components::install();
        for (s, want) in [
            ("stone[use_remainder={id:bowl}]", "{\"minecraft:use_remainder\": {id: \"minecraft:bowl\", count: 1}}"),
            ("stone[use_remainder={id:bowl,count:2,components:{food:{nutrition:2,saturation:1,can_always_eat:0b},use_remainder:{id:stick}}}]", "{\"minecraft:use_remainder\": {id: \"minecraft:bowl\", count: 2, components: {\"minecraft:food\": {nutrition: 2, saturation: 1.0f}, \"minecraft:use_remainder\": {id: \"minecraft:stick\", count: 1}}}}"),
            ("stone[can_place_on={blocks:stone,components:{damage:3}}]", "{\"minecraft:can_place_on\": {components: {\"minecraft:damage\": 3}, blocks: \"minecraft:stone\"}}"),
            ("stone[can_break=[{blocks:[stone,dirt]},{blocks:[dirt],components:{\"minecraft:rarity\":rare}}]]", "{\"minecraft:can_break\": [{blocks: [\"minecraft:stone\", \"minecraft:dirt\"]}, {components: {\"minecraft:rarity\": \"rare\"}, blocks: \"minecraft:dirt\"}]}"),
            ("stone[can_break={predicates:[{blocks:dirt,state:{a:b}}]}]", "{\"minecraft:can_break\": {state: {a: \"b\"}, blocks: \"minecraft:dirt\"}}"),
        ] {
            let nbt = super::super::entity_nbt::item_nbt(&parse_item_arg(s).unwrap());
            assert_eq!(super::super::nbt::to_snbt(nbt.get("components").unwrap()), want, "{s}");
        }
    }

    /// As many items as the limit has room for can stand in one another, and no more.
    #[test]
    fn items_nest_up_to_the_limit() {
        super::super::components::install();
        let id = |n: &str| atomic_data::DATA_COMPONENTS.iter().position(|c| *c == n).unwrap() as u8;
        let (items, rare) = (MAX_DEPTH / ITEM_LEVELS, (MAX_DEPTH - ITEM_LEVELS) / RARE_LEVELS);
        for (name, most) in [("bundle_contents", items), ("charged_projectiles", items), ("container", items), ("use_remainder", rare)] {
            let nested = |n: usize| {
                let mut b = vec![1, 1, 0, 0];
                for _ in 0..n {
                    let mut o = vec![1, 1, 1, 0, id(name)];
                    o.extend((name != "use_remainder").then_some(1));
                    o.append(&mut b);
                    b = o;
                }
                read(&mut PacketReader::new(&b), false, 0)
            };
            assert!(nested(most).is_some(), "{name}");
            assert!(nested(most + 1).is_none(), "{name}");
        }
        // Predicates of blocks with components that hold such predicates.
        let nested = |n: usize| {
            let mut b = vec![id("damage"), 0];
            for _ in 0..n {
                let mut o = vec![id("can_place_on"), 1, 0, 0, 0, 1];
                o.append(&mut b);
                o.push(0);
                b = o;
            }
            b.splice(0..0, [1, 1, 1, 0]);
            read(&mut PacketReader::new(&b), false, 0)
        };
        assert!(nested(rare).is_some());
        assert!(nested(rare + 1).is_none());
    }

    /// Values count from where they stand.
    #[test]
    fn values_nest_up_to_the_limit() {
        super::super::components::install();
        let id = |n: &str| atomic_data::DATA_COMPONENTS.iter().position(|c| *c == n).unwrap() as u8;
        let text = |n: usize| {
            let mut b = vec![1, 1, 1, 0, id("custom_name"), 9];
            b.extend([9, 0, 0, 0, 1].repeat(n - 1));
            b.extend([8, 0, 0, 0, 1, 0, 1, b'a']);
            read(&mut PacketReader::new(&b), false, 0)
        };
        assert!(text(MAX_DEPTH - ITEM_LEVELS).is_some());
        assert!(text(MAX_DEPTH - ITEM_LEVELS + 1).is_none());
        let effects = |n: usize| {
            let mut b = vec![1, 1, 1, 0, id("potion_contents"), 0, 0, 1, 1];
            (0..=n).for_each(|i| b.extend([0, 1, 0, 1, 1, (i < n) as u8]));
            b.push(0);
            read(&mut PacketReader::new(&b), false, 0)
        };
        assert!(effects(MAX_DEPTH - ITEM_LEVELS).is_some());
        assert!(effects(MAX_DEPTH - ITEM_LEVELS + 1).is_none());
    }
}

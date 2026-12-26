//! What worn and held items do to attributes: item attribute modifiers and enchantments with
//! attribute effects (`LivingEntity.collectEquipmentChanges`, `EnchantmentHelper.runLocationChangedEffects`).

use super::attributes::{self as at, AttrOverride, Modifier, Op};
use crate::mob_ai::WorldMob;
use crate::tenant::ConnectedPlayer;
use atomic_protocol::items::ItemStack;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::sync::OnceLock;

/// Main hand, off hand, feet, legs, chest, head.
pub type Equipment = [ItemStack; 6];

pub fn of_player(p: &ConnectedPlayer) -> Equipment {
    let s = &p.inventory.slots;
    [s[36 + (p.held_slot as usize % 9)], s[45], s[8], s[7], s[6], s[5]]
}

pub struct ItemMod {
    pub attr: u8,
    /// Bits of the equipment slots it works in.
    pub slots: u8,
    pub modifier: Modifier,
}

/// `EquipmentSlotGroup`
fn slot_mask(group: &str) -> u8 {
    match group {
        "any" => 0xFF,
        "mainhand" => 1,
        "offhand" => 2,
        "hand" => 3,
        "feet" => 4,
        "legs" => 8,
        "chest" => 16,
        "head" => 32,
        "armor" => 60 | 64,
        "body" => 64,
        "saddle" => 128,
        _ => 0,
    }
}

pub fn item_modifiers(item_id: i32) -> &'static [ItemMod] {
    static M: OnceLock<FxHashMap<i32, Vec<ItemMod>>> = OnceLock::new();
    let all = M.get_or_init(|| {
        let mut out = FxHashMap::default();
        for (name, l) in atomic_world::vdata::require("item_attributes").as_object().into_iter().flatten() {
            let Some(id) = atomic_data::item_id_by_name(name) else { continue };
            let mods = l.as_array().into_iter().flatten().filter_map(|m| {
                Some(ItemMod {
                    attr: at::attr_id(m[0].as_str()?)?,
                    slots: slot_mask(m[4].as_str()?),
                    modifier: Modifier { id: m[3].as_str()?.to_string(), amount: m[1].as_f64()?, op: Op::parse(m[2].as_str()?)? },
                })
            });
            out.insert(id as i32, mods.collect());
        }
        out
    });
    all.get(&item_id).map_or(&[], Vec::as_slice)
}

/// `Equippable.equipSound` of an item put into the slot it is made for.
pub fn equip_sound(item: &ItemStack, slot: usize) -> Option<String> {
    super::traits::equippable(item).filter(|e| e.slot == slot).map(|e| e.sound)
}

/// `attribute_modifiers` a stack has of its own.
fn own_modifiers(item: &ItemStack) -> Option<Vec<ItemMod>> {
    use super::nbt::Tag;
    let x = item.extra()?;
    x.components.iter().find(|(k, _)| k.trim_start_matches('!') == "attribute_modifiers")?;
    let t = super::traits::get(item, "attribute_modifiers");
    let l = match t.as_deref() {
        Some(Tag::Compound(c)) => c.get("modifiers").cloned(),
        t => t.cloned(),
    };
    let Some(Tag::List(l)) = l else { return Some(Vec::new()) };
    let one = |m: &super::nbt::Compound| {
        let s = |k: &str| m.get(k).and_then(Tag::as_str);
        let id = s("id")?;
        let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        Some(ItemMod {
            attr: at::attr_id(s("type")?)?,
            slots: slot_mask(s("slot").unwrap_or("any")),
            modifier: Modifier { id, amount: m.get("amount")?.as_f64()?, op: Op::parse(s("operation")?)? },
        })
    };
    Some(l.iter().filter_map(Tag::as_compound).filter_map(one).collect())
}

/// Name colour of an item (`ItemStack.getRarity`).
pub fn rarity_color(item: &ItemStack) -> &'static str {
    let r = atomic_world::vdata::require("item_rarity")[atomic_protocol::items::item_name(item.item_id)].as_str().unwrap_or("common");
    match (r, item.has_enchantments()) {
        ("common", false) => "white",
        ("uncommon", false) => "yellow",
        ("common" | "uncommon", true) | ("rare", false) => "aqua",
        _ => "light_purple",
    }
}

/// `LevelBasedValue.calculate`
fn level_value(v: &Value, level: i32) -> f32 {
    if let Some(n) = v.as_f64() {
        return n as f32;
    }
    let n = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
    match v["type"].as_str().unwrap_or("") {
        "linear" => n("base") + n("per_level_above_first") * (level - 1) as f32,
        "levels_squared" => (level * level) as f32 + n("added"),
        "fraction" => {
            let d = level_value(&v["denominator"], level);
            if d == 0.0 {
                0.0
            } else {
                level_value(&v["numerator"], level) / d
            }
        }
        "clamped" => level_value(&v["value"], level).clamp(n("min"), n("max")),
        "lookup" => match v["values"].get((level - 1) as usize) {
            Some(x) => x.as_f64().unwrap_or(0.0) as f32,
            None => level_value(&v["fallback"], level),
        },
        _ => 0.0,
    }
}

/// Slots of [`WorldMob::equipment`].
pub const SLOT_NAMES: [&str; 8] = ["mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle"];

struct EnchantMod {
    enchantment: &'static str,
    slots: u8,
    attr: u8,
    amount: &'static Value,
    op: Op,
    id: String,
}

fn enchant_modifiers() -> &'static [EnchantMod] {
    static M: OnceLock<Vec<EnchantMod>> = OnceLock::new();
    M.get_or_init(|| {
        let mut out = Vec::new();
        for name in atomic_world::vdata::list("enchantment/") {
            let d = atomic_world::vdata::require(&format!("enchantment/{name}"));
            let slots = d["slots"].as_array().into_iter().flatten().filter_map(Value::as_str).map(slot_mask).fold(0, |a, b| a | b);
            for m in d["effects"]["attributes"].as_array().into_iter().flatten() {
                let (Some(attr), Some(op)) =
                    (m["attribute"].as_str().and_then(at::attr_id), m["operation"].as_str().and_then(Op::parse))
                else {
                    continue;
                };
                let id = format!("minecraft:{}", m["id"].as_str().unwrap_or(""));
                out.push(EnchantMod { enchantment: name, slots, attr, amount: &m["amount"], op, id });
            }
        }
        out
    })
}

/// Add the modifiers of everything worn or held.
pub fn add_modifiers(list: &mut Vec<AttrOverride>, equipment: &[ItemStack]) {
    let mut put = |attr: u8, m: Modifier| {
        let o = at::get_mut(list, attr);
        o.modifiers.retain(|x| x.id != m.id);
        o.modifiers.push(m);
    };
    for (k, item) in equipment.iter().enumerate().filter(|(_, i)| !i.is_empty()) {
        // ItemStack.isBroken: nothing worn out counts
        if item.damage > 0 && item.damage as i32 >= item.max_damage() as i32 && item.is_damageable() {
            continue;
        }
        let own = own_modifiers(item);
        for m in own.as_deref().unwrap_or_else(|| item_modifiers(item.item_id)).iter().filter(|m| m.slots >> k & 1 != 0) {
            put(m.attr, m.modifier.clone());
        }
        if item.enchant_bits == 0 {
            continue;
        }
        for m in enchant_modifiers().iter().filter(|m| m.slots >> k & 1 != 0) {
            let level = item.enchant_level_by_name(m.enchantment);
            if level > 0 {
                let id = format!("{}/{}", m.id, SLOT_NAMES[k]);
                put(m.attr, Modifier { id, amount: level_value(m.amount, level as i32) as f64, op: m.op });
            }
        }
    }
}

/// Whether anything worn or held changes an attribute.
pub fn changes(equipment: &[ItemStack], attr: u8) -> bool {
    let one = |(k, item): (usize, &ItemStack)| {
        !item.is_empty()
            && (item_modifiers(item.item_id).iter().any(|m| m.attr == attr && m.slots >> k & 1 != 0)
                || item.is_overflow()
                || item.enchant_bits != 0 && enchant_modifiers().iter().any(|m| m.attr == attr && m.slots >> k & 1 != 0 && item.enchant_level_by_name(m.enchantment) > 0))
    };
    equipment.iter().enumerate().any(one)
}

/// Own values, effects and equipment of a mob.
pub fn mob_attributes(m: &WorldMob) -> Vec<AttrOverride> {
    let mut out = match &m.ext {
        Some(e) => {
            at::with_effect_modifiers(&e.attributes, &e.effects.applied())
        }
        None => Vec::new(),
    };
    if let Some(e) = &m.equipment {
        add_modifiers(&mut out, &e[..]);
        if let Some(a) = m.ai.as_ref().filter(|a| a.soul > 0) {
            super::enchants::soul_speed(&mut out, a.soul);
        }
        let h = at::AttrHolder::Mob(m.entity_type_id);
        out.retain(|o| at::has_attribute(h, o.attr));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn armor_and_enchantments() {
        let item = |n: &str| ItemStack::new(atomic_data::item_id_by_name(n).unwrap() as i32, 1);
        let mut e: Equipment = [ItemStack::EMPTY; 6];
        e[0] = item("diamond_pickaxe");
        let id = atomic_data::ENCHANTMENTS.iter().position(|e| e.name == "efficiency").unwrap();
        e[0].set_enchant(id as u8, 5);
        e[4] = item("netherite_chestplate");
        let mut l = Vec::new();
        add_modifiers(&mut l, &e);
        let v = |a: u8| at::compute_value(at::AttrHolder::Player, a, at::get(&l, a));
        assert_eq!((v(0), v(1)), (8.0, 3.0));
        assert_eq!(v(20), 26.0);
        assert!((v(4) - 1.2).abs() < 1.0e-6);
    }
}

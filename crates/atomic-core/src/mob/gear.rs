//! What mobs pick up and put on (`Mob.pickUpItem`, `equipItemIfPossible`).

use super::goals::Tempt;
use super::Cx;
use crate::mob_ai::WorldMob;
use crate::vanilla::attributes::{attr, Op};
use crate::vanilla::equipment::item_modifiers;
use crate::vanilla::mob_interact::slot_for;
use atomic_protocol::items::{item_name, ItemStack};

/// `getPreferredWeaponType`
fn preferred(m: &WorldMob) -> Option<&'static str> {
    Some(match m.def().name {
        "skeleton" | "stray" | "bogged" => "skeleton_preferred_weapons",
        "drowned" => "drowned_preferred_weapons",
        "piglin" if !m.is_baby => "piglin_preferred_weapons",
        "pillager" => "pillager_preferred_weapons",
        _ => return None,
    })
}

/// `getApproximateAttributeWith`
fn with_item(m: &WorldMob, a: u8, s: &ItemStack, slot: usize) -> f64 {
    let own = crate::vanilla::attributes::get(m.ext.as_ref().map_or(&[], |e| &e.attributes), a).and_then(|o| o.base);
    let holder = crate::vanilla::attributes::AttrHolder::Mob(m.entity_type_id);
    let base = own.unwrap_or_else(|| {
        if crate::vanilla::attributes::has_attribute(holder, a) { crate::vanilla::attributes::default_base(holder, a) } else { 0.0 }
    });
    let mut v = base;
    for i in item_modifiers(s.item_id).iter().filter(|i| i.attr == a && i.slots >> slot & 1 != 0) {
        v += match i.modifier.op {
            Op::AddValue => i.modifier.amount,
            Op::AddMultipliedBase => i.modifier.amount * base,
            Op::AddMultipliedTotal => i.modifier.amount * v,
        };
    }
    v
}

/// `canReplaceEqualItem`
fn better_kept(new: &ItemStack, old: &ItemStack) -> bool {
    let (a, b) = (new.all_enchantments().len(), old.all_enchantments().len());
    if a != b {
        return a > b;
    }
    if new.damage != old.damage {
        return new.damage < old.damage;
    }
    new.component("custom_name").is_some() && old.component("custom_name").is_none()
}

/// `canReplaceCurrentItem`
pub fn replaces(m: &WorldMob, new: &ItemStack, old: &ItemStack, slot: usize) -> bool {
    let bound = !old.is_empty() && old.enchant_level_by_name("binding_curse") > 0;
    if m.def().name == "piglin" {
        if bound {
            return false;
        }
        if let Some(r) = super::piglins::prefers(m, new, old) {
            return r;
        }
    }
    if old.is_empty() {
        return true;
    }
    if (2..6).contains(&slot) {
        if bound {
            return false;
        }
        let of = |a: u8| (with_item(m, a, new, slot), with_item(m, a, old, slot));
        let ((a, b), (c, d)) = (of(attr::ARMOR), of(attr::ARMOR_TOUGHNESS));
        return if a != b { a > b } else if c != d { c > d } else { better_kept(new, old) };
    }
    if slot != 0 {
        return false;
    }
    if let Some(t) = preferred(m) {
        let is = |s: &ItemStack| Tempt::Tag(t).is(s.item_id);
        if is(old) != is(new) {
            return is(new);
        }
    }
    let (a, b) = (with_item(m, attr::ATTACK_DAMAGE, new, slot), with_item(m, attr::ATTACK_DAMAGE, old, slot));
    if a != b { a > b } else { better_kept(new, old) }
}

/// `canHoldItem`
pub fn can_hold(m: &WorldMob, s: &ItemStack) -> bool {
    match m.def().name {
        "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" => !(m.is_baby && m.vehicle.is_some() && Tempt::Tag("eggs").is(s.item_id)),
        "wither_skeleton" => !Tempt::Tag("wither_skeleton_disliked_weapons").is(s.item_id),
        _ => true,
    }
}

/// `equipItemIfPossible`; what it has taken of the stack.
pub fn equip(c: &mut Cx, s: ItemStack) -> ItemStack {
    if s.is_empty() {
        return ItemStack::EMPTY;
    }
    let mut slot = match slot_for(c.name(), &s) {
        // Only animals wear those.
        Some(6 | 7) => return ItemStack::EMPTY,
        Some(k) => k,
        None if crate::vanilla::traits::has(&s, "equippable") => return ItemStack::EMPTY,
        None => 0,
    };
    let mut old = c.m().worn(slot);
    let mut may = replaces(c.m(), &s, &old, slot);
    if (2..6).contains(&slot) && !may {
        slot = 0;
        old = c.m().worn(0);
        may = old.is_empty();
    }
    if !may || !can_hold(c.m(), &s) {
        return ItemStack::EMPTY;
    }
    let chance = c.m().drop_chance(slot);
    if !old.is_empty() && (c.rng().f32() - 0.1).max(0.0) < chance {
        let p = c.pos();
        c.rt.spawn_dropped_item_locked(c.g, c.dim, old, p[0], p[1], p[2]);
    }
    let one = ItemStack { count: if slot >= 2 { 1 } else { s.count }, ..s };
    let m = c.mm();
    m.wear(slot, one);
    m.always_drop(slot);
    m.ext_mut().persistence_required = true;
    if crate::vanilla::equipment::equip_sound(&one, slot).is_some() {
        let id = c.id;
        c.rt.equip_sound(c.g, id, slot, &one);
    }
    one
}

/// `wantsToPickUp` of those that take what they can use.
pub fn wants(m: &WorldMob, s: &ItemStack) -> bool {
    match m.def().name {
        "zombie" | "husk" | "drowned" | "zombie_villager" if item_name(s.item_id) == "glow_ink_sac" => false,
        "piglin_brute" => item_name(s.item_id) == "golden_axe",
        _ => can_hold(m, s),
    }
}

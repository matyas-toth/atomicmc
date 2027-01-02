//! `BundleItem` and `BundleContents`: stacks in a stack, put in and taken out by clicking, thrown out by using.

use super::menu::{may_change, safe_insert, try_remove, ClickHooks, MenuType};
use super::nbt::{Compound, Tag};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{item_name, ItemStack};

/// How long a bundle can be emptied in one go.
pub const USE_TICKS: u64 = 200;

pub fn is_bundle(s: &ItemStack) -> bool {
    let n = item_name(s.item_id);
    !s.is_empty() && (n == "bundle" || n.ends_with("_bundle"))
}

/// A share of a full bundle: numerator and denominator.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Share(i128, i128);

impl Share {
    fn new(n: i128, d: i128) -> Self {
        let (mut a, mut b) = (n.abs(), d);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Share(n / a.max(1), d / a.max(1))
    }

    fn plus(self, o: Share, times: i128) -> Self {
        Share::new(self.0 * o.1 + o.0 * times * self.1, self.1 * o.1)
    }

    /// How many times `o` fits into what is left of a bundle.
    fn room(self, o: Share) -> u32 {
        (((self.1 - self.0) * o.1) / (self.1 * o.0)).clamp(0, 255) as u32
    }
}

/// `BundleContents.getWeight`
fn weight(s: &ItemStack) -> Share {
    if let Some(l) = inside(s) {
        return total(&l).plus(Share(1, 16), 1);
    }
    let bees = super::traits::get(s, "bees").is_some_and(|t| matches!(&*t, Tag::List(l) if !l.is_empty()));
    if bees { Share(1, 1) } else { Share(1, s.max_stack_size().max(1) as i128) }
}

fn total(l: &[ItemStack]) -> Share {
    l.iter().fold(Share(0, 1), |t, s| t.plus(weight(s), s.count as i128))
}

/// What a stack has in its `bundle_contents`, if it can have any.
pub fn inside(s: &ItemStack) -> Option<Vec<ItemStack>> {
    match &*super::traits::get(s, "bundle_contents")? {
        Tag::List(l) => Some(l.iter().filter_map(Tag::as_compound).filter_map(super::cmd_data::item_from_nbt).collect()),
        _ => None,
    }
}

fn put(s: &mut ItemStack, l: &[ItemStack]) {
    let mut c = Compound::new();
    c.put("bundle_contents", Tag::List(l.iter().map(|s| Tag::Compound(super::entity_nbt::item_nbt(s))).collect()));
    let _ = super::cmd_items::apply_components(s, &c);
}

/// `BUNDLE_CONTENTS.setContents`: what does not fit is lost.
pub(super) fn fill(s: &mut ItemStack, new: impl Iterator<Item = ItemStack>) {
    let mut l = Vec::new();
    for mut s in new {
        insert(&mut l, &mut s);
    }
    put(s, &l);
}

/// `canItemBeInBundle`
fn fits(s: &ItemStack) -> bool {
    !s.is_empty() && !item_name(s.item_id).ends_with("shulker_box")
}

fn room(l: &[ItemStack], s: &ItemStack) -> u32 {
    if fits(s) { total(l).room(weight(s)) } else { 0 }
}

/// `Mutable.tryInsert`: how many went in.
fn insert(l: &mut Vec<ItemStack>, s: &mut ItemStack) -> u8 {
    let n = room(l, s).min(s.count as u32) as u8;
    if n == 0 {
        return 0;
    }
    let same = |o: &ItemStack| s.max_stack_size() > 1 && ItemStack { count: s.count, ..*o } == *s;
    let had = l.iter().position(same).map_or(0, |i| l.remove(i).count);
    l.insert(0, ItemStack { count: had.saturating_add(n), ..*s });
    s.count -= n;
    if s.count == 0 {
        *s = ItemStack::EMPTY;
    }
    n
}

fn take(l: &mut Vec<ItemStack>, picked: Option<i32>) -> Option<ItemStack> {
    let i = picked.filter(|i| (0..l.len() as i32).contains(i)).unwrap_or(0);
    (!l.is_empty()).then(|| l.remove(i as usize))
}

const IN: &str = "item.bundle.insert";
const FULL: &str = "item.bundle.insert_fail";
const OUT: &str = "item.bundle.remove_one";

/// `tryItemClickBehaviourOverride`: whether the click was about a bundle.
pub(super) fn click(mt: MenuType, slots: &mut [ItemStack], carried: &mut ItemStack, i: usize, primary: bool, hooks: &mut ClickHooks) -> bool {
    if let Some(mut l) = Some(&*carried).filter(|c| is_bundle(c)).and_then(inside) {
        let item = slots[i];
        if primary && !item.is_empty() {
            let mut n = 0;
            let most = room(&l, &item);
            if let Some(mut s) = try_remove(mt, slots, i, item.count, most, hooks.result_locked).filter(|_| most > 0) {
                n = insert(&mut l, &mut s);
                if mt.is_result(i) {
                    (hooks.on_result_taken)(slots);
                }
            }
            hooks.sound = Some(if n > 0 { IN } else { FULL });
        } else if !primary && item.is_empty() {
            if let Some(s) = take(&mut l, None) {
                let mut left = safe_insert(mt, slots, i, s, s.count);
                if left.is_empty() {
                    hooks.sound = Some(OUT);
                } else {
                    insert(&mut l, &mut left);
                }
            }
        } else {
            return clicked_on(mt, slots, carried, i, primary, hooks);
        }
        put(carried, &l);
        (hooks.on_changed)(slots);
        return true;
    }
    clicked_on(mt, slots, carried, i, primary, hooks)
}

/// `overrideOtherStackedOnMe`
fn clicked_on(mt: MenuType, slots: &mut [ItemStack], carried: &mut ItemStack, i: usize, primary: bool, hooks: &mut ClickHooks) -> bool {
    if !is_bundle(&slots[i]) {
        return false;
    }
    if primary == carried.is_empty() {
        *hooks.picked = None;
        return false;
    }
    let Some(mut l) = inside(&slots[i]) else { return false };
    let may = may_change(mt, slots, i, hooks.result_locked);
    if primary {
        let n = if may { insert(&mut l, carried) } else { 0 };
        hooks.sound = Some(if n > 0 { IN } else { FULL });
    } else if may {
        let picked = hooks.picked.take().filter(|p| p.0 == i).map(|p| p.1);
        if let Some(s) = take(&mut l, picked) {
            hooks.sound = Some(OUT);
            *carried = s;
        }
    }
    put(&mut slots[i], &l);
    (hooks.on_changed)(slots);
    true
}

/// `toggleSelectedItem`
pub fn toggle(picked: Option<(usize, i32)>, slot: usize, s: &ItemStack, index: i32) -> Option<(usize, i32)> {
    let was = picked.filter(|p| p.0 == slot).map(|p| p.1);
    let n = inside(s).filter(|_| is_bundle(s))?.len() as i32;
    ((0..n).contains(&index) && was != Some(index)).then_some((slot, index))
}

impl TenantRuntime {
    /// The three sounds of clicking, which the one who clicks makes itself.
    pub(crate) fn bundle_sound(&self, g: &mut TenantInner, eid: i32, name: &str) {
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return };
        let (v, p) = if name == FULL { (1.0, 1.0) } else { (0.8, 0.8 + g.world_for_mut(dim).rand_f32() * 0.4) };
        self.player_sound(g, eid, name, 7, v, p, true);
    }

    /// `BundleItem.onUseTick`
    pub(crate) fn bundle_tick(&self, g: &mut TenantInner, eid: i32, hand: u8, elapsed: u64) {
        let left = USE_TICKS + 1 - elapsed.min(USE_TICKS);
        if elapsed != 1 && !(left < USE_TICKS - 10 && left % 2 == 0) {
            return;
        }
        let mut s = self.hand_item(g, eid, hand);
        let Some(mut l) = inside(&s) else { return };
        let Some(out) = take(&mut l, None) else { return };
        self.bundle_sound(g, eid, OUT);
        put(&mut s, &l);
        self.set_hand_item(g, eid, hand, s);
        self.throw_item(g, eid, out, false);
        self.award_dropped(g, eid, &out);
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, at) = (p.dimension, [p.x, p.y, p.z].map(|v| v.floor() + 0.5));
        let pitch = 0.8 + g.world_for_mut(dim).rand_f32() * 0.4;
        g.play_sound(dim, (at[0], at[1], at[2]), "item.bundle.drop_contents", 7, 0.8, pitch, None, self.compression());
        self.award_used(g, eid, &s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(n: &str, c: u8) -> ItemStack {
        ItemStack::new(atomic_data::item_id_by_name(n).unwrap() as i32, c)
    }

    #[test]
    fn takes_a_stack_of_everything_together() {
        let mut l = Vec::new();
        assert_eq!(insert(&mut l, &mut st("stone", 40)), 40);
        assert_eq!(insert(&mut l, &mut st("ender_pearl", 16)), 6);
        assert_eq!(insert(&mut l, &mut st("diamond_sword", 1)), 0);
        assert_eq!(insert(&mut l, &mut st("shulker_box", 1)), 0);
        let mut b = st("bundle", 1);
        put(&mut b, &l);
        assert_eq!(inside(&b).unwrap(), l);
        assert_eq!(l[0], st("ender_pearl", 6));
    }

    #[test]
    fn a_bundle_in_a_bundle_weighs_a_little_more() {
        let mut inner = st("bundle", 1);
        put(&mut inner, &[st("stone", 32)]);
        let mut l = vec![inner];
        assert_eq!(insert(&mut l, &mut st("stone", 64)), 28);
        put(&mut inner, &[]);
        assert_eq!(inner, st("bundle", 1));
    }
}

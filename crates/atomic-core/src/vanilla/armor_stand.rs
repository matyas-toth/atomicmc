//! Armor stands: living entities without a mind that hold things and break like blocks.

use super::container::one;
use super::damage_data::tag;
use super::mob_interact::{slot_for, R};
use super::nbt::{Compound, Tag};
use super::cmd_misc::MobHurt;
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::encode_entity_event;
use atomic_protocol::types::BlockPos;

pub const SMALL: u8 = 1;
pub const ARMS: u8 = 4;
pub const NO_PLATE: u8 = 8;
pub const MARKER: u8 = 16;

/// How the pieces of a body are called in NBT, and how they are turned by default.
const POSE: [(&str, [f32; 3]); 6] = [
    ("Head", [0.0; 3]),
    ("Body", [0.0; 3]),
    ("LeftArm", [-10.0, 0.0, -10.0]),
    ("RightArm", [-15.0, 0.0, 10.0]),
    ("LeftLeg", [-1.0, 0.0, -1.0]),
    ("RightLeg", [1.0, 0.0, 1.0]),
];

/// `EquipmentSlot.getFilterBit(0)` by slot of [`WorldMob::equipment`].
const FILTER: [u32; 6] = [0, 5, 1, 2, 3, 4];

/// What it leaves behind when it breaks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Break {
    #[default]
    Gone,
    Equipment,
    All,
}

/// `ArmorStand`
#[derive(Debug, Clone)]
pub struct Stand {
    /// `DATA_CLIENT_FLAGS`
    pub flags: u8,
    pub invisible: bool,
    pub disabled: i32,
    pub pose: [[f32; 3]; 6],
    last_hit: i64,
    how: Break,
    gone: bool,
}

impl Default for Stand {
    fn default() -> Self {
        Stand { flags: 0, invisible: false, disabled: 0, pose: POSE.map(|p| p.1), last_hit: 0, how: Break::Gone, gone: false }
    }
}

impl Stand {
    /// `hasPhysics` as far as the stand itself decides.
    pub fn marker(&self) -> bool {
        self.flags & MARKER != 0
    }

    pub fn arms(&self) -> bool {
        self.flags & ARMS != 0
    }

    /// `isDisabled`
    fn closed(&self, slot: usize) -> bool {
        self.disabled & 1 << FILTER[slot] != 0 || slot < 2 && !self.arms()
    }

    /// Hit for the last time.
    pub fn broken(&self) -> bool {
        self.gone
    }

    pub fn pose_changed(&self, i: usize) -> bool {
        self.pose[i] != POSE[i].1
    }
}

pub fn is_stand(m: &WorldMob) -> bool {
    m.keep.as_ref().is_some_and(|k| k.stand.is_some())
}

pub fn stand(m: &WorldMob) -> Option<&Stand> {
    m.keep.as_ref()?.stand.as_deref()
}

/// `readAdditionalSaveData`
pub fn load(m: &mut WorldMob, nbt: &Compound) {
    let Some(s) = m.keep.as_mut().and_then(|k| k.stand.as_mut()) else { return };
    let on = |k: &str| nbt.get(k).and_then(Tag::as_f64).is_some_and(|v| v != 0.0);
    s.invisible = on("Invisible");
    s.flags = [("Small", SMALL), ("ShowArms", ARMS), ("NoBasePlate", NO_PLATE), ("Marker", MARKER)]
        .iter()
        .filter(|(k, _)| on(k))
        .fold(0, |f, (_, b)| f | b);
    s.disabled = nbt.get("DisabledSlots").and_then(Tag::as_f64).unwrap_or(0.0) as i32;
    if let Some(Tag::Compound(p)) = nbt.get("Pose") {
        for (i, (k, normal)) in POSE.iter().enumerate() {
            s.pose[i] = match p.get(k) {
                // Rotations: finite, within one turn
                Some(Tag::List(l)) if l.len() == 3 => {
                    [0, 1, 2].map(|j| l[j].as_f64().map_or(0.0, |v| if (v as f32).is_finite() { v as f32 % 360.0 } else { 0.0 }))
                }
                _ => *normal,
            };
        }
    }
    let small = s.flags & SMALL != 0;
    m.is_baby = small;
}

/// `addAdditionalSaveData`
pub fn save(m: &WorldMob, c: &mut Compound) {
    let Some(s) = stand(m) else { return };
    let mut b = |k: &str, v: bool| {
        c.put(k, Tag::Byte(v as i8));
    };
    b("Invisible", s.invisible);
    b("Small", s.flags & SMALL != 0);
    b("ShowArms", s.arms());
    c.put("DisabledSlots", Tag::Int(s.disabled));
    c.put("NoBasePlate", Tag::Byte((s.flags & NO_PLATE != 0) as i8));
    if s.marker() {
        c.put("Marker", Tag::Byte(1));
    }
    let mut pose = Compound::new();
    for (i, (k, _)) in POSE.iter().enumerate().filter(|(i, _)| s.pose_changed(*i)) {
        pose.put(*k, Tag::List(s.pose[i].iter().map(|v| Tag::Float(*v)).collect()));
    }
    c.put("Pose", Tag::Compound(pose));
}

impl TenantRuntime {
    /// `ArmorStand.interactAt`; `y` is the height of the click.
    pub(crate) fn use_armor_stand(&self, g: &mut TenantInner, eid: i32, id: i32, hand: u8, y: f64) -> R {
        let held = self.hand_item(g, eid, hand);
        let mode = g.players.get(&eid).map_or(0, |p| p.gamemode);
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return R::Pass };
        let Some(s) = stand(m) else { return R::Pass };
        let named = !held.is_empty() && atomic_protocol::items::item_name(held.item_id) == "name_tag";
        if s.marker() || named {
            return R::Pass;
        }
        if mode == 3 {
            return R::Success;
        }
        let has = |k: usize| !m.worn(k).is_empty();
        // getEquipmentSlotForItem
        let own = slot_for("armor_stand", &held).filter(|k| *k < 6 && !s.closed(*k)).unwrap_or(0);
        let slot = if held.is_empty() {
            // getClickedSlot
            let small = s.flags & SMALL != 0;
            let d = y / (crate::mob::attribute(m, super::attributes::attr::SCALE) * if small { 0.5 } else { 1.0 });
            let part = |from: f64, len: f64| d >= from && d < from + len;
            let clicked = if part(0.1, if small { 0.8 } else { 0.45 }) && has(2) {
                2
            } else if part(0.9 + if small { 0.3 } else { 0.0 }, if small { 1.0 } else { 0.7 }) && has(4) {
                4
            } else if part(0.4, if small { 1.0 } else { 0.8 }) && has(3) {
                3
            } else if d >= 1.6 && has(5) {
                5
            } else if !has(0) && has(1) {
                1
            } else {
                0
            };
            let k = if s.closed(clicked) { own } else { clicked };
            if !has(k) {
                return R::Pass;
            }
            k
        } else {
            if s.closed(own) {
                return R::Fail;
            }
            own
        };
        // swapItem
        let there = m.worn(slot);
        if s.disabled & 1 << (FILTER[slot] + if there.is_empty() { 16 } else { 8 }) != 0 {
            return R::Pass;
        }
        let creative = mode == 1 && there.is_empty() && !held.is_empty();
        let put = if creative || held.count > 1 { one(&held) } else { held };
        if !creative && held.count > 1 && !there.is_empty() {
            return R::Pass;
        }
        if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
            m.wear(slot, put);
        }
        if !creative {
            if held.count > 1 {
                self.set_hand_item(g, eid, hand, ItemStack { count: held.count - 1, ..held });
            } else {
                self.set_hand_item(g, eid, hand, there);
            }
        }
        if !put.is_empty() && slot_for("armor_stand", &put) == Some(slot) {
            self.equip_sound(g, id, slot, &put);
        }
        R::Server
    }

    /// `ArmorStand.hurtServer`; `died` when it is to be taken away.
    pub(crate) fn hurt_stand(&self, g: &mut TenantInner, i: usize, tags: u64, by: Option<i32>) -> MobHurt {
        let is = |t: u64| tags & t != 0;
        let now = g.meta.world_age;
        let player = by.and_then(|p| g.players.get(&p)).map(|p| p.gamemode);
        if by.is_some() && player.is_none() && !g.gamerules.get_bool(super::gamerules::rule::MOB_GRIEFING) {
            return MobHurt::default();
        }
        let m = &mut g.mobs[i];
        let burning = m.fire_ticks > 0;
        let health = m.health;
        let protected = m.ext.as_ref().is_some_and(|e| e.invulnerable);
        let Some(s) = m.keep.as_mut().and_then(|k| k.stand.as_mut()) else { return MobHurt::default() };
        let dies = |s: &mut Stand, hurt: bool| {
            s.gone = true;
            MobHurt { hurt, died: true, ..Default::default() }
        };
        if is(tag::BYPASSES_INVULNERABILITY) {
            s.how = Break::Gone;
            return dies(s, false);
        }
        if protected && player != Some(1) || s.marker() {
            return MobHurt::default();
        }
        if is(tag::IS_EXPLOSION) {
            s.how = Break::Equipment;
            return dies(s, false);
        }
        // causeDamage
        let loses = |g: &mut TenantInner, n: f32| {
            let left = health - n;
            if left <= 0.5 {
                if let Some(s) = g.mobs[i].keep.as_mut().and_then(|k| k.stand.as_mut()) {
                    s.how = Break::Equipment;
                    return dies(s, false);
                }
            }
            g.mobs[i].health = left;
            let id = g.mobs[i].entity_id;
            g.entity_event(atomic_world::sculk::Event::EntityDamage, id, by.unwrap_or(-1));
            MobHurt::default()
        };
        if is(tag::IGNITES_ARMOR_STANDS) {
            if burning {
                return loses(g, 0.15);
            }
            m.fire_ticks = 100;
            return MobHurt::default();
        }
        if is(tag::BURNS_ARMOR_STANDS) && health > 0.5 {
            return loses(g, 4.0);
        }
        let kills = is(tag::ALWAYS_KILLS_ARMOR_STANDS);
        if !is(tag::CAN_BREAK_ARMOR_STAND) && !kills || player == Some(2) {
            return MobHurt::default();
        }
        let id = m.entity_id;
        if player == Some(1) {
            s.how = Break::Gone;
            let r = dies(s, true);
            self.stand_breaks(g, i);
            return r;
        }
        if now - s.last_hit > 5 && !kills {
            s.last_hit = now;
            g.to_watchers(id, encode_entity_event(id, 32, self.compression()));
            g.entity_event(atomic_world::sculk::Event::EntityDamage, id, by.unwrap_or(-1));
            return MobHurt { hurt: true, ..Default::default() };
        }
        s.how = Break::All;
        let r = dies(s, true);
        self.stand_breaks(g, i);
        r
    }

    /// Its particles, and the sound when nothing falls out.
    fn stand_breaks(&self, g: &mut TenantInner, i: usize) {
        let m = &g.mobs[i];
        let (w, h, _) = crate::mob::dims(m);
        let at = [m.x, m.y + h * 0.666_666_666_666_666_6, m.z];
        let (dim, pos) = (m.dimension, (m.x, m.y, m.z));
        if stand(m).is_some_and(|s| s.how == Break::Gone) {
            g.play_sound(dim, pos, "entity.armor_stand.break", 6, 1.0, 1.0, None, self.compression());
        }
        let planks = atomic_data::default_state_by_name("oak_planks").unwrap_or(0);
        let delta = [w as f32 / 4.0, h as f32 / 4.0, w as f32 / 4.0];
        self.particles(g, dim, ("block", Some(planks as i32)), at, 10, delta, 0.05);
    }

    /// What is left of one that is gone (`brokenByPlayer`, `brokenByAnything`).
    pub(crate) fn drop_stand(&self, g: &mut TenantInner, m: &WorldMob) {
        let how = stand(m).map_or(Break::Gone, |s| s.how);
        if how == Break::Gone {
            return;
        }
        let dim = m.dimension;
        let pos = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
        if how == Break::All {
            if let Some(id) = atomic_data::item_id_by_name("armor_stand") {
                let mut s = ItemStack::new(id as i32, 1);
                s.set_custom_name(m.custom_name().map(str::to_string));
                self.pop_resource(g, dim, pos, s);
            }
        }
        g.play_sound(dim, (m.x, m.y, m.z), "entity.armor_stand.break", 6, 1.0, 1.0, None, self.compression());
        for s in m.equipment.iter().flat_map(|e| e.iter()).filter(|s| !s.is_empty()) {
            self.pop_resource(g, dim, BlockPos::new(pos.x, pos.y + 1, pos.z), *s);
        }
    }
}

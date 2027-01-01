//! Mobs that become another kind of mob (`Mob.convertTo`), and the clocks of those that do so in
//! water and powder snow.

use super::birth;
use super::raids::{note, set_note};
use super::{Cx, Rng};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::nbt::Tag;
use uuid::Uuid;

/// `ConversionParams`: what the new mob takes over besides what it always does.
#[derive(Debug, Clone, Copy)]
pub struct Takes {
    /// `keepEquipment`
    pub gear: bool,
    /// `preserveCanPickUpLoot`
    pub loot: bool,
}

impl Takes {
    pub const ALL: Takes = Takes { gear: true, loot: true };
    pub const NOTHING: Takes = Takes { gear: false, loot: false };
}

/// Kinds `setBaby` makes smaller.
fn has_babies(m: &WorldMob) -> bool {
    grows_up(m)
        || matches!(
            m.def().name,
            "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" | "piglin" | "zoglin"
        )
}

/// `AgeableMob`, as far as mobs turn from or into one.
fn grows_up(m: &WorldMob) -> bool {
    matches!(m.def().name, "pig" | "villager" | "mooshroom" | "hoglin" | "cow" | "frog")
}

/// The start of `Zombie.tick` and `Skeleton.tick`; true when it is another mob now.
pub fn tick(c: &mut Cx) -> bool {
    match c.name() {
        "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" => soak(c),
        "skeleton" => freeze(c),
        _ => false,
    }
}

fn soak(c: &mut Cx) -> bool {
    const LEFT: &str = "DrownedConversionTime";
    let name = c.name();
    if let Some(left) = note(c.m(), LEFT).filter(|n| *n != -1) {
        set_note(c.mm(), LEFT, Tag::Int(left - 1));
        return left < 1 && drown(c, name);
    }
    if !matches!(name, "zombie" | "husk") {
        return false;
    }
    let a = c.aim();
    a.soaked = if a.eye_in_water { a.soaked + 1 } else { -1 };
    if a.soaked >= 600 {
        set_note(c.mm(), LEFT, Tag::Int(300));
    }
    false
}

/// `doUnderWaterConversion`
fn drown(c: &mut Cx, name: &str) -> bool {
    let (into, event) = if name == "husk" { ("zombie", 1041) } else { ("drowned", 1040) };
    let at = c.pos();
    let special = c.g.birth_at(c.dim, at, birth::Reason::Event).special;
    turn(c, into, event, |m, r| birth::handle_attributes(m, special, r))
}

fn freeze(c: &mut Cx) -> bool {
    const LEFT: &str = "StrayConversionTime";
    let left = note(c.m(), LEFT).filter(|n| *n != -1);
    if !c.ai().in_powder_snow {
        c.aim().soaked = -1;
        if left.is_some() {
            set_note(c.mm(), LEFT, Tag::Int(-1));
        }
        return false;
    }
    if let Some(left) = left {
        set_note(c.mm(), LEFT, Tag::Int(left - 1));
        return left < 1 && turn(c, "stray", 1048, |_, _| {});
    }
    c.aim().soaked += 1;
    if c.ai().soaked >= 140 {
        set_note(c.mm(), LEFT, Tag::Int(300));
    }
    false
}

fn turn(c: &mut Cx, into: &str, event: i32, after: impl FnOnce(&mut WorldMob, &mut Rng)) -> bool {
    let silent = c.m().ext.as_ref().is_some_and(|x| x.silent);
    let (i, at, mut r) = (c.i, c.block(), *c.rng());
    let Some(new) = c.rt.convert_mob(c.g, i, into, Takes::ALL) else { return false };
    if let Some(m) = super::index_of(c.g, new).map(|i| &mut c.g.mobs[i]) {
        after(m, &mut r);
    }
    if !silent {
        c.g.level_event(c.dim, event, at, 0, false, c.rt.compression());
    }
    true
}

impl TenantRuntime {
    /// `Mob.convertTo` with `ConversionType.SINGLE`: another kind of mob in the place of the one at `i`.
    pub(crate) fn convert_mob(&self, g: &mut TenantInner, i: usize, into: &str, takes: Takes) -> Option<i32> {
        let kind = atomic_data::entity_id_by_name(into)?;
        let m = &g.mobs[i];
        let old = m.entity_id;
        let uuid = Uuid::new_v4();
        let mut n = WorldMob::new(self.alloc_entity_id(), uuid, kind, m.dimension, m.x, m.y, m.z);
        (n.yaw, n.vx, n.vy, n.vz) = (m.yaw, m.vx, m.vy, m.vz);
        n.is_baby = m.is_baby && has_babies(&n);
        if grows_up(m) && grows_up(&n) {
            n.age = m.age;
            if let Some(f) = m.keep.as_ref().map(|k| k.forced_age).filter(|f| *f != 0) {
                n.keep_mut().forced_age = f;
            }
        } else if n.is_baby && grows_up(&n) {
            n.age = -24000;
        }
        n.baby_speed();
        if let Some(e) = &m.ext {
            let x = n.ext_mut();
            (x.custom_name, x.custom_name_visible) = (e.custom_name.clone(), e.custom_name_visible);
            (x.no_ai, x.persistence_required, x.silent) = (e.no_ai, e.persistence_required, e.silent);
            (x.invulnerable, x.no_gravity, x.tags) = (e.invulnerable, e.no_gravity, e.tags.clone());
            for e in &e.effects.list {
                if crate::vanilla::clouds::can_be_affected(&n, e.effect_id) {
                    // The attributes are new ones, so their modifiers are still to come.
                    let flags = e.flags & !crate::combat::effect_flag::LOADED;
                    n.ext_mut().effects.add_effect(crate::combat::ActiveEffect { flags, ..*e });
                }
            }
        }
        let doors = |m: &WorldMob| matches!(m.def().name, "zombie" | "husk" | "zombie_villager" | "zombified_piglin");
        let kept = m.keep.as_ref().and_then(|k| k.nbt.as_ref());
        for (k, wanted) in [
            ("data", true),
            ("CustomName", true),
            ("AbsorptionAmount", true),
            ("LeftHanded", true),
            ("CanBreakDoors", doors(m) && doors(&n)),
            ("drop_chances", takes.gear),
        ] {
            if let Some(v) = kept.and_then(|n| n.get(k)).filter(|_| wanted) {
                set_note(&mut n, k, v.clone());
            }
        }
        if takes.gear {
            n.equipment = m.equipment.clone();
        }
        if takes.loot && m.picks_up() {
            n.let_pick_up();
        }
        let new = self.add_mob(g, n);
        self.hand_over_riding(g, old, new);
        if let Some(h) = g.holder_of(old) {
            g.leashes.remove(&old);
            self.leash(g, new, h);
        }
        if let Some(c) = g.portals.crossings.get(&old).map(|c| c.cooldown).filter(|c| *c > 0) {
            g.portals.crossings.entry(new).or_default().cooldown = c;
        }
        let gone = super::index_of(g, old).map(|i| g.mobs.remove(i));
        if let Some(gone) = gone {
            self.move_member(g, &gone.uuid.to_string(), &uuid.to_string());
        }
        Some(new)
    }

    /// The team of `old` has `new` in its place.
    fn move_member(&self, g: &mut TenantInner, old: &str, new: &str) {
        let Some(t) = g.state.teams.iter_mut().find(|t| t.members.iter().any(|m| m == old)) else { return };
        t.members.retain(|m| m != old);
        t.members.push(new.to_string());
        let told =
            [t.packet(3, &[new.to_string()], self.compression()), t.packet(4, &[old.to_string()], self.compression())];
        for p in g.players.values() {
            for pkt in &told {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        g.survival_dirty = true;
    }
}

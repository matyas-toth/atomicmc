//! What enchantments do besides the attributes they give: after attacks, where somebody walks,
//! and with the experience one picks up (`EnchantmentHelper`).

use super::attributes::{attr_id, get_mut, AttrOverride, Modifier, Op};
use super::blast::{Blast, Interaction};
use super::damage_data::tag;
use super::living::{damage_id, player_attribute};
use super::player_hurt::Blame;
use crate::combat::effect_id;
use crate::mob::Rng;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_data::state_bits;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::encode_entity_event;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::sculk::Event;
use atomic_world::vredstone::tagged;
use atomic_world::Dimension;

/// Equipment slots in the order everything looks through them.
const EVENTS: [u8; 8] = [47, 48, 52, 51, 50, 49, 65, 68];

/// What somebody wears and holds, like [`super::equipment::SLOT_NAMES`].
pub fn worn(g: &TenantInner, id: i32) -> [ItemStack; 8] {
    let mut out = [ItemStack::EMPTY; 8];
    if let Some(p) = g.players.get(&id) {
        out[..6].copy_from_slice(&super::equipment::of_player(p));
    } else if let Some(e) = g.mobs.iter().find(|m| m.entity_id == id).and_then(|m| m.equipment.as_ref()) {
        out = **e;
    }
    out
}

/// `DamageSource.getWeaponItem`
pub fn weapon_of(g: &TenantInner, from: &Blame) -> ItemStack {
    let Some(d) = from.direct else { return ItemStack::EMPTY };
    match g.arrows.iter().find(|a| a.entity_id == d) {
        Some(a) => a.weapon,
        None => super::drops::who(g, d).weapon,
    }
}

/// `EnchantmentHelper.modifyArmorEffectiveness`: how much of the armor a weapon goes through.
pub fn breach(weapon: &ItemStack) -> f32 {
    0.15 * weapon.enchant_level_by_name("breach") as f32
}

/// `EnchantmentHelper.isImmuneToDamage`: frost walkers do not burn their feet.
pub fn immune(feet: &ItemStack, tags: u64) -> bool {
    tags & tag::BURN_FROM_STEPPING != 0 && tags & tag::BYPASSES_INVULNERABILITY == 0 && feet.enchant_level_by_name("frost_walker") > 0
}

/// `EnchantmentHelper.modifyDamage` on top of the plain damage.
pub fn damage_bonus(g: &TenantInner, weapon: &ItemStack, target: i32) -> f32 {
    if weapon.is_empty() || weapon.enchant_bits == 0 {
        return 0.0;
    }
    let kind = g.mobs.iter().find(|m| m.entity_id == target).map(|m| m.entity_type_id);
    let has = |t: &str| kind.is_some_and(|k| atomic_data::entity_tag_id_by_name(t).is_some_and(|t| atomic_data::entity_has_tag(t, k)));
    let level = |n: &str| weapon.enchant_level_by_name(n) as f32;
    let sharp = level("sharpness");
    let mut f = if sharp > 0.0 { 0.5 * sharp + 0.5 } else { 0.0 };
    for (name, foes) in [("smite", "sensitive_to_smite"), ("bane_of_arthropods", "sensitive_to_bane_of_arthropods"), ("impaling", "sensitive_to_impaling")] {
        let l = level(name);
        if l > 0.0 && has(foes) {
            f += 2.5 * l;
        }
    }
    f
}

/// `LivingEntity.decreaseAirSupply`: whether somebody can hold their breath for this tick.
pub fn holds_breath(bonus: f64, roll: f64) -> bool {
    bonus > 0.0 && roll >= 1.0 / (bonus + 1.0)
}

/// How fast soul speed of a level makes those who walk on souls.
pub fn soul_speed(l: &mut Vec<AttrOverride>, level: u8) {
    let id = "minecraft:enchantment.soul_speed/feet";
    let v = 0.0405f32 + 0.0105f32 * (level as f32 - 1.0);
    for (name, amount) in [("movement_speed", v as f64), ("movement_efficiency", 1.0)] {
        if let Some(a) = attr_id(name) {
            get_mut(l, a).modifiers.push(Modifier { id: id.into(), amount, op: Op::AddValue });
        }
    }
}

/// Somebody who may have magic boots.
struct Walker {
    id: i32,
    dim: Dimension,
    at: [f64; 3],
    size: [f64; 2],
    boots: ItemStack,
    on_ground: bool,
    rides: bool,
    flies: bool,
    speed: [f64; 3],
    ticks: u64,
    source: i32,
    active: u8,
}

fn flies(p: &ConnectedPlayer) -> bool {
    p.is_gliding || p.flying
}

/// `setArrowCount`, `setStingerCount`: something sticks in the one it hit.
pub fn sticks(g: &mut TenantInner, id: i32, sting: bool) {
    let s = match g.players.get_mut(&id) {
        Some(p) => &mut p.moves.stuck,
        None => match g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(|m| m.ai.as_mut()) {
            Some(a) => &mut a.darts,
            None => return,
        },
    };
    let n = if sting { &mut s.stings } else { &mut s.arrows };
    *n = n.saturating_add(1);
}

impl TenantRuntime {
    /// `LivingEntity.igniteForTicks`
    pub(crate) fn set_alight(&self, g: &mut TenantInner, id: i32, ticks: i32) {
        if let Some(p) = g.players.get(&id) {
            let t = (ticks as f64 * player_attribute(p, "burning_time")).ceil() as u16;
            if let Some(p) = g.players.get_mut(&id) {
                p.vitals.fire_ticks = p.vitals.fire_ticks.max(t);
            }
        } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
            crate::mob::set_alight(m, ticks);
        }
    }

    /// `EnchantmentHelper.doPostAttackEffectsWithItemSource`: what the weapon does to the victim,
    /// and what the victim's things do to the attacker.
    pub(crate) fn post_attack(&self, g: &mut TenantInner, victim: i32, from: &Blame, weapon: Option<ItemStack>) {
        let living = |g: &TenantInner, id: i32| g.players.contains_key(&id) || g.mobs.iter().any(|m| m.entity_id == id);
        let dim = match (g.players.get(&victim), g.mobs.iter().find(|m| m.entity_id == victim)) {
            (Some(p), _) => p.dimension,
            (_, Some(m)) => m.dimension,
            _ => return,
        };
        for (k, s) in worn(g, victim).iter().enumerate() {
            let level = s.enchant_level_by_name("thorns");
            if level == 0 || g.world_for_mut(dim).rand_f32() >= 0.15 * level as f32 {
                continue;
            }
            let Some(by) = from.by else { continue };
            let amount = 1.0 + 4.0 * g.world_for_mut(dim).rand_f32();
            self.pay_back(g, by, amount, victim);
            self.wear_slot(g, victim, k, 2);
        }
        let Some((by, s)) = from.by.filter(|b| living(g, *b)).zip(weapon.filter(|s| s.enchant_bits != 0)) else { return };
        let level = |n: &str| s.enchant_level_by_name(n) as i32;
        if from.direct == from.by {
            let (fire, bane) = (level("fire_aspect"), level("bane_of_arthropods"));
            if fire > 0 {
                self.set_alight(g, victim, fire * 80);
            }
            let r = g.world_for_mut(dim).rand_f32();
            if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == victim && bane > 0 && m.is_arthropod()) {
                let longest = 1.5 + 0.5 * (bane - 1) as f32;
                m.ext_mut().effects.add(effect_id::SLOWNESS, 3, ((1.5 + r * (longest - 1.5)) * 20.0).round() as i32);
            }
        }
        let gust = level("wind_burst");
        let falls = match (g.players.get(&by), g.mobs.iter().find(|m| m.entity_id == by)) {
            (Some(p), _) => Some(([p.x, p.y, p.z], p.vitals.fall_distance as f64)).filter(|_| !flies(p)),
            (_, Some(m)) => m.ai.as_ref().map(|a| ([m.x, m.y, m.z], a.fall_distance as f64)),
            _ => None,
        };
        if let Some((at, _)) = falls.filter(|f| gust > 0 && f.1 >= 1.5) {
            let mut b = Blast::new(3.5, Interaction::Trigger).by(Some(by));
            b.lift = Some(match gust {
                1 => 1.2,
                2 => 1.75,
                3 => 2.2,
                n => 1.5 + 0.35 * (n as f32 - 1.0),
            });
            let interner = self.interner.clone();
            self.explode(g, dim, (at[0], at[1], at[2]), b, &interner);
        }
    }

    /// Thorns hurt; mobs that die of it are buried when nobody works with them anymore.
    fn pay_back(&self, g: &mut TenantInner, by: i32, amount: f32, owner: i32) {
        let from = Blame::of(g, Some(owner));
        if g.players.contains_key(&by) {
            self.hurt_player_by(g, by, amount, damage_id("thorns"), &from);
        } else if let Some(i) = g.mobs.iter().position(|m| m.entity_id == by) {
            let r = self.hurt_mob_at(g, i, amount, damage_id("thorns"), &from);
            if r.died {
                g.doomed.push((by, Some(owner)));
            } else if r.marked {
                self.sync_mob_motion(g, i);
            }
        }
    }

    /// Mobs that died while something else was going on.
    pub(crate) fn bury_doomed(&self, g: &mut TenantInner) {
        while let Some((id, by)) = g.doomed.pop() {
            if let Some(i) = g.mobs.iter().position(|m| m.entity_id == id && m.health <= 0.0) {
                let seed = g.world_for_mut(g.mobs[i].dimension).rand_u64();
                let interner = self.interner.clone();
                self.kill_mob_locked(g, i, by, seed, &interner);
            }
        }
    }

    /// `ItemStack.hurtAndBreak` of something worn or held.
    pub(crate) fn wear_slot(&self, g: &mut TenantInner, id: i32, slot: usize, amount: u16) {
        let comp = self.compression();
        let seed = g.world_for_mut(Dimension::Overworld).rand_u64();
        if let Some(p) = g.players.get_mut(&id) {
            let i = [36 + p.held_slot as usize % 9, 45, 8, 7, 6, 5].get(slot).copied().unwrap_or(45);
            let s = &mut p.inventory.slots[i];
            if p.gamemode == 1 || !s.is_damageable() {
                return;
            }
            let was = *s;
            if s.apply_durability_damage(amount, seed) {
                g.to_watchers(id, encode_entity_event(id, EVENTS[slot], comp));
                self.award_stat(g, id, super::stats::BROKEN, was.item_id as u16, 1);
            }
            g.survival_dirty = true;
        } else if let Some(e) = g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(|m| m.equipment.as_mut()) {
            if e[slot].is_damageable() && e[slot].apply_durability_damage(amount, seed) {
                g.to_watchers(id, encode_entity_event(id, EVENTS[slot], comp));
            }
        }
    }

    /// `ExperienceOrb.repairPlayerItems`: what is left of the experience.
    pub(crate) fn mend(&self, g: &mut TenantInner, eid: i32, mut value: i32) -> i32 {
        while value > 0 {
            let all = worn(g, eid);
            let l: Vec<usize> = (0..6).filter(|k| all[*k].damage > 0 && all[*k].is_damageable() && all[*k].enchant_level_by_name("mending") > 0).collect();
            if l.is_empty() {
                return value;
            }
            let k = l[g.world_for_mut(Dimension::Overworld).rand_int(l.len() as u32) as usize];
            let Some(p) = g.players.get_mut(&eid) else { return value };
            let i = [36 + p.held_slot as usize % 9, 45, 8, 7, 6, 5][k];
            let s = &mut p.inventory.slots[i];
            let whole = value * 2;
            let n = whole.min(s.damage as i32);
            s.damage -= n as u16;
            let left = value - n * value / whole;
            if n == 0 || left <= 0 {
                return 0;
            }
            value = left;
        }
        0
    }

    /// `onChangedBlock`, changed boots and `EnchantmentHelper.tickEffects` of a player.
    pub(crate) fn player_walks(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let boots = p.inventory.slots[8];
        let cell = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        let m = &mut p.moves;
        let changed = std::mem::replace(&mut m.boots, boots) != boots;
        let moved = m.cell.replace(cell) != Some(cell);
        if changed {
            m.soul = 0;
        }
        if boots.enchant_bits == 0 && m.soul == 0 {
            return;
        }
        let at = [p.x, p.y, p.z];
        let w = Walker {
            id: eid,
            dim: p.dimension,
            at,
            size: [0.6f32 as f64, super::player_move::dims(p).1],
            boots,
            on_ground: p.on_ground,
            rides: p.riding_vehicle.is_some(),
            flies: flies(p),
            speed: p.moves.known(at),
            ticks: p.vitals.tick_count as u64,
            source: 7,
            active: p.moves.soul,
        };
        let soul = self.walks(g, &w, moved || changed);
        if let Some(p) = g.players.get_mut(&eid) {
            p.moves.soul = soul;
        }
    }

    /// The same of a mob, `moved` when it is in another block than before.
    pub(crate) fn mob_walks(&self, g: &mut TenantInner, i: usize, moved: bool) {
        let m = &mut g.mobs[i];
        let boots = m.equipment.as_ref().map_or(ItemStack::EMPTY, |e| e[2]);
        let Some(a) = m.ai.as_mut() else { return };
        let changed = std::mem::replace(&mut a.boots, boots) != boots;
        if changed {
            a.soul = 0;
        }
        if boots.enchant_bits == 0 && a.soul == 0 {
            return;
        }
        let (on_ground, ticks, active) = (a.on_ground, a.tick_count as u64, a.soul);
        let (w, h, _) = crate::mob::dims(m);
        let w = Walker {
            id: m.entity_id,
            dim: m.dimension,
            at: [m.x, m.y, m.z],
            size: [w, h],
            boots,
            on_ground,
            rides: m.vehicle.is_some(),
            flies: false,
            speed: [m.vx, m.vy, m.vz],
            ticks,
            source: if m.is_hostile() { 5 } else { 6 },
            active,
        };
        let soul = self.walks(g, &w, moved || changed);
        if let Some(a) = g.mobs[i].ai.as_mut() {
            a.soul = soul;
        }
    }

    /// The level of soul speed that works from now on.
    fn walks(&self, g: &mut TenantInner, m: &Walker, moved: bool) -> u8 {
        let (soul, frost) = (m.boots.enchant_level_by_name("soul_speed"), m.boots.enchant_level_by_name("frost_walker"));
        let mut active = m.active;
        if soul > 0 {
            let b = Aabb::of_entity(m.at[0], m.at[1], m.at[2], m.size[0], m.size[1]);
            let w = g.world_for_mut(m.dim);
            let on = tagged(w.get_block(super::player_move::on_pos(w, &b, m.at, m.on_ground, 0.500_001f32 as f64)), "soul_speed_blocks");
            if moved {
                active = if !m.rides && !m.flies && (on || active > 0 && !m.on_ground) { soul } else { 0 };
                if m.on_ground && on && w.rand_f32() < 0.04 {
                    self.wear_slot(g, m.id, 2, 1);
                }
            }
            let speed = (m.speed[0].powi(2) + m.speed[2].powi(2)).sqrt() * 20.0;
            if m.ticks % 5 == 0 && on && m.on_ground && !m.flies && speed >= 9.999_999_747_378_752e-6 {
                let mut r = Rng(g.world_for_mut(m.dim).rand_u64());
                let mut across = |v: f64| v + (r.f64() - 0.5) * m.size[0];
                let at = [across(m.at[0]), m.at[1] + 0.1f32 as f64, across(m.at[2])];
                let v = [m.speed[0] as f32 * -0.2, 0.1, m.speed[2] as f32 * -0.2];
                self.send_particles(g, m.dim, "soul", at, 0, v, 1.0);
                if r.f32() < 0.35 {
                    let pitch = 0.6 + r.f32() * 0.4;
                    g.play_sound(m.dim, (m.at[0], m.at[1], m.at[2]), "particle.soul_escape", m.source, 0.6, pitch, None, self.compression());
                }
            }
        } else {
            active = 0;
        }
        if frost > 0 && moved && m.on_ground && !m.rides {
            self.freeze_around(g, m, (2 + frost as i32).min(16));
        }
        active
    }

    /// `ReplaceDisk` of frost walkers
    fn freeze_around(&self, g: &mut TenantInner, m: &Walker, r: i32) {
        let Some(ice) = atomic_data::default_state_by_name("frosted_ice") else { return };
        let o = m.at.map(|v| v.floor() as i32);
        let mut l = Vec::new();
        let w = g.world_for_mut(m.dim);
        for z in o[2] - r..=o[2] + r {
            for x in o[0] - r..=o[0] + r {
                let p = BlockPos::new(x, o[1] - 1, z);
                let d = (x as f64 + 0.5 - m.at[0]).powi(2) + (z as f64 + 0.5 - m.at[2]).powi(2);
                if d >= (r * r) as f64 {
                    continue;
                }
                let st = w.get_block(p);
                let source = atomic_data::block_def_for_state(st).name == "water" && state_bits::fluid_kind(st) == 1 && atomic_data::block_state::get_property(st, "level") == Some("0");
                if source && atomic_world::blocks::is_air(w.get_block(BlockPos::new(x, p.y + 1, z))) {
                    l.push(p);
                }
            }
        }
        if l.is_empty() {
            return;
        }
        let interner = self.interner.clone();
        let taken = self.blocking_boxes(g, m.dim);
        for p in l {
            let b = Aabb { min: [p.x as f64, p.y as f64, p.z as f64], max: [p.x as f64 + 1.0, p.y as f64 + 1.0, p.z as f64 + 1.0] };
            if !taken.iter().any(|t| t.intersects(&b)) {
                self.set_state(g, m.dim, &interner, p, ice, 3);
                g.game_event(m.dim, Event::BlockPlace, [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5], m.id, ice);
            }
        }
    }
}

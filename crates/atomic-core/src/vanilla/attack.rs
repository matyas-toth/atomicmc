//! Players hitting things: `Player.attack` with its cooldown, critical hits, sweeping and smashing,
//! enchantment effects after an attack, and what happens to vehicles, frames and crystals.

use super::player_hurt::{pushed, Blame};
use super::attributes::attr;
use super::container::rel;
use super::damage_data::tag;
use super::living::{damage_id, damage_tags, player_attribute};
use super::nbt::Tag;
use crate::combat::effect_id;
use crate::mob_ai::{ProjectileKind, VehicleKind};
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{tagged, Dir};
use atomic_world::Dimension;

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        item_name(s.item_id)
    }
}

/// `PlayerTeam`s and pets do not matter here; only who can be told apart by its box.
struct Hit {
    id: i32,
    b: Aabb,
    at: [f64; 3],
    living: bool,
    on_ground: bool,
    health: f32,
    /// Of a dragon, which is not hit itself
    part: Option<u8>,
}

fn find(g: &TenantInner, id: i32, dim: Dimension) -> Option<Hit> {
    if let Some((i, k)) = crate::mob::dragon::part_of(g, id).filter(|p| g.mobs[p.0].dimension == dim && g.mobs[p.0].health > 0.0) {
        let m = &g.mobs[i];
        let b = crate::mob::dragon::parts(m)?[k as usize];
        let at = [(b.min[0] + b.max[0]) / 2.0, b.min[1], (b.min[2] + b.max[2]) / 2.0];
        return Some(Hit { id: m.entity_id, b, at, living: false, on_ground: false, health: m.health, part: Some(k) });
    }
    if let Some(p) = g.players.get(&id).filter(|p| p.dimension == dim && !p.vitals.is_dead) {
        let b = super::player_move::bb(p);
        return Some(Hit { id, b, at: [p.x, p.y, p.z], living: true, on_ground: p.on_ground, health: p.vitals.health, part: None });
    }
    if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id && m.dimension == dim && m.health > 0.0) {
        let on_ground = m.ai.as_ref().is_none_or(|a| a.on_ground);
        return Some(Hit { id, b: super::dispenser::mob_box(m), at: [m.x, m.y, m.z], living: true, on_ground, health: m.health, part: None });
    }
    let size = |kind: u16| {
        let t = &super::entity_data::VANILLA_ENTITY_TYPES[kind as usize];
        (t.width as f64, t.height as f64)
    };
    let thing = |at: [f64; 3], (w, h): (f64, f64)| Hit { id, b: Aabb::of_entity(at[0], at[1], at[2], w, h), at, living: false, on_ground: true, health: 0.0, part: None };
    if let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id && v.dimension == dim) {
        return Some(thing([v.x, v.y, v.z], size(v.entity_type_id)));
    }
    if let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == id && e.dimension == dim) {
        let dims = match e.kind() {
            "interaction" => (e.value("width"), e.value("height")),
            _ => size(e.entity_type_id),
        };
        return Some(thing([e.x, e.y, e.z], dims));
    }
    let a = g.arrows.iter().find(|a| a.entity_id == id && a.dimension == dim)?;
    Some(thing([a.x, a.y, a.z], (1.0, 1.0)))
}

/// The block of what players may only hit where they may touch blocks: armor stands and what hangs.
fn attached_to(g: &TenantInner, id: i32) -> Option<(Dimension, BlockPos)> {
    if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) {
        return (m.def().name == "armor_stand").then(|| (m.dimension, super::sculk::block_of([m.x, m.y, m.z])));
    }
    let e = g.generic_entities.iter().find(|e| e.entity_id == id)?;
    if !matches!(e.kind(), "item_frame" | "glow_item_frame" | "painting" | "leash_knot") {
        return None;
    }
    let pos = match e.nbt.as_ref().and_then(|n| n.get("block_pos")) {
        Some(Tag::IntArray(p)) if p.len() == 3 => BlockPos::new(p[0], p[1], p[2]),
        _ => super::sculk::block_of([e.x, e.y, e.z]),
    };
    Some((e.dimension, pos))
}

/// `getAttackStrengthScale(0.5)`
fn strength_scale(p: &ConnectedPlayer, now: u64) -> f32 {
    let ticks = if p.last_attack_tick == 0 { 1000 } else { now.saturating_sub(p.last_attack_tick) };
    let delay = (1.0 / player_attribute(p, "attack_speed") * 20.0) as f32;
    ((ticks as f32 + 0.5) / delay).clamp(0.0, 1.0)
}

/// How many blocks a painting covers; frames have a size of their own.
fn hanging_size(kind: &str, n: Option<&super::nbt::Compound>) -> Option<(i32, i32)> {
    (kind == "painting").then(|| {
        let v = n.and_then(|n| n.get("variant")).and_then(Tag::as_str).unwrap_or("alban");
        super::entity_state::painting_size(v.trim_start_matches("minecraft:"))
    })
}

/// `calculateBoundingBox` of a painting of so many blocks, or of a frame.
fn hanging_box(mid: [f64; 3], d: Dir, size: Option<(i32, i32)>) -> Aabb {
    let o = d.offset();
    let n = [o.0, o.1, o.2];
    let half = |k: usize| match size {
        _ if n[k] != 0 => 0.03125,
        None => 0.375,
        Some((_, h)) if k == 1 => h as f64 / 2.0,
        Some((w, _)) => w as f64 / 2.0,
    };
    let h = [half(0), half(1), half(2)];
    Aabb { min: [0, 1, 2].map(|k| mid[k] - h[k] + 1.0e-7), max: [0, 1, 2].map(|k| mid[k] + h[k] - 1.0e-7) }
}

/// `getBoundingBox` of something not alive, if projectiles can hit it (`canBeHitByProjectile`).
pub(super) fn target_box(e: &crate::mob_ai::GenericEntity) -> Option<Aabb> {
    let (kind, n) = (e.kind(), e.nbt.as_deref());
    match kind {
        "item_frame" | "glow_item_frame" | "painting" => {
            let d = Dir::ALL[super::things::hang_data(kind, n) as usize % 6];
            Some(hanging_box([e.x, e.y, e.z], d, hanging_size(kind, n)))
        }
        "end_crystal" | "leash_knot" => {
            let t = &super::entity_data::VANILLA_ENTITY_TYPES[e.entity_type_id as usize];
            Some(Aabb::of_entity(e.x, e.y, e.z, t.width as f64, t.height as f64))
        }
        // Interactions are in the way of players only.
        _ => None,
    }
}

impl TenantRuntime {
    /// `ServerboundInteractPacket.Action.ATTACK`
    pub(crate) fn attack(&self, g: &mut TenantInner, eid: i32, target: i32, interner: &SectionInterner) {
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, mode) = (p.dimension, p.gamemode);
        let Some(hit) = find(g, target, dim).filter(|h| h.id != eid) else { return };
        let target = hit.id;
        let eye = [p.x, p.y + super::player_move::dims(p).2, p.z];
        let reach = player_attribute(p, "entity_interaction_range") + 3.0;
        let d = |k: usize| (hit.b.min[k] - eye[k]).max(eye[k] - hit.b.max[k]).max(0.0);
        if d(0).powi(2) + d(1).powi(2) + d(2).powi(2) >= reach * reach {
            return;
        }
        if mode == 3 {
            self.set_camera(g, eid, Some(target));
            return;
        }
        let combat = g.features().combat;
        if !combat {
            // Buttons of map makers are no fight.
            if g.generic_entities.iter().any(|e| e.entity_id == target && e.kind() == "interaction") {
                self.note_interaction(g, eid, target, "attack");
                return;
            }
            // Neither is building.
            let thing = g.vehicles.iter().any(|v| v.entity_id == target)
                || g.generic_entities.iter().any(|e| e.entity_id == target)
                || g.mobs.iter().any(|m| m.entity_id == target && super::armor_stand::is_stand(m));
            if mode != 1 || !thing {
                return;
            }
        }
        if g.players.contains_key(&target) && !g.pvp(dim) {
            return;
        }
        if !self.may_attack(g, eid, target) {
            return;
        }
        if self.skips_attack(g, eid, target, interner) {
            return;
        }
        let now = g.meta.world_age.max(0) as u64;
        let p = &g.players[&eid];
        let spin = p.moves.spin;
        let weapon = spin.map_or(p.inventory.hotbar_slot(p.held_slot), |s| s.1);
        let fall = p.vitals.fall_distance as f64;
        let smashes = combat && name(&weapon) == "mace" && fall > 1.5 && !p.is_gliding;
        let kind = damage_id(if smashes { "mace_smash" } else { "player_attack" });
        let scale = strength_scale(p, now);
        let mut f = if spin.is_some() { 8.0 } else { player_attribute(p, "attack_damage") as f32 };
        f *= 0.2 + scale * scale * 0.8;
        let mut f1 = super::enchants::damage_bonus(g, &weapon, target) * scale;
        let (at, yaw) = ([p.x, p.y, p.z], p.yaw);
        let sound = |rt: &Self, g: &TenantInner, s: &str| rt.player_sound(g, eid, &format!("entity.player.attack.{s}"), 7, 1.0, 1.0, false);
        // Fireballs and wind charges go back where the player looks.
        if let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == target) {
            if matches!(a.kind, ProjectileKind::ShulkerBullet { .. }) {
                self.pop_bullet(g, target);
                return;
            }
            if matches!(a.kind, ProjectileKind::Fireball { .. } | ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge) {
                a.power = 0.1;
                let (y, x) = ((yaw as f64).to_radians(), (g.players[&eid].pitch as f64).to_radians());
                (a.vx, a.vy, a.vz) = (-y.sin() * x.cos(), -x.sin(), y.cos() * x.cos());
                a.shooter_id = eid;
                a.left_owner = false;
                sound(self, g, "nodamage");
            }
            return;
        }
        if f <= 0.0 && f1 <= 0.0 {
            return;
        }
        let strong = scale > 0.9;
        let sprints = p.vitals.is_sprinting;
        let shove = sprints && strong;
        if shove {
            sound(self, g, "knockback");
        }
        if smashes {
            // MaceItem.getAttackDamageBonus
            let base = if fall <= 3.0 { 4.0 * fall } else if fall <= 8.0 { 12.0 + 2.0 * (fall - 3.0) } else { 22.0 + fall - 8.0 };
            f += (base + weapon.enchant_level_by_name("density") as f64 * 0.5 * fall) as f32;
        }
        let p = &g.players[&eid];
        let feet = g.world_for(dim).map_or(0, |w| w.get_block(BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32)));
        let crit = strong
            && fall > 0.0
            && !p.on_ground
            && !tagged(feet, "climbable")
            && !atomic_world::blocks::is_water_or_waterlogged(feet)
            && !p.vitals.effects.has(effect_id::BLINDNESS)
            && g.vehicle_of(eid).is_none()
            && hit.living
            && !sprints;
        if crit {
            f *= 1.5;
        }
        let walks = p.moves.known(at);
        let slow = walks[0] * walks[0] + walks[2] * walks[2] < (player_attribute(p, "movement_speed") * 2.5).powi(2);
        let sweeps = strong && !crit && !shove && p.on_ground && slow && atomic_world::vdata::tag("item", "swords").contains(&name(&weapon));
        let own_kb = player_attribute(p, "attack_knockback") + weapon.enchant_level_by_name("knockback") as f64;
        let ratio = player_attribute(p, "sweeping_damage_ratio") as f32;
        let hurt = self.hit(g, eid, &hit, f + f1, kind, interner);
        if !hurt {
            sound(self, g, "nodamage");
            return;
        }
        let kb = own_kb + shove as i32 as f64;
        let (sin, cos) = ((yaw as f64).to_radians().sin(), (yaw as f64).to_radians().cos());
        if kb > 0.0 {
            self.knock(g, target, kb * 0.5, sin, -cos);
            if let Some(p) = g.players.get_mut(&eid) {
                p.vitals.is_sprinting = false;
                p.moves.watch.sprints_on = true;
            }
        }
        if sweeps {
            let around = Aabb {
                min: [hit.b.min[0] - 1.0, hit.b.min[1] - 0.25, hit.b.min[2] - 1.0],
                max: [hit.b.max[0] + 1.0, hit.b.max[1] + 0.25, hit.b.max[2] + 1.0],
            };
            let f5 = 1.0 + ratio * f;
            for o in self.living_in(g, dim, &around) {
                let Some(h) = find(g, o, dim).filter(|h| h.id != eid && h.id != target) else { continue };
                let marker = g.mobs.iter().any(|m| m.entity_id == o && super::armor_stand::stand(m).is_some_and(|s| s.marker()));
                if marker || (0..3).map(|k| (h.at[k] - at[k]).powi(2)).sum::<f64>() >= 9.0 || g.players.contains_key(&o) && !g.pvp(dim) {
                    continue;
                }
                let f6 = (f5 + super::enchants::damage_bonus(g, &weapon, o)) * scale;
                if self.hit(g, eid, &h, f6, kind, interner) {
                    self.knock(g, o, 0.4, sin, -cos);
                    self.after_attack(g, eid, o, &weapon);
                    self.finish(g, eid, o);
                }
            }
            sound(self, g, "sweep");
            let mid = at[1] + super::player_move::dims(&g.players[&eid]).1 * 0.5;
            self.send_particles(g, dim, "sweep_attack", [at[0] - sin, mid, at[2] + cos], 0, [-sin as f32, 0.0, cos as f32], 0.0);
        }
        // Players are told how fast they fly now.
        if let Some(p) = g.players.get_mut(&target) {
            let v = p.shoved;
            if let Some(v) = v.filter(|_| std::mem::take(&mut p.hurt_marked)) {
                p.shoved = None;
                p.moves.watch.pushed(v);
                let _ = p.tx.try_send(encode_set_entity_motion(target, v[0], v[1], v[2], self.compression()));
            }
        }
        let animate = |rt: &Self, g: &TenantInner, what: u8| {
            g.to_watchers(
                eid,
                build_packet(play_cb::ANIMATE, rt.compression(), |w| {
                    w.write_varint(target);
                    w.write_u8(what);
                }),
            );
        };
        if crit {
            sound(self, g, "crit");
            animate(self, g, 4);
        }
        if !crit && !sweeps {
            sound(self, g, if strong { "strong" } else { "weak" });
        }
        if f1 > 0.0 {
            f1 = 0.0;
            animate(self, g, 5);
        }
        let _ = f1;
        if let Some(p) = g.players.get_mut(&eid) {
            p.last_hurt_mob = Some((target, now));
        }
        if hit.living || hit.part.is_some() {
            if smashes {
                self.smash(g, eid, &hit, fall);
            }
            // Item.hurtEnemy, postHurtEnemy
            let wear = super::traits::weapon(&weapon).map(|w| w.0);
            if wear.is_some() {
                self.award_used(g, eid, &weapon);
            }
            let wear = wear.unwrap_or(0);
            if wear > 0 {
                self.hurt_hand(g, eid, 0, wear);
            }
            self.after_attack(g, eid, target, &weapon);
            if smashes {
                if let Some(p) = g.players.get_mut(&eid) {
                    p.vitals.fall_distance = 0.0;
                }
            }
            let left = find(g, target, dim).map_or(0.0, |h| h.health.max(0.0));
            let lost = hit.health - left;
            self.award_custom(g, eid, "damage_dealt", (lost * 10.0).round() as i32);
            if lost > 2.0 {
                let mid = hit.at[1] + (hit.b.max[1] - hit.b.min[1]) * 0.5;
                self.send_particles(g, dim, "damage_indicator", [hit.at[0], mid, hit.at[2]], (lost as f64 * 0.5) as i32, [0.1, 0.0, 0.1], 0.2);
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.vitals.add_exhaustion(0.1);
        }
        self.finish(g, eid, target);
    }

    /// `ShulkerBullet.hurtServer`
    pub(super) fn pop_bullet(&self, g: &mut TenantInner, id: i32) {
        let Some(i) = g.arrows.iter().position(|a| a.entity_id == id) else { return };
        let a = g.arrows.remove(i);
        let (dim, at) = (a.dimension, [a.x, a.y, a.z]);
        g.play_sound(dim, (at[0], at[1], at[2]), "entity.shulker_bullet.hurt", 5, 1.0, 1.0, None, self.compression());
        self.send_particles(g, dim, "crit", at, 15, [0.2; 3], 0.0);
        g.game_event(dim, atomic_world::sculk::Event::EntityDamage, at, id, 0);
    }

    /// `Entity.hurtServer` of what does not live.
    pub(crate) fn hurt_object(&self, g: &mut TenantInner, id: i32, amount: f32, dtype: i32, by: Option<i32>, interner: &SectionInterner) -> bool {
        let tags = damage_tags(dtype);
        if g.vehicles.iter().any(|v| v.entity_id == id) {
            return self.hurt_vehicle(g, id, amount, dtype, by, interner);
        }
        let creative = by.and_then(|b| g.players.get(&b)).is_some_and(|p| p.gamemode == 1);
        let may = creative || tags & tag::BYPASSES_INVULNERABILITY != 0;
        let safe = !may && g.extras.get(&id).is_some_and(|n| super::entity_state::flag(n, "Invulnerable"));
        if let Some(i) = g.dropped_items.iter().position(|e| e.entity_id == id) {
            let by_mob = by.is_some_and(|b| g.mobs.iter().any(|m| m.entity_id == b));
            if safe || by_mob && !g.rules(g.dropped_items[i].dimension).get_bool(super::gamerules::rule::MOB_GRIEFING) || !super::lying::can_be_hurt(&g.dropped_items[i].item, dtype) {
                return false;
            }
            let it = &mut g.dropped_items[i];
            it.health = (it.health as f32 - amount) as i16;
            g.entity_event(atomic_world::sculk::Event::EntityDamage, id, by.unwrap_or(-1));
            if g.dropped_items[i].health <= 0 {
                self.spill(g, i);
                g.dropped_items.remove(i);
            }
            return true;
        }
        if let Some(i) = g.xp_orbs.iter().position(|e| e.entity_id == id) {
            if safe {
                return false;
            }
            let o = &mut g.xp_orbs[i];
            o.health = (o.health as f32 - amount) as i16;
            if o.health <= 0 {
                g.xp_orbs.remove(i);
            }
            return true;
        }
        if g.arrows.iter().any(|a| a.entity_id == id && matches!(a.kind, ProjectileKind::ShulkerBullet { .. })) {
            self.pop_bullet(g, id);
            return true;
        }
        self.hurt_thing(g, id, amount, dtype, by, interner)
    }

    /// `hurtOrSimulate`: damage without looking after the dead yet. Players remember the push.
    fn hit(&self, g: &mut TenantInner, eid: i32, h: &Hit, amount: f32, kind: i32, interner: &SectionInterner) -> bool {
        if g.players.contains_key(&h.id) {
            return self.damage_player_locked(g, h.id, amount, kind, Some(eid));
        }
        if let Some(i) = g.mobs.iter().position(|m| m.entity_id == h.id) {
            let from = Blame { part: h.part, ..Blame::of(g, Some(eid)) };
            let r = self.hurt_mob_at(g, i, amount, kind, &from);
            return r.hurt || r.died;
        }
        if g.vehicles.iter().any(|v| v.entity_id == h.id) {
            return self.hurt_vehicle(g, h.id, amount, kind, Some(eid), interner);
        }
        self.hurt_thing(g, h.id, amount, kind, Some(eid), interner)
    }

    /// `LivingEntity.knockback` with the resistance of the one it hits.
    pub(crate) fn knock(&self, g: &mut TenantInner, id: i32, strength: f64, x: f64, z: f64) {
        if g.players.contains_key(&id) {
            g.push_player(id, strength, [x, z]);
        } else if let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) {
            let ground = super::cmd_misc::mob_on_ground(g, i);
            let m = &mut g.mobs[i];
            let s = strength * (1.0 - crate::mob::attribute(m, attr::KNOCKBACK_RESISTANCE));
            let mut r = crate::mob::Rng(id as u64);
            let v = pushed([m.vx, m.vy, m.vz], ground, s, [x, z], || r.f64());
            (m.vx, m.vy, m.vz) = (v[0], v[1], v[2]);
        } else if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) {
            // Entity.push
            (v.vx, v.vy, v.vz) = (v.vx - x * strength, v.vy + 0.1, v.vz - z * strength);
        }
    }

    /// Whoever has no health left dies now that everything else is done.
    fn finish(&self, g: &mut TenantInner, eid: i32, id: i32) {
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) else { return };
        let m = &g.mobs[i];
        let over = m.health <= 0.0 || super::armor_stand::stand(m).is_some_and(|s| s.broken());
        if over {
            let seed = (g.meta.world_age as u64).wrapping_mul(6_364_136_223_846_793_005) ^ id as u64;
            self.kill_mob_locked(g, i, Some(eid), seed);
        } else {
            self.sync_mob_motion(g, i);
        }
    }

    /// `EnchantmentHelper.doPostAttackEffects`
    fn after_attack(&self, g: &mut TenantInner, eid: i32, target: i32, weapon: &ItemStack) {
        let from = Blame::of(g, Some(eid));
        self.post_attack(g, target, &from, Some(*weapon));
        self.bury_doomed(g);
    }

    /// `MaceItem.hurtEnemy`
    fn smash(&self, g: &mut TenantInner, eid: i32, h: &Hit, fall: f64) {
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid) else { return };
        let dim = p.dimension;
        // calculateImpactPosition
        let at = [p.x, p.y, p.z];
        let from = p.moves.impulse.filter(|i| p.moves.soft && i.0[1] <= p.y).map_or(at, |i| i.0);
        let by = p.moves.impulse.and_then(|i| i.1);
        p.moves.thrown(from, by, true);
        p.moves.speed[1] = 0.01f32 as f64;
        p.moves.watch.pushed([0.0, 0.01, 0.0]);
        p.moves.lands_hard |= h.on_ground;
        let _ = p.tx.try_send(encode_set_entity_motion(eid, 0.0, 0.01f32 as f64, 0.0, comp));
        let s = match (h.on_ground, fall > 5.0) {
            (true, true) => "item.mace.smash_ground_heavy",
            (true, false) => "item.mace.smash_ground",
            _ => "item.mace.smash_air",
        };
        self.player_sound(g, eid, s, 7, 1.0, 1.0, false);
        let below = BlockPos::new(h.at[0].floor() as i32, (h.at[1] - 1.0e-5).floor() as i32, h.at[2].floor() as i32);
        g.level_event(dim, 2013, below, 750, false, comp);
        for o in self.living_in(g, dim, &h.b.inflate(3.5)) {
            let Some(t) = find(g, o, dim).filter(|t| t.id != eid && t.id != h.id) else { continue };
            let d = [0, 1, 2].map(|k| t.at[k] - h.at[k]);
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if len > 3.5 {
                continue;
            }
            let resist = match g.players.get(&o) {
                Some(p) => player_attribute(p, "knockback_resistance"),
                None => g.mobs.iter().find(|m| m.entity_id == o).map_or(0.0, |m| crate::mob::attribute(m, attr::KNOCKBACK_RESISTANCE)),
            };
            let k = (3.5 - len) * 0.7f32 as f64 * if fall > 5.0 { 2.0 } else { 1.0 } * (1.0 - resist);
            if k > 0.0 {
                let n = if len < 1.0e-5 { [0.0; 3] } else { d.map(|v| v / len * k) };
                self.shove(g, o, [n[0], 0.7f32 as f64, n[2]]);
            }
        }
    }

    /// `Entity.push`, told to players at once.
    pub(crate) fn shove(&self, g: &mut TenantInner, id: i32, v: [f64; 3]) {
        if let Some(p) = g.players.get_mut(&id) {
            p.moves.watch.pushed(v);
            let _ = p.tx.try_send(encode_set_entity_motion(id, v[0], v[1], v[2], self.compression()));
        } else if let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) {
            let m = &mut g.mobs[i];
            (m.vx, m.vy, m.vz) = (m.vx + v[0], m.vy + v[1], m.vz + v[2]);
            self.sync_mob_motion(g, i);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Vehicles and things
    // -----------------------------------------------------------------------------------------

    /// `VehicleEntity.hurtServer`
    pub(crate) fn hurt_vehicle(&self, g: &mut TenantInner, id: i32, amount: f32, dtype: i32, by: Option<i32>, interner: &SectionInterner) -> bool {
        let tags = damage_tags(dtype);
        if g.harmless_to_things(tags, by) {
            return false;
        }
        let creative = by.and_then(|b| g.players.get(&b)).is_some_and(|p| p.gamemode == 1);
        let safe = g.extras.get(&id).is_some_and(|n| super::entity_state::flag(n, "Invulnerable"));
        if safe && !creative && tags & tag::BYPASSES_INVULNERABILITY == 0 || !self.may_harm(g, id, amount, dtype, by) {
            return false;
        }
        g.entity_event(atomic_world::sculk::Event::EntityDamage, id, by.unwrap_or(-1));
        let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) else { return true };
        let p = &mut v.phys;
        p.hurt_side = !p.hurt_side;
        p.hurt_time = 10;
        p.damage += amount * 10.0;
        let ignites = v.kind == VehicleKind::TntMinecart && tags & (tag::IS_FIRE | tag::IS_EXPLOSION) != 0;
        if creative {
            self.remove_vehicle(g, id, false);
        } else if p.damage > 40.0 || ignites {
            // ContainerEntity.chestVehicleDestroyed
            let (holds, dim) = (v.container.is_some(), v.dimension);
            if let Some(by) = by.filter(|b| holds && g.players.contains_key(b) && g.rules(dim).get_bool(super::gamerules::rule::DO_ENTITY_DROPS)) {
                self.anger_piglins(g, by, false);
            }
            self.destroy_vehicle(g, id, ignites, interner);
        }
        true
    }

    fn destroy_vehicle(&self, g: &mut TenantInner, id: i32, ignites: bool, interner: &SectionInterner) {
        let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) else { return };
        let speed = v.vx * v.vx + v.vz * v.vz;
        if v.kind == VehicleKind::TntMinecart && (ignites || speed >= 0.01f32 as f64) {
            let fuse = g.extras.get(&id).and_then(|n| n.get("fuse")).and_then(Tag::as_f64).unwrap_or(-1.0);
            if fuse < 0.0 {
                self.prime_minecart(g, id);
                let w = g.world_for_mut(g.vehicles.iter().find(|v| v.entity_id == id).map_or(Dimension::OVERWORLD, |v| v.dimension));
                let n = w.rand_int(20) as i32 + w.rand_int(20) as i32;
                g.extras.entry(id).or_default().put("fuse", Tag::Int(n));
            }
            let _ = interner;
            return;
        }
        self.remove_vehicle(g, id, true);
    }

    /// Take a vehicle away with everybody on it; its contents always fall out.
    fn remove_vehicle(&self, g: &mut TenantInner, id: i32, drops: bool) {
        self.eject_passengers(g, id);
        let Some(i) = g.vehicles.iter().position(|v| v.entity_id == id) else { return };
        let v = g.vehicles.remove(i);
        let extra = g.extras.remove(&id);
        for s in v.container.iter().flat_map(|c| c.iter()).filter(|s| !s.is_empty()) {
            self.drop_contents(g, v.dimension, BlockPos::new(v.x.floor() as i32, v.y.floor() as i32, v.z.floor() as i32), &[*s]);
        }
        if drops && g.rules(v.dimension).get_bool(super::gamerules::rule::DO_ENTITY_DROPS) {
            let kind = super::entity_data::VANILLA_ENTITY_TYPES[v.entity_type_id as usize].name;
            let item = match kind {
                "spawner_minecart" => "minecart",
                "command_block_minecart" => "command_block_minecart",
                k => k,
            };
            if let Some(i) = atomic_data::item_id_by_name(item) {
                let mut s = ItemStack::new(i as i32, 1);
                if let Some(n) = extra.as_ref().and_then(|e| e.get("CustomName")) {
                    s.set_custom_name(Some(super::server_state::raw_name(n)));
                }
                self.spawn_dropped_item_locked(g, v.dimension, s, v.x, v.y, v.z);
            }
        }
    }

    /// `Entity.skipAttackInteraction`: frames come down and interactions take note.
    fn skips_attack(&self, g: &mut TenantInner, eid: i32, id: i32, interner: &SectionInterner) -> bool {
        if attached_to(g, id).is_some_and(|(dim, pos)| !g.may_interact(eid, dim, pos)) {
            return true;
        }
        let Some(e) = g.generic_entities.iter_mut().find(|e| e.entity_id == id) else { return false };
        match e.kind() {
            "item_frame" | "glow_item_frame" | "painting" | "leash_knot" => {
                self.hurt_thing(g, id, 1.0, damage_id("player_attack"), Some(eid), interner);
                true
            }
            "interaction" => {
                let silent = e.value("response") == 0.0;
                self.note_interaction(g, eid, id, "attack");
                silent
            }
            // Displays, markers and most projectiles cannot be hit.
            "end_crystal" => false,
            _ => true,
        }
    }

    /// `Interaction.PlayerAction`
    pub(crate) fn note_interaction(&self, g: &mut TenantInner, eid: i32, id: i32, key: &str) {
        let now = g.meta.world_age;
        let Some(who) = g.players.get(&eid).map(|p| p.uuid) else { return };
        if let Some(e) = g.generic_entities.iter_mut().find(|e| e.entity_id == id) {
            let mut c = super::nbt::Compound::new();
            c.put("player", super::entity_nbt::uuid_tag(who));
            c.put("timestamp", Tag::Long(now));
            e.nbt_mut().put(key, Tag::Compound(c));
        }
    }

    /// Damage to frames, paintings, knots and crystals.
    pub(crate) fn hurt_thing(&self, g: &mut TenantInner, id: i32, amount: f32, dtype: i32, by: Option<i32>, interner: &SectionInterner) -> bool {
        let tags = damage_tags(dtype);
        if g.harmless_to_things(tags, by) {
            return false;
        }
        let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == id) else { return false };
        let kind = e.kind();
        let creative = by.and_then(|b| g.players.get(&b)).is_some_and(|p| p.gamemode == 1);
        let safe = e.value("Invulnerable") != 0.0 && !creative && tags & tag::BYPASSES_INVULNERABILITY == 0;
        let by_mob = by.is_some_and(|b| !g.players.contains_key(&b));
        match kind {
            "end_crystal" => {
                // Crystals do not burn
                let (dim, at) = (e.dimension, (e.x, e.y, e.z));
                if safe || tags & tag::IS_FIRE != 0 || by.is_some_and(|b| g.mobs.iter().any(|m| m.entity_id == b && m.def().name == "ender_dragon")) || !self.may_harm(g, id, amount, dtype, by) {
                    return false;
                }
                g.generic_entities.retain(|e| e.entity_id != id);
                if tags & tag::IS_EXPLOSION == 0 {
                    let mut b = super::blast::Blast::new(6.0, super::blast::Interaction::Block).by(by);
                    b.source = Some(id);
                    self.explode(g, dim, at, b, interner);
                }
                self.crystal_gone(g, dim, id, [at.0, at.1, at.2], by);
                true
            }
            "item_frame" | "glow_item_frame" | "painting" | "leash_knot" => {
                if safe || by_mob && !g.rules(e.dimension).get_bool(super::gamerules::rule::MOB_GRIEFING) {
                    return false;
                }
                let frame = kind.ends_with("item_frame");
                let fixed = frame && e.value("Fixed") != 0.0;
                let holds = e.nbt.as_ref().is_some_and(|n| n.get("Item").is_some());
                if fixed && !(creative || tags & tag::BYPASSES_INVULNERABILITY != 0) || !self.may_harm(g, id, amount, dtype, by) {
                    return false;
                }
                if frame && !fixed && tags & tag::IS_EXPLOSION == 0 && holds {
                    self.drop_framed(g, id, by, false);
                    return true;
                }
                self.break_hanging(g, id, by);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn thing_sound(&self, g: &TenantInner, id: i32, sound: &str) {
        if let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == id) {
            let silent = e.nbt.as_ref().is_some_and(|n| super::entity_state::flag(n, "Silent"));
            if !silent {
                g.play_sound(e.dimension, (e.x, e.y, e.z), sound, 6, 1.0, 1.0, None, self.compression());
            }
        }
    }

    /// `HangingEntity.dropItem` of something that comes off its wall.
    fn break_hanging(&self, g: &mut TenantInner, id: i32, by: Option<i32>) {
        let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == id) else { return };
        let (kind, dim, at) = (e.kind(), e.dimension, [e.x, e.y, e.z]);
        let creative = by.and_then(|b| g.players.get(&b)).is_some_and(|p| p.gamemode == 1);
        match kind {
            "painting" => {
                if g.rules(dim).get_bool(super::gamerules::rule::DO_ENTITY_DROPS) {
                    self.thing_sound(g, id, "entity.painting.break");
                    if let Some(i) = atomic_data::item_id_by_name("painting").filter(|_| !creative) {
                        self.spawn_dropped_item_locked(g, dim, ItemStack::new(i as i32, 1), at[0], at[1], at[2]);
                    }
                }
            }
            "leash_knot" => {
                self.thing_sound(g, id, "item.lead.untied");
            }
            "end_crystal" => {}
            _ => {
                self.thing_sound(g, id, &format!("entity.{kind}.break"));
                self.drop_framed(g, id, by, true);
            }
        }
        let way = g.generic_entities.iter().find(|e| e.entity_id == id).map_or(0, |e| super::things::hang_data(kind, e.nbt.as_deref()));
        g.generic_entities.retain(|e| e.entity_id != id);
        if kind == "leash_knot" {
            self.release_all(g, id);
        } else if kind.ends_with("item_frame") {
            let p = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            let interner = self.interner.clone();
            self.world_act(g, dim, &interner, |w, cx| {
                w.framed.remove(&(p, Dir::ALL[way as usize % 6]));
                atomic_world::vredstone::update_neighbour_for_output_signal(w, cx, p, 0);
            });
        }
        g.survival_dirty = true;
    }

    /// `ItemFrame.dropItem`: what is in it, and with `all` the frame itself.
    fn drop_framed(&self, g: &mut TenantInner, id: i32, by: Option<i32>, all: bool) {
        let creative = by.and_then(|b| g.players.get(&b)).is_some_and(|p| p.gamemode == 1);
        let Some(dim) = g.generic_entities.iter().find(|e| e.entity_id == id).map(|e| e.dimension) else { return };
        let drops = g.rules(dim).get_bool(super::gamerules::rule::DO_ENTITY_DROPS) && !creative;
        let Some(e) = g.generic_entities.iter_mut().find(|e| e.entity_id == id) else { return };
        if e.value("Fixed") != 0.0 {
            return;
        }
        let (kind, dim, at, chance) = (e.kind(), e.dimension, [e.x, e.y, e.z], e.value("ItemDropChance"));
        let held = e.nbt_mut().remove("Item").and_then(|t| t.as_compound().and_then(super::cmd_data::item_from_nbt));
        if !all {
            self.thing_sound(g, id, &format!("entity.{kind}.remove_item"));
        }
        if drops {
            if let Some(i) = atomic_data::item_id_by_name(kind).filter(|_| all) {
                self.spawn_dropped_item_locked(g, dim, ItemStack::new(i as i32, 1), at[0], at[1], at[2]);
            }
            if let Some(s) = held {
                if (g.world_for_mut(dim).rand_f32() as f64) < chance {
                    self.spawn_dropped_item_locked(g, dim, s, at[0], at[1], at[2]);
                }
            }
        }
        self.frame_signal(g, id);
        g.survival_dirty = true;
    }

    /// `updateNeighbourForOutputSignal`: comparators read what frames show.
    pub(crate) fn frame_signal(&self, g: &mut TenantInner, id: i32) {
        let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == id) else { return };
        let n = e.nbt.as_deref();
        let dim = e.dimension;
        let p = BlockPos::new(e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32);
        let d = Dir::ALL[super::things::hang_data(e.kind(), n) as usize % 6];
        let full = n.is_some_and(|n| n.get("Item").is_some());
        let level = if full { e.value("ItemRotation") as u8 % 8 + 1 } else { 0 };
        let interner = self.interner.clone();
        self.world_act(g, dim, &interner, |w, cx| {
            if w.framed.insert((p, d), level) != Some(level) {
                atomic_world::vredstone::update_neighbour_for_output_signal(w, cx, p, 0);
            }
        });
    }

    /// Using something on a frame, an interaction or a knot.
    pub(crate) fn use_thing(&self, g: &mut TenantInner, eid: i32, id: i32, hand: u8, sneaking: bool) -> super::mob_interact::R {
        use super::mob_interact::R;
        let held = self.hand_item(g, eid, hand);
        let Some(e) = g.generic_entities.iter_mut().find(|e| e.entity_id == id) else { return R::Pass };
        match e.kind() {
            k @ ("item_frame" | "glow_item_frame") => {
                if e.value("Fixed") != 0.0 {
                    return R::Pass;
                }
                let full = e.nbt.as_ref().is_some_and(|n| n.get("Item").is_some());
                if full {
                    let r = (e.value("ItemRotation") as i32 + 1) % 8;
                    e.nbt_mut().put("ItemRotation", Tag::Byte(r as i8));
                    // setItem tells everybody again.
                    if let Some(t) = g.tracked.get_mut(&id) {
                        t.data.retain(|d| d.0 != 9);
                    }
                    self.thing_sound(g, id, &format!("entity.{k}.rotate_item"));
                } else {
                    if held.is_empty() {
                        return R::Pass;
                    }
                    e.nbt_mut().put("Item", Tag::Compound(super::entity_nbt::item_nbt(&super::container::one(&held))));
                    self.thing_sound(g, id, &format!("entity.{k}.add_item"));
                    self.consume_hand(g, eid, hand);
                }
                self.frame_signal(g, id);
                g.survival_dirty = true;
                R::Success
            }
            "interaction" => {
                self.note_interaction(g, eid, id, "interaction");
                R::Consume
            }
            "leash_knot" => self.use_knot(g, eid, id, sneaking),
            _ => R::Pass,
        }
    }

    /// `HangingEntity.survives`, looked at every hundred ticks.
    pub(crate) fn hanging_falls(&self, g: &mut TenantInner, id: i32) {
        let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == id) else { return };
        let (kind, dim) = (e.kind(), e.dimension);
        let n = e.nbt.as_deref();
        if e.value("Fixed") != 0.0 {
            return;
        }
        let at = BlockPos::new(e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32);
        let holds = if kind == "leash_knot" {
            tagged(g.world_for_mut(dim).get_block(at), "fences")
        } else {
            let d = Dir::ALL[super::things::hang_data(kind, n) as usize % 6];
            let mid = [e.x, e.y, e.z];
            self.hanging_fits(g, dim, mid, d, hanging_size(kind, n), Some(id))
        };
        if !holds {
            self.break_hanging(g, id, None);
        }
    }

    /// Whether something hanging has a wall behind it, air in front and no other one in its place.
    pub(crate) fn hanging_fits(&self, g: &mut TenantInner, dim: Dimension, mid: [f64; 3], d: Dir, size: Option<(i32, i32)>, own: Option<i32>) -> bool {
        let o = d.offset();
        let n = [o.0, o.1, o.2];
        let b = hanging_box(mid, d, size);
        let taken = g.generic_entities.iter().any(|o| {
            let kind = o.kind();
            Some(o.entity_id) != own
                && o.dimension == dim
                && matches!(kind, "item_frame" | "glow_item_frame" | "painting")
                && {
                    let od = Dir::ALL[super::things::hang_data(kind, o.nbt.as_deref()) as usize % 6];
                    hanging_box([o.x, o.y, o.z], od, hanging_size(kind, o.nbt.as_deref())).intersects(&b)
                }
        });
        let w = g.world_for_mut(dim);
        if taken || atomic_world::physics::block_collisions(w, &b).iter().any(|o| o.intersects(&b)) {
            return false;
        }
        let lo = [0, 1, 2].map(|k| (b.min[k] - n[k] as f64 * 0.5).floor() as i32);
        let hi = [0, 1, 2].map(|k| (b.max[k] - n[k] as f64 * 0.5).floor() as i32);
        (lo[0]..=hi[0]).all(|x| {
            (lo[1]..=hi[1]).all(|y| {
                (lo[2]..=hi[2]).all(|z| {
                    let st = w.get_block(BlockPos::new(x, y, z));
                    atomic_data::state_bits::legacy_solid(st)
                        || n[1] == 0 && matches!(atomic_data::block_def_for_state(st).name, "repeater" | "comparator")
                })
            })
        })
    }

    /// `HangingEntityItem.useOn` for paintings: a random one of the biggest that fit.
    /// An item with a variant of its own hangs that one, if it fits.
    pub(crate) fn hang_painting(&self, g: &mut TenantInner, dim: Dimension, wall: BlockPos, d: Dir, own: Option<&str>) -> bool {
        let at = rel(wall, d);
        let o = d.offset();
        let n = [o.0, o.1, o.2];
        if n[1] != 0 {
            return false;
        }
        let base = [at.x as f64 + 0.5 - n[0] as f64 * 0.46875, at.y as f64 + 0.5, at.z as f64 + 0.5 - n[2] as f64 * 0.46875];
        let ccw = [n[2] as f64, -n[0] as f64];
        let mut fits: Vec<(&'static str, i32)> = Vec::new();
        let room = |g: &mut TenantInner, v: &str| {
            let (w, h) = super::entity_state::painting_size(v);
            let off = |n: i32| if n % 2 == 0 { 0.5 } else { 0.0 };
            let mid = [base[0] + ccw[0] * off(w), base[1] + off(h), base[2] + ccw[1] * off(w)];
            self.hanging_fits(g, dim, mid, d, Some((w, h)), None).then_some(w * h)
        };
        for v in atomic_world::vdata::tag("painting_variant", "placeable") {
            if let Some(area) = room(g, v) {
                fits.push((v, area));
            }
        }
        if own.is_some_and(|v| room(g, v.trim_start_matches("minecraft:")).is_none()) {
            return false;
        }
        let most = fits.iter().map(|f| f.1).max().unwrap_or(0);
        fits.retain(|f| f.1 == most);
        if fits.is_empty() {
            return false;
        }
        let v = fits[g.world_for_mut(dim).rand_int(fits.len() as u32) as usize].0;
        let mut nbt = super::nbt::Compound::new();
        nbt.put("variant", Tag::String(format!("minecraft:{v}")));
        nbt.put("facing", Tag::Byte(match d {
            Dir::South => 0,
            Dir::West => 1,
            Dir::North => 2,
            _ => 3,
        }));
        nbt.put("block_pos", Tag::IntArray(vec![at.x, at.y, at.z]));
        let Some(id) = self.load_entity(g, "painting", uuid::Uuid::new_v4(), dim, base, &nbt) else { return false };
        self.thing_sound(g, id, "entity.painting.place");
        true
    }
}

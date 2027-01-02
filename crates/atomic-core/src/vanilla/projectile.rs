//! Projectile consequences: entity and block hits of every simulated projectile type
//! (`AbstractArrow`, `ThrownTrident`, throwables, potions, wind charges, fireballs), arrow
//! pickup and trident return.

use atomic_world::sculk::Event;
use super::player_hurt::Blame;
use atomic_data::{block_class, BlockClass as C};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::behavior;
use atomic_world::blocks;
use atomic_world::physics::{Aabb, BlockHit};
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{self as eng, rel, Dir, UPDATE_LIMIT};
use atomic_world::Dimension;

use super::blast::{Blast, Interaction};
use super::entity_tick::{tick_projectile, HitBox, HitTarget};
use super::living::{damage_id, damage_tags};
use crate::combat::ActiveEffect;
use crate::mob_ai::{ArrowProjectile, ProjectileKind};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::worlds::config::Spot;
use atomic_plugin_api::TeleportCause;

/// `AbstractArrow.Pickup`.
pub const PICKUP_NONE: u8 = 0;
pub const PICKUP_ALLOWED: u8 = 1;
pub const PICKUP_CREATIVE: u8 = 2;

fn enchant(s: &ItemStack, name: &str) -> f32 {
    if s.is_empty() {
        0.0
    } else {
        s.enchant_level_by_name(name) as f32
    }
}

/// `Projectile.checkLeftOwner`
fn has_left(g: &TenantInner, a: &ArrowProjectile) -> bool {
    let bb = match g.players.get(&a.shooter_id) {
        Some(p) => super::player_move::bb(p),
        None => match g.mobs.iter().find(|m| m.entity_id == a.shooter_id) {
            Some(m) => crate::mob::mob_ent(m).bb(),
            None => return true,
        },
    };
    let (w, h) = super::entity_tick::projectile_size(&a.kind);
    let b = Aabb::of_entity(a.x, a.y, a.z, w, h);
    let v = [a.vx, a.vy, a.vz];
    let b = Aabb { min: [0, 1, 2].map(|k| b.min[k] + v[k].min(0.0) - 1.0), max: [0, 1, 2].map(|k| b.max[k] + v[k].max(0.0) + 1.0) };
    // Together with everything the owner rides
    let root = g.root_vehicle(a.shooter_id);
    !b.intersects(&bb) && (root == a.shooter_id || super::riding::body(g, root).is_none_or(|v| !b.intersects(&v.bb())))
}

/// `Projectile.getOwner`: one who left and came back has another id.
fn find_owner(g: &mut TenantInner, i: usize) {
    let a = &g.arrows[i];
    let here = g
        .players
        .get(&a.shooter_id)
        .map(|p| p.uuid)
        .or_else(|| crate::mob::index_of(g, a.shooter_id).map(|k| g.mobs[k].uuid));
    if here.is_some() {
        g.arrows[i].owner = here;
    } else if let Some(p) = a.owner.and_then(|u| g.players.values().find(|p| p.uuid == u)) {
        g.arrows[i].shooter_id = p.entity_id;
    }
}

/// Where the one a bullet follows is, how tall it is, its dimension, and whether it is worth it.
fn bullet_target(g: &TenantInner, id: i32) -> Option<([f64; 3], f64, Dimension, bool)> {
    if let Some(p) = g.players.get(&id) {
        return Some(([p.x, p.y, p.z], crate::mob::player_ent(p).h, p.dimension, !p.vitals.is_dead && p.gamemode != 3));
    }
    g.mobs.iter().find(|m| m.entity_id == id).map(|m| ([m.x, m.y, m.z], crate::mob::dims(m).1, m.dimension, m.health > 0.0))
}

/// The entity type tag `redirectable_projectile`
fn redirectable(k: &ProjectileKind) -> bool {
    matches!(k, ProjectileKind::Fireball { .. } | ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge)
}

/// `AbstractArrow.soundEvent`
fn hit_sound(weapon: &ItemStack) -> &'static str {
    if !weapon.is_empty() && atomic_protocol::items::item_name(weapon.item_id) == "crossbow" { "item.crossbow.hit" } else { "entity.arrow.hit" }
}

impl TenantRuntime {
    /// Spawn a projectile with default flight state and announce it.
    pub(crate) fn launch(&self, g: &mut TenantInner, mut a: ArrowProjectile) -> usize {
        a.entity_id = self.alloc_entity_id();
        a.uuid = uuid::Uuid::new_v4();
        g.arrows.push(a);
        g.arrows.len() - 1
    }

    /// Tick every projectile (`ServerLevel` entity tick order: as stored).
    pub(crate) fn tick_projectiles(&self, g: &mut TenantInner, interner: &SectionInterner) {
        if g.arrows.is_empty() {
            return;
        }
        let ids: Vec<i32> = g.arrows.iter().map(|a| a.entity_id).collect();
        for id in ids {
            let Some(i) = g.arrows.iter().position(|a| a.entity_id == id) else { continue };
            let dim = g.arrows[i].dimension;
            if g.world_for(dim).is_some_and(|w| !w.awake(g.arrows[i].x, g.arrows[i].z)) {
                continue;
            }
            if matches!(g.arrows[i].kind, ProjectileKind::EnderPearl)
                && g.players.get(&g.arrows[i].shooter_id).is_some_and(|p| p.vitals.is_dead && g.rules(p.dimension).get_bool(super::gamerules::rule::ENDER_PEARLS_VANISH_ON_DEATH))
            {
                g.arrows.remove(i);
                continue;
            }
            find_owner(g, i);
            self.trident_return(g, i);
            if let ProjectileKind::ShulkerBullet { .. } = g.arrows[i].kind {
                if g.difficulty(dim) == 0 {
                    g.arrows.remove(i);
                    continue;
                }
                self.steer_bullet(g, i);
            }
            if !g.arrows[i].left_owner {
                g.arrows[i].left_owner = g.arrows[i].age_ticks > 0 && has_left(g, &g.arrows[i]);
            }
            let targets = self.projectile_targets(g, i);
            let step = {
                let TenantInner { arrows, worlds, .. } = &mut *g;
                match worlds.get(dim) {
                    Some(w) => tick_projectile(w, &mut arrows[i], &targets),
                    None => continue,
                }
            };
            if let Some(v) = step.splash {
                self.splash(g, dim, step.old_pos, v, id, "entity.generic.splash", 6);
            }
            // Projectile.tick comes last in what the others do.
            if g.arrows[i].age_ticks == 1 {
                g.entity_event(Event::ProjectileShoot, id, g.arrows[i].shooter_id);
            }
            let mut remove = step.despawn;
            if !remove {
                for t in &step.entity_hits {
                    if self.projectile_hits_entity(g, id, *t, &step.old_pos, interner) {
                        remove = true;
                        break;
                    }
                }
            }
            if !remove {
                if let Some(b) = step.block_hit {
                    remove = self.projectile_hits_block(g, id, &b, &step.old_pos, interner);
                }
            }
            if !remove {
                remove = self.arrow_pickup(g, id);
            }
            let Some(i) = g.arrows.iter().position(|a| a.entity_id == id) else { continue };
            if remove {
                g.arrows.remove(i);
                continue;
            }
            if let ProjectileKind::ShulkerBullet { .. } = g.arrows[i].kind {
                self.turn_bullet(g, i);
            }
            let a = &g.arrows[i];
            if !a.no_physics {
                let size = if a.kind.is_arrow_like() { 0.5 } else { 0.25 };
                let (at, ground) = ([a.x, a.y, a.z], a.in_ground);
                self.touch_blocks(g, id, dim, step.old_pos, at, (size, size), ground);
            }
        }
    }

    fn projectile_targets(&self, g: &TenantInner, i: usize) -> Vec<HitBox> {
        let a = &g.arrows[i];
        let mut out = Vec::new();
        if a.dealt || a.in_ground && a.kind.is_arrow_like() {
            return out;
        }
        // Projectile.canHitEntity: the owner only after the projectile left it
        let owner_ok = a.left_owner;
        for p in g.players.values() {
            if p.dimension != a.dimension || p.vitals.is_dead || p.gamemode == 3 || (p.entity_id == a.shooter_id && !owner_ok) || a.hit_ids.contains(&p.entity_id) {
                continue;
            }
            let h = match p.pose {
                5 => 1.5,
                1 | 3 | 4 => 0.6,
                2 => 0.2,
                _ => 1.8,
            };
            out.push(HitBox { target: HitTarget::Player(p.entity_id), bb: Aabb::of_entity(p.x, p.y, p.z, 0.6, h) });
        }
        for m in g.mobs.iter() {
            if m.dimension != a.dimension || m.health <= 0.0 || (m.entity_id == a.shooter_id && !owner_ok) || a.hit_ids.contains(&m.entity_id) {
                continue;
            }
            if let Some(l) = crate::mob::dragon::parts(m) {
                out.extend(l.into_iter().enumerate().map(|(k, bb)| HitBox { target: HitTarget::Part(m.entity_id, k as u8), bb }));
                continue;
            }
            out.push(HitBox { target: HitTarget::Mob(m.entity_id), bb: super::dispenser::mob_box(m) });
        }
        for v in g.vehicles.iter() {
            if v.dimension != a.dimension
                || a.hit_ids.contains(&v.entity_id)
                || !owner_ok && g.root_vehicle(a.shooter_id) == v.entity_id
            {
                continue;
            }
            let d = &super::entity_data::VANILLA_ENTITY_TYPES[v.entity_type_id as usize];
            out.push(HitBox {
                target: HitTarget::Vehicle(v.entity_id),
                bb: Aabb::of_entity(v.x, v.y, v.z, d.width as f64, d.height as f64),
            });
        }
        // What does not live: only what is near its way, as there can be a lot of it.
        let (w, h) = super::entity_tick::projectile_size(&a.kind);
        let way = Aabb::of_entity(a.x, a.y, a.z, w, h).expand_towards([a.vx, a.vy, a.vz]).inflate(1.0);
        let mut add = |target: HitTarget, id: i32, bb: Aabb| {
            if bb.intersects(&way) && !a.hit_ids.contains(&id) {
                out.push(HitBox { target, bb });
            }
        };
        let is_wind = |k: &ProjectileKind| matches!(k, ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge);
        // AbstractWindCharge.canHitEntity: they fly through crystals and each other.
        let wind = is_wind(&a.kind);
        // AbstractHurtingProjectile.canHitEntity: not what flies through blocks, either.
        let hurting = wind
            || matches!(
                a.kind,
                ProjectileKind::Fireball { .. }
                    | ProjectileKind::SmallFireball
                    | ProjectileKind::DragonFireball
                    | ProjectileKind::WitherSkull { .. }
            );
        for e in
            g.generic_entities.iter().filter(|e| e.dimension == a.dimension && !(wind && e.kind() == "end_crystal"))
        {
            if let Some(bb) = super::attack::target_box(e) {
                add(HitTarget::Thing(e.entity_id), e.entity_id, bb);
            }
        }
        for t in g.primed_tnts.iter().filter(|t| t.dimension == a.dimension) {
            add(
                HitTarget::Solid(t.entity_id),
                t.entity_id,
                Aabb::of_entity(t.x, t.y, t.z, 0.98f32 as f64, 0.98f32 as f64),
            );
        }
        for b in g.falling_blocks.iter().filter(|b| b.dimension == a.dimension) {
            add(
                HitTarget::Solid(b.entity_id),
                b.entity_id,
                Aabb::of_entity(b.x, b.y, b.z, 0.98f32 as f64, 0.98f32 as f64),
            );
        }
        for o in g.arrows.iter().filter(|o| o.dimension == a.dimension && o.entity_id != a.entity_id) {
            if !hurting && matches!(o.kind, ProjectileKind::ShulkerBullet { .. })
                || redirectable(&o.kind) && !(wind && is_wind(&o.kind))
            {
                let (w, h) = super::entity_tick::projectile_size(&o.kind);
                add(HitTarget::Shot(o.entity_id), o.entity_id, Aabb::of_entity(o.x, o.y, o.z, w, h));
            }
        }
        out
    }

    /// `ThrownTrident.tick` loyalty return.
    fn trident_return(&self, g: &mut TenantInner, i: usize) {
        let a = &mut g.arrows[i];
        let ProjectileKind::Trident { loyalty, .. } = a.kind else { return };
        if a.in_ground && a.life > 4 {
            a.dealt = true;
        }
        if loyalty == 0 || !a.dealt {
            return;
        }
        let owner = a.shooter_id;
        let Some(p) = g.players.get(&owner).filter(|p| !p.vitals.is_dead && p.gamemode != 3) else { return };
        let eye = [p.x, p.y + 1.62, p.z];
        let a = &mut g.arrows[i];
        a.no_physics = true;
        a.in_ground = false;
        let d = [eye[0] - a.x, eye[1] - a.y, eye[2] - a.z];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
        let k = loyalty as f64;
        a.y += d[1] * 0.015 * k;
        let s = 0.05 * k;
        a.vx = a.vx * 0.95 + d[0] / l * s;
        a.vy = a.vy * 0.95 + d[1] / l * s;
        a.vz = a.vz * 0.95 + d[2] / l * s;
    }

    /// `AbstractArrow.playerTouch`.
    fn arrow_pickup(&self, g: &mut TenantInner, id: i32) -> bool {
        let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) else { return false };
        if !a.kind.is_arrow_like() {
            return false;
        }
        if a.shake > 0 {
            a.shake -= 1;
        }
        if !(a.in_ground || a.no_physics) || a.shake > 0 {
            return false;
        }
        let (dim, pickup, owner, no_phys) = (a.dimension, a.pickup, a.shooter_id, a.no_physics);
        let item = match a.kind {
            ProjectileKind::Trident { item, .. } => item,
            _ if !a.item.is_empty() => a.item,
            _ => atomic_data::item_id_by_name("arrow").map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1)),
        };
        let bb = Aabb::of_entity(a.x, a.y, a.z, 0.5, 0.5);
        let hit = g
            .players
            .values()
            .filter(|p| p.dimension == dim && !p.vitals.is_dead && p.gamemode != 3)
            // Player.aiStep: getBoundingBox().inflate(1, 0.5, 1)
            .find(|p| {
                let b = Aabb::of_entity(p.x, p.y, p.z, 0.6, 1.8);
                Aabb { min: [b.min[0] - 1.0, b.min[1] - 0.5, b.min[2] - 1.0], max: [b.max[0] + 1.0, b.max[1] + 0.5, b.max[2] + 1.0] }.intersects(&bb)
            })
            .map(|p| (p.entity_id, p.gamemode == 1, p.inventory.slots.iter().skip(9).take(36).any(|s| s.is_empty() || (s.can_stack_with(&item) && s.count < s.max_stack_size()))));
        let Some((eid, creative, room)) = hit else { return false };
        let take = match pickup {
            PICKUP_ALLOWED => room,
            PICKUP_CREATIVE => creative,
            _ => false,
        } || (no_phys && owner == eid && room);
        if !take {
            return false;
        }
        if pickup == PICKUP_ALLOWED || no_phys {
            self.give_or_drop(g, eid, item);
        }
        g.to_watchers(id, encode_take_item_entity(id, eid, 1, self.compression));
        true
    }

    fn play_at(&self, g: &TenantInner, dim: Dimension, at: (f64, f64, f64), name: &str, source: i32, vol: f32, pitch: f32) {
        g.play_sound(dim, at, name, source, vol, pitch, None, self.compression);
    }

    /// `onHitEntity` + `onHit`; true when the projectile is discarded.
    fn projectile_hits_entity(&self, g: &mut TenantInner, id: i32, t: HitTarget, old: &[f64; 3], interner: &SectionInterner) -> bool {
        let Some(i) = g.arrows.iter().position(|a| a.entity_id == id) else { return true };
        let a = &g.arrows[i];
        let (dim, owner, kind) = (a.dimension, a.shooter_id, a.kind);
        let (vel, pos, weapon) = ([a.vx, a.vy, a.vz], (a.x, a.y, a.z), a.weapon);
        let (crit, base, fire) = (a.crit, a.damage as f64, a.fire);
        let attacker = (owner >= 0).then_some(owner);
        g.game_event(dim, Event::ProjectileLand, [pos.0, pos.1, pos.2], id, 0);
        let mut from = self.blame(g, id, attacker);
        let t = match t {
            HitTarget::Part(m, k) => {
                from.part = Some(k);
                HitTarget::Mob(m)
            }
            t => t,
        };
        let (target_id, mob_name) = match t {
            HitTarget::Player(p) => (p, "player"),
            HitTarget::Thing(c) | HitTarget::Shot(c) | HitTarget::Solid(c) => (c, ""),
            HitTarget::Part(..) => return false,
            HitTarget::Vehicle(v) => (v, ""),
            HitTarget::Mob(m) => match g.mobs.iter().find(|o| o.entity_id == m) {
                Some(o) => (m, o.def().name),
                None => return false,
            },
        };
        // Entity.deflection: breezes blow away what is not wind.
        if mob_name == "breeze" && !matches!(kind, ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge) {
            let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) else { return true };
            if std::mem::replace(&mut a.turned_by, target_id) != target_id {
                a.power *= 0.5;
                let m = g.mobs.iter().find(|m| m.entity_id == target_id).map(|m| (m.x, m.y, m.z));
                self.play_at(g, dim, m.unwrap_or(pos), "entity.breeze.deflect", 5, 1.0, 1.0);
                self.bounce(g, id, [-0.5; 3]);
            }
            return false;
        }
        if let HitTarget::Shot(o) = t {
            self.redirect(g, o, owner);
        }
        match kind {
            ProjectileKind::Arrow { pierce_left, .. } => {
                let speed = (vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]).sqrt() as f32;
                let mut d = base;
                // power: +0.5 * level + 0.5 base damage
                let power = enchant(&weapon, "power");
                if power > 0.0 {
                    d += (0.5 * power + 0.5) as f64;
                }
                let mut dmg = (speed as f64 * d).clamp(0.0, i32::MAX as f64).ceil() as i32;
                if crit {
                    dmg += g.world_for_mut(dim).rand_int((dmg / 2 + 2).max(1) as u32) as i32;
                }
                if fire && mob_name != "enderman" {
                    self.ignite(g, t, 100);
                }
                let victim = g
                    .subject(target_id)
                    .filter(|_| matches!(t, HitTarget::Player(_) | HitTarget::Mob(_) | HitTarget::Vehicle(_)));
                let hurt = self.hurt_target(g, t, dmg as f32, "arrow", &from);
                if hurt {
                    let alive = g.players.get(&target_id).map_or_else(|| g.mobs.iter().any(|m| m.entity_id == target_id && m.health > 0.0), |p| !p.vitals.is_dead);
                    if let (false, Some(v)) = (alive, victim) {
                        if let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) {
                            a.killed.push(v);
                            let (dead, weapon) = (a.killed.clone(), a.weapon);
                            if let Some(p) = attacker.filter(|a| g.players.contains_key(a)) {
                                self.criterion_arrow(g, p, &dead, &weapon);
                            }
                        }
                    }
                    if mob_name == "enderman" {
                        return false;
                    }
                    if pierce_left == 0 && !matches!(kind, ProjectileKind::Arrow { pierce_left, .. } if pierce_left > 0) {
                        super::enchants::sticks(g, target_id, false);
                    }
                    let punch = enchant(&weapon, "punch");
                    if punch > 0.0 {
                        let h = (vel[0] * vel[0] + vel[2] * vel[2]).sqrt();
                        let resist = match g.players.get(&target_id) {
                            Some(p) => super::living::player_attribute(p, "knockback_resistance"),
                            None => g.mobs.iter().find(|m| m.entity_id == target_id).map_or(0.0, |m| crate::mob::attribute(m, super::attributes::attr::KNOCKBACK_RESISTANCE)),
                        };
                        if h > 0.0 && resist < 1.0 {
                            let k = punch as f64 * 0.6 * (1.0 - resist);
                            self.push_target(g, target_id, [vel[0] / h * k, 0.1, vel[2] / h * k]);
                        }
                    }
                    self.answered(g, target_id, &from, Some(weapon));
                    self.tipped_effects(g, id, target_id);
                    let pitch = 1.2 / (g.world_for_mut(dim).rand_f32() * 0.2 + 0.9);
                    self.play_at(g, dim, pos, hit_sound(&weapon), 6, 1.0, pitch);
                    if let (HitTarget::Player(_), Some(p)) = (t, attacker.and_then(|a| g.players.get(&a))) {
                        if p.entity_id != target_id {
                            let _ = p.tx.try_send(encode_game_event(6, 0.0, self.compression));
                        }
                    }
                    if pierce_left > 0 {
                        if let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) {
                            a.hit_ids.push(target_id);
                            if let ProjectileKind::Arrow { pierce_left, .. } = &mut a.kind {
                                *pierce_left -= 1;
                            }
                        }
                        return false;
                    }
                    true
                } else {
                    self.bounce(g, id, [-0.1, -0.1, -0.1])
                }
            }
            ProjectileKind::Trident { channeling, .. } => {
                let mut dmg = base as f32;
                let impaling = enchant(&weapon, "impaling");
                let aquatic = matches!(mob_name, "axolotl" | "cod" | "dolphin" | "elder_guardian" | "glow_squid" | "guardian" | "pufferfish" | "salmon" | "squid" | "tadpole" | "tropical_fish" | "turtle");
                if impaling > 0.0 && aquatic {
                    dmg += 2.5 * impaling;
                }
                if let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) {
                    a.dealt = true;
                }
                if self.hurt_target(g, t, dmg, "trident", &from) {
                    if mob_name == "enderman" {
                        return false;
                    }
                    self.answered(g, target_id, &from, Some(weapon));
                }
                if channeling && g.thundering(dim) && behavior::raining_at(g.world_for_mut(dim), BlockPos::new(pos.0.floor() as i32, pos.1.floor() as i32, pos.2.floor() as i32)) {
                    let by = attacker.filter(|a| g.players.contains_key(a));
                    let at = [pos.0.floor() + 0.5, pos.1.floor(), pos.2.floor() + 0.5];
                    self.strike(g, dim, at, false, by);
                    self.play_at(g, dim, pos, "item.trident.thunder", 6, 5.0, 1.0);
                }
                self.play_at(g, dim, pos, "item.trident.hit", 6, 1.0, 1.0);
                self.bounce(g, id, [-0.02, -0.2, -0.02])
            }
            ProjectileKind::Snowball => {
                let d = if mob_name == "blaze" { 3.0 } else { 0.0 };
                self.hurt_target(g, t, d, "thrown", &from);
                self.throwable_landed(g, id, kind, old, None, interner)
            }
            ProjectileKind::Egg | ProjectileKind::EnderPearl => {
                self.hurt_target(g, t, 0.0, "thrown", &from);
                self.throwable_landed(g, id, kind, old, None, interner)
            }
            ProjectileKind::ExperienceBottle | ProjectileKind::Potion { .. } => self.throwable_landed(g, id, kind, old, None, interner),
            ProjectileKind::WindCharge => {
                if self.hurt_target(g, t, 1.0, "wind_charge", &from) {
                    self.answered(g, target_id, &from, None);
                }
                self.explode(g, dim, pos, Blast { source: Some(id), ..Blast::new(1.2, Interaction::Trigger) }, interner);
                true
            }
            ProjectileKind::WitherSkull { blue } => {
                let hurt = self.hurt_target(g, t, 8.0, "wither_skull", &from);
                if hurt {
                    self.answered(g, target_id, &from, None);
                }
                let secs = match g.difficulty(dim) {
                    2 => 10,
                    3 => 40,
                    _ => 0,
                };
                if hurt && secs > 0 {
                    self.add_effect(g, target_id, crate::combat::effect_id::WITHER, 1, 20 * secs);
                }
                let b = Blast { resistance_cap: blue.then_some(0.8), attacker, ..Blast::new(1.0, Interaction::Mob) };
                self.explode(g, dim, pos, b, interner);
                true
            }
            ProjectileKind::Fireball { power } => {
                self.hurt_target(g, t, 6.0, "fireball", &from);
                self.answered(g, target_id, &from, None);
                self.explode(g, dim, pos, Blast { fire: g.rules(dim).get_bool(super::gamerules::rule::MOB_GRIEFING), attacker, ..Blast::new(power as f32, Interaction::Mob) }, interner);
                true
            }
            ProjectileKind::SmallFireball => {
                self.ignite(g, t, 100);
                if self.hurt_target(g, t, 5.0, "fireball", &from) {
                    self.answered(g, target_id, &from, None);
                }
                true
            }
            ProjectileKind::BreezeWindCharge => {
                if self.hurt_target(g, t, 1.0, "wind_charge", &from) {
                    self.answered(g, target_id, &from, None);
                }
                self.explode(g, dim, pos, Blast { source: Some(id), breeze: true, ..Blast::new(3.0, Interaction::Trigger) }, interner);
                true
            }
            ProjectileKind::DragonFireball => {
                if attacker != Some(target_id) {
                    self.breath_lands(g, dim, [pos.0, pos.1, pos.2], attacker);
                }
                true
            }
            ProjectileKind::LlamaSpit => {
                if attacker.is_some_and(|a| g.players.contains_key(&a) || g.mobs.iter().any(|m| m.entity_id == a)) {
                    if self.hurt_target(g, t, 1.0, "spit", &from) {
                        self.answered(g, target_id, &from, None);
                    }
                }
                false
            }
            ProjectileKind::ShulkerBullet { .. } => {
                if self.hurt_target(g, t, 4.0, "mob_projectile", &from) {
                    self.answered(g, target_id, &from, None);
                    self.add_effect(g, target_id, crate::combat::effect_id::LEVITATION, 0, 200);
                }
                g.game_event(dim, Event::EntityDamage, [pos.0, pos.1, pos.2], id, 0);
                true
            }
        }
    }

    /// `Projectile.onHit`: a fireball or wind charge that was hit flies where the shooter `by` looks.
    fn redirect(&self, g: &mut TenantInner, id: i32, by: i32) {
        let look = match g.players.get(&by) {
            Some(p) => Some((p.yaw, p.pitch)),
            None => crate::mob::index_of(g, by).map(|i| (g.mobs[i].yaw, g.mobs[i].pitch())),
        };
        let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id && redirectable(&a.kind)) else { return };
        a.power = 0.1;
        // Without a shooter it belongs to nobody from now on.
        (a.shooter_id, a.owner) = (if look.is_some() { by } else { -1 }, None);
        if let Some((yaw, pitch)) = look {
            let (y, x) = ((yaw as f64).to_radians(), (pitch as f64).to_radians());
            let v = [-y.sin() * x.cos(), -x.sin(), y.cos() * x.cos()];
            (a.vx, a.vy, a.vz) = (v[0], v[1], v[2]);
            g.to_watchers(id, encode_set_entity_motion(id, v[0], v[1], v[2], self.compression));
        }
    }

    /// `doPostAttackEffects` of a projectile: only what the victim wears answers.
    fn answered(&self, g: &mut TenantInner, target: i32, from: &Blame, weapon: Option<ItemStack>) {
        self.post_attack(g, target, from, weapon);
        self.bury_doomed(g);
    }

    /// `Projectile.deflect(REVERSE)` followed by the class's motion scaling.
    fn bounce(&self, g: &mut TenantInner, id: i32, k: [f64; 3]) -> bool {
        let turn = crate::mob::Rng(g.meta.world_age as u64 ^ (id as u64) << 32).f32();
        let dim_motion = {
            let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) else { return true };
            a.yaw += 170.0 + turn * 20.0;
            a.vx *= k[0];
            a.vy *= k[1];
            a.vz *= k[2];
            (a.dimension, a.vx, a.vy, a.vz, a.pickup, a.x, a.y, a.z)
        };
        let (dim, vx, vy, vz, pickup, x, y, z) = dim_motion;
        g.to_watchers(id, encode_set_entity_motion(id, vx, vy, vz, self.compression));
        if vx * vx + vy * vy + vz * vz < 1.0e-7 {
            if pickup == PICKUP_ALLOWED {
                let arrow = atomic_data::item_id_by_name("arrow").map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1));
                self.spawn_dropped_item_locked(g, dim, arrow, x, y + 0.1, z);
            }
            return true;
        }
        false
    }

    /// `onHitBlock` + `onHit`.
    fn projectile_hits_block(&self, g: &mut TenantInner, id: i32, h: &BlockHit, old: &[f64; 3], interner: &SectionInterner) -> bool {
        let Some(a) = g.arrows.iter_mut().find(|a| a.entity_id == id) else { return true };
        let (dim, kind, owner, fire, weapon) = (a.dimension, a.kind, a.shooter_id, a.fire, a.weapon);
        if a.kind.is_arrow_like() {
            a.crit = false;
            a.shake = 7;
            a.hit_ids.clear();
        }
        let pos = (a.x, a.y, a.z);
        let face = Dir::ALL[h.face as usize % 6];
        let st = g.world_for_mut(dim).get_block(h.pos);
        g.game_event(dim, Event::ProjectileLand, super::sculk::mid(h.pos), id, st);
        self.block_projectile_hit(g, dim, h, st, kind, fire, owner, interner);
        if atomic_data::block_def_for_state(st).name == "target" && g.players.contains_key(&owner) {
            let power = atomic_data::block_state::get_property(g.world_for_mut(dim).get_block(h.pos), "power").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            self.award_custom(g, owner, "target_hit", 1);
            let arrow = g.subject(id);
            self.criterion(g, owner, "target_hit", &|g, w, me| {
                super::advancements::within(&w["signal_strength"], power)
                    && (w["projectile"].is_null() || arrow.as_ref().is_some_and(|a| super::advancements::about(g, &w["projectile"], a, me.pos)))
            });
        }
        match kind {
            ProjectileKind::Arrow { .. } | ProjectileKind::Trident { .. } => {
                let pitch = 1.2 / (g.world_for_mut(dim).rand_f32() * 0.2 + 0.9);
                let s = if matches!(kind, ProjectileKind::Trident { .. }) { "item.trident.hit_ground" } else { hit_sound(&weapon) };
                self.play_at(g, dim, pos, s, 6, 1.0, pitch);
                false
            }
            ProjectileKind::WindCharge => {
                let (dx, dy, dz) = face.offset();
                let c = (h.loc[0] + dx as f64 * 0.25, h.loc[1] + dy as f64 * 0.25, h.loc[2] + dz as f64 * 0.25);
                self.explode(g, dim, c, Blast { source: Some(id), ..Blast::new(1.2, Interaction::Trigger) }, interner);
                true
            }
            ProjectileKind::WitherSkull { blue } => {
                let b = Blast { resistance_cap: blue.then_some(0.8), attacker: (owner >= 0).then_some(owner), ..Blast::new(1.0, Interaction::Mob) };
                self.explode(g, dim, pos, b, interner);
                true
            }
            ProjectileKind::Fireball { power } => {
                let b = Blast { fire: g.rules(dim).get_bool(super::gamerules::rule::MOB_GRIEFING), attacker: (owner >= 0).then_some(owner), ..Blast::new(power as f32, Interaction::Mob) };
                self.explode(g, dim, pos, b, interner);
                true
            }
            ProjectileKind::SmallFireball => {
                let p = rel(h.pos, face);
                let free = blocks::is_air(g.world_for_mut(dim).get_block(p));
                let lit = free && self.may_light(g, dim, p, atomic_plugin_api::FireCause::Fireball, None);
                self.world_act(g, dim, interner, |w, cx| {
                    if lit && blocks::is_air(w.get_block(p)) {
                        let f = behavior::fire_state(w, p);
                        eng::set_block(w, cx, p, f, 3, UPDATE_LIMIT);
                    }
                });
                true
            }
            ProjectileKind::BreezeWindCharge => {
                let (dx, dy, dz) = face.offset();
                let c = (h.loc[0] + dx as f64 * 0.25, h.loc[1] + dy as f64 * 0.25, h.loc[2] + dz as f64 * 0.25);
                self.explode(g, dim, c, Blast { source: Some(id), breeze: true, ..Blast::new(3.0, Interaction::Trigger) }, interner);
                true
            }
            ProjectileKind::DragonFireball => {
                self.breath_lands(g, dim, [pos.0, pos.1, pos.2], (owner >= 0).then_some(owner));
                true
            }
            ProjectileKind::LlamaSpit => true,
            ProjectileKind::ShulkerBullet { .. } => {
                self.send_particles(g, dim, "explosion", [pos.0, pos.1, pos.2], 2, [0.2; 3], 0.0);
                self.play_at(g, dim, pos, "entity.shulker_bullet.hit", 5, 1.0, 1.0);
                g.game_event(dim, Event::EntityDamage, [pos.0, pos.1, pos.2], id, 0);
                true
            }
            _ => self.throwable_landed(g, id, kind, old, Some(h), interner),
        }
    }

    /// `DragonFireball.onHit`
    fn breath_lands(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], owner: Option<i32>) {
        let b = Aabb::of_entity(at[0], at[1], at[2], 1.0, 1.0);
        let b = Aabb { min: [b.min[0] - 4.0, b.min[1] - 2.0, b.min[2] - 4.0], max: [b.max[0] + 4.0, b.max[1] + 2.0, b.max[2] + 4.0] };
        let near = |p: [f64; 3]| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f64>() < 16.0;
        let on = g
            .players
            .values()
            .filter(|p| p.dimension == dim && !p.vitals.is_dead && p.gamemode != 3 && super::player_move::bb(p).intersects(&b))
            .map(|p| [p.x, p.y, p.z])
            .chain(g.mobs.iter().filter(|m| m.dimension == dim && m.health > 0.0 && crate::mob::mob_ent(m).bb().intersects(&b)).map(|m| [m.x, m.y, m.z]))
            .find(|p| near(*p));
        let p = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        g.level_event(dim, 2006, p, 1, false, self.compression);
        self.spread_breath(g, dim, on.unwrap_or(at), owner, 3.0, 600, (7.0 - 3.0) / 600.0, 1);
    }

    /// `ShulkerBullet.tick` before it moves.
    fn steer_bullet(&self, g: &mut TenantInner, i: usize) {
        let ProjectileKind::ShulkerBullet { target, d, .. } = g.arrows[i].kind else { return };
        let alive = bullet_target(g, target).is_some_and(|t| t.3);
        let a = &mut g.arrows[i];
        if alive {
            let d = d.map(|v| (v * 1.025).clamp(-1.0, 1.0));
            if let ProjectileKind::ShulkerBullet { d: own, .. } = &mut a.kind {
                *own = d;
            }
            a.vx += (d[0] - a.vx) * 0.2;
            a.vy += (d[1] - a.vy) * 0.2;
            a.vz += (d[2] - a.vz) * 0.2;
        } else if !a.no_gravity {
            a.vy -= 0.04;
        }
    }

    /// And after it.
    fn turn_bullet(&self, g: &mut TenantInner, i: usize) {
        let ProjectileKind::ShulkerBullet { target, dir, steps, .. } = g.arrows[i].kind else { return };
        let Some((at, _, _, _)) = bullet_target(g, target) else { return };
        let mut dir = dir;
        let axis = |d: i8| if d < 0 { None } else { Some(Dir::ALL[d as usize].axis()) };
        if steps > 0 {
            if let ProjectileKind::ShulkerBullet { steps, .. } = &mut g.arrows[i].kind {
                *steps -= 1;
            }
            if steps == 1 {
                self.aim_bullet(g, i, axis(dir));
                if let ProjectileKind::ShulkerBullet { dir: d, .. } = g.arrows[i].kind {
                    dir = d;
                }
            }
        }
        let Some(ax) = axis(dir) else { return };
        let a = &g.arrows[i];
        let b = BlockPos::new(a.x.floor() as i32, a.y.floor() as i32, a.z.floor() as i32);
        let t = at.map(|v| v.floor() as i32);
        let next = rel(b, Dir::ALL[dir as usize]);
        let blocked = g.world_for(a.dimension).is_some_and(|w| atomic_data::state_props::face_sturdy(w.get_block(next), 1));
        // Which of the coordinates an axis is about
        let same = match ax {
            0 => b.x == t[0],
            1 => b.y == t[1],
            _ => b.z == t[2],
        };
        if blocked || same {
            self.aim_bullet(g, i, Some(ax));
        }
    }

    /// `ShulkerBullet.selectNextMoveDirection`
    pub(crate) fn aim_bullet(&self, g: &mut TenantInner, i: usize, axis: Option<u8>) {
        let a = &g.arrows[i];
        let ProjectileKind::ShulkerBullet { target, .. } = a.kind else { return };
        let (dim, at) = (a.dimension, [a.x, a.y, a.z]);
        let b = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        let (to, half) = match bullet_target(g, target) {
            Some((p, h, _, _)) => (BlockPos::new(p[0].floor() as i32, (p[1] + h * 0.5).floor() as i32, p[2].floor() as i32), h * 0.5),
            None => (rel(b, Dir::Down), 0.5),
        };
        let mut r = crate::mob::Rng(g.world_for_mut(dim).rand_u64());
        let w = g.world_for_mut(dim);
        let mut dir: i8 = -1;
        let mut goal = [to.x as f64 + 0.5, to.y as f64 + half, to.z as f64 + 0.5];
        let c = super::sculk::mid(to);
        if (0..3).map(|k| (c[k] - at[k]).powi(2)).sum::<f64>() >= 4.0 {
            let free = |d: Dir| blocks::is_air(w.get_block(rel(b, d)));
            let mut l: Vec<Dir> = Vec::new();
            for (ax, here, there, up, down) in [(0, b.x, to.x, Dir::East, Dir::West), (1, b.y, to.y, Dir::Up, Dir::Down), (2, b.z, to.z, Dir::South, Dir::North)] {
                if axis == Some(ax) {
                    continue;
                }
                if here < there && free(up) {
                    l.push(up);
                } else if here > there && free(down) {
                    l.push(down);
                }
            }
            let mut d = Dir::ALL[r.int(6) as usize];
            if l.is_empty() {
                let mut n = 5;
                while !free(d) && n > 0 {
                    d = Dir::ALL[r.int(6) as usize];
                    n -= 1;
                }
            } else {
                d = l[r.int(l.len() as i32) as usize];
            }
            dir = Dir::ALL.iter().position(|x| *x == d).unwrap_or(0) as i8;
            let o = d.offset();
            goal = [at[0] + o.0 as f64, at[1] + o.1 as f64, at[2] + o.2 as f64];
        }
        let v = [goal[0] - at[0], goal[1] - at[1], goal[2] - at[2]];
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let v = if len == 0.0 { [0.0; 3] } else { v.map(|x| x / len * 0.15) };
        let n = 10 + r.int(5) as i16 * 10;
        g.arrows[i].kind = ProjectileKind::ShulkerBullet { target, dir, steps: n, d: v };
    }

    /// `BlockBehaviour.onProjectileHit`.
    #[allow(clippy::too_many_arguments)]
    fn block_projectile_hit(&self, g: &mut TenantInner, dim: Dimension, h: &BlockHit, st: u16, kind: ProjectileKind, fire: bool, owner: i32, interner: &SectionInterner) {
        let pos = h.pos;
        let prop = |n: &str| atomic_data::block_state::get_property(st, n);
        let with = |n: &str, v: &str| atomic_data::block_state::with_property(st, n, v).unwrap_or(st);
        let face = Dir::ALL[h.face as usize % 6];
        // Projectile.mayInteract
        let may = if g.players.contains_key(&owner) {
            g.may_interact(owner, dim, pos)
        } else {
            !g.mobs.iter().any(|m| m.entity_id == owner) || g.rules(dim).get_bool(super::gamerules::rule::MOB_GRIEFING)
        };
        match block_class(st) {
            C::TargetBlock => {
                // TargetBlock.getRedstoneStrength
                let f = |v: f64| (v - v.floor() - 0.5).abs();
                let (dx, dy, dz) = (f(h.loc[0]), f(h.loc[1]), f(h.loc[2]));
                let d = match face.axis() {
                    1 => dx.max(dz),
                    2 => dx.max(dy),
                    _ => dy.max(dz),
                };
                let power = ((15.0 * ((0.5 - d) / 0.5).clamp(0.0, 1.0)).ceil() as i32).max(1);
                let ticks = if kind.is_arrow_like() { 20 } else { 8 };
                let block = atomic_data::state_to_block_id(st);
                self.world_act(g, dim, interner, |w, cx| {
                    if !w.vr.as_ref().is_some_and(|v| v.ticks.has_scheduled(pos, block)) {
                        eng::set_block(w, cx, pos, with("power", &power.to_string()), 3, UPDATE_LIMIT);
                        eng::schedule_tick(w, cx, pos, block, ticks, eng::prio::NORMAL);
                    }
                });
            }
            C::TntBlock if fire && may && self.may_alter(g, owner, dim, pos) => {
                self.prime_tnt(g, dim, pos);
                self.set_state(g, dim, interner, pos, blocks::AIR, 3);
            }
            C::CampfireBlock if fire && may && prop("lit") == Some("false") && prop("waterlogged") == Some("false") && self.may_alter(g, owner, dim, pos) => {
                self.set_state(g, dim, interner, pos, with("lit", "true"), 11);
            }
            C::CandleBlock | C::CandleCakeBlock if fire && prop("lit") == Some("false") && prop("waterlogged") != Some("true") && self.may_alter(g, owner, dim, pos) => {
                self.set_state(g, dim, interner, pos, with("lit", "true"), 11);
            }
            C::BellBlock => {
                let proper = face.axis() != 1 && h.loc[1] - pos.y as f64 <= 0.8124;
                if proper {
                    self.world_act(g, dim, interner, |w, cx| behavior::ring_bell(w, cx, pos, st, face, owner));
                }
            }
            C::BigDripleafBlock => {
                self.world_act(g, dim, interner, |w, cx| behavior::dripleaf_tilt(w, cx, pos, st, "full"));
            }
            C::ChorusFlowerBlock | C::DecoratedPotBlock => {
                if may && g.rules(dim).get_bool(super::gamerules::rule::PROJECTILES_CAN_BREAK_BLOCKS) && self.may_alter(g, owner, dim, pos) {
                    self.world_act(g, dim, interner, |w, cx| eng::destroy_block(w, cx, pos, true, UPDATE_LIMIT));
                }
            }
            C::PointedDripstoneBlock if may && matches!(kind, ProjectileKind::Trident { .. }) && self.may_alter(g, owner, dim, pos) => {
                self.world_act(g, dim, interner, |w, cx| eng::destroy_block(w, cx, pos, true, UPDATE_LIMIT));
            }
            C::AmethystBlock | C::AmethystClusterBlock | C::BuddingAmethystBlock => {
                let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
                let pitch = 0.5 + g.world_for_mut(dim).rand_f32() * 1.2;
                self.play_at(g, dim, at, "block.amethyst_block.hit", 4, 1.0, pitch);
                self.play_at(g, dim, at, "block.amethyst_block.chime", 4, 1.0, pitch);
            }
            _ => {

            }
        }
    }

    /// `onHit` of pearls, eggs, snowballs, bottles and potions.
    fn throwable_landed(&self, g: &mut TenantInner, id: i32, kind: ProjectileKind, old: &[f64; 3], block: Option<&BlockHit>, interner: &SectionInterner) -> bool {
        let comp = self.compression;
        let Some(a) = g.arrows.iter().find(|a| a.entity_id == id) else { return true };
        let (dim, owner, pos) = (a.dimension, a.shooter_id, (a.x, a.y, a.z));
        let vel = (a.vx, a.vy, a.vz);
        match kind {
            ProjectileKind::EnderPearl => {
                let mut tp = false;
                let mut from = (0.0, 0.0, 0.0);
                if let Some(p) = g.players.get(&owner).filter(|p| p.dimension == dim && !p.vitals.is_dead) {
                    let to = Spot::of(*old, (p.yaw, p.pitch));
                    if !self.may_teleport(g, owner, dim, to, TeleportCause::EnderPearl) {
                        return true;
                    }
                }
                if let Some(p) = g.players.get_mut(&owner) {
                    if p.dimension == dim && !p.vitals.is_dead {
                        from = (p.x, p.y, p.z);
                        p.vitals.fall_distance = 0.0;
                        use super::player_move::{relative, send_teleport};
                        send_teleport(p, *old, (0.0, 0.0), relative::X_ROT | relative::Y_ROT | relative::DELTA, comp);
                        tp = true;
                    }
                }
                if tp {
                    if g.world_for_mut(dim).rand_f32() < 0.05 && g.rules(dim).get_bool(super::gamerules::rule::DO_MOB_SPAWNING) {
                        self.summon_entity(g, dim, "endermite", from, &super::nbt::Compound::new());
                    }
                    self.damage_player_locked(g, owner, 5.0, damage_id("ender_pearl"), None);
                    self.play_at(g, dim, (old[0], old[1], old[2]), "entity.player.teleport", 7, 1.0, 1.0);
                }
            }
            ProjectileKind::Egg => {
                let w = g.world_for_mut(dim);
                let n = if w.rand_int(8) == 0 {
                    if w.rand_int(32) == 0 {
                        4
                    } else {
                        1
                    }
                } else {
                    0
                };
                for _ in 0..n {
                    let mut nbt = super::nbt::Compound::new();
                    nbt.put("Age", super::nbt::Tag::Int(-24000));
                    self.summon_entity(g, dim, "chicken", pos, &nbt);
                }
                g.to_watchers(id, encode_entity_event(id, 3, comp));
            }
            ProjectileKind::Snowball => g.to_watchers(id, encode_entity_event(id, 3, comp)),
            ProjectileKind::ExperienceBottle => {
                let w = g.world_for_mut(dim);
                let xp = 3 + w.rand_int(5) as i32 + w.rand_int(5) as i32;
                let at = block.map_or(pos, |b| (b.loc[0], b.loc[1], b.loc[2]));
                self.award_xp_locked(g, dim, at, xp);
                let bp = BlockPos::new(pos.0.floor() as i32, pos.1.floor() as i32, pos.2.floor() as i32);
                g.level_event(dim, 2002, bp, -13083194, false, comp);
                let _ = vel;
            }
            ProjectileKind::Potion { lingering } => self.potion_splash(g, id, lingering, block, interner),
            _ => {}
        }
        true
    }

    fn potion_splash(&self, g: &mut TenantInner, id: i32, lingering: bool, block: Option<&BlockHit>, interner: &SectionInterner) {
        let comp = self.compression;
        let Some(a) = g.arrows.iter().find(|a| a.entity_id == id) else { return };
        let (dim, owner, pos, item) = (a.dimension, a.shooter_id, (a.x, a.y, a.z), a.item);
        let contents = super::clouds::contents_of(&item);
        let effects = super::clouds::doses(&contents, 1.0);
        let water = contents.get("potion").and_then(super::nbt::Tag::as_str).is_some_and(|p| p.trim_start_matches("minecraft:") == "water");
        let attacker = (owner >= 0).then_some(owner);
        if water && effects.is_empty() {
            if let Some(h) = block {
                let face = Dir::ALL[h.face as usize % 6];
                let p1 = rel(h.pos, face);
                let mut all = vec![p1, h.pos];
                all.extend(Dir::HORIZONTAL.iter().map(|&d| rel(p1, d)));
                for p in all {
                    self.dowse(g, dim, p, interner);
                }
            }
            for p in g.players.values_mut().filter(|p| p.dimension == dim) {
                if (p.x - pos.0).powi(2) + (p.y - pos.1).powi(2) + (p.z - pos.2).powi(2) < 16.0 {
                    p.vitals.fire_ticks = 0;
                }
            }
            for m in g.mobs.iter_mut().filter(|m| m.dimension == dim) {
                if (m.x - pos.0).powi(2) + (m.y - pos.1).powi(2) + (m.z - pos.2).powi(2) < 16.0 {
                    m.fire_ticks = 0;
                }
            }
        } else if lingering {
            if !effects.is_empty() {
                use super::nbt::Tag;
                let scale = super::clouds::duration_scale(&item, 0.25);
                let more = [
                    ("Radius", Tag::Float(3.0)),
                    ("RadiusOnUse", Tag::Float(-0.5)),
                    ("Duration", Tag::Int(600)),
                    ("WaitTime", Tag::Int(10)),
                    ("RadiusPerTick", Tag::Float(-3.0 / 600.0)),
                    ("potion_duration_scale", Tag::Float(scale)),
                ];
                self.spread_cloud(g, dim, [pos.0, pos.1, pos.2], attacker, contents.clone(), &more);
            }
        } else {
            let hit = block.map_or([pos.0, pos.1, pos.2], |b| b.loc);
            let bb = Aabb::of_entity(hit[0], hit[1], hit[2], 0.25, 0.25);
            let area = Aabb { min: [bb.min[0] - 4.0, bb.min[1] - 2.0, bb.min[2] - 4.0], max: [bb.max[0] + 4.0, bb.max[1] + 2.0, bb.max[2] + 4.0] };
            let dist2 = |o: &Aabb| (0..3).map(|i| (o.min[i] - bb.max[i]).max(bb.min[i] - o.max[i]).max(0.0).powi(2)).sum::<f64>();
            let mut victims: Vec<(i32, f64)> = Vec::new();
            for p in g.players.values().filter(|p| p.dimension == dim && !p.vitals.is_dead && p.gamemode != 3) {
                let b = Aabb::of_entity(p.x, p.y, p.z, 0.6, 1.8);
                if b.intersects(&area) && dist2(&b) < 16.0 {
                    victims.push((p.entity_id, 1.0 - dist2(&b).sqrt() / 4.0));
                }
            }
            for m in g.mobs.iter().filter(|m| m.dimension == dim && m.health > 0.0) {
                let b = Aabb::of_entity(m.x, m.y, m.z, m.def().width as f64, m.def().height as f64);
                if b.intersects(&area) && dist2(&b) < 16.0 {
                    victims.push((m.entity_id, 1.0 - dist2(&b).sqrt() / 4.0));
                }
            }
            for (eid, scale) in victims {
                for e in &effects {
                    if super::clouds::at_once(e.effect_id) {
                        self.instant_effect(g, eid, e.effect_id, e.amplifier, scale, attacker);
                    } else {
                        let d = if e.duration_ticks == -1 { -1 } else { (scale * e.duration_ticks as f64 + 0.5) as i32 };
                        if d > 20 || d == -1 {
                            self.give_effect(g, eid, ActiveEffect { duration_ticks: d, ..*e });
                        }
                    }
                }
            }
        }
        // 2002 splash, 2007 for instantaneous potions
        let instant = effects.iter().any(|e| super::clouds::at_once(e.effect_id));
        let color = super::things::contents_color(Some(&super::nbt::Tag::Compound(contents))).unwrap_or(super::things::NO_POTION);
        let bp = BlockPos::new(pos.0.floor() as i32, pos.1.floor() as i32, pos.2.floor() as i32);
        g.level_event(dim, if instant { 2007 } else { 2002 }, bp, color, false, comp);
    }

    /// `AbstractThrownPotion.dowseFire`.
    fn dowse(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, interner: &SectionInterner) {
        let st = g.world_for_mut(dim).get_block(p);
        let lit = atomic_data::block_state::get_property(st, "lit") == Some("true");
        match block_class(st) {
            C::FireBlock | C::SoulFireBlock => self.world_act(g, dim, interner, |w, cx| eng::destroy_block(w, cx, p, false, UPDATE_LIMIT)),
            C::CandleBlock | C::CandleCakeBlock | C::CampfireBlock if lit => {
                if block_class(st) == C::CampfireBlock {
                    g.level_event(dim, 1009, p, 0, false, self.compression);
                }
                let ns = atomic_data::block_state::with_property(st, "lit", "false").unwrap_or(st);
                self.set_state(g, dim, interner, p, ns, 3);
            }
            _ => {}
        }
    }

    /// `HealOrHarmMobEffect.applyInstantenousEffect`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn instant_effect(&self, g: &mut TenantInner, eid: i32, effect: u8, amp: u8, scale: f64, attacker: Option<i32>) {
        let undead = g.mobs.iter().find(|m| m.entity_id == eid).is_some_and(|m| {
            atomic_data::entity_tag_id_by_name("inverted_healing_and_harm").is_some_and(|t| atomic_data::entity_has_tag(t, m.entity_type_id))
        });
        let heals = (effect == crate::combat::effect_id::INSTANT_HEALTH) != undead;
        if heals {
            let n = (scale * (4i32 << amp.min(30)) as f64 + 0.5) as i32 as f32;
            if let Some(p) = g.players.get_mut(&eid) {
                let max = super::living::player_max_health(p);
                super::living::heal(&mut p.vitals, n, max);
                let _ = p.tx.try_send(encode_set_health(p.vitals.health, p.vitals.food, p.vitals.saturation, self.compression));
            } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == eid) {
                m.health = (m.health + n).min(m.max_health());
            }
        } else {
            let n = (scale * (6i32 << amp.min(30)) as f64 + 0.5) as i32 as f32;
            let t = if g.mobs.iter().any(|m| m.entity_id == eid) { HitTarget::Mob(eid) } else { HitTarget::Player(eid) };
            self.hurt_target(g, t, n, if attacker.is_some() { "indirect_magic" } else { "magic" }, &Blame::of(g, attacker));
        }
    }

    /// `LivingEntity.addEffect` for a player or mob.
    pub(crate) fn add_effect(&self, g: &mut TenantInner, eid: i32, effect: u8, amp: u8, ticks: i32) {
        self.give_effect(g, eid, ActiveEffect { effect_id: effect, amplifier: amp, duration_ticks: ticks, flags: crate::combat::effect_flag::SHOWN });
    }

    /// `LivingEntity.addEffect` of whoever it is.
    pub(crate) fn give_effect(&self, g: &mut TenantInner, eid: i32, e: ActiveEffect) {
        if let Some(p) = g.players.get_mut(&eid) {
            p.vitals.receive(e);
        } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == eid && super::clouds::can_be_affected(m, e.effect_id)) {
            m.ext_mut().effects.add_effect(e);
        }
    }

    /// `removeAllEffects` of a mob.
    pub(crate) fn clear_mob_effects(&self, g: &mut TenantInner, eid: i32) {
        if let Some(e) = g.mobs.iter_mut().find(|m| m.entity_id == eid).and_then(|m| m.ext.as_mut()) {
            e.effects.clear();
        }
    }

    /// `LivingEntity.tickEffects` for mobs carrying effects.
    pub(crate) fn tick_mob_effects(&self, g: &mut TenantInner) {
        use crate::combat::effect_id as E;
        let ids: Vec<i32> =
            g.mobs.iter().filter(|m| m.ext.as_ref().is_some_and(|x| !x.effects.list.is_empty())).map(|m| m.entity_id).collect();
        for eid in ids {
            let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == eid) else { continue };
            let max = m.max_health();
            let mut due: Vec<(u8, u8)> = Vec::new();
            let age = m.ai.as_ref().map_or(0, |a| a.tick_count);
            for e in &m.ext_mut().effects.list {
                let t = if e.duration_ticks == -1 { age as i32 } else { e.duration_ticks };
                if super::living::should_apply(e.effect_id, t, e.amplifier) {
                    due.push((e.effect_id, e.amplifier));
                }
            }
            // Clients learn about a mob's effects from its entity data.
            let loaded = |e: &&crate::combat::ActiveEffect| e.flags & crate::combat::effect_flag::LOADED != 0;
            let loaded: Vec<u8> = m.ext_mut().effects.list.iter().filter(loaded).map(|e| e.effect_id).collect();
            for id in m.ext_mut().effects.count_down() {
                // One that was saved with its modifiers takes them with it.
                if loaded.contains(&id) {
                    let gone = |x: &str| super::attributes::EFFECT_MODIFIERS.iter().any(|e| e.0 == id && e.4 == x);
                    m.ext_mut().attributes.iter_mut().for_each(|a| a.modifiers.retain(|x| !gone(&x.id)));
                }
            }
            m.ext_mut().effects.pending_sync.clear();
            for (id, amp) in due {
                let Some(i) = g.mobs.iter().position(|m| m.entity_id == eid) else { break };
                let undead = atomic_data::entity_tag_id_by_name("ignores_poison_and_regen")
                    .is_some_and(|t| atomic_data::entity_has_tag(t, g.mobs[i].entity_type_id));
                match id {
                    E::REGENERATION if !undead => g.mobs[i].health = (g.mobs[i].health + 1.0).min(max),
                    E::POISON if !undead && g.mobs[i].health > 1.0 => {
                        self.hurt_target(g, HitTarget::Mob(eid), 1.0, "magic", &Blame::default());
                    }
                    E::WITHER => {
                        self.hurt_target(g, HitTarget::Mob(eid), 1.0, "wither", &Blame::default());
                    }
                    E::INSTANT_HEALTH | E::INSTANT_DAMAGE => self.instant_effect(g, eid, id, amp, 1.0, None),
                    _ => {}
                }
            }
        }
    }

    fn tipped_effects(&self, g: &mut TenantInner, id: i32, target: i32) {
        let Some(a) = g.arrows.iter().find(|a| a.entity_id == id) else { return };
        let name = if a.item.is_empty() { "" } else { atomic_protocol::items::item_name(a.item.item_id) };
        if name == "spectral_arrow" {
            self.add_effect(g, target, crate::combat::effect_id::GLOWING, 0, 200);
        } else if a.item.potion_id != 0 || a.item.component("potion_contents").is_some() {
            let scale = super::clouds::duration_scale(&a.item, if name == "tipped_arrow" { 0.125 } else { 1.0 });
            for e in super::clouds::doses(&super::clouds::contents_of(&a.item), scale) {
                self.give_effect(g, target, e);
            }
        }
    }

    fn ignite(&self, g: &mut TenantInner, t: HitTarget, ticks: u16) {
        let id = match t {
            HitTarget::Player(id) | HitTarget::Mob(id) | HitTarget::Part(id, _) | HitTarget::Vehicle(id) => id,
            HitTarget::Thing(_) | HitTarget::Shot(_) | HitTarget::Solid(_) => return,
        };
        self.set_alight(g, id, ticks as i32);
    }

    fn push_target(&self, g: &mut TenantInner, eid: i32, v: [f64; 3]) {
        if g.players.contains_key(&eid) {
            g.shift_player(eid, v);
        } else if let Some(i) = g.mobs.iter().position(|m| m.entity_id == eid) {
            let m = &mut g.mobs[i];
            m.vx += v[0];
            m.vy += v[1];
            m.vz += v[2];
            self.sync_mob_motion(g, i);
        }
    }

    /// The source of what projectile `id` does.
    fn blame(&self, g: &TenantInner, id: i32, by: Option<i32>) -> Blame {
        let Some(a) = g.arrows.iter().find(|a| a.entity_id == id) else { return Blame::of(g, by) };
        let pierces = matches!(a.kind, ProjectileKind::Arrow { pierce_left, .. } if pierce_left > 0 || !a.hit_ids.is_empty());
        Blame { by, direct: Some(id), at: Some([a.x, a.y, a.z]), push: Some([a.vx, a.vz]), pierces, part: None }
    }

    /// `entity.hurtServer(source, amount)` including knockback and death.
    pub(crate) fn hurt_target(&self, g: &mut TenantInner, t: HitTarget, amount: f32, dtype: &str, from: &Blame) -> bool {
        match t {
            HitTarget::Player(p) => self.hurt_player_by(g, p, amount, damage_id(dtype), from),
            HitTarget::Vehicle(v) => {
                let interner = self.interner.clone();
                // MinecartTNT.hurtServer
                let burning = from
                    .direct
                    .and_then(|d| g.arrows.iter().find(|a| a.entity_id == d))
                    .filter(|a| a.fire && a.kind.is_arrow_like());
                let speed = burning.map(|a| a.vx * a.vx + a.vy * a.vy + a.vz * a.vz);
                let tnt =
                    g.vehicles.iter().any(|o| o.entity_id == v && o.kind == crate::mob_ai::VehicleKind::TntMinecart);
                let tags = damage_tags(damage_id(dtype));
                if let (true, Some(speed), false) = (tnt, speed, g.harmless_to_things(tags, from.by)) {
                    self.explode_minecart(g, v, speed, from.by, &interner);
                    return true;
                }
                self.hurt_vehicle(g, v, amount, damage_id(dtype), from.by, &interner)
            }
            HitTarget::Mob(eid) | HitTarget::Part(eid, _) => {
                let Some(i) = g.mobs.iter().position(|m| m.entity_id == eid) else { return false };
                let r = self.hurt_mob_at(g, i, amount, damage_id(dtype), from);
                if r.died {
                    let seed = g.meta.world_age as u64 ^ (eid as u64).wrapping_mul(0x2545_F491);
                    self.kill_mob_locked(g, i, from.by, seed);
                } else if r.marked {
                    self.sync_mob_motion(g, i);
                }
                r.hurt
            }
            HitTarget::Thing(c) => {
                let interner = self.interner.clone();
                self.hurt_thing(g, c, amount, damage_id(dtype), from.by, &interner)
            }
            HitTarget::Shot(o) => {
                let bullet =
                    g.arrows.iter().any(|a| a.entity_id == o && matches!(a.kind, ProjectileKind::ShulkerBullet { .. }));
                let hurt = bullet && !g.harmless_to_things(damage_tags(damage_id(dtype)), from.by);
                if hurt {
                    self.pop_bullet(g, o);
                }
                hurt
            }
            HitTarget::Solid(_) => false,
        }
    }
}
